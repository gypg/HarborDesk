//! ONL-01..03: isolated native account service. No existing account stores are opened.
pub mod api;
pub mod avatar;
pub mod callback;
pub mod config;
pub mod crypto;
pub mod error;
pub mod http;
pub mod protocol;
pub mod service;
pub mod storage;
pub mod strict_json;

pub use api::PlatformProbe;
pub use config::Config;
pub use error::{Error, Result};
pub use service::{Account, Profile, Snapshot, Status};
pub use storage::Store;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
#[path = "../../../tools/account44-qa/test_root.rs"]
pub(crate) mod test_root;
