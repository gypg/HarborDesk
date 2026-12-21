//! Visible-only LRC session. A hidden surface never reads a sidecar or the
//! media clock. One track's success, absence or error is cached across toggles.

use harbor_music_lyrics::{
    load_for_track, lrclib, sync::DriftCalibrator, Cue, Lyrics, LyricsError, TrackLyrics,
};
use harbor_music_lyrics_window::{LyricsUpdate, PlaybackHint};
use harbor_music_playback::PlaybackStatus;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Instant,
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct TrackKey {
    id: String,
    path: PathBuf,
}

pub(crate) enum LyricsAction {
    Unchanged,
    Close,
    Update(LyricsUpdate),
}

struct CueRange {
    from: u64,
    through: Option<u64>,
    current: String,
    next: String,
}

impl CueRange {
    fn contains(&self, position: u64) -> bool {
        position >= self.from && self.through.is_none_or(|end| position < end)
    }
}

#[derive(Default)]
pub(crate) struct LyricsSession {
    open: bool,
    track: Option<TrackKey>,
    cached: Option<Result<TrackLyrics, LyricsError>>,
    cue: Option<CueRange>,
    last: Option<LyricsUpdate>,
    last_status: Option<PlaybackStatus>,
    document: Option<harbor_music_lyrics::timed::Document>,
    last_extended: Option<LyricsUpdate>,
    calibrator: DriftCalibrator,
    clock_origin: Option<Instant>,
    last_calibrated_ms: Option<u64>,
    online_fallback: bool,
    pending_online: Option<(TrackKey, mpsc::Receiver<Option<Lyrics>>)>,
    online_cache: HashMap<TrackKey, Option<Lyrics>>,
}

impl LyricsSession {
    pub(crate) fn with_online_fallback(enabled: bool) -> Self {
        Self {
            online_fallback: enabled,
            ..Self::default()
        }
    }

    /// Called only on an explicit user open. Active playback, rather than a
    /// highlighted but unplayed row, determines the LRC and media clock.
    pub(crate) fn open(&mut self, track: Option<(&str, &Path)>) {
        let track = track.map(|(id, path)| TrackKey {
            id: id.to_owned(),
            path: path.to_owned(),
        });
        if self.track != track {
            self.cached = None;
            self.document = None;
            self.pending_online = None;
            self.calibrator.reset();
            self.clock_origin = None;
            self.last_calibrated_ms = None;
        }
        self.track = track;
        self.open = true;
        self.cue = None;
        self.last = None;
        self.last_status = None;
        self.last_extended = None;
    }

    pub(crate) fn dismiss(&mut self) {
        self.open = false;
        self.cue = None;
        self.last = None;
        self.last_status = None;
        self.last_extended = None;
        self.calibrator.reset();
        self.clock_origin = None;
        self.last_calibrated_ms = None;
    }

    fn poll_online_fallback(&mut self) -> bool {
        let Some(track_key) = self.track.clone() else {
            return false;
        };
        if let Some((pending_key, rx)) = &self.pending_online {
            if pending_key != &track_key {
                self.pending_online = None;
            } else {
                match rx.try_recv() {
                    Ok(result) => {
                        self.pending_online = None;
                        self.online_cache.insert(track_key.clone(), result.clone());
                        if let Some(lyrics) = result {
                            let sidecar = track_key.path.with_extension("lrclib");
                            self.cached = Some(Ok(TrackLyrics::Loaded { sidecar, lyrics }));
                            self.cue = None;
                        }
                        return false;
                    }
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.pending_online = None;
                        self.online_cache.insert(track_key, None);
                        return false;
                    }
                }
            }
        }
        if !self.online_fallback {
            return false;
        }
        let is_missing = matches!(self.cached, Some(Ok(TrackLyrics::Missing { .. })));
        if !is_missing {
            return false;
        }
        if let Some(cached_online) = self.online_cache.get(&track_key).cloned() {
            if let Some(lyrics) = cached_online {
                let sidecar = track_key.path.with_extension("lrclib");
                self.cached = Some(Ok(TrackLyrics::Loaded { sidecar, lyrics }));
                self.cue = None;
            }
            return false;
        }
        let (tx, rx) = mpsc::channel();
        let path = track_key.path.clone();
        if std::thread::Builder::new()
            .name("harbor-lrclib-fetch".into())
            .spawn(move || {
                let found = lrclib::fetch_for_track(&path, None).ok().flatten();
                let _ = tx.send(found);
            })
            .is_ok()
        {
            self.pending_online = Some((track_key, rx));
            true
        } else {
            self.online_cache.insert(track_key, None);
            false
        }
    }

    fn calibrate_position(&mut self, status: PlaybackStatus, raw: Option<u64>) -> Option<u64> {
        let Some(raw_ms) = raw else {
            self.last_calibrated_ms = None;
            return None;
        };
        let playing = status == PlaybackStatus::Playing;
        let origin = *self.clock_origin.get_or_insert_with(Instant::now);
        let now_ms = origin.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let calibrated = self.calibrator.sample(playing, raw_ms, now_ms);
        self.last_calibrated_ms = Some(calibrated);
        Some(calibrated)
    }

    pub(crate) fn follows(&self, active_id: Option<&str>) -> bool {
        self.track.as_ref().map(|track| track.id.as_str()) == active_id
    }

    pub(crate) fn update(
        &mut self,
        visible: bool,
        same_track: bool,
        status: PlaybackStatus,
        position: impl FnOnce() -> Option<u64>,
    ) -> LyricsAction {
        if visible && self.open && same_track && self.poll_online_fallback() {
            let waiting = LyricsUpdate {
                current: "正在在线查找歌词…".into(),
                next: "LRCLIB 免费词库".into(),
                hint: if status == PlaybackStatus::Paused {
                    PlaybackHint::Paused
                } else {
                    PlaybackHint::Playing
                },
            };
            return if self.last.as_ref() == Some(&waiting) {
                LyricsAction::Unchanged
            } else {
                self.last = Some(waiting.clone());
                LyricsAction::Update(waiting)
            };
        }
        let mut loaded = None;
        let mut last_calibrated = None;
        let action = self.update_with(
            visible,
            same_track,
            status,
            position,
            |track| {
                let document =
                    harbor_music_lyrics::timed::load(track).map_err(|e| LyricsError::Extended {
                        code: e.code,
                        line: e.line,
                    })?;
                let lyrics = if let Some(document) = &document {
                    TrackLyrics::Loaded {
                        sidecar: track.with_extension("extended"),
                        lyrics: harbor_music_lyrics::Lyrics::parse(document.to_lrc().as_bytes())?,
                    }
                } else {
                    load_for_track(track)?
                };
                loaded = Some(document);
                Ok(lyrics)
            },
        );
        if self.document.is_some() || loaded.as_ref().is_some_and(Option::is_some) {
            last_calibrated = self.last_calibrated_ms;
        }
        if let Some(document) = loaded {
            self.document = document;
        }
        if visible && self.open && same_track && self.online_fallback && self.poll_online_fallback() {
            let waiting = LyricsUpdate {
                current: "正在在线查找歌词…".into(),
                next: "LRCLIB 免费词库".into(),
                hint: if status == PlaybackStatus::Paused {
                    PlaybackHint::Paused
                } else {
                    PlaybackHint::Playing
                },
            };
            self.last = Some(waiting.clone());
            return LyricsAction::Update(waiting);
        }
        if let (Some(document), Some(time)) = (&self.document, last_calibrated) {
            let current = document.at_ms(time).collect::<Vec<_>>();
            let mut update = self.last.clone().unwrap_or_else(LyricsUpdate::no_lyrics);
            update.current = current
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\r\n");
            let mut details = Vec::new();
            for line in current {
                let words = line
                    .words_at_ms(time)
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join("");
                if !words.is_empty() {
                    details.push(format!("♪ {words}"));
                }
                if let Some(translation) = &line.translation {
                    details.push(translation.clone());
                }
                if let Some(romanization) = &line.romanization {
                    details.push(romanization.clone());
                }
            }
            if let Some(next) = document.lines.iter().find(|l| l.start_ms > time) {
                details.push(next.text.clone());
            }
            update.next = details.join("\r\n");
            if self.last_extended.as_ref() == Some(&update) {
                LyricsAction::Unchanged
            } else {
                self.last_extended = Some(update.clone());
                LyricsAction::Update(update)
            }
        } else {
            action
        }
    }

    fn update_with(
        &mut self,
        visible: bool,
        same_track: bool,
        status: PlaybackStatus,
        position: impl FnOnce() -> Option<u64>,
        load: impl FnOnce(&Path) -> Result<TrackLyrics, LyricsError>,
    ) -> LyricsAction {
        if !visible || !self.open {
            self.dismiss();
            return LyricsAction::Unchanged;
        }
        self.last_calibrated_ms = None;
        if !same_track {
            self.dismiss();
            return LyricsAction::Close;
        }
        // A pause command samples once. Stale timer messages never add a
        // paused clock query; resuming uses the backend's current position.
        if status == PlaybackStatus::Paused
            && self.last_status == Some(status)
            && self.last.is_some()
        {
            return LyricsAction::Unchanged;
        }
        let mut update = if self.track.is_none() {
            LyricsUpdate {
                current: "请先播放曲目".into(),
                ..LyricsUpdate::no_lyrics()
            }
        } else if status == PlaybackStatus::Loading {
            LyricsUpdate::loading()
        } else if matches!(status, PlaybackStatus::Empty | PlaybackStatus::Failed) {
            LyricsUpdate {
                current: "当前没有可播放曲目".into(),
                ..LyricsUpdate::no_lyrics()
            }
        } else {
            if self.cached.is_none() {
                self.cached = Some(load(&self.track.as_ref().unwrap().path));
            }
            let has_timed_lyrics = matches!(
                self.cached.as_ref().unwrap(),
                Ok(TrackLyrics::Loaded { lyrics, .. }) if !lyrics.is_empty()
            );
            if has_timed_lyrics {
                let raw_position = position();
                let calibrated = self.calibrate_position(status, raw_position);
                if let Some(position) = calibrated {
                    if !self.cue.as_ref().is_some_and(|cue| cue.contains(position)) {
                        let Ok(TrackLyrics::Loaded { lyrics, .. }) = self.cached.as_ref().unwrap() else {
                            unreachable!()
                        };
                        let selected = lyrics.at_ms(position);
                            self.cue = Some(CueRange {
                                from: selected
                                    .current_line()
                                    .map_or(0, |cue| cue.start_ms().max(0) as u64),
                                through: selected.next_change().map(|time| time.as_millis() as u64),
                                current: join_cues(selected.current),
                                next: join_cues(selected.next),
                            });
                    }
                    let cue = self.cue.as_ref().unwrap();
                    let hint = if status == PlaybackStatus::Paused {
                        PlaybackHint::Paused
                    } else {
                        PlaybackHint::Playing
                    };
                    if self.last_status == Some(status)
                        && self.last.as_ref().is_some_and(|last| {
                            last.hint == hint
                                && last.current == cue.current
                                && last.next == cue.next
                        })
                    {
                        return LyricsAction::Unchanged;
                    }
                    LyricsUpdate::playing(&cue.current, &cue.next)
                } else {
                    LyricsUpdate::loading()
                }
            } else {
                match self.cached.as_ref().unwrap() {
                Ok(TrackLyrics::Missing { .. }) => LyricsUpdate {
                    current: "未找到同名 .lrc 歌词".into(),
                    ..LyricsUpdate::no_lyrics()
                },
                Ok(TrackLyrics::Loaded { lyrics, .. }) => LyricsUpdate {
                    current: if lyrics.diagnostics().is_empty() {
                        "歌词文件没有定时歌词".into()
                    } else {
                        "歌词文件没有有效的时间标签".into()
                    },
                    ..LyricsUpdate::no_lyrics()
                },
                Err(error) => LyricsUpdate::playing("歌词加载失败", error.to_string()),
                }
            }
        };
        if status == PlaybackStatus::Paused {
            update.hint = PlaybackHint::Paused;
        }
        self.last_status = Some(status);
        if self.last.as_ref() == Some(&update) {
            LyricsAction::Unchanged
        } else {
            self.last = Some(update.clone());
            LyricsAction::Update(update)
        }
    }
}

fn join_cues(cues: &[Cue]) -> String {
    cues.iter().map(Cue::text).collect::<Vec<_>>().join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_music_lyrics::{Encoding, Lyrics};
    use std::cell::Cell;

    fn track() -> &'static Path {
        Path::new("C:\\fixtures\\song.wav")
    }

    fn loaded() -> Result<TrackLyrics, LyricsError> {
        Ok(TrackLyrics::Loaded {
            sidecar: track().with_extension("lrc"),
            lyrics: Lyrics::parse(
                "[offset:+100]\n[00:00.0]开头\n[00:01]第二句\n[00:01]译文\n[00:02]结尾".as_bytes(),
            )
            .unwrap(),
        })
    }

    fn session() -> LyricsSession {
        let mut session = LyricsSession::default();
        session.open(Some(("active", track())));
        session
    }

    fn snapshot(action: LyricsAction) -> LyricsUpdate {
        match action {
            LyricsAction::Update(update) => update,
            _ => panic!("expected a changed lyrics snapshot"),
        }
    }

    #[test]
    fn hidden_loading_and_empty_do_not_load_or_query_the_media_clock() {
        let mut session = session();
        let forbidden_clock = || panic!("unexpected clock read");
        let forbidden_load = |_: &Path| panic!("unexpected LRC read");
        assert!(matches!(
            session.update_with(
                false,
                true,
                PlaybackStatus::Playing,
                forbidden_clock,
                forbidden_load
            ),
            LyricsAction::Unchanged
        ));
        session.open(Some(("active", track())));
        let update = snapshot(session.update_with(
            true,
            true,
            PlaybackStatus::Loading,
            forbidden_clock,
            forbidden_load,
        ));
        assert_eq!(update, LyricsUpdate::loading());
        session.open(None);
        let update = snapshot(session.update_with(
            true,
            true,
            PlaybackStatus::Empty,
            forbidden_clock,
            forbidden_load,
        ));
        assert_eq!(update.current, "请先播放曲目");
    }

    #[test]
    fn reads_once_reuses_cue_ranges_and_supports_backward_seek_and_duplicates() {
        let mut session = session();
        let reads = Cell::new(0);
        let mut tick = |position| {
            session.update_with(
                true,
                true,
                PlaybackStatus::Playing,
                || Some(position),
                |_| {
                    reads.set(reads.get() + 1);
                    loaded()
                },
            )
        };
        let first = snapshot(tick(100));
        assert_eq!(first.current, "开头");
        assert_eq!(first.next, "第二句\r\n译文");
        assert!(matches!(tick(1_099), LyricsAction::Unchanged));
        let second = snapshot(tick(1_100));
        assert_eq!(second.current, "第二句\r\n译文");
        assert_eq!(second.next, "结尾");
        assert!(matches!(tick(1_999), LyricsAction::Unchanged));
        assert_eq!(snapshot(tick(2_100)).current, "结尾");
        let rewind = snapshot(tick(0));
        assert_eq!(rewind.current, "");
        assert_eq!(rewind.next, "开头");
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn pause_samples_once_resumes_at_the_media_clock_and_reopen_keeps_cache() {
        let mut session = session();
        snapshot(session.update_with(
            true,
            true,
            PlaybackStatus::Playing,
            || Some(100),
            |_| loaded(),
        ));
        let paused = snapshot(session.update_with(
            true,
            true,
            PlaybackStatus::Paused,
            || Some(1_100),
            |_| panic!("reread on pause"),
        ));
        assert_eq!(paused.hint, PlaybackHint::Paused);
        assert_eq!(paused.current, "第二句\r\n译文");
        assert!(matches!(
            session.update_with(
                true,
                true,
                PlaybackStatus::Paused,
                || panic!("paused clock query"),
                |_| panic!("paused file read")
            ),
            LyricsAction::Unchanged
        ));
        let resumed = snapshot(session.update_with(
            true,
            true,
            PlaybackStatus::Playing,
            || Some(2_100),
            |_| panic!("reread on resume"),
        ));
        assert_eq!(resumed.hint, PlaybackHint::Playing);
        assert_eq!(resumed.current, "结尾");
        session.dismiss();
        session.open(Some(("active", track())));
        assert_eq!(
            snapshot(session.update_with(
                true,
                true,
                PlaybackStatus::Paused,
                || Some(2_100),
                |_| panic!("reread on toggle")
            )),
            LyricsUpdate::paused("结尾", "")
        );
    }

    #[test]
    fn track_switch_closes_before_loading_next_track_even_when_paused() {
        let mut session = session();
        assert!(session.follows(Some("active")));
        assert!(!session.follows(Some("highlighted")));
        let same = session.follows(Some("next"));
        assert!(matches!(
            session.update_with(
                true,
                same,
                PlaybackStatus::Paused,
                || panic!("read next media position before user open"),
                |_| panic!("read next LRC before user open")
            ),
            LyricsAction::Close
        ));
        assert!(matches!(
            session.update_with(
                true,
                true,
                PlaybackStatus::Playing,
                || panic!("dismissed clock read"),
                |_| panic!("dismissed LRC read")
            ),
            LyricsAction::Unchanged
        ));
    }

    #[test]
    fn missing_invalid_and_untimed_results_are_cached_without_clock_queries() {
        for result in [
            Ok(TrackLyrics::Missing {
                sidecar: track().with_extension("lrc"),
            }),
            Err(LyricsError::InvalidEncoding(Encoding::Utf8)),
            Ok(TrackLyrics::Loaded {
                sidecar: track().with_extension("lrc"),
                lyrics: Lyrics::parse(b"[99:99]invalid").unwrap(),
            }),
        ] {
            let mut session = session();
            let first = snapshot(session.update_with(
                true,
                true,
                PlaybackStatus::Playing,
                || panic!("unnecessary clock query"),
                |_| result,
            ));
            assert!(!first.current.is_empty());
            assert!(matches!(
                session.update_with(
                    true,
                    true,
                    PlaybackStatus::Playing,
                    || panic!("unnecessary clock query"),
                    |_| panic!("reloaded cached error/absence"),
                ),
                LyricsAction::Unchanged
            ));
            let paused = snapshot(session.update_with(
                true,
                true,
                PlaybackStatus::Paused,
                || panic!("unnecessary clock query"),
                |_| panic!("reloaded cached error/absence"),
            ));
            assert_eq!(paused.hint, PlaybackHint::Paused);
            assert_eq!(paused.current, first.current);
            assert_eq!(paused.next, first.next);
        }
    }

    #[test]
    fn changed_identity_invalidates_cache_and_unavailable_position_cannot_show_old_lines() {
        let mut session = session();
        snapshot(session.update_with(
            true,
            true,
            PlaybackStatus::Playing,
            || Some(100),
            |_| loaded(),
        ));
        assert_eq!(
            snapshot(session.update_with(
                true,
                true,
                PlaybackStatus::Playing,
                || None,
                |_| panic!("cached track reread"),
            )),
            LyricsUpdate::loading()
        );
        // A recovered clock must replace the loading hint even in the same cue.
        assert_eq!(
            snapshot(session.update_with(
                true,
                true,
                PlaybackStatus::Playing,
                || Some(200),
                |_| panic!("cached track reread"),
            )),
            LyricsUpdate::playing("开头", "第二句\r\n译文")
        );
        session.open(Some(("other", track())));
        let reads = Cell::new(0);
        let update = snapshot(session.update_with(
            true,
            true,
            PlaybackStatus::Playing,
            || Some(1_100),
            |_| {
                reads.set(1);
                loaded()
            },
        ));
        assert_eq!(reads.get(), 1);
        assert_eq!(update.current, "第二句\r\n译文");
    }
    #[test]
    fn extended_words_seek_and_future_sidecar_error_reach_native_update() {
        let base = std::env::var_os("HARBOR_MEDIA47_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let folder = base.join(format!(
            "media47-lyrics-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let track = folder.join("owned.wav");
        std::fs::write(&track, b"owned").unwrap();
        let doc = harbor_music_lyrics::timed::Document::parse(
            harbor_music_lyrics::timed::Format::Yrc,
            b"[0,200](0,100,0)A(100,100,0)B",
        )
        .unwrap();
        let path = track.with_extension("lyrics-v1.json");
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        let mut session = LyricsSession::default();
        session.open(Some(("owned", &track)));
        let first = snapshot(session.update(true, true, PlaybackStatus::Playing, || Some(50)));
        assert_eq!(first.current, "AB");
        assert!(first.next.contains("♪ A"));
        let second = snapshot(session.update(true, true, PlaybackStatus::Playing, || Some(150)));
        assert!(second.next.contains("♪ B"));
        let back = snapshot(session.update(true, true, PlaybackStatus::Playing, || Some(50)));
        assert!(back.next.contains("♪ A"));
        let future = br#"{"version":2,"format":"yrc","lines":[]}"#;
        std::fs::write(&path, future).unwrap();
        let mut fresh = LyricsSession::default();
        fresh.open(Some(("owned", &track)));
        let failed = snapshot(fresh.update(true, true, PlaybackStatus::Playing, || {
            panic!("future lyrics queried media clock")
        }));
        assert!(failed.next.contains("Version"));
        assert_eq!(std::fs::read(&path).unwrap(), future);
        assert!(folder.starts_with(base));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn cached_online_lyrics_replace_missing_local_sidecar_without_network() {
        let mut session = LyricsSession::with_online_fallback(true);
        let key = TrackKey {
            id: "online-hit".into(),
            path: track().to_path_buf(),
        };
        let online_lrc = Lyrics::parse(b"[00:00.500]LRCLIB line\n[00:02.000]Next online").unwrap();
        session.online_cache.insert(key, Some(online_lrc));
        session.open(Some(("online-hit", track())));
        session.cached = Some(Ok(TrackLyrics::Missing {
            sidecar: track().with_extension("lrc"),
        }));
        assert!(!session.poll_online_fallback());
        let update = snapshot(session.update_with(
            true,
            true,
            PlaybackStatus::Playing,
            || Some(600),
            |_| panic!("should use cached online lyrics"),
        ));
        assert_eq!(update.current, "LRCLIB line");
        assert_eq!(update.next, "Next online");
    }
}
