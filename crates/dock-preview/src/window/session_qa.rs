use super::*;
use harbor_app_preferences::shell_state::{self, IconHideSource};
use harbor_studio::desktop_tools;
use windows_sys::Win32::System::{
    StationsAndDesktops::{GetThreadDesktop, SetThreadDesktop},
    Threading::GetCurrentThreadId,
};

#[test]
fn shutdown_releases_icons_before_explorer_leaves_and_cancel_resumes() {
    const CHILD: &str = "HARBOR_PRIVATE_SESSION_TEST";
    if let Some(root) = std::env::var_os(CHILD) {
        assert_eq!(Some(root), std::env::var_os("LOCALAPPDATA"));
        preview_qa::isolated_desktop(|| run(Run::SessionCheck).unwrap());
        return;
    }
    let temp = std::env::temp_dir();
    let root = temp.join(format!("HarborDock-Session-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "window::session_qa::shutdown_releases_icons_before_explorer_leaves_and_cancel_resumes",
            "--nocapture",
        ])
        .env(CHILD, &root)
        .env("LOCALAPPDATA", &root)
        .status()
        .unwrap();
    assert!(result.success());
    assert!(root.join("HarborDesk/shell-state.json").is_file());
    assert_eq!(
        root.canonicalize().unwrap().parent(),
        Some(temp.canonicalize().unwrap().as_path())
    );
    std::fs::remove_dir_all(root).unwrap();
}

pub(super) unsafe fn shell_window(class: &str, parent: HWND) -> HWND {
    let name = wide(class);
    let module = GetModuleHandleW(null());
    let definition = WNDCLASSW {
        lpfnWndProc: Some(DefWindowProcW),
        hInstance: module,
        lpszClassName: name.as_ptr(),
        ..zeroed()
    };
    RegisterClassW(&definition);
    let style = if parent == 0 { WS_POPUP } else { WS_CHILD };
    let hwnd = CreateWindowExW(
        0,
        name.as_ptr(),
        null(),
        style | WS_VISIBLE,
        0,
        0,
        20,
        20,
        parent,
        0,
        module,
        null(),
    );
    assert_ne!(hwnd, 0);
    hwnd
}

#[test]
fn show_desktop_keeps_the_dock_visible_without_stealing_focus() {
    preview_qa::isolated_desktop(|| run(Run::DesktopCheck).unwrap());
}

unsafe fn above(window: HWND, reference: HWND) -> bool {
    let mut current = reference;
    for _ in 0..128 {
        current = GetWindow(current, GW_HWNDPREV);
        if current == 0 {
            return false;
        }
        if current == window {
            return true;
        }
    }
    false
}

pub(super) unsafe fn show_desktop(dock: HWND) -> Result<(), String> {
    use harbor_app_preferences::shell_state::DockMode;
    use harbor_studio::desktop_tools::desktop_layer::Desktop;

    assert_eq!(GetShellWindow(), 0);
    let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE;
    let host = shell_window("Progman", 0);
    let view = shell_window("SHELLDLL_DefView", host);
    let app = preview_qa::test_windows(1)[0];
    assert!(Desktop::detect(host, app).is_none());
    assert!(Desktop::detect(0, view).is_none());
    let desktop = Desktop::detect(host, view);
    assert!(desktop.is_some_and(|desktop| desktop.is_host(host)));
    with(|ui| ui.reduced = true);
    edge_host::toggle(dock)?;
    ShowWindow(dock, SW_SHOWNOACTIVATE);
    for classic in [false, true] {
        with(|ui| ui.set_style(classic));
        for mode in [DockMode::Desktop, DockMode::Smart, DockMode::Auto] {
            edge_host::reload(dock, &harbor_app_preferences::ShellState {
                dock_mode: mode,
                ..Default::default()
            });
            for coordinates in [0, 0x01230123] {
                SetWindowPos(app, HWND_TOP, 0, 0, 0, 0, flags);
                edge_host::apply_z_order(dock);
                assert!(above(app, dock));
                SetWindowPos(host, HWND_TOP, 0, 0, 0, 0, flags);
                assert!(above(host, app));
                let foreground = GetForegroundWindow();
                edge_host::place(dock, desktop);
                let covered = above(host, dock);
                SendMessageW(dock, WM_SYSCOMMAND, SC_MINIMIZE as usize, coordinates);
                let minimized = IsIconic(dock) != 0;
                ShowWindow(dock, SW_SHOWMINNOACTIVE);
                edge_host::place(dock, desktop);
                let still_minimized = IsIconic(dock) != 0;
                println!("classic={classic} {mode:?} covered={covered} SC_MINIMIZE={minimized} still_minimized={still_minimized}");
                assert!(!covered && !minimized && !still_minimized);
                assert_eq!(GetForegroundWindow(), foreground);
                assert_eq!(GetWindowLongW(dock, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST, 0);
                ShowWindow(dock, SW_HIDE);
                for mode in [polling::Mode::Locked, polling::Mode::Covered] {
                    with(|ui| ui.polling = mode);
                    edge_host::place(dock, desktop);
                    assert_eq!(IsWindowVisible(dock), 0);
                }
                with(|ui| ui.polling = polling::Mode::Idle);
                edge_host::place(dock, desktop);
                assert_ne!(IsWindowVisible(dock), 0);
                assert!(above(dock, host));
            }
            if mode == DockMode::Auto {
                edge_host::check_desktop_auto_hide(dock, desktop);
            }
        }
    }
    edge_host::set_topmost(dock, true);
    edge_host::place(dock, desktop);
    assert_ne!(GetWindowLongW(dock, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST, 0);
    edge_host::toggle_enabled(dock);
    edge_host::place(dock, desktop);
    assert_eq!(IsWindowVisible(dock), 0);
    edge_host::toggle(dock)?;
    ShowWindow(dock, SW_SHOWNOACTIVATE);
    SendMessageW(dock, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
    assert_ne!(IsIconic(dock), 0);
    DestroyWindow(app);
    DestroyWindow(host);
    Ok(())
}

pub(super) unsafe fn check(dock: HWND) -> Result<(), String> {
    assert_eq!(GetShellWindow(), 0);
    assert!(!desktop_tools::read_desktop_icons_status().shell_ready);
    let isolated = GetThreadDesktop(GetCurrentThreadId());
    let (send, receive) = std::sync::mpsc::channel();
    let explorer = std::thread::spawn(move || {
        assert_ne!(SetThreadDesktop(isolated), 0);
        let desktop = shell_window("Progman", 0);
        let view = shell_window("SHELLDLL_DefView", desktop);
        let list = shell_window("SysListView32", view);
        send.send((list, GetCurrentThreadId())).unwrap();
        let mut message = zeroed();
        while GetMessageW(&mut message, 0, 0, 0) > 0 {
            DispatchMessageW(&message);
        }
        DestroyWindow(desktop);
    });
    let (list, thread) = receive.recv().unwrap();
    assert!(desktop_tools::read_desktop_icons_status().shell_ready);
    with(|ui| ui.action_log = None);
    desktop_tools::set_desktop_icons_hidden(true)?;
    assert_eq!(IsWindowVisible(list), 0);
    desktop_tools::session::recover_abandoned()?;
    assert_ne!(IsWindowVisible(list), 0);
    assert_eq!(shell_state::load_from_env().owned_desktop_icons_original_hidden, None);
    ShowWindow(list, SW_HIDE);
    desktop_tools::session::recover_abandoned()?;
    assert_eq!(IsWindowVisible(list), 0);
    for source in [IconHideSource::Manual, IconHideSource::Organizer] {
        desktop_tools::set_desktop_icons_hidden(false)?;
        if source == IconHideSource::Manual {
            SendMessageW(dock, WM_COMMAND, 195, 0);
        } else {
            desktop_tools::hide_organizer_icons()?;
        }
        assert_eq!(IsWindowVisible(list), 0);
        assert_eq!(
            shell_state::load_from_env().desktop_icons_hide_source,
            source
        );
        with(|ui| ui.action_log = Some(Vec::new()));
        assert_eq!(SendMessageW(dock, WM_QUERYENDSESSION, 0, 0), 1);
        assert_eq!(IsWindowVisible(list), 0);
        with(|ui| ui.action_log = None);
        for _ in 0..2 {
            assert_eq!(SendMessageW(dock, WM_QUERYENDSESSION, 0, 0), 1);
            assert_ne!(
                IsWindowVisible(list),
                0,
                "icons still hidden when Explorer saves the desktop"
            );
        }
        SendMessageW(dock, WM_ENDSESSION, 0, 0);
        assert_eq!(IsWindowVisible(list), 0);
        let saved = shell_state::load_from_env();
        assert_eq!(saved.owned_desktop_icons_original_hidden, Some(false));
        assert_eq!(saved.desktop_icons_hide_source, source);
    }
    SendMessageW(dock, WM_QUERYENDSESSION, 0, ENDSESSION_LOGOFF as isize);
    assert_ne!(IsWindowVisible(list), 0);
    ShowWindow(list, SW_HIDE);
    SendMessageW(dock, WM_ENDSESSION, 1, ENDSESSION_LOGOFF as isize);
    assert_eq!(IsWindowVisible(list), 0, "unowned icons must stay hidden");
    assert_eq!(
        shell_state::load_from_env().owned_desktop_icons_original_hidden,
        None
    );
    SendMessageW(dock, WM_ENDSESSION, 0, 0);
    desktop_tools::set_desktop_icons_hidden(false)?;
    desktop_tools::set_desktop_icons_hidden(true)?;
    assert_eq!(IsWindowVisible(list), 0);
    SendMessageW(dock, WM_CLOSE, 0, 0);
    assert_eq!(IsWindow(dock), 0);
    assert_ne!(IsWindowVisible(list), 0, "a normal exit must restore icons");
    assert_eq!(shell_state::load_from_env().owned_desktop_icons_original_hidden, None);
    assert_ne!(PostThreadMessageW(thread, WM_QUIT, 0, 0), 0);
    explorer.join().unwrap();
    Ok(())
}
