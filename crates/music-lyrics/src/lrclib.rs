//! Free, unauthenticated LRCLIB online lyric fallback (`https://lrclib.net`).
//! Local `.lrc` / extended sidecars always take precedence; this module is only
//! consulted when local lyrics are missing and online fallback is enabled.

use crate::{Lyrics, LyricsError};
use serde::Deserialize;
use std::fmt;
use std::path::Path;

pub const LRCLIB_HOST: &str = "lrclib.net";
pub const LRCLIB_TIMEOUT_MS: i32 = 4_000;
pub const LRCLIB_MAX_RESPONSE_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LrclibQuery {
    pub track_name: String,
    pub artist_name: Option<String>,
    pub album_name: Option<String>,
    pub duration_secs: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LrclibError {
    EmptyQuery,
    Network(String),
    HttpStatus(u32),
    ResponseTooLarge,
    InvalidJson,
    InvalidLyrics(LyricsError),
    UnsupportedPlatform,
}

impl fmt::Display for LrclibError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyQuery => f.write_str("曲目信息为空，无法在线查询歌词"),
            Self::Network(msg) => write!(f, "LRCLIB 网络请求失败：{msg}"),
            Self::HttpStatus(code) => write!(f, "LRCLIB 返回状态码 {code}"),
            Self::ResponseTooLarge => f.write_str("LRCLIB 响应超过大小上限"),
            Self::InvalidJson => f.write_str("LRCLIB 响应 JSON 无效"),
            Self::InvalidLyrics(err) => write!(f, "LRCLIB 歌词解析失败：{err}"),
            Self::UnsupportedPlatform => f.write_str("当前平台不支持 WinHTTP 在线歌词请求"),
        }
    }
}

impl std::error::Error for LrclibError {}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibRecord {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

fn strip_leading_track_number(stem: &str) -> &str {
    let trimmed = stem.trim();
    let bytes = trimmed.as_bytes();
    let mut digits = 0;
    while digits < bytes.len() && digits < 4 && bytes[digits].is_ascii_digit() {
        digits += 1;
    }
    if digits == 0 || digits >= bytes.len() {
        return trimmed;
    }
    let rest = &trimmed[digits..];
    for sep in [". ", " - ", " _ ", "、", ".", "_"] {
        if let Some(after) = rest.strip_prefix(sep) {
            let cleaned = after.trim();
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }
    trimmed
}

pub fn query_from_track_path(track: &Path, duration_secs: Option<u32>) -> Option<LrclibQuery> {
    let stem = track.file_stem()?.to_string_lossy();
    let cleaned = strip_leading_track_number(&stem);
    if cleaned.is_empty() {
        return None;
    }
    for sep in [" - ", " — ", " – "] {
        if let Some((left, right)) = cleaned.split_once(sep) {
            let artist = left.trim();
            let title = right.trim();
            if !artist.is_empty() && !title.is_empty() {
                return Some(LrclibQuery {
                    track_name: title.to_owned(),
                    artist_name: Some(artist.to_owned()),
                    album_name: None,
                    duration_secs: duration_secs.filter(|d| *d > 0),
                });
            }
        }
    }
    Some(LrclibQuery {
        track_name: cleaned.to_owned(),
        artist_name: None,
        album_name: None,
        duration_secs: duration_secs.filter(|d| *d > 0),
    })
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

pub fn build_get_path(query: &LrclibQuery) -> Result<String, LrclibError> {
    let track = query.track_name.trim();
    if track.is_empty() {
        return Err(LrclibError::EmptyQuery);
    }
    let mut path = format!("/api/get?track_name={}", percent_encode(track));
    if let Some(artist) = query.artist_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        path.push_str("&artist_name=");
        path.push_str(&percent_encode(artist));
    }
    if let Some(album) = query.album_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        path.push_str("&album_name=");
        path.push_str(&percent_encode(album));
    }
    if let Some(duration) = query.duration_secs.filter(|d| *d > 0) {
        path.push_str("&duration=");
        path.push_str(&duration.to_string());
    }
    Ok(path)
}

pub fn build_search_path(query: &LrclibQuery) -> Result<String, LrclibError> {
    let track = query.track_name.trim();
    if track.is_empty() {
        return Err(LrclibError::EmptyQuery);
    }
    let mut path = format!("/api/search?track_name={}", percent_encode(track));
    if let Some(artist) = query.artist_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        path.push_str("&artist_name=");
        path.push_str(&percent_encode(artist));
    }
    Ok(path)
}

fn parse_record_lyrics(record: &LrclibRecord) -> Result<Option<Lyrics>, LrclibError> {
    if record.instrumental {
        return Ok(None);
    }
    let Some(synced) = record.synced_lyrics.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let lyrics = Lyrics::parse(synced.as_bytes()).map_err(LrclibError::InvalidLyrics)?;
    if lyrics.is_empty() {
        Ok(None)
    } else {
        Ok(Some(lyrics))
    }
}

pub fn parse_get_response(bytes: &[u8]) -> Result<Option<Lyrics>, LrclibError> {
    if bytes.len() > LRCLIB_MAX_RESPONSE_BYTES {
        return Err(LrclibError::ResponseTooLarge);
    }
    let record: LrclibRecord =
        serde_json::from_slice(bytes).map_err(|_| LrclibError::InvalidJson)?;
    parse_record_lyrics(&record)
}

fn score_candidate(record: &LrclibRecord, query: &LrclibQuery) -> i32 {
    let mut score = 0;
    let want_track = query.track_name.trim().to_ascii_lowercase();
    if let Some(track) = record.track_name.as_deref() {
        let got = track.trim().to_ascii_lowercase();
        if got == want_track {
            score += 40;
        } else if got.contains(&want_track) || want_track.contains(&got) {
            score += 20;
        }
    }
    if let Some(want_artist) = query.artist_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let want_artist = want_artist.to_ascii_lowercase();
        if let Some(artist) = record.artist_name.as_deref() {
            let got = artist.trim().to_ascii_lowercase();
            if got == want_artist {
                score += 40;
            } else if got.contains(&want_artist) || want_artist.contains(&got) {
                score += 20;
            }
        }
    }
    if let (Some(want_dur), Some(got_dur)) = (query.duration_secs, record.duration) {
        if got_dur.is_finite() && got_dur > 0.0 {
            let diff = (got_dur - f64::from(want_dur)).abs();
            if diff <= 2.0 {
                score += 30;
            } else if diff <= 6.0 {
                score += 15;
            } else if diff > 20.0 {
                score -= 20;
            }
        }
    }
    score
}

pub fn parse_search_response(bytes: &[u8], query: &LrclibQuery) -> Result<Option<Lyrics>, LrclibError> {
    if bytes.len() > LRCLIB_MAX_RESPONSE_BYTES {
        return Err(LrclibError::ResponseTooLarge);
    }
    let records: Vec<LrclibRecord> =
        serde_json::from_slice(bytes).map_err(|_| LrclibError::InvalidJson)?;
    let mut best: Option<(i32, &LrclibRecord)> = None;
    for record in &records {
        if record.instrumental {
            continue;
        }
        if record
            .synced_lyrics
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            continue;
        }
        let score = score_candidate(record, query);
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, record));
        }
    }
    match best {
        Some((_, record)) => parse_record_lyrics(record),
        None => Ok(None),
    }
}

#[cfg(windows)]
fn winhttp_get(path_and_query: &str) -> Result<(u32, Vec<u8>), LrclibError> {
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{Foundation::GetLastError, Networking::WinHttp::*};

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }
    fn last_err(stage: &str) -> LrclibError {
        let code = unsafe { GetLastError() };
        LrclibError::Network(format!("{stage} ({code})"))
    }
    unsafe {
        let agent = wide("HarborDock/0.6 (https://github.com)");
        let session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if session.is_null() {
            return Err(last_err("open"));
        }
        let session = Handle(session);
        let _ = WinHttpSetTimeouts(
            session.0,
            LRCLIB_TIMEOUT_MS,
            LRCLIB_TIMEOUT_MS,
            LRCLIB_TIMEOUT_MS,
            LRCLIB_TIMEOUT_MS,
        );
        let host = wide(LRCLIB_HOST);
        let conn = WinHttpConnect(session.0, host.as_ptr(), 443, 0);
        if conn.is_null() {
            return Err(last_err("connect"));
        }
        let conn = Handle(conn);
        let verb = wide("GET");
        let path = wide(path_and_query);
        let req = WinHttpOpenRequest(
            conn.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            return Err(last_err("request"));
        }
        let req = Handle(req);
        let disable = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        let _ = WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable as *const u32).cast(),
            4,
        );
        let headers = wide("Accept: application/json\r\nAccept-Encoding: identity\r\n");
        if WinHttpSendRequest(req.0, headers.as_ptr(), u32::MAX, null(), 0, 0, 0) == 0 {
            return Err(last_err("send"));
        }
        if WinHttpReceiveResponse(req.0, null_mut()) == 0 {
            return Err(last_err("receive"));
        }
        let mut status = 0u32;
        let mut status_len = 4u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut status_len,
            null_mut(),
        ) == 0
        {
            return Err(last_err("status"));
        }
        if status != 200 {
            return Ok((status, Vec::new()));
        }
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(req.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read) == 0 {
                return Err(last_err("read"));
            }
            if read == 0 {
                break;
            }
            if bytes.len() + read as usize > LRCLIB_MAX_RESPONSE_BYTES {
                return Err(LrclibError::ResponseTooLarge);
            }
            bytes.extend_from_slice(&chunk[..read as usize]);
        }
        Ok((status, bytes))
    }
}

#[cfg(not(windows))]
fn winhttp_get(_path_and_query: &str) -> Result<(u32, Vec<u8>), LrclibError> {
    Err(LrclibError::UnsupportedPlatform)
}

pub fn fetch_for_query(query: &LrclibQuery) -> Result<Option<Lyrics>, LrclibError> {
    let get_path = build_get_path(query)?;
    if let Ok((200, body)) = winhttp_get(&get_path) {
        if let Ok(Some(lyrics)) = parse_get_response(&body) {
            return Ok(Some(lyrics));
        }
    }
    let search_path = build_search_path(query)?;
    let (status, body) = winhttp_get(&search_path)?;
    if status == 404 {
        return Ok(None);
    }
    if status != 200 {
        return Err(LrclibError::HttpStatus(status));
    }
    parse_search_response(&body, query)
}

pub fn fetch_for_track(track: &Path, duration_secs: Option<u32>) -> Result<Option<Lyrics>, LrclibError> {
    let Some(query) = query_from_track_path(track, duration_secs) else {
        return Err(LrclibError::EmptyQuery);
    };
    fetch_for_query(&query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_artist_and_title_from_common_track_filenames() {
        let q = query_from_track_path(Path::new(r"D:\Music\01. 周杰伦 - 晴天.flac"), Some(269)).unwrap();
        assert_eq!(q.artist_name.as_deref(), Some("周杰伦"));
        assert_eq!(q.track_name, "晴天");
        assert_eq!(q.duration_secs, Some(269));

        let q2 = query_from_track_path(Path::new(r"C:\Audio\OnlyTitle.wav"), None).unwrap();
        assert_eq!(q2.artist_name, None);
        assert_eq!(q2.track_name, "OnlyTitle");
    }

    #[test]
    fn builds_percent_encoded_get_and_search_paths() {
        let query = LrclibQuery {
            track_name: "晴天".into(),
            artist_name: Some("周杰伦".into()),
            album_name: Some("叶惠美".into()),
            duration_secs: Some(269),
        };
        let get_path = build_get_path(&query).unwrap();
        assert!(get_path.starts_with("/api/get?track_name=%E6%99%B4%E5%A4%A9"));
        assert!(get_path.contains("&artist_name=%E5%91%A8%E6%9D%B0%E4%BC%A6"));
        assert!(get_path.contains("&album_name=%E5%8F%B6%E6%83%A0%E7%BE%8E"));
        assert!(get_path.ends_with("&duration=269"));

        let search_path = build_search_path(&query).unwrap();
        assert_eq!(
            search_path,
            "/api/search?track_name=%E6%99%B4%E5%A4%A9&artist_name=%E5%91%A8%E6%9D%B0%E4%BC%A6"
        );
    }

    #[test]
    fn parses_get_response_and_ignores_instrumental_or_unsynced() {
        let body = br#"{
            "trackName": "Test",
            "artistName": "Artist",
            "duration": 180.0,
            "instrumental": false,
            "syncedLyrics": "[00:01.00]Line one\n[00:02.50]Line two"
        }"#;
        let lyrics = parse_get_response(body).unwrap().unwrap();
        assert_eq!(lyrics.at_ms(1_200).current_line().unwrap().text(), "Line one");
        assert_eq!(lyrics.at_ms(2_600).current_line().unwrap().text(), "Line two");

        let inst = br#"{"instrumental":true,"syncedLyrics":"[00:01.00]Ignored"}"#;
        assert!(parse_get_response(inst).unwrap().is_none());
    }

    #[test]
    fn search_response_picks_best_matching_synced_candidate() {
        let query = LrclibQuery {
            track_name: "Starlight".into(),
            artist_name: Some("Harbor".into()),
            album_name: None,
            duration_secs: Some(210),
        };
        let body = br#"[
            {"trackName":"Starlight","artistName":"Other","duration":260.0,"syncedLyrics":"[00:01.00]Wrong"},
            {"trackName":"Starlight","artistName":"Harbor","duration":211.0,"syncedLyrics":"[00:01.00]Right"}
        ]"#;
        let lyrics = parse_search_response(body, &query).unwrap().unwrap();
        assert_eq!(lyrics.at_ms(1_500).current_line().unwrap().text(), "Right");
    }
}
