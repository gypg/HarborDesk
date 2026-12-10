//! Shared, independently stored lock and scale preferences for native widgets.
//!
//! Each widget uses its own versioned JSON sidecar and writer lock. Opening a
//! missing sidecar returns defaults without creating it; callers persist only
//! deliberate user changes through [`Store::save`].

#[cfg(windows)]
pub mod instance;
#[cfg(windows)]
pub mod native;
mod store;

pub use store::{open_in, Kind, PositionStore, Prefs, Store, SCALES};
