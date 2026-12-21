//! Recoverable compare-and-set transactions for per-monitor static wallpapers.
//!
//! This crate contains no operating-system wallpaper backend. The caller must
//! provide a [`WallpaperBackend`]; tests use an isolated in-memory backend.

mod library;
mod lock;
mod model;
mod session;
mod store;

pub use library::{
    builtin_dynamic_catalog, load_catalog_with_cache, parse_catalog_manifest,
    validate_local_video_file, CatalogEntry, CatalogFailure, CatalogLoadResult, CatalogManifest,
    CatalogSource, DynamicScene, EffectiveRuntimePolicy, FavoriteItem, HistoryItem,
    LibraryDocument, LibraryStore, MonitorDynamicAssignment, WallpaperKind, WallpaperPreferences,
    CATALOG_CACHE_FILE, LIBRARY_FILE, LIBRARY_VERSION, MAX_FAVORITE_ENTRIES, MAX_HISTORY_ENTRIES,
    MAX_STATIC_ENTRY_BYTES, MAX_VIDEO_ENTRY_BYTES,
};
pub use model::{validate_local_windows_path, DesktopState, MonitorWallpaper};
pub use session::{
    is_display_covered, AutoPauseReason, CoverageWindow, DisplayRect, DynamicHostBackend,
    DynamicSession, DynamicTarget, ExternalHostKind, MonitorDynamicSlot, MonitorDynamicState,
    WatchdogReport,
};
pub use store::{
    ApplyOutcome, BackendError, CompareSet, ComponentClaim, ComponentOwnership, Error,
    JournalPhase, OwnershipStatus, RecoveryOutcome, Store, TransactionInfo, WallpaperBackend,
    JOURNAL_FILE, JOURNAL_VERSION,
};

#[cfg(test)]
mod tests;
