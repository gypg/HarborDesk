//! Grouped, explicit next-launch settings backed by the existing product stores.
mod model;
mod profile;
pub mod host;
#[cfg(windows)]
mod win32;

pub use harbor_dock_appearance::Preset;
pub use harbor_dock_startup::Mode;
pub use harbor_widget_layout::{Prefs, SCALES};
pub use model::{Controller, Group};
pub use profile::{Component, Profile, COMPONENTS};
pub use harbor_widget_style::runtime::Identity;

pub const WINDOW_CLASS: &str = "HarborDesk.SettingsPanel.v1";

/// Stable IDs. Each save/refresh/cancel acts on its own group.
pub mod controls {
    pub const MODE: i32 = 6800;
    pub const SAVE_MODE: i32 = 6801;
    pub const REFRESH_MODE: i32 = 6802;
    pub const CANCEL_MODE: i32 = 6803;
    pub const MODE_STATUS: i32 = 6804;
    pub const MATERIAL: i32 = 6810;
    pub const SAVE_MATERIAL: i32 = 6811;
    pub const REFRESH_MATERIAL: i32 = 6812;
    pub const CANCEL_MATERIAL: i32 = 6813;
    pub const MATERIAL_STATUS: i32 = 6814;
    pub const COMPONENT: i32 = 6820;
    pub const DATE: i32 = 6821;
    pub const READ_COMPONENT: i32 = 6822;
    pub const LOCKED: i32 = 6823;
    pub const SCALE: i32 = 6824;
    pub const SAVE_LAYOUT: i32 = 6825;
    pub const REFRESH_LAYOUT: i32 = 6826;
    pub const CANCEL_LAYOUT: i32 = 6827;
    pub const LAYOUT_STATUS: i32 = 6828;
    pub const CLOSE: i32 = 6830;
    pub const HELP: i32 = 6831;
    pub const APP_SETTINGS: i32 = 6832;
}

/// Interactive entry point. Resolves the current user's LOCALAPPDATA only here.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    return win32::run();
    #[cfg(not(windows))]
    Err("统一设置面板需要 Windows。".into())
}

/// Native controls on a never-activated private desktop and an owned temp profile.
/// Does not open the interactive user's settings or apply live product changes.
pub fn self_check() -> Result<(), String> {
    #[cfg(windows)]
    return win32::verification::exercise();
    #[cfg(not(windows))]
    Err("原生设置面板自检需要 Windows。".into())
}

#[cfg(test)]
mod tests;
