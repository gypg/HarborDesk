mod double_click;
use super::*;
use crate::running_apps;
use std::collections::{HashMap, HashSet};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

pub(crate) fn isolated_desktop(check: impl FnOnce() + Send + 'static) {
    static NATIVE_CASE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _native_case = NATIVE_CASE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    unsafe {
        let name = wide(&format!(
            "HarborPreview-{}-{}",
            std::process::id(),
            GetCurrentThreadId()
        ));
        let desktop = CreateDesktopW(
            name.as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_ENUMERATE | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            null(),
        );
        assert_ne!(desktop, 0, "{}", std::io::Error::last_os_error());
        let result = std::thread::spawn(move || {
            assert_ne!(SetThreadDesktop(desktop), 0);
            check();
        })
        .join();
        CloseDesktop(desktop);
        result.unwrap();
    }
}

pub(crate) unsafe fn test_windows(count: usize) -> Vec<HWND> {
    let class = wide("HarborDesk.Studio.WebView2.v1");
    let module = GetModuleHandleW(null());
    let definition = WNDCLASSW {
        lpfnWndProc: Some(DefWindowProcW),
        hInstance: module,
        lpszClassName: class.as_ptr(),
        ..zeroed()
    };
    RegisterClassW(&definition);
    (0..count)
        .map(|index| {
            let title = wide(&format!("Preview {index}"));
            let hwnd = CreateWindowExW(
                WS_EX_APPWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                30,
                40,
                480,
                320,
                0,
                0,
                module,
                null(),
            );
            assert_ne!(hwnd, 0, "{}", std::io::Error::last_os_error());
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            hwnd
        })
        .collect()
}

#[test]
fn running_click_restores_minimized_but_never_reopens_a_hidden_window() {
    isolated_desktop(|| unsafe {
        let hwnd = test_windows(1)[0];
        let target = running_apps::WindowTarget::capture(hwnd).unwrap();
        ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        assert_ne!(IsIconic(hwnd), 0);
        running_apps::activate_or_toggle(target).unwrap();
        assert_eq!(IsIconic(hwnd), 0);
        ShowWindow(hwnd, SW_HIDE);
        let result = running_apps::activate_or_toggle(target);
        assert_eq!(IsWindowVisible(hwnd), 0);
        assert!(result.is_err());
        DestroyWindow(hwnd);
    });
}

#[test]
fn recent_double_click_does_not_activate_the_new_occupant_of_the_slot() {
    unsafe fn check(dock: HWND) -> Result<(), String> {
        let window = test_windows(1)[0];
        let (running, windows) =
            running_apps::enumerate(&mut HashMap::new(), &mut Vec::new(), &HashSet::new());
        assert_eq!(running.len(), 1);
        for classic in [false, true] {
            for neighbor in [true, false] {
                let mut recent = running.clone();
                if neighbor {
                    recent[0].exe_path.set_file_name("Other.exe");
                    recent[0].key = running_apps::path_key(&recent[0].exe_path);
                }
                let center = with(|ui| {
                    assert!(ui.action_log.is_some());
                    ui.set_style(classic);
                    ui.scene.sync_running(&ui.layout, &[], &recent, HashMap::new(), None, WIDTH as f32);
                    let slot = ui.scene.order.iter().copied().find(|&slot| ui.scene.is_recent(slot)).unwrap();
                    let bounds = ui.scene.slots[slot];
                    bounds.x + bounds.width * 0.5
                }).unwrap();
                let viewport = view(dock);
                let left = viewport.ox + viewport.px(center);
                let top = viewport.oy + viewport.px(120.);
                let position = left as u16 as LPARAM | (top as u16 as LPARAM) << 16;
                SendMessageW(dock, WM_LBUTTONDOWN, 1, position);
                SendMessageW(dock, WM_LBUTTONUP, 0, position);
                with(|ui| {
                    assert!(ui.scene.clear_launch());
                    ui.scene.sync_running(&ui.layout, &running, &[], windows.clone(), None, WIDTH as f32);
                });
                let Some(input::Target::Item(slot)) = input::target(dock, left, top) else {
                    panic!("the running app must occupy the former recent slot");
                };
                assert_eq!(with(|ui| ui.scene.running_hwnd(slot)), Some(Some(window)));
                ShowWindow(window, SW_SHOWMINNOACTIVE);
                SendMessageW(dock, WM_LBUTTONDBLCLK, 1, position);
                SendMessageW(dock, WM_LBUTTONUP, 0, position);
                assert_ne!(IsIconic(window), 0, "double click activated a running window");
                assert_eq!(with(|ui| ui.scene.launching(slot)), Some(false));
                SendMessageW(dock, WM_LBUTTONDOWN, 1, position);
                SendMessageW(dock, WM_LBUTTONUP, 0, position);
                assert_eq!(IsIconic(window), 0, "independent click must still restore");
            }
        }
        DestroyWindow(window);
        Ok(())
    }
    isolated_desktop(|| run(Run::HoverCheck(check)).unwrap());
}

#[test]
fn independent_windows_survive_hidden_owner_and_delayed_title() {
    isolated_desktop(|| unsafe {
        let handles = test_windows(8);
        let main = handles[0];
        let owner = handles[1];
        ShowWindow(owner, SW_HIDE);
        let player = handles[2];
        let untitled = handles[3];
        for (index, parent, style) in [
            (2, owner, 0),
            (3, main, WS_EX_APPWINDOW),
            (4, main, 0),
            (5, owner, WS_EX_TOOLWINDOW),
            (6, owner, WS_EX_NOACTIVATE),
            (7, 0, 0),
        ] {
            SetWindowLongPtrW(handles[index], GWL_EXSTYLE, style as isize);
            SetWindowLongPtrW(handles[index], GWLP_HWNDPARENT, parent);
        }
        SetWindowTextW(untitled, wide("").as_ptr());
        SetWindowTextW(handles[7], wide(" ").as_ptr());
        assert_eq!(GetWindow(player, GW_OWNER), owner);
        assert_eq!(GetWindow(untitled, GW_OWNER), main);
        let expected = HashSet::from([main, player, untitled]);
        let key = running_apps::path_key(&std::env::current_exe().unwrap());
        let mut cache = HashMap::new();
        let mut order = Vec::new();
        let mut scan = |pinned| running_apps::enumerate(&mut cache, &mut order, &pinned);
        let (apps, groups) = scan(HashSet::new());
        assert_eq!(apps.len(), 1);
        let windows = &groups[&key];
        println!("visible group: {} main={} player={} untitled={}", windows.len(), windows.iter().any(|item| item.target.hwnd == main), windows.iter().any(|item| item.target.hwnd == player), windows.iter().any(|item| item.target.hwnd == untitled));
        let targets = |items: &[running_apps::AppWindow]| {
            items.iter().map(|window| window.target.hwnd).collect::<HashSet<_>>()
        };
        assert_eq!(targets(windows), expected);
        assert!(windows.iter().all(|item| !item.title.trim().is_empty()));
        assert_eq!(targets(&running_apps::overview_windows()), expected);
        let (apps, pinned) = scan(HashSet::from([key.clone()]));
        assert!(apps.is_empty());
        assert_eq!(targets(&pinned[&key]), expected);
        SetWindowTextW(untitled, wide("Player").as_ptr());
        ShowWindow(player, SW_SHOWMINNOACTIVE);
        let updated = scan(HashSet::new()).1;
        assert_eq!(targets(&updated[&key]), expected);
        assert!(updated[&key].iter().any(|item| item.target.hwnd == untitled && item.title == "Player"));
        assert!(updated[&key].iter().any(|item| item.target.hwnd == player && item.minimized));
        for handle in handles {
            if IsWindow(handle) != 0 {
                DestroyWindow(handle);
            }
        }
    });
}

#[test]
fn closing_secondary_window_changes_snapshot_with_same_primary() {
    isolated_desktop(|| unsafe {
        let handles = test_windows(3);
        let mut cache = HashMap::new();
        let mut order = Vec::new();
        let mut scan = || running_apps::enumerate(&mut cache, &mut order, &HashSet::new());
        let (apps, before) = scan();
        assert_eq!(apps.len(), 1);
        let key = &apps[0].key;
        assert_eq!(before[key].len(), 3);
        let primary = before[key][0].target.hwnd;
        let secondary = handles
            .into_iter()
            .find(|handle| *handle != primary)
            .unwrap();
        let mut scene = Scene::default();
        scene.sync_running(&Default::default(), &apps, &[], before.clone(), None, 1440.0);
        let item = scene
            .order
            .iter()
            .copied()
            .find(|&slot| scene.running_key(slot) == Some(key))
            .unwrap();
        assert_eq!(scene.preview(item).unwrap().1.len(), 3);
        assert_ne!(DestroyWindow(secondary), 0);
        let (_, after) = scan();
        assert_ne!(
            before, after,
            "closing a secondary window must invalidate the preview"
        );
        assert!(scene.update_windows(after));
        assert_eq!(scene.running_hwnd(item), Some(primary));
        assert_eq!(scene.preview(item).unwrap().1.len(), 2);
        let extra = test_windows(1)[0];
        SetWindowPos(
            extra,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        assert!(scene.update_windows(scan().1));
        assert_eq!(scene.running_hwnd(item), Some(primary));
        assert_eq!(scene.preview(item).unwrap().1.len(), 3);
        SetWindowTextW(extra, wide("D").as_ptr());
        assert!(scene.update_windows(scan().1));
        assert!(!scene.update_windows(scan().1));
        assert!(scene
            .preview(item)
            .unwrap()
            .1
            .iter()
            .any(|window| window.title == "D"));
    });
}
