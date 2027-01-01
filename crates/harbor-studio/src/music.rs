use harbor_music_library::{LibraryMode, MusicLibrary};
use serde_json::{json, Value};

const PAGE_SIZE: usize = 32;

pub(crate) fn reply(id: &str, result: Result<Value, String>) -> Value {
    match result {
        Ok(data) => json!({"type":"result", "replyTo":id, "ok":true, "data":data}),
        Err(error) => json!({"type":"result", "replyTo":id, "ok":false, "error":error}),
    }
}

fn page(library: &MusicLibrary, payload: &Value) -> Value {
    let query = payload["query"].as_str().unwrap_or_default().trim().to_lowercase();
    let requested = payload["page"].as_u64().unwrap_or(0);
    let tracks: Vec<_> = library.tracks().iter().filter(|track| {
        query.is_empty() || track.path().to_string_lossy().to_lowercase().contains(&query)
    }).collect();
    let pages = tracks.len().div_ceil(PAGE_SIZE).max(1);
    let index = requested.min((pages - 1) as u64) as usize;
    let rows: Vec<_> = tracks.iter().skip(index * PAGE_SIZE).take(PAGE_SIZE).map(|track| {
        json!({"id":track.id(), "title":track.title(), "path":track.path().to_string_lossy()})
    }).collect();
    json!({
        "total":library.tracks().len(), "matched":tracks.len(), "tracks":rows,
        "page":index, "pages":pages,
    })
}

pub(crate) fn library_request(action: &str, payload: &Value, owner: isize) -> Result<Value, String> {
    let library = MusicLibrary::open_default().map_err(|error| format!("读取曲库失败：{error}"))?;
    if let LibraryMode::ReadOnly(reason) = library.mode() {
        return Err(format!("曲库文件无法读取，已保留原件：{reason:?}"));
    }
    match action {
        "getMusicLibrary" => Ok(page(&library, payload)),
        #[cfg(windows)]
        "importMusic" => {
            let Some(paths) = harbor_music_panel::choose_files(owner)? else {
                return Ok(Value::Null);
            };
            let mut library = library;
            let report = library.add_selected_files(paths).map_err(|error| format!("曲库未保存：{error}"))?;
            let skipped = report.skipped() - report.duplicates;
            Ok(json!({"message":format!("已添加 {} 首，重复 {} 首，其他跳过 {skipped} 项", report.added, report.duplicates)}))
        }
        #[cfg(windows)]
        "playMusicTrack" => {
            let id = payload["id"].as_str().ok_or("请选择本地曲目")?;
            if !library.tracks().iter().any(|track| track.id() == id) {
                return Err("所选曲目已移出队列，请刷新曲库".into());
            }
            harbor_music_panel::play_from_studio(id.to_owned())?;
            Ok(Value::Null)
        }
        _ => Err("当前平台不支持该音乐操作".into()),
    }
}

#[derive(Default)]
pub(crate) struct Session {
    #[cfg(windows)]
    observer: Option<harbor_activity_island::SystemMediaObserver>,
}

#[cfg(windows)]
fn artwork_url(cover: &harbor_activity_island::AlbumArt) -> String {
    let mut rgba = cover.bgra.to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let alpha = pixel[3];
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = (u16::from(*channel) * 255 / u16::from(alpha)).min(255) as u8;
            }
        }
    }
    let png = crate::apps::encode_rgba_png(cover.width, cover.height, &rgba);
    format!("data:image/png;base64,{}", crate::apps::base64_encode(&png))
}

impl Session {
    #[cfg(windows)]
    pub(crate) fn request(&mut self, name: &str, payload: &Value) -> Result<Value, String> {
        use harbor_activity_island::{LyricStatus, MediaOrigin, MusicAction, SystemMediaObserver};

        if name == "releaseMusicSession" {
            self.observer = None;
            return Ok(Value::Null);
        }
        if name == "selectMusicSession" {
            let target = payload["target"].as_u64().ok_or("请选择播放器")?;
            if !self.observer.as_ref().is_some_and(|observer| observer.select((target != 0).then_some(target))) {
                return Err("播放器已变化，请重新选择".into());
            }
            return Ok(Value::Null);
        }
        if name == "controlMusicSession" {
            let target = payload["target"].as_u64().ok_or("请选择正在播放的音乐")?;
            let action = match payload["action"].as_str() {
                Some("prev") => MusicAction::Previous,
                Some("pause") => MusicAction::Pause,
                Some("resume") => MusicAction::Resume,
                Some("next") => MusicAction::Next,
                _ => return Err("未知的音乐指令".into()),
            };
            if !self.observer.as_ref().is_some_and(|observer| observer.control(target, action)) {
                return Err("播放器或曲目已变化，请重新选择操作".into());
            }
            return Ok(Value::Null);
        }
        if self.observer.is_none() {
            self.observer = SystemMediaObserver::start();
        }
        let observer = self.observer.as_ref().ok_or("无法读取系统媒体会话")?;
        let Some(item) = observer.latest() else { return Ok(Value::Null) };
        let players: Vec<_> = observer.players().into_iter().map(|player| json!({
            "target":player.target, "platform":player.platform, "title":player.title, "untitled":player.untitled,
        })).collect();
        let (status, line) = match observer.lyric_status(item.target) {
            Some(LyricStatus::MissingTrack) => ("track", None),
            Some(LyricStatus::MissingClock) => ("clock", None),
            Some(LyricStatus::Unavailable) => ("unavailable", None),
            Some(LyricStatus::Instrumental) => ("instrumental", None),
            Some(LyricStatus::Synced(line)) => ("synced", line),
            _ => ("loading", None),
        };
        let cover = item.artwork.as_deref().filter(|_| payload["coverTarget"].as_u64() != Some(item.target)).map(artwork_url);
        Ok(json!({
            "target":item.target, "title":item.title, "artist":item.artist,
            "platform":item.platform, "playing":item.playing,
            "position":item.position_secs, "duration":item.duration_secs, "estimated":item.estimated,
            "players":players, "pinned":observer.pinned(), "untitled":item.untitled,
            "audioOnly":item.origin == MediaOrigin::Audio, "caption":item.origin != MediaOrigin::System && !item.untitled,
            "canPrevious":item.actions.contains(&Some(MusicAction::Previous)),
            "canToggle":item.actions.contains(&Some(if item.playing { MusicAction::Pause } else { MusicAction::Resume })),
            "canNext":item.actions.contains(&Some(MusicAction::Next)),
            "hasCover":item.artwork.is_some(), "cover":cover, "lyricStatus":status, "lyric":line,
        }))
    }

    #[cfg(not(windows))]
    pub(crate) fn request(&mut self, _name: &str, _payload: &Value) -> Result<Value, String> {
        Ok(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::{SystemTime, UNIX_EPOCH}};

    #[test]
    fn search_precedes_pagination_and_covers_every_imported_file() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("harbor-music-page-{}-{stamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let paths = (0..75).map(|number| {
            let file = root.join(format!("Track-{number:03}.wav"));
            fs::write(&file, [0u8; 8]).unwrap();
            file
        }).collect::<Vec<_>>();
        let mut library = MusicLibrary::open_in(&root).unwrap();
        let result = library.add_selected_files(&paths).unwrap();
        assert_eq!(result.added, paths.len());
        let last = page(&library, &json!({"page":1000}));
        assert_eq!(last["pages"], 3);
        assert_eq!(last["tracks"].as_array().unwrap().len(), 11);
        let found = page(&library, &json!({"query":" TRAck-074 ", "page":1}));
        assert_eq!(found["matched"], 1);
        assert_eq!(found["page"], 0);
        assert_eq!(found["tracks"][0]["id"], last["tracks"][10]["id"]);
        assert_eq!(page(&library, &json!({"query":"missing song"}))["matched"], 0);
        for entry in fs::read_dir(&root).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn inactive_music_page_does_not_start_an_observer_for_stale_commands() {
        let mut session = Session::default();
        let result = session.request("controlMusicSession", &json!({"target":2,"action":"next"}));
        #[cfg(windows)]
        assert!(result.is_err() && session.observer.is_none());
        #[cfg(windows)]
        assert!(session.request("selectMusicSession", &json!({"target":5})).is_err() && session.observer.is_none());
    }
}
