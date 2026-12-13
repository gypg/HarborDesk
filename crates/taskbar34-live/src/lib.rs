//! Standalone product panel and a bit-scoped, durable AppBar transaction.
//! Default-off policy panel, legacy opt-in preview, and separate v1 recovery.
//! Saved enabled policy is consumed on startup; `run_product` owns a message pump.
pub mod core;
pub mod guarded;
#[cfg(windows)]
pub mod context;
pub mod journal;
#[cfg(windows)]
pub mod native;
pub mod paths;
#[cfg(windows)]
pub mod system;

pub use core::{Controller, Error, Identity, Journal, Outcome, Phase, Record, Shell, Snapshot};

#[cfg(windows)]
pub fn run_legacy_product() -> Result<(), String> {
    let (shell, journal, lock) = system::open_product().map_err(|e| e.to_string())?;
    let controller = Controller::open(shell, journal);
    native::run(controller, lock, None, false)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub mod policy;
#[cfg(windows)]
pub mod policy_native;
#[cfg(windows)]
pub mod policy_window;
#[cfg(windows)]
pub mod core_process;

#[cfg(windows)]
pub fn run_product()->Result<(),String>{policy_window::run_product()}

#[cfg(windows)]
pub mod qa;

#[cfg(windows)]
pub mod guardian;
