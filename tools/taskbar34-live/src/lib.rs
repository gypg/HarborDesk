//! Standalone product panel and a bit-scoped, durable AppBar transaction.
//! No setter is called by constructing the panel, reading state, or reopening
//! an interrupted transaction. `run_product` owns an independent message pump.
pub mod core;
pub mod guarded;
#[cfg(feature = "test-shell")]
pub mod injected;
pub mod journal;
#[cfg(windows)]
pub mod native;
pub mod paths;
#[cfg(windows)]
pub mod system;

pub use core::{Controller, Error, Identity, Journal, Outcome, Phase, Record, Shell, Snapshot};

#[cfg(windows)]
pub fn run_product() -> Result<(), String> {
    let (shell, journal, lock) = system::open_product().map_err(|e| e.to_string())?;
    let controller = Controller::open(shell, journal);
    native::run(controller, lock, None, false)
        .map(|_| ())
        .map_err(|e| e.to_string())
}
