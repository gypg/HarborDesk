//! Recoverable compare-and-set transactions for per-monitor static wallpapers.
//!
//! This crate contains no operating-system wallpaper backend. The caller must
//! provide a [`WallpaperBackend`]; tests use an isolated in-memory backend.

mod lock;
mod model;
mod store;

pub use model::{validate_local_windows_path, DesktopState, MonitorWallpaper};
pub use store::{
    ApplyOutcome, BackendError, CompareSet, ComponentClaim, ComponentOwnership, Error,
    JournalPhase, OwnershipStatus, RecoveryOutcome, Store, TransactionInfo, WallpaperBackend,
    JOURNAL_FILE, JOURNAL_VERSION,
};

#[cfg(test)]
mod tests;
