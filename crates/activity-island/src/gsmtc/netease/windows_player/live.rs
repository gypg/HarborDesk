use super::*;
use crate::{gsmtc::GsmtcMonitor, lyrics_sync::{fetch_netease_windows, LyricsSyncService}, LyricStatus};

fn samples(default: usize) -> usize {
    std::env::var("HARBOR_SAMPLES").ok().and_then(|text| text.parse().ok()).unwrap_or(default)
}

#[test]
#[ignore = "needs live CloudMusic playback and the public timed lyrics endpoint"]
fn live_cloudmusic_progress_and_lyrics() {
    let monitor = GsmtcMonitor::start().unwrap();
    let mut queue = queue::Queue::default();
    let mut recording = None;
    let mut fetched = None;
    let mut last_line = None;
    let mut last_position = None;
    let mut changes = 0;
    let mut advances = 0;
    for index in 0..samples(60) {
        std::thread::sleep(Duration::from_secs(1));
        let Some(mut track) = monitor.latest().filter(|track| source(&track.source_id.to_ascii_lowercase())) else { continue };
        if recording != Some(track.recording) {
            let song = find_song(None);
            let matches = song.as_ref().is_some_and(|song| merge(&mut track, &song.title, &song.artist));
            let audio = active_cloudmusic().is_some_and(|active| find_song(Some(&active)).is_some());
            println!("sample={index} changed={} origin={:?} window={} visible={} audio_window={audio} queue={} album={}",
                recording.is_some(), track.origin, matches, song.is_some_and(|song| song.visible()),
                queue.lookup(&track).is_some(), !track.album.is_empty());
            recording = Some(track.recording);
            fetched = None;
            last_line = None;
            last_position = None;
            changes = 0;
            advances = 0;
        }
        let Some(clock) = track.timeline else { continue };
        let Some(id) = clock.netease_id else { continue };
        let (current, lyrics) = fetched.get_or_insert_with(|| (id, fetch_netease_windows(id).map(|(lyrics, _)| lyrics)));
        assert_eq!(*current, id);
        let position = clock.current_position(track.playing);
        let line = lyrics.as_ref().and_then(|lyrics| lyrics.line_at(position));
        if let Some(text) = line {
            if last_line.as_deref().is_some_and(|prior| prior != text) { changes += 1; }
            last_line = Some(text.to_string());
        }
        if last_position.is_some_and(|prior| prior < position) { advances += 1; }
        last_position = Some(position);
        println!("sample={index} position={position:.2}/{:.2} estimated={} playing={} lines={} line_changes={changes}",
            clock.duration_secs, clock.estimated, track.playing, lyrics.as_ref().map_or(0, |lyrics| lyrics.lines.len()));
        if changes >= 2 && advances >= 3 { return; }
    }
    panic!("did not observe advancing playback and two lyric changes");
}

#[test]
#[ignore = "needs live CloudMusic, an empty HARBORDOCK_COEXIST_ROOT ending in TrialData and online lyrics"]
fn live_cloudmusic_audio_fallback_and_lyric_cache() {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    let root = std::path::PathBuf::from(std::env::var_os("HARBORDOCK_COEXIST_ROOT").unwrap());
    assert!(!root.exists());
    harbor_app_preferences::trial::initialize(false).unwrap();
    let data = harbor_app_preferences::resolve_data_root_from_env().unwrap();
    assert!(data.starts_with(root));
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
    let mut probe = Probe::default();
    let service = LyricsSyncService::start();
    let mut previous = None;
    let mut title = None;
    let mut gap = 0;
    let mut changes = 0;
    for index in 0..samples(300) {
        std::thread::sleep(Duration::from_secs(1));
        let Some(track) = probe.audio_track() else {
            gap += 1;
            if gap == 1 { println!("sample={index} audio=false"); }
            if gap >= 12 { break; }
            continue;
        };
        assert_eq!(track.origin, MediaOrigin::Audio);
        if gap != 0 || title.as_ref() != Some(&track.title) || index % 30 == 0 {
            let changed = title.as_ref().is_some_and(|old| old != &track.title);
            let visible = find_song(None).is_some_and(|song| song.visible());
            println!("sample={index} audio=true title={} artist={} changed={changed} visible={visible} gap={gap} clock={}",
                !track.title.is_empty(), !track.artist.is_empty(), track.timeline.is_some());
            title = Some(track.title.clone());
            gap = 0;
        }
        let Some(clock) = track.timeline else { continue };
        let Some(id) = clock.netease_id else { continue };
        let position = clock.current_position(true);
        let status = match service.status(&track) {
            Some(LyricStatus::Synced(Some(line))) => {
                if let Some((last_id, last_position, last_line)) = previous.replace((id, position, line.clone())) {
                    if id != last_id { changes = 0; }
                    else if position > last_position && last_line != line { changes += 1; }
                }
                "synced"
            }
            Some(LyricStatus::Synced(None)) => "interlude",
            Some(LyricStatus::Loading) => "loading",
            Some(LyricStatus::Instrumental) => "instrumental",
            _ => "unavailable",
        };
        if changes > 0 || index % 10 == 0 || status == "loading" {
            println!("sample={index} audio=true position={position:.2}/{:.2} estimated={} status={status} line_changes={changes}",
                clock.duration_secs, clock.estimated);
        }
        if changes >= 2 { break; }
    }
    drop(probe);
    unsafe { CoUninitialize(); }
    assert!(changes >= 2);
    assert!(data.join("LyricsCache").read_dir().unwrap().flatten().any(|file| file.path().extension().is_some_and(|ext| ext == "lrc")));
}
