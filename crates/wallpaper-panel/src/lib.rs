//! User-operated multi-monitor static, dynamic, and video wallpaper panel
//! with catalog, favorites, history, D15 policy integration, and crash/Explorer recovery.
//!
//! The original desktop state and transaction ownership are persisted by
//! `harbor-wallpaper-core`. Merely opening the panel or selecting media is
//! read-only; only explicit apply actions modify the desktop or dynamic layer.

mod panel;
mod self_check;

#[cfg(windows)]
mod win32;

pub use panel::{CatalogTab, ListEntryView, MonitorTarget, Panel, PanelStatus, SelectedMedia};

/// Stable native class name for Dock activation and UI acceptance.
pub const WINDOW_CLASS: &str = "HarborDesk.WallpaperPanel.v1";

/// Stable Win32 child control identifiers.
/// `5901..=5906` preserve the original preview/restore contract; `5907..=5918`
/// expose D12 per-monitor, dynamic/video, catalog, favorites, history, and recovery controls.
pub mod control_ids {
    pub const STATUS: u32 = 5901;
    pub const SELECTED_IMAGE: u32 = 5902;
    pub const CHOOSE_IMAGE: u32 = 5903;
    pub const APPLY_PREVIEW: u32 = 5904;
    pub const RESTORE: u32 = 5905;
    pub const CLOSE: u32 = 5906;
    pub const TARGET_MONITOR: u32 = 5907;
    pub const APPLY_THIS_MONITOR: u32 = 5908;
    pub const CHOOSE_VIDEO: u32 = 5909;
    pub const PAUSE_RESUME_DYNAMIC: u32 = 5910;
    pub const CATALOG_LIST: u32 = 5911;
    pub const TAB_CATALOG: u32 = 5912;
    pub const TAB_FAVORITES: u32 = 5913;
    pub const TAB_HISTORY: u32 = 5914;
    pub const TOGGLE_FAVORITE: u32 = 5915;
    pub const REFRESH_CATALOG: u32 = 5916;
    pub const POLICY_BADGE: u32 = 5917;
    pub const RECOVER_DYNAMIC: u32 = 5918;
}

/// Run the visible, user-operated wallpaper panel until it closes.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-wallpaper-panel requires a Windows native window".into())
    }
}

/// Exercise the panel lifecycle with injected isolated backends and temporary
/// profiles. On Windows this also drives hidden real Win32 controls and an
/// isolated dynamic rendering surface; no real desktop wallpaper or WorkerW is modified.
pub fn self_check() -> Result<(), String> {
    self_check::run()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn isolated_panel_self_check() {
        super::self_check().unwrap();
    }

    #[test]
    fn window_contract_and_controls_are_stable() {
        assert_eq!(super::WINDOW_CLASS, "HarborDesk.WallpaperPanel.v1");
        assert_eq!(
            [
                super::control_ids::STATUS,
                super::control_ids::SELECTED_IMAGE,
                super::control_ids::CHOOSE_IMAGE,
                super::control_ids::APPLY_PREVIEW,
                super::control_ids::RESTORE,
                super::control_ids::CLOSE,
                super::control_ids::TARGET_MONITOR,
                super::control_ids::APPLY_THIS_MONITOR,
                super::control_ids::CHOOSE_VIDEO,
                super::control_ids::PAUSE_RESUME_DYNAMIC,
                super::control_ids::CATALOG_LIST,
                super::control_ids::TAB_CATALOG,
                super::control_ids::TAB_FAVORITES,
                super::control_ids::TAB_HISTORY,
                super::control_ids::TOGGLE_FAVORITE,
                super::control_ids::REFRESH_CATALOG,
                super::control_ids::POLICY_BADGE,
                super::control_ids::RECOVER_DYNAMIC,
            ],
            [
                5901, 5902, 5903, 5904, 5905, 5906, 5907, 5908, 5909, 5910, 5911, 5912, 5913,
                5914, 5915, 5916, 5917, 5918,
            ]
        );
    }
}
