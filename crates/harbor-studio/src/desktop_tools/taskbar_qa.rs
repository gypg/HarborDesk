use super::*;
use crate::host::desktop_qa;
use std::{cell::Cell, env, fs, process};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Shell::{ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA},
        WindowsAndMessaging::{DestroyWindow, GetShellWindow, IsWindowVisible, WM_ENDSESSION, WM_QUERYENDSESSION},
    },
};

#[derive(Clone, Copy)]
struct Host {
    windows: [HWND; 2],
    flags: usize,
    reject: bool,
    writes: usize,
}

thread_local! {
    static HOST: Cell<Option<Host>> = const { Cell::new(None) };
}

pub(super) fn windows() -> Option<Vec<HWND>> {
    HOST.get().map(|host| host.windows.to_vec())
}

pub(super) fn message(message: u32, data: &APPBARDATA) -> Option<usize> {
    let mut host = HOST.get()?;
    assert_eq!(unsafe { GetShellWindow() }, 0);
    assert!(data.hWnd == host.windows[0]);
    if message == ABM_GETSTATE {
        return Some(host.flags);
    }
    assert_eq!(message, ABM_SETSTATE);
    host.writes += 1;
    if !host.reject {
        host.flags = data.lParam as usize;
    }
    HOST.set(Some(host));
    Some(usize::from(!host.reject))
}

fn change(update: impl FnOnce(&mut Host)) {
    let mut host = HOST.get().unwrap();
    update(&mut host);
    HOST.set(Some(host));
}

fn verify(hidden: bool, auto_hide: bool, original: Option<bool>) {
    let host = HOST.get().unwrap();
    let status = read_taskbar_status();
    assert_eq!(status.taskbar_count, 2);
    assert_eq!(status.original_auto_hide, original);
    assert_eq!(status.system_auto_hide, Some(auto_hide));
    assert_eq!(host.flags & !(ABS_AUTOHIDE as usize), 2);
    for window in host.windows {
        assert_eq!(taskbar_visibility::is_owned(window), hidden);
        assert!(!taskbar_visibility::taskbar_needs_repair(window));
        assert_eq!(unsafe { IsWindowVisible(window) == 0 }, hidden);
    }
}

unsafe fn bars() -> [HWND; 2] {
    [
        desktop_qa::window("HarborDock.TestPrimary", 0),
        desktop_qa::window("HarborDock.TestSecondary", 0),
    ]
}

unsafe fn close_bars() {
    for window in HOST.get().unwrap().windows {
        assert_ne!(DestroyWindow(window), 0);
    }
}

unsafe fn exercise(original: bool) {
    let flags = 2 | usize::from(original);
    HOST.set(Some(Host { windows: bars(), flags, reject: false, writes: 0 }));
    let owner = desktop_qa::window("HarborDock.TestOwner", 0);
    let apply = |mode| apply_taskbar_mode(true, "default", mode);
    apply(TaskbarMode::Hidden).unwrap();
    verify(true, original, Some(original));
    close_bars();
    change(|host| host.windows = bars());
    keep_taskbar_effect_alive();
    verify(true, original, Some(original));
    assert_eq!(HOST.get().unwrap().writes, 0);
    if !original {
        change(|host| host.reject = true);
        assert!(apply(TaskbarMode::HiddenExpanded).is_err());
        assert!(!read_taskbar_status().release_space);
        verify(true, false, Some(false));
        change(|host| host.reject = false);
    }
    apply(TaskbarMode::HiddenExpanded).unwrap();
    verify(true, true, Some(original));
    let mut bridge = crate::bridge::StudioBridge::with_telemetry("quick-center", false);
    let mut toggle = || bridge.handle_message(r#"{"action":"toggleTaskbarQuick"}"#).1;
    let off = toggle();
    assert_eq!(off["ok"], true);
    assert_eq!(off["state"]["taskbar"]["enabled"], false);
    assert_eq!(off["state"]["taskbar"]["preference"]["mode"], "hidden");
    verify(false, original, None);
    let reopened = read_taskbar_status();
    assert!(!reopened.enabled && !reopened.fully_hidden && !reopened.release_space);
    assert_eq!(reopened.mode(), TaskbarMode::HiddenExpanded);
    if !original {
        change(|host| host.reject = true);
        assert_eq!(toggle()["ok"], false);
        verify(false, original, None);
        assert_eq!(read_taskbar_status().mode(), TaskbarMode::HiddenExpanded);
        change(|host| host.reject = false);
    }
    let on = toggle();
    assert_eq!(on["ok"], true);
    assert_eq!(on["state"]["taskbar"]["effect"], "default");
    assert_eq!(on["state"]["taskbar"]["releaseSpace"], true);
    verify(true, true, Some(original));
    apply(TaskbarMode::AutoHide).unwrap();
    verify(false, true, Some(original));
    let paused = reset_taskbar(false).unwrap();
    verify(false, original, None);
    assert_eq!(paused.mode(), TaskbarMode::AutoHide);
    assert_eq!(paused.preference.expand, Some(true));
    println!("private taskbar: original={original}, quick toggle, reopen and retained work area passed");
    apply(TaskbarMode::Hidden).unwrap();
    verify(true, original, Some(original));
    apply(TaskbarMode::HiddenExpanded).unwrap();
    assert_eq!(session::handle(owner, WM_QUERYENDSESSION, false, false), 1);
    verify(false, original, None);
    assert!(read_taskbar_status().release_space);
    session::handle(owner, WM_ENDSESSION, false, false);
    verify(true, true, Some(original));
    println!("private taskbar: original={original}, opt-in, opt-out, release and cancelled shutdown passed");
    let initial = HOST.get().unwrap().writes;
    change(|host| {
        host.flags = 2;
        assert_ne!(DestroyWindow(host.windows[1]), 0);
        host.windows[1] = desktop_qa::window("HarborDock.TestSecondary", 0);
    });
    keep_taskbar_effect_alive();
    verify(true, false, Some(original));
    assert_eq!(HOST.get().unwrap().writes, initial);
    keep_taskbar_effect_alive();
    assert_eq!(HOST.get().unwrap().writes, initial);
    close_bars();
    change(|host| {
        host.windows = bars();
        host.flags = flags;
    });
    keep_taskbar_effect_alive();
    verify(true, true, Some(original));
    let writes = HOST.get().unwrap().writes;
    assert_eq!(writes - initial, usize::from(!original));
    keep_taskbar_effect_alive();
    assert_eq!(HOST.get().unwrap().writes, writes);
    if !original {
        close_bars();
        change(|host| {
            host.windows = bars();
            host.flags = flags;
            host.reject = true;
        });
        keep_taskbar_effect_alive();
        verify(true, false, Some(false));
        assert!(read_taskbar_status().release_space);
        assert_eq!(HOST.get().unwrap().writes, writes + 1);
        change(|host| host.reject = false);
        keep_taskbar_effect_alive();
        verify(true, false, Some(false));
        assert_eq!(HOST.get().unwrap().writes, writes + 1);
        apply(TaskbarMode::Hidden).unwrap();
        apply(TaskbarMode::HiddenExpanded).unwrap();
        verify(true, true, Some(false));
        println!("private taskbar: rebuild rejected, no repeated writes, explicit recovery passed");
    }
    *restore_lock(&TASKBAR_LOCK).unwrap() = None;
    if !original {
        change(|host| host.reject = true);
        assert!(restore_taskbar_for_shutdown().is_err());
        verify(false, true, Some(original));
        change(|host| host.reject = false);
    } else {
        assert_eq!(writes, 0);
    }
    restore_taskbar_for_shutdown().unwrap();
    verify(false, original, None);
    restore_taskbar_for_shutdown().unwrap();
    verify(false, original, None);
    println!("private taskbar: original={original}, replaced windows, saved recovery and repeat exit passed");
    close_bars();
    HOST.set(None);
    assert_ne!(DestroyWindow(owner), 0);
}

#[test]
fn private_taskbars_recover_the_original_bit_after_shell_and_session_changes() {
    const CHILD: &str = "HARBOR_PRIVATE_TASKBAR_CHECK";
    let temp = env::temp_dir().canonicalize().unwrap();
    if let Some(root) = env::var_os(CHILD) {
        let profile = PathBuf::from(root);
        assert_eq!(profile.canonicalize().unwrap().parent(), Some(temp.as_path()));
        assert_eq!(harbor_app_preferences::local_app_data_from_env(), Some(profile.clone()));
        assert_eq!(fs::read_dir(&profile).unwrap().count(), 0);
        desktop_qa::isolated(|| unsafe {
            exercise(true);
            exercise(false);
        });
        return;
    }
    let root = env::temp_dir().join(format!("HarborDock-Taskbar-{}", process::id()));
    fs::create_dir(&root).unwrap();
    let result = process::Command::new(env::current_exe().unwrap())
        .args(["--exact", "desktop_tools::taskbar_qa::private_taskbars_recover_the_original_bit_after_shell_and_session_changes", "--nocapture"])
        .env(CHILD, &root)
        .env("LOCALAPPDATA", &root)
        .env("APPDATA", root.join("roaming"))
        .status()
        .unwrap();
    assert!(result.success());
    assert!(root.join("HarborDesk/shell-state.json").is_file());
    assert_eq!(root.canonicalize().unwrap().parent(), Some(temp.as_path()));
    fs::remove_dir_all(root).unwrap();
}
