mod hover;
pub(super) mod reader;

use super::*;
use crate::window::preview_qa::{isolated_desktop, test_windows};

pub(super) fn fixture(edge: Edge, scale: f32, macos: bool, width: i32, height: i32) -> Anchor {
    let work = WinRect {
        left: -width,
        top: -40,
        right: 0,
        bottom: height - 40,
    };
    let left = if edge == Edge::Right {
        -70
    } else {
        work.left + 10
    };
    let top = if edge == Edge::Bottom {
        work.bottom - 70
    } else {
        work.top + 10
    };
    let icon = WinRect {
        left,
        top,
        right: left + 60,
        bottom: top + 60,
    };
    Anchor {
        work,
        icon,
        edge,
        scale,
        macos,
    }
}

pub(super) fn source(handles: &[HWND]) -> Source {
    let windows = handles
        .iter()
        .map(|&hwnd| AppWindow {
            target: WindowTarget {
                hwnd,
                pid: std::process::id(),
            },
            title: format!("Window {hwnd}"),
            program: "example.exe".into(),
            minimized: unsafe { IsIconic(hwnd) != 0 },
        })
        .collect();
    Source {
        item: 7,
        key: "example.exe".into(),
        windows,
        language: Language::English,
        reduced: true,
    }
}

#[test]
fn wallpaper_tint_renders_both_previews_and_returns_to_the_same_pixels() {
    use harbor_dock_theme::{palette, Palette, SystemColors};
    isolated_desktop(|| unsafe {
        let handle = test_windows(1)[0];
        let dark = Palette::from_wallpaper(&[0xff501216]).unwrap();
        let light = Palette::from_wallpaper(&[0xffd4f5ff]).unwrap();
        let gray = Palette::from_wallpaper(&[0xff808080]).unwrap();
        let contrast = palette(
            None,
            Some(SystemColors {
                window: 0,
                text: 0xffffff,
                highlight: 0xffff00,
                highlight_text: 0,
            }),
        )
        .unwrap();
        let renderer = ChromeRenderer::new().unwrap();
        for macos in [false, true] {
            let anchor = fixture(Edge::Bottom, 1.25, macos, 1280, 900);
            let layout = Layout::new(anchor, 1, 0).unwrap();
            let screen = layout.screen;
            let mut gallery =
                Gallery::new(ensure_window(0, false), source(&[handle]), layout, None);
            let mut draw = |colors| {
                gallery.theme = Theme::from_palette(colors);
                let pixels = crate::chrome::offline(
                    screen.right - screen.left,
                    screen.bottom - screen.top,
                    |dc| {
                        renderer
                            .paint(WinHdc(dc as _), &gallery)
                            .map_err(|error| error.to_string())
                    },
                )
                .unwrap();
                assert_eq!(pixels[0] & 0xffffff, colors.background);
                assert!(pixels.iter().any(|pixel| pixel & 0xffffff == colors.text));
                pixels
            };
            let before = draw(dark);
            for colors in [light, gray, contrast] {
                assert!(draw(colors) != before);
            }
            assert!(draw(dark) == before);
        }
        destroy();
        DestroyWindow(handle);
    });
}

#[test]
fn every_card_and_button_is_reachable_at_each_edge_and_scale() {
    let windows = source(&(1..=23).collect::<Vec<_>>()).windows;
    for macos in [false, true] {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                for (width, height) in [(520, 390), (1920, 1080), (3840, 2160)] {
                    let anchor = fixture(edge, scale, macos, width, height);
                    let last = Layout::new(anchor, windows.len(), usize::MAX).unwrap();
                    assert_eq!(last.first + last.cards.len(), windows.len());
                    let mut seen = 0;
                    for page in 0..last.pages {
                        let layout = Layout::new(anchor, windows.len(), page).unwrap();
                        let screen = layout.screen;
                        assert_eq!(screen, last.screen);
                        assert!(
                            screen.left >= anchor.work.left && screen.right <= anchor.work.right
                        );
                        assert!(
                            screen.top >= anchor.work.top && screen.bottom <= anchor.work.bottom
                        );
                        assert!(layout.over_bridge(anchor.icon.left + 20, anchor.icon.top + 20));
                        assert_eq!(layout.first, seen);
                        for card in &layout.cards {
                            let target = windows[seen].target;
                            let (minimize, close) =
                                layout::buttons((card.right - card.left) as f32 / scale, macos);
                            for (center, action) in
                                [(minimize, Action::Minimize), (close, Action::Close)]
                            {
                                let position = layout.hit(
                                    &windows,
                                    card.left + (center * scale) as i32,
                                    card.top + (layout::HEADER * scale * 0.5) as i32,
                                );
                                assert_eq!(position, Some(Hit::Window(target, action)));
                            }
                            assert_eq!(
                                layout.hit(&windows, card.left + 22, card.bottom - 20),
                                Some(Hit::Window(target, Action::Activate))
                            );
                            assert_eq!(layout.hit(&windows, card.right, card.top), None);
                            seen += 1;
                        }
                    }
                    assert_eq!(seen, windows.len());
                }
            }
        }
    }
    assert!(Layout::new(fixture(Edge::Top, 2.0, false, 120, 90), 3, 0).is_none());
}

#[test]
fn thumb_dest_preserves_aspect_ratio_and_stays_inside_well() {
    let card = WinRect {
        left: 260,
        top: 200,
        right: 518,
        bottom: 382,
    };
    for size in [
        WinSize { cx: 1920, cy: 1080 },
        WinSize { cx: 600, cy: 1200 },
        WinSize { cx: 100, cy: 80 },
    ] {
        let dest = layout::thumbnail_rect(card, size, 1.0, true).unwrap();
        assert!(dest.left >= card.left + 10 && dest.right <= card.right - 10);
        assert!(dest.top >= card.top + 36 && dest.bottom <= card.bottom - 31);
        let ratio = (dest.right - dest.left) as f32 / (dest.bottom - dest.top) as f32;
        assert!((ratio - size.cx as f32 / size.cy as f32).abs() < 0.02);
    }
    assert!(layout::thumbnail_rect(card, WinSize::default(), 1.0, false).is_none());
}

fn position(index: usize, action: Action) -> LPARAM {
    STATE.with(|cell| {
        let state = cell.borrow();
        let layout = &state.gallery.as_ref().unwrap().layout;
        let card = layout.cards[index];
        let (minimize, close) =
            layout::buttons((card.right - card.left) as f32, layout.anchor.macos);
        let horizontal = card.left
            + match action {
                Action::Close => close as i32,
                Action::Activate => 100,
                _ => minimize as i32,
            };
        let vertical = card.top + if action == Action::Activate { 80 } else { 17 };
        (vertical as LPARAM) << 16 | horizontal as LPARAM
    })
}

unsafe fn click(hwnd: HWND, index: usize, action: Action) {
    let point = position(index, action);
    SendMessageW(hwnd, WM_LBUTTONDOWN, 0, point);
    SendMessageW(hwnd, WM_LBUTTONUP, 0, point);
    let mut message: MSG = zeroed();
    while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) != 0 {
        DispatchMessageW(&message);
    }
}

#[test]
fn overview_grid_reaches_every_window_across_monitors_and_scales() {
    let windows = source(&(1..=37).collect::<Vec<_>>()).windows;
    for macos in [false, true] {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for (width, height) in [(800, 600), (1080, 1920), (1920, 1080), (3840, 2160)] {
                let anchor = fixture(Edge::Bottom, scale, macos, width, height);
                assert!(Layout::grid(anchor, 0, 0).unwrap().cards.is_empty());
                let last = Layout::grid(anchor, windows.len(), usize::MAX).unwrap();
                let mut seen = 0;
                for page in 0..last.pages {
                    let layout = Layout::grid(anchor, windows.len(), page).unwrap();
                    assert_eq!(layout.screen, last.screen);
                    assert!(
                        layout.screen.left >= anchor.work.left
                            && layout.screen.right <= anchor.work.right
                    );
                    assert!(
                        layout.screen.top >= anchor.work.top
                            && layout.screen.bottom <= anchor.work.bottom
                    );
                    for card in &layout.cards {
                        assert_eq!(
                            layout.hit(
                                &windows,
                                (card.left + card.right) / 2,
                                (card.top + card.bottom) / 2
                            ),
                            Some(Hit::Window(windows[seen].target, Action::Activate))
                        );
                        seen += 1;
                    }
                }
                assert_eq!(seen, windows.len());
            }
        }
    }
}

#[test]
fn overview_filters_unicode_and_numbered_selection_respects_ime_and_closed_windows() {
    isolated_desktop(|| unsafe {
        for macos in [false, true] {
            let handles = test_windows(4);
            let original = handles[3];
            for handle in &handles[..2] {
                SetWindowTextW(*handle, wide("海港 2026").as_ptr());
            }
            SetActiveWindow(original);
            assert!(overview::show(macos, Language::English, true));
            let host = STATE.with(|cell| cell.borrow().hwnd);
            let input = |text: &str| {
                for unit in text.encode_utf16() {
                    SendMessageW(host, WM_CHAR, unit as usize, 0);
                }
            };
            let targets = || {
                STATE.with(|cell| {
                    cell.borrow()
                        .gallery
                        .as_ref()
                        .unwrap()
                        .source
                        .windows
                        .iter()
                        .map(|window| window.target.hwnd)
                        .collect::<Vec<_>>()
                })
            };
            let key = |key: u16| SendMessageW(host, WM_KEYDOWN, key as usize, 0);
            input("harbordock 海港 2");
            assert_eq!(targets().len(), 2);
            SendMessageW(host, WM_IME_STARTCOMPOSITION, 0, 0);
            key(VK_F1);
            key(VK_1);
            key(VK_RETURN);
            assert_eq!(GetActiveWindow(), host);
            SendMessageW(host, WM_IME_CHAR, '错' as usize, 0);
            assert_eq!(targets().len(), 2);
            SendMessageW(host, WM_IME_ENDCOMPOSITION, 0, 0);
            assert!(targets().is_empty());
            key(VK_RETURN);
            input("\u{8}");
            let matched = targets();
            assert_eq!(matched.len(), 2);
            DestroyWindow(matched[0]);
            key(VK_F1);
            assert_eq!(GetActiveWindow(), host);
            assert_eq!(targets(), vec![matched[1]]);
            SendMessageW(host, WM_KEYDOWN, VK_F1 as usize, 1 << 30);
            assert_eq!(GetActiveWindow(), host);
            key(VK_F1);
            assert_eq!(GetActiveWindow(), matched[1]);
            assert!(overview::show(macos, Language::English, true));
            input("不存在");
            key(VK_ESCAPE);
            assert_eq!(GetActiveWindow(), matched[1]);
            destroy();
            for handle in handles {
                if IsWindow(handle) != 0 {
                    DestroyWindow(handle);
                }
            }
        }
    });
}

#[test]
fn overview_navigates_live_windows_and_restores_focus_on_escape() {
    isolated_desktop(|| unsafe {
        for macos in [false, true] {
            let handles = test_windows(15);
            let original = handles[3];
            SetActiveWindow(original);
            assert!(overview::show(macos, Language::English, true));
            let host = STATE.with(|cell| cell.borrow().hwnd);
            let selected = || {
                STATE.with(|cell| {
                    cell.borrow()
                        .gallery
                        .as_ref()?
                        .navigation
                        .as_ref()?
                        .selected
                })
            };
            let send = |key: u16| SendMessageW(host, WM_KEYDOWN, key as usize, 0);
            assert_eq!(GetActiveWindow(), host);
            UpdateWindow(host);
            let thumbs = STATE.with(|cell| {
                let state = cell.borrow();
                let gallery = state.gallery.as_ref().unwrap();
                assert_eq!(gallery.source.windows.len(), handles.len());
                assert!(state.renderer.is_some());
                let thumbs = gallery
                    .thumbnails
                    .iter()
                    .flatten()
                    .map(|thumbnail| thumbnail.0)
                    .collect::<Vec<_>>();
                if DwmIsCompositionEnabled().is_ok_and(|enabled| enabled.as_bool()) {
                    assert_eq!(thumbs.len(), gallery.layout.cards.len());
                }
                eprintln!(
                    "overview macos={macos} windows={} live={}",
                    handles.len(),
                    thumbs.len()
                );
                thumbs
            });
            let initial = selected();
            send(VK_RIGHT);
            assert_ne!(selected(), initial);
            send(VK_END);
            for thumb in thumbs {
                assert!(DwmQueryThumbnailSourceSize(thumb).is_err());
            }
            send(VK_ESCAPE);
            assert!(!is_open());
            assert_eq!(GetActiveWindow(), original);
            assert!(overview::show(macos, Language::English, true));
            send(VK_END);
            let last = selected().unwrap();
            ShowWindow(last.hwnd, SW_SHOWMINNOACTIVE);
            overview::refresh(host);
            assert_eq!(selected(), Some(last));
            send(VK_RETURN);
            assert_eq!(GetActiveWindow(), last.hwnd);
            assert_eq!(IsIconic(last.hwnd), 0);
            assert!(overview::show(macos, Language::English, true));
            send(VK_RIGHT);
            let lost = selected().unwrap();
            let pressed = position(0, Action::Activate);
            SendMessageW(host, WM_LBUTTONDOWN, 0, pressed);
            DestroyWindow(lost.hwnd);
            overview::refresh(host);
            SendMessageW(host, WM_LBUTTONUP, 0, pressed);
            assert_eq!(selected(), None);
            send(VK_RETURN);
            assert_eq!(GetActiveWindow(), host);
            let extra = test_windows(1)[0];
            overview::refresh(host);
            send(VK_END);
            assert_eq!(selected().unwrap().hwnd, extra);
            send(VK_HOME);
            let first = selected().unwrap();
            click(host, 0, Action::Activate);
            assert_eq!(GetActiveWindow(), first.hwnd);
            assert!(!is_open());
            present(
                0,
                fixture(Edge::Bottom, 1.0, macos, 960, 720),
                source(&[extra]),
                false,
            );
            assert!(is_open() && !overview::active());
            destroy();
            for handle in handles.into_iter().chain([extra]) {
                if IsWindow(handle) != 0 {
                    DestroyWindow(handle);
                }
            }
        }
    });
}

#[test]
fn restore_runs_on_the_selected_windows_ui_thread() {
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    isolated_desktop(|| unsafe {
        let desktop = GetThreadDesktop(GetCurrentThreadId());
        let (send, receive) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            assert_ne!(SetThreadDesktop(desktop), 0);
            let handles = test_windows(2);
            for &window in &handles {
                ShowWindow(window, SW_SHOWMINNOACTIVE);
            }
            send.send(handles.clone()).unwrap();
            let mut message = zeroed();
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(5) {
                while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                }
                if IsIconic(handles[1]) == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let result = (IsIconic(handles[0]) != 0, IsIconic(handles[1]) != 0);
            for window in handles {
                DestroyWindow(window);
            }
            result
        });
        let handles = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        let cards = source(&handles);
        assert!(cards.windows.iter().all(|window| window.minimized));
        present(0, fixture(Edge::Bottom, 1.0, true, 960, 720), cards, false);
        let host = STATE.with(|cell| cell.borrow().hwnd);
        click(host, 1, Action::Restore);
        assert_eq!(worker.join().unwrap(), (true, false));
        assert!(!is_open());
        destroy();
    });
}

#[test]
fn disabled_window_activates_its_own_visible_modal_dialog() {
    isolated_desktop(|| unsafe {
        let handles = test_windows(3);
        let owner = handles[1];
        let dialog = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            wide("Save changes?").as_ptr(),
            WS_POPUP | WS_CAPTION,
            30,
            40,
            260,
            140,
            owner,
            0,
            GetModuleHandleW(null()),
            null(),
        );
        assert_ne!(dialog, 0);
        EnableWindow(owner, 0);
        ShowWindow(dialog, SW_SHOW);
        SetActiveWindow(dialog);
        SetActiveWindow(handles[0]);
        assert_eq!(GetLastActivePopup(owner), dialog);
        assert_eq!(GetActiveWindow(), handles[0]);
        present(
            0,
            fixture(Edge::Bottom, 1.0, false, 960, 720),
            source(&handles),
            false,
        );
        let host = STATE.with(|cell| cell.borrow().hwnd);
        click(host, 1, Action::Activate);
        assert_eq!(GetActiveWindow(), dialog);
        assert!(!is_open());
        destroy();
        DestroyWindow(dialog);
        for handle in handles {
            DestroyWindow(handle);
        }
    });
}

#[test]
fn dragging_a_card_back_or_cancelling_never_invokes_click() {
    isolated_desktop(|| unsafe {
        for macos in [false, true] {
            let handles = test_windows(2);
            let anchor = fixture(Edge::Bottom, 1.0, macos, 960, 720);
            present(0, anchor, source(&handles), false);
            let host = STATE.with(|cell| cell.borrow().hwnd);
            let press = position(0, Action::Activate);
            let mut before = zeroed();
            GetWindowRect(handles[0], &mut before);
            for cancel in [0, WM_DISPLAYCHANGE, WM_CANCELMODE, WM_KEYDOWN] {
                present(0, anchor, source(&handles), false);
                SendMessageW(host, WM_LBUTTONDOWN, 1, press);
                SendMessageW(host, WM_MOUSEMOVE, 1, press + 100);
                if cancel != 0 {
                    SendMessageW(host, cancel, VK_ESCAPE as usize, 0);
                }
                SendMessageW(host, WM_LBUTTONUP, 0, press);
                if cancel == 0 {
                    assert!(is_open());
                }
                assert_ne!(GetCapture(), host);
                let mut after = zeroed();
                GetWindowRect(handles[0], &mut after);
                assert_eq!(rect(before), rect(after));
            }
            present(0, anchor, source(&handles), false);
            click(host, 0, Action::Activate);
            assert_eq!(GetActiveWindow(), handles[0]);
            destroy();
            for handle in handles {
                DestroyWindow(handle);
            }
        }
    });
}

#[test]
fn private_desktop_native_cards_and_stale_press_guards() {
    isolated_desktop(|| unsafe {
        for macos in [false, true] {
            let handles = test_windows(8);
            let anchor = fixture(Edge::Bottom, 1.0, macos, 960, 720);
            present(0, anchor, source(&handles), false);
            let hwnd = STATE.with(|cell| cell.borrow().hwnd);
            assert_ne!(hwnd, 0);
            UpdateWindow(hwnd);
            let thumbs = STATE.with(|cell| {
                let state = cell.borrow();
                assert!(state.renderer.is_some());
                let gallery = state.gallery.as_ref().unwrap();
                assert_eq!(gallery.layout.cards.len(), 3);
                gallery
                    .thumbnails
                    .iter()
                    .flatten()
                    .map(|thumb| thumb.0)
                    .collect::<Vec<_>>()
            });
            eprintln!("macos={macos} live thumbnails={}", thumbs.len());
            if DwmIsCompositionEnabled().is_ok_and(|enabled| enabled.as_bool()) {
                assert_eq!(thumbs.len(), 3);
            }
            let close = position(1, Action::Close);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, close);
            SendMessageW(hwnd, WM_LBUTTONDOWN, 0, close);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, position(1, Action::Minimize));
            SendMessageW(hwnd, WM_LBUTTONDOWN, 0, close);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, position(2, Action::Close));
            SendMessageW(hwnd, WM_LBUTTONDOWN, 0, close);
            SendMessageW(hwnd, WM_MOUSEWHEEL, (-60i16 as u16 as usize) << 16, 0);
            SendMessageW(hwnd, WM_MOUSEWHEEL, (-60i16 as u16 as usize) << 16, 0);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, close);
            assert_eq!(
                STATE.with(|cell| cell.borrow().gallery.as_ref().unwrap().layout.page),
                1
            );
            for thumb in thumbs {
                assert!(DwmQueryThumbnailSourceSize(thumb).is_err());
            }
            SendMessageW(hwnd, WM_MOUSEWHEEL, 120 << 16, 0);
            click(hwnd, 2, Action::Minimize);
            assert_ne!(IsIconic(handles[2]), 0);
            assert_eq!(IsIconic(handles[1]), 0);
            assert!(handles.iter().all(|&handle| IsWindow(handle) != 0));
            present(0, anchor, source(&handles), true);
            click(hwnd, 2, Action::Restore);
            assert_eq!(IsIconic(handles[2]), 0);
            assert!(!is_open());
            present(0, anchor, source(&handles), false);
            click(hwnd, 1, Action::Activate);
            assert_eq!(GetActiveWindow(), handles[1]);
            present(0, anchor, source(&handles), false);
            click(hwnd, 1, Action::Close);
            assert_eq!(IsWindow(handles[1]), 0);
            assert_ne!(IsWindow(handles[0]), 0);
            assert_ne!(IsWindow(handles[2]), 0);
            present(
                0,
                anchor,
                source(&[handles[0], handles[2], handles[3], handles[4]]),
                true,
            );
            SendMessageW(hwnd, WM_LBUTTONDOWN, 0, close);
            assert_ne!(DestroyWindow(handles[2]), 0);
            let remaining = [handles[0], handles[3], handles[4]];
            present(0, anchor, source(&remaining), true);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, close);
            let mut stale = source(&remaining);
            stale.windows[1].target.pid += 1;
            let invalid = stale.windows[1].target;
            present(0, anchor, stale, true);
            let stale_position = position(2, Action::Close);
            assert_eq!(
                STATE.with(|cell| cell.borrow().gallery.as_ref().unwrap().hit(stale_position)),
                Some(Hit::Window(invalid, Action::Close))
            );
            click(hwnd, 2, Action::Close);
            assert!(remaining.iter().all(|&target| IsWindow(target) != 0));
            destroy();
            assert_eq!(IsWindow(hwnd), 0);
            for handle in handles {
                if IsWindow(handle) != 0 {
                    DestroyWindow(handle);
                }
            }
        }
    });
}
