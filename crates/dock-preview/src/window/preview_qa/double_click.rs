use super::*;

#[test]
fn restored_running_double_click_does_not_minimize_same_item() {
    unsafe fn check(dock: HWND) -> Result<(), String> {
        struct Fixture(HWND);

        impl Drop for Fixture {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.0); }
            }
        }

        assert_eq!(GetShellWindow(), 0);
        running_apps::USE_PRIVATE_ACTIVE_WINDOW.set(true);
        let fixture = Fixture(test_windows(1)[0]);
        let window = fixture.0;
        let expected_target = running_apps::WindowTarget::capture(window).unwrap();

        for (style_name, style) in [
            ("fusion", DockStyle::Fusion),
            ("macos", DockStyle::Classic),
            ("smooth", DockStyle::Smooth),
        ] {
            ShowWindow(window, SW_RESTORE);
            SetActiveWindow(window);
            assert_eq!(GetActiveWindow(), window);
            ShowWindow(window, SW_SHOWMINNOACTIVE);
            assert_ne!(IsIconic(window), 0);

            let (running, windows) =
                running_apps::enumerate(&mut HashMap::new(), &mut Vec::new(), &HashSet::new());
            assert_eq!(running.len(), 1);
            let (slot, bounds) = with(|ui| {
                assert!(ui.action_log.is_some());
                assert!(ui.pressed.is_none());
                ui.set_style(style);
                ui.scene.sync_running(
                    &ui.layout, &running, &[], windows, None, WIDTH as f32,
                );
                let slot = ui.scene.order.iter().copied()
                    .find(|&slot| ui.scene.running_target(slot) == Some(expected_target))
                    .unwrap();
                (slot, ui.scene.slots[slot])
            }).unwrap();
            let viewport = view(dock);
            let horizontal = viewport.ox + viewport.px(bounds.x + bounds.width * 0.5);
            let vertical = viewport.oy + viewport.px(bounds.y + bounds.height * 0.5);
            let position = horizontal as u16 as LPARAM | (vertical as u16 as LPARAM) << 16;
            let observe = |phase| {
                println!(
                    "style={style_name} phase={phase} slot={slot} target={window:#x} pid={} iconic={} foreground={:#x} private_active={:#x}",
                    expected_target.pid, IsIconic(window), GetForegroundWindow(), GetActiveWindow(),
                );
            };
            let emit = |phase, message, buttons| {
                assert!(
                    input::target(dock, horizontal, vertical) == Some(input::Target::Item(slot)),
                    "{style_name}: the same client point must hit the same running item",
                );
                assert_eq!(
                    with(|ui| ui.scene.running_target(slot)), Some(Some(expected_target)),
                );
                SendMessageW(dock, message, buttons, position);
                observe(phase);
            };

            observe("initial_minimized");
            emit("first_down", WM_LBUTTONDOWN, 1);
            emit("first_up", WM_LBUTTONUP, 0);
            assert_eq!(IsIconic(window), 0, "{style_name}: first click must restore");
            assert_eq!(GetActiveWindow(), window);
            assert_eq!(with(|ui| ui.suppress_app_double_click), Some(true));

            emit("second_dblclk", WM_LBUTTONDBLCLK, 1);
            assert_eq!(with(|ui| ui.pressed.is_none()), Some(true));
            assert_eq!(IsIconic(window), 0, "{style_name}: second press must keep the restored window");
            assert_eq!(GetActiveWindow(), window);
            emit("second_up", WM_LBUTTONUP, 0);
            assert_eq!(
                IsIconic(window), 0,
                "{style_name}: second click must not minimize the just-restored same item",
            );
            assert_eq!(GetActiveWindow(), window);
            assert_eq!(with(|ui| ui.pressed.is_none()), Some(true));
            assert_ne!(GetCapture(), dock);

            std::thread::sleep(std::time::Duration::from_millis(
                u64::from(GetDoubleClickTime()) + 20,
            ));
            emit("independent_down", WM_LBUTTONDOWN, 1);
            emit("independent_up", WM_LBUTTONUP, 0);
            assert_ne!(
                IsIconic(window), 0,
                "{style_name}: a later independent click must still minimize",
            );
            assert_eq!(with(|ui| ui.pressed.is_none()), Some(true));
            assert_ne!(GetCapture(), dock);
        }
        Ok(())
    }

    isolated_desktop(|| run(Run::HoverCheck(check)).unwrap());
}
