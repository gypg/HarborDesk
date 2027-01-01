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

impl LyricStatus {
    pub fn hint(&self, language: harbor_app_preferences::Language, audio_only: bool) -> Option<&'static str> {
        use harbor_app_preferences::tr;
        Some(match self {
            Self::MissingTrack if audio_only => tr(language, "仅音频 · 请在播放器开启系统媒体控制", "僅音訊 · 請在播放器開啟系統媒體控制", "Audio only · Enable system media controls"),
            Self::MissingTrack => tr(language, "等待曲名和歌手", "等待曲名和歌手", "Waiting for title and artist"),
            Self::MissingClock => tr(language, "播放时还原网易云窗口，等待进度条移动", "播放時還原網易雲視窗，等待進度列移動", "Restore NetEase and wait for progress"),
            Self::Loading => tr(language, "正在匹配歌词…", "正在比對歌詞…", "Finding lyrics…"),
            Self::Unavailable => tr(language, "未匹配到逐行歌词", "未找到逐行歌詞", "No timed lyrics found"),
            Self::Instrumental => tr(language, "纯音乐", "純音樂", "Instrumental"),
            Self::Synced(_) => return None,
        })
    }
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
    let mut offset_ms = 0;
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((_, value)) = trimmed.strip_prefix('[')
            .and_then(|tag| tag.strip_suffix(']'))
            .and_then(|tag| tag.split_once(':'))
            .filter(|(key, _)| key.eq_ignore_ascii_case("offset"))
        {
            if let Some(value) = value.trim().parse::<i32>().ok().filter(|ms| ms.unsigned_abs() <= 86_400_000) {
                offset_ms = value;
            }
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
        let text = strip_inline_word_tags(rest);
        for time_secs in timestamps {
            parsed.push(TimedLyricLine {
                time_secs,
                text: text.trim().to_string(),
            });
        }
    }
    if parsed.iter().all(|line| line.text.is_empty()) {
        return Vec::new();
    }
    parsed.sort_by(|left, right| left.time_secs.total_cmp(&right.time_secs));

    let mut merged: Vec<TimedLyricLine> = Vec::with_capacity(parsed.len());
    for entry in parsed {
        if let Some(last) = merged.last_mut() {
            if (last.time_secs - entry.time_secs).abs() < 0.08 {
                if last.text.is_empty() {
                    last.text = entry.text;
                } else if !entry.text.is_empty() && !last.text.split(" · ").any(|part| part == entry.text) {
                    last.text.push_str(" · ");
                    last.text.push_str(&entry.text);
                }
                continue;
            }
        }
        merged.push(entry);
    }
    let offset_secs = f64::from(offset_ms) / 1000.0;
    for line in &mut merged {
        line.time_secs = (line.time_secs - offset_secs).max(0.0);
    }
    merged
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (minutes, seconds) = tag.trim().split_once(':')?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let whole = match seconds.split_once('.') {
        Some((whole, decimals)) if digits(decimals) => whole,
        Some(_) => return None,
        None => seconds,
    };
    if !digits(minutes) || !digits(whole) || whole.len() > 2 {
        return None;
    }
    let minutes = minutes.parse::<u32>().ok()?;
    let seconds = seconds.parse::<f64>().ok()?;
    (seconds < 60.0).then_some(f64::from(minutes) * 60.0 + seconds)
}

fn strip_inline_word_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for chunk in input.split_inclusive('>') {
        let prefix = chunk.strip_suffix('>')
            .and_then(|text| text.rsplit_once('<'))
            .filter(|(_, tag)| parse_lrc_timestamp(tag).is_some())
            .map(|(before, _)| before);
        out.push_str(prefix.unwrap_or(chunk));
    }
    out
}

fn make_track_key(track: &crate::gsmtc::ExternalMediaSnapshot) -> String {
    let duration = track.timeline.map(|timeline| timeline.duration_secs.round() as u64);
    if let Some(id) = track.timeline.and_then(|clock| clock.netease_id) {
        return format!("cloudmusic:{id}:{duration:?}");
    }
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
    recording: u64,
    netease_id: Option<u64>,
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
        if !self.pending.as_ref().is_some_and(|(recording, key)| *recording == query.recording && *key == query.track_key) {
            return false;
        }
        self.pending = None;
        if self.cache.len() >= 64 && !self.cache.contains_key(&query.track_key) {
            let oldest = self.cache.iter()
                .min_by_key(|(_, (lyrics, checked))| (lyrics.instrumental || !lyrics.lines.is_empty(), *checked))
                .map(|(key, _)| key.clone());
            if let Some(key) = oldest { self.cache.remove(&key); }
        }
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
    #[cfg(test)]
    pub(crate) fn buffered() -> (Self, impl Fn(SyncedLyrics) -> Option<bool>) {
        let (tx, rx) = mpsc::channel();
        let results = Arc::new(Mutex::new(LyricsResults::default()));
        let service = Self { tx, results: results.clone() };
        (service, move |lyrics| {
            let query = rx.try_recv().ok()?;
            Some(results.lock().unwrap().accept(&query, lyrics))
        })
    }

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
        if !state.pending.as_ref().is_some_and(|(recording, pending)| *recording == track.recording && *pending == key) {
            self.tx.send(LyricsQuery {
                recording: track.recording,
                netease_id: timeline.netease_id,
                track_key: key.clone(),
                title: track.title.clone(),
                artist: track.artist.clone(),
                album: track.album.clone(),
                duration_secs: (timeline.duration_secs > 1.0).then_some(timeline.duration_secs),
            }).ok()?;
            state.pending = Some((track.recording, key));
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
        if let Some(result) = q.netease_id.and_then(fetch_netease_windows) {
            return (result.0, Some(result.1));
        }
        if let Some((lyrics, content)) = fetch_lrclib_windows(q) {
            return (lyrics, Some(content));
        }
    }
    (SyncedLyrics::default(), None)
}

#[cfg(windows)]
fn netease_lyrics(body: &str) -> Option<(SyncedLyrics, String)> {
    let response: serde_json::Value = serde_json::from_str(body).ok()?;
    if response["code"].as_i64() != Some(200) { return None; }
    if response["nolyric"].as_bool() == Some(true) {
        return Some((SyncedLyrics { lines: Vec::new(), instrumental: true }, "[INSTRUMENTAL]".into()));
    }
    let raw = response["lrc"]["lyric"].as_str()?;
    let lines = parse_lrc(raw);
    (!lines.is_empty()).then(|| (SyncedLyrics { lines, instrumental: false }, raw.to_owned()))
}

#[cfg(windows)]
pub(crate) fn fetch_netease_windows(id: u64) -> Option<(SyncedLyrics, String)> {
    let path = format!("/api/song/lyric?id={id}&lv=1&kv=1&tv=-1");
    netease_lyrics(&winhttp_get_https("music.163.com", &path)?)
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
fn folded(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

#[cfg(windows)]
fn matches_recording(query: &LyricsQuery, row: &serde_json::Value) -> bool {
    let matches = |key: &str, expected: &str| row.get(key).and_then(serde_json::Value::as_str)
        .is_some_and(|text| !expected.is_empty() && folded(text) == folded(expected));
    matches("trackName", &query.title) && matches("artistName", &query.artist)
        && query.duration_secs.is_none_or(|duration| row["duration"].as_f64().is_some_and(|actual| (actual - duration).abs() <= 6.0))
}

#[cfg(windows)]
fn synced_recording(row: &serde_json::Value) -> Option<(SyncedLyrics, String)> {
    let raw = row["syncedLyrics"].as_str()?;
    let lines = parse_lrc(raw);
    (!lines.is_empty()).then(|| (SyncedLyrics { lines, instrumental: false }, raw.to_owned()))
}

#[cfg(windows)]
fn fetch_lrclib_windows(q: &LyricsQuery) -> Option<(SyncedLyrics, String)> {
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
            if val["instrumental"].as_bool() == Some(true) {
                return Some((SyncedLyrics { lines: Vec::new(), instrumental: true }, "[INSTRUMENTAL]".into()));
            }
            if let Some(recording) = synced_recording(&val) {
                return Some(recording);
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
    search_lyrics(q, &arr)
}

#[cfg(windows)]
fn search_lyrics(query: &LyricsQuery, rows: &[serde_json::Value]) -> Option<(SyncedLyrics, String)> {
    let album = folded(&query.album);
    let mut matches: Vec<_> = rows.iter()
        .filter(|row| matches_recording(query, row) && row["instrumental"].as_bool() != Some(true))
        .map(|row| {
            let other_album = !album.is_empty() && !row["albumName"].as_str().is_some_and(|name| folded(name) == album);
            let difference = query.duration_secs.zip(row["duration"].as_f64())
                .map_or(0.0, |(expected, actual)| (expected - actual).abs());
            (other_album, difference, row)
        })
        .collect();
    matches.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.total_cmp(&right.1)));
    matches.into_iter().find_map(|(_, _, row)| synced_recording(row))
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
    fn netease_hints_distinguish_audio_clock_lyrics_and_instrumental_in_each_language() {
        use harbor_app_preferences::Language::*;
        for (language, action) in [(SimplifiedChinese, "还原"), (TraditionalChinese, "還原"), (English, "Restore")] {
            let audio = LyricStatus::MissingTrack.hint(language, true).unwrap();
            let clock = LyricStatus::MissingClock.hint(language, false).unwrap();
            let missing = LyricStatus::Unavailable.hint(language, false).unwrap();
            let instrumental = LyricStatus::Instrumental.hint(language, false).unwrap();
            assert!(clock.contains(action), "{clock}");
            assert_ne!(audio, LyricStatus::MissingTrack.hint(language, false).unwrap());
            assert_ne!(clock, missing);
            assert_ne!(instrumental, missing);
            assert_eq!(LyricStatus::Synced(None).hint(language, false), None);
            assert_eq!(LyricStatus::Synced(Some("下一句".into())).hint(language, true), None);
        }
    }

    #[cfg(windows)]
    #[test]
    fn netease_uses_only_timed_lyrics_or_explicit_instrumental_status() {
        let response = r#"{"code":200,"lrc":{"lyric":"[00:01.20]海风\n[00:04.50]浪花"}}"#;
        let (lyrics, raw) = netease_lyrics(response).unwrap();
        assert_eq!(lyrics.line_at(1.2), Some("海风"));
        assert_eq!(lyrics.line_at(4.5), Some("浪花"));
        assert_eq!(parse_lrc(&raw), lyrics.lines);
        assert!(netease_lyrics(r#"{"code":200,"nolyric":true}"#).unwrap().0.instrumental);
        for missing in [r#"{"code":403,"nolyric":true}"#, r#"{"code":200,"uncollected":true}"#,
            r#"{"code":200,"lrc":{"lyric":"无时间轴"}}"#, ""] {
            assert!(netease_lyrics(missing).is_none());
        }
    }

    #[test]
    fn refreshing_one_expired_entry_does_not_drop_the_other_sixty_three() {
        let mut results = LyricsResults::default();
        let expired = Instant::now() - Duration::from_secs(61);
        for index in 0..64 {
            results.cache.insert(index.to_string(), (SyncedLyrics::default(), expired));
        }
        let mut query = LyricsQuery {
            recording: 1, netease_id: None, track_key: "0".into(), title: "海风".into(),
            artist: "歌手".into(), album: String::new(), duration_secs: Some(180.0),
        };
        for key in ["0", "64"] {
            query.track_key = key.into();
            results.pending = Some((query.recording, query.track_key.clone()));
            assert!(results.accept(&query, SyncedLyrics { instrumental: true, ..Default::default() }));
            assert_eq!(results.cache.len(), 64);
            assert_eq!(results.status("0", 0., Instant::now()), Some(LyricStatus::Instrumental));
        }
    }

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
            recording: 10, netease_id: None, track_key: "track".into(), title: "歌曲".into(), artist: "歌手".into(),
            album: String::new(), duration_secs: Some(202.0),
        };
        let row = |title: &str, artist: &str, seconds: u64| serde_json::json!({"trackName":title,"artistName":artist,"duration":seconds});
        assert!(matches_recording(&query, &row("歌曲", "歌手", 204)));
        assert!(!matches_recording(&query, &row("歌曲", "翻唱", 204)));
        assert!(!matches_recording(&query, &row("歌曲 Live", "歌手", 204)));
        assert!(!matches_recording(&query, &row("歌曲", "歌手", 222)));
    }

    #[test]
    #[cfg(windows)]
    fn lyric_search_checks_the_album_clock_and_timed_text_before_choosing() {
        let mut query = LyricsQuery {
            recording: 3, netease_id: None, track_key: "track".into(), title: "海风".into(), artist: "示例".into(),
            album: "  Morning  ".into(), duration_secs: Some(190.0),
        };
        let row = |album: &str, seconds: f64, text: &str| {
            serde_json::json!({"trackName":"海风", "artistName":"示例", "duration":seconds, "albumName":album, "syncedLyrics":text})
        };
        let rows = [
            row("Live", 190.0, "[00:02]现场"),
            row("Morning", 195.0, "[00:03]慢版"),
            row("morning", 190.0, "[00:00]\n[00:40]"),
            row("morning", 190.2, "[00:01]原曲"),
        ];
        assert_eq!(search_lyrics(&query, &rows).unwrap().1, "[00:01]原曲");
        query.album.clear();
        assert_eq!(search_lyrics(&query, &rows[1..]).unwrap().1, "[00:01]原曲");
        assert!(search_lyrics(&query, &rows[2..3]).is_none());
    }

    #[test]
    fn late_lyrics_for_another_session_album_or_closed_surface_are_discarded() {
        let query = LyricsQuery {
            recording: 12, netease_id: None, track_key: "player-one/album-a".into(), title: "Song".into(),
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
    fn offset_applies_to_the_entire_file_even_after_the_last_line() {
        let early = parse_lrc("\u{feff}[00:00.300]开头\n[00:10]歌声\n[Offset: +1250]");
        assert_eq!(early.len(), 2);
        assert_eq!(early[0].time_secs, 0.0);
        assert_eq!(early[1].time_secs, 8.75);
        let late = parse_lrc("[offset:-1250]\n[00:10]歌声\n[offset:invalid]");
        assert_eq!(late[0].time_secs, 11.25);
        assert_eq!(parse_lrc("[offset:2147483647]\n[00:10]歌声")[0].time_secs, 10.0);
    }

    #[test]
    fn timed_breaks_clear_the_previous_line_without_losing_bilingual_lyrics() {
        let sample = "[00:02]清风\n[00:04] \n[00:12]\n[00:12]雨声\n[00:12]Rain\n[00:12]\n[00:15]";
        let synced = SyncedLyrics { lines: parse_lrc(sample), instrumental: false };
        assert_eq!(synced.line_at(3.0), Some("清风"));
        assert_eq!(synced.line_at(4.5), None);
        assert_eq!(synced.line_at(12.5), Some("雨声 · Rain"));
        assert_eq!(synced.line_at(16.0), None);
        assert!(parse_lrc("[00:00] \n[00:04]<00:04.01>").is_empty());
    }

    #[test]
    fn only_valid_time_tags_are_removed_from_lyric_text() {
        let lines = parse_lrc("[00:1e1]bad\n[00:+2]bad\n[00:60]bad\n[00:03.50]<风> <00:04.00>海 <3");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "<风> 海 <3");
        assert_eq!(parse_lrc("[00:04]1 < 2 <00:04.50>以后")[0].text, "1 < 2 以后");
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
