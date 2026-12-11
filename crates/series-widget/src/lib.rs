//! Native editor for the sidecar task-series rules.

pub mod control_ids;
mod model;

#[cfg(windows)]
mod win32;

/// Open the task-series editor for the local calendar date.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run_today()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-series-widget requires a Windows native window".into())
    }
}

/// Open the task-series editor for one strict `YYYY-MM-DD` date.
pub fn run_date(date: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run_date(date)
    }
    #[cfg(not(windows))]
    {
        let _ = date;
        Err("harbor-series-widget requires a Windows native window".into())
    }
}

/// Run deterministic validation without acquiring an instance lock or touching
/// the user's profile directory.
pub fn self_check() -> Result<(), String> {
    model::self_check()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn public_self_check_is_deterministic() {
        crate::self_check().unwrap();
    }
}
