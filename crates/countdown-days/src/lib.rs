//! Native countdown-days panel: recurring solar/lunar holidays and anniversaries.
//!
//! The date arithmetic is deliberately delegated to
//! [`harbor_calendar_widget::Date`]. The native layer samples the local civil
//! date and displays each event as remaining, today, or passed; it never turns
//! a date difference into seconds.

mod lunar;
mod model;
mod store;

#[cfg(windows)]
mod win32;

pub use model::{
    format_date, format_status, parse_date, CountMode, DateStatus, Document, Event, EventOptions,
    Milestone, Preset, Reading,
};
pub use store::{directory, Store};

/// Stable child-control IDs used by UI automation and the native panel.
pub mod control_ids {
    /// Event list. Selected row controls the edit fields.
    pub const EVENT_LIST: u32 = 4800;
    /// Event title edit field.
    pub const TITLE_EDIT: u32 = 4801;
    /// Gregorian date edit field in `YYYY-MM-DD` form.
    pub const DATE_EDIT: u32 = 4802;
    /// Create a new event from the edit fields.
    pub const ADD: u32 = 4803;
    /// Save edits for the selected event.
    pub const SAVE: u32 = 4804;
    /// Delete the selected event.
    pub const DELETE: u32 = 4805;
    /// Current operation/read-only/error status.
    pub const STATUS: u32 = 4806;
    /// Keyboard gesture hint.
    pub const KEY_HINT: u32 = 4807;
    /// Event-list heading used by UI automation.
    pub const EVENTS_LABEL: u32 = 4808;
    /// Title-field label.
    pub const TITLE_LABEL: u32 = 4809;
    /// Date-field label.
    pub const DATE_LABEL: u32 = 4810;
    /// Original eight day presets (native dropdown).
    pub const PRESET: u32 = 4811;
    pub const PRESET_LABEL: u32 = 4812;
    /// Count down or count up (native dropdown).
    pub const MODE: u32 = 4813;
    pub const MODE_LABEL: u32 = 4814;
    /// Repeat a custom countdown every year (native checkbox).
    pub const YEARLY: u32 = 4815;
    /// Live resolved date and next hundred-day milestone.
    pub const READING: u32 = 4816;
}

/// The stable top-level Win32 class name.
pub const WINDOW_CLASS: &str = "HarborDesk.CountdownDays.v1";

/// Open the standalone panel on the calling Windows thread.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-countdown-days 需要 Windows 原生窗口环境".to_owned())
    }
}

/// Run deterministic model/storage checks and, on Windows, a hidden native
/// control smoke check. The check does not modify the user's configuration.
pub fn self_check() -> Result<(), String> {
    model::self_check()?;
    store::self_check()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::control_ids;
    use std::collections::HashSet;

    #[test]
    fn public_control_ids_are_unique_and_stable() {
        let ids = [
            control_ids::EVENT_LIST,
            control_ids::TITLE_EDIT,
            control_ids::DATE_EDIT,
            control_ids::ADD,
            control_ids::SAVE,
            control_ids::DELETE,
            control_ids::STATUS,
            control_ids::KEY_HINT,
            control_ids::EVENTS_LABEL,
            control_ids::TITLE_LABEL,
            control_ids::DATE_LABEL,
            control_ids::PRESET,
            control_ids::PRESET_LABEL,
            control_ids::MODE,
            control_ids::MODE_LABEL,
            control_ids::YEARLY,
            control_ids::READING,
        ];
        let unique: HashSet<_> = ids.into_iter().collect();
        assert_eq!(unique.len(), ids.len());
        assert_eq!(ids[0], 4800);
        assert_eq!(ids[7], 4807);
    }

    #[test]
    fn public_self_check_passes() {
        crate::self_check().expect("standalone countdown-days self-check");
    }
}

/// Restore only an explicitly enabled style-sidecar instance. Missing/disabled
/// records leave the component stopped; explicit `run` always opens it.
pub fn run_restored() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::style42_run_restored()
    }
    #[cfg(not(windows))]
    {
        Err("需要 Windows 原生窗口".into())
    }
}

/// Hidden .42 material, lifecycle, recovery and legacy-byte regression matrix.
pub fn style42_check() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::style42_check()
    }
    #[cfg(not(windows))]
    {
        Err("需要 Windows 原生窗口".into())
    }
}
