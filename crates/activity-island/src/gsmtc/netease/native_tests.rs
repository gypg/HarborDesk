use super::*;
use crate::lyrics_sync::{parse_lrc, SyncedLyrics};
use crate::{media_volume::process_image, MusicAction};
use std::{ptr::null, thread};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows_sys::Win32::{
    System::{LibraryLoader::GetModuleHandleW, StationsAndDesktops::*},
    UI::WindowsAndMessaging::*,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn sample() -> ExternalMediaSnapshot {
    let owner = std::process::id();
    let active = (owner, process_image(owner).unwrap());
    let mut track = ExternalMediaSnapshot {
        target: 1,
        recording: 1,
        origin: MediaOrigin::Audio,
        source_id: "private-player".into(),
        platform: "隔离测试".into(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        playing: true,
        artwork: None,
        timeline: None,
        actions: [None; 3],
        preview_blocked: true,
        skip_window: None,
    };
    Probe::default().supplement(&mut track, Some(&active));
    track
}

unsafe fn check_controls(desktop: isize, window: isize, clock_label: isize, other_button: isize) {
    assert_ne!(SetThreadDesktop(desktop), 0);
    assert_eq!(GetShellWindow(), 0);
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
    let _apartment = Apartment;
    let first = sample();
    assert_eq!(first.title, "海风");
    assert_eq!(first.artist, "示例歌手");
    let first_clock = first.timeline.expect("combined time");
    let lyrics = SyncedLyrics {
        lines: parse_lrc("[offset:+500]\n[00:24.50]海风\n[00:25.50]\n[00:27.50]浪花"),
        instrumental: false,
    };
    assert_eq!(
        lyrics.line_at(first_clock.current_position(first.playing)),
        Some("海风")
    );
    assert_eq!(
        (first_clock.position_secs, first_clock.duration_secs),
        (24.0, 190.0)
    );
    assert_eq!(first.skip_window, Some((window, std::process::id())));
    assert_eq!(
        first.actions,
        [Some(MusicAction::Previous), None, Some(MusicAction::Next)]
    );

    assert_ne!(SetWindowTextW(other_button, wide("下一首").as_ptr()), 0);
    let ambiguous = sample();
    assert_eq!(ambiguous.skip_window, None);
    assert_eq!(ambiguous.actions, [None; 3]);

    let full_width = wide("播放进度：００：２５ ／ ０３：１０");
    assert_ne!(SetWindowTextW(clock_label, full_width.as_ptr()), 0);
    let second_clock = sample().timeline.expect("full-width time");
    assert_eq!(
        (second_clock.position_secs, second_clock.duration_secs),
        (25.0, 190.0)
    );
    assert_eq!(lyrics.line_at(second_clock.current_position(true)), None);
    assert_ne!(SetWindowTextW(clock_label, wide("0:27|3:10").as_ptr()), 0);
    let third_clock = sample().timeline.expect("after break");
    assert_eq!(
        lyrics.line_at(third_clock.current_position(true)),
        Some("浪花")
    );
    assert_ne!(
        SetWindowTextW(clock_label, wide("播放进度：50%").as_ptr()),
        0
    );
    assert!(sample().timeline.is_none());
}

#[test]
fn private_player_exposes_only_unambiguous_clock_and_controls() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = wide(&format!("HarborMusic-{}-{nonce}", std::process::id()));
    let access =
        DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS | DESKTOP_ENUMERATE;
    unsafe {
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, access, null());
        assert_ne!(desktop, 0);
        let result = thread::spawn(move || {
            assert_ne!(SetThreadDesktop(desktop), 0);
            assert_eq!(GetShellWindow(), 0);
            let create = |parent, class: &str, text: &str, top| {
                let style = if parent == 0 {
                    WS_POPUP
                } else {
                    WS_CHILD | WS_VISIBLE
                };
                let handle = CreateWindowExW(
                    0,
                    wide(class).as_ptr(),
                    wide(text).as_ptr(),
                    style,
                    0,
                    top,
                    340,
                    if parent == 0 { 180 } else { 36 },
                    parent,
                    0,
                    GetModuleHandleW(null()),
                    null(),
                );
                assert_ne!(handle, 0);
                handle
            };
            let window = create(0, "STATIC", "海风 - 示例歌手 - 网易云音乐", 0);
            let clock_label = create(window, "STATIC", "00:24 / 03:10", 0);
            create(window, "BUTTON", "上一首", 40);
            create(window, "BUTTON", "下一首", 80);
            let other_button = create(window, "BUTTON", "音量", 120);
            ShowWindow(window, SW_SHOWNOACTIVATE);
            let reader =
                thread::spawn(move || check_controls(desktop, window, clock_label, other_button));
            let start = Instant::now();
            while !reader.is_finished() {
                assert!(start.elapsed() < Duration::from_secs(15));
                let mut message = std::mem::zeroed();
                while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                thread::sleep(Duration::from_millis(2));
            }
            DestroyWindow(window);
            reader.join()
        })
        .join();
        CloseDesktop(desktop);
        result.unwrap().unwrap();
    }
}
