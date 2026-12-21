//! Read-only native Windows panel for the Shell document lists supplied by the
//! caller.  The panel never reads browser history and never starts a browser.

mod model;

#[cfg(windows)]
mod win32;

#[cfg(windows)]
pub mod closed;

pub use harbor_edge_destinations::{
    ClosedTabsAvailability, Destination, EdgeDestinationSnapshot, ListKind, ListResult,
};

/// Stable class name used by the Dock child process.
pub const WINDOW_CLASS: &str = "HarborDesk.EdgeDocumentPanel.v1";

/// Stable native child-control identifiers.
pub mod control_ids {
    pub const RECENT_LABEL: u32 = 6010;
    pub const FREQUENT_LABEL: u32 = 6011;
    pub const STATUS: u32 = 6001;
    pub const RECENT_LIST: u32 = 6002;
    pub const FREQUENT_LIST: u32 = 6003;
    pub const OPEN: u32 = 6004;
    pub const CLOSE: u32 = 6005;
    pub const CLOSED_TABS_STATUS: u32 = 6006;
}

/// Run the visible panel.  `open` remains the only operation that can act on
/// a selected destination; the panel itself does not launch anything.
pub fn run(
    label: &str,
    snapshot: EdgeDestinationSnapshot,
    open: impl FnMut(&Destination) -> Result<(), String> + 'static,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run(label, snapshot, open)
    }
    #[cfg(not(windows))]
    {
        let _ = (label, snapshot, open);
        Err("harbor-edge-document-panel requires a Windows native window".into())
    }
}

/// Exercise the presentation model and, on Windows, hidden real controls.
pub fn self_check() -> Result<(), String> {
    model::self_check()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_contract_is_stable() {
        assert_eq!(WINDOW_CLASS, "HarborDesk.EdgeDocumentPanel.v1");
        assert_eq!(control_ids::RECENT_LABEL, 6010);
        assert_eq!(control_ids::FREQUENT_LABEL, 6011);
        assert_eq!(control_ids::STATUS, 6001);
        assert_eq!(control_ids::RECENT_LIST, 6002);
        assert_eq!(control_ids::FREQUENT_LIST, 6003);
        assert_eq!(control_ids::OPEN, 6004);
        assert_eq!(control_ids::CLOSE, 6005);
        assert_eq!(control_ids::CLOSED_TABS_STATUS, 6006);
    }

    #[test]
    fn self_check_is_available_offline() {
        self_check().unwrap();
    }
}
