#![cfg(windows)]

mod moments;
mod organizer;
#[cfg(test)]
mod desktop_qa;

use crate::bridge::{find_studio_theme, load_studio_theme_id, StudioBridge, WindowCommand};
use crate::desktop_tools::desktop_layer::{self, Desktop};
use harbor_app_preferences::{
    local_app_data_from_env,
    runtime::{preferences_changed_message, resolve_theme_palette},
    ui_kit,
};
use std::{
    cell::RefCell,
    collections::HashSet,
    mem::size_of,
    path::PathBuf,
    ptr,
    rc::Rc,
    sync::{mpsc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2_19, ICoreWebView2Controller,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        ICoreWebView2Controller2, ICoreWebView2File, ICoreWebView2WebMessageReceivedEventArgs,
        ICoreWebView2WebMessageReceivedEventArgs2, COREWEBVIEW2_COLOR, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
    },
    CoTaskMemPWSTR, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler,
    WebMessageReceivedEventHandler,
};
use windows::{
    core::{Interface, PCWSTR, PWSTR},
    Win32::{
        Foundation::{E_POINTER, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
                DWMWINDOWATTRIBUTE, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
            },
            Gdi::{
                CreateRectRgn, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect,
                GetMonitorInfoW, GetStockObject, MonitorFromPoint, MonitorFromWindow,
                ScreenToClient, SetWindowRgn, UpdateWindow, BLACK_BRUSH, HBRUSH, MONITORINFO,
                MONITOR_DEFAULTTONEAREST,
            },
        },
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Controls::MARGINS,
            HiDpi::{
                GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            },
            Input::KeyboardAndMouse::{ReleaseCapture, SetFocus},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
                FindWindowW, GetClassNameW, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowPlacement,
                GetWindowRect, IsIconic, IsWindowVisible, IsZoomed,
                KillTimer, LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW,
                SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
                SystemParametersInfoW, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
                HTBOTTOM, HTBOTTOMLEFT,
                HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HTCAPTION,
                IDC_ARROW, MSG, SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WA_INACTIVE, WINDOWPLACEMENT, WM_ACTIVATE,
                WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION,
                WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_NCCALCSIZE, WM_NCHITTEST,
                WM_NCLBUTTONDOWN, WM_SHOWWINDOW, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CLIPCHILDREN, WS_EX_APPWINDOW,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
                WS_SYSMENU, WS_THICKFRAME,
            },
        },
    },
};

use windows_sys::Win32::UI::WindowsAndMessaging::{SC_MINIMIZE, WM_SYSCOMMAND};

const STUDIO_HTML: &str = include_str!("ui/studio.html");
const QUICK_CENTER_HTML: &str = include_str!("ui/quick_center.html");
const LAUNCHER_HTML: &str = include_str!("ui/launcher.html");
const GLASS_WIDGET_HTML: &str = include_str!("ui/glass_widget.html");
const TRAY_POPUP_HTML: &str = include_str!("ui/tray_popup.html");
const ANIME_JS: &str = include_str!("ui/vendor/anime.min.js");
const SURFACE_JS: &str = include_str!("ui/surface.js");

fn inject_anime_js(html: &str) -> String {
    if let Some(pos) = html.find("</head>") {
        let mut out = String::with_capacity(html.len() + ANIME_JS.len() + SURFACE_JS.len() + 64);
        out.push_str(&html[..pos]);
        out.push_str("<script>\n");
        out.push_str(ANIME_JS);
        out.push_str("\n</script>\n<script>\n");
        out.push_str(SURFACE_JS);
        out.push_str("\n</script>\n");
        out.push_str(&html[pos..]);
        out
    } else {
        html.to_string()
    }
}

const TIMER_TELEMETRY: usize = 101;
const TIMER_SPECTRUM: usize = 102;
const TIMER_DESKTOP_LEVEL: usize = 103;
const TIMER_DEFERRED_REFRESH: usize = 104;
const TIMER_ORGANIZER: usize = 105;
const STUDIO_CLASS: &str = "HarborDesk.Studio.WebView2.v1";
const QUICK_CENTER_CLASS: &str = "HarborDesk.QuickCenter.WebView2.v1";
const LAUNCHER_CLASS: &str = "HarborDesk.Launcher.WebView2.v1";
const TRAY_POPUP_CLASS: &str = "HarborDesk.TrayPopup.WebView2.v1";
const WM_STUDIO_NAVIGATE: u32 = 0x8000 + 77;
const WM_WIDGET_REFRESH: u32 = 0x8000 + 78;
const WM_WIDGET_SHUTDOWN: u32 = 0x8000 + 79;
const WM_STUDIO_REFRESH_STATE: u32 = 0x8000 + 80;
const WM_WIDGET_SNAP_EDGES: u32 = 0x8000 + 81;
const WM_STUDIO_DOWNLOAD_PROGRESS: u32 = 0x8000 + 82;
const WM_STUDIO_ASYNC_REPLY: u32 = 0x8000 + 83;
const WM_MOMENT_FRAME: u32 = 0x8000 + 84;
const WM_ORGANIZER_SELECT: u32 = 0x8000 + 85;
const WM_SIZING_MSG: u32 = 0x0214;
const WM_ENTERSIZEMOVE_MSG: u32 = 0x0231;
const WM_EXITSIZEMOVE_MSG: u32 = 0x0232;
const WM_MOVING_MSG: u32 = 0x0216;
const WM_GETMINMAXINFO_MSG: u32 = 0x0024;
const WM_MOVE_MSG: u32 = 0x0003;
const WM_WINDOWPOSCHANGING_MSG: u32 = 0x0046;
const WM_DROPFILES_MSG: u32 = 0x0233;

#[repr(C)]
struct RawWindowPos {
    hwnd: isize,
    hwnd_insert_after: isize,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
}

fn place_widget_desktop_level(hwnd: HWND, state_cell: &RefCell<WindowState>, desktop: Option<Desktop>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos as RawSetWindowPos, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOOWNERZORDER, SWP_NOSIZE,
    };
    let topmost = {
        let Ok(mut state) = state_cell.try_borrow_mut() else { return };
        if state.mode != SurfaceMode::Widget
            || state.session_watch.paused()
            || state.shutting_down
            || state.move_anchored
            || state.resizing
            || state.allow_z_reorder
        {
            return;
        }
        state.allow_z_reorder = true;
        state.topmost
    };
    let raw = hwnd.0 as isize;
    if let Some(desktop) = desktop {
        desktop.reconcile(raw, topmost);
    } else if !topmost {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        unsafe { RawSetWindowPos(raw, HWND_BOTTOM, 0, 0, 0, 0, flags) };
    }
    if let Ok(mut state) = state_cell.try_borrow_mut() {
        state.allow_z_reorder = false;
    }
}

fn webview_drop_paths(args: &ICoreWebView2WebMessageReceivedEventArgs) -> Result<Vec<String>, String> {
    let unavailable = "无法获取文件，请更新 WebView2 或从桌面整理列表添加";
    unsafe {
        let mut source = PWSTR::null();
        args.Source(&mut source).map_err(|_| unavailable)?;
        if CoTaskMemPWSTR::from(source).to_string() != "about:blank" {
            return Err("请从本机收纳盒添加文件".into());
        }
        let files = args.cast::<ICoreWebView2WebMessageReceivedEventArgs2>()
            .and_then(|message| message.AdditionalObjects()).map_err(|_| unavailable)?;
        let mut count = 0;
        files.Count(&mut count).map_err(|_| unavailable)?;
        crate::widget_store::check_organizer_count(count as usize)?;
        let mut paths = Vec::with_capacity(count as usize);
        for index in 0..count {
            let mut path = PWSTR::null();
            files.GetValueAtIndex(index).and_then(|object| object.cast::<ICoreWebView2File>())
                .and_then(|file| file.Path(&mut path)).map_err(|_| unavailable)?;
            paths.push(CoTaskMemPWSTR::from(path).to_string());
        }
        Ok(paths)
    }
}

fn extract_dropped_paths(hdrop: isize) -> Result<Vec<String>, String> {
    use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW};
    unsafe {
        let count = DragQueryFileW(hdrop, u32::MAX, ptr::null_mut(), 0);
        let paths = crate::widget_store::check_organizer_count(count as usize).and_then(|_| {
            (0..count).map(|index| {
                let len = DragQueryFileW(hdrop, index, ptr::null_mut(), 0);
                if !(1..32768).contains(&len) {
                    return Err("文件路径无效".into());
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                if DragQueryFileW(hdrop, index, buf.as_mut_ptr(), len + 1) != len {
                    return Err("无法读取拖入的文件".into());
                }
                String::from_utf16(&buf[..len as usize]).map_err(|_| "文件路径无效".into())
            }).collect()
        });
        DragFinish(hdrop);
        paths
    }
}

static ACTIVE_WIDGET_KEYS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn active_widgets() -> &'static Mutex<HashSet<String>> {
    ACTIVE_WIDGET_KEYS.get_or_init(|| Mutex::new(HashSet::new()))
}

static STUDIO_REFRESH_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static STUDIO_DL_PROGRESS_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

struct AsyncReply {
    hwnd_raw: isize,
    payload: serde_json::Value,
    attach_state: bool,
    invalidate_wallpapers: bool,
}

static ASYNC_REPLIES: OnceLock<Mutex<Vec<AsyncReply>>> = OnceLock::new();

fn async_replies() -> &'static Mutex<Vec<AsyncReply>> {
    ASYNC_REPLIES.get_or_init(|| Mutex::new(Vec::new()))
}

fn enqueue_async_reply(hwnd_raw: isize, payload: serde_json::Value) {
    enqueue_async_reply_opts(hwnd_raw, payload, false, false);
}

fn enqueue_async_reply_opts(
    hwnd_raw: isize,
    payload: serde_json::Value,
    attach_state: bool,
    invalidate_wallpapers: bool,
) {
    if let Ok(mut queue) = async_replies().lock() {
        queue.push(AsyncReply {
            hwnd_raw,
            payload,
            attach_state,
            invalidate_wallpapers,
        });
    }
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as *mut _)),
            WM_STUDIO_ASYNC_REPLY,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

pub fn notify_studio_state_changed() {
    if STUDIO_REFRESH_PENDING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    if !post_studio_refresh(false) {
        STUDIO_REFRESH_PENDING.store(false, std::sync::atomic::Ordering::Release);
    }
}

fn post_studio_refresh(desktop_changed: bool) -> bool {
    let mut posted = false;
    for cls in [STUDIO_CLASS, QUICK_CENTER_CLASS] {
        let cls_w = wide(cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    posted |= PostMessageW(Some(hwnd), WM_STUDIO_REFRESH_STATE, WPARAM(desktop_changed as usize), LPARAM(0)).is_ok();
                }
            }
        }
    }
    posted
}

pub(crate) fn publish_organizer_change(desktop_changed: bool) {
    for kind in all_known_widget_keys().iter().filter(|key| crate::widget_store::is_organizer_kind(key)) {
        refresh_widget(kind, false);
    }
    post_studio_refresh(desktop_changed);
}

pub fn notify_studio_download_progress() {
    if STUDIO_DL_PROGRESS_PENDING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let cls_w = wide(STUDIO_CLASS);
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
            if !hwnd.0.is_null() {
                let _ = PostMessageW(
                    Some(hwnd),
                    WM_STUDIO_DOWNLOAD_PROGRESS,
                    WPARAM(0),
                    LPARAM(0),
                );
                return;
            }
        }
    }
    STUDIO_DL_PROGRESS_PENDING.store(false, std::sync::atomic::Ordering::Release);
}

fn all_known_widget_keys() -> Vec<String> {
    let mut keys: Vec<String> = crate::widget_store::all_widget_kinds()
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let store = crate::widget_store::load();
    for b in store.organizer_boxes {
        let k = crate::widget_store::canonical_widget_key(&format!("organizer:{}", b.id));
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    if let Ok(guard) = active_widgets().lock() {
        for k in guard.iter() {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
    }
    keys
}

pub fn is_glass_widget_running(kind: &str) -> bool {
    let key = crate::widget_store::canonical_widget_key(kind);
    if let Ok(guard) = active_widgets().lock() {
        if guard.contains(&key) {
            return true;
        }
    }
    let cls = crate::widget_store::widget_window_class(&key);
    let cls_w = wide(&cls);
    unsafe {
        FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null())
            .map(|h| !h.0.is_null() && IsWindowVisible(h).as_bool())
            .unwrap_or(false)
    }
}

pub fn close_glass_widget(kind: &str) -> bool {
    let cls = crate::widget_store::widget_window_class(kind);
    let cls_w = wide(&cls);
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
            if !hwnd.0.is_null() {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                return true;
            }
        }
    }
    false
}

pub fn close_all_glass_widgets() {
    let had_organizer = is_any_organizer_running();
    for kind in all_known_widget_keys() {
        let cls = crate::widget_store::widget_window_class(&kind);
        let cls_w = wide(&cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
    if let Ok(mut guard) = active_widgets().lock() {
        guard.clear();
    }
    if had_organizer {
        let _ = crate::desktop_tools::restore_organizer_icons();
    }
    notify_studio_state_changed();
}

pub fn is_any_organizer_running() -> bool {
    if let Ok(guard) = active_widgets().lock() {
        if guard.iter().any(|k| crate::widget_store::is_organizer_kind(k)) {
            return true;
        }
    }
    for kind in all_known_widget_keys() {
        if crate::widget_store::is_organizer_kind(&kind) && is_glass_widget_running(&kind) {
            return true;
        }
    }
    false
}

pub fn close_all_organizer_widgets() -> usize {
    let mut closed = 0usize;
    for kind in all_known_widget_keys() {
        if !crate::widget_store::is_organizer_kind(&kind) {
            continue;
        }
        let cls = crate::widget_store::widget_window_class(&kind);
        let cls_w = wide(&cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    closed += 1;
                }
            }
        }
    }
    if let Ok(mut guard) = active_widgets().lock() {
        guard.retain(|k| !crate::widget_store::is_organizer_kind(k));
    }
    let _ = crate::widget_store::update(|d| {
        d.open_widgets
            .retain(|k| !crate::widget_store::is_organizer_kind(k));
    });
    notify_studio_state_changed();
    closed
}

pub fn close_all_glass_widgets_preserve_session() {
    for kind in all_known_widget_keys() {
        let cls = crate::widget_store::widget_window_class(&kind);
        let cls_w = wide(&cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() && crate::verify_running_copy(hwnd.0 as isize).is_ok() {
                    let _ = PostMessageW(Some(hwnd), WM_WIDGET_SHUTDOWN, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

fn collect_neighbor_widgets(self_hwnd: HWND) -> Vec<(HWND, crate::widget_store::SnapRect)> {
    let mut items = Vec::new();
    for kind in all_known_widget_keys() {
        let cls = crate::widget_store::widget_window_class(&kind);
        let cls_w = wide(&cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null()
                    && hwnd != self_hwnd
                    && IsWindowVisible(hwnd).as_bool()
                    && !IsIconic(hwnd).as_bool()
                {
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok()
                        && rc.right > rc.left
                        && rc.bottom > rc.top
                    {
                        items.push((
                            hwnd,
                            crate::widget_store::SnapRect::from_ltrb([
                                rc.left, rc.top, rc.right, rc.bottom,
                            ]),
                        ));
                    }
                }
            }
        }
    }
    items
}

fn widget_hwnd(kind: &str) -> Option<HWND> {
    let class = wide(&crate::widget_store::widget_window_class(kind));
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()).ok() }
}

pub(crate) fn reuse_organizer(key: &str) -> Result<bool, String> {
    let data = crate::widget_store::load();
    let id = crate::widget_store::organizer_box_id(key).ok_or("请选择收纳盒")?;
    let index = data.organizer_boxes.iter().position(|entry| entry.id == id)
        .ok_or("收纳盒已不存在，请刷新后重试")?;
    if !data.organizer_single_window {
        return Ok(false);
    }
    let Some(hwnd) = data.organizer_boxes.iter().find_map(|entry| {
        widget_hwnd(&format!("organizer:{}", entry.id))
    }) else { return Ok(false) };
    crate::verify_running_copy(hwnd.0 as isize)?;
    unsafe {
        PostMessageW(Some(hwnd), WM_ORGANIZER_SELECT, WPARAM(index), LPARAM(0))
            .map_err(|error| format!("切换收纳标签失败：{error}"))?;
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }
    Ok(true)
}

pub(crate) fn widget_bounds(kind: &str) -> Option<[i32; 4]> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(widget_hwnd(kind)?, &mut rect).ok()?; }
    Some([rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top])
}

pub(crate) fn refresh_widget(kind: &str, restore_layout: bool) {
    if let Some(hwnd) = widget_hwnd(kind) {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_WIDGET_REFRESH, WPARAM(restore_layout as usize), LPARAM(0));
        }
    }
}

pub fn broadcast_glass_widgets_refresh() {
    for kind in all_known_widget_keys() {
        refresh_widget(&kind, false);
    }
}

#[derive(Default)]
struct OrganizerWatch {
    desktop: crate::desktop_tools::organizer::DesktopWatch,
    delegated_to: Option<String>,
}

fn sync_organizer_watch(hwnd: HWND, state: &mut WindowState, payload: &serde_json::Value) {
    let enabled = state.bridge.organizer_target().is_some() && payload["organizerAutoNew"] == true;
    if enabled == state.organizer_watch.is_some() {
        return;
    }
    if enabled {
        state.organizer_watch = Some(Default::default());
        unsafe { SetTimer(Some(hwnd), TIMER_ORGANIZER, 2500, None); }
    } else {
        state.organizer_watch = None;
        unsafe { let _ = KillTimer(Some(hwnd), TIMER_ORGANIZER); }
    }
}

fn poll_organizer(hwnd: HWND, state: &mut WindowState) {
    let Some(watch) = &mut state.organizer_watch else { return };
    if let Some(kind) = &watch.delegated_to {
        if widget_hwnd(kind).is_some() {
            return;
        }
        *watch = OrganizerWatch::default();
    }
    if !watch.desktop.needs_scan() {
        return;
    }
    let store = crate::widget_store::load();
    let Some(baseline) = store.organizer_auto_new.as_ref() else { return };
    let Some((leader, kind)) = store.organizer_boxes.iter().find_map(|entry| {
        let kind = format!("organizer:{}", entry.id);
        widget_hwnd(&kind).map(|window| (window, kind))
    }) else { return };
    if leader != hwnd {
        watch.delegated_to = Some(kind);
        return;
    }
    match watch.desktop.poll(baseline) {
        Ok(true) => publish_organizer_change(true),
        Ok(false) => {}
        Err(error) => {
            harbor_app_preferences::runtime_log::error("organizer", &error);
            if let Some(view) = state.webview.as_ref() {
                post_json(view, &serde_json::json!({"type":"organizerDrop", "error":error}));
            }
        }
    }
}

fn restore_widget_layout(hwnd: HWND, state: &RefCell<WindowState>) {
    let Some((kind, topmost)) = state.try_borrow().ok().and_then(|window| {
        Some((window.widget_kind.clone()?, window.topmost))
    }) else { return };
    let data = crate::widget_store::load();
    let Some(placement) = data.placements.get(&kind) else { return };
    if placement.topmost != topmost {
        execute_window_command(hwnd, state, WindowCommand::ToggleTopmost { topmost: placement.topmost });
    }
    let (Some((left, top)), Some(width), Some(height)) = (placement.position(), placement.width, placement.height) else { return };
    let (min_width, min_height) = crate::widget_store::widget_min_size(&kind);
    let mut width = width.clamp(min_width, 1280);
    let mut height = height.clamp(min_height, 960);
    if let Some(id) = crate::widget_store::organizer_box_id(&kind) {
        let Some(item) = data.organizer_boxes.iter().find(|item| item.id == id) else { return };
        height = if item.collapsed { 50 } else { height.max(180) };
    }
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: left, y: top }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            width = width.min((work.right - work.left).max(min_width));
            height = height.min((work.bottom - work.top).max(min_height));
            let left = left.clamp(work.left, (work.right - width).max(work.left));
            let top = top.clamp(work.top, (work.bottom - height).max(work.top));
            let _ = SetWindowPos(hwnd, None, left, top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

fn page_to_code(page: &str) -> usize {
    crate::bridge::studio_page_to_code(page)
}

fn code_to_page(code: usize) -> &'static str {
    crate::bridge::studio_code_to_page(code)
}

#[derive(Clone, Debug)]
pub enum HostKind {
    Studio { initial_page: String },
    QuickCenter { anchor: Option<[i32; 4]> },
    Launcher,
    Spotlight,
    Widget { kind: String, toggle: bool },
    TrayPopup { anchor: Option<[i32; 4]> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SurfaceMode {
    Studio,
    QuickCenter,
    Launcher,
    Spotlight,
    Widget,
    TrayPopup,
}

impl SurfaceMode {
    fn uses_telemetry(self, widget: Option<&str>) -> bool {
        matches!(self, Self::Studio | Self::QuickCenter) || widget == Some("performance")
    }

    fn is_overlay(self) -> bool {
        matches!(self, Self::QuickCenter | Self::Launcher | Self::Spotlight | Self::TrayPopup)
    }
    fn is_glass_surface(self) -> bool {
        self.is_overlay() || self == Self::Widget
    }
}

struct WindowState {
    hwnd: HWND,
    mode: SurfaceMode,
    widget_kind: Option<String>,
    organizer_watch: Option<OrganizerWatch>,
    studio_minimized: bool,
    session_watch: harbor_performance_panel::SessionWatch,
    shutting_down: bool,
    topmost: bool,
    allow_z_reorder: bool,
    dark: bool,
    use_native_blur: bool,
    win10_round_clip: bool,
    created_at: Instant,
    prefs_msg: u32,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    web_msg_token: Option<i64>,
    bridge: StudioBridge,
    spectrum: Option<harbor_audio_spectrum_panel::Controller>,
    moments: Option<moments::Player>,
    spectrum_retry_after: Option<Instant>,
    spectrum_last_status: String,
    spectrum_last_gate: bool,
    spectrum_last_nonzero: bool,
    spectrum_silent_ticks: u8,
    spectrum_timer_ms: u32,
    move_anchored: bool,
    move_origin: RECT,
    move_cursor: POINT,
    resizing: bool,
    snap_state: crate::widget_store::SnapState,
    snap_self_edges: u8,
    snap_neighbors_cache: Vec<(HWND, crate::widget_store::SnapRect)>,
    snap_targets: Vec<(HWND, u8)>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn dpi_scale(hwnd: HWND) -> f32 {
    let d = unsafe { GetDpiForWindow(hwnd) };
    (d.max(96) as f32) / 96.0
}

fn px(dip: i32, scale: f32) -> i32 {
    (dip as f32 * scale).round() as i32
}

fn webview_user_data_dir() -> PathBuf {
    local_app_data_from_env()
        .unwrap_or_else(std::env::temp_dir)
        .join("HarborDesk")
        .join("WebView2Studio")
}

fn material_uses_native_blur(material: &str) -> bool {
    matches!(material.trim(), "frosted-glass" | "acrylic")
}

fn apply_surface_chrome(hwnd: HWND, mode: SurfaceMode, dark: bool, want_blur: bool) -> bool {
    let raw_hwnd = hwnd.0 as isize;
    if mode.is_glass_surface() {
        let _ = (dark, want_blur, raw_hwnd);
        // Unified Lume-style hardware per-pixel alpha transparency for all glass surfaces
        // (Widgets, QuickCenter, Launcher, TrayPopup): zero white corners, zero jagged HRGN cuts.
        let no_round: u32 = 1; // DWMWCP_DONOTROUND (CSS owns smooth anti-aliased corners)
        let no_backdrop: u32 = 1; // DWMSBT_NONE
        let full_glass = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(33),
                (&no_round as *const u32).cast(),
                size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(38),
                (&no_backdrop as *const u32).cast(),
                size_of::<u32>() as u32,
            );
            let _ = DwmExtendFrameIntoClientArea(hwnd, &full_glass);
            let _ = SetWindowRgn(hwnd, None, true);
            let alpha_rgn = CreateRectRgn(0, 0, -1, -1);
            if !alpha_rgn.is_invalid() {
                let bb = DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                    fEnable: true.into(),
                    hRgnBlur: alpha_rgn,
                    fTransitionOnMaximized: false.into(),
                };
                let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
                let _ = DeleteObject(alpha_rgn.into());
            }
        }
        false
    } else {
        let palette = resolve_theme_palette(if dark {
            harbor_app_preferences::Theme::Dark
        } else {
            harbor_app_preferences::Theme::Light
        });
        ui_kit::apply_window_chrome(raw_hwnd, palette);
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        unsafe {
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
        false
    }
}

fn apply_round_rgn(hwnd: HWND, radius_dip: i32) {
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_ok() {
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);
            let r = px(radius_dip, dpi_scale(hwnd));
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r * 2, r * 2);
            if !rgn.is_invalid() {
                let _ = SetWindowRgn(hwnd, Some(rgn), true);
            }
        }
    }
}

fn sync_webview_background(controller: &ICoreWebView2Controller, mode: SurfaceMode, dark: bool) {
    if matches!(mode, SurfaceMode::Studio | SurfaceMode::QuickCenter | SurfaceMode::Launcher | SurfaceMode::Spotlight) {
        let zoom = f64::from(harbor_app_preferences::load_from_env().interface_scale) / 100.0;
        unsafe { let _ = controller.SetZoomFactor(zoom); }
    }
    if let Ok(c2) = controller.cast::<ICoreWebView2Controller2>() {
        let color = if mode.is_glass_surface() {
            COREWEBVIEW2_COLOR {
                A: 0,
                R: 0,
                G: 0,
                B: 0,
            }
        } else if dark {
            COREWEBVIEW2_COLOR {
                A: 255,
                R: 18,
                G: 18,
                B: 20,
            }
        } else {
            COREWEBVIEW2_COLOR {
                A: 255,
                R: 245,
                G: 245,
                B: 247,
            }
        };
        unsafe {
            let _ = c2.SetDefaultBackgroundColor(color);
        }
    }
}

fn post_json(webview: &ICoreWebView2, value: &serde_json::Value) {
    if let Ok(text) = serde_json::to_string(value) {
        let w = CoTaskMemPWSTR::from(text.as_str());
        unsafe {
            let _ = webview.PostWebMessageAsJson(*w.as_ref().as_pcwstr());
        }
    }
}

fn notify_widget_snap_edges(target: HWND, edges: u8, linger: bool) {
    let flags = (edges as usize) | if linger { 0x100 } else { 0 };
    unsafe {
        let _ = PostMessageW(Some(target), WM_WIDGET_SNAP_EDGES, WPARAM(flags), LPARAM(0));
    }
}

fn publish_snap_edges(st: &mut WindowState, linger: bool) {
    let (self_edges, idx_edges) = crate::widget_store::snap_edges_from_state(&st.snap_state);
    let mut next: Vec<(HWND, u8)> = Vec::with_capacity(idx_edges.len());
    for (idx, edge) in idx_edges {
        if let Some((target_hwnd, _)) = st.snap_neighbors_cache.get(idx) {
            next.push((*target_hwnd, edge));
        }
    }
    for (old_hwnd, _) in &st.snap_targets {
        if !next.iter().any(|(h, _)| h == old_hwnd) {
            notify_widget_snap_edges(*old_hwnd, 0, false);
        }
    }
    for (new_hwnd, new_edge) in &next {
        let changed = !st
            .snap_targets
            .iter()
            .any(|(h, e)| h == new_hwnd && e == new_edge);
        if changed || linger {
            notify_widget_snap_edges(*new_hwnd, *new_edge, linger);
        }
    }
    if self_edges != st.snap_self_edges || (linger && self_edges != 0) {
        st.snap_self_edges = self_edges;
        if let Some(wv) = st.webview.as_ref() {
            post_json(
                wv,
                &serde_json::json!({
                    "type": "snapEdges",
                    "edges": self_edges,
                    "linger": linger,
                }),
            );
        }
    }
    st.snap_targets = next;
}

fn clear_snap_highlights(st: &mut WindowState, linger: bool) {
    for (target_hwnd, edge) in &st.snap_targets {
        notify_widget_snap_edges(*target_hwnd, if linger { *edge } else { 0 }, linger);
    }
    let prev_self = st.snap_self_edges;
    st.snap_state = crate::widget_store::SnapState::default();
    st.snap_targets.clear();
    st.snap_neighbors_cache.clear();
    st.snap_self_edges = 0;
    if prev_self != 0 {
        if let Some(wv) = st.webview.as_ref() {
            post_json(
                wv,
                &serde_json::json!({
                    "type": "snapEdges",
                    "edges": if linger { prev_self } else { 0 },
                    "linger": linger,
                }),
            );
        }
    }
}

fn execute_window_command(hwnd: HWND, state_cell: &RefCell<WindowState>, cmd: WindowCommand) {
    unsafe {
        match cmd {
            WindowCommand::Minimize => {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
            WindowCommand::MaximizeToggle => {
                let is_overlay = state_cell
                    .try_borrow()
                    .map(|s| s.mode.is_overlay())
                    .unwrap_or(true);
                if !is_overlay {
                    if IsZoomed(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    } else {
                        let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                    }
                }
            }
            WindowCommand::Close => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            WindowCommand::StartDrag => {
                let is_overlay = state_cell
                    .try_borrow()
                    .map(|s| s.mode.is_overlay())
                    .unwrap_or(true);
                if !is_overlay {
                    let _ = ReleaseCapture();
                    let _ = SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        Some(WPARAM(HTCAPTION as usize)),
                        Some(LPARAM(0)),
                    );
                }
            }
            WindowCommand::StartResize { hit } => {
                let is_overlay = state_cell
                    .try_borrow()
                    .map(|s| s.mode.is_overlay())
                    .unwrap_or(true);
                if !is_overlay {
                    let _ = ReleaseCapture();
                    let _ = SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        Some(WPARAM(hit)),
                        Some(LPARAM(0)),
                    );
                }
            }
            WindowCommand::ToggleTopmost { topmost } => {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    st.topmost = topmost;
                    st.allow_z_reorder = true;
                }
                let insert_after = if topmost {
                    HWND(-1isize as *mut core::ffi::c_void)
                } else {
                    HWND(-2isize as *mut core::ffi::c_void)
                };
                let _ = SetWindowPos(
                    hwnd,
                    Some(insert_after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    st.allow_z_reorder = false;
                }
                if !topmost {
                    place_widget_desktop_level(hwnd, state_cell, Desktop::foreground());
                }
            }
            WindowCommand::ResizeWidget { width, height } => {
                let mut rc = RECT::default();
                if GetWindowRect(hwnd, &mut rc).is_ok() {
                    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    let (nx, ny) = if GetMonitorInfoW(mon, &mut mi).as_bool() {
                        let work = mi.rcWork;
                        let max_x = (work.right - width - 8).max(work.left + 8);
                        let max_y = (work.bottom - height - 8).max(work.top + 8);
                        (rc.left.clamp(work.left + 8, max_x), rc.top.clamp(work.top + 8, max_y))
                    } else {
                        (rc.left, rc.top)
                    };
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        nx,
                        ny,
                        width,
                        height,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                    let (dark, blur) = state_cell
                        .try_borrow()
                        .map(|s| (s.dark, s.use_native_blur))
                        .unwrap_or((true, false));
                    let clip = apply_surface_chrome(hwnd, SurfaceMode::Widget, dark, blur);
                    if let Ok(mut st) = state_cell.try_borrow_mut() {
                        st.win10_round_clip = clip;
                    }
                }
            }
            WindowCommand::SyncTheme { dark } => {
                let extracted = state_cell.try_borrow_mut().ok().map(|mut st| {
                    st.dark = dark;
                    (st.mode, st.use_native_blur, st.controller.clone())
                });
                if let Some((mode, blur, ctrl)) = extracted {
                    let clip = apply_surface_chrome(hwnd, mode, dark, blur);
                    if let Ok(mut st) = state_cell.try_borrow_mut() {
                        st.win10_round_clip = clip;
                    }
                    if let Some(ctrl) = ctrl.as_ref() {
                        sync_webview_background(ctrl, mode, dark);
                    }
                }
            }
            WindowCommand::SyncMaterial { blur } => {
                let extracted = state_cell.try_borrow_mut().ok().map(|mut st| {
                    st.use_native_blur = blur;
                    (st.mode, st.dark)
                });
                if let Some((mode, dark)) = extracted {
                    let clip = apply_surface_chrome(hwnd, mode, dark, blur);
                    if let Ok(mut st) = state_cell.try_borrow_mut() {
                        st.win10_round_clip = clip;
                    }
                }
            }
            WindowCommand::SetSpectrumGate { enabled } => {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    if let Some(sp) = st.spectrum.as_mut() {
                        sp.set_music_gate_enabled(enabled);
                    }
                }
            }
            WindowCommand::SelectMoment { index, ticket, size } => {
                moments::select(state_cell, index, ticket, size);
            }
            WindowCommand::PauseMoment { ticket, paused } => {
                if let Ok(state) = state_cell.try_borrow() {
                    if let Some(player) = &state.moments { player.pause(ticket, paused); }
                }
            }
        }
    }
}

fn surface_size(work: RECT, width: i32, height: i32, margin: i32) -> (i32, i32) {
    let mut dpi_x = 96;
    let mut dpi_y = 96;
    unsafe {
        let center = POINT { x: (work.left + work.right) / 2, y: (work.top + work.bottom) / 2 };
        let monitor = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    }
    let prefs = harbor_app_preferences::load_from_env();
    let scale = harbor_app_preferences::runtime::effective_dpi_scale(dpi_x, prefs.interface_scale);
    (
        px(width, scale).min((work.right - work.left - margin * 2).max(1)),
        px(height, scale).min((work.bottom - work.top - margin * 2).max(1)),
    )
}

fn compute_initial_rect(kind: &HostKind) -> (i32, i32, i32, i32) {
    unsafe {
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work as *mut RECT).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if work.right <= work.left || work.bottom <= work.top {
            work = RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            };
        }
        match kind {
            HostKind::Studio { .. } => {
                let (w, h) = surface_size(work, 1180, 750, 24);
                let x = work.left + ((work.right - work.left) - w) / 2;
                let y = work.top + ((work.bottom - work.top) - h) / 2;
                (x, y, w, h)
            }
            HostKind::QuickCenter { anchor } => {
                if let Some([al, at, ar, ab]) = *anchor {
                    let pt = POINT {
                        x: (al + ar) / 2,
                        y: (at + ab) / 2,
                    };
                    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(mon, &mut mi).as_bool() {
                        work = mi.rcWork;
                    }
                    let margin = 12;
                    let (w, h) = surface_size(work, 396, 828, margin);
                    let cx = (al + ar) / 2;
                    let mut x = cx - w / 2;
                    x = x.clamp(work.left + margin, (work.right - w - margin).max(work.left + margin));
                    let above_y = at - h - margin;
                    let below_y = ab + margin;
                    let y = if above_y >= work.top + margin {
                        above_y
                    } else if below_y + h <= work.bottom - margin {
                        below_y
                    } else {
                        (work.bottom - h - margin).max(work.top + margin)
                    };
                    (x, y, w, h)
                } else {
                    let margin = 16;
                    let (w, h) = surface_size(work, 396, 828, margin);
                    let x = (work.right - w - margin).max(work.left + margin);
                    let y = (work.bottom - h - margin).max(work.top + margin);
                    (x, y, w, h)
                }
            }
            HostKind::Spotlight => {
                let (width, height) = surface_size(work, 656, 454, 16);
                let left = work.left + (work.right - work.left - width) / 2;
                let top = work.top + (work.bottom - work.top - height) / 3;
                (left, top, width, height)
            }
            HostKind::Launcher => {
                let (w, h) = surface_size(work, 920, 620, 32);
                let x = work.left + ((work.right - work.left) - w) / 2;
                let y = work.top + ((work.bottom - work.top) - h) / 2 - 12;
                (x, y.max(work.top + 16), w, h)
            }
            HostKind::Widget { kind, .. } => {
                let saved = crate::widget_store::get_placement(kind);
                let position = saved.position();
                if let Some((left, top)) = position {
                    let monitor = MonitorFromPoint(POINT { x: left, y: top }, MONITOR_DEFAULTTONEAREST);
                    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                    if GetMonitorInfoW(monitor, &mut info).as_bool() {
                        work = info.rcWork;
                    }
                }
                let (def_w, def_h) = crate::widget_store::widget_scaled_size(kind, saved.scale_percent);
                let (min_w, min_h) = crate::widget_store::widget_min_size(kind);
                let w = saved.width.unwrap_or(def_w).clamp(min_w, (work.right - work.left - 24).max(min_w));
                let org_collapsed = crate::widget_store::organizer_box_id(kind)
                    .and_then(|bid| {
                        crate::widget_store::load()
                            .organizer_boxes
                            .into_iter()
                            .find(|b| b.id == bid)
                    })
                    .map(|b| b.collapsed)
                    .unwrap_or(false);
                let h = if org_collapsed {
                    50
                } else {
                    let effective_min_h = if crate::widget_store::is_organizer_kind(kind) {
                        180
                    } else {
                        min_h
                    };
                    let raw_h = saved.height.filter(|&v| v >= effective_min_h).unwrap_or(def_h);
                    raw_h.clamp(effective_min_h, (work.bottom - work.top - 24).max(effective_min_h))
                };
                let (dx, dy) = crate::widget_store::widget_default_slot_offset(kind);
                let (raw_x, raw_y) = position.unwrap_or((work.left + dx, work.top + dy));
                let max_x = (work.right - w - 12).max(work.left + 12);
                let max_y = (work.bottom - h - 12).max(work.top + 12);
                (
                    raw_x.clamp(work.left + 12, max_x),
                    raw_y.clamp(work.top + 12, max_y),
                    w,
                    h,
                )
            }
            HostKind::TrayPopup { anchor } => {
                let w = 368;
                let h = 412.min((work.bottom - work.top - 28).max(320));
                if let Some([al, at, ar, ab]) = *anchor {
                    let pt = POINT {
                        x: (al + ar) / 2,
                        y: (at + ab) / 2,
                    };
                    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(mon, &mut mi).as_bool() {
                        work = mi.rcWork;
                    }
                    let margin = 12;
                    let x = ((al + ar) / 2 - w / 2)
                        .clamp(work.left + margin, (work.right - w - margin).max(work.left + margin));
                    let above_y = at - h - margin;
                    let below_y = ab + margin;
                    let y = if above_y >= work.top + margin {
                        above_y
                    } else if below_y + h <= work.bottom - margin {
                        below_y
                    } else {
                        (work.bottom - h - margin).max(work.top + margin)
                    };
                    (x, y, w, h)
                } else {
                    let margin = 16;
                    (
                        (work.right - w - margin).max(work.left + margin),
                        (work.bottom - h - margin).max(work.top + margin),
                        w,
                        h,
                    )
                }
            }
        }
    }
}

fn manages_desktop(mode: SurfaceMode) -> bool {
    let owner = mode == SurfaceMode::Studio
        || (mode == SurfaceMode::QuickCenter
            && unsafe { FindWindowW(PCWSTR(wide(STUDIO_CLASS).as_ptr()), PCWSTR::null()).is_err() });
    owner && !crate::bridge::is_dock_running()
}

fn session_surface(hwnd: HWND) -> Option<SurfaceMode> {
    let mut class = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    match String::from_utf16_lossy(&class[..len]).as_str() {
        STUDIO_CLASS => Some(SurfaceMode::Studio),
        QUICK_CENTER_CLASS => Some(SurfaceMode::QuickCenter),
        _ => None,
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<WindowState>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state_cell = &*ptr;

    if matches!(msg, WM_QUERYENDSESSION | WM_ENDSESSION) {
        if let Some(mode) = session_surface(hwnd).filter(|mode| manages_desktop(*mode)) {
            return LRESULT(crate::desktop_tools::session::handle(
                hwnd.0 as isize, msg, wparam.0 != 0, mode == SurfaceMode::Studio,
            ));
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    use crate::desktop_tools::icon_policy;
    if msg == icon_policy::CLICK || (msg == WM_TIMER && wparam.0 == icon_policy::IDLE_TIMER) {
        if crate::bridge::is_dock_running() {
            icon_policy::stop(hwnd.0 as isize);
        } else if msg == icon_policy::CLICK {
            icon_policy::click(wparam.0, lparam.0);
        } else {
            icon_policy::idle();
        }
        return LRESULT(0);
    }

    let prefs_msg = state_cell.try_borrow().map(|s| s.prefs_msg).unwrap_or(0);
    if prefs_msg != 0 && msg == prefs_msg {
        let extracted = state_cell.try_borrow_mut().ok().map(|mut st| {
            let theme_id = load_studio_theme_id();
            st.dark = find_studio_theme(&theme_id).dark;
            let payload = if st.mode == SurfaceMode::Spotlight {
                st.bridge.spotlight_init_json()
            } else if st.mode == SurfaceMode::Launcher {
                st.bridge.launcher_init_json()
            } else if st.mode == SurfaceMode::Widget {
                let p = st.bridge.widget_refresh_json();
                if let Some(m) = p.get("material").and_then(|v| v.as_str()) {
                    st.use_native_blur = material_uses_native_blur(m);
                }
                p
            } else {
                st.bridge.full_state_json()
            };
            (
                st.mode,
                st.dark,
                st.use_native_blur,
                st.controller.clone(),
                st.webview.clone(),
                payload,
            )
        });
        if let Some((mode, dark, blur, ctrl, wv, payload)) = extracted {
            let clip = apply_surface_chrome(hwnd, mode, dark, blur);
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                st.win10_round_clip = clip;
            }
            if let Some(ctrl) = ctrl.as_ref() {
                sync_webview_background(ctrl, mode, dark);
            }
            if let Some(wv) = wv.as_ref() {
                post_json(wv, &payload);
            }
        }
        return LRESULT(0);
    }

    match msg {
        WM_GETMINMAXINFO_MSG => {
            if lparam.0 != 0 {
                #[repr(C)]
                struct MinMaxInfo {
                    reserved: POINT,
                    max_size: POINT,
                    max_pos: POINT,
                    min_track: POINT,
                    max_track: POINT,
                }
                let info = &mut *(lparam.0 as *mut MinMaxInfo);
                if let Ok(st) = state_cell.try_borrow() {
                    match st.mode {
                        SurfaceMode::Widget => {
                            let (mw, mh) = st
                                .widget_kind
                                .as_deref()
                                .map(|k| {
                                    let (w, h) = crate::widget_store::widget_min_size(k);
                                    if let Some(bid) = crate::widget_store::organizer_box_id(k) {
                                        let collapsed = crate::widget_store::load()
                                            .organizer_boxes
                                            .iter()
                                            .find(|b| b.id == bid)
                                            .map(|b| b.collapsed)
                                            .unwrap_or(false);
                                        return (w, if collapsed { 46 } else { 180 });
                                    }
                                    (w, h)
                                })
                                .unwrap_or((236, 160));
                            let s = dpi_scale(hwnd);
                            info.min_track.x = px(mw, s);
                            info.min_track.y = px(mh, s);
                        }
                        SurfaceMode::Studio => {
                            let s = dpi_scale(hwnd);
                            info.min_track.x = px(820, s);
                            info.min_track.y = px(540, s);
                        }
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCHITTEST => {
            let is_overlay = state_cell
                .try_borrow()
                .map(|s| s.mode.is_overlay())
                .unwrap_or(true);
            if is_overlay || IsZoomed(hwnd).as_bool() {
                return LRESULT(HTCLIENT as isize);
            }
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let b = px(7, dpi_scale(hwnd));
            let left = pt.x < b;
            let right = pt.x >= rc.right - b;
            let top = pt.y < b;
            let bottom = pt.y >= rc.bottom - b;
            let hit = match (left, right, top, bottom) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (true, _, _, _) => HTLEFT,
                (_, true, _, _) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => HTCLIENT,
            };
            LRESULT(hit as isize)
        }
        WM_ERASEBKGND => {
            let (is_glass, dark) = state_cell
                .try_borrow()
                .map(|st| (st.mode.is_glass_surface(), st.dark))
                .unwrap_or((true, true));
            if is_glass {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as _);
                let black = HBRUSH(GetStockObject(BLACK_BRUSH).0);
                FillRect(hdc, &rc, black);
                return LRESULT(1);
            }
            let color = if dark { 0x00141212u32 } else { 0x00F7F5F5u32 };
            let brush: HBRUSH = CreateSolidBrush(windows::Win32::Foundation::COLORREF(color));
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as _);
            FillRect(hdc, &rc, brush);
            let _ = DeleteObject(brush.into());
            LRESULT(1)
        }
        WM_SYSCOMMAND if wparam.0 as u32 & 0xfff0 == SC_MINIMIZE
            && state_cell.try_borrow().is_ok_and(|state| state.mode == SurfaceMode::Widget) => LRESULT(0),
        _ if msg == WM_SHOWWINDOW || harbor_performance_panel::session_message(msg, wparam.0) => {
            if let Ok(mut state) = state_cell.try_borrow_mut() {
                if msg != WM_SHOWWINDOW {
                    if let Some(paused) = state.session_watch.update(msg, wparam.0, lparam.0) {
                        if state.mode.uses_telemetry(state.widget_kind.as_deref()) {
                            if paused {
                                let _ = KillTimer(Some(hwnd), TIMER_TELEMETRY);
                            } else {
                                let _ = SetTimer(Some(hwnd), TIMER_TELEMETRY, 1200, None);
                            }
                        }
                        if state.mode == SurfaceMode::Widget {
                            if paused {
                                let _ = KillTimer(Some(hwnd), TIMER_DESKTOP_LEVEL);
                                let _ = KillTimer(Some(hwnd), TIMER_SPECTRUM);
                                if let Some(spectrum) = state.spectrum.as_mut() {
                                    let _ = spectrum.stop(harbor_audio_spectrum_panel::StopReason::Paused);
                                }
                            } else {
                                let _ = SetTimer(Some(hwnd), TIMER_DESKTOP_LEVEL, 450, None);
                                if let Some(spectrum) = state.spectrum.as_mut() {
                                    let _ = spectrum.start();
                                    state.spectrum_timer_ms = 33;
                                    let _ = SetTimer(Some(hwnd), TIMER_SPECTRUM, 33, None);
                                }
                            }
                        }
                    }
                }
                let shown = if msg == WM_SHOWWINDOW { wparam.0 != 0 } else { IsWindowVisible(hwnd).as_bool() };
                let active = state.mode.uses_telemetry(state.widget_kind.as_deref())
                    && shown && !state.session_watch.paused() && !IsIconic(hwnd).as_bool();
                state.bridge.set_telemetry_active(active);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            let minimized = IsIconic(hwnd).as_bool();
            let mut changed = None;
            if let Ok(mut state) = state_cell.try_borrow_mut() {
                let active = state.mode.uses_telemetry(state.widget_kind.as_deref())
                    && !state.session_watch.paused() && IsWindowVisible(hwnd).as_bool() && !minimized;
                state.bridge.set_telemetry_active(active);
                if state.mode == SurfaceMode::Widget && minimized {
                    return LRESULT(0);
                }
                if state.mode == SurfaceMode::Studio && minimized != state.studio_minimized {
                    state.studio_minimized = minimized;
                    changed = state.controller.clone().zip(state.webview.clone());
                }
            }
            if let Some((controller, view)) = changed {
                let _ = controller.SetIsVisible(!minimized);
                if let Ok(target) = view.cast::<ICoreWebView2_19>() {
                    let _ = target.SetMemoryUsageTargetLevel(if minimized {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                    } else {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                    });
                }
                if minimized { return LRESULT(0); }
            }
            if let Ok(st) = state_cell.try_borrow() {
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    if let Some(ctrl) = st.controller.as_ref() {
                        let _ = ctrl.SetBounds(rc);
                    }
                }
                if st.win10_round_clip {
                    apply_round_rgn(hwnd, 22);
                }
            }
            LRESULT(0)
        }
        WM_MOVE_MSG => {
            if let Ok(st) = state_cell.try_borrow() {
                if let Some(ctrl) = st.controller.as_ref() {
                    let _ = ctrl.NotifyParentWindowPositionChanged();
                }
            }
            LRESULT(0)
        }
        WM_WINDOWPOSCHANGING_MSG => {
            if lparam.0 != 0 {
                if let Ok(st) = state_cell.try_borrow() {
                    if st.mode == SurfaceMode::Widget && !st.topmost && !st.allow_z_reorder {
                        let pos = &mut *(lparam.0 as *mut RawWindowPos);
                        pos.flags |= SWP_NOZORDER.0;
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DROPFILES_MSG => {
            let paths = extract_dropped_paths(wparam.0 as isize);
            let target = state_cell.try_borrow().ok().and_then(|state| {
                Some((state.bridge.organizer_target()?.to_owned(), state.webview.clone()))
            });
            if let Some((box_id, view)) = target {
                let mut result = crate::bridge::organizer_drop_result(serde_json::Value::Null, &box_id, paths);
                if let Some(view) = view {
                    result["type"] = "organizerDrop".into();
                    post_json(&view, &result);
                }
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            harbor_app_preferences::display::invalidate();
            if state_cell.try_borrow().is_ok_and(|state| state.mode == SurfaceMode::Widget) {
                let _ = PostMessageW(Some(hwnd), WM_WIDGET_REFRESH, WPARAM(1), LPARAM(0));
            }
            if state_cell.try_borrow().is_ok_and(|state| state.mode == SurfaceMode::Studio) {
                let _ = PostMessageW(Some(hwnd), WM_STUDIO_REFRESH_STATE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = lparam.0 as *const RECT;
            if !suggested.is_null() {
                let r = *suggested;
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ORGANIZER {
                if let Ok(mut state) = state_cell.try_borrow_mut() {
                    if !state.session_watch.paused() && !state.shutting_down {
                        poll_organizer(hwnd, &mut state);
                    }
                }
            } else if wparam.0 == TIMER_DESKTOP_LEVEL {
                if let Some(desktop) = Desktop::for_surface(hwnd.0 as isize) {
                    place_widget_desktop_level(hwnd, state_cell, Some(desktop));
                }
            } else if wparam.0 == TIMER_TELEMETRY {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    let visible = !st.session_watch.paused() && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool();
                    st.bridge.set_telemetry_active(visible);
                    if st.session_watch.paused() {
                        return LRESULT(0);
                    }
                    if st.mode == SurfaceMode::Studio {
                        if crate::bridge::is_dock_running() {
                            icon_policy::stop(hwnd.0 as isize);
                        } else {
                            crate::desktop_tools::keep_taskbar_effect_alive();
                            icon_policy::refresh(hwnd.0 as isize);
                        }
                    }
                    if !visible {
                        return LRESULT(0);
                    }
                    let t = st.bridge.poll_telemetry();
                    let msg_json = serde_json::json!({
                        "type": "telemetry",
                        "telemetry": t,
                    });
                    if let Some(wv) = st.webview.as_ref() {
                        post_json(wv, &msg_json);
                    }
                }
            } else if wparam.0 == TIMER_SPECTRUM {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    if st.session_watch.paused() { return LRESULT(0); }
                    let mut frame_json = None;
                    let mut need_retry = false;
                    let mut next_interval_ms: Option<u32> = None;
                    let polled = if let Some(sp) = st.spectrum.as_mut() {
                        sp.poll();
                        let snap = sp.snapshot().clone();
                        let gate = sp.music_gate_enabled();
                        Some((snap, gate))
                    } else {
                        None
                    };
                    if let Some((snap, gate)) = polled {
                        let prev_status = st.spectrum_last_status.clone();
                        let prev_gate = st.spectrum_last_gate;
                        let prev_nonzero = st.spectrum_last_nonzero;
                        let status_str = match snap.status {
                            harbor_audio_spectrum_panel::Status::Listening => "listening",
                            harbor_audio_spectrum_panel::Status::Silent => "silent",
                            harbor_audio_spectrum_panel::Status::Gated => "gated",
                            harbor_audio_spectrum_panel::Status::Starting => "starting",
                            harbor_audio_spectrum_panel::Status::Failed(
                                harbor_audio_spectrum_panel::CaptureError::DeviceChanged,
                            ) => {
                                need_retry = true;
                                "reconnecting"
                            }
                            harbor_audio_spectrum_panel::Status::Failed(_) => "failed",
                            _ => "idle",
                        };
                        let is_active = snap.levels.iter().any(|&v| v > 0.004);
                        let status_changed = status_str != prev_status || gate != prev_gate;
                        let should_post = status_changed || is_active || prev_nonzero;
                        if is_active {
                            st.spectrum_silent_ticks = 0;
                            if st.spectrum_timer_ms != 33 {
                                next_interval_ms = Some(33);
                            }
                        } else if matches!(status_str, "silent" | "gated" | "idle") {
                            st.spectrum_silent_ticks = st.spectrum_silent_ticks.saturating_add(1);
                            if st.spectrum_silent_ticks >= 15 && st.spectrum_timer_ms != 120 {
                                next_interval_ms = Some(120);
                            }
                        } else {
                            st.spectrum_silent_ticks = 0;
                            if st.spectrum_timer_ms != 66 {
                                next_interval_ms = Some(66);
                            }
                        }
                        st.spectrum_last_status = status_str.to_string();
                        st.spectrum_last_gate = gate;
                        st.spectrum_last_nonzero = is_active;
                        if should_post {
                            let (sample_rate, channels) = snap
                                .format
                                .map(|f| (f.sample_rate, f.channels))
                                .unwrap_or((0, 0));
                            frame_json = Some(serde_json::json!({
                                "type": "spectrumFrame",
                                "status": status_str,
                                "levels": snap.levels.as_slice(),
                                "sampleRate": sample_rate,
                                "channels": channels,
                                "gate": gate,
                            }));
                        }
                    }
                    if let Some(ms) = next_interval_ms {
                        st.spectrum_timer_ms = ms;
                        let _ = SetTimer(Some(hwnd), TIMER_SPECTRUM, ms, None);
                    }
                    if need_retry {
                        let now = Instant::now();
                        let can_try = st
                            .spectrum_retry_after
                            .map(|t| now >= t)
                            .unwrap_or(true);
                        if can_try {
                            st.spectrum_retry_after = Some(now + Duration::from_secs(2));
                            if let Some(sp) = st.spectrum.as_mut() {
                                let _ = sp.start();
                            }
                        }
                    }
                    if let (Some(wv), Some(msg_json)) = (st.webview.as_ref(), frame_json) {
                        post_json(wv, &msg_json);
                    }
                }
            } else if wparam.0 == TIMER_DEFERRED_REFRESH {
                let _ = KillTimer(Some(hwnd), TIMER_DEFERRED_REFRESH);
                if STUDIO_REFRESH_PENDING.load(std::sync::atomic::Ordering::Acquire) {
                    let _ = PostMessageW(Some(hwnd), WM_STUDIO_REFRESH_STATE, WPARAM(1), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        WM_STUDIO_NAVIGATE => {
            let page = code_to_page(wparam.0);
            if let Ok(st) = state_cell.try_borrow() {
                if let Some(wv) = st.webview.as_ref() {
                    post_json(
                        wv,
                        &serde_json::json!({
                            "type": "navigate",
                            "page": page,
                        }),
                    );
                }
            }
            LRESULT(0)
        }
        WM_MOMENT_FRAME => {
            moments::present(state_cell);
            LRESULT(0)
        }
        WM_ORGANIZER_SELECT => {
            let data = crate::widget_store::load();
            if let Some(entry) = data.organizer_boxes.get(wparam.0).filter(|_| data.organizer_single_window) {
                let selected = state_cell.try_borrow_mut().ok().and_then(|mut state| {
                    let mut payload = state.bridge.select_organizer_box(&entry.id)?;
                    payload["selectTab"] = true.into();
                    Some((state.webview.clone()?, payload))
                });
                if let Some((view, payload)) = selected {
                    post_json(&view, &payload);
                }
            }
            LRESULT(0)
        }
        WM_WIDGET_REFRESH => {
            if wparam.0 == 1 {
                restore_widget_layout(hwnd, state_cell);
            }
            let theme_id = load_studio_theme_id();
            let dark = find_studio_theme(&theme_id).dark;
            let extracted = state_cell.try_borrow_mut().ok().map(|mut st| {
                st.dark = dark;
                let payload = st.bridge.widget_refresh_json();
                sync_organizer_watch(hwnd, &mut st, &payload);
                if let Some(m) = payload.get("material").and_then(|v| v.as_str()) {
                    st.use_native_blur = material_uses_native_blur(m);
                }
                (st.mode, st.use_native_blur, st.controller.clone(), st.webview.clone(), payload)
            });
            if let Some((mode, blur, ctrl, wv, payload)) = extracted {
                let clip = apply_surface_chrome(hwnd, mode, dark, blur);
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    st.win10_round_clip = clip;
                }
                if let Some(ctrl) = ctrl.as_ref() {
                    sync_webview_background(ctrl, mode, dark);
                }
                if let Some(wv) = wv.as_ref() {
                    post_json(wv, &payload);
                }
            }
            LRESULT(0)
        }
        WM_STUDIO_REFRESH_STATE => {
            match state_cell.try_borrow_mut() {
                Ok(mut st) => {
                    STUDIO_REFRESH_PENDING.store(false, std::sync::atomic::Ordering::Release);
                    if matches!(st.mode, SurfaceMode::Studio | SurfaceMode::QuickCenter) {
                        st.bridge.invalidate_volatile_caches(wparam.0 != 0);
                        let payload = st.bridge.full_state_json();
                        if let Some(wv) = st.webview.clone() {
                            post_json(&wv, &payload);
                        }
                    }
                }
                Err(_) => {
                    STUDIO_REFRESH_PENDING.store(true, std::sync::atomic::Ordering::Release);
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_DEFERRED_REFRESH, 60, None);
                    }
                }
            }
            LRESULT(0)
        }
        WM_STUDIO_DOWNLOAD_PROGRESS => {
            STUDIO_DL_PROGRESS_PENDING.store(false, std::sync::atomic::Ordering::Release);
            if let Ok(st) = state_cell.try_borrow() {
                if st.mode == SurfaceMode::Studio {
                    if let Some(wv) = st.webview.as_ref() {
                        let payload = crate::wallpaper_online::download_progress_payload_json();
                        post_json(wv, &payload);
                    }
                }
            }
            LRESULT(0)
        }
        WM_STUDIO_ASYNC_REPLY => {
            let hwnd_raw = hwnd.0 as isize;
            let replies: Vec<AsyncReply> = async_replies()
                .lock()
                .map(|mut q| {
                    let mut mine = Vec::new();
                    let mut rest = Vec::new();
                    for item in q.drain(..) {
                        if item.hwnd_raw == hwnd_raw {
                            mine.push(item);
                        } else {
                            rest.push(item);
                        }
                    }
                    *q = rest;
                    mine
                })
                .unwrap_or_default();
            if !replies.is_empty() {
                let Ok(mut state) = state_cell.try_borrow_mut() else {
                    if let Ok(mut queue) = async_replies().lock() {
                        queue.extend(replies);
                    }
                    let _ = PostMessageW(Some(hwnd), WM_STUDIO_ASYNC_REPLY, WPARAM(0), LPARAM(0));
                    return LRESULT(0);
                };
                if replies.iter().any(|item| item.invalidate_wallpapers) {
                    state.bridge.invalidate_wallpaper_cache();
                }
                let shared_state = replies.iter().any(|item| item.attach_state)
                    .then(|| state.bridge.full_state_json());
                let view = state.webview.clone();
                drop(state);
                if let Some(view) = view {
                    for mut item in replies {
                        if item.attach_state {
                            if let (Some(object), Some(payload)) =
                                (item.payload.as_object_mut(), shared_state.as_ref())
                            {
                                object.insert("state".to_string(), payload.clone());
                            }
                        }
                        post_json(&view, &item.payload);
                    }
                }
            }
            LRESULT(0)
        }
        WM_WIDGET_SNAP_EDGES => {
            let edges = (wparam.0 & 0x0F) as u8;
            let linger = (wparam.0 & 0x100) != 0;
            if let Ok(st) = state_cell.try_borrow() {
                if let Some(wv) = st.webview.as_ref() {
                    post_json(
                        wv,
                        &serde_json::json!({
                            "type": "snapEdges",
                            "edges": edges,
                            "linger": linger,
                        }),
                    );
                }
            }
            LRESULT(0)
        }
        WM_ENTERSIZEMOVE_MSG => {
            let is_widget = state_cell
                .try_borrow()
                .map(|st| st.widget_kind.is_some())
                .unwrap_or(false);
            if is_widget {
                let mut origin = RECT::default();
                let mut cursor = POINT::default();
                let anchored =
                    GetWindowRect(hwnd, &mut origin).is_ok() && GetCursorPos(&mut cursor).is_ok();
                let neighbors = collect_neighbor_widgets(hwnd);
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    clear_snap_highlights(&mut st, false);
                    st.move_anchored = anchored;
                    st.move_origin = origin;
                    st.move_cursor = cursor;
                    st.resizing = false;
                    st.snap_neighbors_cache = neighbors;
                }
            }
            LRESULT(0)
        }
        WM_MOVING_MSG => {
            if lparam.0 != 0 {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    if st.widget_kind.is_some() {
                        let rc = &mut *(lparam.0 as *mut RECT);
                        let w = (rc.right - rc.left).max(120);
                        let h = (rc.bottom - rc.top).max(80);
                        let mut cursor = POINT::default();
                        if st.move_anchored && GetCursorPos(&mut cursor).is_ok() {
                            rc.left = st.move_origin.left + (cursor.x - st.move_cursor.x);
                            rc.top = st.move_origin.top + (cursor.y - st.move_cursor.y);
                            rc.right = rc.left + w;
                            rc.bottom = rc.top + h;
                        }
                        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        let work = if GetMonitorInfoW(mon, &mut mi).as_bool() {
                            crate::widget_store::SnapRect::from_ltrb([
                                mi.rcWork.left,
                                mi.rcWork.top,
                                mi.rcWork.right,
                                mi.rcWork.bottom,
                            ])
                        } else {
                            crate::widget_store::SnapRect::from_ltrb([0, 0, 1920, 1040])
                        };
                        let neighbor_rects: Vec<crate::widget_store::SnapRect> =
                            st.snap_neighbors_cache.iter().map(|(_, r)| *r).collect();
                        let spacing = crate::widget_store::snap_spacing_for_dpi(GetDpiForWindow(hwnd));
                        let resolved = crate::widget_store::resolve_widget_move(
                            crate::widget_store::SnapRect::from_ltrb([
                                rc.left, rc.top, rc.right, rc.bottom,
                            ]),
                            &neighbor_rects,
                            work,
                            &mut st.snap_state,
                            spacing,
                        );
                        rc.left = resolved.x.round() as i32;
                        rc.top = resolved.y.round() as i32;
                        rc.right = rc.left + w;
                        rc.bottom = rc.top + h;
                        publish_snap_edges(&mut st, false);
                    }
                }
            }
            LRESULT(1)
        }
        WM_SIZING_MSG => {
            if lparam.0 != 0 {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
                    if st.widget_kind.is_some() {
                        st.resizing = true;
                        st.move_anchored = false;
                        let edges: u8 = match wparam.0 {
                            1 => 1,
                            2 => 2,
                            3 => 4,
                            4 => 5,
                            5 => 6,
                            6 => 8,
                            7 => 9,
                            8 => 10,
                            _ => 0,
                        };
                        let rc = *(lparam.0 as *const RECT);
                        let neighbor_rects: Vec<crate::widget_store::SnapRect> =
                            st.snap_neighbors_cache.iter().map(|(_, r)| *r).collect();
                        let spacing = crate::widget_store::snap_spacing_for_dpi(GetDpiForWindow(hwnd));
                        st.snap_state = crate::widget_store::detect_widget_resize(
                            crate::widget_store::SnapRect::from_ltrb([
                                rc.left, rc.top, rc.right, rc.bottom,
                            ]),
                            edges,
                            &neighbor_rects,
                            spacing,
                        );
                        publish_snap_edges(&mut st, false);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXITSIZEMOVE_MSG => {
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                st.move_anchored = false;
                let linger = !std::mem::take(&mut st.resizing);
                clear_snap_highlights(&mut st, linger);
                if let Some(kind) = st.widget_kind.clone() {
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() {
                        let cur_w = (rc.right - rc.left).max(160);
                        let cur_h = (rc.bottom - rc.top).max(100);
                        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        let work = if GetMonitorInfoW(mon, &mut mi).as_bool() {
                            [mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom]
                        } else {
                            [0, 0, 1920, 1040]
                        };
                        let (sx, sy) = crate::widget_store::clamp_widget_to_work(
                            [rc.left, rc.top, rc.right, rc.bottom],
                            work,
                        );
                        if sx != rc.left || sy != rc.top {
                            let _ = SetWindowPos(
                                hwnd,
                                None,
                                sx,
                                sy,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                        let origin = std::mem::take(&mut st.move_origin);
                        let width = origin.right - origin.left;
                        let height = origin.bottom - origin.top;
                        if width > 0 && height > 0 {
                            let start = [origin.left, origin.top, width, height];
                            let end = [sx, sy, cur_w, cur_h];
                            if start != end && crate::widget_store::edit_placement(&kind, Some(start), |entry| {
                                entry.set_bounds(&kind, end);
                            }).is_err() {
                                drop(st);
                                let _ = SetWindowPos(hwnd, None, origin.left, origin.top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
                            }
                        }
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_WIDGET_SHUTDOWN => {
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                st.shutting_down = true;
            }
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            if active_state == WA_INACTIVE {
                let should_close = state_cell
                    .try_borrow()
                    .map(|st| st.mode.is_overlay() && st.created_at.elapsed() > Duration::from_millis(550))
                    .unwrap_or(false);
                if should_close {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            if let Ok(mut st) = state_cell.try_borrow_mut() {
                if st.mode == SurfaceMode::Widget || st.mode.uses_telemetry(st.widget_kind.as_deref()) {
                    st.session_watch = Default::default();
                    st.bridge.set_telemetry_active(false);
                }
                if st.mode == SurfaceMode::Studio {
                    icon_policy::stop(hwnd.0 as isize);
                }
                clear_snap_highlights(&mut st, false);
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = KillTimer(Some(hwnd), TIMER_TELEMETRY);
            let _ = KillTimer(Some(hwnd), TIMER_SPECTRUM);
            let _ = KillTimer(Some(hwnd), TIMER_DESKTOP_LEVEL);
            let _ = KillTimer(Some(hwnd), TIMER_DEFERRED_REFRESH);
            let _ = KillTimer(Some(hwnd), TIMER_ORGANIZER);
            let mut closed_widget_kind: Option<String> = None;
            let mut was_shutting_down = false;
            if let Ok(st) = state_cell.try_borrow() {
                was_shutting_down = st.shutting_down;
                if let Some(kind) = st.widget_kind.as_deref() {
                    let key = crate::widget_store::canonical_widget_key(kind);
                    if let Ok(mut guard) = active_widgets().lock() {
                        guard.remove(&key);
                    }
                    closed_widget_kind = Some(key);
                    if !st.shutting_down {
                        crate::widget_store::mark_widget_closed(kind);
                    }
                }
            }
            if let Some(ref closed_key) = closed_widget_kind {
                if !was_shutting_down
                    && crate::widget_store::is_organizer_kind(closed_key)
                    && !is_any_organizer_running()
                {
                    let _ = crate::desktop_tools::restore_organizer_icons();
                }
                notify_studio_state_changed();
            }
            // Extract controller outside the RefCell borrow: ctrl.Close() pumps synchronous
            // Win32 messages back into wnd_proc and would otherwise trigger a reentrant borrow panic.
            let (wv_to_unhook, token_to_unhook, ctrl_to_close, sp_to_close) = state_cell
                .try_borrow_mut()
                .ok()
                .map(|mut st| {
                    (
                        st.webview.take(),
                        st.web_msg_token.take(),
                        st.controller.take(),
                        st.spectrum.take(),
                    )
                })
                .unwrap_or((None, None, None, None));
            if let (Some(wv), Some(tok)) = (wv_to_unhook, token_to_unhook) {
                let _ = wv.remove_WebMessageReceived(tok);
            }
            if let Some(mut sp) = sp_to_close {
                let _ = sp.close();
            }
            if let Some(ctrl) = ctrl_to_close {
                let _ = ctrl.Close();
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub fn run_host(kind: HostKind) -> Result<(), String> {
    if crate::webview2_runtime_version().is_none() {
        return Err("WEBVIEW2_MISSING".into());
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| format!("初始化 COM 失败：{e}"))?;
    }
    let _com_guard = ComGuard;
    if matches!(kind, HostKind::Studio { .. }) {
        harbor_app_preferences::shell_state::migrate_display_modes();
    }

    let mode = match &kind {
        HostKind::Studio { .. } => SurfaceMode::Studio,
        HostKind::QuickCenter { .. } => SurfaceMode::QuickCenter,
        HostKind::Launcher => SurfaceMode::Launcher,
        HostKind::Spotlight => SurfaceMode::Spotlight,
        HostKind::Widget { .. } => SurfaceMode::Widget,
        HostKind::TrayPopup { .. } => SurfaceMode::TrayPopup,
    };
    let initial_page = match &kind {
        HostKind::Studio { initial_page } => initial_page.as_str(),
        _ => "overview",
    };
    let widget_kind = match &kind {
        HostKind::Widget { kind, .. } => Some(kind.clone()),
        _ => None,
    };
    let theme_id = load_studio_theme_id();
    let dark = find_studio_theme(&theme_id).dark;

    let (class_name, title): (String, &'static str) = match &kind {
        HostKind::Studio { .. } => (STUDIO_CLASS.to_string(), "HarborDock Studio"),
        HostKind::QuickCenter { .. } => (QUICK_CENTER_CLASS.to_string(), "HarborDock · 控制中心"),
        HostKind::Launcher => (LAUNCHER_CLASS.to_string(), "HarborDock · 启动台"),
        HostKind::Spotlight => ("HarborDesk.Spotlight.WebView2.v1".to_string(), "HarborDock · 聚焦搜索"),
        HostKind::Widget { kind, .. } => (
            crate::widget_store::widget_window_class(kind),
            crate::widget_store::widget_display_title(kind),
        ),
        HostKind::TrayPopup { .. } => (TRAY_POPUP_CLASS.to_string(), "HarborDock · 后台程序"),
    };

    let hinst = unsafe { GetModuleHandleW(None).map_err(|e| format!("获取模块句柄失败：{e}"))? };
    let class_w = wide(&class_name);
    let title_w = wide(title);

    // Single-instance behavior: QuickCenter toggles closed; Studio raises existing window.
    unsafe {
        if let Ok(existing) = FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) {
            if !existing.0.is_null() {
                crate::verify_running_copy(existing.0 as isize)?;
                if mode.is_overlay() || matches!(kind, HostKind::Widget { toggle: true, .. }) {
                    let _ = PostMessageW(Some(existing), WM_CLOSE, WPARAM(0), LPARAM(0));
                } else {
                    if mode == SurfaceMode::Widget {
                        let _ = PostMessageW(Some(existing), WM_WIDGET_REFRESH, WPARAM(0), LPARAM(0));
                    } else if initial_page != "overview" {
                        let _ = PostMessageW(
                            Some(existing),
                            WM_STUDIO_NAVIGATE,
                            WPARAM(page_to_code(initial_page)),
                            LPARAM(0),
                        );
                    }
                    let _ = ShowWindow(existing, SW_RESTORE);
                    let _ = SetForegroundWindow(existing);
                }
                return Ok(());
            }
        }
    }

    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinst.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        hIcon: unsafe { LoadIconW(Some(hinst.into()), PCWSTR(1usize as *const u16)).unwrap_or_default() },
        lpszClassName: PCWSTR(class_w.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let (x, y, w, h) = compute_initial_rect(&kind);
    let saved_topmost = if mode == SurfaceMode::Widget {
        widget_kind
            .as_deref()
            .map(|k| crate::widget_store::get_placement(k).topmost)
            .unwrap_or(false)
    } else {
        mode.is_overlay()
    };
    let (style, ex_style) = if mode.is_overlay() {
        (WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW)
    } else if mode == SurfaceMode::Widget {
        let ex = if saved_topmost {
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        } else {
            WS_EX_TOOLWINDOW
        };
        (WS_POPUP, ex)
    } else {
        (
            WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN,
            WS_EX_APPWINDOW,
        )
    };

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            style,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("创建窗口失败：{e}"))?
    };

    if let Err(error) = harbor_app_preferences::trial::mark_window(hwnd.0 as isize) {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd.0 as isize); }
        return Err(error);
    }
    let initial_bridge = match widget_kind.as_deref() {
        Some(wk) => StudioBridge::new_widget(wk),
        None => StudioBridge::with_telemetry(initial_page, mode.uses_telemetry(None)),
    };
    let initial_blur = if let Some(wk) = widget_kind.as_deref() {
        let p = crate::widget_store::get_placement(wk);
        let effective_mat = p
            .material_override
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| initial_bridge.effective_widget_material(wk));
        material_uses_native_blur(&effective_mat)
    } else {
        true
    };
    let state = Rc::new(RefCell::new(WindowState {
        hwnd,
        mode,
        widget_kind: widget_kind.clone(),
        organizer_watch: None,
        studio_minimized: false,
        session_watch: Default::default(),
        shutting_down: false,
        topmost: saved_topmost,
        allow_z_reorder: false,
        dark,
        use_native_blur: initial_blur,
        win10_round_clip: false,
        created_at: Instant::now(),
        prefs_msg: preferences_changed_message(),
        controller: None,
        webview: None,
        web_msg_token: None,
        bridge: initial_bridge,
        moments: None,
        spectrum: if widget_kind.as_deref() == Some("spectrum") {
            let mut ctrl = harbor_audio_spectrum_panel::new_wasapi_controller();
            let _ = ctrl.start();
            Some(ctrl)
        } else {
            None
        },
        spectrum_retry_after: None,
        spectrum_last_status: String::new(),
        spectrum_last_gate: false,
        spectrum_last_nonzero: false,
        spectrum_silent_ticks: 0,
        spectrum_timer_ms: 33,
        move_anchored: false,
        move_origin: RECT::default(),
        move_cursor: POINT::default(),
        resizing: false,
        snap_state: crate::widget_store::SnapState::default(),
        snap_self_edges: 0,
        snap_neighbors_cache: Vec::new(),
        snap_targets: Vec::new(),
    }));
    if let Some(wk) = widget_kind.as_deref() {
        let key = crate::widget_store::canonical_widget_key(wk);
        if let Ok(mut guard) = active_widgets().lock() {
            guard.insert(key.clone());
        }
        let saved = crate::widget_store::get_placement(&key);
        if saved.display_anchor.is_none() {
            let (left, top) = saved.position().unwrap_or((x, y));
            crate::widget_store::save_placement_bounds(&key, left, top, saved.width.unwrap_or(w), saved.height.unwrap_or(h));
        }
        crate::widget_store::mark_widget_open(&key);
        notify_studio_state_changed();
    }

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
        if widget_kind
            .as_deref()
            .map(crate::widget_store::is_organizer_kind)
            .unwrap_or(false)
        {
            windows_sys::Win32::UI::Shell::DragAcceptFiles(hwnd.0 as isize, 1);
        }
    }
    let clip = apply_surface_chrome(hwnd, mode, dark, initial_blur);
    state.borrow_mut().win10_round_clip = clip;

    // Initialize WebView2 environment in dedicated HarborDesk profile directory.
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
        .map_err(|e| format!("初始化 WebView2 环境失败：{e}"))?;
        rx.recv()
            .map_err(|_| "WebView2 环境创建通道中断".to_string())?
            .map_err(|e| format!("获取 WebView2 环境失败：{e}"))?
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
        .map_err(|e| format!("创建 WebView2 控制器失败：{e}"))?;
        rx.recv()
            .map_err(|_| "WebView2 控制器通道中断".to_string())?
            .map_err(|e| format!("获取 WebView2 控制器失败：{e}"))?
    };

    sync_webview_background(&controller, mode, dark);

    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let _ = controller.SetBounds(rc);
        let _ = controller.SetIsVisible(true);
    }

    let webview = unsafe {
        controller
            .CoreWebView2()
            .map_err(|e| format!("获取 WebView2 实例失败：{e}"))?
    };

    unsafe {
        if let Ok(settings) = webview.Settings() {
            let _ = settings.SetAreDefaultContextMenusEnabled(false);
            let _ = settings.SetAreDevToolsEnabled(false);
            let _ = settings.SetIsStatusBarEnabled(false);
            let _ = settings.SetIsZoomControlEnabled(false);
        }
    }

    // Wire JS -> Rust JSON RPC messages (avoid capturing webview clone to prevent COM reference cycles)
    let state_for_msg = Rc::clone(&state);
    let desktop_worker = organizer::DesktopWorker::default();
    let desktop_hwnd = hwnd.0 as isize;
    let mut msg_token = 0i64;
    unsafe {
        let _ = webview.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
                if let Some(args) = args {
                    let mut msg_ptr = PWSTR(ptr::null_mut());
                    if args.TryGetWebMessageAsString(&mut msg_ptr).is_ok() {
                        let text = CoTaskMemPWSTR::from(msg_ptr).to_string();
                        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                            let action_str = parsed.get("action").and_then(|v| v.as_str());
                            if mode == SurfaceMode::Studio && matches!(action_str, Some("getDesktopItems" | "getDesktopIcons" | "getDesktopGames")) {
                                if let Err(error) = desktop_worker.submit(desktop_hwnd, &parsed) {
                                    if let Some(view) = sender {
                                        post_json(&view, &serde_json::json!({
                                            "type": "result", "replyTo": parsed["id"], "ok": false, "error": error,
                                        }));
                                    }
                                }
                                return Ok(());
                            }
                            if matches!(action_str, Some("dropOrganizerFiles" | "selectOrganizerBox")) {
                                let box_id = parsed["payload"]["boxId"].as_str().unwrap_or_default();
                                if action_str == Some("selectOrganizerBox") {
                                    let update = state_for_msg.try_borrow_mut().ok()
                                        .and_then(|mut state| state.bridge.select_organizer_box(box_id));
                                    if let (Some(view), Some(payload)) = (sender, update) {
                                        post_json(&view, &payload);
                                    }
                                    return Ok(());
                                }
                                let allowed = state_for_msg.try_borrow().is_ok_and(|state| {
                                    state.mode == SurfaceMode::Studio || state.bridge.organizer_target().is_some()
                                });
                                let paths = if allowed { webview_drop_paths(&args) } else { Err("请选择收纳盒".into()) };
                                let result = crate::bridge::organizer_drop_result(parsed["id"].clone(), box_id, paths);
                                if let Some(view) = sender {
                                    post_json(&view, &result);
                                }
                                return Ok(());
                            }
                            if matches!(
                                action_str,
                                Some(
                                    "loadWallpaperThumb"
                                        | "pickGameProgram"
                                        | "getMusicLibrary"
                                        | "importMusic"
                                        | "playMusicTrack"
                                        | "loadImageDataUrl"
                                        | "refreshRadio"
                                        | "rescanWallpaperLibrary"
                                        | "browseOnlineWallpapers"
                                        | "downloadOnlineWallpaper"
                                )
                            ) {
                                let hwnd_raw = state_for_msg
                                    .try_borrow()
                                    .map(|s| s.hwnd.0 as isize)
                                    .unwrap_or(0);
                                if hwnd_raw != 0 {
                                    let reply_id = parsed
                                        .get("id")
                                        .cloned()
                                        .unwrap_or(serde_json::Value::Null);
                                    let req_payload = parsed
                                        .get("payload")
                                        .cloned()
                                        .unwrap_or(serde_json::Value::Null);
                                    match action_str {
                                        Some("pickGameProgram") => {
                                            let id = reply_id.clone();
                                            let request = std::thread::Builder::new()
                                                .name("harbor-game-picker".into())
                                                .spawn(move || enqueue_async_reply(hwnd_raw, crate::bridge::pick_game_program(id)));
                                            if let Err(error) = request {
                                                enqueue_async_reply(hwnd_raw, serde_json::json!({
                                                    "type":"result", "replyTo":reply_id, "ok":false, "error":error.to_string(),
                                                }));
                                            }
                                            return Ok(());
                                        }
                                        Some(action @ ("getMusicLibrary" | "importMusic" | "playMusicTrack")) => {
                                            let action = action.to_owned();
                                            let id = reply_id.as_str().unwrap_or_default().to_owned();
                                            let request = std::thread::Builder::new()
                                                .name("harbor-music-library".into())
                                                .spawn(move || {
                                                    let result = crate::music::library_request(&action, &req_payload, hwnd_raw);
                                                    enqueue_async_reply(hwnd_raw, crate::music::reply(&id, result));
                                                });
                                            if let Err(error) = request {
                                                enqueue_async_reply(hwnd_raw, crate::music::reply(
                                                    reply_id.as_str().unwrap_or_default(), Err(error.to_string()),
                                                ));
                                            }
                                            return Ok(());
                                        }
                                        Some("loadWallpaperThumb") => {
                                            let path = req_payload
                                                .get("path")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("")
                                                .to_string();
                                            let _ = std::thread::Builder::new()
                                                .name("harbor-wp-thumb".into())
                                                .spawn(move || {
                                                    let payload = match crate::bridge::load_wallpaper_thumb_cached(&path) {
                                                        Ok(data_url) => serde_json::json!({
                                                            "type": "result",
                                                            "replyTo": reply_id,
                                                            "ok": true,
                                                            "dataUrl": data_url,
                                                        }),
                                                        Err(e) => serde_json::json!({
                                                            "type": "result",
                                                            "replyTo": reply_id,
                                                            "ok": false,
                                                            "error": e,
                                                        }),
                                                    };
                                                    enqueue_async_reply(hwnd_raw, payload);
                                                });
                                            return Ok(());
                                        }
                                        Some("loadImageDataUrl") => {
                                            let path = req_payload
                                                .get("path")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("")
                                                .to_string();
                                            let _ = std::thread::Builder::new()
                                                .name("harbor-img-url".into())
                                                .spawn(move || {
                                                    let payload = match crate::bridge::load_local_image_data_url(&path) {
                                                        Ok(data_url) => serde_json::json!({
                                                            "type": "result",
                                                            "replyTo": reply_id,
                                                            "ok": true,
                                                            "dataUrl": data_url,
                                                        }),
                                                        Err(e) => serde_json::json!({
                                                            "type": "result",
                                                            "replyTo": reply_id,
                                                            "ok": false,
                                                            "error": e,
                                                        }),
                                                    };
                                                    enqueue_async_reply(hwnd_raw, payload);
                                                });
                                            return Ok(());
                                        }
                                        Some("refreshRadio") => {
                                            let scan = req_payload
                                                .get("scanWifi")
                                                .and_then(|v| v.as_bool())
                                                .unwrap_or(false);
                                            let _ = std::thread::Builder::new()
                                                .name("harbor-radio-scan".into())
                                                .spawn(move || {
                                                    let radio = crate::radio::read_radio_summary(scan);
                                                    let payload = serde_json::json!({
                                                        "type": "result",
                                                        "replyTo": reply_id,
                                                        "ok": true,
                                                        "radio": radio,
                                                    });
                                                    enqueue_async_reply(hwnd_raw, payload);
                                                });
                                            return Ok(());
                                        }
                                        Some("rescanWallpaperLibrary") => {
                                            let _ = std::thread::Builder::new()
                                                .name("harbor-wp-rescan".into())
                                                .spawn(move || {
                                                    let scan = crate::wallpaper_storage::scan_wallpaper_library_now();
                                                    let mut msg = format!(
                                                        "已扫描壁纸目录：共发现 {} 张壁纸（动态 {} · 静态 {}）",
                                                        scan.total_count, scan.live_count, scan.static_count
                                                    );
                                                    if scan.stale_part_files > 0 {
                                                        msg.push_str(&format!(
                                                            "，另有 {} 个未完成下载分片",
                                                            scan.stale_part_files
                                                        ));
                                                    }
                                                    let payload = serde_json::json!({
                                                        "type": "result",
                                                        "replyTo": reply_id,
                                                        "ok": true,
                                                        "message": msg,
                                                        "scan": scan,
                                                    });
                                                    enqueue_async_reply_opts(hwnd_raw, payload, true, true);
                                                });
                                            return Ok(());
                                        }
                                        Some("browseOnlineWallpapers") => {
                                            let source = req_payload.get("source").and_then(|v| v.as_str()).unwrap_or("all").to_string();
                                            let query = req_payload.get("query").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                            let category = req_payload.get("category").and_then(|v| v.as_str()).unwrap_or("all").to_string();
                                            let resolution = req_payload.get("resolution").and_then(|v| v.as_str()).unwrap_or("2k").to_string();
                                            let sort = req_payload.get("sort").and_then(|v| v.as_str()).unwrap_or("popular").to_string();
                                            let page = req_payload.get("page").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                                            let force = req_payload.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                                            let _ = std::thread::Builder::new()
                                                .name("harbor-wp-browse".into())
                                                .spawn(move || {
                                                    let _ = crate::wallpaper_online::browse_online_wallpapers(
                                                        &source, &query, &category, &resolution, &sort, page, force,
                                                    );
                                                    let payload = serde_json::json!({
                                                        "type": "result",
                                                        "replyTo": reply_id,
                                                        "ok": true,
                                                    });
                                                    enqueue_async_reply_opts(hwnd_raw, payload, true, false);
                                                });
                                            return Ok(());
                                        }
                                        Some("downloadOnlineWallpaper") => {
                                            let item_id = req_payload.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                            let auto_apply = req_payload.get("autoApply").and_then(|v| v.as_bool()).unwrap_or(true);
                                            let _ = std::thread::Builder::new()
                                                .name("harbor-wp-dl".into())
                                                .spawn(move || {
                                                    match crate::wallpaper_online::start_online_download(&item_id, auto_apply) {
                                                        Ok(dl) => {
                                                            let done = dl.status == "done";
                                                            let msg = if done {
                                                                format!("《{}》已存在于本地壁纸库并已应用", dl.title)
                                                            } else {
                                                                format!("开始从 {} 下载《{}》至本地壁纸库", dl.source_label, dl.title)
                                                            };
                                                            let payload = serde_json::json!({
                                                                "type": "result",
                                                                "replyTo": reply_id,
                                                                "ok": true,
                                                                "message": msg,
                                                            });
                                                            enqueue_async_reply_opts(hwnd_raw, payload, true, done);
                                                        }
                                                        Err(e) => {
                                                            let payload = serde_json::json!({
                                                                "type": "result",
                                                                "replyTo": reply_id,
                                                                "ok": false,
                                                                "error": e,
                                                            });
                                                            enqueue_async_reply(hwnd_raw, payload);
                                                        }
                                                    }
                                                });
                                            return Ok(());
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        let (wcmd, response, wv_opt) = {
                            let mut st = state_for_msg.borrow_mut();
                            let (cmd, resp) = st.bridge.handle_message(&text);
                            (cmd, resp, st.webview.clone())
                        };
                        if let Some(wv) = wv_opt.as_ref() {
                            post_json(wv, &response);
                        }
                        if let Some(cmd) = wcmd {
                            let target = state_for_msg.try_borrow().map(|s| s.hwnd).ok();
                            if let Some(target) = target {
                                execute_window_command(target, &state_for_msg, cmd);
                            }
                        }
                    }
                }
                Ok(())
            })),
            &mut msg_token,
        );
    }

    {
        let mut st = state.borrow_mut();
        st.controller = Some(controller.clone());
        st.webview = Some(webview.clone());
        st.web_msg_token = Some(msg_token);
    }
    drop(controller);

    // Navigate to embedded HTML and wait for initial paint before showing window (prevents flash!)
    let html_owned: String;
    let html = match mode {
        SurfaceMode::Studio => {
            html_owned = inject_anime_js(STUDIO_HTML);
            html_owned.as_str()
        }
        SurfaceMode::QuickCenter => {
            html_owned = inject_anime_js(QUICK_CENTER_HTML);
            html_owned.as_str()
        }
        SurfaceMode::Launcher => {
            html_owned = inject_anime_js(LAUNCHER_HTML);
            html_owned.as_str()
        }
        SurfaceMode::Spotlight => {
            html_owned = inject_anime_js(include_str!("ui/spotlight.html"));
            html_owned.as_str()
        }
        SurfaceMode::Widget => {
            html_owned = inject_anime_js(GLASS_WIDGET_HTML);
            html_owned.as_str()
        }
        SurfaceMode::TrayPopup => TRAY_POPUP_HTML,
    };
    let (nav_tx, nav_rx) = mpsc::channel();
    let nav_handler = NavigationCompletedEventHandler::create(Box::new(move |_sender, _args| {
        let _ = nav_tx.send(());
        Ok(())
    }));
    unsafe {
        let mut nav_token = 0i64;
        let _ = webview.add_NavigationCompleted(&nav_handler, &mut nav_token);
        let html_w = CoTaskMemPWSTR::from(html);
        let _ = webview.NavigateToString(*html_w.as_ref().as_pcwstr());
        let _ = webview2_com::wait_with_pump(nav_rx);
        let _ = webview.remove_NavigationCompleted(nav_token);
    }

    if manages_desktop(mode) {
        crate::desktop_tools::session::request_early_shutdown();
    }
    if mode == SurfaceMode::Studio && !crate::bridge::is_dock_running() {
        let saved = harbor_app_preferences::shell_state::load_from_env();
        crate::desktop_tools::apply_saved_taskbar_policy(&saved);
        crate::desktop_tools::icon_policy::refresh(hwnd.0 as isize);
    }

    // Push initial state immediately after DOM finishes loading
    {
        let mut st = state.borrow_mut();
        let init_state = match mode {
            SurfaceMode::Widget => Some(st.bridge.widget_init_json()),
            SurfaceMode::Launcher => Some(st.bridge.launcher_init_json()),
            SurfaceMode::Spotlight => Some(st.bridge.spotlight_init_json()),
            SurfaceMode::TrayPopup => None,
            SurfaceMode::Studio | SurfaceMode::QuickCenter => Some(st.bridge.full_state_json()),
        };
        if let Some(payload) = init_state.as_ref() {
            sync_organizer_watch(hwnd, &mut st, payload);
            if let Some(wv) = st.webview.as_ref() {
                post_json(wv, payload);
            }
        }
        st.created_at = Instant::now();
    }
    drop(webview);

    unsafe {
        if mode == SurfaceMode::Widget || mode.uses_telemetry(widget_kind.as_deref()) {
            let watch = harbor_performance_panel::SessionWatch::listen(hwnd.0 as isize);
            state.borrow_mut().session_watch = watch;
        }
        if mode.uses_telemetry(widget_kind.as_deref()) {
            let _ = SetTimer(Some(hwnd), TIMER_TELEMETRY, 1200, None);
        }
        if widget_kind.as_deref() == Some("spectrum") {
            let _ = SetTimer(Some(hwnd), TIMER_SPECTRUM, 33, None);
        }
        if mode == SurfaceMode::Widget {
            desktop_layer::exclude_from_peek(hwnd.0 as isize, true);
            let _ = SetTimer(Some(hwnd), TIMER_DESKTOP_LEVEL, 450, None);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
        if mode == SurfaceMode::Widget {
            if !saved_topmost {
                place_widget_desktop_level(hwnd, &state, Desktop::foreground());
            }
        } else if mode == SurfaceMode::Spotlight {
            let _ = SetForegroundWindow(hwnd);
            let controller = state.borrow().controller.clone();
            if let Some(controller) = controller {
                let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        } else {
            let _ = SetFocus(Some(hwnd));
        }
        if !mode.is_glass_surface() {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
    }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Clear GWLP_USERDATA before dropping Rc<RefCell<WindowState>>
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    if manages_desktop(mode) {
        let released = crate::desktop_tools::session::release(hwnd.0 as isize);
        crate::restore_preview_for_shutdown();
        released?;
    }

    // Suppress unused helper warnings when inspecting placement
    let _ = (GetWindowPlacement, GetWindowRect, MonitorFromWindow, WINDOWPLACEMENT::default());
    Ok(())
}
