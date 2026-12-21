#![cfg(windows)]
//! Resolve a local browser executable or Windows shortcut. `layout` stores an
//! ordered list of items; the three-slot helpers below read the legacy v1 format.
//!
//! Browser identifiers (not visual positions): Edge = 0, Chrome = 1, Firefox = 2.

mod config;
mod json;
mod win;

pub mod layout;
pub mod sessions;
pub mod bridge;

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

/// Revalidate an already chosen executable and its exact profile arguments.
pub fn validate_pin(slot: usize, pin: &Pin) -> Result<(), String> {
    let (browser, _) = win::validate_stored_pin_for_slot(&pin.path, slot)?;
    win::validate_args_for_browser(browser, &pin.args, "浏览器绑定")
}
