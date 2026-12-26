//! Opt-in Windows GSMTC observer for external music players (e.g. NetEase, QQ Music,
//! LX Music, Soda Music, Spotify, foobar2000). Browsers, video players, and
//! HarborDock's own local queue are excluded to prevent noise or duplicate display.

use crate::{MusicAction, View};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Debug)]
pub(crate) struct AlbumArt {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<[u8]>,
    pub accent_rgb: u32,
    pub key: String,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MediaTimeline {
    pub position_secs: f64,
    pub duration_secs: f64,
    pub captured_at: Instant,
}

impl MediaTimeline {
    pub(crate) fn current_position(&self, playing: bool) -> f64 {
        let elapsed = if playing {
            self.captured_at.elapsed().as_secs_f64()
        } else {
            0.0
        };
        (self.position_secs + elapsed).clamp(0.0, self.duration_secs.max(0.0))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ExternalMediaSnapshot {
    pub target: u64,
    pub source_id: String,
    pub platform: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub artwork: Option<Arc<AlbumArt>>,
    pub timeline: Option<MediaTimeline>,
}

impl PartialEq for ExternalMediaSnapshot {
    fn eq(&self, other: &Self) -> bool {
        let art_eq = self.artwork.as_ref().map(|a| a.key.as_str())
            == other.artwork.as_ref().map(|a| a.key.as_str());
        let tl_eq = match (self.timeline, other.timeline) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                (a.duration_secs - b.duration_secs).abs() < 0.5
                    && (a.position_secs - b.position_secs).abs() < 1.5
            }
            _ => false,
        };
        self.target == other.target
            && self.source_id == other.source_id
            && self.platform == other.platform
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self.playing == other.playing
            && art_eq
            && tl_eq
    }
}

impl Eq for ExternalMediaSnapshot {}

impl ExternalMediaSnapshot {
    fn bind(&mut self, previous: Option<&Self>) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_TARGET: AtomicU64 = AtomicU64::new(1);
        self.target = previous
            .filter(|last| {
                last.source_id == self.source_id
                    && last.title == self.title
                    && last.artist == self.artist
                    && last.album == self.album
                    && last.playing == self.playing
            })
            .map(|last| last.target)
            .unwrap_or_else(|| NEXT_TARGET.fetch_add(1, Ordering::Relaxed));
    }

    pub(crate) fn to_view(&self) -> View {
        let state_label = if self.playing { "播放中" } else { "已暂停" };
        let status = format!("{} · {}", self.platform, state_label);
        let mut details = Vec::new();
        match (self.artist.is_empty(), self.album.is_empty()) {
            (false, false) => details.push(format!("{} · {}", self.artist, self.album)),
            (false, true) => details.push(self.artist.clone()),
            (true, false) => details.push(self.album.clone()),
            (true, true) => {}
        }
        details.push(format!("来源：{}", self.platform));
        View {
            active: true,
            status,
            title: self.title.clone(),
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
    !EXCLUDED_SOURCES.iter().any(|key| lower.contains(key))
}

pub fn friendly_platform_name(source: &str) -> &'static str {
    let lower = source.trim().to_ascii_lowercase();
    for &(key, label) in KNOWN_PLATFORMS {
        if lower.contains(key) {
            return label;
        }
    }
    "系统媒体"
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::channel::Handle;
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
        Some(MediaTimeline {
            position_secs: pos_ticks as f64 / 10_000_000.0,
            duration_secs: dur_ticks as f64 / 10_000_000.0,
            captured_at: Instant::now(),
        })
    }

    enum Command {
        Action(u64, MusicAction),
        Stop,
    }

    #[derive(Clone)]
    pub(crate) struct GsmtcCommandSender {
        tx: mpsc::Sender<Command>,
    }

    impl GsmtcCommandSender {
        pub(crate) fn send(&self, target: u64, action: MusicAction) -> bool {
            self.tx.send(Command::Action(target, action)).is_ok()
        }
    }

    pub(crate) struct GsmtcMonitor {
        pub(crate) event: Handle,
        latest: Arc<Mutex<Option<ExternalMediaSnapshot>>>,
        tx: mpsc::Sender<Command>,
        worker: Option<JoinHandle<()>>,
    }

    impl GsmtcMonitor {
        pub(crate) fn start() -> Option<Self> {
            let raw_event = unsafe { CreateEventW(null(), 0, 0, null()) };
            if raw_event == 0 {
                return None;
            }
            let latest = Arc::new(Mutex::new(None));
            let (tx, rx) = mpsc::channel();
            let shared = latest.clone();
            let event_val = raw_event as usize;
            let worker = thread::Builder::new()
                .name("harbor-island-gsmtc".into())
                .spawn(move || worker_loop(shared, event_val, rx))
                .ok()?;
            Some(Self {
                event: Handle(raw_event),
                latest,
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
            self.latest
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        }
    }

    impl Drop for GsmtcMonitor {
        fn drop(&mut self) {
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

    fn pick_session(
        manager: &Manager,
        art_cache: &mut Option<(String, Option<Arc<AlbumArt>>)>,
    ) -> Option<(Session, ExternalMediaSnapshot)> {
        let sessions = manager.GetSessions().ok()?;
        let count = sessions.Size().ok()?.min(64);
        let mut paused_fallback: Option<(Session, ExternalMediaSnapshot)> = None;
        for index in 0..count {
            let Ok(session) = sessions.GetAt(index) else {
                continue;
            };
            let Ok(raw_source) = session.SourceAppUserModelId() else {
                continue;
            };
            let source_id = raw_source.to_string();
            if !is_external_music_source(&source_id) {
                continue;
            }
            let Ok(info) = session.GetPlaybackInfo() else {
                continue;
            };
            let Ok(status) = info.PlaybackStatus() else {
                continue;
            };
            let playing = if status == PlaybackStatus::Playing {
                true
            } else if status == PlaybackStatus::Paused {
                false
            } else {
                continue;
            };
            let Ok(props_op) = session.TryGetMediaPropertiesAsync() else {
                continue;
            };
            let Ok(props) = bounded(props_op, Duration::from_millis(450)) else {
                continue;
            };
            let title = props
                .Title()
                .map(|s| s.to_string().trim().to_owned())
                .unwrap_or_default();
            if title.is_empty() {
                continue;
            }
            let artist = props
                .Artist()
                .map(|s| s.to_string().trim().to_owned())
                .unwrap_or_default();
            let album = props
                .AlbumTitle()
                .map(|s| s.to_string().trim().to_owned())
                .unwrap_or_default();
            let art_key = format!("{source_id}|{title}|{artist}|{album}");
            let artwork = if art_cache
                .as_ref()
                .is_some_and(|(cached_key, _)| cached_key == &art_key)
            {
                art_cache.as_ref().and_then(|(_, art)| art.clone())
            } else {
                let decoded = props
                    .Thumbnail()
                    .ok()
                    .and_then(|thumb| decode_thumbnail_art(&thumb, art_key.clone()));
                *art_cache = Some((art_key, decoded.clone()));
                decoded
            };
            let timeline = read_timeline(&session);
            let snap = ExternalMediaSnapshot {
                target: 0,
                platform: friendly_platform_name(&source_id).to_owned(),
                source_id,
                title,
                artist,
                album,
                playing,
                artwork,
                timeline,
            };
            if playing {
                return Some((session, snap));
            }
            if paused_fallback.is_none() {
                paused_fallback = Some((session, snap));
            }
        }
        paused_fallback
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

    fn worker_loop(
        shared: Arc<Mutex<Option<ExternalMediaSnapshot>>>,
        event_val: usize,
        rx: mpsc::Receiver<Command>,
    ) {
        let Ok(_apartment) = Apartment::open() else {
            return;
        };
        let Ok(manager) = Manager::RequestAsync()
            .and_then(|op| bounded(op, Duration::from_secs(2)))
        else {
            return;
        };
        let mut last: Option<ExternalMediaSnapshot> = None;
        let mut last_session = None;
        let mut pending = None;
        let mut art_cache: Option<(String, Option<Arc<AlbumArt>>)> = None;
        loop {
            let current = pick_session(&manager, &mut art_cache).map(|(session, mut snap)| {
                snap.bind(last.as_ref().filter(|_| last_session.as_ref() == Some(&session)));
                if let Some((target, action)) = pending.take() {
                    if snap.target == target {
                        dispatch_action(&session, action);
                    }
                }
                last_session = Some(session);
                snap
            });
            if current.is_none() {
                last_session = None;
            }
            if current != last {
                last = current.clone();
                *shared.lock().unwrap_or_else(|e| e.into_inner()) = current;
                unsafe {
                    SetEvent(event_val as isize);
                }
            }
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(Command::Action(target, action)) => pending = Some((target, action)),
                Err(mpsc::RecvTimeoutError::Timeout) => pending = None,
            }
        }
    }
}

#[cfg(windows)]
pub(crate) use native::{GsmtcCommandSender, GsmtcMonitor};

#[cfg(test)]
mod tests {
    use super::*;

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
            target: 0,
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
    fn control_ticket_tracks_the_session_track_and_play_state_not_progress() {
        let mut original = ExternalMediaSnapshot {
            target: 0,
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
            position_secs: 33.0,
            duration_secs: 184.0,
            captured_at: Instant::now(),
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
