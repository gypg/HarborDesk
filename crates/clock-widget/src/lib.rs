//! Standalone native clock and countdown widget.
//!
//! Ported timing subset of `GlassBoard-Source-main/src/GlassBoard/ClockRules.cs`:
//! `Remaining`, `Start`, `Pause`, `Resume`, `Cancel`, the timer branch of
//! `Check`, and the timer branch of `Display`.
//!
//! Not ported: `Next(hour, minute, now)`, alarm storage/scheduling,
//! `ClockAlarm`, `WidgetOptions`, and the weather/music/battery
//! widget shell.
//!
//! The widget also exposes [`TimerState::unpause`], which rebases the frozen
//! remainder without `Resume`'s 1-second floor. This is an explicit UI
//! adaptation for sub-second pauses; `resume` itself keeps the source behavior.
//!
//! The pure rules live in [`rules`]. The Win32 window lives in `win32`.
//! `self_check` exercises the real controls on a hidden HWND; it never shows
//! the window, never activates it, and never touches personal data.

pub mod config;
pub mod format;
pub mod rules;
mod store;

#[cfg(windows)]
mod instance;

#[cfg(windows)]
mod win32;

pub use rules::{Phase, TimerState};

/// Runs the visible widget on the calling thread until its window closes.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run(config::Config::from_env())
    }
    #[cfg(not(windows))]
    {
        Err("harbor-clock-widget 仅提供 Windows 原生窗口实现".to_owned())
    }
}

/// Headless verification: pure rules with synthetic UTC, then a hidden native
/// window whose real controls are driven through start/pause/resume/reset/close.
/// Nothing is displayed.
pub fn self_check() -> Result<(), String> {
    rules::self_check()?;
    format::self_check()?;
    #[cfg(windows)]
    {
        win32::self_check()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}
