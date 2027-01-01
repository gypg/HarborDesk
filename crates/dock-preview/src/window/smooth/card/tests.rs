use super::*;
use harbor_activity_island::{activities::Download, MusicPublisher, MusicSnapshot, MusicState, MUSIC_ACTION};

#[test]
#[ignore = "needs playing CloudMusic, online lyrics and a new HARBORDOCK_COEXIST_ROOT ending in TrialData"]
fn live_cloudmusic_island_studio_and_smooth_share_track_clock_and_lines() {
    let root = std::path::PathBuf::from(std::env::var_os("HARBORDOCK_COEXIST_ROOT").unwrap());
    assert!(!root.exists());
    harbor_app_preferences::trial::initialize(false).unwrap();
    assert!(harbor_app_preferences::resolve_data_root_from_env().unwrap().starts_with(root));
    let island = SystemMediaObserver::start().unwrap();
    let mut feed = Feed::default();
    let mut studio = harbor_studio::bridge::StudioBridge::new("music");
    let samples = std::env::var("HARBOR_SAMPLES").ok().and_then(|value| value.parse().ok()).unwrap_or(360);
    let mut last_line = None;
    let mut last_target = None;
    let mut changes = 0;
    for index in 0..samples {
        std::thread::sleep(Duration::from_secs(1));
        let Some(track) = island.latest().filter(|item| item.platform == "网易云音乐") else { continue };
        let line = island.lyric(track.target);
        feed.refresh_media();
        let Some(capsule) = feed.track.as_ref() else { continue };
        let text = feed.media_text(capsule);
        let request = serde_json::json!({"action":"getMusicSession","payload":{"coverTarget":track.target}});
        let (_, reply) = studio.handle_message(&request.to_string());
        assert_eq!(reply["ok"], true);
        let song = &reply["data"];
        if island.latest().as_ref() != Some(&track) || island.lyric(track.target) != line {
            continue;
        }
        assert_eq!(track.target, capsule.target);
        assert_eq!(song["target"], track.target);
        assert!(track.title == capsule.title && song["title"] == track.title);
        assert!(track.artist == capsule.artist && song["artist"] == track.artist);
        assert_eq!(song["playing"], track.playing);
        assert_eq!(song["position"].as_u64(), track.position_secs);
        assert_eq!(capsule.position_secs, track.position_secs);
        assert_eq!(song["duration"].as_u64(), track.duration_secs);
        assert_eq!(capsule.duration_secs, track.duration_secs);
        assert_eq!(song["estimated"], track.estimated);
        assert_eq!(capsule.estimated, track.estimated);
        assert!(song["lyric"].as_str() == line.as_deref());
        if last_target != Some(track.target) {
            last_target = Some(track.target);
            last_line = None;
            changes = 0;
        }
        if let Some(line) = line {
            let prefix = if track.estimated { "≈ " } else { "" };
            assert!(text.strip_prefix(prefix) == Some(line.as_str()));
            if last_line.as_ref().is_some_and(|prior| prior != &line) { changes += 1; }
            last_line = Some(line);
        } else {
            assert!(text == track.title);
        }
        println!("sample={index} target={} players={} source={:?} playing={} seconds={:?}/{:?} estimated={} lyrics={} changes={changes}",
            track.target, song["players"].as_array().unwrap().len(), track.origin, track.playing,
            track.position_secs, track.duration_secs, track.estimated, song["lyricStatus"]);
        if changes >= 2 { return; }
    }
    panic!("did not observe two matching line changes on a single track");
}

#[test]
fn card_uses_the_selected_download_not_the_first_in_the_queue() {
    let mut frame = serde_json::to_value(Frame::default()).unwrap();
    frame["downloads"] = serde_json::json!([
        {"id": 1, "source": "Wallpaper", "bytes": 1, "total": 4, "pid": 0, "created": 1},
        {"id": 2, "source": "Update", "bytes": 3, "total": 4, "pid": 0, "created": 1}
    ]);
    frame["choice"] = serde_json::json!({"Download": 2});
    let mut frame: Frame = serde_json::from_value(frame).unwrap();
    let selected = download_card(&frame, Language::SimplifiedChinese).unwrap();
    assert_eq!(selected.actions[1], Some(Choice::Open(165)));
    assert_eq!(selected.title, "75%");
    assert_eq!(selected.subtitle, "2/2 · 应用更新");
    assert_eq!(selected.progress, Some(75));
    frame.downloads.pop();
    let remaining = download_card(&frame, Language::English).unwrap();
    assert_eq!(remaining.actions[1], Some(Choice::Open(163)));
    assert_eq!(remaining.subtitle, "Wallpaper");
    assert_eq!(remaining.progress, Some(25));
    frame.downloads.clear();
    assert_eq!(download_card(&frame, Language::English), None);
}

#[test]
fn audio_only_card_never_fakes_a_timeline_or_transport() {
    let language = Language::SimplifiedChinese;
    let mut track = SystemMediaInfo {
        target: 21,
        playing: true,
        title: "要抱抱".into(),
        artist: "王蓉".into(),
        platform: "网易云音乐".into(),
        ..Default::default()
    };
    let audio = media_card(&track, track.title.clone(), language);
    assert_eq!((audio.progress, audio.actions), (None, [None; 3]));
    assert_eq!(audio.subtitle, track.artist);
    track.artist.clear();
    track.position_secs = Some(35);
    track.duration_secs = Some(0);
    track.actions[2] = Some(MusicAction::Next);
    let partial = media_card(&track, track.title.clone(), language);
    assert_eq!(partial.subtitle, track.platform);
    assert_eq!(partial.progress, None);
    assert_eq!(partial.actions, [None, None, Some(Choice::Media(21, MusicAction::Next))]);
    track.duration_secs = Some(140);
    let synced = media_card(&track, "当前歌词".into(), language);
    assert_eq!(synced.title, track.title);
    assert_eq!(synced.subtitle, "当前歌词");
    assert_eq!(synced.progress, Some(25));
    track.artist = "歌手".into();
    track.estimated = true;
    let estimated = media_card(&track, "≈ 当前歌词".into(), language);
    assert_eq!(estimated.title, "要抱抱 · 歌手");
    assert_eq!(estimated.subtitle, "估算 · 当前歌词");
    assert_eq!(estimated.progress, Some(25));
    assert_eq!(estimated.actions, synced.actions);
}

pub(in crate::window::smooth) unsafe fn check(
    dock: HWND,
    compact: RECT,
    publisher: &mut MusicPublisher,
    song: MusicSnapshot,
) -> Result<(), String> {
    assert_eq!(GetShellWindow(), 0);
    let viewport = view(dock);
    let point = |horizontal: i32, vertical: i32| {
        horizontal as u16 as LPARAM | ((vertical as u16 as LPARAM) << 16)
    };
    let center = point((compact.left + compact.right) / 2, (compact.top + compact.bottom) / 2);
    let click = |position| {
        SendMessageW(dock, WM_LBUTTONDOWN, 1, position);
        SendMessageW(dock, WM_LBUTTONUP, 0, position);
    };
    let key = |value| {
        SendMessageW(dock, WM_KEYDOWN, value, 0);
    };
    let next_action = |owner: &MusicPublisher| {
        let mut message = zeroed();
        (PeekMessageW(&mut message, dock, MUSIC_ACTION, MUSIC_ACTION, PM_REMOVE) != 0)
            .then(|| owner.action(message.wParam, message.lParam).unwrap())
    };
    let current = || with(|ui| ui.scene.capsule.ready().cloned()).flatten();
    let capture_dir = std::env::var_os("HARBOR_TEST_CAPSULE_CAPTURE");
    let save = |file: &str, pixels: &[u32]| -> Result<(), String> {
        if let Some(folder) = &capture_dir {
            capture::bmp(&Path::new(folder).join(file), pixels, [viewport.w as usize, viewport.h as usize])?;
        }
        Ok(())
    };
    if let Some(folder) = &capture_dir {
        std::fs::create_dir(folder).map_err(|error| error.to_string())?;
        refresh(dock);
        save("compact.bmp", &with(|ui| ui.live.as_ref().unwrap().capture()).unwrap()?)?;
    }
    click(center);
    assert!(current().is_none());
    assert_eq!(with(tick), Some(false));
    let mut frames = std::collections::HashSet::new();
    for _ in 0..20 {
        with(|ui| ui.scene.step(1. / 60., false));
        refresh(dock);
        let pixels = with(|ui| ui.live.as_ref().unwrap().capture()).unwrap()?;
        let actual = view(dock);
        assert_eq!((actual.w, actual.h, actual.dpi), (viewport.w, viewport.h, viewport.dpi));
        let mut portion = Vec::new();
        for row in pixels.chunks_exact(viewport.w as usize) {
            portion.extend_from_slice(&row[row.len() - 160..]);
        }
        frames.insert(portion);
        if current().is_some() {
            save("media.bmp", &pixels)?;
            break;
        }
    }
    assert!(frames.len() >= 6);
    let card = current().unwrap();
    assert_eq!(card.title, "静音验收");
    assert_eq!(card.progress, Some(3));
    let title_frame = |prefix: &str| -> Result<Vec<u32>, String> {
        let mut sample = card.clone();
        sample.title = format!("{prefix}{}", "海风".repeat(22));
        with(|ui| ui.scene.capsule.show(sample));
        refresh(dock);
        with(|ui| ui.live.as_ref().unwrap().capture()).unwrap()
    };
    let first = title_frame("清晨")?;
    save("title.bmp", &first)?;
    let second = title_frame("深夜")?;
    assert!(first != second, "the start of a long song name disappeared");
    with(|ui| ui.scene.capsule.show(card.clone()));
    let pause = card.actions[1].unwrap();
    with(|ui| {
        let feed = ui.smooth_feed.as_mut().unwrap();
        let target = feed.track.as_ref().unwrap().target;
        let label = "切歌提示".to_string();
        feed.feedback = Some((target, Instant::now() + Duration::from_secs(10), label.clone()));
        ui.scene.smooth.as_mut().unwrap().text = label;
        assert!(update(ui));
    });
    assert_eq!(current().unwrap().subtitle, "切歌提示");
    assert_eq!(with(tick), Some(false));
    with(|ui| {
        ui.smooth_feed.as_mut().unwrap().feedback.as_mut().unwrap().1 = Instant::now();
    });
    assert_eq!(with(tick), Some(true));
    assert_eq!(current().unwrap(), card);
    assert_eq!(with(tick), Some(false));
    let position = with(|ui| {
        let message = ui.scene.smooth_areas().unwrap().buttons[4].1;
        let panel = ui.scene.capsule.panel(viewport, message);
        let (_, bounds) = card.buttons(panel).find(|entry| entry.0 == pause).unwrap();
        let horizontal = viewport.px(bounds.x + bounds.width * 0.5);
        let vertical = viewport.px(bounds.y + bounds.height * 0.5);
        assert_eq!(ui.scene.card_at(viewport, horizontal, vertical), Some(pause));
        point(horizontal, vertical)
    }).unwrap();
    click(position);
    assert_eq!(next_action(publisher), Some(MusicAction::Pause));
    SendMessageW(dock, WM_LBUTTONDOWN, 1, position);
    let replacement = MusicSnapshot { generation: 2, title: Some("换曲".into()), ..song };
    publisher.publish(replacement.clone()).unwrap();
    assert_eq!(with(tick), Some(true), "next visible tick should notice the new song");
    assert_eq!(current().unwrap().title, "换曲");
    assert_eq!(with(|ui| ui.scene.smooth.as_ref().unwrap().text.clone()).as_deref(), Some("换曲"));
    assert_eq!(with(tick), Some(false));
    assert_ne!(current().unwrap().actions[1], Some(pause));
    SendMessageW(dock, WM_LBUTTONUP, 0, position);
    assert_eq!(next_action(publisher), None);
    publisher.publish(MusicSnapshot { state: MusicState::Paused, ..replacement.clone() }).unwrap();
    assert_eq!(with(tick), Some(true));
    assert_eq!(with(tick), Some(false));
    assert!(matches!(current().unwrap().actions[1], Some(Choice::Media(_, MusicAction::Resume))));
    key(9);
    key(39);
    key(13);
    SendMessageW(dock, WM_KEYDOWN, 13, 1 << 30);
    assert_eq!(next_action(publisher), Some(MusicAction::Resume));
    assert_eq!(next_action(publisher), None);
    with(|ui| ui.reduced = true);
    publisher.publish(replacement).unwrap();
    assert_eq!(with(tick), Some(true));
    assert!(matches!(current().unwrap().actions[1], Some(Choice::Media(_, MusicAction::Pause))));
    assert_eq!(with(tick), Some(false));
    key(27);
    assert_eq!(with(|ui| ui.scene.capsule.phase()), Some(0.));
    publisher.close().unwrap();
    assert_eq!(with(tick), Some(true));
    assert_eq!(with(|ui| ui.scene.smooth.as_ref().unwrap().kind), Some(StatusKind::Idle));
    assert_eq!(with(tick), Some(false));
    let mut transfer = Download::start(Source::Update, 13_107_200, 0);
    let download = |value: &str, file: &str| -> Result<(), String> {
        assert_eq!(with(poll), Some(true));
        with(|ui| {
            let status = ui.scene.smooth.as_ref().unwrap();
            assert_eq!(status.kind, StatusKind::Download);
            assert_eq!(status.short, value);
        });
        refresh(dock);
        save(file, &with(|ui| ui.live.as_ref().unwrap().capture()).unwrap()?)
    };
    download("12.5 MB", "download.bmp")?;
    transfer.report(1_073_741_823, 0);
    download("1024.0 MB", "download-large.bmp")?;
    key(77);
    assert_eq!(current().unwrap().title, "1024.0 MB");
    assert_eq!(current().unwrap().progress, None);
    assert_eq!(current().unwrap().actions[1], Some(Choice::Open(165)));
    save("download-open.bmp", &with(|ui| ui.live.as_ref().unwrap().capture()).unwrap()?)?;
    transfer.report(1_073_741_823, 1_073_741_824);
    download("99%", "download99.bmp")?;
    assert_eq!(current().unwrap().progress, Some(99));
    key(27);
    drop(transfer);
    assert_eq!(with(poll), Some(true));
    assert_eq!(with(|ui| ui.scene.smooth.as_ref().unwrap().kind), Some(StatusKind::Idle));
    println!("Smooth 50%: offline download 12.5 MB, 1024.0 MB, one byte short of 1 GiB, then idle");
    key(77);
    assert!(current().is_some());
    SendMessageW(dock, WM_KILLFOCUS, 0, 0);
    assert_eq!(with(|ui| ui.scene.capsule.phase()), Some(0.));
    click(center);
    assert!(current().is_some());
    display::suspend(dock);
    assert!(current().is_none());
    with(|ui| ui.display.suspended = false);
    key(77);
    assert!(current().is_some());
    polling::coverage(dock, true);
    assert!(current().is_none());
    assert_eq!(with(|ui| ui.smooth_feed.is_none()), Some(true));
    println!("Smooth 50%: {} expansion frames; one-tick song change, pause, stale press, resume, close, key repeat, Esc, focus loss, suspend and cover", frames.len());
    Ok(())
}
