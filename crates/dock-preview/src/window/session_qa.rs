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

unsafe fn shell_window(class: &str, parent: HWND) -> HWND {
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
