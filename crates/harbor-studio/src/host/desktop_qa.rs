use super::*;
use windows_sys::Win32::{System::StationsAndDesktops::*, UI::WindowsAndMessaging as raw};

#[test]
fn show_desktop_restores_native_widget_windows_only() {
    isolated(|| unsafe { check_widgets() });
}

#[test]
fn refreshes_coalesce_per_window_without_swallowing_progress_or_desktop_changes() {
    isolated(|| unsafe {
        let studio = window(STUDIO_CLASS, 0);
        let center = window(QUICK_CENTER_CLASS, 0);
        let take = |handle, code| {
            let mut message = std::mem::zeroed::<raw::MSG>();
            (raw::PeekMessageW(&mut message, handle, code, code, raw::PM_REMOVE) != 0)
                .then_some(message.wParam)
        };
        for _ in 0..3 {
            notify_studio_state_changed();
            notify_studio_download_progress();
        }
        let refresh = WM_STUDIO_REFRESH_STATE;
        let progress = WM_STUDIO_DOWNLOAD_PROGRESS;
        assert_eq!(take(studio, refresh), Some(0));
        assert_eq!(take(studio, refresh), None);
        assert_eq!(take(studio, progress), Some(0));
        assert_eq!(take(studio, progress), None);
        assert_eq!(take(center, progress), None);
        let hwnd = HWND(studio as _);
        let state = widget_state(hwnd, "clock");
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &state as *const _ as isize);
        wnd_proc(hwnd, refresh, WPARAM(0), LPARAM(0));
        wnd_proc(hwnd, progress, WPARAM(0), LPARAM(0));
        notify_studio_state_changed();
        notify_studio_download_progress();
        post_studio_refresh(true);
        assert_eq!(take(studio, progress), Some(0));
        for handle in [studio, center] {
            assert_eq!(take(handle, refresh), Some(0));
            assert_eq!(take(handle, refresh), Some(1));
            assert_eq!(take(handle, refresh), None);
        }
        let busy = state.borrow_mut();
        wnd_proc(hwnd, refresh, WPARAM(1), LPARAM(0));
        drop(busy);
        clear_pending_refresh(HWND(center as _));
        wnd_proc(hwnd, WM_TIMER, WPARAM(TIMER_DEFERRED_REFRESH), LPARAM(0));
        assert_eq!(take(studio, refresh), Some(1));
        raw::DestroyWindow(studio);
        let reopened = window(STUDIO_CLASS, 0);
        notify_studio_download_progress();
        assert_eq!(take(reopened, progress), Some(0));
        clear_pending(&STUDIO_DL_PROGRESS_PENDING, HWND(reopened as _));
        raw::DestroyWindow(reopened);
        raw::DestroyWindow(center);
    });
}

pub(crate) fn isolated(check: impl FnOnce() + Send + 'static) {
    unsafe {
        let name = wide(&format!("HarborWidgetDesktop-{}-{:?}", std::process::id(), std::thread::current().id()));
        let desktop = CreateDesktopW(
            name.as_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_ENUMERATE | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            ptr::null(),
        );
        assert_ne!(desktop, 0);
        let result = std::thread::spawn(move || {
            assert_ne!(SetThreadDesktop(desktop), 0);
            assert_eq!(raw::GetShellWindow(), 0);
            check();
        })
        .join();
        CloseDesktop(desktop);
        result.unwrap();
    }
}

pub(crate) unsafe fn window(class: &str, parent: isize) -> isize {
    let name = wide(class);
    let instance = GetModuleHandleW(None).unwrap();
    let definition = raw::WNDCLASSW {
        lpfnWndProc: Some(raw::DefWindowProcW),
        hInstance: instance.0 as isize,
        lpszClassName: name.as_ptr(),
        ..std::mem::zeroed()
    };
    raw::RegisterClassW(&definition);
    let style = if parent == 0 {
        raw::WS_POPUP
    } else {
        raw::WS_CHILD
    };
    let handle = raw::CreateWindowExW(
        raw::WS_EX_TOOLWINDOW,
        name.as_ptr(),
        ptr::null(),
        style | raw::WS_VISIBLE,
        0,
        0,
        320,
        200,
        parent,
        0,
        instance.0 as isize,
        ptr::null(),
    );
    assert_ne!(handle, 0);
    handle
}

fn widget_state(hwnd: HWND, kind: &str) -> RefCell<WindowState> {
    RefCell::new(WindowState {
        hwnd,
        mode: SurfaceMode::Widget,
        widget_kind: Some(kind.into()),
        organizer_watch: None,
        studio_minimized: false,
        session_watch: Default::default(),
        shutting_down: false,
        topmost: false,
        allow_z_reorder: false,
        dark: true,
        use_native_blur: false,
        win10_round_clip: false,
        created_at: Instant::now(),
        prefs_msg: 0,
        controller: None,
        webview: None,
        web_msg_token: None,
        bridge: StudioBridge::new_widget(kind),
        moments: None,
        spectrum: None,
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
        snap_state: Default::default(),
        snap_self_edges: 0,
        snap_neighbors_cache: Vec::new(),
        snap_targets: Vec::new(),
    })
}

unsafe fn check_widgets() {
    for (class, mode) in [
        (STUDIO_CLASS, Some(SurfaceMode::Studio)),
        (QUICK_CENTER_CLASS, Some(SurfaceMode::QuickCenter)),
        ("HarborDesk.TestWidget", None),
    ] {
        let host = window(class, 0);
        assert!(session_surface(HWND(host as _)) == mode);
        raw::DestroyWindow(host);
    }
    let host = window("WorkerW", 0);
    let view = window("SHELLDLL_DefView", host);
    let desktop = Desktop::detect(host, view);
    assert!(desktop.is_some_and(|desktop| desktop.is_host(host)));
    let flags = raw::SWP_NOACTIVATE | raw::SWP_NOSIZE | raw::SWP_NOMOVE;
    let app = window("HarborWidgetTestApp", 0);
    assert!(Desktop::detect(host, app).is_none());
    let shell = window("Progman", 0);
    let tray = window("Shell_TrayWnd", 0);
    raw::SetWindowPos(tray, raw::HWND_TOPMOST, 0, 0, 0, 0, flags);
    raw::SetWindowPos(shell, raw::HWND_BOTTOM, 0, 0, 0, 0, flags);
    for kind in ["clock", "weather"] {
        let handle = window(&crate::widget_store::widget_window_class(kind), 0);
        let hwnd = HWND(handle as _);
        let state = widget_state(hwnd, kind);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &state as *const _ as isize);
        raw::SetWindowLongPtrW(handle, raw::GWLP_WNDPROC, wnd_proc as *const () as isize);
        raw::SetWindowPos(host, raw::HWND_TOP, 0, 0, 0, 0, flags);
        raw::SendMessageW(handle, raw::WM_SYSCOMMAND, raw::SC_MINIMIZE as usize, 0);
        let minimized = raw::IsIconic(handle) != 0;
        raw::ShowWindow(handle, raw::SW_SHOWMINNOACTIVE);
        raw::SendMessageW(handle, WM_TIMER, TIMER_DESKTOP_LEVEL, 0);
        let foreground = raw::GetForegroundWindow();
        place_widget_desktop_level(hwnd, &state, desktop);
        let still_minimized = raw::IsIconic(handle) != 0;
        println!("{kind}: SC_MINIMIZE={minimized} still_minimized={still_minimized}");
        assert_eq!(raw::GetForegroundWindow(), foreground);
        assert_ne!(raw::IsWindowVisible(handle), 0);
        let pinned = || raw::GetWindowLongW(handle, raw::GWL_EXSTYLE) as u32 & raw::WS_EX_TOPMOST;
        assert_eq!(pinned(), 0);
        raw::SetWindowPos(host, raw::HWND_TOP, 0, 0, 0, 0, flags);
        place_widget_desktop_level(hwnd, &state, desktop);
        assert_eq!(raw::GetWindow(host, raw::GW_HWNDPREV), handle);
        raw::SetWindowPos(app, raw::HWND_TOP, 0, 0, 0, 0, flags);
        place_widget_desktop_level(hwnd, &state, desktop);
        assert_eq!(raw::GetWindow(handle, raw::GW_HWNDPREV), app);
        for foreground in [tray, 0, app] {
            raw::SetWindowPos(host, raw::HWND_TOP, 0, 0, 0, 0, flags);
            if foreground == app {
                raw::SetWindowPos(app, raw::HWND_TOP, 0, 0, 0, 0, flags);
            }
            let focus = raw::GetForegroundWindow();
            if let Some(cover) = Desktop::detect_for(shell, foreground, handle) {
                assert!(cover.is_host(host));
                place_widget_desktop_level(hwnd, &state, Some(cover));
            }
            assert_eq!(raw::GetWindow(host, raw::GW_HWNDPREV), handle, "{kind}: desktop covers widget without desktop focus");
            assert_eq!(raw::GetForegroundWindow(), focus);
            assert_eq!(pinned(), 0);
            if foreground == app {
                assert_eq!(raw::GetWindow(handle, raw::GW_HWNDPREV), app);
            }
            assert!(Desktop::detect_for(shell, foreground, handle).is_none());
        }
        let mut bounds = RECT::default();
        GetWindowRect(hwnd, &mut bounds).unwrap();
        raw::SendMessageW(handle, WM_ENTERSIZEMOVE_MSG, 0, 0);
        raw::SendMessageW(handle, WM_SIZING_MSG, 8, &mut bounds as *mut _ as isize);
        assert!(state.borrow().resizing);
        raw::SetWindowPos(host, raw::HWND_TOP, 0, 0, 0, 0, flags);
        place_widget_desktop_level(hwnd, &state, desktop);
        assert_ne!(raw::GetWindow(host, raw::GW_HWNDPREV), handle);
        raw::SendMessageW(handle, WM_EXITSIZEMOVE_MSG, 0, 0);
        place_widget_desktop_level(hwnd, &state, desktop);
        assert_eq!(
            raw::GetWindow(host, raw::GW_HWNDPREV),
            handle,
            "after resize"
        );
        raw::ShowWindow(handle, raw::SW_HIDE);
        assert!(Desktop::detect_for(shell, tray, handle).is_none());
        state.borrow_mut().session_watch.update(raw::WM_WTSSESSION_CHANGE, raw::WTS_SESSION_LOCK as usize, 0);
        place_widget_desktop_level(hwnd, &state, desktop);
        assert_eq!(raw::IsWindowVisible(handle), 0);
        state.borrow_mut().session_watch.update(raw::WM_WTSSESSION_CHANGE, raw::WTS_SESSION_UNLOCK as usize, 0);
        state.borrow_mut().shutting_down = true;
        place_widget_desktop_level(hwnd, &state, desktop);
        assert_eq!(raw::IsWindowVisible(handle), 0);
        state.borrow_mut().shutting_down = false;
        state.borrow_mut().topmost = true;
        place_widget_desktop_level(hwnd, &state, desktop);
        assert_ne!(raw::IsWindowVisible(handle), 0);
        assert_ne!(pinned(), 0);
        state.borrow_mut().mode = SurfaceMode::Studio;
        raw::SendMessageW(handle, raw::WM_SYSCOMMAND, raw::SC_MINIMIZE as usize, 0);
        assert_ne!(raw::IsIconic(handle), 0);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        raw::DestroyWindow(handle);
        assert!(!minimized && !still_minimized);
    }
    raw::DestroyWindow(tray);
    raw::DestroyWindow(shell);
    raw::DestroyWindow(app);
    raw::DestroyWindow(host);
}
