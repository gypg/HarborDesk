//! Standalone focus timer for HarborDesk.
//!
//! The timing model is deterministic and independent from Win32. The visible
//! widget uses standard keyboard-accessible controls, its own data directory,
//! a profile-local instance owner, and the shared native widget-layout API.

mod model;
mod store;

pub mod control_ids;
pub use model::{Phase, Settings, Snapshot, Status, Timer, Transition};

#[cfg(windows)]
mod win32;

/// Run the normal visible `HarborDesk.Pomodoro.v1` window on this thread.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-pomodoro-widget requires a Windows native window".into())
    }
}

/// Check deterministic timer/persistence rules and hidden native controls.
/// Does not acquire the per-profile instance lock or read/write user settings.
pub fn self_check() -> Result<(), String> {
    model::self_check()?;
    store::self_check()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn native_controls_and_flow_self_check() {
    self_check().unwrap();
}
