//! Transactional, bit-scoped temporary taskbar preview. The shipping experiment's
//! native Shell adapter is read-only; all mutation evidence uses FileBackend.
pub mod core;
pub mod isolated;
pub mod journal;
#[cfg(windows)]
pub mod native;
#[cfg(windows)]
pub mod system_read;

pub use core::{Backend, Controller, Error, Journal, Outcome, Record, Snapshot, ABS_AUTOHIDE};
