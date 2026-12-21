//! Versioned appearance sidecars. Feature data and legacy layout files remain
//! owned by their feature; this crate never opens or rewrites those files.
mod model;
pub mod optics;
pub mod runtime;
mod store;
pub use model::*;
pub use store::{Store, FILE_NAME};
#[cfg(windows)]
pub mod native;
