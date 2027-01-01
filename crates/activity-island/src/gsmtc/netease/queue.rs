use super::{same_artists, ExternalMediaSnapshot};
use serde_json::Value;
use std::io::Read;
use std::time::{Duration, Instant, SystemTime};

const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Recording {
    pub id: u64,
    pub millis: u64,
}

impl Recording {
    pub fn seconds(self) -> f64 {
        self.millis as f64 / 1000.0
    }
}

#[derive(PartialEq)]
struct Song {
    title: String,
    artist: String,
    album: String,
    duration: Option<f64>,
}

impl Song {
    fn resolve(&self, data: &[u8]) -> Option<Recording> {
        if self.title.is_empty() || self.artist.is_empty() { return None; }
        let queue: Value = serde_json::from_slice(data).ok()?;
        let mut found = None;
        for entry in queue.get("list")?.as_array()? {
            let track = &entry["track"];
            let matches = |text: &Value, expected: &str| text.as_str().is_some_and(|name| name.trim().eq_ignore_ascii_case(expected));
            if !matches(&track["name"], &self.title)
                || (!self.album.is_empty() && !matches(&track["album"]["name"], &self.album)) { continue; }
            let artists = track["artists"].as_array()?.iter()
                .map(|item| item["name"].as_str().map(str::trim).filter(|name| !name.is_empty()))
                .collect::<Option<Vec<_>>>()?;
            if !same_artists(&artists.join("/"), &self.artist) { continue; }
            let millis = track["duration"].as_u64().filter(|value| (1001..=86_400_000).contains(value))?;
            if self.duration.is_some_and(|seconds| (millis as f64 / 1000.0 - seconds).abs() > 1.0) { continue; }
            let id = track["id"].as_u64().or_else(|| {
                let digits = track["id"].as_str()?;
                digits.bytes().all(|byte| byte.is_ascii_digit()).then(|| digits.parse().ok()).flatten()
            }).filter(|id| *id != 0)?;
            let recording = Recording { id, millis };
            if found.replace(recording).is_some_and(|prior| prior != recording) { return None; }
        }
        found
    }
}

struct Lookup {
    song: Song,
    checked: Instant,
    version: Option<(SystemTime, u64)>,
    recording: Option<Recording>,
}

#[derive(Default)]
pub(super) struct Queue(Option<Lookup>);

impl Queue {
    pub(super) fn lookup(&mut self, track: &ExternalMediaSnapshot) -> Option<Recording> {
        if !super::source(&track.source_id.to_ascii_lowercase()) || track.title.is_empty() || track.artist.is_empty() {
            return None;
        }
        let song = Song {
            title: track.title.clone(), artist: track.artist.clone(), album: track.album.clone(),
            duration: track.timeline.map(|clock| clock.duration_secs),
        };
        let checked = Instant::now();
        let cached = self.0.as_mut().filter(|last| last.song == song);
        if let Some(last) = &cached {
            if checked.duration_since(last.checked) < Duration::from_secs(3) { return last.recording; }
        }
        let base = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        if !base.is_absolute() { return None; }
        let path = base.join(r"NetEase\CloudMusic\webdata\file\playingList");
        let version = std::fs::metadata(&path).ok()
            .filter(|meta| meta.is_file() && meta.len() <= MAX_BYTES)
            .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
        if let Some(last) = cached.filter(|last| last.version == version) {
            last.checked = checked;
            return last.recording;
        }
        let recording = if let Some((_, size)) = version {
            let mut data = Vec::with_capacity(size as usize);
            let count = std::fs::File::open(&path).ok()?.take(MAX_BYTES + 1).read_to_end(&mut data).ok()?;
            if count as u64 != size { return None; }
            song.resolve(&data)
        } else {
            None
        };
        self.0 = Some(Lookup { song, checked, version, recording });
        recording
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn queue_needs_the_full_artist_list_and_one_matching_recording() {
        let mut song = Song { title: "海风".into(), artist: "甲 / 乙".into(), album: "白昼".into(), duration: None };
        let row = |id: Value, album: &str, millis: u64| json!({"track": {
            "id": id, "name": "海风", "artists": [{"name":"甲"},{"name":"乙"}], "album":{"name":album}, "duration":millis
        }});
        let first = row(json!("73"), "白昼", 189456);
        let other = row(json!(31), "夜晚", 211000);
        let entries = json!({"list":[first, other, first]}).to_string();
        let expected = Some(Recording { id: 73, millis: 189456 });
        assert_eq!(song.resolve(entries.as_bytes()), expected);
        song.album.clear();
        assert_eq!(song.resolve(entries.as_bytes()), None);
        song.duration = Some(189.0);
        assert_eq!(song.resolve(entries.as_bytes()), expected);
        song.artist = "甲".into();
        assert_eq!(song.resolve(entries.as_bytes()), None);
        song.artist = "甲/乙".into();
        for bad in [json!(0), json!(-1), json!("1&kv=1"), json!(""), json!(null)] {
            let data = json!({"list":[row(bad,"白昼",189456)]}).to_string();
            assert_eq!(song.resolve(data.as_bytes()), None);
        }
        assert_eq!(song.resolve(b"{"), None);
    }
}
