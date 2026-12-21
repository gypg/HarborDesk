//! User-operated static wallpaper preview and restoration window.
//!
//! The original desktop state and transaction ownership are persisted by
//! `harbor-wallpaper-core`. Merely opening the panel or selecting an image is
//! read-only; only the explicit Apply Preview action invokes backend setters.

mod panel;
mod self_check;

#[cfg(windows)]
mod win32;
#[cfg(all(windows, test))]
mod test_thread;

pub use panel::{Panel, PanelStatus};

/// Stable native class name for Dock activation and UI acceptance.
pub const WINDOW_CLASS: &str = "HarborDesk.WallpaperPanel.v1";

/// Stable Win32 child control identifiers.
pub mod control_ids {
    pub const STATUS: u32 = 5901;
    pub const SELECTED_IMAGE: u32 = 5902;
    pub const CHOOSE_IMAGE: u32 = 5903;
    pub const APPLY_PREVIEW: u32 = 5904;
    pub const RESTORE: u32 = 5905;
    pub const CLOSE: u32 = 5906;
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

/// Exercise the panel lifecycle with an injected in-memory backend and an
/// isolated temporary profile. On Windows this also drives hidden real Win32
/// controls; no real desktop backend is constructed by this function.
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
        #[cfg(windows)]
        crate::test_thread::prepare_registered().unwrap();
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
            ],
            [5901, 5902, 5903, 5904, 5905, 5906]
        );
    }
}
