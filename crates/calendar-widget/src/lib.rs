//! Standalone, accessible Gregorian calendar widget for Windows.
//!
//! The reusable Gregorian date type is [`Date`]. The native launcher is
//! [`run`], while [`self_check`] exercises deterministic calendar behavior and
//! native child-control routing without showing a window or writing settings.

mod almanac_link;
mod board;
mod lunar;
mod preferences;
mod presentation;
pub mod schedule;
mod settings;
mod state;
#[cfg(windows)]
pub fn calendar48_check() -> Result<(), String> {
    win32::calendar48_check()
}
#[cfg(windows)]
pub fn calendar48_process(dir: &std::path::Path, seed: bool) -> Result<(), String> {
    win32::calendar48_process(dir, seed)
}

pub mod civil;
pub mod task_link;
pub use civil::Date;
pub use lunar::next as next_lunar_date;
pub use preferences::{BoardView, CalendarPreferences, CalendarTheme};
pub use state::{CalendarAction, CalendarState};

#[cfg(windows)]
mod win32;

/// Stable native control IDs for automation and integration tests.
pub mod control_ids {
    /// Previous-month button.
    pub const PREVIOUS_MONTH: u32 = 0x1101;
    /// Next-month button.
    pub const NEXT_MONTH: u32 = 0x1102;
    /// Select-local-today button.
    pub const TODAY: u32 = 0x1103;
    /// Month-and-year heading.
    pub const MONTH_TITLE: u32 = 0x1104;
    /// Readable selected-date/status static control.
    pub const STATUS: u32 = 0x1105;
    /// Keyboard-gesture hint.
    pub const KEY_HINT: u32 = 0x1106;
    /// Open the shared todo view for the selected date.
    pub const DAY_TODOS: u32 = 0x1107;
    /// Open the standalone almanac view for the selected date.
    pub const ALMANAC: u32 = 0x1108;
    /// Open the recurring-task view for the selected date.
    pub const RECURRING: u32 = 0x1109;
    /// Select the previous calendar theme.
    pub const THEME_PREVIOUS: u32 = 0x110a;
    /// Select the active calendar theme (native label/control).
    pub const THEME_NAME: u32 = 0x110b;
    /// Select the next calendar theme.
    pub const THEME_NEXT: u32 = 0x110c;
    /// Todo board view buttons.
    pub const VIEW_ALL: u32 = 0x1110;
    pub const VIEW_DAY: u32 = 0x1111;
    pub const VIEW_WEEK: u32 = 0x1112;
    pub const VIEW_MONTH: u32 = 0x1113;
    pub const THEME_HEADING: u32 = 0x1114;
    pub const THEME_DAY: u32 = 0x1115;
    pub const THEME_DETAIL: u32 = 0x1116;
    pub const BOARD_HEADING: u32 = 0x1117;
    pub const BOARD_ROWS: u32 = 0x1118;
    pub const SCHEDULE_NEW: u32 = 0x1130;
    pub const SCHEDULE_EDIT: u32 = 0x1131;
    pub const SCHEDULE_COMPLETE: u32 = 0x1132;
    pub const SCHEDULE_AXIS: u32 = 0x1133;
    /// Weekday heading controls follow the active theme's week origin.
    pub const WEEKDAY_FIRST: u32 = 0x1120;
    /// 42 consecutive day buttons, row-major using the active theme's week origin.
    pub const DAY_FIRST: u32 = 0x1200;
    /// Number of date buttons in the six-row month grid.
    pub const DAY_COUNT: usize = 42;
}

/// Open the standalone calendar window on the calling Windows thread.
/// The window closes normally and a subsequent invocation restores its
/// selected date, screen position, lock state, and scale.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-calendar-widget 需要 Windows 原生窗口环境".to_owned())
    }
}

/// Run local deterministic regression checks and, on Windows, hidden native
/// control checks. The check never updates the system date or writes user data.
pub fn self_check() -> Result<(), String> {
    state::self_check()?;
    settings::self_check()?;
    #[cfg(windows)]
    {
        win32::self_check()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn public_control_ids_are_unique_and_stable() {
        use std::collections::HashSet;
        let mut ids = HashSet::new();
        for id in [
            crate::control_ids::PREVIOUS_MONTH,
            crate::control_ids::NEXT_MONTH,
            crate::control_ids::TODAY,
            crate::control_ids::MONTH_TITLE,
            crate::control_ids::STATUS,
            crate::control_ids::KEY_HINT,
            crate::control_ids::DAY_TODOS,
            crate::control_ids::ALMANAC,
            crate::control_ids::RECURRING,
            crate::control_ids::THEME_PREVIOUS,
            crate::control_ids::THEME_NAME,
            crate::control_ids::THEME_NEXT,
            crate::control_ids::VIEW_ALL,
            crate::control_ids::VIEW_DAY,
            crate::control_ids::VIEW_WEEK,
            crate::control_ids::VIEW_MONTH,
            crate::control_ids::THEME_HEADING,
            crate::control_ids::THEME_DAY,
            crate::control_ids::THEME_DETAIL,
            crate::control_ids::BOARD_HEADING,
            crate::control_ids::BOARD_ROWS,
            crate::control_ids::SCHEDULE_NEW,
            crate::control_ids::SCHEDULE_EDIT,
            crate::control_ids::SCHEDULE_COMPLETE,
            crate::control_ids::SCHEDULE_AXIS,
        ] {
            assert!(ids.insert(id));
        }
        for id in crate::control_ids::WEEKDAY_FIRST..crate::control_ids::WEEKDAY_FIRST + 7 {
            assert!(ids.insert(id));
        }
        for id in crate::control_ids::DAY_FIRST
            ..crate::control_ids::DAY_FIRST + crate::control_ids::DAY_COUNT as u32
        {
            assert!(ids.insert(id));
        }
        assert_eq!(crate::control_ids::DAY_FIRST, 0x1200);
        assert_eq!(crate::control_ids::DAY_COUNT, 42);
    }

    #[test]
    fn local_self_check_covers_settings_and_native_controls() {
        crate::self_check().unwrap();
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
