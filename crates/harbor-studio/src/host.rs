#![cfg(windows)]

use crate::bridge::{find_studio_theme, load_studio_theme_id, StudioBridge, WindowCommand};
use harbor_app_preferences::{
    local_app_data_from_env,
    runtime::{preferences_changed_message, resolve_theme_palette},
    ui_kit,
};
use std::{
    cell::RefCell,
    mem::size_of,
    path::PathBuf,
    ptr,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
        ICoreWebView2Controller2, COREWEBVIEW2_COLOR,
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
            Dwm::DwmExtendFrameIntoClientArea,
            Gdi::{
                CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect, GetMonitorInfoW,
                MonitorFromPoint, MonitorFromWindow, ScreenToClient, SetWindowRgn, UpdateWindow,
                HBRUSH, MONITORINFO, MONITOR_DEFAULTTONEAREST,
            },
        },
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Controls::MARGINS,
            HiDpi::{
                GetDpiForWindow, SetProcessDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            },
            Input::KeyboardAndMouse::{ReleaseCapture, SetFocus},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
                FindWindowW, GetMessageW, GetWindowLongPtrW, GetWindowPlacement, GetWindowRect,
                IsZoomed,
                KillTimer, LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW,
                SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
                SystemParametersInfoW, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
                HTBOTTOM, HTBOTTOMLEFT,
                HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HTCAPTION,
                IDC_ARROW, MSG, SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SWP_NOZORDER, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WA_INACTIVE, WINDOWPLACEMENT, WM_ACTIVATE,
                WM_CLOSE,
                WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_NCCALCSIZE, WM_NCHITTEST,
                WM_NCLBUTTONDOWN, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CLIPCHILDREN, WS_EX_APPWINDOW,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
                WS_SYSMENU, WS_THICKFRAME,
            },
        },
    },
};

const STUDIO_HTML: &str = include_str!("ui/studio.html");
const QUICK_CENTER_HTML: &str = include_str!("ui/quick_center.html");
const LAUNCHER_HTML: &str = include_str!("ui/launcher.html");
const GLASS_WIDGET_HTML: &str = include_str!("ui/glass_widget.html");

const TIMER_TELEMETRY: usize = 101;
const TIMER_SPECTRUM: usize = 102;
const STUDIO_CLASS: &str = "HarborDesk.Studio.WebView2.v1";
const QUICK_CENTER_CLASS: &str = "HarborDesk.QuickCenter.WebView2.v1";
const LAUNCHER_CLASS: &str = "HarborDesk.Launcher.WebView2.v1";
const WM_STUDIO_NAVIGATE: u32 = 0x8000 + 77;
const WM_WIDGET_REFRESH: u32 = 0x8000 + 78;
const WM_WIDGET_SHUTDOWN: u32 = 0x8000 + 79;
const WM_EXITSIZEMOVE_MSG: u32 = 0x0232;

pub fn is_glass_widget_running(kind: &str) -> bool {
    let cls = crate::widget_store::widget_window_class(kind);
    let cls_w = wide(&cls);
    unsafe {
        FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null())
            .map(|h| !h.0.is_null())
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
    for &kind in crate::widget_store::all_widget_kinds() {
        let cls = crate::widget_store::widget_window_class(kind);
        let cls_w = wide(&cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

pub fn close_all_glass_widgets_preserve_session() {
    for &kind in crate::widget_store::all_widget_kinds() {
        let cls = crate::widget_store::widget_window_class(kind);
        let cls_w = wide(&cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(Some(hwnd), WM_WIDGET_SHUTDOWN, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

fn collect_neighbor_widget_rects(self_hwnd: HWND) -> Vec<[i32; 4]> {
    let mut rects = Vec::new();
    for &kind in crate::widget_store::all_widget_kinds() {
        let cls = crate::widget_store::widget_window_class(kind);
        let cls_w = wide(&cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() && hwnd != self_hwnd {
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() && rc.right > rc.left && rc.bottom > rc.top {
                        rects.push([rc.left, rc.top, rc.right, rc.bottom]);
                    }
                }
            }
        }
    }
    rects
}

pub fn broadcast_glass_widgets_refresh() {
    for &kind in crate::widget_store::all_widget_kinds() {
        let cls = crate::widget_store::widget_window_class(kind);
        let cls_w = wide(&cls);
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(Some(hwnd), WM_WIDGET_REFRESH, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

fn page_to_code(page: &str) -> usize {
    match crate::bridge::normalize_page(page) {
        "appearance" => 1,
        "island" => 2,
        "widgets" => 3,
        "wallpapers" => 4,
        "music" => 5,
        "performance" => 6,
        "settings" => 7,
        "taskbar" => 8,
        "desktop-icons" => 9,
        "organizer" => 10,
        "desktop" => 11,
        _ => 0,
    }
}

fn code_to_page(code: usize) -> &'static str {
    match code {
        1 => "appearance",
        2 => "island",
        3 => "widgets",
        4 => "wallpapers",
        5 => "music",
        6 => "performance",
        7 => "settings",
        8 => "taskbar",
        9 => "desktop-icons",
        10 => "organizer",
        11 => "desktop",
        _ => "overview",
    }
}

#[derive(Clone, Debug)]
pub enum HostKind {
    Studio { initial_page: String },
    QuickCenter { anchor: Option<[i32; 4]> },
    Launcher,
    Widget { kind: String },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SurfaceMode {
    Studio,
    QuickCenter,
    Launcher,
    Widget,
}

impl SurfaceMode {
    fn is_overlay(self) -> bool {
        matches!(self, Self::QuickCenter | Self::Launcher)
    }
    fn is_glass_surface(self) -> bool {
        matches!(self, Self::QuickCenter | Self::Launcher | Self::Widget)
    }
}

struct WindowState {
    hwnd: HWND,
    mode: SurfaceMode,
    widget_kind: Option<String>,
    shutting_down: bool,
    dark: bool,
    created_at: Instant,
    prefs_msg: u32,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    bridge: StudioBridge,
    spectrum: Option<harbor_audio_spectrum_panel::Controller>,
    spectrum_retry_after: Option<Instant>,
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

fn apply_surface_chrome(hwnd: HWND, mode: SurfaceMode, dark: bool) {
    let raw_hwnd = hwnd.0 as isize;
    if mode.is_glass_surface() {
        let alpha = match (mode, dark) {
            (SurfaceMode::Launcher, true) => 214,
            (SurfaceMode::Launcher, false) => 228,
            (SurfaceMode::Widget, true) => 196,
            (SurfaceMode::Widget, false) => 214,
            (_, true) => 205,
            (_, false) => 222,
        };
        // Use Windows 11 DWM hardware anti-aliased rounded corners (no jagged SetWindowRgn!)
        let applied = ui_kit::apply_acrylic_backdrop(raw_hwnd, true, dark, alpha);
        if !applied {
            apply_round_rgn(hwnd, 20);
        } else {
            unsafe {
                let _ = SetWindowRgn(hwnd, None, true);
            }
        }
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
            WindowCommand::ToggleTopmost { topmost } => {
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
                    let dark = state_cell.try_borrow().map(|s| s.dark).unwrap_or(true);
                    apply_surface_chrome(hwnd, SurfaceMode::Widget, dark);
                }
            }
            WindowCommand::SyncTheme { dark } => {
                let extracted = state_cell.try_borrow_mut().ok().map(|mut st| {
                    st.dark = dark;
                    (st.mode, st.controller.clone())
                });
                if let Some((mode, ctrl)) = extracted {
                    apply_surface_chrome(hwnd, mode, dark);
                    if let Some(ctrl) = ctrl.as_ref() {
                        sync_webview_background(ctrl, mode, dark);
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
        }
    }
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
                let w = 1180.min((work.right - work.left - 48).max(880));
                let h = 750.min((work.bottom - work.top - 48).max(580));
                let x = work.left + ((work.right - work.left) - w) / 2;
                let y = work.top + ((work.bottom - work.top) - h) / 2;
                (x, y, w, h)
            }
            HostKind::QuickCenter { anchor } => {
                let w = 396;
                let h = 768.min((work.bottom - work.top - 24).max(580));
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
                    let x = (work.right - w - margin).max(work.left + margin);
                    let y = (work.bottom - h - margin).max(work.top + margin);
                    (x, y, w, h)
                }
            }
            HostKind::Launcher => {
                let w = 920.min((work.right - work.left - 48).max(680));
                let h = 620.min((work.bottom - work.top - 64).max(460));
                let x = work.left + ((work.right - work.left) - w) / 2;
                let y = work.top + ((work.bottom - work.top) - h) / 2 - 12;
                (x, y.max(work.top + 16), w, h)
            }
            HostKind::Widget { kind } => {
                let saved = crate::widget_store::get_placement(kind);
                let (w, h) = crate::widget_store::widget_scaled_size(kind, saved.scale_percent);
                let (dx, dy) = crate::widget_store::widget_default_slot_offset(kind);
                let raw_x = saved.x.unwrap_or(work.left + dx);
                let raw_y = saved.y.unwrap_or(work.top + dy);
                let max_x = (work.right - w - 12).max(work.left + 12);
                let max_y = (work.bottom - h - 12).max(work.top + 12);
                (
                    raw_x.clamp(work.left + 12, max_x),
                    raw_y.clamp(work.top + 12, max_y),
                    w,
                    h,
                )
            }
        }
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

    let prefs_msg = state_cell.try_borrow().map(|s| s.prefs_msg).unwrap_or(0);
    if prefs_msg != 0 && msg == prefs_msg {
        let extracted = state_cell.try_borrow_mut().ok().map(|mut st| {
            let theme_id = load_studio_theme_id();
            st.dark = find_studio_theme(&theme_id).dark;
            let payload = st.bridge.full_state_json();
            (st.mode, st.dark, st.controller.clone(), st.webview.clone(), payload)
        });
        if let Some((mode, dark, ctrl, wv, payload)) = extracted {
            apply_surface_chrome(hwnd, mode, dark);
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
        WM_SIZE => {
            if let Ok(st) = state_cell.try_borrow() {
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    if let Some(ctrl) = st.controller.as_ref() {
                        let _ = ctrl.SetBounds(rc);
                    }
                }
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
            if wparam.0 == TIMER_TELEMETRY {
                if let Ok(mut st) = state_cell.try_borrow_mut() {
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
                    let mut frame_json = None;
                    let mut need_retry = false;
                    if let Some(sp) = st.spectrum.as_mut() {
                        sp.poll();
                        let snap = sp.snapshot().clone();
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
                            "gate": sp.music_gate_enabled(),
                        }));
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
        WM_WIDGET_REFRESH => {
            let theme_id = load_studio_theme_id();
            let dark = find_studio_theme(&theme_id).dark;
            let extracted = state_cell.try_borrow_mut().ok().map(|mut st| {
                st.dark = dark;
                let payload = st.bridge.widget_refresh_json();
                (st.mode, st.controller.clone(), st.webview.clone(), payload)
            });
            if let Some((mode, ctrl, wv, payload)) = extracted {
                apply_surface_chrome(hwnd, mode, dark);
                if let Some(ctrl) = ctrl.as_ref() {
                    sync_webview_background(ctrl, mode, dark);
                }
                if let Some(wv) = wv.as_ref() {
                    post_json(wv, &payload);
                }
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE_MSG => {
            if let Ok(st) = state_cell.try_borrow() {
                if let Some(kind) = st.widget_kind.as_deref() {
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() {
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
                        let neighbors = collect_neighbor_widget_rects(hwnd);
                        let (sx, sy) = crate::widget_store::snap_widget_position(
                            [rc.left, rc.top, rc.right, rc.bottom],
                            work,
                            &neighbors,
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
                        crate::widget_store::save_placement(kind, sx, sy, None);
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
            let _ = KillTimer(Some(hwnd), TIMER_TELEMETRY);
            let _ = KillTimer(Some(hwnd), TIMER_SPECTRUM);
            if let Ok(st) = state_cell.try_borrow() {
                if let Some(kind) = st.widget_kind.as_deref() {
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() {
                        crate::widget_store::save_placement(kind, rc.left, rc.top, None);
                    }
                    if !st.shutting_down {
                        crate::widget_store::mark_widget_closed(kind);
                    }
                }
            }
            // Extract controller outside the RefCell borrow: ctrl.Close() pumps synchronous
            // Win32 messages back into wnd_proc and would otherwise trigger a reentrant borrow panic.
            let (ctrl_to_close, sp_to_close) = state_cell
                .try_borrow_mut()
                .ok()
                .map(|mut st| {
                    st.webview = None;
                    (st.controller.take(), st.spectrum.take())
                })
                .unwrap_or((None, None));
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

    let mode = match &kind {
        HostKind::Studio { .. } => SurfaceMode::Studio,
        HostKind::QuickCenter { .. } => SurfaceMode::QuickCenter,
        HostKind::Launcher => SurfaceMode::Launcher,
        HostKind::Widget { .. } => SurfaceMode::Widget,
    };
    let initial_page = match &kind {
        HostKind::Studio { initial_page } => initial_page.as_str(),
        _ => "overview",
    };
    let widget_kind = match &kind {
        HostKind::Widget { kind } => Some(kind.clone()),
        _ => None,
    };
    let theme_id = load_studio_theme_id();
    let dark = find_studio_theme(&theme_id).dark;

    let (class_name, title): (String, &'static str) = match &kind {
        HostKind::Studio { .. } => (STUDIO_CLASS.to_string(), "HarborDock Studio"),
        HostKind::QuickCenter { .. } => (QUICK_CENTER_CLASS.to_string(), "HarborDock · 控制中心"),
        HostKind::Launcher => (LAUNCHER_CLASS.to_string(), "HarborDock · 启动台"),
        HostKind::Widget { kind } => (
            crate::widget_store::widget_window_class(kind),
            crate::widget_store::widget_display_title(kind),
        ),
    };

    let hinst = unsafe { GetModuleHandleW(None).map_err(|e| format!("获取模块句柄失败：{e}"))? };
    let class_w = wide(&class_name);
    let title_w = wide(title);

    // Single-instance behavior: QuickCenter toggles closed; Studio raises existing window.
    unsafe {
        if let Ok(existing) = FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) {
            if !existing.0.is_null() {
                if mode.is_overlay() || mode == SurfaceMode::Widget {
                    let _ = PostMessageW(Some(existing), WM_CLOSE, WPARAM(0), LPARAM(0));
                } else {
                    if initial_page != "overview" {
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
    let (style, ex_style) = if mode.is_overlay() {
        (
            WS_POPUP | WS_CLIPCHILDREN,
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        )
    } else if mode == SurfaceMode::Widget {
        let saved_topmost = widget_kind
            .as_deref()
            .map(|k| crate::widget_store::get_placement(k).topmost)
            .unwrap_or(false);
        let ex = if saved_topmost {
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        } else {
            WS_EX_TOOLWINDOW
        };
        (WS_POPUP | WS_CLIPCHILDREN, ex)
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

    let state = Rc::new(RefCell::new(WindowState {
        hwnd,
        mode,
        widget_kind: widget_kind.clone(),
        shutting_down: false,
        dark,
        created_at: Instant::now(),
        prefs_msg: preferences_changed_message(),
        controller: None,
        webview: None,
        bridge: match widget_kind.as_deref() {
            Some(wk) => StudioBridge::new_widget(wk),
            None => StudioBridge::new(initial_page),
        },
        spectrum: if widget_kind.as_deref() == Some("spectrum") {
            let mut ctrl = harbor_audio_spectrum_panel::new_wasapi_controller();
            let _ = ctrl.start();
            Some(ctrl)
        } else {
            None
        },
        spectrum_retry_after: None,
    }));
    if let Some(wk) = widget_kind.as_deref() {
        crate::widget_store::mark_widget_open(wk);
    }

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
    }
    apply_surface_chrome(hwnd, mode, dark);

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

    // Wire JS -> Rust JSON RPC messages
    let state_for_msg = Rc::clone(&state);
    let webview_for_msg = webview.clone();
    unsafe {
        let mut token = 0i64;
        let _ = webview.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
                if let Some(args) = args {
                    let mut msg_ptr = PWSTR(ptr::null_mut());
                    if args.TryGetWebMessageAsString(&mut msg_ptr).is_ok() {
                        let text = CoTaskMemPWSTR::from(msg_ptr).to_string();
                        let (wcmd, response) = {
                            let mut st = state_for_msg.borrow_mut();
                            st.bridge.handle_message(&text)
                        };
                        post_json(&webview_for_msg, &response);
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
            &mut token,
        );
    }

    {
        let mut st = state.borrow_mut();
        st.controller = Some(controller.clone());
        st.webview = Some(webview.clone());
    }

    // Navigate to embedded HTML and wait for initial paint before showing window (prevents flash!)
    let html = match mode {
        SurfaceMode::Studio => STUDIO_HTML,
        SurfaceMode::QuickCenter => QUICK_CENTER_HTML,
        SurfaceMode::Launcher => LAUNCHER_HTML,
        SurfaceMode::Widget => GLASS_WIDGET_HTML,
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

    // Push initial state immediately after DOM finishes loading
    {
        let mut st = state.borrow_mut();
        let init_state = if mode == SurfaceMode::Widget {
            st.bridge.widget_init_json()
        } else {
            st.bridge.full_state_json()
        };
        if let Some(wv) = st.webview.as_ref() {
            post_json(wv, &init_state);
        }
        st.created_at = Instant::now();
    }

    unsafe {
        if mode == SurfaceMode::Studio
            || mode == SurfaceMode::QuickCenter
            || widget_kind.as_deref() == Some("performance")
        {
            let _ = SetTimer(Some(hwnd), TIMER_TELEMETRY, 1200, None);
        }
        if widget_kind.as_deref() == Some("spectrum") {
            let _ = SetTimer(Some(hwnd), TIMER_SPECTRUM, 33, None);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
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

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Clear GWLP_USERDATA before dropping Rc<RefCell<WindowState>>
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    // Suppress unused helper warnings when inspecting placement
    let _ = (GetWindowPlacement, GetWindowRect, MonitorFromWindow, WINDOWPLACEMENT::default());
    Ok(())
}
