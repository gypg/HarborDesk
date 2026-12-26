use super::*;
use crate::running_apps;
use std::collections::{HashMap, HashSet};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

pub(super) fn isolated_desktop(check: impl FnOnce() + Send + 'static) {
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

pub(super) unsafe fn test_windows(count: usize) -> Vec<HWND> {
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
        scene.sync_running(&Default::default(), &apps, &[], before.clone(), 1440.0);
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
