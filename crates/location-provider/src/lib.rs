//! Windows system location for HarborDesk's weather panel.
//!
//! The public entry point is [`start`]: it is called from the click handler on
//! the thread that owns the visible foreground weather window, issues
//! `Geolocator.RequestAccessAsync` there, and returns immediately with a
//! [`Pending`] handle. The window timer then calls [`Pending::poll`], which
//! never blocks and never pumps the message queue. The consent request, the
//! sensor read, cancellation and both deadlines all stay on that one thread;
//! no background STA and no hidden window is created.
//!
//! What that buys and what it does not: the request is now issued from the
//! same apartment that owns the window the user clicked, which is the only
//! arrangement in which the platform can attribute consent UI to that window.
//! Whether Windows actually shows the dialog and what it returns is still
//! decided by the platform and is not asserted here.
//!
//! Capability boundary, stated so callers do not mistake it for a promise:
//! Windows decides whether to show the consent dialog for a desktop process.
//! If the platform returns `Unspecified` or refuses in a non-interactive
//! session, the typed error is reported and the selected manual place stays.
//! This crate does not simulate a grant, does not pre-fill a location, and
//! does not call the sensor from tests.

mod entry;
mod error;
mod fix;
#[cfg(any(windows, test))]
mod flight;
mod position;
mod session;

#[cfg(windows)]
mod winrt;

pub use error::Error;
pub use fix::GeoFix;
pub use session::{budgets, Poll};

#[cfg(windows)]
pub use winrt::{start, Pending};

/// Maximum wait for the one-time permission dialog / consent lookup.
pub const REQUEST_ACCESS_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);
/// Maximum wait for the first position after permission was granted.
pub const POSITION_BUDGET: std::time::Duration = std::time::Duration::from_secs(20);
/// Application wait budget from admission, inclusive of consent + sensor.
pub const TOTAL_BUDGET: std::time::Duration = std::time::Duration::from_secs(
    (REQUEST_ACCESS_BUDGET.as_secs() + POSITION_BUDGET.as_secs()) + 10,
);

/// One-shot system location decided by the new non-blocking state machine.
///
/// Kept for callers that cannot own a UI-thread session (for example a CLI
/// probe or a future tray action). It reports [`Error::AccessRequired`] on
/// Windows because it has no foreground window to pass to [`start`]; the
/// weather panel must use [`start`] instead. Callers that need a real fix on
/// Windows use [`start`] and poll it from their window thread.
pub fn locate_typed() -> Result<GeoFix, Error> {
    #[cfg(windows)]
    {
        Err(Error::AccessRequired)
    }
    #[cfg(not(windows))]
    {
        Err(Error::Unsupported)
    }
}

/// String variant of [`locate_typed`], retained for source compatibility.
pub fn locate() -> Result<GeoFix, String> {
    locate_typed().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windowless_entry_reports_access_required_and_never_pretends() {
        // No window exists here, so this must not create any WinRT object.
        let error = locate_typed().expect_err("a windowless call cannot consent");
        assert_eq!(error.code(), "access_required");
        assert!(error.to_string().contains("前台窗口"));
    }

    #[test]
    fn budgets_are_ordered_and_bounded() {
        let (request, position, total) = budgets();
        assert_eq!(request, REQUEST_ACCESS_BUDGET);
        assert_eq!(position, POSITION_BUDGET);
        assert!(total > request + position);
    }
}
