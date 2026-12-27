//! Opt-in Windows GSMTC observer for external music players (e.g. NetEase, QQ Music,
//! LX Music, Soda Music, Spotify, foobar2000). Browsers, video players, and
//! HarborDock's own local queue are excluded to prevent noise or duplicate display.

use crate::{MusicAction, SeekDrag, SeekRange, View};
use std::{sync::Arc, time::Instant};

mod confirmation;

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
    pub seek: Option<SeekRange>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub captured_at: Instant,
    rate: f64,
    reported_at: i64,
    pending: Option<confirmation::Pending>,
}

impl MediaTimeline {
    pub(crate) fn current_position(&self, playing: bool) -> f64 {
        self.position_at(playing, Instant::now())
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
    preview_actions: [Option<MusicAction>; 3],
}

impl PartialEq for ExternalMediaSnapshot {
    fn eq(&self, other: &Self) -> bool {
        let art_eq = self.artwork.as_ref().map(|a| a.key.as_str())
            == other.artwork.as_ref().map(|a| a.key.as_str());
        let tl_eq = match (self.timeline, other.timeline) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a.seek == b.seek && a.rate == b.rate && a.pending == b.pending
                    && (a.duration_secs - b.duration_secs).abs() < 0.5
                    && (a.position_secs - b.position_secs).abs() < if self.playing { 1.5 } else { 0.05 }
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
            && self.preview_actions == other.preview_actions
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
        let program = player_program(&self.source_id)?;
        (self.target != 0 && self.preview_actions.iter().any(Option::is_some)).then_some(PlayerControls {
            program, target: self.target, actions: self.preview_actions,
        })
    }
}

fn suppress_ambiguous(tracks: &mut [ExternalMediaSnapshot], programs: &[&str], complete: bool) {
    for track in tracks {
        let unique = complete && player_program(&track.source_id).is_some_and(|program| {
            programs.iter().filter(|source| **source == program).count() == 1
        });
        if !unique { track.preview_actions = [None; 3]; }
    }
}

#[derive(Default, Clone, PartialEq)]
struct Roster {
    tracks: Vec<ExternalMediaSnapshot>,
    active: Option<usize>,
    pinned: bool,
}

impl Roster {
    fn current(&self) -> Option<&ExternalMediaSnapshot> {
        self.tracks.get(self.active?)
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
                fresh.bind(self.tracks.get(index));
                if fresh.target != target { return None; }
            }
            Some(current)
        });
        if matches!(requested, Some(Some(_))) && pinned.is_none() && self.pinned {
            pinned = self.active.and_then(|old| previous.get(old))
                .and_then(|identity| sessions.iter().position(|session| session == identity));
        }
        let active = pinned.or_else(|| tracks.iter().position(|track| track.playing))
            .or_else(|| (!tracks.is_empty()).then_some(0));
        for (index, track) in tracks.iter_mut().enumerate() {
            let prior = previous.iter().position(|session| session == &sessions[index])
                .filter(|old| (self.active == Some(*old)) == (active == Some(index)))
                .and_then(|old| self.tracks.get(old));
            track.bind(prior);
        }
        Self { tracks, active, pinned: pinned.is_some() }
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
        Some(MediaTimeline {
            seek,
            position_secs: pos_ticks as f64 / 10_000_000.0,
            duration_secs: dur_ticks as f64 / 10_000_000.0,
            captured_at: Instant::now(),
            rate,
            reported_at: tl.LastUpdatedTime().map(|time| time.UniversalTime).unwrap_or(0),
            pending: None,
        })
    }

    enum Command {
        Action(u64, MusicAction),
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
            self.tx.send(Command::Action(target, action)).is_ok()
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

        pub(crate) fn lyric(&self, target: u64) -> Option<String> {
            let roster = self.latest.lock().ok()?;
            let track = roster.current().filter(|track| track.target == target && track.timeline.is_some())?;
            self.lyrics.lock().ok()?.get_or_insert_with(LyricsSyncService::start).current_lyric(track)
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

    fn sample(session: &Session) -> Option<(ExternalMediaSnapshot, Option<IRandomAccessStreamReference>)> {
        let source_id = session.SourceAppUserModelId().ok()?.to_string();
        if !is_external_music_source(&source_id) { return None; }
        let info = session.GetPlaybackInfo().ok()?;
        let playing = match info.PlaybackStatus().ok()? {
            PlaybackStatus::Playing => true,
            PlaybackStatus::Paused => false,
            _ => return None,
        };
        let props = bounded(session.TryGetMediaPropertiesAsync().ok()?, Duration::from_millis(450)).ok()?;
        let title = props.Title().ok()?.to_string().trim().to_owned();
        if title.is_empty() { return None; }
        let preview_actions = player_program(&source_id).and_then(|_| info.Controls().ok()).map(|controls| {
            let toggle = if playing {
                controls.IsPauseEnabled().unwrap_or(false).then_some(MusicAction::Pause)
            } else {
                controls.IsPlayEnabled().unwrap_or(false).then_some(MusicAction::Resume)
            };
            [controls.IsPreviousEnabled().unwrap_or(false).then_some(MusicAction::Previous), toggle,
             controls.IsNextEnabled().unwrap_or(false).then_some(MusicAction::Next)]
        }).unwrap_or_default();
        Some((ExternalMediaSnapshot {
            target: 0,
            preview_actions,
            platform: friendly_platform_name(&source_id).to_owned(),
            source_id,
            title,
            artist: props.Artist().unwrap_or_default().to_string().trim().to_owned(),
            album: props.AlbumTitle().unwrap_or_default().to_string().trim().to_owned(),
            playing,
            artwork: None,
            timeline: read_timeline(session),
        }, props.Thumbnail().ok()))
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
        let Some((mut live, _)) = sample(session) else { return };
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
        let Some((mut live, fresh_thumbnail)) = sample(session) else { return false };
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
        let Ok(manager) = Manager::RequestAsync()
            .and_then(|op| bounded(op, Duration::from_secs(2)))
        else {
            return;
        };
        let mut last = Roster::default();
        let mut previous = Vec::new();
        let mut pending = None;
        let mut requested = None;
        let mut pauses = 0usize;
        let mut art_cache: Option<(String, Option<Arc<AlbumArt>>)> = None;
        loop {
            let mut sessions = Vec::new();
            let mut tracks = Vec::new();
            let mut thumbnails = Vec::new();
            let mut programs = Vec::new();
            let mut complete = false;
            if let Ok(all) = manager.GetSessions() {
                let started = Instant::now();
                let count = all.Size().unwrap_or(0);
                complete = count <= 64;
                for index in 0..count.min(64) {
                    if sessions.len() == 8 || started.elapsed() >= Duration::from_millis(900) { complete = false; break; }
                    let Ok(session) = all.GetAt(index) else { complete = false; continue };
                    match session.SourceAppUserModelId() {
                        Ok(id) if !id.is_empty() => programs.extend(player_program(&id.to_string())),
                        _ => complete = false,
                    }
                    let Some((track, thumbnail)) = sample(&session) else { continue };
                    sessions.push(session);
                    tracks.push(track);
                    thumbnails.push(thumbnail);
                }
            }
            let mut current = last.refresh(&previous, &sessions, tracks, requested.take());
            let action = pending.take();
            let mut receipt = None;
            if let Some(Command::Preview(controls, command, sent)) = action {
                suppress_ambiguous(&mut current.tracks, &programs, complete);
                if let Some(index) = current.tracks.iter().position(|track| track.controls() == Some(controls)) {
                    dispatch_preview(&manager, &sessions[index], &current.tracks[index], controls, command, sent);
                }
            }
            if let Some(index) = current.active {
                let track = &mut current.tracks[index];
                let session = &sessions[index];
                if let Some(Command::Seek(drag, sent)) = action {
                    let latest = shared.lock().unwrap_or_else(|err| err.into_inner()).pending_since();
                    if latest == Some(sent) {
                        receipt = Some((sent, dispatch_seek(session, track, &mut thumbnails[index], drag, sent)));
                    }
                } else if let Some(Command::Action(target, action)) = action {
                    if track.target == target {
                        if let Some((mut live, _)) = sample(session) {
                            live.bind(Some(track));
                            if live.target == target { dispatch_action(session, action); }
                        }
                    }
                }
                let key = format!("{}|{}|{}|{}", track.source_id, track.title, track.artist, track.album);
                if !art_cache.as_ref().is_some_and(|(cached, _)| cached == &key) {
                    let art = thumbnails[index].as_ref().and_then(|thumb| decode_thumbnail_art(thumb, key.clone()));
                    art_cache = Some((key, art));
                }
                track.artwork = art_cache.as_ref().and_then(|(_, art)| art.clone());
            } else { art_cache = None; }
            suppress_ambiguous(&mut current.tracks, &programs, complete);
            previous = sessions;
            let mut published = shared.lock().unwrap_or_else(|err| err.into_inner());
            current.reconcile_seek(&published, receipt, Instant::now());
            if current != *published {
                let invalidate = current.current().map(|track| track.target) != last.current().map(|track| track.target);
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
            source_id: "player".into(),
            platform: "player".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: String::new(),
            playing,
            artwork: None,
            preview_actions: [None; 3],
            timeline: Some(MediaTimeline {
                seek: SeekRange::from_ticks(0, 1_200_000_000, 0, 1_200_000_000),
                position_secs,
                duration_secs: 120.0,
                captured_at: Instant::now(),
                rate: 1.0,
                reported_at: 100,
                pending: None,
            }),
        }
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
            preview_actions: [None; 3],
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
    fn preview_controls_require_a_unique_complete_source_and_supported_commands() {
        assert_eq!(player_program("msedge.exe"), None);
        assert_eq!(player_program("qqmusic.exe.helper"), None);
        assert_eq!(player_program("browser-spotify.exe"), None);
        assert_eq!(player_program("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), player_program("Spotify.exe"));
        let original = ExternalMediaSnapshot {
            target: 93, source_id: "CloudMusic.exe".into(), platform: "网易云音乐".into(),
            title: "一首歌".into(), artist: "歌手".into(), album: String::new(), playing: true,
            artwork: None, timeline: None, preview_actions: [None, Some(MusicAction::Pause), None],
        };
        let mut single = vec![original.clone()];
        suppress_ambiguous(&mut single, &["cloudmusic", "spotify"], true);
        let controls = single[0].controls().unwrap();
        assert_eq!(controls.target, 93);
        assert_eq!(controls.actions, [None, Some(MusicAction::Pause), None]);
        for (programs, complete) in [(vec!["cloudmusic", "cloudmusic"], true), (vec!["cloudmusic"], false), (vec!["spotify"], true)] {
            let mut sample = vec![original.clone()];
            suppress_ambiguous(&mut sample, &programs, complete);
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
            preview_actions: [None; 3],
            target: 0, source_id: "same-player".into(), platform: "player".into(), title: name.into(),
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
    fn control_ticket_tracks_the_session_track_and_play_state_not_progress() {
        let mut original = ExternalMediaSnapshot {
            preview_actions: [None; 3],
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
            seek: None,
            position_secs: 33.0,
            duration_secs: 184.0,
            captured_at: Instant::now(),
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
