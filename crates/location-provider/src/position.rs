//! Pure decision helpers kept out of the WinRT layer so they can be exercised
//! with fixtures. These functions never call the platform.

use crate::error::Error;

/// WinRT `PositionStatus` values, named for readability.
pub(crate) const POSITION_READY: i32 = 0;
pub(crate) const POSITION_INITIALIZING: i32 = 1;
pub(crate) const POSITION_NO_DATA: i32 = 2;
pub(crate) const POSITION_DISABLED: i32 = 3;
pub(crate) const POSITION_NOT_INITIALIZED: i32 = 4;
pub(crate) const POSITION_NOT_AVAILABLE: i32 = 5;

/// WinRT `AsyncStatus` values.
pub(crate) const ASYNC_STARTED: i32 = 0;
pub(crate) const ASYNC_COMPLETED: i32 = 1;
pub(crate) const ASYNC_CANCELED: i32 = 2;
pub(crate) const ASYNC_ERROR: i32 = 3;

/// Outcome of inspecting a geolocator status before starting a read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum StatusDecision {
    Proceed,
    Fail(Error),
}

/// Decides whether to proceed with `GetGeopositionAsync`.
///
/// `Ready` and `Initializing` both proceed: the async call itself blocks until
/// a fix exists, and initializing is the normal state right after service
/// start.
///
/// `NotInitialized` also proceeds. On Windows 10/11 a desktop (non-UWP)
/// `Geolocator` reports `NotInitialized` until the first position request
/// initializes the platform provider; treating it as fatal would reject every
/// first use. If the provider really cannot start, the subsequent async call
/// fails with `HRESULT_FROM_WIN32(ERROR_SERVICE_NOT_ACTIVE)` or
/// `E_ACCESSDENIED`, which maps to the correct product class.
pub(crate) fn decide(status: i32) -> StatusDecision {
    match status {
        POSITION_READY => StatusDecision::Proceed,
        POSITION_INITIALIZING => StatusDecision::Proceed,
        POSITION_NO_DATA => StatusDecision::Fail(Error::NoPosition),
        POSITION_DISABLED => StatusDecision::Fail(Error::LocationServiceDisabled),
        POSITION_NOT_INITIALIZED => StatusDecision::Proceed,
        POSITION_NOT_AVAILABLE => StatusDecision::Fail(Error::Unsupported),
        other => StatusDecision::Fail(Error::Platform(format!("unknown PositionStatus {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_and_initializing_proceed() {
        assert_eq!(decide(POSITION_READY), StatusDecision::Proceed);
        assert_eq!(decide(POSITION_INITIALIZING), StatusDecision::Proceed);
    }

    #[test]
    fn terminal_statuses_map_to_product_errors() {
        assert_eq!(
            decide(POSITION_NO_DATA),
            StatusDecision::Fail(Error::NoPosition)
        );
        assert_eq!(
            decide(POSITION_DISABLED),
            StatusDecision::Fail(Error::LocationServiceDisabled)
        );
        assert_eq!(
            decide(POSITION_NOT_AVAILABLE),
            StatusDecision::Fail(Error::Unsupported)
        );
        assert_eq!(decide(POSITION_NOT_INITIALIZED), StatusDecision::Proceed);
        assert!(matches!(
            decide(99),
            StatusDecision::Fail(Error::Platform(_))
        ));
    }

    #[test]
    fn async_status_values_match_winrt_metadata() {
        assert_eq!(
            [ASYNC_STARTED, ASYNC_COMPLETED, ASYNC_CANCELED, ASYNC_ERROR],
            [0, 1, 2, 3]
        );
    }
}
