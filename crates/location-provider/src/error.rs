use std::fmt;

/// Why a system location read did not produce a fix.
///
/// The variants are the four refusal classes the product must show distinctly
/// (permission, service, no data, timeout), concurrent requests and platform faults.
/// Display text is stable, human-readable Chinese matching the rest of the
/// weather panel; matching logic should use the enum, never the text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// User, family policy, or group policy denied location for this app.
    PermissionDenied,
    /// Windows location service (`lfsvc`) is off or unavailable system-wide.
    LocationServiceDisabled,
    /// Permission is fine but no sensor/Wi-Fi/position source produced a fix.
    NoPosition,
    /// The application-level deadline expired before the OS answered.
    Timeout,
    /// The user dismissed the consent dialog or the request was cancelled.
    Cancelled,
    /// An earlier platform operation still owns the single location session.
    Busy,
    /// The first consent request must be started on the foreground window's
    /// UI thread; a background worker cannot supply that apartment.
    AccessRequired,
    /// The caller is not on the UI thread that owns the window it supplied.
    UiThreadRequired,
    /// This Windows build does not expose WinRT Geolocator at all.
    Unsupported,
    /// Unexpected HRESULT/Win32 failure. Carries a short diagnostic string.
    Platform(String),
}

impl Error {
    /// Stable machine tag used in tests and diagnostics. Never localized.
    pub fn code(&self) -> &'static str {
        match self {
            Error::PermissionDenied => "permission_denied",
            Error::LocationServiceDisabled => "location_service_disabled",
            Error::NoPosition => "no_position",
            Error::Timeout => "timeout",
            Error::Cancelled => "cancelled",
            Error::Busy => "busy",
            Error::AccessRequired => "access_required",
            Error::UiThreadRequired => "ui_thread_required",
            Error::Unsupported => "unsupported",
            Error::Platform(_) => "platform",
        }
    }

    /// Maps the WinRT `GeolocationAccessStatus` integer to an error.
    ///
    /// `Unspecified` (0) occurs when the request could not even be made (wrong
    /// apartment, app not foreground, activation failure); it is a platform
    /// fault, not a user denial. Keeping it distinct prevents false "denied"
    /// messaging when the real problem is one of those environmental cases.
    pub fn from_access_status(status: i32) -> Error {
        match status {
            1 => Error::Platform(
                "internal: access status Allowed passed to from_access_status".into(),
            ),
            2 => Error::PermissionDenied,
            0 => Error::Platform("位置权限请求未完成".into()),
            other => Error::Platform(format!("unknown GeolocationAccessStatus {other}")),
        }
    }

    /// Maps the WinRT `PositionStatus` integer to an error.
    ///
    /// `PositionStatus`: Ready=0, Initializing=1, NoData=2, Disabled=3,
    /// NotInitialized=4, NotAvailable=5. Only terminal states are mapped.
    /// `Initializing` and `NotInitialized` are transient on desktop: a fresh
    /// `Geolocator` reports NotInitialized until the first position request,
    /// so both must proceed to the async call rather than fail early.
    pub fn from_position_status(status: i32) -> Option<Error> {
        match status {
            2 => Some(Error::NoPosition),
            3 => Some(Error::LocationServiceDisabled),
            5 => Some(Error::Unsupported),
            _ => None,
        }
    }

    /// Maps a WinRT HRESULT to a classified error where the platform exposes a
    /// specific facility code, falling back to a formatted platform fault.
    ///
    /// `0x80070005` E_ACCESSDENIED — privacy switch refused the call.
    /// `0x80070490` ERROR_NOT_FOUND — no location provider registered.
    /// `0x80070426` ERROR_SERVICE_NOT_ACTIVE — location service stopped.
    /// `0x80070102` WAIT_TIMEOUT and `0x800705B4` ERROR_TIMEOUT.
    /// `0x8007001F` ERROR_GEN_FAILURE — sensor stack failure.
    /// `0x8000000E` E_ILLEGAL_METHOD_CALL — async op not finished (our bug).
    pub fn from_hresult(context: &str, hr: i32) -> Error {
        match hr as u32 {
            0x8007_0005 => Error::PermissionDenied,
            0x8007_0426 => Error::LocationServiceDisabled,
            0x8007_0490 => Error::NoPosition,
            0x8007_0102 | 0x8007_05B4 => Error::Timeout,
            other => Error::Platform(format!("{context} failed: HRESULT 0x{other:08X}")),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::PermissionDenied => f.write_str(
                "系统位置权限被拒绝，请在 Windows 的位置设置中检查桌面应用的位置访问权限",
            ),
            Error::LocationServiceDisabled => {
                f.write_str("Windows 定位服务未开启，请在 设置 > 隐私和安全性 > 位置 中打开")
            }
            Error::NoPosition => f.write_str("系统未提供可用位置，请稍后重试"),
            Error::Timeout => f.write_str("获取系统位置超时，请重试或手动选择地区"),
            Error::Cancelled => f.write_str("已取消系统位置请求，保留原地点"),
            Error::Busy => f.write_str("上一次系统定位仍在进行，请稍后重试或手动选择地区"),
            Error::AccessRequired => {
                f.write_str("需要先在天气面板前台窗口点击“使用系统位置”，完成 Windows 位置授权")
            }
            Error::UiThreadRequired => {
                f.write_str("Windows 位置授权只能由拥有天气窗口的前台 UI 线程发起")
            }
            Error::Unsupported => f.write_str("当前 Windows 版本不支持系统定位"),
            Error::Platform(detail) => write!(f, "系统定位失败：{detail}"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn access_status_mapping_is_exhaustive_for_known_values() {
        assert_eq!(Error::from_access_status(2), Error::PermissionDenied);
        assert!(matches!(Error::from_access_status(0), Error::Platform(_)));
        assert!(matches!(Error::from_access_status(1), Error::Platform(_)));
        assert!(matches!(Error::from_access_status(99), Error::Platform(_)));
    }

    #[test]
    fn position_status_mapping_keeps_transient_states_pollable() {
        assert_eq!(Error::from_position_status(0), None);
        assert_eq!(Error::from_position_status(1), None);
        assert_eq!(Error::from_position_status(2), Some(Error::NoPosition));
        assert_eq!(
            Error::from_position_status(3),
            Some(Error::LocationServiceDisabled)
        );
        assert_eq!(Error::from_position_status(4), None);
        assert_eq!(Error::from_position_status(5), Some(Error::Unsupported));
        assert_eq!(Error::from_position_status(77), None);
    }

    #[test]
    fn hresult_mapping_covers_the_four_product_classes() {
        assert_eq!(
            Error::from_hresult("GetGeopositionAsync", 0x8007_0005u32 as i32),
            Error::PermissionDenied
        );
        assert_eq!(
            Error::from_hresult("GetGeopositionAsync", 0x8007_0426u32 as i32),
            Error::LocationServiceDisabled
        );
        assert_eq!(
            Error::from_hresult("GetGeopositionAsync", 0x8007_0490u32 as i32),
            Error::NoPosition
        );
        assert_eq!(
            Error::from_hresult("GetGeopositionAsync", 0x8007_0102u32 as i32),
            Error::Timeout
        );
        assert_eq!(
            Error::from_hresult("GetGeopositionAsync", 0x8007_05B4u32 as i32),
            Error::Timeout
        );
        let other = Error::from_hresult("GetGeopositionAsync", 0x8000_4005u32 as i32);
        assert!(matches!(other, Error::Platform(_)));
        assert!(other.to_string().contains("0x80004005"));
    }

    #[test]
    fn codes_are_stable_and_unique() {
        let all = [
            Error::PermissionDenied,
            Error::LocationServiceDisabled,
            Error::NoPosition,
            Error::Timeout,
            Error::Cancelled,
            Error::Busy,
            Error::AccessRequired,
            Error::UiThreadRequired,
            Error::Unsupported,
            Error::Platform(String::new()),
        ];
        let mut codes: Vec<&str> = all.iter().map(Error::code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
    }

    #[test]
    fn display_never_leaks_raw_hresult_into_user_text_for_classified_errors() {
        for e in [
            Error::PermissionDenied,
            Error::LocationServiceDisabled,
            Error::NoPosition,
            Error::Timeout,
            Error::Cancelled,
            Error::Busy,
            Error::AccessRequired,
            Error::UiThreadRequired,
            Error::Unsupported,
        ] {
            let s = e.to_string();
            assert!(!s.contains("HRESULT"), "{s}");
            assert!(!s.contains("0x"), "{s}");
        }
    }
}
