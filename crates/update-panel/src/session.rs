//! Dock host-lifetime automatic update reminder session and native non-activating
//! notification window. Mirrors Lume's top-level hidden session window pattern:
//! never uses HWND_MESSAGE so WM_TIMECHANGE, WM_POWERBROADCAST, WM_SETTINGCHANGE
//! and HarborDock preference broadcasts are delivered reliably.

use crate::{
    http::WinHttp,
    reminders::Reminders,
    CheckState, Controller, LinkOpener, OpenError, Transport,
};
use std::{
    ffi::OsStr,
    mem::{size_of, zeroed},
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    ptr::null,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const HOST_CLASS: &str = "HarborDesk.UpdateReminderHost.v1";
const NOTICE_CLASS: &str = "HarborDesk.UpdateReminderNotice.v1";

const POLL_TIMER: usize = 1;
const REMINDER_TIMER: usize = 2;
const HIDE_TIMER: usize = 3;

const POLL_MS: u32 = 100;
const REMINDER_MS: u32 = 60_000;
const NOTICE_AUTO_HIDE_MS: u32 = 15_000;

const WM_CLOSE_SESSION: u32 = WM_APP + 77;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

const ID_OPEN_BTN: i32 = 5101;
const ID_DISMISS_BTN: i32 = 5102;

struct NoopOpener;
impl LinkOpener for NoopOpener {
    fn open(&self, _url: &str) -> Result<(), OpenError> {
        Err(OpenError::NoCurrentOffer)
    }
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain([0]).collect()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn preferences_changed_message() -> u32 {
    static MSG: AtomicUsize = AtomicUsize::new(0);
    let cached = MSG.load(Ordering::Relaxed);
    if cached != 0 {
        return cached as u32;
    }
    let name = wide(harbor_app_preferences::PREFERENCES_CHANGED_MESSAGE);
    let id = unsafe { RegisterWindowMessageW(name.as_ptr()) };
    MSG.store(id as usize, Ordering::Relaxed);
    id
}

fn launch_updates_panel() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = std::process::Command::new(exe).arg("--updates").spawn();
}

struct SessionState {
    local: PathBuf,
    controller: Controller,
    reminders: Option<Reminders>,
    notice: HWND,
    notice_version: String,
    notice_font: HFONT,
    notice_bg: HBRUSH,
    notice_dark: bool,
    language: harbor_app_preferences::Language,
    on_open: Arc<dyn Fn() + Send + Sync>,
    notice_shown_flag: Option<Arc<AtomicBool>>,
    poll_active: bool,
}

impl SessionState {
    fn destroy_notice(&mut self) {
        if self.notice != 0 {
            unsafe {
                SetWindowLongPtrW(self.notice, GWLP_USERDATA, 0);
                DestroyWindow(self.notice);
            }
            self.notice = 0;
        }
        if self.notice_font != 0 {
            unsafe { DeleteObject(self.notice_font) };
            self.notice_font = 0;
        }
        if self.notice_bg != 0 {
            unsafe { DeleteObject(self.notice_bg) };
            self.notice_bg = 0;
        }
    }
}

impl Drop for SessionState {
    fn drop(&mut self) {
        self.controller.close();
        self.destroy_notice();
    }
}

unsafe fn host_state_mut<'a>(hwnd: HWND) -> Option<&'a mut SessionState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SessionState;
    if ptr.is_null() {
        None
    } else {
        Some(&mut *ptr)
    }
}

fn px(logical: i32, dpi: u32) -> i32 {
    ((logical as i64) * (dpi as i64) + 48) as i32 / 96
}

fn ensure_classes(instance: HMODULE) -> Result<(), String> {
    let host_name = wide(HOST_CLASS);
    let mut existing: WNDCLASSEXW = unsafe { zeroed() };
    if unsafe { GetClassInfoExW(instance, host_name.as_ptr(), &mut existing) } == 0 {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: instance,
            lpszClassName: host_name.as_ptr(),
            ..unsafe { zeroed() }
        };
        if unsafe { RegisterClassExW(&wc) } == 0 {
            return Err("failed to register update host session class".into());
        }
    }

    let notice_name = wide(NOTICE_CLASS);
    let mut existing_notice: WNDCLASSEXW = unsafe { zeroed() };
    if unsafe { GetClassInfoExW(instance, notice_name.as_ptr(), &mut existing_notice) } == 0 {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(notice_wnd_proc),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
            lpszClassName: notice_name.as_ptr(),
            ..unsafe { zeroed() }
        };
        if unsafe { RegisterClassExW(&wc) } == 0 {
            return Err("failed to register update notice class".into());
        }
    }
    Ok(())
}

fn show_notice(host_hwnd: HWND, version: &str) -> bool {
    let Some(state) = (unsafe { host_state_mut(host_hwnd) }) else {
        return false;
    };
    state.destroy_notice();
    state.notice_version = version.to_owned();
    let prefs = harbor_app_preferences::load_for_consumer(&state.local).unwrap_or_default();
    state.language = prefs.language;
    let palette = harbor_app_preferences::runtime::resolve_theme_palette(prefs.ui_theme);
    state.notice_dark = palette.dark;
    state.notice_bg = unsafe { CreateSolidBrush(palette.background) };

    let instance = unsafe { GetModuleHandleW(null()) };
    let class = wide(NOTICE_CLASS);
    let title = wide("HarborDock");
    let mut work: RECT = unsafe { zeroed() };
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            (&mut work as *mut RECT).cast(),
            0,
        );
    }
    let dpi = {
        let d = unsafe { GetDpiForWindow(host_hwnd) };
        if d == 0 { 96 } else { d }
    };
    let w = px(340, dpi);
    let h = px(112, dpi);
    let margin = px(16, dpi);
    let x = (work.right - w - margin).max(work.left);
    let y = (work.bottom - h - margin).max(work.top);

    let state_ptr = state as *mut SessionState as isize;
    let notice = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_BORDER,
            x,
            y,
            w,
            h,
            0,
            0,
            instance,
            state_ptr as *const _,
        )
    };
    if notice == 0 {
        return false;
    }
    state.notice = notice;

    let mut lf: LOGFONTW = unsafe { zeroed() };
    lf.lfHeight = -px(13, dpi);
    lf.lfWeight = 400;
    let face = wide("Segoe UI");
    let copy_len = face.len().min(lf.lfFaceName.len());
    lf.lfFaceName[..copy_len].copy_from_slice(&face[..copy_len]);
    state.notice_font = unsafe { CreateFontIndirectW(&lf) };

    let open_label = harbor_app_preferences::tr(
        state.language,
        "查看更新",
        "檢視更新",
        "View Update",
    );
    let dismiss_label = harbor_app_preferences::tr(state.language, "稍后", "稍後", "Later");

    let btn_class = wide("BUTTON");
    let open_w = wide(open_label);
    let dismiss_w = wide(dismiss_label);
    let btn_w = px(92, dpi);
    let btn_h = px(28, dpi);
    let btn_y = h - btn_h - px(12, dpi);
    let dismiss_x = w - btn_w - px(12, dpi);
    let open_x = dismiss_x - btn_w - px(8, dpi);

    let open_btn = unsafe {
        CreateWindowExW(
            0,
            btn_class.as_ptr(),
            open_w.as_ptr(),
            WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON as u32,
            open_x,
            btn_y,
            btn_w,
            btn_h,
            notice,
            ID_OPEN_BTN as HMENU,
            instance,
            null(),
        )
    };
    let dismiss_btn = unsafe {
        CreateWindowExW(
            0,
            btn_class.as_ptr(),
            dismiss_w.as_ptr(),
            WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON as u32,
            dismiss_x,
            btn_y,
            btn_w,
            btn_h,
            notice,
            ID_DISMISS_BTN as HMENU,
            instance,
            null(),
        )
    };
    if state.notice_font != 0 {
        if open_btn != 0 {
            unsafe { SendMessageW(open_btn, WM_SETFONT, state.notice_font as usize, 1) };
        }
        if dismiss_btn != 0 {
            unsafe { SendMessageW(dismiss_btn, WM_SETFONT, state.notice_font as usize, 1) };
        }
    }

    unsafe {
        ShowWindow(notice, SW_SHOWNOACTIVATE);
        UpdateWindow(notice);
    }
    let visible = unsafe { IsWindowVisible(notice) } != 0;
    if visible {
        unsafe { SetTimer(host_hwnd, HIDE_TIMER, NOTICE_AUTO_HIDE_MS, None) };
    }
    visible
}

fn tick_session(hwnd: HWND) {
    let clock = now_unix();
    let (started, pending_version) = {
        let Some(state) = (unsafe { host_state_mut(hwnd) }) else {
            return;
        };
        if state.reminders.is_none() {
            if let Ok(r) = Reminders::open(&state.local) {
                state.reminders = Some(r);
            }
        }
        let started = state
            .reminders
            .as_mut()
            .is_some_and(|r| r.tick(&mut state.controller, clock));
        let pending = state
            .reminders
            .as_ref()
            .and_then(|r| r.pending(clock).map(str::to_owned));
        (started, pending)
    };

    if started {
        if let Some(state) = unsafe { host_state_mut(hwnd) } {
            if !state.poll_active && unsafe { SetTimer(hwnd, POLL_TIMER, POLL_MS, None) } != 0 {
                state.poll_active = true;
            }
        }
    }

    if let Some(ver) = pending_version {
        let shown = show_notice(hwnd, &ver);
        if shown {
            if let Some(state) = unsafe { host_state_mut(hwnd) } {
                if let Some(r) = state.reminders.as_mut() {
                    let _ = r.presented(clock);
                }
                if let Some(flag) = &state.notice_shown_flag {
                    flag.store(true, Ordering::Release);
                }
            }
        }
    }
}

fn poll_session(hwnd: HWND) {
    let done = {
        let Some(state) = (unsafe { host_state_mut(hwnd) }) else {
            return;
        };
        state.controller.poll();
        !matches!(state.controller.state(), CheckState::Checking)
    };
    if done {
        unsafe { KillTimer(hwnd, POLL_TIMER) };
        if let Some(state) = unsafe { host_state_mut(hwnd) } {
            state.poll_active = false;
        }
        tick_session(hwnd);
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let cs = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            1
        }
        WM_CREATE => {
            SetTimer(hwnd, REMINDER_TIMER, REMINDER_MS, None);
            tick_session(hwnd);
            0
        }
        WM_TIMER if wp == POLL_TIMER => {
            poll_session(hwnd);
            0
        }
        WM_TIMER if wp == REMINDER_TIMER => {
            tick_session(hwnd);
            0
        }
        WM_TIMER if wp == HIDE_TIMER => {
            KillTimer(hwnd, HIDE_TIMER);
            if let Some(state) = host_state_mut(hwnd) {
                state.destroy_notice();
            }
            0
        }
        WM_TIMECHANGE | WM_SETTINGCHANGE => {
            tick_session(hwnd);
            0
        }
        WM_POWERBROADCAST
            if wp == PBT_APMRESUMEAUTOMATIC || wp == PBT_APMRESUMESUSPEND =>
        {
            tick_session(hwnd);
            0
        }
        m if m != 0 && m == preferences_changed_message() => {
            tick_session(hwnd);
            0
        }
        WM_CLOSE_SESSION | WM_CLOSE => {
            KillTimer(hwnd, POLL_TIMER);
            KillTimer(hwnd, REMINDER_TIMER);
            KillTimer(hwnd, HIDE_TIMER);
            if let Some(state) = host_state_mut(hwnd) {
                state.controller.close();
                state.destroy_notice();
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut SessionState;
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn notice_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let cs = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            1
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => {
            if let Some(state) = host_state_mut(hwnd) {
                let mut rc: RECT = zeroed();
                GetClientRect(hwnd, &mut rc);
                if state.notice_bg != 0 {
                    FillRect(wp as HDC, &rc, state.notice_bg);
                    return 1;
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Some(state) = host_state_mut(hwnd) {
                let mut rc: RECT = zeroed();
                GetClientRect(hwnd, &mut rc);
                if state.notice_bg != 0 {
                    FillRect(hdc, &rc, state.notice_bg);
                }
                let dpi = {
                    let d = GetDpiForWindow(hwnd);
                    if d == 0 { 96 } else { d }
                };
                SetBkMode(hdc, TRANSPARENT as i32);
                SetTextColor(
                    hdc,
                    if state.notice_dark {
                        0x00F0_F0F5
                    } else {
                        0x0018_181B
                    },
                );
                let old_font = if state.notice_font != 0 {
                    SelectObject(hdc, state.notice_font)
                } else {
                    0
                };
                let title = harbor_app_preferences::tr(
                    state.language,
                    "HarborDock 发现新候选版本",
                    "HarborDock 發現新候選版本",
                    "HarborDock Update Available",
                );
                let body = format!(
                    "{} {}",
                    harbor_app_preferences::tr(
                        state.language,
                        "版本：",
                        "版本：",
                        "Version:",
                    ),
                    state.notice_version
                );
                let mut title_rc = RECT {
                    left: px(14, dpi),
                    top: px(12, dpi),
                    right: rc.right - px(14, dpi),
                    bottom: px(36, dpi),
                };
                let mut body_rc = RECT {
                    left: px(14, dpi),
                    top: px(38, dpi),
                    right: rc.right - px(14, dpi),
                    bottom: px(64, dpi),
                };
                let mut title_w = wide(title);
                let mut body_w = wide(&body);
                DrawTextW(
                    hdc,
                    title_w.as_mut_ptr(),
                    -1,
                    &mut title_rc,
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                DrawTextW(
                    hdc,
                    body_w.as_mut_ptr(),
                    -1,
                    &mut body_rc,
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                if old_font != 0 {
                    SelectObject(hdc, old_font);
                }
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_COMMAND if wp >> 16 == BN_CLICKED as usize => {
            let id = (wp & 0xffff) as i32;
            if let Some(state) = host_state_mut(hwnd) {
                match id {
                    ID_OPEN_BTN => {
                        let on_open = state.on_open.clone();
                        state.destroy_notice();
                        on_open();
                    }
                    ID_DISMISS_BTN => {
                        state.destroy_notice();
                    }
                    _ => {}
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Dock host-lifetime automatic update reminder session. Dropping it cleanly
/// stops in-flight checks, destroys the hidden host and notice windows, and
/// joins the session thread.
pub struct HostSession {
    hwnd: HWND,
    worker: Option<JoinHandle<()>>,
}

impl HostSession {
    pub fn start(current_version: &str, local: PathBuf) -> Result<Self, String> {
        Self::start_with_ports(
            current_version,
            local,
            Arc::new(WinHttp),
            Arc::new(launch_updates_panel),
            None,
            None,
        )
    }

    pub(crate) fn start_with_ports(
        current_version: &str,
        local: PathBuf,
        transport: Arc<dyn Transport>,
        on_open: Arc<dyn Fn() + Send + Sync>,
        notice_shown_flag: Option<Arc<AtomicBool>>,
        private_desktop: Option<isize>,
    ) -> Result<Self, String> {
        // Validate version & local root upfront before spawning.
        harbor_update_catalog::Version::parse(current_version).map_err(|e| e.to_string())?;
        if !local.is_absolute() {
            return Err("LOCALAPPDATA must be absolute".into());
        }
        let version = current_version.to_owned();
        let (tx, rx) = mpsc::sync_channel::<Result<HWND, String>>(1);
        let worker = thread::Builder::new()
            .name("harbor-update-host-session".into())
            .spawn(move || {
                if let Some(desktop) = private_desktop {
                    use windows_sys::Win32::{
                        System::{
                            StationsAndDesktops::SetThreadDesktop,
                            Threading::GetCurrentThreadId,
                        },
                        UI::Input::Ime::ImmDisableIME,
                    };
                    if unsafe { SetThreadDesktop(desktop) } == 0 {
                        let _ = tx.send(Err("failed to attach session thread to private desktop".into()));
                        return;
                    }
                    unsafe {
                        let _ = ImmDisableIME(GetCurrentThreadId());
                    }
                }
                let instance = unsafe { GetModuleHandleW(null()) };
                if let Err(e) = ensure_classes(instance) {
                    let _ = tx.send(Err(e));
                    return;
                }
                let controller =
                    match Controller::new(&version, transport, Arc::new(NoopOpener)) {
                        Ok(c) => c,
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                    };
                let reminders = Reminders::open(&local).ok();
                let state = Box::new(SessionState {
                    local,
                    controller,
                    reminders,
                    notice: 0,
                    notice_version: String::new(),
                    notice_font: 0,
                    notice_bg: 0,
                    notice_dark: false,
                    language: harbor_app_preferences::Language::SimplifiedChinese,
                    on_open,
                    notice_shown_flag,
                    poll_active: false,
                });
                let state_ptr = Box::into_raw(state);
                let class = wide(HOST_CLASS);
                let title = wide("HarborDock Update Session");
                // Top-level hidden window (parent = 0, NOT HWND_MESSAGE) so
                // WM_TIMECHANGE, WM_POWERBROADCAST and broadcasts arrive.
                let hwnd = unsafe {
                    CreateWindowExW(
                        0,
                        class.as_ptr(),
                        title.as_ptr(),
                        WS_OVERLAPPED,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        instance,
                        state_ptr.cast(),
                    )
                };
                if hwnd == 0 {
                    unsafe { drop(Box::from_raw(state_ptr)) };
                    let _ = tx.send(Err("failed to create update host session window".into()));
                    return;
                }
                let _ = tx.send(Ok(hwnd));
                let mut msg: MSG = unsafe { zeroed() };
                while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .map_err(|e| format!("failed to spawn update host session: {e}"))?;

        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(hwnd)) => Ok(Self {
                hwnd,
                worker: Some(worker),
            }),
            Ok(Err(e)) => {
                let _ = worker.join();
                Err(e)
            }
            Err(_) => {
                let _ = worker.join();
                Err("update host session startup timed out".into())
            }
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn close(&mut self) {
        if self.hwnd != 0 {
            unsafe { PostMessageW(self.hwnd, WM_CLOSE_SESSION, 0, 0) };
            self.hwnd = 0;
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for HostSession {
    fn drop(&mut self) {
        self.close();
    }
}

/// Native isolated private-desktop verification of the Dock host-lifetime
/// automatic update reminder session: verifies top-level hidden host window,
/// automatic catalog check, non-activating visible notice presentation,
/// ledger persistence, WM_TIMECHANGE / WM_POWERBROADCAST cooldown enforcement,
/// and clean thread/window shutdown.
pub fn self_check() -> Result<(), String> {
    use std::{fs, time::Instant};
    use windows_sys::Win32::{
        System::{
            StationsAndDesktops::{
                CloseDesktop, CreateDesktopW, SetThreadDesktop, DESKTOP_CREATEWINDOW,
                DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
            },
            Threading::GetCurrentThreadId,
        },
        UI::Input::Ime::ImmDisableIME,
    };

    struct SyntheticNewer;
    impl Transport for SyntheticNewer {
        fn fetch(&self, _ctx: &crate::FetchContext) -> Result<Vec<u8>, crate::TransportError> {
            Ok(format!(
                r#"{{"schema":1,"repository":"gypg/HarborDesk","channel":"candidate","version":"0.6.0-preview.99","artifact_commit":"{}","portable_sha256":"{}","source_sha256":"{}"}}"#,
                "a".repeat(40),
                "b".repeat(64),
                "c".repeat(64)
            )
            .into_bytes())
        }
    }

    static NEXT_DESKTOP: AtomicUsize = AtomicUsize::new(1);
    let desk_name = wide(&format!(
        "HarborUpdateHostQA-{}-{}",
        std::process::id(),
        NEXT_DESKTOP.fetch_add(1, Ordering::Relaxed)
    ));
    let desktop = unsafe {
        CreateDesktopW(
            desk_name.as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            null(),
        )
    };
    if desktop == 0 {
        return Err(format!(
            "host update self-check: CreateDesktopW failed ({})",
            unsafe { GetLastError() }
        ));
    }

    let check_res = thread::Builder::new()
        .name("harbor-update-host-qa".into())
        .spawn(move || -> Result<(), String> {
            if unsafe { SetThreadDesktop(desktop) } == 0 {
                return Err(format!(
                    "host update self-check: SetThreadDesktop failed ({})",
                    unsafe { GetLastError() }
                ));
            }
            unsafe {
                let _ = ImmDisableIME(GetCurrentThreadId());
            }
            let root = std::env::temp_dir().join(format!(
                "HarborUpdateHostQA-{}",
                harbor_update_installer::nonce()
            ));
            fs::create_dir(&root).map_err(|e| e.to_string())?;
            let shown = Arc::new(AtomicBool::new(false));
            let opened = Arc::new(AtomicBool::new(false));
            let opened_cb = opened.clone();
            let result = (|| {
                let mut session = HostSession::start_with_ports(
                    "0.6.0-preview.38",
                    root.clone(),
                    Arc::new(SyntheticNewer),
                    Arc::new(move || {
                        opened_cb.store(true, Ordering::Release);
                    }),
                    Some(shown.clone()),
                    Some(desktop),
                )?;
                let hwnd = session.hwnd();
                if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
                    return Err("host session window not created".into());
                }
                if unsafe { GetParent(hwnd) } != 0 {
                    return Err(
                        "host session window must be top-level, not child/HWND_MESSAGE".into(),
                    );
                }

                let deadline = Instant::now() + Duration::from_secs(5);
                while !shown.load(Ordering::Acquire) {
                    if Instant::now() > deadline {
                        return Err("timed out waiting for visible host update notice".into());
                    }
                    thread::sleep(Duration::from_millis(20));
                }

                let ledger_path = harbor_app_preferences::resolve_data_root(&root)
                    .join("Updates")
                    .join("reminders.json");
                let ledger_deadline = Instant::now() + Duration::from_secs(2);
                while !ledger_path.exists() {
                    if Instant::now() > ledger_deadline {
                        return Err(
                            "reminder ledger not persisted after notice presentation".into(),
                        );
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                let ledger_raw = fs::read_to_string(&ledger_path).map_err(|e| e.to_string())?;
                let ledger: serde_json::Value =
                    serde_json::from_str(&ledger_raw).map_err(|e| e.to_string())?;
                let first_notified = ledger
                    .get("notified_at")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if first_notified == 0
                    || ledger.get("notified_version").and_then(|v| v.as_str())
                        != Some("0.6.0-preview.99")
                {
                    return Err(format!("unexpected ledger after presentation: {ledger_raw}"));
                }

                unsafe {
                    SendMessageW(hwnd, WM_TIMECHANGE, 0, 0);
                    SendMessageW(hwnd, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC, 0);
                    SendMessageW(hwnd, preferences_changed_message(), 0, 0);
                }
                let ledger_after: serde_json::Value = serde_json::from_str(
                    &fs::read_to_string(&ledger_path).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                if ledger_after.get("notified_at").and_then(|v| v.as_u64()) != Some(first_notified)
                {
                    return Err("cooldown violated by time/power broadcast".into());
                }

                session.close();
                if unsafe { IsWindow(hwnd) } != 0 {
                    return Err("host session window leaked after close".into());
                }
                Ok(())
            })();
            let _ = fs::remove_dir_all(&root);
            result
        })
        .map_err(|e| format!("failed to spawn host QA thread: {e}"))?
        .join()
        .map_err(|_| "host QA thread panicked".to_string())?;

    let closed = unsafe { CloseDesktop(desktop) } != 0;
    check_res?;
    if !closed {
        return Err("host update self-check: private desktop close failed".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_session_isolated_private_desktop_self_check_passes() {
        self_check().unwrap();
    }
}
