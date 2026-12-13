//! Local audio playback with an injectable transport and a Windows Media
//! Foundation implementation. File selection stays explicit: this crate does
//! not enumerate folders or read the music-library queue.

mod player;
#[cfg(windows)]
mod http_stream;

#[cfg(windows)]
mod windows_backend;

#[cfg(not(windows))]
mod windows_backend;

pub use player::{
    BackendError, BackendStatus, PlaybackBackend, PlaybackError, PlaybackEvent, PlaybackEventKind,
    PlaybackStatus, Player, Progress,
};
pub use windows_backend::WindowsBackend;

/// Default UI-facing player using the operating system's media runtime.
pub type Playback = Player<WindowsBackend>;

impl Player<WindowsBackend> {
    /// Creates a player backed by Windows Media Foundation.
    pub fn new() -> Result<Self, PlaybackError> {
        Ok(Self::with_backend(WindowsBackend::new()?))
    }
}

/// Runs the native integration check with a short synthetic silent PCM WAV.
/// The check never enumerates or reads the user's media collection.
pub fn self_check() -> Result<(), String> {
    windows_backend::self_check()
}

#[cfg(test)]
mod tests;
