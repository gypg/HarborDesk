//! Non-modal lyrics window meant to be owned by an existing music GUI thread.
//!
//! The owner calls [`LyricsWindow::update`] from its playback-progress callback
//! only when the selected LRC cue or playback state changes. This crate creates
//! no message pump, timer, worker thread, or persistent state.

use std::fmt;

#[cfg(windows)]
mod win32;
#[cfg(all(windows, test))]
mod test_thread;

pub const WINDOW_CLASS: &str = "HarborDesk.MusicLyricsWindow.v1";

pub mod control_ids {
    pub const CURRENT: u32 = 6601;
    pub const NEXT: u32 = 6602;
    pub const STATUS: u32 = 6603;
    pub const CLOSE: u32 = 6604;
}

/// Opaque-to-host Win32 `HWND` representation. Pass the music window's HWND as
/// an `isize`; use 0 for an unowned window (useful for isolated native checks).
pub type OwnerWindow = isize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackHint {
    Loading,
    NoLyrics,
    Playing,
    Paused,
}

/// Snapshot owned by the host UI. `update` keeps no playback-position cursor;
/// callers can supply the currently selected LRC lines after any seek.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LyricsUpdate {
    pub hint: PlaybackHint,
    pub current: String,
    pub next: String,
}

impl LyricsUpdate {
    pub fn loading() -> Self {
        Self::with_hint(PlaybackHint::Loading, "", "")
    }

    pub fn no_lyrics() -> Self {
        Self::with_hint(PlaybackHint::NoLyrics, "", "")
    }

    pub fn playing(current: impl Into<String>, next: impl Into<String>) -> Self {
        Self::with_hint(PlaybackHint::Playing, current, next)
    }

    pub fn paused(current: impl Into<String>, next: impl Into<String>) -> Self {
        Self::with_hint(PlaybackHint::Paused, current, next)
    }

    fn with_hint(hint: PlaybackHint, current: impl Into<String>, next: impl Into<String>) -> Self {
        Self {
            hint,
            current: current.into(),
            next: next.into(),
        }
    }
}

impl Default for LyricsUpdate {
    fn default() -> Self {
        Self::loading()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LyricsWindowError {
    NativeWindowUnavailable,
    InvalidOwner,
    WrongThread,
    Closed,
    NativeOperationFailed,
}

impl fmt::Display for LyricsWindowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NativeWindowUnavailable => "桌面歌词窗口仅支持 Windows",
            Self::InvalidOwner => "音乐窗口 HWND 无效或不属于当前 GUI 线程",
            Self::WrongThread => "桌面歌词窗口必须由创建它的 GUI 线程操作",
            Self::Closed => "桌面歌词原生窗口已销毁",
            Self::NativeOperationFailed => "桌面歌词窗口操作失败",
        })
    }
}

impl std::error::Error for LyricsWindowError {}

/// Initial native-window placement. `show` never starts a nested message loop.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LyricsWindowOptions {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub always_on_top: bool,
    /// Show without stealing the foreground from the music player.
    pub show_without_activation: bool,
}

impl Default for LyricsWindowOptions {
    fn default() -> Self {
        Self {
            left: 64,
            top: 64,
            width: 520,
            height: 300,
            always_on_top: false,
            show_without_activation: true,
        }
    }
}

/// Owns one reusable, non-modal desktop lyrics window on the caller's GUI
/// thread. Closing hides it; dropping this owner destroys the native objects.
#[cfg(windows)]
pub struct LyricsWindow {
    inner: win32::LyricsWindow,
}

#[cfg(not(windows))]
pub struct LyricsWindow;

impl LyricsWindow {
    /// `owner` should be the existing music panel HWND. A value of 0 creates
    /// an unowned top-level window. Creation and all later calls belong to the
    /// same thread as that window and its message pump.
    pub fn new(
        owner: OwnerWindow,
        options: LyricsWindowOptions,
    ) -> Result<Self, LyricsWindowError> {
        #[cfg(windows)]
        {
            Ok(Self {
                inner: win32::LyricsWindow::new(owner, options)?,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (owner, options);
            Err(LyricsWindowError::NativeWindowUnavailable)
        }
    }

    pub fn show(&mut self) -> Result<(), LyricsWindowError> {
        #[cfg(windows)]
        {
            self.inner.show()
        }
        #[cfg(not(windows))]
        {
            Err(LyricsWindowError::NativeWindowUnavailable)
        }
    }

    /// Hide the surface without ending playback or posting `WM_QUIT`.
    pub fn close(&mut self) -> Result<(), LyricsWindowError> {
        #[cfg(windows)]
        {
            self.inner.close()
        }
        #[cfg(not(windows))]
        {
            Err(LyricsWindowError::NativeWindowUnavailable)
        }
    }

    pub fn is_visible(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.is_visible()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Replace only controls whose rendered text changed. Returns true when
    /// any part of the visible snapshot changed; unchanged progress ticks are
    /// no-ops.
    pub fn update(&mut self, update: LyricsUpdate) -> Result<bool, LyricsWindowError> {
        #[cfg(windows)]
        {
            self.inner.update(update)
        }
        #[cfg(not(windows))]
        {
            let _ = update;
            Err(LyricsWindowError::NativeWindowUnavailable)
        }
    }

    /// Current HWND for an integration that needs to attach accessibility or
    /// owner-specific behavior. It is 0 after the owner window destroys it.
    pub fn native_handle(&self) -> OwnerWindow {
        #[cfg(windows)]
        {
            self.inner.native_handle()
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// Filter key input in the host message pump before `TranslateMessage` and
    /// `DispatchMessage`. Returns true when this modeless window handled it.
    #[cfg(windows)]
    pub fn pre_translate_message(
        &self,
        message: &mut windows_sys::Win32::UI::WindowsAndMessaging::MSG,
    ) -> Result<bool, LyricsWindowError> {
        self.inner.pre_translate_message(message)
    }
}

/// Native integration check. It creates an off-screen Win32 window, exercises
/// two hide/show cycles and text updates, then verifies that all HWNDs and
/// owner state are released without adding `WM_QUIT` to the GUI queue.
pub fn self_check() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::self_check()
    }
    #[cfg(not(windows))]
    {
        Err(LyricsWindowError::NativeWindowUnavailable.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_public_contract_and_updates() {
        assert_eq!(WINDOW_CLASS, "HarborDesk.MusicLyricsWindow.v1");
        assert_eq!(
            [
                control_ids::CURRENT,
                control_ids::NEXT,
                control_ids::STATUS,
                control_ids::CLOSE,
            ],
            [6601, 6602, 6603, 6604]
        );
        assert_eq!(LyricsUpdate::default(), LyricsUpdate::loading());
        assert_ne!(LyricsUpdate::no_lyrics(), LyricsUpdate::loading());
        assert_ne!(
            LyricsUpdate::playing("line", "next"),
            LyricsUpdate::paused("line", "next")
        );
        assert!(LyricsWindowOptions::default().show_without_activation);
        assert!(!LyricsWindowOptions::default().always_on_top);
    }

    #[cfg(windows)]
    #[test]
    fn native_hidden_window_two_toggle_self_check() {
        crate::test_thread::prepare_registered().unwrap();
        self_check().unwrap();
    }
}
