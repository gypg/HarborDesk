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

#[test]
fn coexist_preserves_daily_profile_and_shell_across_relaunch() {
    use harbor_app_preferences::trial;
    use std::{fs, process::Command};
    const CHILD: &str = "HARBOR_PRIVATE_TRIAL_CHECK";
    const TEST: &str =
        "window::session_qa::coexist_preserves_daily_profile_and_shell_across_relaunch";
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", TEST, "--nocapture"]);
    let Some(stage) = std::env::var_os(CHILD) else {
        let temp = std::env::temp_dir();
        let daily = temp.join(format!("HarborDock-Trial-{}", std::process::id()));
        fs::create_dir(&daily).unwrap();
        fs::create_dir(daily.join("HarborDesk")).unwrap();
        let sentinel = daily.join("HarborDesk/shell-state.json");
        fs::write(&sentinel, b"{\"desktopStyle\":\"macos\"}").unwrap();
        let result = child
            .env(CHILD, "try")
            .env_remove("HARBORDOCK_COEXIST_ROOT")
            .env("LOCALAPPDATA", &daily)
            .status()
            .unwrap();
        assert!(result.success());
        assert_eq!(
            fs::read(&sentinel).unwrap(),
            b"{\"desktopStyle\":\"macos\"}"
        );
        assert_eq!(fs::read_dir(daily.join("HarborDesk")).unwrap().count(), 1);
        assert_eq!(
            daily.canonicalize().unwrap().parent(),
            Some(temp.canonicalize().unwrap().as_path())
        );
        fs::remove_dir_all(daily).unwrap();
        return;
    };
    let daily = harbor_app_preferences::local_app_data_from_env().unwrap();
    trial::initialize(stage == "try").unwrap();
    assert!(trial::active());
    let profile = daily.join("HarborDock/TrialData");
    assert_eq!(
        harbor_app_preferences::local_app_data_from_env().unwrap(),
        profile
    );
    assert_eq!(std::env::var_os("LOCALAPPDATA").unwrap(), daily);
    if stage == "restart" {
        assert!(shell_state::load_from_env().taskbar_fully_hidden);
        assert!(harbor_studio::build_info().coexist);
        return;
    }
    preview_qa::isolated_desktop(move || unsafe {
        assert_eq!(GetShellWindow(), 0);
        let desktop = shell_window("Progman", 0);
        let view = shell_window("SHELLDLL_DefView", desktop);
        let list = shell_window("SysListView32", view);
        let dock = shell_window("HarborDock.Trial.Test", 0);
        assert!(harbor_studio::verify_running_copy(dock).is_err());
        trial::mark_window(dock).unwrap();
        harbor_studio::verify_running_copy(dock).unwrap();
        assert_eq!(crate::actions::recycle_files(dock, &[]).unwrap_err(), trial::READ_ONLY);
        for macos in [false, true] {
            let saved = shell_state::update_in_env(|state| {
                state.set_desktop_style(macos);
                state.taskbar_enabled = true;
                state.taskbar_fully_hidden = true;
                state.owned_taskbar_original_auto_hide = Some(true);
                state.desktop_icons_auto_hide = true;
                state.desktop_icons_double_click = true;
                state.owned_desktop_icons_original_hidden = Some(false);
                state.global_hotkeys_enabled = true;
            })
            .unwrap();
            let file = profile.join("HarborDesk/shell-state.json");
            let before = fs::read(&file).unwrap();
            ShowWindow(list, if macos { SW_HIDE } else { SW_SHOWNOACTIVATE });
            desktop_tools::session::recover_abandoned().unwrap();
            desktop_tools::apply_saved_taskbar_policy(&saved);
            desktop_tools::keep_taskbar_effect_alive();
            desktop_tools::icon_policy::refresh(dock);
            hotkeys::sync(dock, true);
            let status: serde_json::Value = serde_json::from_slice(
                &fs::read(profile.join("HarborDesk/hotkeys-status.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(status["enabled"], false);
            assert!(status["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["registered"] == false));
            assert_eq!(
                desktop_tools::apply_taskbar_policy(true, "blur", true, false).unwrap_err(),
                trial::READ_ONLY
            );
            assert_eq!(
                desktop_tools::set_desktop_icons_hidden(!macos).unwrap_err(),
                trial::READ_ONLY
            );
            assert_eq!(
                desktop_tools::apply_wallpaper_file("unavailable").unwrap_err(),
                trial::READ_ONLY
            );
            let mut bridge = harbor_studio::bridge::StudioBridge::new("overview");
            let style = if macos { "macos" } else { "fusion" };
            let toggle = |style: &str| serde_json::json!({
                "action": "setDockRecycleBin", "payload": {"style": style, "enabled": !macos}
            }).to_string();
            let (_, stale) = bridge.handle_message(&toggle(if macos { "fusion" } else { "macos" }));
            assert_eq!(stale["ok"], false);
            assert_eq!(shell_state::load_from_env().dock_recycle_bin(), macos);
            let (_, applied) = bridge.handle_message(&toggle(style));
            assert_eq!(applied["ok"], true);
            assert_eq!(applied["state"]["dock"]["recycleBin"], !macos);
            assert_eq!(shell_state::load_from_env().dock_recycle_bin(), !macos);
            shell_state::update_in_env(|state| state.set_dock_recycle_bin(style, macos)).unwrap();
            for action in [
                "applyMinimalBeauty",
                "restoreSystemDesktop",
                "toggleTaskbarQuick",
                "toggleDesktopIcons",
                "saveDesktopIconsPrefs",
                "setGlobalHotkeysEnabled",
                "setHotCorner",
                "applyWallpaperScene",
                "previewWallpaperFile",
                "applyWallpaperFile",
                "savePreferences",
                "downloadCloudWallpaper",
            ] {
                let raw = serde_json::json!({"action":action, "payload":{"autostart":true}});
                let (command, result) = bridge.handle_message(&raw.to_string());
                assert!(command.is_none());
                assert_eq!(result["error"], trial::READ_ONLY, "{action}");
            }
            assert_eq!(
                desktop_tools::session::handle(dock, WM_QUERYENDSESSION, false, true),
                1
            );
            desktop_tools::session::handle(dock, WM_ENDSESSION, false, true);
            desktop_tools::session::release(dock).unwrap();
            assert_eq!(IsWindowVisible(list) == 0, macos);
            assert_eq!(before, fs::read(file).unwrap());
        }
        DestroyWindow(dock);
        DestroyWindow(desktop);
    });
    assert!(trial::inherit(&mut child)
        .env(CHILD, "restart")
        .status()
        .unwrap()
        .success());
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
    let tray = shell_window("Shell_TrayWnd", 0);
    let unrelated = shell_window("WorkerW", 0);
    SetWindowPos(tray, HWND_TOPMOST, 0, 0, 0, 0, flags);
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
            edge_host::reload(
                dock,
                &harbor_app_preferences::ShellState {
                    dock_mode: mode,
                    ..Default::default()
                },
            );
            for coordinates in [0, 0x01230123] {
                SetWindowPos(app, HWND_TOP, 0, 0, 0, 0, flags);
                edge_host::apply_z_order(dock);
                assert!(above(app, dock));
                SetWindowPos(host, HWND_TOP, 0, 0, 0, 0, flags);
                assert!(above(host, app));
                let foreground = GetForegroundWindow();
                let focus = if coordinates == 0 { tray } else { 0 };
                if let Some(cover) = Desktop::detect_for(host, focus, dock) {
                    edge_host::place(dock, Some(cover));
                }
                assert!(above(dock, host), "{mode:?}: desktop covers Dock without desktop focus");
                assert!(above(tray, dock));
                assert!(Desktop::detect_for(host, focus, dock).is_none());
                SetWindowPos(unrelated, HWND_TOP, 0, 0, 0, 0, flags);
                assert!(Desktop::detect_for(host, app, dock).is_none());
                SetWindowPos(host, HWND_TOP, 0, 0, 0, 0, flags);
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
    DestroyWindow(unrelated);
    DestroyWindow(tray);
    DestroyWindow(app);
    DestroyWindow(host);
    Ok(())
}

pub(super) unsafe fn check(dock: HWND) -> Result<(), String> {
    assert_eq!(GetShellWindow(), 0);
    assert!(!desktop_tools::read_desktop_icons_status().shell_ready);
    assert_eq!(SetWindowLongPtrW(dock, GWLP_USERDATA, 1), 0);
    shell_state::update_in_env(|state| state.owned_desktop_icons_original_hidden = Some(false))?;
    assert_eq!(SendMessageW(dock, WM_QUERYENDSESSION, 0, 0), 1);
    assert_eq!(shell_state::load_from_env().owned_desktop_icons_original_hidden, Some(false));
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
    ShowWindow(list, SW_HIDE);
    assert_eq!(SendMessageW(dock, WM_QUERYENDSESSION, 0, 0), 1);
    assert_ne!(IsWindowVisible(list), 0, "retry failed release when Explorer returns");
    SendMessageW(dock, WM_ENDSESSION, 0, 0);
    assert_ne!(IsWindowVisible(list), 0, "a new Explorer list must stay visible");
    desktop_tools::set_desktop_icons_hidden(true)?;
    assert_eq!(IsWindowVisible(list), 0);
    desktop_tools::session::recover_abandoned()?;
    assert_ne!(IsWindowVisible(list), 0);
    assert_eq!(
        shell_state::load_from_env().owned_desktop_icons_original_hidden,
        None
    );
    let saved = shell_state::load_from_env();
    assert!(saved.desktop_icons_manual_hidden);
    desktop_tools::icon_policy::restore_manual(&saved);
    assert_eq!(IsWindowVisible(list), 0);
    desktop_tools::set_desktop_icons_hidden(false)?;
    assert!(!shell_state::load_from_env().desktop_icons_manual_hidden);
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
        SetWindowLongPtrW(dock, GWLP_USERDATA, 0);
        assert_eq!(SendMessageW(dock, WM_QUERYENDSESSION, 0, 0), 1);
        assert_eq!(with(|_ui| SendMessageW(dock, WM_QUERYENDSESSION, 0, 0)), Some(1));
        assert_eq!(IsWindowVisible(list), 0);
        SetWindowLongPtrW(dock, GWLP_USERDATA, 1);
        assert_eq!(with(|_ui| SendMessageW(dock, WM_QUERYENDSESSION, 0, 0)), Some(1));
        assert_ne!(IsWindowVisible(list), 0, "a nested session query must release the desktop while Dock is busy");
        with(|_ui| SendMessageW(dock, WM_ENDSESSION, 0, 0));
        assert_eq!(IsWindowVisible(list), 0, "a nested cancellation must resume the desktop");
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
    assert!(shell_state::load_from_env().desktop_icons_manual_hidden);
    assert!(desktop_tools::hide_organizer_icons().is_err());
    assert_ne!(IsWindowVisible(list), 0, "late widget must not hide icons after exit");
    assert_eq!(
        shell_state::load_from_env().owned_desktop_icons_original_hidden,
        None
    );
    assert_ne!(PostThreadMessageW(thread, WM_QUIT, 0, 0), 0);
    explorer.join().unwrap();
    Ok(())
}
