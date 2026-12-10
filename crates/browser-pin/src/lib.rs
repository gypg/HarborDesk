#![cfg(windows)]
//! Resolve a local browser executable or Windows shortcut. `layout` stores an
//! ordered list of items; the three-slot helpers below read the legacy v1 format.
//!
//! Browser identifiers (not visual positions): Edge = 0, Chrome = 1, Firefox = 2.

mod config;
mod json;
mod win;

pub mod layout;

use std::path::{Path, PathBuf};

/// A browser executable and the exact argv that should follow it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub path: PathBuf,
    pub args: Vec<String>,
}

/// Resolve one dropped path. Only local regular browser executables or `.lnk`
/// files pointing at them are accepted. The returned index is the browser code:
/// Edge = 0, Chrome = 1, Firefox = 2.
pub fn resolve_drop(input: &Path) -> Result<(usize, Pin), String> {
    win::resolve_drop(input)
}

/// Load `dock-pins.json` from `dir`. A missing file yields three empty slots.
pub fn load(dir: &Path) -> Result<[Option<Pin>; 3], String> {
    config::load(dir)
}

/// Validate and atomically write `dock-pins.json` into `dir`.
pub fn save(dir: &Path, slots: &[Option<Pin>; 3]) -> Result<(), String> {
    config::save(dir, slots)
}
