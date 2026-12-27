use super::*;
use windows::Win32::{System::Com::*, UI::Accessibility::*};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

unsafe fn messages() {
    let mut message = zeroed();
    while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) != 0 {
        DispatchMessageW(&message);
    }
}

unsafe fn client(check: impl FnOnce(IUIAutomation) + Send + 'static) {
    let desktop = GetThreadDesktop(GetCurrentThreadId());
    let worker = std::thread::spawn(move || {
        assert_ne!(SetThreadDesktop(desktop), 0);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        check(CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap());
        CoUninitialize();
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    while !worker.is_finished() {
        messages();
        assert!(Instant::now() < deadline, "UI Automation client timed out");
        std::thread::sleep(Duration::from_millis(4));
    }
    worker.join().unwrap();
    messages();
}

pub(in super::super) unsafe fn check_player_buttons(host: HWND) {
    client(move |automation| {
        let root = automation.ElementFromHandle(WinHwnd(host as _)).unwrap();
        let walker = automation.ControlViewWalker().unwrap();
        let next = walker.GetLastChildElement(&root).unwrap();
        let pause = walker.GetPreviousSiblingElement(&next).unwrap();
        let close = walker.GetPreviousSiblingElement(&pause).unwrap();
        for (element, label) in [
            (next, "Next track"),
            (pause, "Pause"),
            (close, "Close window"),
        ] {
            assert!(element
                .CurrentName()
                .unwrap()
                .to_string()
                .starts_with(label));
            assert!(element.CurrentIsEnabled().unwrap().as_bool());
            element
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .unwrap();
        }
    });
}

#[test]
fn screen_reader_finds_and_invokes_the_visible_window_button() {
    isolated_desktop(|| unsafe {
        for macos in [false, true] {
            let handles = test_windows(4);
            let first = handles[0];
            SetActiveWindow(handles[1]);
            present(
                0,
                fixture(Edge::Bottom, 1.0, macos, 960, 720),
                source(&handles),
                false,
            );
            let host = STATE.with(|cell| cell.borrow().hwnd);
            client(move |automation| {
                let root = automation.ElementFromHandle(WinHwnd(host as _)).unwrap();
                let walker = automation.ControlViewWalker().unwrap();
                let button = walker
                    .GetFirstChildElement(&root)
                    .expect("preview activation button");
                let name = button.CurrentName().unwrap().to_string();
                eprintln!("macos={macos} UIA name: {name}");
                assert!(name.contains("example") && name.contains(&format!("Window {first}")));
                assert_eq!(
                    button.CurrentControlType().unwrap(),
                    UIA_ButtonControlTypeId
                );
                let minimize = walker.GetNextSiblingElement(&button).unwrap();
                assert!(minimize
                    .CurrentName()
                    .unwrap()
                    .to_string()
                    .contains("Minimize"));
                let bounds = minimize.CurrentBoundingRectangle().unwrap();
                assert!(bounds.right > bounds.left && bounds.bottom > bounds.top);
                let invoke: IUIAutomationInvokePattern =
                    minimize.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
                invoke.Invoke().unwrap();
            });
            assert_ne!(IsIconic(first), 0);
            assert_eq!(GetActiveWindow(), handles[1]);
            let mut refreshed = source(&handles);
            refreshed.language = Language::SimplifiedChinese;
            refreshed.windows[0].title = "海港笔记".into();
            present(
                0,
                fixture(Edge::Bottom, 1.0, macos, 960, 720),
                refreshed,
                true,
            );
            client(move |automation| {
                let root = automation.ElementFromHandle(WinHwnd(host as _)).unwrap();
                let walker = automation.ControlViewWalker().unwrap();
                let button = walker.GetFirstChildElement(&root).unwrap();
                let name = button.CurrentName().unwrap().to_string();
                eprintln!("macos={macos} UIA minimized: {name}");
                assert!(name.contains("海港笔记") && name.contains("已最小化"));
                let restore = walker.GetNextSiblingElement(&button).unwrap();
                assert!(restore
                    .CurrentName()
                    .unwrap()
                    .to_string()
                    .starts_with("还原"));
                let close = walker.GetNextSiblingElement(&restore).unwrap();
                assert!(close
                    .CurrentName()
                    .unwrap()
                    .to_string()
                    .starts_with("关闭窗口"));
                let invoke: IUIAutomationInvokePattern =
                    restore.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
                invoke.Invoke().unwrap();
            });
            assert_eq!(IsIconic(first), 0);
            assert_eq!(GetActiveWindow(), first);
            assert!(!is_open());
            destroy();
            for handle in handles {
                DestroyWindow(handle);
            }
        }
    });
}

#[test]
fn screen_reader_closes_only_the_requested_window_and_rejects_reuse() {
    isolated_desktop(|| unsafe {
        for macos in [false, true] {
            let handles = test_windows(2);
            let first = handles[0];
            let second = handles[1];
            let anchor = fixture(Edge::Bottom, 1.25, macos, 1440, 960);
            present(0, anchor, source(&handles), false);
            let host = STATE.with_borrow(|state| state.hwnd);
            client(move |automation| {
                let root = automation.ElementFromHandle(WinHwnd(host as _)).unwrap();
                let walker = automation.ControlViewWalker().unwrap();
                let close = walker.GetLastChildElement(&root).unwrap();
                let name = close.CurrentName().unwrap().to_string();
                assert!(
                    name.starts_with("Close window") && name.contains(&format!("Window {second}"))
                );
                let invoke: IUIAutomationInvokePattern =
                    close.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
                invoke.Invoke().unwrap();
                let deadline = Instant::now() + Duration::from_secs(3);
                while IsWindow(second) != 0 {
                    assert!(Instant::now() < deadline, "window did not close");
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(invoke.Invoke().is_err());
            });
            assert_ne!(IsWindow(first), 0);
            destroy();
            DestroyWindow(first);
        }
    });
}

#[test]
fn screen_reader_discards_old_children_after_paging_and_hiding() {
    isolated_desktop(|| unsafe {
        for macos in [false, true] {
            let handles = test_windows(8);
            let original = handles[1];
            SetActiveWindow(original);
            let anchor = fixture(Edge::Bottom, 1.5, macos, 1440, 960);
            present(0, anchor, source(&handles), false);
            let host = STATE.with_borrow(|state| state.hwnd);
            client(move |automation| {
                let root = automation.ElementFromHandle(WinHwnd(host as _)).unwrap();
                let walker = automation.ControlViewWalker().unwrap();
                let first = walker.GetFirstChildElement(&root).unwrap();
                let old_name = first.CurrentName().unwrap();
                let stale: IUIAutomationInvokePattern =
                    first.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
                let next = walker.GetLastChildElement(&root).unwrap();
                assert_eq!(next.CurrentName().unwrap().to_string(), "Next page");
                let turn: IUIAutomationInvokePattern =
                    next.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
                turn.Invoke().unwrap();
                let deadline = Instant::now() + Duration::from_secs(3);
                let replacement = loop {
                    let current = walker.GetFirstChildElement(&root).unwrap();
                    if current.CurrentName().is_ok_and(|name| name != old_name) {
                        break current;
                    }
                    assert!(Instant::now() < deadline, "page did not change");
                    std::thread::sleep(Duration::from_millis(10));
                };
                assert!(first.CurrentName().is_err());
                assert!(stale.Invoke().is_err());
                SendMessageW(host, WM_MOUSEWHEEL, (120usize) << 16, 0);
                assert_eq!(
                    walker
                        .GetFirstChildElement(&root)
                        .unwrap()
                        .CurrentName()
                        .unwrap(),
                    old_name
                );
                assert!(stale.Invoke().is_err());
                assert!(replacement.CurrentName().is_err());
                let current = walker.GetFirstChildElement(&root).unwrap();
                SendMessageW(host, WM_CANCELMODE, 0, 0);
                assert!(current.CurrentName().is_err());
            });
            assert!(!is_open());
            assert_eq!(GetActiveWindow(), original);
            destroy();
            for handle in handles {
                DestroyWindow(handle);
            }
        }
    });
}

#[test]
fn screen_reader_tracks_overview_selection_filter_and_escape() {
    isolated_desktop(|| unsafe {
        for macos in [false, true] {
            let handles = test_windows(4);
            let original = handles[2];
            SetActiveWindow(original);
            assert!(overview::show(macos, Language::SimplifiedChinese, true));
            let host = STATE.with_borrow(|state| state.hwnd);
            client(move |automation| {
                let root = automation.ElementFromHandle(WinHwnd(host as _)).unwrap();
                let walker = automation.ControlViewWalker().unwrap();
                let first = walker.GetFirstChildElement(&root).unwrap();
                assert!(first.CurrentName().unwrap().to_string().ends_with("F1"));
                assert!(first.CurrentHasKeyboardFocus().unwrap().as_bool());
                let mut second = first.clone();
                for _ in 0..3 {
                    second = walker.GetNextSiblingElement(&second).unwrap();
                }
                SendMessageW(host, WM_KEYDOWN, VK_RIGHT as usize, 0);
                assert!(!first.CurrentHasKeyboardFocus().unwrap().as_bool());
                assert!(second.CurrentHasKeyboardFocus().unwrap().as_bool());
                first.SetFocus().unwrap();
                let deadline = Instant::now() + Duration::from_secs(3);
                while !first.CurrentHasKeyboardFocus().unwrap().as_bool() {
                    assert!(Instant::now() < deadline, "accessible focus did not move");
                    std::thread::sleep(Duration::from_millis(10));
                }
                SendMessageW(host, WM_CHAR, '港' as usize, 0);
                assert!(walker.GetFirstChildElement(&root).is_err());
                assert!(first.CurrentName().is_err());
                SendMessageW(host, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            });
            assert!(!is_open());
            assert_eq!(GetActiveWindow(), original);
            destroy();
            for handle in handles {
                DestroyWindow(handle);
            }
        }
    });
}
