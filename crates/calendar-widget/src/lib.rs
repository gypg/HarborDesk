//! Standalone, accessible Gregorian calendar widget for Windows.
//!
//! The reusable Gregorian date type is [`Date`]. The native launcher is
//! [`run`], while [`self_check`] exercises deterministic calendar behavior and
//! native child-control routing without showing a window or writing settings.

mod almanac_link;
mod settings;
mod state;

pub mod civil;
pub mod task_link;
pub use civil::Date;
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
    /// Monday-first weekday heading controls start here, in Monday-to-Sunday order.
    pub const WEEKDAY_FIRST: u32 = 0x1120;
    /// 42 consecutive day buttons start here, row-major in Monday-first order.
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
