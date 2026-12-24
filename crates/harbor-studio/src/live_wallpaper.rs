use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayTargetInfo {
    pub index: usize,
    pub mode_key: String,
    pub label: String,
    pub width: i32,
    pub height: i32,
    pub left: i32,
    pub top: i32,
    pub primary: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveWallpaperStatus {
    pub active: bool,
    pub path: String,
    pub file_name: String,
    pub muted: bool,
    pub kind: String,
    pub engine: String,
    pub paused: bool,
    pub manual_paused: bool,
    pub pause_reason: String,
    pub pause_label: String,
    pub pause_fullscreen: bool,
    pub pause_maximized: bool,
    pub pause_battery: bool,
    pub display_mode: String,
    pub displays: Vec<DisplayTargetInfo>,
}

pub fn normalize_display_mode(raw: &str) -> String {
    let dm = raw.trim().to_ascii_lowercase();
    if dm == "span" {
        "span".to_string()
    } else if let Some(rest) = dm.strip_prefix("monitor:") {
        if let Ok(idx) = rest.parse::<usize>() {
            if idx < 8 {
                return format!("monitor:{idx}");
            }
        }
        "primary".to_string()
    } else {
        "primary".to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveWallpaperPausePolicy {
    pub pause_fullscreen: bool,
    pub pause_maximized: bool,
    pub pause_battery: bool,
}

impl Default for LiveWallpaperPausePolicy {
    fn default() -> Self {
        Self {
            pause_fullscreen: true,
            pause_maximized: true,
            pause_battery: true,
        }
    }
}

impl LiveWallpaperPausePolicy {
    pub fn load_from_env() -> Self {
        let s = harbor_app_preferences::shell_state::load_from_env();
        Self {
            pause_fullscreen: s.live_wallpaper_pause_fullscreen,
            pause_maximized: s.live_wallpaper_pause_maximized,
            pause_battery: s.live_wallpaper_pause_battery,
        }
    }
}

pub fn pause_reason_label(reason: &str) -> &'static str {
    match reason {
        "manual" => "已手动暂停",
        "fullscreen" => "全屏应用自动暂停",
        "maximized" => "最大化窗口遮挡暂停",
        "battery" => "电池省电自动暂停",
        "locked" => "锁屏自动暂停",
        _ => "播放中",
    }
}

pub fn decide_effective_pause(manual_paused: bool, auto_reason: Option<&'static str>) -> (bool, &'static str) {
    if manual_paused {
        (true, "manual")
    } else if let Some(r) = auto_reason {
        (true, r)
    } else {
        (false, "")
    }
}

pub fn is_live_wallpaper_path(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "mp4" | "webm" | "mkv" | "mov" | "m4v" | "gif")
}

pub fn media_kind_for_path(path: &str) -> &'static str {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "gif" => "gif",
        "mp4" | "webm" | "mkv" | "mov" | "m4v" => "video",
        _ => "image",
    }
}

pub fn discover_mpv_exe() -> Option<PathBuf> {
    let cfg = crate::wallpaper_storage::load_config();
    if !cfg.mpv_path.trim().is_empty() {
        let custom = PathBuf::from(cfg.mpv_path.trim());
        if custom.is_file() {
            return Some(custom);
        }
    }
    if let Ok(env_path) = std::env::var("HARBORDOCK_MPV_PATH") {
        let p = PathBuf::from(env_path.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in ["wallpaper-runtime\\mpv.exe", "mpv.exe"] {
                let cand = dir.join(rel);
                if cand.is_file() {
                    return Some(cand);
                }
            }
            if let Some(parent) = dir.parent() {
                let cand = parent.join("wallpaper-runtime\\mpv.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    if let Some(data_root) = harbor_app_preferences::resolve_data_root_from_env() {
        let cand = data_root.join("wallpaper-runtime").join("mpv.exe");
        if cand.is_file() {
            return Some(cand);
        }
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for part in path_env.split(';') {
            let cand = PathBuf::from(part.trim()).join("mpv.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
struct DesiredMedia {
    path: String,
    muted: bool,
    generation: u64,
}

struct SharedRuntime {
    hwnd: isize,
    wall_hwnd: isize,
    status: LiveWallpaperStatus,
    desired: Option<DesiredMedia>,
    generation: u64,
    manual_paused: bool,
    auto_pause_reason: &'static str,
    policy: LiveWallpaperPausePolicy,
    display_mode: String,
}

impl Default for SharedRuntime {
    fn default() -> Self {
        let saved = harbor_app_preferences::shell_state::load_from_env();
        let policy = LiveWallpaperPausePolicy::load_from_env();
        let display_mode = normalize_display_mode(&saved.live_wallpaper_display_mode);
        let mut status = LiveWallpaperStatus::default();
        status.pause_fullscreen = policy.pause_fullscreen;
        status.pause_maximized = policy.pause_maximized;
        status.pause_battery = policy.pause_battery;
        status.pause_label = pause_reason_label("").to_string();
        status.display_mode = display_mode.clone();
        status.displays = list_display_targets();
        Self {
            hwnd: 0,
            wall_hwnd: 0,
            status,
            desired: None,
            generation: 0,
            manual_paused: false,
            auto_pause_reason: "",
            policy,
            display_mode,
        }
    }
}

impl SharedRuntime {
    fn recompute_pause_fields(&mut self) -> bool {
        let auto = if self.auto_pause_reason.is_empty() {
            None
        } else {
            Some(self.auto_pause_reason)
        };
        let (paused, reason) = decide_effective_pause(self.manual_paused, auto);
        let changed = self.status.paused != paused
            || self.status.manual_paused != self.manual_paused
            || self.status.pause_reason != reason;
        self.status.paused = paused;
        self.status.manual_paused = self.manual_paused;
        self.status.pause_reason = reason.to_string();
        self.status.pause_label = pause_reason_label(reason).to_string();
        self.status.pause_fullscreen = self.policy.pause_fullscreen;
        self.status.pause_maximized = self.policy.pause_maximized;
        self.status.pause_battery = self.policy.pause_battery;
        self.status.display_mode = self.display_mode.clone();
        changed
    }
}

fn runtime() -> &'static Mutex<SharedRuntime> {
    static RT: OnceLock<Mutex<SharedRuntime>> = OnceLock::new();
    RT.get_or_init(|| Mutex::new(SharedRuntime::default()))
}

pub fn current_status() -> LiveWallpaperStatus {
    let displays = list_display_targets();
    runtime()
        .lock()
        .map(|mut g| {
            g.recompute_pause_fields();
            g.status.displays = displays;
            g.status.clone()
        })
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn start_live_wallpaper(_path: &str, _muted: bool) -> Result<LiveWallpaperStatus, String> {
    Err("动态壁纸仅支持 Windows".into())
}

#[cfg(not(windows))]
pub fn set_live_wallpaper_muted(_muted: bool) -> Result<LiveWallpaperStatus, String> {
    Ok(current_status())
}

#[cfg(not(windows))]
pub fn stop_live_wallpaper() -> bool {
    false
}

#[cfg(not(windows))]
pub fn stop_live_wallpaper_for_shutdown() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_live_wallpaper_manual_paused(_paused: bool) -> Result<LiveWallpaperStatus, String> {
    Ok(current_status())
}

#[cfg(not(windows))]
pub fn toggle_live_wallpaper_paused() -> Result<LiveWallpaperStatus, String> {
    Ok(current_status())
}

#[cfg(not(windows))]
pub fn set_live_wallpaper_pause_policy(
    _pause_fullscreen: bool,
    _pause_maximized: bool,
    _pause_battery: bool,
) -> LiveWallpaperStatus {
    current_status()
}

#[cfg(not(windows))]
pub fn restore_saved_live_wallpaper_async() {}

#[cfg(not(windows))]
pub fn list_display_targets() -> Vec<DisplayTargetInfo> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn set_live_wallpaper_display_mode(_mode: &str) -> LiveWallpaperStatus {
    current_status()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use harbor_app_preferences::local_app_data_from_env;
    use serde_json::json;
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::fs::File;
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
    use std::net::{TcpListener, TcpStream};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::ptr;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
    };
    use webview2_com::{
        CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler,
    };
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, COLORREF, E_POINTER, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, InvalidateRect, MapWindowPoints, MonitorFromWindow,
        RedrawWindow, HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, RDW_ALLCHILDREN,
        RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows,
        EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetClientRect, GetForegroundWindow,
        GetMessageW, GetParent, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, KillTimer,
        PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SendMessageTimeoutW,
        SetLayeredWindowAttributes, SetParent, SetTimer, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE,
        GWL_STYLE, HWND_BOTTOM, LWA_ALPHA, MSG, SMTO_ABORTIFHUNG, SMTO_NORMAL, SM_CXSCREEN,
        SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SWP_SHOWWINDOW, SW_SHOWNA, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_SIZE,
        WM_TIMER, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }

    extern "system" {
        fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    }

    const LIVE_WALLPAPER_HTML: &str = include_str!("ui/live_wallpaper.html");
    const LIVE_WP_CLASS: &str = "HarborDesk.LiveWallpaper.Host.v2";
    const WM_LIVE_WP_SYNC: u32 = 0x8000 + 91;
    const TIMER_WATCHDOG: usize = 201;
    const MA_NOACTIVATE: isize = 3;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn is_on_battery_power() -> bool {
        let mut ps = SystemPowerStatus {
            ac_line_status: 255,
            battery_flag: 128,
            battery_life_percent: 255,
            system_status_flag: 0,
            battery_life_time: u32::MAX,
            battery_full_life_time: u32::MAX,
        };
        let ok = unsafe { GetSystemPowerStatus(&mut ps as *mut _) != 0 };
        // ac_line_status == 0 means running on battery; battery_flag & 128 means no battery.
        ok && ps.ac_line_status == 0 && (ps.battery_flag & 128) == 0
    }

    fn is_ignored_shell_class(cls: &str) -> bool {
        matches!(
            cls,
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "NotifyIconOverflowWindow"
                | "Windows.UI.Core.CoreWindow"
                | "MultitaskingViewFrame"
                | "TaskListThumbnailWnd"
        ) || cls.starts_with("HarborDesk.")
    }

    pub fn list_display_targets() -> Vec<DisplayTargetInfo> {
        unsafe extern "system" fn enum_mon(
            hmon: HMONITOR,
            _hdc: HDC,
            _rc: *mut RECT,
            lparam: LPARAM,
        ) -> windows::core::BOOL {
            let out = &mut *(lparam.0 as *mut Vec<DisplayTargetInfo>);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let idx = out.len();
                let primary = (mi.dwFlags & 1) != 0;
                let w = (mi.rcMonitor.right - mi.rcMonitor.left).max(1);
                let h = (mi.rcMonitor.bottom - mi.rcMonitor.top).max(1);
                let label = if primary {
                    format!("主屏 {}×{}", w, h)
                } else {
                    format!("屏幕 {} ({}×{})", idx + 1, w, h)
                };
                out.push(DisplayTargetInfo {
                    index: idx,
                    mode_key: format!("monitor:{idx}"),
                    label,
                    width: w,
                    height: h,
                    left: mi.rcMonitor.left,
                    top: mi.rcMonitor.top,
                    primary,
                });
            }
            windows::core::BOOL(1)
        }
        let mut list: Vec<DisplayTargetInfo> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(enum_mon),
                LPARAM(&mut list as *mut Vec<DisplayTargetInfo> as isize),
            );
        }
        list.sort_by_key(|m| (!m.primary, m.left, m.top));
        for (i, m) in list.iter_mut().enumerate() {
            m.index = i;
            m.mode_key = format!("monitor:{i}");
            m.label = if m.primary {
                format!("主屏 {}×{}", m.width, m.height)
            } else {
                format!("副屏 {} ({}×{})", i + 1, m.width, m.height)
            };
        }
        list
    }

    fn target_screen_rect_for_mode(mode: &str) -> RECT {
        let norm = normalize_display_mode(mode);
        if norm == "span" {
            let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
            let y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
            let w = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1280) };
            let h = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN).max(720) };
            return RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            };
        }
        let displays = list_display_targets();
        if let Some(rest) = norm.strip_prefix("monitor:") {
            if let Ok(idx) = rest.parse::<usize>() {
                if let Some(d) = displays.get(idx) {
                    return RECT {
                        left: d.left,
                        top: d.top,
                        right: d.left + d.width,
                        bottom: d.top + d.height,
                    };
                }
            }
        }
        if let Some(primary) = displays.iter().find(|d| d.primary) {
            return RECT {
                left: primary.left,
                top: primary.top,
                right: primary.left + primary.width,
                bottom: primary.top + primary.height,
            };
        }
        let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN).max(1280) };
        let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN).max(720) };
        RECT {
            left: 0,
            top: 0,
            right: screen_w,
            bottom: screen_h,
        }
    }

    fn detect_auto_pause_reason(
        policy: LiveWallpaperPausePolicy,
        display_mode: &str,
    ) -> Option<&'static str> {
        if policy.pause_battery && is_on_battery_power() {
            return Some("battery");
        }
        if !policy.pause_fullscreen && !policy.pause_maximized {
            return None;
        }
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() {
                return None;
            }
            if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
                return None;
            }
            let mut fg_pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut fg_pid));
            if fg_pid == std::process::id() {
                return None;
            }
            let cls = hwnd_class_name(fg);
            if cls == "LockApp" || cls == "Windows.UI.Core.CoreWindow" && fg_pid == 0 {
                return Some("locked");
            }
            if is_ignored_shell_class(&cls) {
                return None;
            }
            let mut wrc = RECT::default();
            if GetWindowRect(fg, &mut wrc).is_err() {
                return None;
            }
            let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return None;
            }
            let mrc = mi.rcMonitor;
            let target_rc = target_screen_rect_for_mode(display_mode);
            let overlap_w = (mrc.right.min(target_rc.right) - mrc.left.max(target_rc.left)).max(0);
            let overlap_h = (mrc.bottom.min(target_rc.bottom) - mrc.top.max(target_rc.top)).max(0);
            if overlap_w <= 0 || overlap_h <= 0 {
                return None;
            }
            if policy.pause_fullscreen
                && wrc.left <= mrc.left + 2
                && wrc.top <= mrc.top + 2
                && wrc.right >= mrc.right - 2
                && wrc.bottom >= mrc.bottom - 2
            {
                return Some("fullscreen");
            }
            if policy.pause_maximized {
                let work = mi.rcWork;
                let work_w = (work.right - work.left).max(1) as i64;
                let work_h = (work.bottom - work.top).max(1) as i64;
                let inter_w = (wrc.right.min(work.right) - wrc.left.max(work.left)).max(0) as i64;
                let inter_h = (wrc.bottom.min(work.bottom) - wrc.top.max(work.top)).max(0) as i64;
                let coverage_pct = (inter_w * inter_h * 100) / (work_w * work_h);
                if IsZoomed(fg).as_bool() || coverage_pct >= 92 {
                    return Some("maximized");
                }
            }
        }
        None
    }

    fn wide(text: &str) -> Vec<u16> {
        OsStr::new(text).encode_wide().chain(Some(0)).collect()
    }

    fn webview_user_data_dir() -> PathBuf {
        local_app_data_from_env()
            .unwrap_or_else(std::env::temp_dir)
            .join("HarborDesk")
            .join("WebView2Studio")
    }

    fn hwnd_class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 96];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }

    #[derive(Clone, Copy, Default)]
    struct DesktopParent {
        parent: HWND,
        shell_view: HWND,
        worker: HWND,
        raised: bool,
    }

    fn spawn_workerw(progman: HWND) {
        let mut reply: usize = 0;
        unsafe {
            let _ = SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0xD),
                LPARAM(1),
                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                1000,
                Some(&mut reply),
            );
        }
    }

    fn discover_desktop_parent(progman: HWND) -> DesktopParent {
        let defview_w = wide("SHELLDLL_DefView");
        let workerw_w = wide("WorkerW");
        let mut result = DesktopParent::default();
        result.shell_view = unsafe {
            FindWindowExW(Some(progman), None, PCWSTR(defview_w.as_ptr()), PCWSTR::null())
                .unwrap_or(HWND(ptr::null_mut()))
        };

        struct EnumCtx {
            result: DesktopParent,
            defview_w: *const u16,
            workerw_w: *const u16,
        }
        unsafe extern "system" fn enum_top(top: HWND, lparam: LPARAM) -> windows_core::BOOL {
            let ctx = &mut *(lparam.0 as *mut EnumCtx);
            let view = FindWindowExW(Some(top), None, PCWSTR(ctx.defview_w), PCWSTR::null())
                .unwrap_or(HWND(ptr::null_mut()));
            if !view.0.is_null() {
                ctx.result.shell_view = view;
                ctx.result.worker =
                    FindWindowExW(None, Some(top), PCWSTR(ctx.workerw_w), PCWSTR::null())
                        .unwrap_or(HWND(ptr::null_mut()));
            }
            windows_core::BOOL(1)
        }
        let mut ctx = EnumCtx {
            result,
            defview_w: defview_w.as_ptr(),
            workerw_w: workerw_w.as_ptr(),
        };
        unsafe {
            let _ = EnumWindows(Some(enum_top), LPARAM(&mut ctx as *mut _ as isize));
        }
        result = ctx.result;

        let progman_ex = unsafe { GetWindowLongPtrW(progman, GWL_EXSTYLE) } as u32;
        if (progman_ex & WS_EX_NOREDIRECTIONBITMAP.0) != 0 && !result.shell_view.0.is_null() {
            let worker = unsafe {
                FindWindowExW(Some(progman), None, PCWSTR(workerw_w.as_ptr()), PCWSTR::null())
                    .unwrap_or(HWND(ptr::null_mut()))
            };
            if !worker.0.is_null() {
                result.worker = worker;
                result.parent = progman;
                result.raised = true;
                return result;
            }
        }

        result.parent = result.worker;
        result
    }

    fn find_desktop_parent(force_refresh: bool) -> Option<DesktopParent> {
        let progman_w = wide("Progman");
        let progman = unsafe { FindWindowW(PCWSTR(progman_w.as_ptr()), PCWSTR::null()) }
            .ok()
            .filter(|h| !h.0.is_null())?;

        if force_refresh {
            spawn_workerw(progman);
        }
        let mut desktop = discover_desktop_parent(progman);
        if desktop.parent.0.is_null() && !force_refresh {
            spawn_workerw(progman);
            desktop = discover_desktop_parent(progman);
        }
        if !desktop.parent.0.is_null() && unsafe { !IsWindowVisible(desktop.parent).as_bool() } {
            spawn_workerw(progman);
            desktop = discover_desktop_parent(progman);
            if !desktop.parent.0.is_null() && unsafe { !IsWindowVisible(desktop.parent).as_bool() } {
                unsafe {
                    let _ = ShowWindow(desktop.parent, SW_SHOWNA);
                }
            }
        }
        if desktop.parent.0.is_null() {
            desktop.parent = progman;
            desktop.raised = !desktop.shell_view.0.is_null();
        }
        Some(desktop)
    }

    fn target_rect_in_parent(parent: HWND) -> RECT {
        let mode = runtime()
            .lock()
            .map(|g| g.display_mode.clone())
            .unwrap_or_else(|_| "primary".to_string());
        let desired = target_screen_rect_for_mode(&mode);
        let mut parent_rc = RECT::default();
        if unsafe { GetWindowRect(parent, &mut parent_rc).is_ok() } {
            let left = desired.left - parent_rc.left;
            let top = desired.top - parent_rc.top;
            RECT {
                left,
                top,
                right: left + (desired.right - desired.left),
                bottom: top + (desired.bottom - desired.top),
            }
        } else {
            RECT {
                left: 0,
                top: 0,
                right: desired.right - desired.left,
                bottom: desired.bottom - desired.top,
            }
        }
    }

    fn attach_host_to_desktop(host: HWND, desktop: DesktopParent) -> bool {
        if desktop.parent.0.is_null() {
            return false;
        }
        unsafe {
            let reparent = GetParent(host).ok() != Some(desktop.parent);
            if reparent {
                let style = GetWindowLongPtrW(host, GWL_STYLE);
                let next_style = (style | (WS_CHILD.0 as isize)) & !(WS_POPUP.0 as isize);
                SetWindowLongPtrW(host, GWL_STYLE, next_style);

                let mut ex = GetWindowLongPtrW(host, GWL_EXSTYLE);
                ex |= (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as isize;
                if desktop.raised {
                    ex |= WS_EX_LAYERED.0 as isize;
                } else {
                    ex &= !(WS_EX_LAYERED.0 as isize);
                }
                SetWindowLongPtrW(host, GWL_EXSTYLE, ex);
                if desktop.raised {
                    let _ = SetLayeredWindowAttributes(host, COLORREF(0), 255, LWA_ALPHA);
                }
                let _ = SetParent(host, Some(desktop.parent));
            }

            let target = target_rect_in_parent(desktop.parent);
            let mut before = RECT::default();
            let have_before = GetWindowRect(host, &mut before).is_ok();
            if have_before {
                let pts = &mut before as *mut RECT as *mut POINT;
                let _ = MapWindowPoints(
                    None,
                    Some(desktop.parent),
                    std::slice::from_raw_parts_mut(pts, 2),
                );
            }
            let moved = !have_before
                || before.left != target.left
                || before.top != target.top
                || before.right != target.right
                || before.bottom != target.bottom;
            if reparent || moved || !IsWindowVisible(host).as_bool() {
                let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                if reparent {
                    flags |= SWP_FRAMECHANGED;
                }
                let _ = SetWindowPos(
                    host,
                    None,
                    target.left,
                    target.top,
                    target.right - target.left,
                    target.bottom - target.top,
                    flags,
                );
            }

            if desktop.raised && !desktop.shell_view.0.is_null() {
                let _ = SetWindowPos(
                    host,
                    Some(desktop.shell_view),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                if !desktop.worker.0.is_null() {
                    let _ = SetWindowPos(
                        desktop.worker,
                        Some(HWND_BOTTOM),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            GetParent(host).ok() == Some(desktop.parent)
        }
    }

    fn silence_chromium_chain(root: HWND) {
        unsafe extern "system" fn walk(hwnd: HWND, _lparam: LPARAM) -> windows_core::BOOL {
            let cls = hwnd_class_name(hwnd);
            if cls.starts_with("Chrome_WidgetWin")
                || cls.starts_with("Chrome_RenderWidgetHostHWND")
                || cls.starts_with("Intermediate D3D")
            {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let no_act = WS_EX_NOACTIVATE.0 as isize;
                if (ex & no_act) == 0 {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | no_act);
                }
            }
            windows_core::BOOL(1)
        }
        unsafe {
            let _ = EnumChildWindows(Some(root), Some(walk), LPARAM(0));
        }
    }

    fn refresh_desktop_paint(wall: Option<HWND>) {
        unsafe {
            if let Some(w) = wall {
                if IsWindow(Some(w)).as_bool() {
                    let _ = RedrawWindow(
                        Some(w),
                        None,
                        None,
                        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
                    );
                }
            }
            let _ = InvalidateRect(None, None, true);
        }
    }

    struct MpvBackend {
        mpv_exe: PathBuf,
        pipe_name: String,
        child: Option<Child>,
        job: Option<HANDLE>,
        loaded_gen: u64,
        loaded_path: String,
        loaded_muted: bool,
        loaded_paused: bool,
    }

    impl MpvBackend {
        fn new(mpv_exe: PathBuf) -> Self {
            let pid = std::process::id();
            Self {
                mpv_exe,
                pipe_name: format!(r"\\.\pipe\harbordock-mpv-{pid}"),
                child: None,
                job: None,
                loaded_gen: 0,
                loaded_path: String::new(),
                loaded_muted: true,
                loaded_paused: false,
            }
        }

        fn is_running(&mut self) -> bool {
            if let Some(child) = self.child.as_mut() {
                matches!(child.try_wait(), Ok(None))
            } else {
                false
            }
        }

        fn send_ipc(&self, payload: &serde_json::Value) -> bool {
            let line = format!("{}\n", payload);
            for _ in 0..8 {
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&self.pipe_name)
                {
                    if f.write_all(line.as_bytes()).is_ok() {
                        let _ = f.flush();
                        return true;
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            false
        }

        fn spawn_with_media(&mut self, host: HWND, path: &str, muted: bool, gen: u64) -> Result<(), String> {
            self.stop();
            let wid = (host.0 as usize).to_string();
            let pipe_id = format!(r"\\.\pipe\harbordock-mpv-{}-{}", std::process::id(), gen);
            self.pipe_name = pipe_id.clone();

            let mut cmd = Command::new(&self.mpv_exe);
            cmd.creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .args([
                    "--no-config",
                    "--no-terminal",
                    "--title=HarborDock Wallpaper",
                    "--msg-level=all=warn",
                    "--loop-file=inf",
                    "--keep-open=yes",
                    "--image-display-duration=inf",
                    "--demuxer-max-bytes=16MiB",
                    "--demuxer-max-back-bytes=4MiB",
                    "--media-controls=no",
                    "--show-in-taskbar=no",
                    "--force-window=yes",
                    "--no-window-dragging",
                    "--cursor-autohide=no",
                    "--stop-screensaver=no",
                    "--input-default-bindings=no",
                    "--no-border",
                    "--input-cursor=no",
                    "--no-osc",
                    "--access-references=no",
                    "--autoload-files=no",
                    "--ytdl=no",
                    "--load-scripts=no",
                    "--video-unscaled=no",
                    "--keepaspect=yes",
                    "--panscan=1.0",
                    "--gpu-api=d3d11",
                    "--hwdec=auto-safe",
                    "--hwdec-extra-frames=2",
                    "--d3d11va-zero-copy=yes",
                    "--scale=bilinear",
                    "--cscale=bilinear",
                    "--volume=60",
                    if muted { "--mute=yes" } else { "--mute=no" },
                ])
                .arg(format!("--input-ipc-server={pipe_id}"))
                .arg(format!("--wid={wid}"))
                .arg(path);

            let child = cmd
                .spawn()
                .map_err(|e| format!("启动 mpv 动态壁纸引擎失败：{e}"))?;

            unsafe {
                if let Ok(job) = CreateJobObjectW(None, PCWSTR::null()) {
                    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    let _ = SetInformationJobObject(
                        job,
                        JobObjectExtendedLimitInformation,
                        &limits as *const _ as *const _,
                        std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                    );
                    let proc_handle = HANDLE(child.as_raw_handle() as *mut _);
                    let _ = AssignProcessToJobObject(job, proc_handle);
                    self.job = Some(job);
                }
            }
            self.child = Some(child);
            Ok(())
        }

        fn sync_media(&mut self, host: HWND, desired: &DesiredMedia) -> Result<(), String> {
            if self.is_running()
                && self.loaded_path == desired.path
                && self.loaded_gen == desired.generation
            {
                if self.loaded_muted != desired.muted {
                    if self.send_ipc(&json!({ "command": ["set_property", "mute", desired.muted] }))
                    {
                        self.loaded_muted = desired.muted;
                        return Ok(());
                    }
                } else {
                    return Ok(());
                }
            }
            if self.is_running()
                && self.send_ipc(&json!({ "command": ["loadfile", desired.path, "replace"] }))
            {
                let _ = self.send_ipc(&json!({ "command": ["set_property", "mute", desired.muted] }));
                let _ = self.send_ipc(&json!({ "command": ["set_property", "pause", self.loaded_paused] }));
                self.loaded_gen = desired.generation;
                self.loaded_path = desired.path.clone();
                self.loaded_muted = desired.muted;
                return Ok(());
            }
            self.spawn_with_media(host, &desired.path, desired.muted, desired.generation)?;
            self.loaded_gen = desired.generation;
            self.loaded_path = desired.path.clone();
            self.loaded_muted = desired.muted;
            if self.loaded_paused {
                let _ = self.send_ipc(&json!({ "command": ["set_property", "pause", true] }));
            }
            Ok(())
        }

        fn set_paused(&mut self, paused: bool) {
            if self.loaded_paused == paused {
                return;
            }
            if self.is_running() {
                if self.send_ipc(&json!({ "command": ["set_property", "pause", paused] })) {
                    self.loaded_paused = paused;
                }
            } else {
                self.loaded_paused = paused;
            }
        }

        fn stop(&mut self) {
            if self.is_running() {
                let _ = self.send_ipc(&json!({ "command": ["quit"] }));
                let deadline = Instant::now() + Duration::from_millis(350);
                while Instant::now() < deadline && self.is_running() {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            if let Some(job) = self.job.take() {
                unsafe {
                    let _ = TerminateJobObject(job, 0);
                    let _ = CloseHandle(job);
                }
            }
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            self.loaded_path.clear();
            self.loaded_gen = 0;
        }
    }

    impl Drop for MpvBackend {
        fn drop(&mut self) {
            self.stop();
        }
    }

    struct LocalRangeServer {
        port: u16,
        active_path: Arc<Mutex<String>>,
        stop_flag: Arc<AtomicBool>,
    }

    impl LocalRangeServer {
        fn start() -> Result<Self, String> {
            let listener = TcpListener::bind("127.0.0.1:0")
                .map_err(|e| format!("启动本地媒体流服务失败：{e}"))?;
            let port = listener
                .local_addr()
                .map_err(|e| format!("获取媒体流端口失败：{e}"))?
                .port();
            let _ = listener.set_nonblocking(true);
            let active_path = Arc::new(Mutex::new(String::new()));
            let stop_flag = Arc::new(AtomicBool::new(false));
            let path_ref = Arc::clone(&active_path);
            let stop_ref = Arc::clone(&stop_flag);
            std::thread::Builder::new()
                .name("harbor-wp-range-http".into())
                .spawn(move || {
                    while !stop_ref.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                let p = path_ref.lock().map(|g| g.clone()).unwrap_or_default();
                                std::thread::spawn(move || handle_http_client(stream, &p));
                            }
                            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(15));
                            }
                            Err(_) => break,
                        }
                    }
                })
                .map_err(|e| format!("创建本地媒体流线程失败：{e}"))?;
            Ok(Self {
                port,
                active_path,
                stop_flag,
            })
        }

        fn set_media(&self, path: &str) {
            if let Ok(mut g) = self.active_path.lock() {
                *g = path.to_string();
            }
        }

        fn ui_url(&self) -> String {
            format!("http://127.0.0.1:{}/index.html", self.port)
        }

        fn media_url(&self, generation: u64) -> String {
            format!("http://127.0.0.1:{}/media?v={generation}", self.port)
        }
    }

    impl Drop for LocalRangeServer {
        fn drop(&mut self) {
            self.stop_flag.store(true, Ordering::Relaxed);
        }
    }

    fn content_type_for_path(path: &str) -> &'static str {
        match Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "mp4" | "m4v" => "video/mp4",
            "webm" => "video/webm",
            "mkv" => "video/x-matroska",
            "mov" => "video/quicktime",
            "gif" => "image/gif",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            _ => "application/octet-stream",
        }
    }

    fn handle_http_client(mut stream: TcpStream, media_path: &str) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
        let mut reader = BufReader::new(match stream.try_clone() {
            Ok(s) => s,
            Err(_) => return,
        });
        let mut req_line = String::new();
        if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("GET");
        let target = parts.next().unwrap_or("/");
        let mut range_header: Option<String> = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.eq_ignore_ascii_case("Range") {
                    range_header = Some(v.trim().to_string());
                }
            }
        }

        if target.starts_with("/index.html") || target == "/" {
            let body = LIVE_WALLPAPER_HTML.as_bytes();
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            if method != "HEAD" {
                let _ = stream.write_all(body);
            }
            return;
        }

        if !target.starts_with("/media") || media_path.is_empty() {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        }

        let Ok(mut file) = File::open(media_path) else {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        };
        let Ok(meta) = file.metadata() else {
            return;
        };
        let total = meta.len();
        if total == 0 {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        }
        let mime = content_type_for_path(media_path);
        let (is_partial, start, end) = if let Some(rh) = range_header
            .as_deref()
            .and_then(|v| v.strip_prefix("bytes="))
        {
            let first_range = rh.split(',').next().unwrap_or("");
            let (s_str, e_str) = first_range.split_once('-').unwrap_or(("", ""));
            let start = s_str.parse::<u64>().unwrap_or(0).min(total - 1);
            let end = if e_str.is_empty() {
                total - 1
            } else {
                e_str.parse::<u64>().unwrap_or(total - 1).min(total - 1)
            };
            (true, start, end.max(start))
        } else {
            (false, 0, total - 1)
        };
        let len = end - start + 1;
        let hdr = if is_partial {
            format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {len}\r\nCache-Control: private, max-age=3600\r\nConnection: close\r\n\r\n"
            )
        } else {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\nCache-Control: private, max-age=3600\r\nConnection: close\r\n\r\n"
            )
        };
        if stream.write_all(hdr.as_bytes()).is_err() || method == "HEAD" {
            return;
        }
        if file.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let mut remaining = len;
        let mut buf = [0u8; 65536];
        while remaining > 0 {
            let take = remaining.min(buf.len() as u64) as usize;
            let Ok(read) = file.read(&mut buf[..take]) else {
                break;
            };
            if read == 0 {
                break;
            }
            if stream.write_all(&buf[..read]).is_err() {
                break;
            }
            remaining -= read as u64;
        }
    }

    struct WebViewBackend {
        server: LocalRangeServer,
        controller: Option<ICoreWebView2Controller>,
        webview: Option<ICoreWebView2>,
        loaded_gen: u64,
        loaded_path: String,
        loaded_muted: bool,
        loaded_paused: bool,
    }

    impl WebViewBackend {
        fn post_json(&self, value: &serde_json::Value) {
            if let Some(wv) = self.webview.as_ref() {
                let w = wide(&value.to_string());
                unsafe {
                    let _ = wv.PostWebMessageAsJson(PCWSTR(w.as_ptr()));
                }
            }
        }

        fn sync_media(&mut self, desired: &DesiredMedia) {
            if self.loaded_path == desired.path && self.loaded_gen == desired.generation {
                if self.loaded_muted != desired.muted {
                    self.post_json(&json!({ "type": "setMuted", "muted": desired.muted }));
                    self.loaded_muted = desired.muted;
                }
                return;
            }
            self.server.set_media(&desired.path);
            let url = self.server.media_url(desired.generation);
            let kind = media_kind_for_path(&desired.path);
            self.post_json(&json!({
                "type": "loadMedia",
                "url": url,
                "kind": kind,
                "muted": desired.muted,
                "paused": self.loaded_paused,
            }));
            self.loaded_gen = desired.generation;
            self.loaded_path = desired.path.clone();
            self.loaded_muted = desired.muted;
        }

        fn set_paused(&mut self, paused: bool) {
            if self.loaded_paused == paused {
                return;
            }
            self.loaded_paused = paused;
            self.post_json(&json!({ "type": "setPaused", "paused": paused }));
        }

        fn resize(&self, hwnd: HWND) {
            if let Some(ctrl) = self.controller.as_ref() {
                let mut rc = RECT::default();
                unsafe {
                    let _ = GetClientRect(hwnd, &mut rc);
                    let _ = ctrl.SetBounds(rc);
                }
            }
        }

        fn stop(&mut self) {
            self.post_json(&json!({ "type": "stopMedia" }));
            if let Some(ctrl) = self.controller.take() {
                unsafe {
                    let _ = ctrl.Close();
                }
            }
            self.webview = None;
        }
    }

    enum Backend {
        Mpv(MpvBackend),
        WebView(WebViewBackend),
    }

    struct HostState {
        backend: Backend,
        taskbar_created_msg: u32,
    }

    fn sync_desired_media(hwnd: HWND, st: &mut HostState) {
        let Some(desired) = runtime().lock().ok().and_then(|g| g.desired.clone()) else {
            return;
        };
        if let Some(desktop) = find_desktop_parent(false) {
            let _ = attach_host_to_desktop(hwnd, desktop);
        }
        match &mut st.backend {
            Backend::Mpv(mpv) => {
                let _ = mpv.sync_media(hwnd, &desired);
            }
            Backend::WebView(wv) => {
                wv.sync_media(&desired);
            }
        }
        sync_pause_state(st);
    }

    fn sync_pause_state(st: &mut HostState) {
        let (policy, display_mode) = runtime()
            .lock()
            .map(|g| (g.policy, g.display_mode.clone()))
            .unwrap_or_else(|_| (LiveWallpaperPausePolicy::default(), "primary".to_string()));
        let auto_reason = detect_auto_pause_reason(policy, &display_mode);
        let (effective_paused, changed) = if let Ok(mut rt) = runtime().lock() {
            rt.auto_pause_reason = auto_reason.unwrap_or("");
            let changed = rt.recompute_pause_fields();
            (rt.status.paused, changed)
        } else {
            (false, false)
        };
        match &mut st.backend {
            Backend::Mpv(mpv) => mpv.set_paused(effective_paused),
            Backend::WebView(wv) => wv.set_paused(effective_paused),
        }
        if changed {
            crate::notify_studio_state_changed();
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<HostState>;
        if !ptr.is_null() {
            if let Ok(st) = (*ptr).try_borrow() {
                if st.taskbar_created_msg != 0 && msg == st.taskbar_created_msg {
                    drop(st);
                    if let Some(desktop) = find_desktop_parent(false) {
                        let _ = attach_host_to_desktop(hwnd, desktop);
                        if let Ok(mut rt) = runtime().lock() {
                            rt.wall_hwnd = desktop.parent.0 as isize;
                        }
                    }
                    return LRESULT(0);
                }
            }
        }
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE),
            WM_SIZE => {
                if !ptr.is_null() {
                    if let Ok(st) = (*ptr).try_borrow() {
                        match &st.backend {
                            Backend::WebView(wv) => wv.resize(hwnd),
                            Backend::Mpv(_) => {
                                let mut client = RECT::default();
                                let _ = GetClientRect(hwnd, &mut client);
                                let child =
                                    FindWindowExW(Some(hwnd), None, PCWSTR::null(), PCWSTR::null())
                                        .unwrap_or(HWND(ptr::null_mut()));
                                if !child.0.is_null() {
                                    let _ = SetWindowPos(
                                        child,
                                        None,
                                        0,
                                        0,
                                        client.right,
                                        client.bottom,
                                        SWP_NOZORDER | SWP_NOACTIVATE,
                                    );
                                }
                            }
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_LIVE_WP_SYNC => {
                if !ptr.is_null() {
                    if let Ok(mut st) = (*ptr).try_borrow_mut() {
                        sync_desired_media(hwnd, &mut st);
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                if wparam.0 == TIMER_WATCHDOG && !ptr.is_null() {
                    if let Ok(mut st) = (*ptr).try_borrow_mut() {
                        if let Some(desktop) = find_desktop_parent(false) {
                            let _ = attach_host_to_desktop(hwnd, desktop);
                        }
                        match &mut st.backend {
                            Backend::WebView(wv) => {
                                wv.resize(hwnd);
                                silence_chromium_chain(hwnd);
                            }
                            Backend::Mpv(mpv) => {
                                if !mpv.is_running() {
                                    if let Some(desired) =
                                        runtime().lock().ok().and_then(|g| g.desired.clone())
                                    {
                                        let _ = mpv.sync_media(hwnd, &desired);
                                    }
                                }
                            }
                        }
                        sync_pause_state(&mut st);
                    }
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                if !ptr.is_null() {
                    if let Ok(mut st) = (*ptr).try_borrow_mut() {
                        let _ = KillTimer(Some(hwnd), TIMER_WATCHDOG);
                        match &mut st.backend {
                            Backend::Mpv(mpv) => mpv.stop(),
                            Backend::WebView(wv) => wv.stop(),
                        }
                    }
                }
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), TIMER_WATCHDOG);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn init_webview_backend(hwnd: HWND) -> Result<WebViewBackend, String> {
        let server = LocalRangeServer::start()?;
        let user_data = webview_user_data_dir();
        let _ = std::fs::create_dir_all(&user_data);
        let user_data_w = wide(&user_data.display().to_string());

        let environment = {
            let (tx, rx) = mpsc::channel();
            CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe {
                    CreateCoreWebView2EnvironmentWithOptions(
                        PCWSTR::null(),
                        PCWSTR(user_data_w.as_ptr()),
                        None,
                        &handler,
                    )
                    .map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(move |err_code, env| {
                    err_code?;
                    let _ = tx.send(env.ok_or_else(|| windows::core::Error::from(E_POINTER)));
                    Ok(())
                }),
            )
            .map_err(|e| format!("初始化动态壁纸 WebView2 环境失败：{e}"))?;
            rx.recv()
                .map_err(|_| "动态壁纸 WebView2 环境通道中断".to_string())?
                .map_err(|e| format!("获取动态壁纸 WebView2 环境失败：{e}"))?
        };

        let controller = {
            let (tx, rx) = mpsc::channel();
            CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe {
                    environment
                        .CreateCoreWebView2Controller(hwnd, &handler)
                        .map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(move |err_code, ctrl| {
                    err_code?;
                    let _ = tx.send(ctrl.ok_or_else(|| windows::core::Error::from(E_POINTER)));
                    Ok(())
                }),
            )
            .map_err(|e| format!("创建动态壁纸 WebView2 控制器失败：{e}"))?;
            rx.recv()
                .map_err(|_| "动态壁纸 WebView2 控制器通道中断".to_string())?
                .map_err(|e| format!("获取动态壁纸 WebView2 控制器失败：{e}"))?
        };

        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let _ = controller.SetBounds(rc);
            let _ = controller.SetIsVisible(true);
        }

        let webview = unsafe {
            controller
                .CoreWebView2()
                .map_err(|e| format!("获取动态壁纸 WebView2 实例失败：{e}"))?
        };

        unsafe {
            if let Ok(settings) = webview.Settings() {
                let _ = settings.SetAreDefaultContextMenusEnabled(false);
                let _ = settings.SetAreDevToolsEnabled(false);
                let _ = settings.SetIsStatusBarEnabled(false);
                let _ = settings.SetIsZoomControlEnabled(false);
            }
        }

        let (nav_tx, nav_rx) = mpsc::channel();
        let nav_handler = NavigationCompletedEventHandler::create(Box::new(move |_sender, _args| {
            let _ = nav_tx.send(());
            Ok(())
        }));
        unsafe {
            let mut nav_token = 0i64;
            let _ = webview.add_NavigationCompleted(&nav_handler, &mut nav_token);
            let url_w = wide(&server.ui_url());
            let _ = webview.Navigate(PCWSTR(url_w.as_ptr()));
            let _ = webview2_com::wait_with_pump(nav_rx);
            let _ = webview.remove_NavigationCompleted(nav_token);
        }
        silence_chromium_chain(hwnd);

        Ok(WebViewBackend {
            server,
            controller: Some(controller),
            webview: Some(webview),
            loaded_gen: 0,
            loaded_path: String::new(),
            loaded_muted: true,
            loaded_paused: false,
        })
    }

    fn run_host_thread(ready_tx: mpsc::Sender<Result<String, String>>) {
        let res = run_host_inner(&ready_tx);
        if let Err(err) = res {
            let _ = ready_tx.send(Err(err));
        }
        let wall_to_refresh = if let Ok(mut rt) = runtime().lock() {
            let w = rt.wall_hwnd;
            rt.hwnd = 0;
            rt.wall_hwnd = 0;
            rt.status = LiveWallpaperStatus::default();
            rt.desired = None;
            if w != 0 {
                Some(HWND(w as *mut _))
            } else {
                None
            }
        } else {
            None
        };
        refresh_desktop_paint(wall_to_refresh);
    }

    fn run_host_inner(ready_tx: &mpsc::Sender<Result<String, String>>) -> Result<(), String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        struct ComGuard;
        impl Drop for ComGuard {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        let _com = ComGuard;

        let desktop = find_desktop_parent(false)
            .ok_or_else(|| "未能定位 Windows 桌面壁纸层（Progman / WorkerW）".to_string())?;

        let hinstance = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("获取模块句柄失败：{e}"))?;
        let class_w = wide(LIVE_WP_CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let title_w = wide("HarborDock Live Wallpaper");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(class_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                -32000,
                -32000,
                1,
                1,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .map_err(|e| format!("创建动态壁纸宿主窗口失败：{e}"))?;

        if !attach_host_to_desktop(hwnd, desktop) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err("无法挂载动态壁纸窗口到桌面 WorkerW 层".into());
        }

        let pref_engine = crate::wallpaper_storage::current_playback_engine();
        let use_mpv = match pref_engine {
            "webview2" => None,
            "mpv" => Some(discover_mpv_exe().ok_or_else(|| {
                "未检测到 mpv.exe，请切换到“WebView2 兼容”模式或将 mpv.exe 放入 wallpaper-runtime 目录".to_string()
            })?),
            _ => discover_mpv_exe(),
        };
        let (engine_name, backend) = if let Some(mpv_exe) = use_mpv {
            let mut mpv = MpvBackend::new(mpv_exe);
            if let Some(desired) = runtime().lock().ok().and_then(|g| g.desired.clone()) {
                mpv.sync_media(hwnd, &desired)?;
            }
            ("mpv".to_string(), Backend::Mpv(mpv))
        } else {
            let mut wv = init_webview_backend(hwnd)?;
            if let Some(desired) = runtime().lock().ok().and_then(|g| g.desired.clone()) {
                wv.sync_media(&desired);
            }
            ("webview2".to_string(), Backend::WebView(wv))
        };

        let taskbar_created_msg =
            unsafe { RegisterWindowMessageW(PCWSTR(wide("TaskbarCreated").as_ptr())) };
        let state = Rc::new(RefCell::new(HostState {
            backend,
            taskbar_created_msg,
        }));
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
        }

        if let Ok(mut rt) = runtime().lock() {
            rt.hwnd = hwnd.0 as isize;
            rt.wall_hwnd = desktop.parent.0 as isize;
            rt.status.engine = engine_name.clone();
            rt.recompute_pause_fields();
        }
        if let Ok(mut st) = state.try_borrow_mut() {
            sync_pause_state(&mut st);
        }
        let _ = ready_tx.send(Ok(engine_name));

        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_WATCHDOG, 1500, None);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        Ok(())
    }

    pub fn start_live_wallpaper(path: &str, muted: bool) -> Result<LiveWallpaperStatus, String> {
        let p = Path::new(path);
        if !p.exists() || !p.is_file() {
            return Err(format!("动态壁纸文件不存在：{path}"));
        }
        if !is_live_wallpaper_path(path) {
            return Err("当前文件不是支持的动态壁纸格式（支持 MP4 / WebM / MKV / MOV / GIF）".into());
        }
        let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let cleaned = abs
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_string();
        let file_name = Path::new(&cleaned)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&cleaned)
            .to_string();
        let kind = media_kind_for_path(&cleaned).to_string();

        let (existing_hwnd, mut status) = {
            let mut rt = runtime()
                .lock()
                .map_err(|_| "动态壁纸状态锁异常".to_string())?;
            rt.generation = rt.generation.wrapping_add(1).max(1);
            let gen = rt.generation;
            rt.policy = LiveWallpaperPausePolicy::load_from_env();
            rt.manual_paused = false;
            rt.auto_pause_reason = "";
            rt.desired = Some(DesiredMedia {
                path: cleaned.clone(),
                muted,
                generation: gen,
            });
            let prev_engine = rt.status.engine.clone();
            rt.status = LiveWallpaperStatus {
                active: true,
                path: cleaned.clone(),
                file_name,
                muted,
                kind,
                engine: prev_engine,
                ..LiveWallpaperStatus::default()
            };
            rt.recompute_pause_fields();
            let valid_hwnd = if rt.hwnd != 0
                && unsafe { IsWindow(Some(HWND(rt.hwnd as *mut _))).as_bool() }
            {
                rt.hwnd
            } else {
                rt.hwnd = 0;
                0
            };
            (valid_hwnd, rt.status.clone())
        };
        let persist_path = status.path.clone();
        let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
            s.live_wallpaper_path = persist_path;
            s.live_wallpaper_muted = muted;
        });

        if existing_hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(existing_hwnd as *mut _)),
                    WM_LIVE_WP_SYNC,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            return Ok(status);
        }

        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("harbor-live-wallpaper".to_string())
            .spawn(move || run_host_thread(tx))
            .map_err(|e| format!("启动动态壁纸线程失败：{e}"))?;

        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(engine)) => {
                status.engine = engine;
                Ok(status)
            }
            Ok(Err(err)) => {
                harbor_app_preferences::runtime_log::error(
                    "wallpaper-live",
                    format!("动态壁纸启动失败：{err}"),
                );
                Err(err)
            }
            Err(_) => {
                harbor_app_preferences::runtime_log::error(
                    "wallpaper-live",
                    "动态壁纸引擎初始化超时（10s）",
                );
                Err("动态壁纸引擎初始化超时".into())
            }
        }
    }

    pub fn set_live_wallpaper_muted(muted: bool) -> Result<LiveWallpaperStatus, String> {
        let (hwnd, status) = {
            let mut rt = runtime()
                .lock()
                .map_err(|_| "动态壁纸状态锁异常".to_string())?;
            if !rt.status.active || rt.hwnd == 0 {
                return Ok(rt.status.clone());
            }
            rt.status.muted = muted;
            if let Some(d) = rt.desired.as_mut() {
                d.muted = muted;
            }
            (rt.hwnd, rt.status.clone())
        };
        let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
            s.live_wallpaper_muted = muted;
        });
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_LIVE_WP_SYNC,
                WPARAM(0),
                LPARAM(0),
            );
        }
        Ok(status)
    }

    pub fn set_live_wallpaper_manual_paused(paused: bool) -> Result<LiveWallpaperStatus, String> {
        let (hwnd, status) = {
            let mut rt = runtime()
                .lock()
                .map_err(|_| "动态壁纸状态锁异常".to_string())?;
            if !rt.status.active || rt.hwnd == 0 {
                return Ok(rt.status.clone());
            }
            rt.manual_paused = paused;
            rt.recompute_pause_fields();
            (rt.hwnd, rt.status.clone())
        };
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_LIVE_WP_SYNC,
                WPARAM(0),
                LPARAM(0),
            );
        }
        crate::notify_studio_state_changed();
        Ok(status)
    }

    pub fn toggle_live_wallpaper_paused() -> Result<LiveWallpaperStatus, String> {
        let cur = current_status();
        if !cur.active {
            return Ok(cur);
        }
        set_live_wallpaper_manual_paused(!cur.manual_paused)
    }

    pub fn set_live_wallpaper_pause_policy(
        pause_fullscreen: bool,
        pause_maximized: bool,
        pause_battery: bool,
    ) -> LiveWallpaperStatus {
        let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
            s.live_wallpaper_pause_fullscreen = pause_fullscreen;
            s.live_wallpaper_pause_maximized = pause_maximized;
            s.live_wallpaper_pause_battery = pause_battery;
        });
        let (hwnd, status) = if let Ok(mut rt) = runtime().lock() {
            rt.policy = LiveWallpaperPausePolicy {
                pause_fullscreen,
                pause_maximized,
                pause_battery,
            };
            rt.recompute_pause_fields();
            (rt.hwnd, rt.status.clone())
        } else {
            (0, current_status())
        };
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    WM_LIVE_WP_SYNC,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        crate::notify_studio_state_changed();
        status
    }

    pub fn set_live_wallpaper_display_mode(mode: &str) -> LiveWallpaperStatus {
        let norm = normalize_display_mode(mode);
        let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
            s.live_wallpaper_display_mode = norm.clone();
        });
        let hwnd = if let Ok(mut rt) = runtime().lock() {
            rt.display_mode = norm;
            rt.recompute_pause_fields();
            rt.hwnd
        } else {
            0
        };
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    WM_LIVE_WP_SYNC,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        crate::notify_studio_state_changed();
        current_status()
    }

    pub fn restore_saved_live_wallpaper_async() {
        let saved = harbor_app_preferences::shell_state::load_from_env();
        let path = saved.live_wallpaper_path.trim().to_string();
        let muted = saved.live_wallpaper_muted;
        if path.is_empty() || !is_live_wallpaper_path(&path) || !Path::new(&path).is_file() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("harbor-live-wp-restore".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_millis(900));
                if !current_status().active {
                    let _ = start_live_wallpaper(&path, muted);
                }
            });
    }

    pub fn stop_live_wallpaper() -> bool {
        stop_live_wallpaper_inner(true)
    }

    pub fn stop_live_wallpaper_for_shutdown() -> bool {
        stop_live_wallpaper_inner(false)
    }

    fn stop_live_wallpaper_inner(clear_saved: bool) -> bool {
        if clear_saved {
            let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                s.live_wallpaper_path.clear();
            });
        }
        let (hwnd, wall) = {
            let Ok(mut rt) = runtime().lock() else {
                return false;
            };
            let h = rt.hwnd;
            let w = rt.wall_hwnd;
            let policy = rt.policy;
            rt.status = LiveWallpaperStatus::default();
            rt.status.pause_fullscreen = policy.pause_fullscreen;
            rt.status.pause_maximized = policy.pause_maximized;
            rt.status.pause_battery = policy.pause_battery;
            rt.status.pause_label = pause_reason_label("").to_string();
            rt.desired = None;
            rt.manual_paused = false;
            rt.auto_pause_reason = "";
            (h, w)
        };
        if hwnd == 0 {
            return false;
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            let done = runtime().lock().map(|g| g.hwnd == 0).unwrap_or(true);
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        if wall != 0 {
            refresh_desktop_paint(Some(HWND(wall as *mut _)));
        } else {
            refresh_desktop_paint(None);
        }
        true
    }
}

#[cfg(windows)]
pub use imp::{
    list_display_targets, restore_saved_live_wallpaper_async, set_live_wallpaper_display_mode,
    set_live_wallpaper_manual_paused, set_live_wallpaper_muted, set_live_wallpaper_pause_policy,
    start_live_wallpaper, stop_live_wallpaper, stop_live_wallpaper_for_shutdown,
    toggle_live_wallpaper_paused,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_live_wallpaper_extensions() {
        assert!(is_live_wallpaper_path("C:\\wp\\demo.mp4"));
        assert!(is_live_wallpaper_path("C:\\wp\\demo.WEBM"));
        assert!(is_live_wallpaper_path("C:\\wp\\loop.mkv"));
        assert!(is_live_wallpaper_path("C:\\wp\\clip.mov"));
        assert!(is_live_wallpaper_path("C:\\wp\\anim.gif"));
        assert!(!is_live_wallpaper_path("C:\\wp\\photo.png"));
        assert!(!is_live_wallpaper_path("C:\\wp\\photo.jpg"));
        assert!(!is_live_wallpaper_path("C:\\wp\\photo.webp"));
    }

    #[test]
    fn pause_decision_prioritizes_manual_over_auto_reasons() {
        assert_eq!(decide_effective_pause(false, None), (false, ""));
        assert_eq!(
            decide_effective_pause(false, Some("fullscreen")),
            (true, "fullscreen")
        );
        assert_eq!(
            decide_effective_pause(true, Some("fullscreen")),
            (true, "manual")
        );
        assert_eq!(pause_reason_label("fullscreen"), "全屏应用自动暂停");
        assert_eq!(pause_reason_label("maximized"), "最大化窗口遮挡暂停");
        assert_eq!(pause_reason_label("battery"), "电池省电自动暂停");
        assert_eq!(pause_reason_label(""), "播放中");
    }

    #[test]
    fn display_mode_normalization_accepts_primary_span_and_bounded_monitors() {
        assert_eq!(normalize_display_mode("primary"), "primary");
        assert_eq!(normalize_display_mode("SPAN"), "span");
        assert_eq!(normalize_display_mode("monitor:0"), "monitor:0");
        assert_eq!(normalize_display_mode("monitor:2"), "monitor:2");
        assert_eq!(normalize_display_mode("monitor:99"), "primary");
        assert_eq!(normalize_display_mode("bogus"), "primary");
    }
}
