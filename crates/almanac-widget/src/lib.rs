//! Native, keyboard-accessible offline almanac window for HarborDesk.

pub mod control_ids;
mod model;

#[cfg(windows)]
mod win32;

/// Run the almanac window initially showing today's local date.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run_today()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-almanac-widget requires a Windows native window".into())
    }
}

/// Run the almanac window initially showing the supplied `YYYY-MM-DD` date.
/// Invalid or unsupported dates are shown with an explicit in-window status.
pub fn run_date(date: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run_date(date)
    }
    #[cfg(not(windows))]
    {
        let _ = date;
        Err("harbor-almanac-widget requires a Windows native window".into())
    }
}

/// Check date handling, source formatting, and hidden native controls without
/// acquiring a profile lock or opening any user configuration.
pub fn self_check() -> Result<(), String> {
    model::self_check()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn pure_and_native_almanac_self_check() {
        crate::self_check().unwrap();
    }
}
