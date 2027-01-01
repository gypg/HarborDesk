use super::*;
use harbor_app_preferences::shell_state;
use windows_sys::Win32::System::StationsAndDesktops::*;

unsafe fn send_pointer(hwnd: HWND, message: u32, screen: POINT) {
    let mut client = screen;
    assert_ne!(ScreenToClient(hwnd, &mut client), 0);
    let position = (client.x as u16 as isize) | ((client.y as u16 as isize) << 16);
    SendMessageW(
        hwnd,
        message,
        usize::from(message != WM_LBUTTONUP),
        position,
    );
}

unsafe fn grab(hwnd: HWND) -> POINT {
    let cell = slot(hwnd).unwrap();
    let mut point = {
        let state = cell.borrow();
        let model = build_model(&state);
        let mut point = POINT {
            x: 0,
            y: ((PAD_TOP + 12.0) * state.scale).round() as i32,
        };
        point.x = (20..model.pill_w as i32 - 20)
            .map(|along| ((PAD_X + along as f32) * state.scale).round() as i32)
            .find(|along| hit_at_client(&state, *along, point.y) == (None, true))
            .unwrap();
        point
    };
    assert_ne!(ClientToScreen(hwnd, &mut point), 0);
    send_pointer(hwnd, WM_LBUTTONDOWN, point);
    assert_eq!(GetCapture(), hwnd);
    point
}

unsafe fn check_drag(hwnd: HWND) {
    let cell = slot(hwnd).unwrap();
    let scale = cell.borrow().scale;
    let original = cell.borrow().anchor_center_x;
    for offset in [150, -150, 0, 110] {
        let mut point = grab(hwnd);
        let target = original + (offset as f32 * scale).round() as i32;
        point.x += target - cell.borrow().anchor_center_x;
        send_pointer(hwnd, WM_MOUSEMOVE, point);
        eprintln!("native drag to {offset} DIP, release");
        send_pointer(hwnd, WM_LBUTTONUP, point);
        assert_ne!(IsWindow(hwnd), 0);
        assert_eq!(GetCapture(), 0);
        assert!(!cell.borrow().expanded);
        assert!(cell.borrow().anchor_center_x.abs_diff(target) <= 1);
        assert!(
            shell_state::load_from_env()
                .island_offset_x
                .abs_diff(offset)
                <= 1
        );
    }
    let saved = shell_state::load_from_env().island_offset_x;
    for cancel in [
        WM_CANCELMODE,
        WM_CAPTURECHANGED,
        WM_KEYDOWN,
        WM_WTSSESSION_CHANGE,
        WM_MOUSEMOVE,
    ] {
        let mut point = grab(hwnd);
        point.x -= 180;
        point.y += 55;
        send_pointer(hwnd, WM_MOUSEMOVE, point);
        match cancel {
            WM_CAPTURECHANGED => {
                ReleaseCapture();
            }
            WM_KEYDOWN => assert!(key(hwnd, VK_ESCAPE as usize, false)),
            WM_WTSSESSION_CHANGE => {
                SendMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize, 0);
                assert!(cell.borrow().session_watch.paused());
                assert!(cell.borrow().movement.is_none());
                assert_eq!(GetCapture(), 0);
                SendMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize, 0);
                assert!(!cell.borrow().session_watch.paused());
            }
            WM_MOUSEMOVE => {
                SendMessageW(hwnd, WM_MOUSEMOVE, 0, 0);
            }
            _ => {
                SendMessageW(hwnd, WM_CANCELMODE, 0, 0);
            }
        }
        assert_eq!(GetCapture(), 0);
        assert!(cell.borrow().movement.is_none());
        send_pointer(hwnd, WM_LBUTTONUP, point);
        assert!(!cell.borrow().expanded);
        assert_eq!(shell_state::load_from_env().island_offset_x, saved);
        assert!(
            cell.borrow()
                .anchor_center_x
                .abs_diff(original + (saved as f32 * scale).round() as i32)
                <= 1
        );
    }
    let mut fast = grab(hwnd);
    fast.y += (65.0 * scale).round() as i32;
    send_pointer(hwnd, WM_LBUTTONUP, fast);
    let persisted = shell_state::load_from_env();
    assert_eq!(persisted.island_offset_x, saved);
    assert!(persisted.island_top_y.unwrap().abs_diff(73) <= 2);
    assert!(!cell.borrow().expanded);
    let point = grab(hwnd);
    send_pointer(hwnd, WM_LBUTTONUP, point);
    assert!(cell.borrow().expanded);
    SendMessageW(hwnd, WM_CLOSE, 0, 0);
}

unsafe fn check_display_power(hwnd: HWND) {
    #[repr(C)]
    struct DisplayStatus {
        setting: windows_sys::core::GUID,
        length: u32,
        status: u32,
    }
    let display = |status| {
        let event = DisplayStatus {
            setting: windows_sys::core::GUID::from_u128(0x2b84c20e_ad23_4ddf_93db_05ffbd7efca5),
            length: 4,
            status,
        };
        SendMessageW(
            hwnd,
            WM_POWERBROADCAST,
            PBT_POWERSETTINGCHANGE as usize,
            &event as *const _ as isize,
        );
    };
    let cell = slot(hwnd).unwrap();
    {
        let mut state = cell.borrow_mut();
        state.compact_sampler.set_active(true);
        state.session.command(Command::Preset(15));
        state.activities = state.session.command(Command::Toggle);
    }
    assert_ne!(cell.borrow().hover_interval_ms, 0);
    display(0);
    assert_eq!(
        cell.borrow().hover_interval_ms,
        0,
        "screen off without locking"
    );
    assert!(!cell.borrow().compact_sampler.is_active());
    assert!(!cell.borrow().anim_running);
    let due = cell.borrow().activity_due;
    std::thread::sleep(std::time::Duration::from_millis(1120));
    SendMessageW(hwnd, WM_TIMER, HOVER_TIMER, 0);
    assert_eq!(cell.borrow().activity_due, due);
    SendMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize, 0);
    display(1);
    assert_eq!(cell.borrow().hover_interval_ms, 0);
    SendMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize, 0);
    assert_ne!(cell.borrow().hover_interval_ms, 0);
    assert!(cell.borrow().activities.focus.seconds < 900);
    SendMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize, 0);
    display(0);
    SendMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize, 0);
    assert_eq!(cell.borrow().hover_interval_ms, 0);
    display(2);
    assert_ne!(cell.borrow().hover_interval_ms, 0);
    eprintln!("display off, both lock orders, dim, focus deadline passed");
}

unsafe fn check_key_repeats(hwnd: HWND) {
    let cell = slot(hwnd).unwrap();
    for shortcut in [VK_SPACE, VK_RETURN] {
        assert!(!cell.borrow().expanded);
        assert!(key(hwnd, shortcut as usize, false));
        assert!(key(hwnd, shortcut as usize, true));
        assert!(cell.borrow().expanded);
        assert!(key(hwnd, VK_ESCAPE as usize, false));
        assert!(key(hwnd, VK_ESCAPE as usize, true));
        assert!(!cell.borrow().expanded);
        let mut pending: MSG = zeroed();
        assert_eq!(PeekMessageW(&mut pending, hwnd, WM_CLOSE, WM_CLOSE, PM_NOREMOVE), 0);
    }
}

#[test]
fn dragging_island_keeps_host_alive_and_persists_position() {
    const CHILD: &str = "HARBOR_ISLAND_DRAG_QA";
    let Some(local) = std::env::var_os(CHILD) else {
        let temp = std::env::temp_dir();
        let root = temp.join(format!("HarborIslandDrag-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "win32::drag_tests::dragging_island_keeps_host_alive_and_persists_position",
                "--nocapture",
            ])
            .env(CHILD, &root)
            .env("LOCALAPPDATA", &root)
            .env_remove("HARBORDOCK_COEXIST_ROOT")
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        assert!(root.join("HarborDesk/shell-state.json").is_file());
        assert_eq!(
            root.canonicalize().unwrap().parent(),
            Some(temp.canonicalize().unwrap().as_path())
        );
        std::fs::remove_dir_all(root).unwrap();
        return;
    };
    assert_eq!(Some(local), std::env::var_os("LOCALAPPDATA"));
    unsafe {
        let name = wide(&format!("HarborIsland-{}", std::process::id()));
        let access = DESKTOP_CREATEWINDOW
            | DESKTOP_CREATEMENU
            | DESKTOP_READOBJECTS
            | DESKTOP_WRITEOBJECTS
            | DESKTOP_ENUMERATE;
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, access, null());
        assert_ne!(desktop, 0);
        let result = std::thread::spawn(move || {
            assert_ne!(SetThreadDesktop(desktop), 0);
            assert_eq!(GetShellWindow(), 0);
            shell_state::update_in_env(|saved| saved.island_auto_hide = false).unwrap();
            let options = Options::new(crate::Profile::default_profile().unwrap());
            run_window(options.clone(), |hwnd| check_drag(hwnd)).unwrap();
            run_window(options, |hwnd| {
                let state = slot(hwnd).unwrap().borrow();
                let area = state.last_monitor_area;
                let center = area.left + (area.right - area.left) / 2;
                assert!(
                    state
                        .anchor_top_y
                        .abs_diff(area.top + (73.0 * state.scale).round() as i32)
                        <= 2
                );
                assert!(
                    state
                        .anchor_center_x
                        .abs_diff(center + (110.0 * state.scale).round() as i32)
                        <= 2
                );
                drop(state);
                check_display_power(hwnd);
                check_key_repeats(hwnd);
                let original = harbor_app_preferences::shell_state::load_from_env();
                let failed = crate::apply_enabled_change(!original.island_enabled, || {
                    let current = harbor_app_preferences::shell_state::load_from_env();
                    assert_ne!(current.island_enabled, original.island_enabled);
                    Err("dispatch failed".into())
                });
                assert_eq!(failed, Err("dispatch failed".into()));
                assert_eq!(harbor_app_preferences::shell_state::load_from_env(), original);
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
            })
            .unwrap();
        })
        .join();
        CloseDesktop(desktop);
        result.unwrap();
    }
}
