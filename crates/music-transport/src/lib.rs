//! Small, injectable core and Windows desktop System Media Transport Controls
//! (SMTC) adapter. No audio source is opened by this crate.

use std::{error::Error, fmt};

mod wake;
pub use wake::WakeCallback;

#[cfg(windows)]
mod windows_backend;

#[cfg(windows)]
pub use windows_backend::WindowsBackend;

#[cfg(not(windows))]
mod windows_backend;

#[cfg(not(windows))]
pub use windows_backend::WindowsBackend;

/// A path-free error from the transport adapter or its backing OS API.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransportError(pub String);

impl fmt::Display for TransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for TransportError {}

/// Current track fields published to the operating system's media UI.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackInfo {
    title: String,
    artist: Option<String>,
    album: Option<String>,
}

impl TrackInfo {
    pub const MAX_TITLE_CHARS: usize = 512;
    pub const MAX_CREDIT_CHARS: usize = 256;

    pub fn new(
        title: impl Into<String>,
        artist: Option<String>,
        album: Option<String>,
    ) -> Result<Self, TransportError> {
        let title = normalize_text(title.into(), Self::MAX_TITLE_CHARS, "title")?
            .ok_or_else(|| TransportError("track title must not be empty".into()))?;
        let artist = artist
            .map(|value| normalize_text(value, Self::MAX_CREDIT_CHARS, "artist"))
            .transpose()?
            .flatten();
        let album = album
            .map(|value| normalize_text(value, Self::MAX_CREDIT_CHARS, "album"))
            .transpose()?
            .flatten();
        Ok(Self {
            title,
            artist,
            album,
        })
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn artist(&self) -> Option<&str> {
        self.artist.as_deref()
    }

    pub fn album(&self) -> Option<&str> {
        self.album.as_deref()
    }
}

fn normalize_text(
    value: String,
    max_chars: usize,
    field: &str,
) -> Result<Option<String>, TransportError> {
    let value = value.trim();
    if value.chars().any(char::is_control) {
        return Err(TransportError(format!(
            "track {field} contains a control character"
        )));
    }
    if value.chars().count() > max_chars {
        return Err(TransportError(format!(
            "track {field} exceeds the {max_chars}-character limit"
        )));
    }
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PlaybackStatus {
    #[default]
    Closed,
    Stopped,
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ButtonAvailability {
    pub play: bool,
    pub pause: bool,
    pub previous: bool,
    pub next: bool,
    pub stop: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransportSnapshot {
    pub enabled: bool,
    pub status: PlaybackStatus,
    pub buttons: ButtonAvailability,
    pub track: Option<TrackInfo>,
}

impl Default for TransportSnapshot {
    fn default() -> Self {
        Self {
            enabled: false,
            status: PlaybackStatus::Closed,
            buttons: ButtonAvailability::default(),
            track: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransportAction {
    Play,
    Pause,
    Previous,
    Next,
    Stop,
}

/// OS/session seam used by [`Transport`] and deterministic host tests.
pub trait TransportBackend {
    fn apply(&mut self, snapshot: &TransportSnapshot) -> Result<(), TransportError>;
    fn poll_action(&mut self) -> Result<Option<TransportAction>, TransportError>;
    fn close(&mut self) -> Result<(), TransportError>;
}

/// Validates the caller's state, applies it to the backend, and filters button
/// events against the most recently accepted enable/availability snapshot.
pub struct Transport<B: TransportBackend> {
    backend: B,
    snapshot: TransportSnapshot,
    closed: bool,
}

impl<B: TransportBackend> Transport<B> {
    pub fn with_backend(backend: B) -> Self {
        Self {
            backend,
            snapshot: TransportSnapshot::default(),
            closed: false,
        }
    }

    pub fn snapshot(&self) -> &TransportSnapshot {
        &self.snapshot
    }

    /// Publish metadata, state and enabled commands for a single player transition.
    /// A failed apply never changes the last accepted control contract.
    pub fn publish_playback(
        &mut self,
        track: TrackInfo,
        status: PlaybackStatus,
        buttons: ButtonAvailability,
    ) -> Result<(), TransportError> {
        self.ensure_open()?;
        if status == PlaybackStatus::Closed {
            return Err(TransportError(
                "a closed session cannot publish a track".into(),
            ));
        }
        let next = TransportSnapshot {
            enabled: true,
            status,
            buttons,
            track: Some(track),
        };
        if next != self.snapshot {
            self.backend.apply(&next)?;
            self.snapshot = next;
        }
        Ok(())
    }

    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), TransportError> {
        self.update(|snapshot| snapshot.enabled = enabled)
    }

    pub fn set_button_availability(
        &mut self,
        buttons: ButtonAvailability,
    ) -> Result<(), TransportError> {
        self.update(|snapshot| snapshot.buttons = buttons)
    }

    /// Publishes the active track. A first track changes Closed to Stopped;
    /// passing `None` clears metadata and closes the displayed session state.
    pub fn set_track(&mut self, track: Option<TrackInfo>) -> Result<(), TransportError> {
        self.update(|snapshot| {
            snapshot.track = track;
            if snapshot.track.is_none() {
                snapshot.status = PlaybackStatus::Closed;
            } else if snapshot.status == PlaybackStatus::Closed {
                snapshot.status = PlaybackStatus::Stopped;
            }
        })
    }

    /// Synchronizes metadata and state together after the player's own state
    /// transition, so clients do not publish an intermediate stale track.
    pub fn update_track(
        &mut self,
        track: TrackInfo,
        status: PlaybackStatus,
    ) -> Result<(), TransportError> {
        if status == PlaybackStatus::Closed {
            return Err(TransportError(
                "a closed transport cannot publish an active track".into(),
            ));
        }
        self.update(|snapshot| {
            snapshot.track = Some(track);
            snapshot.status = status;
        })
    }

    pub fn set_status(&mut self, status: PlaybackStatus) -> Result<(), TransportError> {
        if status == PlaybackStatus::Closed {
            return self.clear_track();
        }
        if self.snapshot.track.is_none() {
            return Err(TransportError(
                "playback status requires a current track".into(),
            ));
        }
        self.update(|snapshot| snapshot.status = status)
    }

    pub fn clear_track(&mut self) -> Result<(), TransportError> {
        self.update(|snapshot| {
            snapshot.track = None;
            snapshot.status = PlaybackStatus::Closed;
        })
    }

    pub fn poll_action(&mut self) -> Result<Option<TransportAction>, TransportError> {
        self.ensure_open()?;
        loop {
            let Some(action) = self.backend.poll_action()? else {
                return Ok(None);
            };
            if self.action_is_available(action) {
                return Ok(Some(action));
            }
        }
    }

    /// Removes OS handlers/session through the backend. Repeated calls are safe.
    pub fn close(&mut self) -> Result<(), TransportError> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.snapshot = TransportSnapshot::default();
        self.backend.close()
    }

    fn update(
        &mut self,
        modify: impl FnOnce(&mut TransportSnapshot),
    ) -> Result<(), TransportError> {
        self.ensure_open()?;
        let mut next = self.snapshot.clone();
        modify(&mut next);
        self.backend.apply(&next)?;
        self.snapshot = next;
        Ok(())
    }

    fn ensure_open(&self) -> Result<(), TransportError> {
        if self.closed {
            Err(TransportError("transport session is closed".into()))
        } else {
            Ok(())
        }
    }

    fn action_is_available(&self, action: TransportAction) -> bool {
        if !self.snapshot.enabled || self.snapshot.track.is_none() {
            return false;
        }
        match action {
            TransportAction::Play => self.snapshot.buttons.play,
            TransportAction::Pause => self.snapshot.buttons.pause,
            TransportAction::Previous => self.snapshot.buttons.previous,
            TransportAction::Next => self.snapshot.buttons.next,
            TransportAction::Stop => self.snapshot.buttons.stop,
        }
    }
}

impl<B: TransportBackend> Drop for Transport<B> {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl Transport<WindowsBackend> {
    /// Bind SMTC to a live top-level classic desktop window, rather than a
    /// second media player. Call from that window's owner thread.
    #[cfg(windows)]
    pub fn for_window(hwnd: isize, waker: Option<WakeCallback>) -> Result<Self, TransportError> {
        Ok(Self::with_backend(WindowsBackend::for_window(hwnd, waker)?))
    }

    /// Opens the desktop Windows Runtime media session on a private MTA thread.
    /// All metadata/state calls are marshalled to that thread; no window is made.
    pub fn new() -> Result<Self, TransportError> {
        Ok(Self::with_backend(WindowsBackend::new()?))
    }

    /// Creates the session with an optional thread-safe event wake callback.
    /// The callback runs only after a supported action is successfully queued,
    /// and `close` waits for an in-flight callback before returning.
    /// It must promptly post/notify the GUI, without waiting for the GUI or
    /// synchronously calling back into this transport (including `close`).
    pub fn new_with_waker(waker: Option<WakeCallback>) -> Result<Self, TransportError> {
        Ok(Self::with_backend(WindowsBackend::new_with_waker(waker)?))
    }
}

/// Alias for the platform adapter, with [`WindowsTransport::new`] as its
/// system-session constructor.
pub type WindowsTransport = Transport<WindowsBackend>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
    };

    #[derive(Default)]
    struct FakeState {
        snapshots: Vec<TransportSnapshot>,
        actions: VecDeque<TransportAction>,
        closes: usize,
        fail_apply: bool,
    }

    struct FakeBackend(Arc<Mutex<FakeState>>);

    impl TransportBackend for FakeBackend {
        fn apply(&mut self, snapshot: &TransportSnapshot) -> Result<(), TransportError> {
            let mut state = self.0.lock().unwrap();
            if state.fail_apply {
                return Err(TransportError("injected apply failure".into()));
            }
            state.snapshots.push(snapshot.clone());
            Ok(())
        }

        fn poll_action(&mut self) -> Result<Option<TransportAction>, TransportError> {
            Ok(self.0.lock().unwrap().actions.pop_front())
        }

        fn close(&mut self) -> Result<(), TransportError> {
            self.0.lock().unwrap().closes += 1;
            Ok(())
        }
    }

    fn fake() -> (Transport<FakeBackend>, Arc<Mutex<FakeState>>) {
        let shared = Arc::new(Mutex::new(FakeState::default()));
        (Transport::with_backend(FakeBackend(shared.clone())), shared)
    }

    fn track() -> TrackInfo {
        TrackInfo::new(
            " 合成样本 — no audio ",
            Some("Harbor QA".into()),
            Some("Offline".into()),
        )
        .unwrap()
    }

    #[test]
    fn metadata_validation_trims_empty_optional_fields_and_enforces_limits() {
        let track = TrackInfo::new("  标题  ", Some("  ".into()), None).unwrap();
        assert_eq!(track.title(), "标题");
        assert_eq!(track.artist(), None);
        assert_eq!(track.album(), None);
        assert!(TrackInfo::new("  ", None, None).is_err());
        assert!(TrackInfo::new("x".repeat(TrackInfo::MAX_TITLE_CHARS + 1), None, None).is_err());
        assert!(TrackInfo::new("bad\ntitle", None, None).is_err());
    }

    #[test]
    fn applies_real_track_status_and_per_button_availability() {
        let (mut transport, state) = fake();
        transport.set_enabled(true).unwrap();
        transport
            .set_button_availability(ButtonAvailability {
                play: true,
                pause: true,
                previous: true,
                next: false,
                stop: true,
            })
            .unwrap();
        transport
            .update_track(track(), PlaybackStatus::Playing)
            .unwrap();
        let snapshot = transport.snapshot();
        assert!(snapshot.enabled);
        assert_eq!(snapshot.status, PlaybackStatus::Playing);
        assert_eq!(
            snapshot.track.as_ref().unwrap().title(),
            "合成样本 — no audio"
        );
        assert_eq!(state.lock().unwrap().snapshots.last(), Some(snapshot));
    }

    #[test]
    fn filters_disabled_session_and_unavailable_button_events() {
        let (mut transport, state) = fake();
        state
            .lock()
            .unwrap()
            .actions
            .push_back(TransportAction::Next);
        transport
            .update_track(track(), PlaybackStatus::Paused)
            .unwrap();
        transport
            .set_button_availability(ButtonAvailability {
                play: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(transport.poll_action().unwrap(), None);
        transport.set_enabled(true).unwrap();
        state
            .lock()
            .unwrap()
            .actions
            .extend([TransportAction::Play, TransportAction::Pause]);
        assert_eq!(
            transport.poll_action().unwrap(),
            Some(TransportAction::Play)
        );
        assert_eq!(transport.poll_action().unwrap(), None);
    }

    #[test]
    fn failed_backend_apply_does_not_publish_unapplied_snapshot() {
        let (mut transport, state) = fake();
        state.lock().unwrap().fail_apply = true;
        assert!(transport.set_enabled(true).is_err());
        assert!(!transport.snapshot().enabled);
    }

    #[test]
    fn one_transition_is_one_apply_and_repeated_status_never_republishes() {
        let (mut transport, state) = fake();
        let buttons = ButtonAvailability {
            pause: true,
            ..Default::default()
        };
        for _ in 0..3 {
            transport
                .publish_playback(track(), PlaybackStatus::Playing, buttons)
                .unwrap();
        }
        assert_eq!(state.lock().unwrap().snapshots.len(), 1);
        assert!(transport
            .publish_playback(track(), PlaybackStatus::Closed, buttons)
            .is_err());
        state.lock().unwrap().fail_apply = true;
        assert!(transport
            .publish_playback(track(), PlaybackStatus::Paused, Default::default())
            .is_err());
        assert_eq!(transport.snapshot().status, PlaybackStatus::Playing);
        assert_eq!(transport.snapshot().buttons, buttons);
    }

    #[test]
    fn switching_and_clearing_track_synchronizes_status_and_metadata() {
        let (mut transport, state) = fake();
        transport.set_track(Some(track())).unwrap();
        assert_eq!(transport.snapshot().status, PlaybackStatus::Stopped);
        transport.set_status(PlaybackStatus::Playing).unwrap();
        transport.set_track(None).unwrap();
        assert_eq!(transport.snapshot().status, PlaybackStatus::Closed);
        assert_eq!(transport.snapshot().track, None);
        let snapshots = &state.lock().unwrap().snapshots;
        assert_eq!(snapshots[1].status, PlaybackStatus::Playing);
        assert_eq!(snapshots[2].track, None);
    }

    #[test]
    fn close_releases_backend_once_and_rejects_future_updates() {
        let (mut transport, state) = fake();
        transport.set_enabled(true).unwrap();
        transport.close().unwrap();
        transport.close().unwrap();
        assert_eq!(state.lock().unwrap().closes, 1);
        assert!(transport.set_enabled(true).is_err());
        assert_eq!(transport.snapshot(), &TransportSnapshot::default());
    }
}
