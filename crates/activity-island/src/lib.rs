//! Native activity surface for an explicitly bound HarborDesk music producer.
//! A producer publishes actual player observations; the island never infers
//! playback from a queue file, a wall-clock deadline, or a system media scan.

mod gsmtc;
pub use gsmtc::{player_program, AlbumArt, MediaOrigin, PlayerControls};
#[cfg(windows)]
pub mod activities;
#[cfg(windows)]
pub mod progress;
mod lyrics_sync;
pub use lyrics_sync::LyricStatus;
mod media_volume;
mod model;
mod profile;
mod seek;
pub use seek::{SeekDrag, SeekRange};
pub mod reminders;

#[cfg(windows)]
mod channel;
#[cfg(windows)]
mod win32;
#[cfg(windows)]
pub use win32::{stash, update};

#[cfg(windows)]
pub use channel::{MusicAction, MusicPublisher, MusicReader, MusicRegistration, SourceBinding, MUSIC_ACTION};
pub use model::{MusicSnapshot, MusicState, Observation, SourceIssue, View};
pub use profile::Profile;

#[cfg(windows)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemMediaInfo {
    pub target: u64,
    pub origin: MediaOrigin,
    pub untitled: bool,
    pub artwork: Option<std::sync::Arc<AlbumArt>>,
    pub platform: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub position_secs: Option<u64>,
    pub duration_secs: Option<u64>,
    pub seek: Option<SeekRange>,
}

pub fn prefer_local(local_playing: Option<bool>, external_playing: Option<bool>, pinned: bool) -> bool {
    local_playing.is_some() && !(pinned && external_playing.is_some())
        && (local_playing == Some(true) || external_playing != Some(true))
}

#[cfg(windows)]
#[derive(Clone)]
pub struct SystemMediaObserver {
    monitor: std::sync::Arc<gsmtc::GsmtcMonitor>,
    sender: gsmtc::GsmtcCommandSender,
}

#[cfg(windows)]
impl SystemMediaObserver {
    pub fn start() -> Option<Self> {
        use std::sync::{Arc, Mutex, Weak};
        static SHARED: Mutex<Weak<gsmtc::GsmtcMonitor>> = Mutex::new(Weak::new());
        let mut shared = SHARED.lock().unwrap_or_else(|error| error.into_inner());
        let monitor = match shared.upgrade() {
            Some(existing) => existing,
            None => {
                let monitor = Arc::new(gsmtc::GsmtcMonitor::start()?);
                *shared = Arc::downgrade(&monitor);
                monitor
            }
        };
        let sender = monitor.sender();
        Some(Self { monitor, sender })
    }

    pub fn latest(&self) -> Option<SystemMediaInfo> {
        Self::info(self.monitor.latest()?)
    }

    pub fn players(&self) -> Vec<SystemMediaInfo> {
        self.monitor.players().0.into_iter().filter_map(Self::info).collect()
    }

    pub fn preview_players(&self) -> Vec<PlayerControls> {
        self.monitor.players().0.iter().filter_map(|track| track.controls()).collect()
    }

    pub fn preview_control(&self, controls: PlayerControls, action: MusicAction) -> bool {
        controls.actions.contains(&Some(action)) && self.preview_players().contains(&controls)
            && self.sender.preview(controls, action)
    }

    pub fn pinned(&self) -> bool {
        self.monitor.pinned()
    }

    pub fn select(&self, target: Option<u64>) -> bool {
        target.is_none_or(|id| self.players().iter().any(|item| item.target == id)) && self.sender.select(target)
    }

    pub fn lyric(&self, target: u64) -> Option<String> {
        match self.lyric_status(target)? {
            LyricStatus::Synced(line) => line,
            _ => None,
        }
    }

    pub fn lyric_status(&self, target: u64) -> Option<LyricStatus> {
        self.monitor.lyric_status(target)
    }

    fn info(snap: gsmtc::ExternalMediaSnapshot) -> Option<SystemMediaInfo> {
        let title = snap.title.trim();
        Some(SystemMediaInfo {
            target: snap.target,
            origin: snap.origin,
            untitled: title.is_empty(),
            artwork: snap.artwork,
            title: if title.is_empty() { snap.platform.clone() } else { title.to_string() },
            platform: snap.platform,
            artist: snap.artist.trim().to_string(),
            playing: snap.playing,
            position_secs: snap.timeline.map(|clock| clock.current_position(snap.playing) as u64),
            duration_secs: snap.timeline.map(|clock| clock.duration_secs as u64),
            seek: snap.timeline.and_then(|clock| clock.seek),
        })
    }

    pub fn control(&self, target: u64, action: MusicAction) -> bool {
        self.monitor.latest().is_some_and(|current| current.target == target && current.origin != MediaOrigin::Audio)
            && self.sender.send(target, action)
    }

    pub fn seek(&self, drag: SeekDrag) -> bool {
        self.monitor.seek(drag)
    }
}

#[cfg(windows)]
pub struct LocalMediaObserver {
    profile: Profile,
    directory: channel::MusicDirectory,
    controls: Option<channel::MusicControls>,
    target: u64,
}

#[cfg(windows)]
impl LocalMediaObserver {
    pub fn start() -> Option<Self> {
        let profile = Profile::default_profile().ok()?;
        Self::open(profile)
    }

    fn open(profile: Profile) -> Option<Self> {
        let directory = channel::MusicDirectory::open(&profile).ok()?;
        Some(Self { profile, directory, controls: None, target: 1 << 63 })
    }

    pub fn poll(&mut self) -> Option<SystemMediaInfo> {
        let Some((sample, controls)) = self.sample() else {
            self.controls = None;
            return None;
        };
        if self.controls.as_ref() != Some(&controls) {
            self.target = self.target.wrapping_add(1);
        }
        self.controls = Some(controls);
        Some(SystemMediaInfo {
            target: self.target,
            origin: MediaOrigin::System,
            untitled: false,
            artwork: None,
            platform: "HarborDock".into(),
            title: sample.title?,
            artist: String::new(),
            playing: sample.state == MusicState::Playing,
            position_secs: sample.position_ms.map(|value| value / 1000),
            duration_secs: sample.duration_ms.map(|value| value / 1000),
            seek: None,
        })
    }

    fn sample(&self) -> Option<(MusicSnapshot, channel::MusicControls)> {
        let binding = self.directory.binding().ok()??;
        let mut reader = MusicReader::connect(&self.profile, &binding).ok()?;
        let sample = reader.sample().ok()?;
        let controls = reader.controls(&Observation::Live(sample.clone()))?;
        Some((sample, controls))
    }

    pub fn control(&self, target: u64, action: MusicAction) -> bool {
        self.target == target && self.sample().is_some_and(|(_, controls)| {
            self.controls.as_ref() == Some(&controls) && controls.post(action)
        })
    }
}

pub const WINDOW_CLASS: &str = "HarborDesk.ActivityIsland.v1";

pub mod control_ids {
    pub const HEADING: i32 = 7401;
    pub const STATUS: i32 = 7402;
    pub const TRACK: i32 = 7403;
    pub const TOGGLE: i32 = 7404;
    pub const CLOSE: i32 = 7405;
    pub const DETAILS: i32 = 7406;
    pub const HINT: i32 = 7407;
    pub const PERFORMANCE: i32 = 7408;
    pub const NETWORK: i32 = 7409;
    pub const PREVIOUS: i32 = 7410;
    pub const PLAYBACK: i32 = 7411;
    pub const NEXT: i32 = 7412;
    pub const COMPLETE: i32 = 7413;
}

/// Runtime-only options. No appearance or activity data is saved to disk.
#[cfg(windows)]
#[derive(Clone, Debug)]
pub struct Options {
    pub profile: Profile,
    pub source: Option<SourceBinding>,
    /// Component scale, multiplied by the window's monitor DPI.
    pub scale_percent: u16,
    /// Discover only an explicitly registered HarborDesk music source in this profile.
    pub discover_music: bool,
    /// Opt-in Windows GSMTC observer for external music players when local queue is idle.
    pub discover_system_media: bool,
    /// Explicit task store bound to this island profile. No global discovery.
    pub reminders: Option<reminders::Binding>,
}

#[cfg(windows)]
impl Options {
    pub fn new(profile: Profile) -> Self {
        Self {
            profile,
            source: None,
            scale_percent: 100,
            discover_music: false,
            discover_system_media: false,
            reminders: None,
        }
    }
}

/// Run an unbound, clearly idle island in the user's selected LOCALAPPDATA
/// profile. Dock integration can use `run_with` to pass a real source ticket.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut options = Options::new(Profile::default_profile()?);
        options.discover_music = true;
        options.discover_system_media = true;
        options.reminders = Some(reminders::Binding::default_tasks(&options.profile)?);
        run_with(options)
    }
    #[cfg(not(windows))]
    {
        Err("活动小岛需要 Windows".into())
    }
}

#[cfg(windows)]
pub fn run_with(options: Options) -> Result<(), String> {
    win32::run(options)
}

/// Pure checks, followed on Windows by temporary, in-memory channel checks.
/// Creates no window, reads no user directory and changes no OS preference.
pub fn self_check() -> Result<(), String> {
    let idle = View::from_observation(&Observation::Unbound);
    if !idle.status.contains("空闲") {
        return Err("空闲文案自检失败".into());
    }
    MusicSnapshot::idle()
        .validate()
        .map_err(|e| e.to_string())?;
    #[cfg(windows)]
    channel::self_check()?;
    Ok(())
}
