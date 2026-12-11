//! Manual, bounded candidate checks. Construction never starts a request.
//!
//! The worker owns no HWND: the native UI polls a per-request channel only
//! while checking. Closing cancels the request and drops its receiver.

#[cfg(windows)]
mod http;
mod model;
#[cfg(any(windows, test))]
mod response;
#[cfg(windows)]
mod win32;

pub use harbor_update_catalog::{Assessment, Offer};
pub use model::{
    CheckError, CheckState, Controller, FetchContext, LastSuccess, LinkKind, LinkOpener, OpenError,
    Transport, TransportError, CHECK_TIMEOUT,
};

pub const CATALOG_URL: &str = "https://raw.githubusercontent.com/gypg/HarborDesk/feature/night9-edge-search/docs/update-catalog.json";
pub const WINDOW_CLASS: &str = "HarborDesk.UpdatePanel.v1";

/// Stable native IDs, also used by the hidden control check.
pub mod controls {
    pub const CURRENT: i32 = 4601;
    pub const STATUS: i32 = 4602;
    pub const CHECK: i32 = 4603;
    pub const LAST_SUCCESS: i32 = 4604;
    pub const DETAILS: i32 = 4605;
    pub const PORTABLE: i32 = 4606;
    pub const SOURCE: i32 = 4607;
    pub const CHECKSUMS: i32 = 4608;
    pub const LINK_STATUS: i32 = 4609;
}

/// Opens the native panel without activating it. Only the Check button starts
/// HTTPS; only a download-link button asks the shell to open its validated URL.
pub fn run(current_version: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run(current_version)
    }
    #[cfg(not(windows))]
    {
        let _ = current_version;
        Err("harbor-update-panel requires Windows".to_owned())
    }
}

/// Runs native controls hidden with synthetic catalogs and injected ports.
/// No network request, browser or visible window is started by this check.
pub fn self_check() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::self_check()
    }
    #[cfg(not(windows))]
    {
        Err("native update panel self-check requires Windows".to_owned())
    }
}
