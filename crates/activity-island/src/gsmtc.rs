//! Opt-in Windows GSMTC observer for external music players (e.g. NetEase, QQ Music,
//! LX Music, Soda Music, Spotify, foobar2000). Browsers, video players, and
//! HarborDock's own local queue are excluded to prevent noise or duplicate display.

use crate::{MusicAction, SeekDrag, SeekRange, View};
use std::{sync::Arc, time::{Duration, Instant}};

mod confirmation;
mod netease;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumArt {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<[u8]>,
    pub accent_rgb: u32,
    pub key: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaOrigin {
    #[default]
    System,
    Caption,
    Audio,
}

#[derive(Default)]
struct ArtworkCache {
    key: String,
    image: Option<Arc<AlbumArt>>,
    retry_at: Option<Instant>,
}

impl ArtworkCache {
    fn load(&mut self, key: String, now: Instant, read: impl FnOnce(String) -> Option<Arc<AlbumArt>>) -> Option<Arc<AlbumArt>> {
        if self.key != key {
            *self = Self { key, ..Self::default() };
        }
        if self.image.is_none() && self.retry_at.is_none_or(|deadline| now >= deadline) {
            self.image = read(self.key.clone());
            self.retry_at = Some(now + Duration::from_secs(3));
        }
        self.image.clone()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MediaTimeline {
    pub seek: Option<SeekRange>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub captured_at: Instant,
    pub netease_id: Option<u64>,
    pub estimated: bool,
    rate: f64,
    reported_at: i64,
    pending: Option<confirmation::Pending>,
}

impl MediaTimeline {
    pub(crate) fn current_position(&self, playing: bool) -> f64 {
        self.position_at(playing, Instant::now())
    }

    fn same_sample(&self, other: &Self, playing: bool) -> bool {
        if self.seek != other.seek || self.rate != other.rate || self.pending != other.pending
            || self.netease_id != other.netease_id || self.estimated != other.estimated
            || (self.duration_secs - other.duration_secs).abs() >= 0.5
        {
            return false;
        }
        let delta = (self.position_secs - other.position_secs).abs();
        if !playing || self.rate <= 0.0 {
            return delta < 0.05;
        }
        let anchor = self.captured_at.max(other.captured_at);
        let same_report = self.reported_at == other.reported_at
            && (self.reported_at != 0 || self.netease_id.is_none() || self.seek.is_some());
        delta < 1.5 && (same_report
            || (self.position_at(true, anchor) - other.position_at(true, anchor)).abs() < 1.5)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ExternalMediaSnapshot {
    pub target: u64,
    pub recording: u64,
    pub origin: MediaOrigin,
    pub source_id: String,
    pub platform: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub artwork: Option<Arc<AlbumArt>>,
    pub timeline: Option<MediaTimeline>,
    pub actions: [Option<MusicAction>; 3],
    preview_blocked: bool,
    skip_window: Option<(isize, u32)>,
}

impl PartialEq for ExternalMediaSnapshot {
    fn eq(&self, other: &Self) -> bool {
        let art_eq = self.artwork.as_ref().map(|a| a.key.as_str())
            == other.artwork.as_ref().map(|a| a.key.as_str());
        let tl_eq = match (self.timeline, other.timeline) {
            (None, None) => true,
            (Some(left), Some(right)) => left.same_sample(&right, self.playing),
            _ => false,
        };
        self.target == other.target
            && self.recording == other.recording
            && self.origin == other.origin
            && self.source_id == other.source_id
            && self.platform == other.platform
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self.playing == other.playing
            && self.actions == other.actions
            && self.preview_blocked == other.preview_blocked
            && self.skip_window == other.skip_window
            && art_eq
            && tl_eq
    }
}

impl Eq for ExternalMediaSnapshot {}

impl ExternalMediaSnapshot {
    fn bind(&mut self, previous: Option<&Self>) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_TARGET: AtomicU64 = AtomicU64::new(1);
        let same_song = previous.filter(|last| {
            last.source_id == self.source_id
                && last.origin == self.origin
                && last.skip_window == self.skip_window
                && last.title == self.title
                && last.artist == self.artist
                && last.album == self.album
        });
        self.target = same_song
            .filter(|last| last.playing == self.playing)
            .map(|last| last.target)
            .unwrap_or_else(|| NEXT_TARGET.fetch_add(1, Ordering::Relaxed));
        self.recording = same_song.map_or(self.target, |last| last.recording);
    }

    pub(crate) fn to_view(&self) -> View {
        let state_label = if self.origin == MediaOrigin::Audio { "音频活动" } else if self.playing { "播放中" } else { "已暂停" };
        let status = format!("{} · {}", self.platform, state_label);
        let mut details = Vec::new();
        match (self.artist.is_empty(), self.album.is_empty()) {
            (false, false) => details.push(format!("{} · {}", self.artist, self.album)),
            (false, true) => details.push(self.artist.clone()),
            (true, false) => details.push(self.album.clone()),
            (true, true) => {}
        }
        details.push(match self.origin {
            MediaOrigin::Audio if self.title.is_empty() => "请在播放器中开启系统媒体控制".into(),
            MediaOrigin::Audio if self.skip_window.is_some() => "窗口曲名 · Shift + 滚轮切歌".into(),
            MediaOrigin::Audio => "窗口曲名 · 在播放器中控制".into(),
            MediaOrigin::Caption => "窗口曲名 · 系统媒体控制".into(),
            MediaOrigin::System if self.title.is_empty() => "等待播放器提供曲名".into(),
            MediaOrigin::System => format!("来源：{}", self.platform),
        });
        View {
            active: true,
            status,
            title: if self.title.is_empty() { self.platform.clone() } else { self.title.clone() },
            details: details.join("\r\n"),
        }
    }
}

const EXCLUDED_SOURCES: &[&str] = &[
    "harbordock",
    "harbordesk",
    "msedge",
    "chrome",
    "firefox",
    "opera",
    "brave",
    "vivaldi",
    "qqbrowser",
    "360se",
    "360chrome",
    "sogou",
    "iexplore",
    "maxthon",
    "thorium",
    "lbbrowser",
    "2345explorer",
    "arc",
    "waterfox",
    "floorp",
    "potplayer",
    "vlc",
    "mpv",
    "mpc-hc",
    "mpc-be",
    "bilibili",
    "douyin",
    "iqiyi",
    "qyplayer",
    "youku",
    "tenvideo",
    "qqlive",
    "mgtv",
    "tudou",
    "youtube",
    "netflix",
    "primevideo",
];

const KNOWN_PLATFORMS: &[(&str, &str)] = &[
    ("cloudmusic", "网易云音乐"),
    ("netease", "网易云音乐"),
    ("qqmusic", "QQ音乐"),
    ("kugou", "酷狗音乐"),
    ("kgmusic", "酷狗音乐"),
    ("kwmusic", "酷我音乐"),
    ("kwbox", "酷我音乐"),
    ("kuwo", "酷我音乐"),
    ("soda", "汽水音乐"),
    ("luna", "汽水音乐"),
    ("lx-music", "洛雪音乐"),
    ("lxmusic", "洛雪音乐"),
    ("spotify", "Spotify"),
    ("applemusic", "Apple Music"),
    ("foobar2000", "foobar2000"),
    ("musicbee", "MusicBee"),
    ("aimp", "AIMP"),
    ("yesplaymusic", "YesPlayMusic"),
    ("bodian", "波点音乐"),
    ("salt", "Salt Player"),
    ("cider", "Cider"),
    ("listen1", "Listen 1"),
    ("youtubemusic", "YouTube Music"),
    ("itunes", "iTunes"),
    ("folia", "Folia"),
    ("izuna", "Folia"),
    ("wmplayer", "媒体播放器"),
    ("zunemusic", "媒体播放器"),
    ("groove", "媒体播放器"),
];

pub fn is_external_music_source(source: &str) -> bool {
    let lower = source.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let program = lower.rsplit(['/', '\\']).next().unwrap_or_default();
    !program.is_empty() && !EXCLUDED_SOURCES.iter().any(|key| program.contains(key))
}

pub fn friendly_platform_name(source: &str) -> &'static str {
    let lower = source.trim().to_ascii_lowercase();
    if netease::source(&lower) { return "网易云音乐"; }
    for &(key, label) in KNOWN_PLATFORMS {
        if lower.contains(key) {
            return label;
        }
    }
    "系统媒体"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerControls {
    pub program: &'static str,
    pub target: u64,
    pub actions: [Option<MusicAction>; 3],
}

pub fn player_program(source: &str) -> Option<&'static str> {
    let lower = source.trim().to_ascii_lowercase();
    if !is_external_music_source(&lower) { return None; }
    let file = lower.rsplit(['/', '\\']).next()?;
    let program = file.strip_suffix(".exe").unwrap_or(file);
    if netease::source(program) { return Some("cloudmusic"); }
    match program {
        "spotifyab.spotifymusic_zpdnekdrzrea0!spotify" => Some("spotify"),
        "microsoft.zunemusic_8wekyb3d8bbwe!microsoft.zunemusic" => Some("microsoft.media.player"),
        "microsoft.media.player" => Some("microsoft.media.player"),
        "lx-music-desktop" => Some("lx-music-desktop"),
        _ => KNOWN_PLATFORMS.iter().find_map(|(key, _)| (*key == program).then_some(*key)),
    }
}

impl ExternalMediaSnapshot {
    pub(crate) fn controls(&self) -> Option<PlayerControls> {
        if self.origin == MediaOrigin::Audio || self.preview_blocked { return None; }
        let program = player_program(&self.source_id)?;
        (self.target != 0 && self.actions.iter().any(Option::is_some)).then_some(PlayerControls {
            program, target: self.target, actions: self.actions,
        })
    }
}

fn suppress_ambiguous(tracks: &mut [ExternalMediaSnapshot], programs: &[&str], complete: bool) {
    for track in tracks {
        let unique = complete && player_program(&track.source_id).is_some_and(|program| {
            programs.iter().filter(|source| **source == program).count() == 1
        });
        track.preview_blocked = !unique;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaSelection {
    pub pinned: bool,
    target: u64,
    actions: [Option<MusicAction>; 3],
    progress: Option<(u64, u64)>,
    estimated: bool,
}

#[derive(Default, Clone)]
struct Roster {
    tracks: Vec<ExternalMediaSnapshot>,
    active: Option<usize>,
    pinned: bool,
    reports: Vec<(usize, netease::Reports)>,
}

impl PartialEq for Roster {
    fn eq(&self, other: &Self) -> bool {
        self.active == other.active && self.pinned == other.pinned && self.tracks == other.tracks
    }
}

impl Roster {
    fn reports_for(&self, index: usize) -> Option<&netease::Reports> {
        self.reports.iter().find(|(slot, _)| *slot == index).map(|(_, history)| history)
    }

    fn bind_track(&self, track: &mut ExternalMediaSnapshot, old: Option<usize>) {
        let previous = old.filter(|index| !self.reports_for(*index).is_some_and(|history| history.different_id(track)))
            .and_then(|index| self.tracks.get(index));
        track.bind(previous);
    }

    fn current(&self) -> Option<&ExternalMediaSnapshot> {
        self.tracks.get(self.active?)
    }

    fn selection(&self) -> Option<MediaSelection> {
        let track = self.current()?;
        Some(MediaSelection {
            pinned: self.pinned,
            target: track.target,
            actions: track.actions,
            progress: track.timeline.map(|clock| (clock.current_position(track.playing) as u64, clock.duration_secs as u64)),
            estimated: track.timeline.is_some_and(|clock| clock.estimated),
        })
    }

    fn refresh<Identity: PartialEq>(
        &self,
        previous: &[Identity],
        sessions: &[Identity],
        mut tracks: Vec<ExternalMediaSnapshot>,
        requested: Option<Option<u64>>,
    ) -> Self {
        let previous_index = match requested {
            Some(Some(target)) => self.tracks.iter().position(|track| track.target == target),
            Some(None) => None,
            None if self.pinned => self.active,
            None => None,
        };
        let mut pinned = previous_index.and_then(|index| {
            let identity = previous.get(index)?;
            let current = sessions.iter().position(|session| session == identity)?;
            if let Some(Some(target)) = requested {
                let mut fresh = tracks[current].clone();
                self.bind_track(&mut fresh, Some(index));
                if fresh.target != target { return None; }
            }
            Some(current)
        });
        if matches!(requested, Some(Some(_))) && pinned.is_none() && self.pinned {
            pinned = self.active.and_then(|old| previous.get(old))
                .and_then(|identity| sessions.iter().position(|session| session == identity));
        }
        if pinned.is_none() && requested.is_none() && self.pinned {
            if let Some(old) = self.current().filter(|track| netease::source(&track.source_id.to_ascii_lowercase())) {
                let mut matches = tracks.iter().enumerate().filter(|(_, track)| {
                    (old.origin == MediaOrigin::Audio) != (track.origin == MediaOrigin::Audio)
                        && netease::source(&track.source_id.to_ascii_lowercase())
                });
                if let (Some((index, _)), None) = (matches.next(), matches.next()) { pinned = Some(index); }
            }
        }
        let active = pinned.or_else(|| tracks.iter().enumerate()
            .min_by_key(|(_, track)| (!track.playing, track.title.is_empty(), track.origin == MediaOrigin::Audio))
            .map(|(index, _)| index));
        let mut reports = Vec::new();
        for (index, track) in tracks.iter_mut().enumerate() {
            let old = previous.iter().position(|session| session == &sessions[index]);
            self.bind_track(track, old.filter(|_| (self.active == old) == (active == Some(index))));
            if netease::source(&track.source_id.to_ascii_lowercase()) {
                let history = old.and_then(|slot| self.reports_for(slot)).cloned().unwrap_or_default();
                if let Some(history) = history.observe(track) {
                    reports.push((index, history));
                }
            }
        }
        Self { tracks, active, pinned: pinned.is_some(), reports }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::channel::Handle;
    use crate::lyrics_sync::LyricsSyncService;
    use std::{
        ptr::null,
        sync::{mpsc, Arc, Mutex},
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };
    use windows::{
        Media::Control::{
            GlobalSystemMediaTransportControlsSession as Session,
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
        },
        Storage::Streams::{DataReader, IRandomAccessStreamReference},
        Win32::{
            Graphics::Imaging::{
                CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
                WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
                WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
            },
            System::{
                Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
                WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
            },
        },
    };
    use windows_future::{AsyncStatus, IAsyncOperation};
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

    const MAX_THUMBNAIL_BYTES: u32 = 4 * 1024 * 1024;
    const ART_SIZE: u32 = 96;

    fn decode_thumbnail_art(
        thumb: &IRandomAccessStreamReference,
        key: String,
    ) -> Option<Arc<AlbumArt>> {
        let stream = bounded(thumb.OpenReadAsync().ok()?, Duration::from_millis(450)).ok()?;
        let size = stream.Size().ok()?;
        if size == 0 || size > u64::from(MAX_THUMBNAIL_BYTES) {
            return None;
        }
        let len = size as u32;
        let reader = DataReader::CreateDataReader(&stream).ok()?;
        let loaded = bounded(reader.LoadAsync(len).ok()?, Duration::from_millis(450)).ok()?;
        if loaded == 0 {
            return None;
        }
        let mut encoded = vec![0u8; loaded as usize];
        reader.ReadBytes(&mut encoded).ok()?;
        decode_encoded_image(&encoded, key)
    }

    fn decode_encoded_image(encoded: &[u8], key: String) -> Option<Arc<AlbumArt>> {
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let wic_stream = factory.CreateStream().ok()?;
            wic_stream.InitializeFromMemory(encoded).ok()?;
            let decoder = factory
                .CreateDecoderFromStream(
                    &wic_stream,
                    std::ptr::null(),
                    WICDecodeMetadataCacheOnLoad,
                )
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&frame, ART_SIZE, ART_SIZE, WICBitmapInterpolationModeFant)
                .ok()?;
            let converter = factory.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            let stride = ART_SIZE * 4;
            let mut bgra = vec![0u8; (stride * ART_SIZE) as usize];
            converter.CopyPixels(std::ptr::null(), stride, &mut bgra).ok()?;
            let accent_rgb = extract_accent_color(&bgra);
            Some(Arc::new(AlbumArt {
                width: ART_SIZE,
                height: ART_SIZE,
                bgra: bgra.into(),
                accent_rgb,
                key,
            }))
        }
    }

    fn extract_accent_color(bgra: &[u8]) -> u32 {
        let mut best_score = 0.0f32;
        let mut best_rgb = 0x34D399u32;
        for px in bgra.chunks_exact(4).step_by(7) {
            let a = px[3] as f32 / 255.0;
            if a < 0.6 {
                continue;
            }
            let b = (px[0] as f32 / a).clamp(0.0, 255.0);
            let g = (px[1] as f32 / a).clamp(0.0, 255.0);
            let r = (px[2] as f32 / a).clamp(0.0, 255.0);
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            if max < 75.0 {
                continue;
            }
            let sat = (max - min) / max.max(1.0);
            let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
            if !(0.22..=0.84).contains(&luma) {
                continue;
            }
            let score = sat * (1.0 - (luma - 0.55).abs());
            if score > best_score {
                best_score = score;
                let rr = (r.round() as u32).min(255);
                let gg = (g.round() as u32).min(255);
                let bb = (b.round() as u32).min(255);
                best_rgb = (rr << 16) | (gg << 8) | bb;
            }
        }
        best_rgb
    }

    fn read_timeline(session: &Session) -> Option<MediaTimeline> {
        let tl = session.GetTimelineProperties().ok()?;
        let end = tl.EndTime().ok()?.Duration;
        let start = tl.StartTime().ok().map(|t| t.Duration).unwrap_or(0);
        let pos = tl.Position().ok()?.Duration;
        let dur_ticks = end.saturating_sub(start);
        if dur_ticks <= 0 {
            return None;
        }
        let pos_ticks = pos.saturating_sub(start).clamp(0, dur_ticks);
        let playback = session.GetPlaybackInfo().ok();
        let rate = playback.as_ref().and_then(|info| info.PlaybackRate().ok()?.Value().ok())
            .filter(|rate| rate.is_finite() && *rate > 0.0).unwrap_or(1.0);
        let seek = playback.and_then(|info| info.Controls().ok())
            .and_then(|controls| controls.IsPlaybackPositionEnabled().ok()).unwrap_or(false)
            .then(|| SeekRange::from_ticks(start, end, tl.MinSeekTime().ok()?.Duration, tl.MaxSeekTime().ok()?.Duration))
            .flatten();
        let reported_at = tl.LastUpdatedTime().map(|time| time.UniversalTime).unwrap_or(0);
        let captured_at = if reported_at > 0 {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
            let ticks = (now.as_nanos() / 100) as i64 + 116_444_736_000_000_000;
            let elapsed = ticks.saturating_sub(reported_at);
            let age = if (0..=dur_ticks).contains(&elapsed) { elapsed as u64 } else { 0 };
            Instant::now().checked_sub(Duration::from_nanos(age.saturating_mul(100))).unwrap_or_else(Instant::now)
        } else { Instant::now() };
        Some(MediaTimeline {
            seek,
            position_secs: pos_ticks as f64 / 10_000_000.0,
            duration_secs: dur_ticks as f64 / 10_000_000.0,
            captured_at,
            netease_id: None,
            estimated: false,
            rate,
            reported_at,
            pending: None,
        })
    }

    enum Command {
        Action(u64, MusicAction, Instant),
        Preview(PlayerControls, MusicAction, Instant),
        Seek(SeekDrag, Instant),
        Select(Option<u64>),
        PauseSampling(bool),
        Stop,
    }

    #[derive(Clone)]
    pub(crate) struct GsmtcCommandSender {
        tx: mpsc::Sender<Command>,
    }

    impl GsmtcCommandSender {
        pub(crate) fn pause_sampling(&self, paused: bool) {
            let _ = self.tx.send(Command::PauseSampling(paused));
        }

        pub(crate) fn select(&self, target: Option<u64>) -> bool {
            self.tx.send(Command::Select(target)).is_ok()
        }

        pub(crate) fn send(&self, target: u64, action: MusicAction) -> bool {
            self.tx.send(Command::Action(target, action, Instant::now())).is_ok()
        }

        pub(crate) fn preview(&self, controls: PlayerControls, action: MusicAction) -> bool {
            self.tx.send(Command::Preview(controls, action, Instant::now())).is_ok()
        }

    }

    pub(crate) struct GsmtcMonitor {
        pub(crate) event: Handle,
        latest: Arc<Mutex<Roster>>,
        lyrics: Arc<Mutex<Option<LyricsSyncService>>>,
        tx: mpsc::Sender<Command>,
        worker: Option<JoinHandle<()>>,
    }

    impl GsmtcMonitor {
        pub(crate) fn start() -> Option<Self> {
            let raw_event = unsafe { CreateEventW(null(), 0, 0, null()) };
            if raw_event == 0 {
                return None;
            }
            let event = Handle(raw_event);
            let latest = Arc::new(Mutex::new(Roster::default()));
            let lyrics = Arc::new(Mutex::new(None));
            let worker_lyrics = lyrics.clone();
            let (tx, rx) = mpsc::channel();
            let shared = latest.clone();
            let event_val = raw_event as usize;
            let worker = thread::Builder::new()
                .name("harbor-island-gsmtc".into())
                .spawn(move || worker_loop(shared, worker_lyrics, event_val, rx))
                .ok()?;
            Some(Self {
                event,
                latest,
                lyrics,
                tx,
                worker: Some(worker),
            })
        }

        pub(crate) fn sender(&self) -> GsmtcCommandSender {
            GsmtcCommandSender {
                tx: self.tx.clone(),
            }
        }

        pub(crate) fn latest(&self) -> Option<ExternalMediaSnapshot> {
            self.latest.lock().unwrap_or_else(|err| err.into_inner()).current().cloned()
        }

        pub(crate) fn selection(&self) -> Option<MediaSelection> {
            self.latest.lock().unwrap_or_else(|err| err.into_inner()).selection()
        }

        pub(crate) fn selected(&self) -> Option<(MediaSelection, ExternalMediaSnapshot)> {
            let roster = self.latest.lock().unwrap_or_else(|err| err.into_inner());
            Some((roster.selection()?, roster.current()?.clone()))
        }

        pub(crate) fn seek(&self, drag: SeekDrag) -> bool {
            let mut roster = self.latest.lock().unwrap_or_else(|err| err.into_inner());
            let sent = Instant::now();
            if !roster.begin_seek(drag, sent) { return false; }
            if self.tx.send(Command::Seek(drag, sent)).is_err() {
                roster.cancel_seek();
                return false;
            }
            drop(roster);
            unsafe { SetEvent(self.event.0); }
            true
        }

        pub(crate) fn players(&self) -> (Vec<ExternalMediaSnapshot>, bool) {
            let roster = self.latest.lock().unwrap_or_else(|err| err.into_inner());
            (roster.tracks.clone(), roster.pinned)
        }

        pub(crate) fn pinned(&self) -> bool {
            self.latest.lock().is_ok_and(|roster| roster.pinned)
        }

        pub(crate) fn lyric_status(&self, target: u64) -> Option<crate::LyricStatus> {
            let roster = self.latest.lock().ok()?;
            let track = roster.current().filter(|track| track.target == target)?;
            if track.title.is_empty() || track.artist.is_empty() { return Some(crate::LyricStatus::MissingTrack); }
            if track.timeline.is_none() { return Some(crate::LyricStatus::MissingClock); }
            self.lyrics.lock().ok()?.get_or_insert_with(LyricsSyncService::start).status(track)
        }
    }

    impl Drop for GsmtcMonitor {
        fn drop(&mut self) {
            if let Ok(mut lyrics) = self.lyrics.lock() { lyrics.take(); }
            let _ = self.tx.send(Command::Stop);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    struct Apartment;
    impl Apartment {
        fn open() -> windows::core::Result<Self> {
            unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
            Ok(Self)
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }

    fn bounded<T: windows::core::RuntimeType>(
        op: IAsyncOperation<T>,
        limit: Duration,
    ) -> windows::core::Result<T> {
        let deadline = Instant::now() + limit;
        while op.Status()? == AsyncStatus::Started {
            if Instant::now() >= deadline {
                let _ = op.Cancel();
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    0x800705B4u32 as i32,
                )));
            }
            thread::sleep(Duration::from_millis(8));
        }
        op.GetResults()
    }

    fn sample(session: &Session, verify: Option<&ExternalMediaSnapshot>) -> Option<(ExternalMediaSnapshot, Option<IRandomAccessStreamReference>)> {
        let source_id = session.SourceAppUserModelId().ok()?.to_string();
        if !is_external_music_source(&source_id) { return None; }
        let info = session.GetPlaybackInfo().ok()?;
        let playing = match info.PlaybackStatus().ok()? {
            PlaybackStatus::Playing => true,
            PlaybackStatus::Paused => false,
            _ => return None,
        };
        let props = session.TryGetMediaPropertiesAsync().ok()
            .and_then(|op| bounded(op, Duration::from_millis(450)).ok());
        let title = props.as_ref().and_then(|data| data.Title().ok()).unwrap_or_default().to_string().trim().to_owned();
        let cloud = netease::source(&source_id.to_ascii_lowercase());
        if title.is_empty() && !cloud { return None; }
        let actions = info.Controls().ok().map(|controls| {
            let toggle = if playing {
                controls.IsPauseEnabled().unwrap_or(false).then_some(MusicAction::Pause)
            } else {
                controls.IsPlayEnabled().unwrap_or(false).then_some(MusicAction::Resume)
            };
            [controls.IsPreviousEnabled().unwrap_or(false).then_some(MusicAction::Previous), toggle,
             controls.IsNextEnabled().unwrap_or(false).then_some(MusicAction::Next)]
        }).unwrap_or_default();
        let mut track = ExternalMediaSnapshot {
            target: 0,
            recording: 0,
            origin: MediaOrigin::System,
            actions,
            preview_blocked: false,
            skip_window: None,
            platform: friendly_platform_name(&source_id).to_owned(),
            source_id,
            title,
            artist: props.as_ref().and_then(|data| data.Artist().ok()).unwrap_or_default().to_string().trim().to_owned(),
            album: props.as_ref().and_then(|data| data.AlbumTitle().ok()).unwrap_or_default().to_string().trim().to_owned(),
            playing,
            artwork: None,
            timeline: read_timeline(session),
        };
        if cloud {
            netease::normalize(&mut track);
            if verify.is_some_and(|previous| previous.origin == MediaOrigin::Caption) && !netease::confirm_caption(&mut track) {
                return None;
            }
        }
        Some((track, props.and_then(|data| data.Thumbnail().ok())))
    }

    fn dispatch_action(session: &Session, action: MusicAction) {
        let op = match action {
            MusicAction::Pause => session.TryPauseAsync(),
            MusicAction::Resume => session.TryPlayAsync(),
            MusicAction::Next => session.TrySkipNextAsync(),
            MusicAction::Previous => session.TrySkipPreviousAsync(),
        };
        if let Ok(op) = op {
            let _ = bounded(op, Duration::from_millis(600));
        }
    }

    fn dispatch_preview(manager: &Manager, session: &Session, track: &ExternalMediaSnapshot, controls: PlayerControls, action: MusicAction, sent: Instant) {
        if sent.elapsed() >= Duration::from_secs(2) || !controls.actions.contains(&Some(action)) { return; }
        let Some((mut live, _)) = sample(session, Some(track)) else { return };
        live.bind(Some(track));
        if live.controls() != Some(controls) { return; }
        let Ok(all) = manager.GetSessions() else { return };
        let Ok(count @ 1..=64) = all.Size() else { return };
        let mut found = false;
        for index in 0..count {
            let Ok(candidate) = all.GetAt(index) else { return };
            let Ok(source) = candidate.SourceAppUserModelId() else { return };
            if source.is_empty() { return; }
            if player_program(&source.to_string()) == Some(controls.program) {
                if found || &candidate != session { return; }
                found = true;
            }
        }
        if found && sent.elapsed() < Duration::from_secs(2) { dispatch_action(session, action); }
    }

    fn dispatch_seek(
        session: &Session,
        track: &mut ExternalMediaSnapshot,
        thumbnail: &mut Option<IRandomAccessStreamReference>,
        drag: SeekDrag,
        sent: Instant,
    ) -> bool {
        if track.target != drag.target || sent.elapsed() >= Duration::from_secs(2) { return false; }
        let Some((mut live, fresh_thumbnail)) = sample(session, Some(track)) else { return false };
        live.bind(Some(track));
        *track = live;
        *thumbnail = fresh_thumbnail;
        let Some(ticks) = drag.position(track.target, track.timeline.and_then(|clock| clock.seek)) else { return false };
        if sent.elapsed() >= Duration::from_secs(2) { return false; }
        let accepted = session.TryChangePlaybackPositionAsync(ticks)
            .and_then(|op| bounded(op, Duration::from_millis(900))).unwrap_or(false);
        if let Some(timeline) = read_timeline(session) {
            track.timeline = Some(timeline);
        }
        accepted
    }

    fn worker_loop(
        shared: Arc<Mutex<Roster>>,
        lyrics: Arc<Mutex<Option<LyricsSyncService>>>,
        event_val: usize,
        rx: mpsc::Receiver<Command>,
    ) {
        let Ok(_apartment) = Apartment::open() else {
            return;
        };
        let mut manager = None;
        let mut retry_manager = Instant::now();
        let mut cloud = netease::Probe::default();
        let mut last = Roster::default();
        let mut previous = Vec::new();
        let mut pending = None;
        let mut requested = None;
        let mut pauses = 0usize;
        let mut art_cache = ArtworkCache::default();
        loop {
            let mut sessions = Vec::new();
            let mut tracks = Vec::new();
            let mut thumbnails = Vec::new();
            let mut programs = Vec::new();
            let mut complete = false;
            if manager.is_none() && Instant::now() >= retry_manager {
                manager = Manager::RequestAsync().and_then(|op| bounded(op, Duration::from_secs(2))).ok();
                retry_manager = Instant::now() + Duration::from_secs(15);
            }
            if let Some(all) = manager.as_ref().and_then(|manager| manager.GetSessions().ok()) {
                let started = Instant::now();
                let count = all.Size().unwrap_or(0);
                let preferred = manager.as_ref().and_then(|manager| manager.GetCurrentSession().ok());
                let mut candidates = Vec::new();
                complete = count <= 64;
                for index in 0..count.min(64) {
                    let Ok(session) = all.GetAt(index) else { complete = false; continue };
                    match session.SourceAppUserModelId() {
                        Ok(id) if !id.is_empty() => programs.extend(player_program(&id.to_string())),
                        _ => complete = false,
                    }
                    candidates.push(session);
                }
                candidates.sort_by_key(|session| preferred.as_ref() != Some(session));
                for session in candidates {
                    if sessions.len() == 8 || started.elapsed() >= Duration::from_millis(900) { complete = false; break; }
                    let Some((track, thumbnail)) = sample(&session, None) else { continue };
                    sessions.push(Some(session));
                    tracks.push(track);
                    thumbnails.push(thumbnail);
                }
            } else {
                manager = None;
            }
            let mut netease_tracks = tracks.iter_mut().filter(|track| netease::source(&track.source_id.to_ascii_lowercase()));
            if let Some(track) = netease_tracks.next() {
                if netease_tracks.next().is_none() { cloud.supplement(track, None); }
                else { cloud.interrupt(); }
            } else if sessions.len() < 8 {
                if let Some(track) = cloud.audio_track() {
                    sessions.push(None);
                    tracks.push(track);
                    thumbnails.push(None);
                }
            } else {
                cloud.interrupt();
            }
            let mut current = last.refresh(&previous, &sessions, tracks, requested.take());
            let action = pending.take();
            let mut receipt = None;
            if let Some(Command::Preview(controls, command, sent)) = action {
                suppress_ambiguous(&mut current.tracks, &programs, complete);
                if let Some(index) = current.tracks.iter().position(|track| track.controls() == Some(controls)) {
                    if let (Some(manager), Some(session)) = (&manager, &sessions[index]) {
                        dispatch_preview(manager, session, &current.tracks[index], controls, command, sent);
                    }
                }
            }
            if let Some(index) = current.active {
                let track = &mut current.tracks[index];
                match (&sessions[index], action) {
                    (Some(session), Some(Command::Seek(drag, sent))) => {
                        let latest = shared.lock().unwrap_or_else(|err| err.into_inner()).pending_since();
                        if latest == Some(sent) {
                            receipt = Some((sent, dispatch_seek(session, track, &mut thumbnails[index], drag, sent)));
                        }
                    }
                    (Some(session), Some(Command::Action(target, action, sent)))
                        if track.target == target && sent.elapsed() < Duration::from_secs(2) => {
                        if let Some((mut live, _)) = sample(session, Some(track)) {
                            live.bind(Some(track));
                            if live.target == target && live.actions.contains(&Some(action)) && sent.elapsed() < Duration::from_secs(2) {
                                dispatch_action(session, action);
                            }
                        }
                    }
                    (None, Some(Command::Action(target, action, sent)))
                        if track.target == target && track.actions.contains(&Some(action)) => {
                        cloud.skip(track, action, sent);
                    }
                    _ => {}
                }
                let key = format!("{:?}", (track.origin, &track.source_id, &track.title, &track.artist, &track.album,
                    track.timeline.and_then(|clock| clock.netease_id)));
                track.artwork = art_cache.load(key, Instant::now(), |key| {
                    decode_thumbnail_art(thumbnails[index].as_ref()?, key)
                });
            } else { art_cache = ArtworkCache::default(); }
            suppress_ambiguous(&mut current.tracks, &programs, complete);
            previous = sessions;
            let mut published = shared.lock().unwrap_or_else(|err| err.into_inner());
            current.reconcile_seek(&published, receipt, Instant::now());
            if current != *published {
                let invalidate = current.current().map(|track| track.recording) != last.current().map(|track| track.recording);
                last = current.clone();
                if invalidate {
                    if let Some(service) = lyrics.lock().unwrap_or_else(|err| err.into_inner()).as_ref() {
                        service.invalidate();
                    }
                }
                *published = current;
                unsafe {
                    SetEvent(event_val as isize);
                }
            } else {
                last = current;
            }
            drop(published);
            loop {
                let received = if pauses == 0 {
                    rx.recv_timeout(Duration::from_secs(1))
                } else {
                    rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                };
                match received {
                    Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Ok(Command::PauseSampling(paused)) => {
                        pauses = if paused { pauses.saturating_add(1) } else { pauses.saturating_sub(1) };
                        if pauses != 0 { continue; }
                    }
                    Ok(command @ (Command::Action(..) | Command::Preview(..) | Command::Seek(..))) => pending = Some(command),
                    Ok(Command::Select(target)) => requested = Some(target),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                break;
            }
        }
    }
}

#[cfg(windows)]
pub(crate) use native::{GsmtcCommandSender, GsmtcMonitor};

#[cfg(test)]
mod tests {
    use super::*;

    fn seek_sample(position_secs: f64, playing: bool) -> ExternalMediaSnapshot {
        ExternalMediaSnapshot {
            target: 0,
            recording: 0,
            origin: MediaOrigin::System,
            source_id: "player".into(),
            platform: "player".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: String::new(),
            playing,
            artwork: None,
            actions: [None; 3], preview_blocked: false, skip_window: None,
            timeline: Some(MediaTimeline {
                seek: SeekRange::from_ticks(0, 1_200_000_000, 0, 1_200_000_000),
                position_secs,
                duration_secs: 120.0,
                captured_at: Instant::now(),
                netease_id: None,
                estimated: false,
                rate: 1.0,
                reported_at: 100,
                pending: None,
            }),
        }
    }

    #[test]
    fn netease_rejects_the_previous_songs_reports_until_a_fresh_clock_arrives() {
        let mut old = seek_sample(91.0, true);
        old.source_id = "CloudMusic.exe".into();
        let first = Roster::default().refresh(&[], &[7], vec![old.clone()], None);
        let old_target = first.current().unwrap().target;
        let mut next = old;
        next.title = "Next".into();
        let mut roster = first.refresh(&[7], &[7], vec![next.clone()], None);
        let target = roster.current().unwrap().target;
        assert_ne!(old_target, target);
        assert!(roster.current().unwrap().timeline.is_none());
        for stamp in [100, 99, 100] {
            next.timeline.as_mut().unwrap().reported_at = stamp;
            roster = roster.refresh(&[7], &[7], vec![next.clone()], None);
            assert_eq!(roster.current().unwrap().target, target);
            assert!(roster.selection().unwrap().progress.is_none());
        }
        let mut fresh = next.clone();
        let clock = fresh.timeline.as_mut().unwrap();
        clock.reported_at = 101;
        clock.position_secs = 2.0;
        let calibrated = roster.refresh(&[7], &[7], vec![fresh], None);
        assert_eq!(calibrated.current().unwrap().timeline.unwrap().position_secs, 2.0);
        assert_eq!(calibrated.current().unwrap().target, target);
        let reordered = calibrated.refresh(&[7], &[8, 7], vec![next.clone(), next.clone()], None);
        assert!(reordered.tracks[0].timeline.is_some());
        assert!(reordered.tracks[1].timeline.is_none());
        next.timeline.as_mut().unwrap().reported_at = 0;
        let window = reordered.refresh(&[8, 7], &[7], vec![next], None);
        assert!(window.current().unwrap().timeline.is_some());
    }

    #[test]
    fn netease_missing_metadata_does_not_hide_a_track_change_or_restart_the_clock() {
        let mut original = seek_sample(47.0, true);
        original.source_id = "CloudMusic.exe".into();
        let first = Roster::default().refresh(&[], &[11], vec![original.clone()], None);
        let mut loading = original.clone();
        loading.timeline = None;
        loading.title.clear();
        loading.artist.clear();
        let gap = first.refresh(&[11], &[11], vec![loading], None);
        let same = gap.refresh(&[11], &[11], vec![original.clone()], None);
        assert!(same.current().unwrap().timeline.is_some());
        original.title = "Other".into();
        let next = gap.refresh(&[11], &[11], vec![original], None);
        assert!(next.current().unwrap().timeline.is_none());
    }

    #[test]
    fn netease_different_known_recordings_invalidate_controls_even_with_identical_tags() {
        let mut track = seek_sample(12., false);
        track.source_id = "CloudMusic.exe".into();
        track.timeline.as_mut().unwrap().netease_id = Some(1);
        let first = Roster::default().refresh(&[], &[7], vec![track.clone()], None);
        let old = first.current().unwrap();
        track.timeline.as_mut().unwrap().netease_id = None;
        let partial = first.refresh(&[7], &[7], vec![track.clone()], None);
        assert_eq!(partial.current().unwrap().recording, old.recording);
        track.timeline.as_mut().unwrap().netease_id = Some(2);
        let changed = first.refresh(&[7], &[7], vec![track], Some(Some(old.target)));
        assert!(!changed.pinned);
        assert_ne!(changed.current().unwrap().recording, old.recording);
        assert_ne!(changed.current().unwrap().target, old.target);
        assert!(changed.current().unwrap().timeline.is_none());
    }

    #[test]
    fn netease_id_change_after_a_missing_id_rejects_old_controls_for_both_clock_sources() {
        for stamp in [0, 100] {
            let mut track = seek_sample(39., true);
            track.source_id = "cloudmusic.exe".into();
            let clock = track.timeline.as_mut().unwrap();
            clock.reported_at = stamp;
            clock.netease_id = Some(1);
            let first = Roster::default().refresh(&[], &[7], vec![track.clone()], None);
            let old = first.current().unwrap();
            track.timeline.as_mut().unwrap().netease_id = None;
            let gap = first.refresh(&[7], &[7], vec![track.clone()], None);
            assert_eq!(gap.current().unwrap().target, old.target);
            track.timeline.as_mut().unwrap().netease_id = Some(2);
            let next = gap.refresh(&[7], &[7], vec![track], Some(Some(old.target)));
            assert!(!next.pinned, "stamp={stamp}");
            assert_ne!(next.current().unwrap().target, old.target);
            assert_ne!(next.current().unwrap().recording, old.recording);
            assert_eq!(next.current().unwrap().timeline.is_some(), stamp == 0);
        }
    }

    #[test]
    fn selection_detects_late_controls_without_a_track_change() {
        let first = Roster::default().refresh(&[], &[7], vec![seek_sample(30., false)], None);
        let mut buttons = first.current().unwrap().clone();
        buttons.actions[2] = Some(MusicAction::Next);
        let ready = first.refresh(&[7], &[7], vec![buttons], None);
        assert_eq!(first.current().unwrap().target, ready.current().unwrap().target);
        assert_ne!(first.selection(), ready.selection());
        let mut background = seek_sample(10., false);
        background.title = "Other player".into();
        let roster = ready.refresh(&[7], &[7, 8], vec![ready.current().unwrap().clone(), background], None);
        assert_eq!(ready.selection(), roster.selection());
        let mut pinned = roster.clone();
        pinned.pinned = true;
        assert_ne!(ready.selection(), pinned.selection());
    }

    #[test]
    fn selection_detects_late_progress_and_rewind() {
        let first = Roster::default().refresh(&[], &[7], vec![seek_sample(120., true)], None);
        let mut missing = first.clone();
        missing.tracks[0].timeline = None;
        assert_ne!(missing.selection(), first.selection());
        let repeated = first.refresh(&[7], &[7], vec![seek_sample(0., true)], None);
        assert_eq!(first.current().unwrap().target, repeated.current().unwrap().target);
        assert_ne!(first.selection(), repeated.selection());
        let mut seeking = repeated.clone();
        let track = seeking.current().unwrap();
        let range = track.timeline.unwrap().seek.unwrap();
        let drag = SeekDrag::begin(track.target, range, 0., 120., 90.).unwrap();
        assert!(seeking.begin_seek(drag, Instant::now()));
        assert_ne!(repeated.selection(), seeking.selection());
    }

    #[test]
    fn a_repeat_rewinds_the_lyric_clock_without_replacing_the_recording() {
        use crate::lyrics_sync::{parse_lrc, SyncedLyrics};
        let first = Roster::default().refresh(&[], &[7], vec![seek_sample(0., true)], None);
        let previous = first.current().unwrap();
        let mut sample = previous.clone();
        let clock = sample.timeline.as_mut().unwrap();
        clock.reported_at += 1_200_000_000;
        clock.captured_at += std::time::Duration::from_secs(120);
        let now = clock.captured_at;
        let mut repeated = first.refresh(&[7], &[7], vec![sample], None);
        repeated.reconcile_seek(&first, None, now);
        let next = repeated.current().unwrap();
        assert_eq!(previous.target, next.target);
        assert_eq!(previous.recording, next.recording);
        let published = if repeated != first { next } else { previous };
        let lyrics = SyncedLyrics {
            lines: parse_lrc("[00:00.00]首句\n[01:58.00]尾句"),
            instrumental: false,
        };
        assert_eq!(lyrics.line_at(published.timeline.unwrap().position_at(true, now)), Some("首句"));
    }

    #[test]
    fn matching_positions_only_reanchor_when_the_player_reports_a_different_clock() {
        let first = seek_sample(12., true);
        let mut next = first.clone();
        next.timeline.as_mut().unwrap().captured_at += std::time::Duration::from_secs(12);
        assert_eq!(first, next);
        next.timeline.as_mut().unwrap().reported_at += 120_000_000;
        assert_ne!(first, next);
        assert_ne!(next, first);
        let mut steady = first.clone();
        let clock = steady.timeline.as_mut().unwrap();
        clock.position_secs += 1.;
        clock.captured_at += std::time::Duration::from_secs(1);
        clock.reported_at += 10_000_000;
        assert_eq!(first, steady);
        let mut paused = first.clone();
        paused.playing = false;
        next.playing = false;
        assert_eq!(paused, next);
    }

    #[test]
    fn late_position_after_seeking_does_not_replace_the_requested_time() {
        let source = seek_sample(12.0, true);
        let mut first = Roster::default().refresh(&[], &[10], vec![source.clone()], None);
        let track = first.current().unwrap();
        let range = track.timeline.unwrap().seek;
        let drag = SeekDrag::begin(track.target, range.unwrap(), 0.0, 120.0, 90.0).unwrap();
        assert_eq!(drag.preview(track.target, range).unwrap().1, "1:30 / 2:00");
        let sent = Instant::now();
        assert!(first.begin_seek(drag, sent));
        let mut report = first.refresh(&[10], &[10], vec![source], None);
        report.reconcile_seek(&first, Some((sent, true)), sent);
        let timeline = report.current().unwrap().timeline.unwrap();
        assert_eq!(timeline.position_at(true, sent), 90.0);
        assert_eq!(timeline.position_at(true, sent + std::time::Duration::from_secs(2)), 92.0);
    }

    #[test]
    fn fresh_matching_timeline_confirms_after_late_metadata_and_rejects_older_clocks() {
        use std::time::Duration;
        let sent = Instant::now();
        let mut first = Roster::default().refresh(&[], &[17], vec![seek_sample(91.0, false)], None);
        let track = first.current().unwrap();
        let range = track.timeline.unwrap().seek.unwrap();
        let drag = SeekDrag::begin(track.target, range, 0.0, 120.0, 16.0).unwrap();
        assert!(first.begin_seek(drag, sent));
        let mut early = first.refresh(&[17], &[17], vec![seek_sample(16.0, false)], None);
        early.reconcile_seek(&first, Some((sent, true)), sent + Duration::from_secs(1));
        assert_eq!(early.pending_since(), Some(sent));
        let mut sample = seek_sample(16.2, false);
        sample.timeline.as_mut().unwrap().reported_at += 1;
        let mut confirmed = early.refresh(&[17], &[17], vec![sample], None);
        confirmed.reconcile_seek(&early, None, sent + Duration::from_secs(2));
        assert_eq!(confirmed.pending_since(), None);
        let mut old = confirmed.refresh(&[17], &[17], vec![seek_sample(91.0, false)], None);
        old.reconcile_seek(&confirmed, None, sent + Duration::from_secs(3));
        assert_eq!(old.current().unwrap().timeline.unwrap().current_position(false), 16.2);
        let mut reset = old.refresh(&[17], &[17], vec![seek_sample(91.0, false)], None);
        reset.reconcile_seek(&old, None, sent + Duration::from_secs(6));
        assert!(reset != old);
        assert_eq!(reset.current().unwrap().timeline.unwrap().current_position(false), 91.0);
    }

    #[test]
    fn latest_request_wins_and_rejection_timeout_track_or_range_change_restore_the_player() {
        use std::time::Duration;
        let start = Instant::now();
        let sent = start + Duration::from_millis(150);
        let sample = seek_sample(9.0, false);
        let mut first = Roster::default().refresh(&[], &[5], vec![sample.clone()], None);
        let target = first.current().unwrap().target;
        let range = sample.timeline.unwrap().seek.unwrap();
        let drag = |point| SeekDrag::begin(target, range, 0.0, 120.0, point).unwrap();
        assert!(first.begin_seek(drag(25.0), start));
        assert!(first.begin_seek(drag(70.0), sent));
        let mut late = first.refresh(&[5], &[5], vec![sample.clone()], None);
        late.reconcile_seek(&first, Some((start, false)), sent);
        assert_eq!(late.pending_since(), Some(sent));
        let clock = late.current().unwrap().timeline.unwrap();
        assert_eq!(clock.position_at(false, sent + Duration::from_secs(3)), 70.0);
        assert_eq!(clock.position_at(false, sent + Duration::from_secs(4)), 9.0);
        for scenario in ["rejected", "timeout", "track", "window", "read-only"] {
            let mut live = sample.clone();
            let mut identity = 5;
            let mut now = sent + Duration::from_secs(1);
            match scenario {
                "timeout" => now += Duration::from_secs(4),
                "track" => live.title = "Next".into(),
                "window" => identity = 6,
                "read-only" => live.timeline.as_mut().unwrap().seek = None,
                _ => {}
            }
            let mut current = late.refresh(&[5], &[identity], vec![live], None);
            current.reconcile_seek(&late, Some((sent, scenario != "rejected")), now);
            assert_eq!(current.pending_since(), None, "{scenario}");
            assert_eq!(current.current().unwrap().timeline.unwrap().position_at(false, now), 9.0, "{scenario}");
        }
    }

    #[test]
    fn normal_playback_crossing_the_goal_is_not_a_confirmed_seek() {
        let sent = Instant::now();
        let mut sample = seek_sample(12.0, true);
        let timeline = sample.timeline.as_mut().unwrap();
        timeline.captured_at = sent;
        timeline.rate = 1.5;
        let range = timeline.seek.unwrap();
        let mut first = Roster::default().refresh(&[], &[9], vec![sample.clone()], None);
        let drag = SeekDrag::begin(first.current().unwrap().target, range, 0.0, 120.0, 13.5).unwrap();
        assert!(first.begin_seek(drag, sent));
        let clock = sample.timeline.as_mut().unwrap();
        clock.position_secs = 13.5;
        clock.reported_at += 1;
        let mut later = first.refresh(&[9], &[9], vec![sample], None);
        let now = sent + std::time::Duration::from_secs(1);
        later.reconcile_seek(&first, Some((sent, true)), now);
        assert_eq!(later.pending_since(), Some(sent));
        assert_eq!(later.current().unwrap().timeline.unwrap().position_at(true, now), 15.0);
    }

    #[test]
    fn late_art_retries_without_redecoding_or_showing_the_previous_cover() {
        let start = Instant::now();
        let mut cache = ArtworkCache::default();
        assert!(cache.load("song".into(), start, |_| None).is_none());
        assert!(cache.load("song".into(), start + Duration::from_secs(1), |_| panic!()).is_none());
        let later = start + Duration::from_secs(3);
        let first = cache.load("song".into(), later, |key| Some(Arc::new(AlbumArt {
            width: 1, height: 1, bgra: Arc::from([10, 20, 30, 255]), accent_rgb: 0x1E140A, key,
        }))).unwrap();
        let again = cache.load("song".into(), later + Duration::from_secs(10), |_| panic!()).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        assert!(cache.load("next".into(), later, |_| None).is_none());
    }

    #[test]
    fn paused_local_queue_yields_to_external_playback_but_never_overrides_a_pin() {
        assert!(!crate::prefer_local(Some(false), Some(true), false));
        assert!(!crate::prefer_local(Some(true), Some(false), true));
        assert!(crate::prefer_local(Some(true), Some(true), false));
        assert!(crate::prefer_local(Some(false), None, true));
        assert!(!crate::prefer_local(None, Some(false), false));
    }

    #[test]
    fn pinned_audio_upgrades_to_one_real_session_but_never_transfers_control_tickets() {
        let mut track = seek_sample(14.0, true);
        track.source_id = "cloudmusic.exe".into();
        track.actions[1] = Some(MusicAction::Pause);
        let mut audio = track.clone();
        audio.origin = MediaOrigin::Audio;
        let mut pinned = Roster::default().refresh(&[], &[None::<u32>], vec![audio.clone()], None);
        pinned.pinned = true;
        let old = pinned.current().unwrap();
        assert!(old.controls().is_none());
        let other = seek_sample(8.0, true);
        let current = pinned.refresh(&[None], &[Some(1), Some(2)], vec![other.clone(), track.clone()], None);
        assert!(current.pinned && current.active == Some(1));
        let live = current.current().unwrap().controls().unwrap();
        assert_ne!(live.target, old.target);
        let back = current.refresh(&[Some(1), Some(2)], &[Some(1), None], vec![other, audio], None);
        assert!(back.pinned && back.current().unwrap().controls().is_none());
        let ambiguous = pinned.refresh(&[None], &[Some(1), Some(2)], vec![track.clone(), track], None);
        assert!(!ambiguous.pinned);
    }

    #[test]
    fn netease_variants_resolve_to_one_player_without_accepting_browser_tabs() {
        for source in ["163Music", "music.163", "NetEase", "NetEase.CloudMusic_123!CloudMusic", r"D:\Search\CloudMusic.exe"] {
            assert!(is_external_music_source(source), "{source}");
            assert_eq!(friendly_platform_name(source), "网易云音乐", "{source}");
            assert_eq!(player_program(source), Some("cloudmusic"), "{source}");
        }
        for source in ["bilibili.exe", "msedge.cloudmusic", "chrome.music.163", "cloudmusic.exe.helper"] {
            assert_eq!(player_program(source), None);
        }
    }

    #[test]
    fn automatic_follow_prefers_a_titled_player_over_empty_and_loading_sessions() {
        let mut empty = seek_sample(0.0, true);
        empty.title.clear();
        let named = seek_sample(24.0, true);
        let result = Roster::default().refresh(&[], &[1, 2], vec![empty, named], None);
        assert_eq!(result.current().unwrap().title, "Song");
    }

    #[test]
    fn excludes_browsers_videos_and_harbordock_but_keeps_music_players() {
        assert!(is_external_music_source("cloudmusic.exe"));
        assert!(is_external_music_source("QQMusic.exe"));
        assert!(is_external_music_source("lx-music-desktop.exe"));
        assert!(is_external_music_source("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(is_external_music_source("foobar2000.exe"));

        assert!(!is_external_music_source("HarborDock.exe"));
        assert!(!is_external_music_source("HarborDesk.Music.v1"));
        assert!(!is_external_music_source("msedge.exe"));
        assert!(!is_external_music_source("chrome.exe"));
        assert!(!is_external_music_source("PotPlayerMini64.exe"));
        assert!(!is_external_music_source("bilibili.exe"));
        assert!(!is_external_music_source(""));
    }

    #[test]
    fn maps_friendly_platform_names_and_builds_island_view() {
        assert_eq!(friendly_platform_name("cloudmusic.exe"), "网易云音乐");
        assert_eq!(friendly_platform_name("lx-music-desktop.exe"), "洛雪音乐");
        assert_eq!(friendly_platform_name("QQMusic.exe"), "QQ音乐");
        assert_eq!(friendly_platform_name("Spotify.exe"), "Spotify");
        assert_eq!(friendly_platform_name("unknown-player"), "系统媒体");

        let snap = ExternalMediaSnapshot {
            origin: MediaOrigin::System,
            actions: [None; 3], preview_blocked: false, skip_window: None,
            target: 0,
            recording: 0,
            source_id: "cloudmusic.exe".into(),
            platform: "网易云音乐".into(),
            title: "晴天".into(),
            artist: "周杰伦".into(),
            album: "叶惠美".into(),
            playing: true,
            artwork: None,
            timeline: None,
        };
        let view = snap.to_view();
        assert!(view.active);
        assert_eq!(view.status, "网易云音乐 · 播放中");
        assert_eq!(view.title, "晴天");
        assert!(view.details.contains("周杰伦 · 叶惠美"));
    }

    #[test]
    fn preview_controls_require_a_unique_complete_source_and_supported_commands() {
        assert_eq!(player_program("msedge.exe"), None);
        assert_eq!(player_program("qqmusic.exe.helper"), None);
        assert_eq!(player_program("browser-spotify.exe"), None);
        assert_eq!(player_program("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), player_program("Spotify.exe"));
        let original = ExternalMediaSnapshot {
            origin: MediaOrigin::System,
            target: 93, recording: 93, source_id: "CloudMusic.exe".into(), platform: "网易云音乐".into(),
            title: "一首歌".into(), artist: "歌手".into(), album: String::new(), playing: true,
            artwork: None, timeline: None, actions: [None, Some(MusicAction::Pause), None],
            preview_blocked: false, skip_window: None,
        };
        let mut single = vec![original.clone()];
        suppress_ambiguous(&mut single, &["cloudmusic", "spotify"], true);
        let controls = single[0].controls().unwrap();
        assert_eq!(controls.target, 93);
        assert_eq!(controls.actions, [None, Some(MusicAction::Pause), None]);
        for (programs, complete) in [(vec!["cloudmusic", "cloudmusic"], true), (vec!["cloudmusic"], false), (vec!["spotify"], true)] {
            let mut sample = vec![original.clone()];
            suppress_ambiguous(&mut sample, &programs, complete);
            assert_eq!(sample[0].actions, original.actions);
            assert!(sample[0].controls().is_none());
        }
        let mut replacement = original.clone();
        replacement.title = "下一首".into();
        replacement.bind(Some(&original));
        assert_ne!(replacement.controls(), Some(controls));
    }

    #[test]
    fn pinned_player_survives_reordering_but_old_commands_never_follow() {
        let song = |name: &str, playing| ExternalMediaSnapshot {
            origin: MediaOrigin::System,
            actions: [None; 3], preview_blocked: false, skip_window: None,
            target: 0, recording: 0, source_id: "same-player".into(), platform: "player".into(), title: name.into(),
            artist: "Artist".into(), album: "Album".into(), playing, artwork: None, timeline: None,
        };
        let players = vec![song("One", true), song("Two", false)];
        let first = Roster::default().refresh(&[], &[10, 20], players.clone(), None);
        let original = first.current().unwrap().target;
        let choice = first.tracks[1].target;
        let selected = first.refresh(&[10, 20], &[10, 20], players.clone(), Some(Some(choice)));
        assert_eq!(selected.current().unwrap().title, "Two");
        assert!(selected.pinned);
        assert_ne!(selected.current().unwrap().target, original);
        let next = selected.refresh(&[10, 20], &[20, 10], vec![song("Three", true), song("One", true)], None);
        assert_eq!(next.current().unwrap().title, "Three");
        assert_ne!(next.current().unwrap().target, selected.current().unwrap().target);
        let rejected = next.refresh(&[20, 10], &[10, 20], players.clone(), Some(Some(original)));
        assert_eq!(rejected.current().unwrap().title, "Two");
        let automatic = rejected.refresh(&[10, 20], &[10, 20], players, Some(None));
        assert!(!automatic.pinned);
        assert_ne!(automatic.current().unwrap().target, original);
        let gone = next.refresh(&[20, 10], &[10], vec![song("One", true)], None);
        assert!(!gone.pinned);
        assert_eq!(gone.current().unwrap().title, "One");
    }

    #[test]
    fn shared_lyric_request_survives_pause_but_cannot_follow_a_new_session() {
        use crate::lyrics_sync::{parse_lrc, LyricsSyncService, SyncedLyrics};
        use crate::LyricStatus;
        let (lyrics, respond) = LyricsSyncService::buffered();
        let playing = Roster::default().refresh(&[], &[7], vec![seek_sample(20., true)], None);
        let paused = playing.refresh(&[7], &[7], vec![seek_sample(20., false)], None);
        let resumed = paused.refresh(&[7], &[7], vec![seek_sample(20., true)], None);
        assert_ne!(playing.current().unwrap().target, paused.current().unwrap().target);
        assert_eq!(playing.current().unwrap().recording, resumed.current().unwrap().recording);
        for roster in [&playing, &paused, &resumed] {
            for _ in 0..3 {
                assert_eq!(lyrics.status(roster.current().unwrap()), Some(LyricStatus::Loading));
            }
        }
        let response = SyncedLyrics { instrumental: false, lines: parse_lrc("[00:05]同一句") };
        assert_eq!(respond(response), Some(true));
        assert_eq!(respond(SyncedLyrics::default()), None);
        assert_eq!(lyrics.status(resumed.current().unwrap()), Some(LyricStatus::Synced(Some("同一句".into()))));

        let (lyrics, respond) = LyricsSyncService::buffered();
        let switched = resumed.refresh(&[7], &[11], vec![seek_sample(20., true)], None);
        assert_ne!(resumed.current().unwrap().recording, switched.current().unwrap().recording);
        for roster in [&resumed, &switched] {
            assert_eq!(lyrics.status(roster.current().unwrap()), Some(LyricStatus::Loading));
        }
        assert_eq!(respond(SyncedLyrics::default()), Some(false));
        assert_eq!(respond(SyncedLyrics::default()), Some(true));
    }

    #[test]
    fn control_ticket_tracks_the_session_track_and_play_state_not_progress() {
        let mut original = ExternalMediaSnapshot {
            origin: MediaOrigin::System,
            actions: [None; 3], preview_blocked: false, skip_window: None,
            target: 0,
            recording: 0,
            source_id: "player".into(),
            platform: "player".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: String::new(),
            playing: true,
            artwork: None,
            timeline: None,
        };
        original.bind(None);
        let mut current = original.clone();
        current.timeline = Some(MediaTimeline {
            seek: None,
            position_secs: 33.0,
            duration_secs: 184.0,
            captured_at: Instant::now(),
            netease_id: None,
            estimated: false,
            rate: 1.0,
            reported_at: 0,
            pending: None,
        });
        current.bind(Some(&original));
        assert_eq!(current.target, original.target);
        current.bind(None);
        assert_ne!(current.target, original.target);
        for mut changed in [
            ExternalMediaSnapshot { source_id: "second".into(), ..original.clone() },
            ExternalMediaSnapshot { title: "Song 2".into(), ..original.clone() },
            ExternalMediaSnapshot { artist: "Another".into(), ..original.clone() },
            ExternalMediaSnapshot { playing: false, ..original.clone() },
        ] {
            changed.bind(Some(&original));
            assert_ne!(changed.target, original.target);
        }
    }
}
