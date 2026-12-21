//! Bounded candidate checks, preference-driven reminders and explicit verified
//! download/installation. Controller construction never starts a request.
//!
//! The worker owns no HWND: the native UI polls a per-request channel only
//! while checking. Closing cancels the request and drops its receiver.

pub mod download;
#[cfg(windows)]
mod http;
#[cfg(all(windows, feature = "qa-loopback"))]
pub mod loopback_qa;
mod model;
pub mod reminders;
#[cfg(any(windows, test))]
mod response;
#[cfg(windows)]
pub mod session;
#[cfg(windows)]
mod win32;

pub use harbor_update_catalog::{Assessment, Offer};
pub use model::{
    CheckError, CheckState, Controller, FetchContext, LastSuccess, LinkKind, LinkOpener, OpenError,
    Transport, TransportError, CHECK_TIMEOUT,
};

pub const CATALOG_URL: &str = "https://raw.githubusercontent.com/gypg/HarborDesk/feature/night9-edge-search/docs/update-catalog.json";
pub const WINDOW_CLASS: &str = "HarborDesk.UpdatePanel.v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicCheckReport {
    pub url: String,
    pub current_version: String,
    pub status: String,
    pub latest_version: Option<String>,
    pub detail: String,
}

/// Performs a single read-only public HTTPS catalog reachability and schema check
/// using the native WinHTTP transport (TLS 1.2+, strict host/header/size limits).
/// Never writes local state, never downloads packages, and never opens a window.
pub fn check_public_catalog(
    current_version: &str,
    timeout: std::time::Duration,
) -> Result<PublicCheckReport, String> {
    #[cfg(windows)]
    {
        let transport = http::WinHttp;
        let ctx = FetchContext::new(timeout);
        let bytes = transport
            .fetch(&ctx)
            .map_err(|e| format!("公网目录拉取失败：{e}"))?;
        let catalog = harbor_update_catalog::Catalog::parse(&bytes)
            .map_err(|e| format!("公网目录校验失败：{e}"))?;
        let current = harbor_update_catalog::Version::parse(current_version)
            .map_err(|e| format!("当前版本号格式无效：{e}"))?;
        let latest_str = catalog.version().to_string();
        let (status, detail) = match catalog.assess(&current) {
            Assessment::Same => (
                "current".to_owned(),
                format!("已是最新版本（目录最新 {latest_str}）"),
            ),
            Assessment::Older => (
                "ahead".to_owned(),
                format!("当前版本高于公网目录（目录最新 {latest_str}）"),
            ),
            Assessment::Newer(offer) => (
                "available".to_owned(),
                format!(
                    "发现可验证候选版本 {}（SHA-256 {}…）",
                    offer.version(),
                    &offer.portable().sha256()[..12.min(offer.portable().sha256().len())]
                ),
            ),
        };
        Ok(PublicCheckReport {
            url: CATALOG_URL.to_owned(),
            current_version: current_version.to_owned(),
            status,
            latest_version: Some(latest_str),
            detail,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (current_version, timeout);
        Err("public update check requires Windows".to_owned())
    }
}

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
    pub const DOWNLOAD: i32 = 4610;
    pub const CANCEL: i32 = 4611;
    pub const INSTALL: i32 = 4612;
    pub const REMINDER_STATUS: i32 = 4613;
    pub const DOWNLOAD_STATUS: i32 = 4614;
}

/// Opens the native panel without activating it and starts its automatic
/// reminder session. Download, install and shell links require explicit actions.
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
/// Also verifies the full Dock host-lifetime update reminder session on an
/// isolated private desktop. No network request, browser or visible window on
/// the interactive desktop is started by this check.
pub fn self_check() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::self_check()?;
        session::self_check()
    }
    #[cfg(not(windows))]
    {
        Err("native update panel self-check requires Windows".to_owned())
    }
}
