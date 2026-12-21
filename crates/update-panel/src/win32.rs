use crate::{
    controls::*, http::WinHttp, Assessment, CheckError, CheckState, Controller, LinkKind,
    LinkOpener, OpenError, Transport, WINDOW_CLASS,
};
use crate::{
    download::{DownloadController, DownloadState, SystemDownloader},
    reminders::Reminders,
};
use harbor_app_preferences::{
    resolve_data_root,
    runtime::{preferences_changed_message, ThemeSurface},
    scale_dip, tr, Language,
};
use std::{cell::UnsafeCell, mem::zeroed, ptr::null, sync::Arc};
use std::{
    path::PathBuf,
    sync::atomic::Ordering,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime, SystemServices::SS_LEFT,
    },
    UI::{
        HiDpi::{GetDpiForSystem, GetDpiForWindow},
        Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, VK_RETURN},
        Shell::ShellExecuteW,
        WindowsAndMessaging::*,
    },
};

const POLL_TIMER: usize = 1;
const POLL_MS: u32 = 40;
const REMINDER_TIMER: usize = 2;
const TITLE: &str = "HarborDesk · 检查更新";

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

struct ShellOpener;

impl LinkOpener for ShellOpener {
    fn open(&self, url: &str) -> Result<(), OpenError> {
        // The Controller is the only caller and obtains this URL from Offer.
        let code = unsafe {
            ShellExecuteW(
                0,
                wide("open").as_ptr(),
                wide(url).as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        } as usize;
        if code > 32 {
            Ok(())
        } else {
            Err(OpenError::System(code as u32))
        }
    }
}

struct NativeState {
    controller: Controller,
    download: DownloadController,
    reminders: Option<Reminders>,
    reminder_error: String,
    cache: Option<PathBuf>,
    timer_active: bool,
    owns_message_loop: bool,
    quit_posted: bool,
    font: HFONT,
    theme: ThemeSurface,
    last_success_time: String,
    link_status: String,
    create_error: Option<String>,
}

/// The owner retains the Box through WM_NCDESTROY; the WndProc clears its
/// pointer there. A worker never captures any part of NativeWindow.
struct NativeWindow {
    hwnd: HWND,
    state: Box<UnsafeCell<NativeState>>,
}

impl NativeWindow {
    fn is_alive(&self) -> bool {
        (unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) }) == self.state.get() as isize
    }

    fn state(&self) -> &NativeState {
        // Only the owning thread accesses this cell, between message dispatches.
        unsafe { &*self.state.get() }
    }
}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        if self.is_alive() {
            unsafe { DestroyWindow(self.hwnd) };
        }
        let state = self.state.get_mut();
        state.controller.close();
        state.download.close();
        if state.font != 0 {
            unsafe { DeleteObject(state.font) };
        }
    }
}

unsafe fn state_mut<'a>(hwnd: HWND) -> Option<&'a mut NativeState> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut NativeState).as_mut()
}

fn dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}

fn px(dip: i32, dpi: u32) -> i32 {
    ((i64::from(dip) * i64::from(dpi) + 48) / 96) as i32
}

fn px_scaled(dip: i32, dpi: u32, scale: u16) -> i32 {
    scale_dip(dip, dpi, scale)
}

fn ui_scale(hwnd: HWND) -> u16 {
    unsafe { state_mut(hwnd) }
        .map(|s| s.theme.interface_scale())
        .unwrap_or(100)
}

fn ui_language(hwnd: HWND) -> Language {
    unsafe { state_mut(hwnd) }
        .map(|s| s.theme.language())
        .unwrap_or(Language::SimplifiedChinese)
}

fn window_title(lang: Language) -> &'static str {
    tr(lang, TITLE, "HarborDesk · 檢查更新", "HarborDesk · Check for Updates")
}

fn apply_localized_captions(hwnd: HWND) {
    let lang = ui_language(hwnd);
    unsafe { SetWindowTextW(hwnd, wide(window_title(lang)).as_ptr()) };
    set_text(hwnd, CHECK, tr(lang, "检查更新", "檢查更新", "Check Updates"));
    set_text(hwnd, PORTABLE, tr(lang, "打开便携包链接", "開啟便攜包連結", "Open Portable Link"));
    set_text(hwnd, SOURCE, tr(lang, "打开源码链接", "開啟原始碼連結", "Open Source Link"));
    set_text(hwnd, CHECKSUMS, tr(lang, "打开校验清单", "開啟校驗清單", "Open Checksums"));
    set_text(hwnd, DOWNLOAD, tr(lang, "下载并校验", "下載並校驗", "Download & Verify"));
    set_text(hwnd, CANCEL, tr(lang, "取消下载", "取消下載", "Cancel Download"));
    set_text(hwnd, INSTALL, tr(lang, "安装已验证更新", "安裝已驗證更新", "Install Verified Update"));
}

fn reload_preferences(hwnd: HWND) {
    if let Some(s) = unsafe { state_mut(hwnd) } {
        let _ = s.theme.reload_from_env();
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local);
            if p.is_absolute() {
                let updates_dir = resolve_data_root(&p).join("Updates");
                if updates_dir.exists() {
                    s.cache = Some(updates_dir);
                }
            }
        }
    }
    apply_localized_captions(hwnd);
    apply_skin(hwnd);
    rebuild_font(hwnd);
    layout(hwnd);
    reminder_tick(hwnd);
    render(hwnd);
    unsafe { InvalidateRect(hwnd, null(), 1) };
}

fn apply_skin(hwnd: HWND) {
    let Some(palette) = (unsafe { state_mut(hwnd).map(|s| s.theme.palette()) }) else {
        return;
    };
    let opts = harbor_app_preferences::ui_kit::SkinOptions {
        primary_ids: &[CHECK, INSTALL],
        tonal_ids: &[DOWNLOAD],
        danger_ids: &[],
        control_bg: None,
        card_child_ids: &[],
    };
    harbor_app_preferences::ui_kit::skin_window(hwnd, palette, &opts);
}

fn set_text(hwnd: HWND, id: i32, text: &str) {
    unsafe { SetWindowTextW(GetDlgItem(hwnd, id), wide(text).as_ptr()) };
}

fn child(hwnd: HWND, class: &str, text: &str, id: i32, style: u32, ex: u32) -> HWND {
    unsafe {
        CreateWindowExW(
            ex,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            hwnd,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    }
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let controls = [
        child(hwnd, "STATIC", "", CURRENT, SS_LEFT, 0),
        child(hwnd, "STATIC", "", STATUS, SS_LEFT, 0),
        child(
            hwnd,
            "BUTTON",
            "检查更新",
            CHECK,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
        ),
        child(hwnd, "STATIC", "", LAST_SUCCESS, SS_LEFT, 0),
        child(
            hwnd,
            "EDIT",
            "",
            DETAILS,
            WS_TABSTOP
                | WS_VSCROLL
                | ES_MULTILINE as u32
                | ES_READONLY as u32
                | ES_AUTOVSCROLL as u32,
            WS_EX_CLIENTEDGE,
        ),
        child(
            hwnd,
            "BUTTON",
            "打开便携包链接",
            PORTABLE,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
        ),
        child(
            hwnd,
            "BUTTON",
            "打开源码链接",
            SOURCE,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
        ),
        child(
            hwnd,
            "BUTTON",
            "打开校验清单",
            CHECKSUMS,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
        ),
        child(hwnd, "STATIC", "", LINK_STATUS, SS_LEFT, 0),
        child(
            hwnd,
            "BUTTON",
            "下载并校验",
            DOWNLOAD,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
        ),
        child(
            hwnd,
            "BUTTON",
            "取消下载",
            CANCEL,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
        ),
        child(
            hwnd,
            "BUTTON",
            "安装已验证更新",
            INSTALL,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
        ),
        child(hwnd, "STATIC", "", REMINDER_STATUS, SS_LEFT, 0),
        child(hwnd, "STATIC", "", DOWNLOAD_STATUS, SS_LEFT, 0),
    ];
    if controls.contains(&0) {
        return Err(format!("创建更新窗口控件失败（Win32 {}）", unsafe {
            GetLastError()
        }));
    }
    apply_localized_captions(hwnd);
    rebuild_font(hwnd);
    layout(hwnd);
    render(hwnd);
    Ok(())
}

fn rebuild_font(hwnd: HWND) {
    let font = unsafe {
        CreateFontW(
            -px_scaled(14, dpi(hwnd), ui_scale(hwnd)).max(10),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            DEFAULT_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        )
    };
    if font == 0 {
        return;
    }
    let old = unsafe { state_mut(hwnd) }
        .map(|s| std::mem::replace(&mut s.font, font))
        .unwrap_or(0);
    for id in [
        CURRENT,
        STATUS,
        CHECK,
        LAST_SUCCESS,
        DETAILS,
        PORTABLE,
        SOURCE,
        CHECKSUMS,
        LINK_STATUS,
        DOWNLOAD,
        CANCEL,
        INSTALL,
        REMINDER_STATUS,
        DOWNLOAD_STATUS,
    ] {
        unsafe { SendMessageW(GetDlgItem(hwnd, id), WM_SETFONT, font as usize, 1) };
    }
    if old != 0 {
        unsafe { DeleteObject(old) };
    }
}

fn layout(hwnd: HWND) {
    let mut area: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut area) } == 0 {
        return;
    }
    let dpi = dpi(hwnd);
    let scale = ui_scale(hwnd);
    let eff = px_scaled(96, dpi, scale).max(1);
    let width = (area.right - area.left) * 96 / eff;
    let height = (area.bottom - area.top) * 96 / eff;
    let w = (width - 32).max(1);
    let button_w = (w - 16) / 3;
    let footer_y = height - 16 - 30;
    let buttons_y = footer_y - 8 - 34;
    let detail_y = 252;
    let detail_h = (buttons_y - 112 - detail_y).max(1);
    for (id, x, y, width, height) in [
        (CURRENT, 16, 16, w, 48),
        (STATUS, 16, 72, w, 44),
        (CHECK, 16, 124, 160, 32),
        (LAST_SUCCESS, 16, 164, w, 52),
        (REMINDER_STATUS, 16, 216, w, 32),
        (DETAILS, 16, detail_y, w, detail_h),
        (PORTABLE, 16, buttons_y, button_w, 34),
        (SOURCE, 24 + button_w, buttons_y, button_w, 34),
        (
            CHECKSUMS,
            32 + button_w * 2,
            buttons_y,
            w - button_w * 2 - 16,
            34,
        ),
        (LINK_STATUS, 16, footer_y, w, 30),
        (DOWNLOAD, 16, buttons_y - 76, button_w, 32),
        (CANCEL, 24 + button_w, buttons_y - 76, button_w, 32),
        (INSTALL, 32 + button_w * 2, buttons_y - 76, button_w, 32),
        (DOWNLOAD_STATUS, 16, buttons_y - 40, w, 36),
    ] {
        unsafe {
            SetWindowPos(
                GetDlgItem(hwnd, id),
                0,
                px_scaled(x, dpi, scale),
                px_scaled(y, dpi, scale),
                px_scaled(width, dpi, scale),
                px_scaled(height, dpi, scale),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

fn summary(assessment: &Assessment) -> String {
    match assessment {
        Assessment::Newer(offer) => format!("发现较新候选版本 {}", offer.version()),
        Assessment::Same => "目录与当前版本相同".to_owned(),
        Assessment::Older => "目录版本早于当前版本，保留当前版本".to_owned(),
    }
}

fn render(hwnd: HWND) {
    // Take owned display text before calling Win32: control messages can
    // synchronously reenter the parent's WndProc (e.g. color/paint handling).
    let Some((current, status, last_success, details, link_status, checking, newer, closed)) = (unsafe { state_mut(hwnd) }).map(|s| {
        let state = s.controller.state();
        let status = match state {
            CheckState::NeverChecked => "尚未检查；点击“检查更新”连接候选目录。".to_owned(),
            CheckState::Checking => "正在检查候选目录…（最长 15 秒）".to_owned(),
            CheckState::Complete(assessment) => summary(assessment),
            CheckState::Failed(error) => format!("检查失败：{error}"),
            CheckState::Closed => "更新窗口已关闭".to_owned(),
        };
        let last_success = s.controller.last_success().map(|last| {
            format!("上次成功 {}：{}", s.last_success_time, summary(&last.assessment))
        }).unwrap_or_else(|| "上次成功：本次打开尚无成功检查".to_owned());
        let details = s.controller.offer().map(|offer| format!(
            "候选版本：{}\r\n固定提交：{}\r\n\r\n便携包预期 SHA-256：\r\n{}\r\n\r\n源码包预期 SHA-256：\r\n{}",
            offer.version(), offer.artifact_commit(), offer.portable().sha256(), offer.source().sha256()
        )).unwrap_or_else(|| "较新版本通过目录校验后，在此显示版本和 SHA-256。".to_owned());
        let link_status = s.controller.link_error().map(|e| e.to_string()).unwrap_or_else(|| s.link_status.clone());
        (format!("当前版本：{}", s.controller.current_version()), status, last_success, details, link_status,
            matches!(state, CheckState::Checking), s.controller.offer().is_some(), matches!(state, CheckState::Closed))
    }) else { return; };
    for (id, value) in [
        (CURRENT, current),
        (STATUS, status),
        (LAST_SUCCESS, last_success),
        (DETAILS, details),
        (LINK_STATUS, link_status),
    ] {
        set_text(hwnd, id, &value);
    }
    unsafe {
        EnableWindow(GetDlgItem(hwnd, CHECK), i32::from(!checking && !closed));
        for id in [PORTABLE, SOURCE, CHECKSUMS] {
            EnableWindow(GetDlgItem(hwnd, id), i32::from(newer));
        }
        InvalidateRect(hwnd, null(), 0);
    }
    let Some((reminder, download, download_btn, busy, ready, has_cache, has_resume)) =
        (unsafe { state_mut(hwnd) }).map(|s| {
            let reminder = s
                .reminders
                .as_ref()
                .map(|r| r.status.clone())
                .unwrap_or_else(|| s.reminder_error.clone());
            let resume_info = s
                .controller
                .offer()
                .zip(s.cache.as_ref())
                .and_then(|(offer, cache)| crate::download::resumable_bytes(cache, offer));
            let download_btn = if let Some((done, _)) = resume_info {
                format!("继续下载（{} KB）", (done / 1024).max(1))
            } else {
                "下载并校验".into()
            };
            let download = match &s.download.state {
                DownloadState::Idle => {
                    if let Some((done, total)) = resume_info {
                        match total {
                            Some(t) => format!("检测到未完成断点（{done}/{t} 字节），点击可继续下载并校验。"),
                            None => format!("检测到未完成断点（{done} 字节），点击可继续下载并校验。"),
                        }
                    } else {
                        "点击下载并校验，校验完成后再确认安装。".into()
                    }
                }
                DownloadState::Downloading => format!(
                    "正在下载：{} 字节（可取消，最长 10 分钟）",
                    s.download.progress.load(Ordering::Acquire)
                ),
                DownloadState::Ready(p) => {
                    format!("{} 已通过哈希/内容校验，等待确认安装。", p.version)
                }
                DownloadState::Failed(e) => format!("下载/安装失败：{e}"),
                DownloadState::HandedOff(p) => {
                    format!("等待 HarborDock 在 60 秒内退出；安装结果：{}", p.display())
                }
                DownloadState::Closed => "更新任务已关闭".into(),
            };
            (
                reminder,
                download,
                download_btn,
                matches!(s.download.state, DownloadState::Downloading),
                matches!(s.download.state, DownloadState::Ready(_)),
                s.cache.is_some(),
                resume_info.is_some(),
            )
        })
    else {
        return;
    };
    set_text(hwnd, REMINDER_STATUS, &reminder);
    set_text(hwnd, DOWNLOAD_STATUS, &download);
    set_text(hwnd, DOWNLOAD, &download_btn);
    unsafe {
        EnableWindow(
            GetDlgItem(hwnd, DOWNLOAD),
            i32::from(newer && !busy && has_cache && !closed),
        );
        EnableWindow(GetDlgItem(hwnd, CANCEL), i32::from(busy || has_resume));
        EnableWindow(GetDlgItem(hwnd, INSTALL), i32::from(ready && !closed));
        EnableWindow(
            GetDlgItem(hwnd, CHECK),
            i32::from(!checking && !busy && !closed),
        );
    }
}

fn stop_timer(hwnd: HWND) {
    unsafe { KillTimer(hwnd, POLL_TIMER) };
    if let Some(state) = unsafe { state_mut(hwnd) } {
        state.timer_active = false;
    }
}

fn begin_check(hwnd: HWND) {
    let started = unsafe { state_mut(hwnd) }.is_some_and(|s| {
        s.link_status.clear();
        if matches!(s.download.state, DownloadState::Ready(_)) {
            s.download.cancel();
        }
        let started = s.controller.start_check();
        if started {
            if let Some(r) = s.reminders.as_mut() {
                r.manual_started();
            }
        }
        started
    });
    if started {
        let active = unsafe { SetTimer(hwnd, POLL_TIMER, POLL_MS, None) } != 0;
        if let Some(s) = unsafe { state_mut(hwnd) } {
            s.timer_active = active;
            if !active {
                s.controller.fail_check(CheckError::WorkerUnavailable);
            }
        }
    }
    render(hwnd);
}

fn poll(hwnd: HWND) {
    let changed = unsafe { state_mut(hwnd) }.is_some_and(|s| {
        let a = s.controller.poll();
        let b = s.download.poll();
        a || b
    });
    if (unsafe { state_mut(hwnd) })
        .is_some_and(|s| matches!(s.download.state, DownloadState::Downloading))
    {
        render(hwnd);
    }
    if !changed {
        return;
    }
    if (unsafe { state_mut(hwnd) }).is_some_and(|s| {
        !matches!(s.controller.state(), CheckState::Checking)
            && !matches!(s.download.state, DownloadState::Downloading)
    }) {
        stop_timer(hwnd);
    }
    if let Some(s) = unsafe { state_mut(hwnd) } {
        if matches!(s.controller.state(), CheckState::Complete(_)) {
            let mut time: SYSTEMTIME = unsafe { zeroed() };
            unsafe { GetLocalTime(&mut time) };
            s.last_success_time = format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
            );
        }
    }
    render(hwnd);
    reminder_tick(hwnd);
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn arm_poll(hwnd: HWND) {
    let active = unsafe { SetTimer(hwnd, POLL_TIMER, POLL_MS, None) } != 0;
    if let Some(s) = unsafe { state_mut(hwnd) } {
        s.timer_active = active;
        if !active {
            s.controller.fail_check(CheckError::WorkerUnavailable);
            s.download.cancel();
        }
    }
}
fn reminder_tick(hwnd: HWND) {
    let clock = now();
    let started = unsafe { state_mut(hwnd) }.is_some_and(|s| {
        if matches!(
            s.download.state,
            DownloadState::Downloading | DownloadState::Ready(_) | DownloadState::HandedOff(_)
        ) {
            return false;
        }
        s.reminders
            .as_mut()
            .is_some_and(|r| r.tick(&mut s.controller, clock))
    });
    if started {
        arm_poll(hwnd);
    }
    render(hwnd);
    // Rendering the newer offer into a visible native status control is the
    // presentation contract. Hidden QA never consumes a notification cooldown.
    if unsafe { IsWindowVisible(hwnd) } != 0 {
        if let Some(s) = unsafe { state_mut(hwnd) } {
            if let Some(r) = s.reminders.as_mut() {
                if r.pending(clock).is_some() {
                    if let Err(e) = r.presented(clock) {
                        r.status = format!("提醒已显示，记录保存失败：{e}");
                    }
                }
            }
        }
    }
}
fn begin_download(hwnd: HWND) {
    let started = unsafe { state_mut(hwnd) }.is_some_and(|s| {
        let (Some(offer), Some(cache)) = (s.controller.offer().cloned(), s.cache.clone()) else {
            return false;
        };
        s.download.start_explicit(offer, cache)
    });
    if started {
        arm_poll(hwnd);
    }
    render(hwnd);
}
fn begin_install(hwnd: HWND) {
    let identity = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let answer = unsafe {
        MessageBoxW(hwnd,wide("安装已验证的更新？请在确认后 60 秒内退出 HarborDock。安装助手会等待当前进程退出、保留旧程序并在验证失败时回退，个人配置保持原位。").as_ptr(),wide("安装更新").as_ptr(),MB_OKCANCEL|MB_ICONQUESTION)
    };
    if answer != IDOK || unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } != identity {
        return;
    }
    if let Some(s) = unsafe { state_mut(hwnd) } {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|p| s.download.install_explicit(&p));
        if let Err(e) = result {
            s.link_status = e;
        }
    }
    render(hwnd);
}

fn open_link(hwnd: HWND, kind: LinkKind) {
    let identity = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let request = unsafe { state_mut(hwnd) }.map(|s| s.controller.prepare_link(kind));
    let Some(Ok((opener, url))) = request else {
        return;
    };
    // ShellExecute can pump messages. Do not retain a state/model reference
    // across the external call, including a nested WM_CLOSE.
    let result = opener.open(&url);
    if unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } != identity {
        return;
    }
    if let Some(s) = unsafe { state_mut(hwnd) } {
        s.controller.finish_link(result);
        if result.is_ok() {
            s.link_status = "已交给系统打开固定提交链接".to_owned();
        }
    }
    render(hwnd);
}

fn button_enter(hwnd: HWND, message: &MSG) -> bool {
    if message.message != WM_KEYDOWN || message.wParam != VK_RETURN as usize {
        return false;
    }
    let id = unsafe { GetDlgCtrlID(message.hwnd) };
    if ![
        CHECK, PORTABLE, SOURCE, CHECKSUMS, DOWNLOAD, CANCEL, INSTALL,
    ]
    .contains(&id)
        || message.hwnd != unsafe { GetDlgItem(hwnd, id) }
        || unsafe { IsWindowEnabled(message.hwnd) } == 0
    {
        return false;
    }
    unsafe { SendMessageW(message.hwnd, BM_CLICK, 0, 0) };
    true
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            1
        }
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => {
                apply_skin(hwnd);
                0
            }
            Err(error) => {
                if let Some(s) = state_mut(hwnd) {
                    s.create_error = Some(error);
                }
                -1
            }
        },
        WM_COMMAND if wp >> 16 == BN_CLICKED as usize => {
            let id = (wp & 0xffff) as i32;
            if lp == 0 || lp != GetDlgItem(hwnd, id) {
                return 0;
            }
            // Also validate enabled state when invoked by a sent command.
            if IsWindowEnabled(lp) == 0 {
                return 0;
            }
            match id {
                CHECK => begin_check(hwnd),
                PORTABLE => open_link(hwnd, LinkKind::Portable),
                SOURCE => open_link(hwnd, LinkKind::Source),
                CHECKSUMS => open_link(hwnd, LinkKind::Checksums),
                DOWNLOAD => begin_download(hwnd),
                CANCEL => {
                    if let Some(s) = state_mut(hwnd) {
                        s.download.cancel();
                    }
                    if state_mut(hwnd)
                        .is_some_and(|s| !matches!(s.controller.state(), CheckState::Checking))
                    {
                        stop_timer(hwnd);
                    }
                    render(hwnd);
                }
                INSTALL => begin_install(hwnd),
                _ => {}
            }
            0
        }
        WM_TIMER if wp == POLL_TIMER => {
            poll(hwnd);
            0
        }
        WM_TIMER if wp == REMINDER_TIMER => {
            reminder_tick(hwnd);
            0
        }
        WM_TIMECHANGE => {
            reminder_tick(hwnd);
            0
        }
        WM_POWERBROADCAST if wp == 0x0012 || wp == 0x0007 => {
            reminder_tick(hwnd);
            0
        }
        WM_SIZE => {
            layout(hwnd);
            0
        }
        WM_DPICHANGED => {
            if lp != 0 {
                let rect = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    0,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            rebuild_font(hwnd);
            layout(hwnd);
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            reload_preferences(hwnd);
            0
        }
        m if m != 0 && m == preferences_changed_message() => {
            reload_preferences(hwnd);
            0
        }
        WM_GETMINMAXINFO => {
            let limits = &mut *(lp as *mut MINMAXINFO);
            let mut monitor: MONITORINFO = zeroed();
            monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            let _ = GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            );
            let work_w = (monitor.rcWork.right - monitor.rcWork.left).max(1);
            let work_h = (monitor.rcWork.bottom - monitor.rcWork.top).max(1);
            limits.ptMinTrackSize.x = px_scaled(560, dpi(hwnd), ui_scale(hwnd)).min(work_w);
            limits.ptMinTrackSize.y = px_scaled(460, dpi(hwnd), ui_scale(hwnd)).min(work_h);
            0
        }
        WM_ERASEBKGND => state_mut(hwnd)
            .map(|s| s.theme.erase_background(hwnd, wp as isize))
            .unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp)),
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            if let Some(s) = state_mut(hwnd) {
                let is_edit = msg == WM_CTLCOLOREDIT;
                let brush = s.theme.ctl_color(wp as isize, is_edit);
                if IsWindowEnabled(lp) == 0 {
                    SetTextColor(wp as HDC, s.theme.palette().muted);
                }
                if brush != 0 {
                    return brush;
                }
            }
            let hdc = wp as HDC;
            SetBkColor(hdc, GetSysColor(COLOR_WINDOW));
            SetTextColor(
                hdc,
                GetSysColor(if IsWindowEnabled(lp) != 0 {
                    COLOR_WINDOWTEXT
                } else {
                    COLOR_GRAYTEXT
                }),
            );
            GetSysColorBrush(COLOR_WINDOW)
        }
        WM_CLOSE => {
            stop_timer(hwnd);
            KillTimer(hwnd, REMINDER_TIMER);
            if let Some(s) = state_mut(hwnd) {
                s.controller.close();
                s.download.close();
                s.reminders = None;
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            stop_timer(hwnd);
            KillTimer(hwnd, REMINDER_TIMER);
            let owns_loop = state_mut(hwnd).is_some_and(|s| {
                s.controller.close();
                s.download.close();
                s.reminders = None;
                let owned = std::mem::replace(&mut s.owns_message_loop, false);
                s.quit_posted = owned;
                owned
            });
            if owns_loop {
                // A cross-thread SendMessage(WM_CLOSE) can be dispatched
                // inside a blocked GetMessageW. Destroying the HWND alone
                // does not make GetMessageW return; its owning loop needs
                // this queued termination signal. Hidden/embedded windows
                // never own a loop and therefore never post WM_QUIT.
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn create_window(
    current: &str,
    transport: Arc<dyn Transport>,
    opener: Arc<dyn LinkOpener>,
) -> Result<NativeWindow, String> {
    let controller = Controller::new(current, transport, opener).map_err(|e| e.to_string())?;
    let theme = ThemeSurface::from_env();
    let initial_lang = theme.language();
    let initial_scale = theme.interface_scale();
    let mut state = Box::new(UnsafeCell::new(NativeState {
        controller,
        download: DownloadController::new(Arc::new(SystemDownloader)),
        reminders: None,
        reminder_error: tr(
            initial_lang,
            "自动提醒会话尚未启动",
            "自動提醒工作階段尚未啟動",
            "Automatic reminder session not started",
        )
        .into(),
        cache: None,
        timer_active: false,
        owns_message_loop: false,
        quit_posted: false,
        font: 0,
        theme,
        last_success_time: String::new(),
        link_status: tr(
            initial_lang,
            "点击下载链接后由系统打开",
            "點擊下載連結後由系統開啟",
            "Click a download link to open in the system browser",
        )
        .to_owned(),
        create_error: None,
    }));
    let class = wide(WINDOW_CLASS);
    let module = unsafe { GetModuleHandleW(null()) };
    let mut wc: WNDCLASSEXW = unsafe { zeroed() };
    wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
    wc.lpfnWndProc = Some(window_proc);
    wc.hInstance = module;
    wc.lpszClassName = class.as_ptr();
    wc.hCursor = unsafe { LoadCursorW(0, IDC_ARROW) };
    wc.hbrBackground = unsafe { GetSysColorBrush(COLOR_WINDOW) };
    if unsafe { RegisterClassExW(&wc) } == 0
        && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
    {
        return Err(format!("注册更新窗口失败（Win32 {}）", unsafe {
            GetLastError()
        }));
    }
    let mut work: RECT = unsafe { zeroed() };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) };
    let initial_dpi = unsafe { GetDpiForSystem() }.max(96);
    let width = px_scaled(780, initial_dpi, initial_scale).min((work.right - work.left).max(560));
    let height = px_scaled(600, initial_dpi, initial_scale).min((work.bottom - work.top).max(460));
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide(window_title(initial_lang)).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            work.left + 24,
            work.top + 24,
            width,
            height,
            0,
            0,
            module,
            state.get().cast(),
        )
    };
    if hwnd == 0 {
        let state = state.get_mut();
        if state.font != 0 {
            unsafe { DeleteObject(state.font) };
        }
        return Err(state.create_error.take().unwrap_or_else(|| {
            format!("创建更新窗口失败（Win32 {}）", unsafe {
                GetLastError()
            })
        }));
    }
    Ok(NativeWindow { hwnd, state })
}

pub(super) fn run(current: &str) -> Result<(), String> {
    let window = create_window(current, Arc::new(WinHttp), Arc::new(ShellOpener))?;
    let setup = (|| {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA 缺失")?);
        let reminders = Reminders::open(&local)?;
        let data_root = resolve_data_root(&local);
        if !data_root.exists() {
            std::fs::create_dir_all(&data_root).map_err(|e| e.to_string())?;
        }
        harbor_update_installer::safe_directory(&data_root)?;
        let cache = data_root.join("Updates");
        if !cache.exists() {
            std::fs::create_dir(&cache).map_err(|e| e.to_string())?;
        }
        harbor_update_installer::safe_directory(&cache)?;
        Ok::<_, String>((reminders, cache))
    })();
    let s = unsafe { &mut *window.state.get() };
    match setup {
        Ok((r, c)) => {
            s.reminders = Some(r);
            s.cache = Some(c);
        }
        Err(e) => s.reminder_error = format!("更新会话初始化失败：{e}"),
    }
    unsafe { ShowWindow(window.hwnd, SW_SHOWNOACTIVATE) };
    if unsafe { SetTimer(window.hwnd, REMINDER_TIMER, 30000, None) } == 0 {
        return Err("自动提醒计时器创建失败".into());
    }
    reminder_tick(window.hwnd);
    run_owned_loop(&window)
}

fn run_owned_loop(window: &NativeWindow) -> Result<(), String> {
    // Construction/self-check does not own a host loop. Arm ownership only
    // after creation succeeded and immediately before entering this loop.
    // A synchronous close during ShowWindow can have already destroyed it.
    if !window.is_alive() {
        return Ok(());
    }
    unsafe { (*window.state.get()).owns_message_loop = true };
    let result = (|| loop {
        let mut message: MSG = unsafe { zeroed() };
        let received = unsafe { GetMessageW(&mut message, 0, 0, 0) };
        if received == -1 {
            break Err(format!("更新窗口消息读取失败（Win32 {}）", unsafe {
                GetLastError()
            }));
        }
        if received == 0 {
            // Consume our own termination signal. Preserve an externally
            // supplied host WM_QUIT when it was not caused by our destroy.
            if !window.state().quit_posted {
                unsafe { PostQuitMessage(message.wParam as i32) };
            }
            break Ok(());
        }
        if !button_enter(window.hwnd, &message)
            && unsafe { IsDialogMessageW(window.hwnd, &message) } == 0
        {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    })();
    // Error or host quit: Drop may still destroy a live window, but must not
    // enqueue an additional exit signal after this loop has returned.
    unsafe { (*window.state.get()).owns_message_loop = false };
    result
}

mod verification;

pub(super) fn self_check() -> Result<(), String> {
    verification::exercise()
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_controls_hidden_lifecycle_and_close_release() {
        super::self_check().unwrap();
    }

    #[test]
    fn blocked_owned_getmessage_exits_on_synchronous_cross_thread_close() {
        super::verification::owned_loop_close(false).unwrap();
    }

    #[test]
    fn blocked_owned_getmessage_close_cancels_inflight_and_releases_worker() {
        super::verification::owned_loop_close(true).unwrap();
    }
}
