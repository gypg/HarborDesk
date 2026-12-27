//! Non-blocking synced lyrics lookup & timeline matcher for external GSMTC music tracks
//! (inspired by Melos `LrclibLyricsProvider` and LRC bilingual timestamp merging).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum LyricStatus {
    MissingTrack,
    MissingClock,
    Loading,
    Unavailable,
    Instrumental,
    Synced(Option<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TimedLyricLine {
    pub time_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SyncedLyrics {
    pub lines: Vec<TimedLyricLine>,
    pub instrumental: bool,
}

impl SyncedLyrics {
    pub(crate) fn line_at(&self, position_secs: f64) -> Option<&str> {
        if self.instrumental || self.lines.is_empty() {
            return None;
        }
        let pos = position_secs + 0.18;
        let idx = self.lines.partition_point(|l| l.time_secs <= pos);
        if idx == 0 {
            return None;
        }
        let text = self.lines[idx - 1].text.trim();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

pub(crate) fn parse_lrc(raw: &str) -> Vec<TimedLyricLine> {
    let mut parsed: Vec<TimedLyricLine> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut rest = trimmed;
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close];
            if let Some(secs) = parse_lrc_timestamp(tag) {
                timestamps.push(secs);
                rest = &rest[close + 1..];
            } else {
                break;
            }
        }
        if timestamps.is_empty() {
            continue;
        }
        let text = strip_inline_word_tags(rest).trim().to_string();
        if text.is_empty() {
            continue;
        }
        for ts in timestamps {
            parsed.push(TimedLyricLine {
                time_secs: ts,
                text: text.clone(),
            });
        }
    }
    parsed.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));

    let mut merged: Vec<TimedLyricLine> = Vec::with_capacity(parsed.len());
    for entry in parsed {
        if let Some(last) = merged.last_mut() {
            if (last.time_secs - entry.time_secs).abs() < 0.08 {
                if !last.text.contains(&entry.text) {
                    last.text.push_str(" · ");
                    last.text.push_str(&entry.text);
                }
                continue;
            }
        }
        merged.push(entry);
    }
    merged
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (min_s, sec_s) = tag.trim().split_once(':')?;
    if !min_s.chars().all(|c| c.is_ascii_digit()) || min_s.is_empty() {
        return None;
    }
    let mins: f64 = min_s.parse().ok()?;
    let secs: f64 = sec_s.parse().ok()?;
    if !mins.is_finite() || !secs.is_finite() || secs < 0.0 || secs >= 60.0 {
        return None;
    }
    Some(mins * 60.0 + secs)
}

fn strip_inline_word_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_angle = false;
    for ch in input.chars() {
        match ch {
            '<' => in_angle = true,
            '>' if in_angle => in_angle = false,
            _ if !in_angle => out.push(ch),
            _ => {}
        }
    }
    out
}

fn make_track_key(track: &crate::gsmtc::ExternalMediaSnapshot) -> String {
    let duration = track.timeline.map(|timeline| timeline.duration_secs.round() as u64);
    format!("{:?}", (&track.source_id, &track.title, &track.artist, &track.album, duration))
}

fn cache_path_for(track_key: &str) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};
    let root = harbor_app_preferences::resolve_data_root_from_env()?;
    let digest = Sha256::digest(track_key.as_bytes());
    let mut hex = String::with_capacity(24);
    for b in &digest[..12] {
        hex.push_str(&format!("{b:02x}"));
    }
    Some(root.join("LyricsCache").join(format!("{hex}.lrc")))
}

struct LyricsQuery {
    target: u64,
    track_key: String,
    title: String,
    artist: String,
    album: String,
    duration_secs: Option<f64>,
}

#[derive(Default)]
struct LyricsResults {
    cache: HashMap<String, (SyncedLyrics, Instant)>,
    pending: Option<(u64, String)>,
}

impl LyricsResults {
    fn accept(&mut self, query: &LyricsQuery, result: SyncedLyrics) -> bool {
        if !self.pending.as_ref().is_some_and(|(target, key)| *target == query.target && *key == query.track_key) {
            return false;
        }
        self.pending = None;
        if self.cache.len() >= 64 { self.cache.clear(); }
        self.cache.insert(query.track_key.clone(), (result, Instant::now()));
        true
    }

    fn status(&self, key: &str, position: f64, now: Instant) -> Option<LyricStatus> {
        let (entry, checked) = self.cache.get(key)?;
        if entry.instrumental { return Some(LyricStatus::Instrumental); }
        if entry.lines.is_empty() {
            return (now.saturating_duration_since(*checked) < Duration::from_secs(60)).then_some(LyricStatus::Unavailable);
        }
        Some(LyricStatus::Synced(entry.line_at(position).map(str::to_string)))
    }
}

pub(crate) struct LyricsSyncService {
    tx: mpsc::Sender<LyricsQuery>,
    results: Arc<Mutex<LyricsResults>>,
}

impl LyricsSyncService {
    pub(crate) fn start() -> Self {
        let (tx, rx) = mpsc::channel::<LyricsQuery>();
        let results = Arc::new(Mutex::new(LyricsResults::default()));
        let background = Arc::downgrade(&results);
        let _ = std::thread::Builder::new()
            .name("harbor-island-lyrics".into())
            .spawn(move || {
                while let Ok(q) = rx.recv() {
                    let mut latest = q;
                    while let Ok(newer) = rx.try_recv() {
                        latest = newer;
                    }
                    if background.strong_count() == 0 { break; }
                    let (result, raw) = resolve_lyrics(&latest);
                    let Some(shared) = background.upgrade() else { break };
                    if !shared.lock().is_ok_and(|mut state| state.accept(&latest, result)) { continue; }
                    if let (Some(content), Some(path)) = (raw, cache_path_for(&latest.track_key)) {
                        if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
                        let _ = std::fs::write(path, content);
                    }
                }
            });
        Self { tx, results }
    }

    pub(crate) fn invalidate(&self) {
        if let Ok(mut state) = self.results.lock() { state.pending = None; }
    }

    pub(crate) fn status(&self, track: &crate::gsmtc::ExternalMediaSnapshot) -> Option<LyricStatus> {
        let timeline = track.timeline?;
        let position = timeline.current_position(track.playing);
        let key = make_track_key(track);
        let mut state = self.results.lock().ok()?;
        if let Some(status) = state.status(&key, position, Instant::now()) {
            return Some(status);
        }
        if !state.pending.as_ref().is_some_and(|(target, pending)| *target == track.target && *pending == key) {
            self.tx.send(LyricsQuery {
                target: track.target,
                track_key: key.clone(),
                title: track.title.clone(),
                artist: track.artist.clone(),
                album: track.album.clone(),
                duration_secs: (timeline.duration_secs > 1.0).then_some(timeline.duration_secs),
            }).ok()?;
            state.pending = Some((track.target, key));
        }
        Some(LyricStatus::Loading)
    }
}

fn resolve_lyrics(q: &LyricsQuery) -> (SyncedLyrics, Option<String>) {
    if let Some(path) = cache_path_for(&q.track_key) {
        if let Ok(cached) = std::fs::read_to_string(&path) {
            let lines = parse_lrc(&cached);
            let instrumental = cached.trim() == "[INSTRUMENTAL]";
            if instrumental || !lines.is_empty() {
                return (SyncedLyrics { instrumental, lines }, None);
            }
        }
    }
    #[cfg(windows)]
    {
        if let Some((synced_lrc, instrumental)) = fetch_lrclib_windows(q) {
            let lines = parse_lrc(&synced_lrc);
            if instrumental || !lines.is_empty() {
                return (SyncedLyrics { lines, instrumental }, Some(if instrumental { "[INSTRUMENTAL]".into() } else { synced_lrc }));
            }
        }
    }
    (SyncedLyrics::default(), None)
}

#[cfg(windows)]
fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(windows)]
fn matches_recording(query: &LyricsQuery, row: &serde_json::Value) -> bool {
    let folded = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let matches = |key: &str, expected: &str| row.get(key).and_then(serde_json::Value::as_str)
        .is_some_and(|text| !expected.is_empty() && folded(text) == folded(expected));
    matches("trackName", &query.title) && matches("artistName", &query.artist)
        && query.duration_secs.is_none_or(|duration| row["duration"].as_f64().is_some_and(|actual| (actual - duration).abs() <= 6.0))
}

#[cfg(windows)]
fn fetch_lrclib_windows(q: &LyricsQuery) -> Option<(String, bool)> {
    let mut exact = format!(
        "/api/get?track_name={}&artist_name={}",
        url_encode(&q.title),
        url_encode(&q.artist)
    );
    if !q.album.is_empty() {
        exact.push_str("&album_name=");
        exact.push_str(&url_encode(&q.album));
    }
    if let Some(dur) = q.duration_secs.filter(|d| d.is_finite() && *d > 1.0) {
        exact.push_str(&format!("&duration={}", dur.round() as u64));
    }
    if let Some(body) = winhttp_get_https("lrclib.net", &exact) {
        if let Some(val) = serde_json::from_str::<serde_json::Value>(&body).ok().filter(|row| matches_recording(q, row)) {
            if val.get("instrumental").and_then(|v| v.as_bool()) == Some(true) {
                return Some((String::new(), true));
            }
            if let Some(lrc) = val
                .get("syncedLyrics")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                return Some((lrc.to_string(), false));
            }
        }
    }
    let search = format!(
        "/api/search?track_name={}&artist_name={}",
        url_encode(&q.title),
        url_encode(&q.artist)
    );
    let body = winhttp_get_https("lrclib.net", &search)?;
    let arr: Vec<serde_json::Value> = serde_json::from_str(&body).ok()?;
    for row in arr {
        if !matches_recording(q, &row) { continue; }
        if let Some(lrc) = row
            .get("syncedLyrics")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            return Some((lrc.to_string(), false));
        }
    }
    None
}

#[cfg(windows)]
fn winhttp_get_https(host: &str, path: &str) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };
    struct H(*mut std::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let wide = |s: &str| -> Vec<u16> { OsStr::new(s).encode_wide().chain(Some(0)).collect() };
    let ua = wide("HarborDock/1.0 (LyricsSync; https://github.com/gypg/HarborDesk)");
    let sess = H(unsafe {
        WinHttpOpen(ua.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0)
    });
    if sess.0.is_null() {
        return None;
    }
    let host_w = wide(host);
    let conn = H(unsafe { WinHttpConnect(sess.0, host_w.as_ptr(), 443, 0) });
    if conn.0.is_null() {
        return None;
    }
    let verb = wide("GET");
    let path_w = wide(path);
    let req = H(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if req.0.is_null() {
        return None;
    }
    unsafe {
        WinHttpSetTimeouts(req.0, 3000, 3000, 4000, 4500);
    }
    let hdr = wide("Accept: application/json\r\n");
    let sent = unsafe { WinHttpSendRequest(req.0, hdr.as_ptr(), u32::MAX, null_mut(), 0, 0, 0) };
    if sent == 0 || unsafe { WinHttpReceiveResponse(req.0, null_mut()) } == 0 {
        return None;
    }
    let mut status = 0u32;
    let mut slen = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut _ as *mut _,
            &mut slen,
            null_mut(),
        );
    }
    if !(200..300).contains(&status) {
        return None;
    }
    let mut out = Vec::new();
    loop {
        let mut avail = 0u32;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 || avail == 0 {
            break;
        }
        let take = (avail as usize).min(32768);
        if out.len() + take > 512 * 1024 {
            break;
        }
        let mut buf = vec![0u8; take];
        let mut read = 0u32;
        if unsafe { WinHttpReadData(req.0, buf.as_mut_ptr().cast(), take as u32, &mut read) } == 0
            || read == 0
        {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_miss_retries_in_a_minute_without_repeating_instrumental_or_synced_tracks() {
        let now = Instant::now();
        let mut results = LyricsResults::default();
        results.cache.insert("missing".into(), (SyncedLyrics::default(), now));
        results.cache.insert("quiet".into(), (SyncedLyrics { instrumental: true, lines: vec![] }, now));
        results.cache.insert("track".into(), (SyncedLyrics { instrumental: false, lines: parse_lrc("[00:10]第一行\n[00:12]下一行") }, now));
        let later = now + Duration::from_secs(60);
        assert_eq!(results.status("missing", 0.0, now), Some(LyricStatus::Unavailable));
        assert_eq!(results.status("missing", 0.0, later), None);
        assert_eq!(results.status("quiet", 0.0, later), Some(LyricStatus::Instrumental));
        assert_eq!(results.status("track", 1.0, later), Some(LyricStatus::Synced(None)));
        assert_eq!(results.status("track", 12.5, later), Some(LyricStatus::Synced(Some("下一行".into()))));
    }

    #[cfg(windows)]
    #[test]
    fn rejects_search_results_for_another_artist_mix_or_duration() {
        let query = LyricsQuery {
            target: 10, track_key: "track".into(), title: "歌曲".into(), artist: "歌手".into(),
            album: String::new(), duration_secs: Some(202.0),
        };
        let row = |title: &str, artist: &str, seconds: u64| serde_json::json!({"trackName":title,"artistName":artist,"duration":seconds});
        assert!(matches_recording(&query, &row("歌曲", "歌手", 204)));
        assert!(!matches_recording(&query, &row("歌曲", "翻唱", 204)));
        assert!(!matches_recording(&query, &row("歌曲 Live", "歌手", 204)));
        assert!(!matches_recording(&query, &row("歌曲", "歌手", 222)));
    }

    #[test]
    fn late_lyrics_for_another_session_album_or_closed_surface_are_discarded() {
        let query = LyricsQuery {
            target: 12, track_key: "player-one/album-a".into(), title: "Song".into(),
            artist: "Artist".into(), album: "Album".into(), duration_secs: Some(200.0),
        };
        let mut state = LyricsResults::default();
        for pending in [None, Some((12, "player-one/album-b".into())), Some((13, query.track_key.clone()))] {
            state.pending = pending;
            assert!(!state.accept(&query, SyncedLyrics::default()));
            assert!(state.cache.is_empty());
        }
        state.pending = Some((12, query.track_key.clone()));
        assert!(state.accept(&query, SyncedLyrics::default()));
        assert!(!state.accept(&query, SyncedLyrics::default()));
        assert_eq!(state.cache.len(), 1);
    }

    #[test]
    fn parses_bilingual_and_multi_timestamp_lrc_cleanly() {
        let sample = "[ti:Test]\n[00:05.00]Hello <00:05.50>world\n[00:05.00]你好世界\n[00:12.50][00:45.20]Chorus line\n";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text, "Hello world · 你好世界");
        assert_eq!(lines[1].text, "Chorus line");
        assert!((lines[2].time_secs - 45.2).abs() < 0.01);

        let synced = SyncedLyrics {
            lines,
            instrumental: false,
        };
        assert_eq!(synced.line_at(2.0), None);
        assert_eq!(synced.line_at(6.0), Some("Hello world · 你好世界"));
        assert_eq!(synced.line_at(13.0), Some("Chorus line"));
    }
}
