use std::{
    fmt,
    fs::File,
    path::{Component, Path},
    time::Duration,
};

/// Platform-neutral backend failure. It intentionally contains no file path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackendError(pub String);

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

/// Coarse backend snapshot used to track load, playback and natural completion.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BackendStatus {
    pub ready: bool,
    pub ended: bool,
    pub failure: Option<String>,
}

/// Current media position and known duration. Duration is unknown while the
/// operating-system decoder is still loading metadata.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    pub position: Duration,
    pub duration: Option<Duration>,
}

/// Playback lifecycle visible to a host UI.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PlaybackStatus {
    #[default]
    Empty,
    Loading,
    Ready,
    Playing,
    Paused,
    Stopped,
    Ended,
    Failed,
}

/// One lifecycle transition. `generation` changes on every open/close, so UI
/// work queued for an older selection can be discarded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlaybackEvent {
    pub generation: u64,
    pub kind: PlaybackEventKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlaybackEventKind {
    Ready,
    Ended,
    Failed(String),
}

/// Errors from the stable controller API. Details are path-free.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlaybackError {
    NoTrack,
    NotReady,
    InvalidState {
        operation: &'static str,
        state: PlaybackStatus,
    },
    InvalidFile,
    Backend(String),
}

impl fmt::Display for PlaybackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoTrack => f.write_str("no audio file is open"),
            Self::NotReady => f.write_str("the audio decoder has not finished loading"),
            Self::InvalidState { operation, state } => {
                write!(f, "cannot {operation} while playback is {state:?}")
            }
            Self::InvalidFile => f.write_str("the selected path is not a readable regular file"),
            Self::Backend(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for PlaybackError {}

impl From<BackendError> for PlaybackError {
    fn from(value: BackendError) -> Self {
        Self::Backend(value.0)
    }
}

/// Injectable transport contract. `open` starts bounded/asynchronous loading;
/// the UI polls `status` so it remains free to select the next file. A second
/// `open` replaces and releases any previously selected source.
pub trait PlaybackBackend {
    fn open(&mut self, path: &Path) -> Result<(), BackendError>;
    fn open_stream(&mut self, _: harbor_online_music::stream::Source) -> Result<(), BackendError> {
        Err(BackendError("this backend has no HTTP stream decoder".into()))
    }
    fn stream_stats(&self) -> Option<harbor_online_music::stream::Stats> { None }
    fn play(&mut self) -> Result<(), BackendError>;
    fn pause(&mut self) -> Result<(), BackendError>;
    fn stop(&mut self) -> Result<(), BackendError>;
    fn progress(&mut self) -> Result<Progress, BackendError>;
    /// Native position in integer milliseconds when it is valid and available.
    fn position_ms(&mut self) -> Option<u64> {
        None
    }
    fn status(&mut self) -> Result<BackendStatus, BackendError>;
    fn close(&mut self);
}

/// Owns one backend and translates backend observations into stable UI state.
pub struct Player<B: PlaybackBackend> {
    backend: B,
    status: PlaybackStatus,
    generation: u64,
    last_failure: Option<String>,
}

impl<B: PlaybackBackend> Player<B> {
    pub fn stream_stats(&self) -> Option<harbor_online_music::stream::Stats> { self.backend.stream_stats() }
    /// The source already passed URL, range, length and media-signature validation.
    pub fn open_stream(&mut self, source:harbor_online_music::stream::Source)->Result<u64,PlaybackError> {
        self.generation=self.generation.wrapping_add(1).max(1);
        self.status=PlaybackStatus::Loading;
        self.last_failure=None;
        if let Err(e)=self.backend.open_stream(source){
            self.status=PlaybackStatus::Failed;self.last_failure=Some(e.0.clone());return Err(e.into());
        }
        Ok(self.generation)
    }
    pub fn with_backend(backend: B) -> Self {
        Self {
            backend,
            status: PlaybackStatus::Empty,
            generation: 0,
            last_failure: None,
        }
    }

    /// Begins decoding the explicitly supplied file and returns immediately
    /// after the backend accepts it. `poll` reports Ready or Failed later.
    pub fn open(&mut self, path: impl AsRef<Path>) -> Result<u64, PlaybackError> {
        let path = path.as_ref();
        if !is_local_absolute(path) {
            return Err(PlaybackError::InvalidFile);
        }
        let path = path
            .canonicalize()
            .map_err(|_| PlaybackError::InvalidFile)?;
        if !is_local_absolute(&path) || !path.is_file() || File::open(&path).is_err() {
            return Err(PlaybackError::InvalidFile);
        }
        self.generation = self.generation.wrapping_add(1).max(1);
        self.status = PlaybackStatus::Loading;
        self.last_failure = None;
        if let Err(error) = self.backend.open(&path) {
            self.status = PlaybackStatus::Failed;
            self.last_failure = Some(error.0.clone());
            return Err(error.into());
        }
        Ok(self.generation)
    }

    pub fn play(&mut self) -> Result<(), PlaybackError> {
        self.require_track("play")?;
        match self.status {
            PlaybackStatus::Ready
            | PlaybackStatus::Paused
            | PlaybackStatus::Stopped
            | PlaybackStatus::Ended => {
                self.backend.play()?;
                self.status = PlaybackStatus::Playing;
                Ok(())
            }
            PlaybackStatus::Loading => Err(PlaybackError::NotReady),
            state => Err(PlaybackError::InvalidState {
                operation: "play",
                state,
            }),
        }
    }

    pub fn pause(&mut self) -> Result<(), PlaybackError> {
        self.require_track("pause")?;
        if self.status != PlaybackStatus::Playing {
            return Err(PlaybackError::InvalidState {
                operation: "pause",
                state: self.status,
            });
        }
        self.backend.pause()?;
        self.status = PlaybackStatus::Paused;
        Ok(())
    }

    /// Resumes a paused selection. `play` also resumes, and supports starting
    /// from Ready, Stopped, and Ended.
    pub fn resume(&mut self) -> Result<(), PlaybackError> {
        self.require_track("resume")?;
        if self.status != PlaybackStatus::Paused {
            return Err(PlaybackError::InvalidState {
                operation: "resume",
                state: self.status,
            });
        }
        self.backend.play()?;
        self.status = PlaybackStatus::Playing;
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), PlaybackError> {
        self.require_track("stop")?;
        self.backend.stop()?;
        self.status = PlaybackStatus::Stopped;
        Ok(())
    }

    /// Samples the OS decoder state. A native decode/codec failure is returned
    /// once as a Failed event and leaves the player ready for another `open`.
    pub fn poll(&mut self) -> Result<Option<PlaybackEvent>, PlaybackError> {
        if matches!(
            self.status,
            PlaybackStatus::Empty | PlaybackStatus::Failed | PlaybackStatus::Ended
        ) {
            return Ok(None);
        }
        let observed = self.backend.status()?;
        let kind = if let Some(message) = observed.failure {
            self.status = PlaybackStatus::Failed;
            self.last_failure = Some(message.clone());
            Some(PlaybackEventKind::Failed(message))
        } else if observed.ended {
            self.status = PlaybackStatus::Ended;
            Some(PlaybackEventKind::Ended)
        } else if observed.ready && self.status == PlaybackStatus::Loading {
            self.status = PlaybackStatus::Ready;
            Some(PlaybackEventKind::Ready)
        } else {
            None
        };
        Ok(kind.map(|kind| PlaybackEvent {
            generation: self.generation,
            kind,
        }))
    }

    pub fn progress(&mut self) -> Result<Progress, PlaybackError> {
        self.require_track("read progress")?;
        Ok(self.backend.progress()?)
    }

    /// Current playback position in milliseconds. Returns `None` until media
    /// metadata is ready, after a failure, and once the source has been closed.
    pub fn position_ms(&mut self) -> Option<u64> {
        if matches!(
            self.status,
            PlaybackStatus::Empty | PlaybackStatus::Loading | PlaybackStatus::Failed
        ) {
            return None;
        }
        self.backend.position_ms()
    }

    pub fn status(&self) -> PlaybackStatus {
        self.status
    }

    pub fn failure(&self) -> Option<&str> {
        self.last_failure.as_deref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Releases the source and resets UI state. Calling it repeatedly is safe.
    pub fn close(&mut self) {
        self.backend.close();
        self.generation = self.generation.wrapping_add(1).max(1);
        self.status = PlaybackStatus::Empty;
        self.last_failure = None;
    }

    fn require_track(&self, operation: &'static str) -> Result<(), PlaybackError> {
        if self.status == PlaybackStatus::Empty || self.status == PlaybackStatus::Failed {
            return Err(if self.status == PlaybackStatus::Empty {
                PlaybackError::NoTrack
            } else {
                PlaybackError::InvalidState {
                    operation,
                    state: self.status,
                }
            });
        }
        Ok(())
    }
}

pub(crate) fn finite_seconds_to_millis(seconds: f64) -> Option<u64> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let millis = seconds * 1_000.0;
    if !millis.is_finite() || millis >= u64::MAX as f64 {
        return None;
    }
    Some(millis as u64)
}

impl<B: PlaybackBackend> Drop for Player<B> {
    fn drop(&mut self) {
        self.backend.close();
    }
}

#[cfg(windows)]
fn is_local_absolute(path: &Path) -> bool {
    use std::path::Prefix;
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    )
}

#[cfg(not(windows))]
fn is_local_absolute(path: &Path) -> bool {
    path.is_absolute()
}
