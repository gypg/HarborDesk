//! Windows `IDesktopWallpaper` adapter for `harbor-wallpaper-core`.
//!
//! Compare-before-write checks the live value immediately before each setter
//! call. The Windows API does not expose an atomic compare-and-set operation;
//! another desktop writer can still race between that read and the setter.

use harbor_wallpaper_core::{
    validate_local_windows_path, BackendError, CompareSet, DesktopState, MonitorWallpaper,
    WallpaperBackend,
};
use std::fmt;

const MAX_DISPLAY_TARGETS: usize = 64;

#[cfg(windows)]
mod native;

#[cfg(windows)]
pub use native::ComDesktopWallpaper;

/// Coarse failure classes returned by the COM boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    AccessDenied,
    ApartmentUnavailable,
    ClassUnavailable,
    Disconnected,
    InvalidArgument,
    InvalidState,
    NotFound,
    OutOfMemory,
    TopologyChanged,
    UnsupportedOperation,
    UnsupportedPlatform,
    MalformedResponse,
    Other,
}

/// A privacy-safe error from the injectable COM facade.
///
/// Errors deliberately omit wallpaper paths and monitor identifiers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FacadeError {
    pub kind: ErrorKind,
    pub hresult: Option<i32>,
}

impl FacadeError {
    pub const fn new(kind: ErrorKind) -> Self {
        Self {
            kind,
            hresult: None,
        }
    }

    pub const fn with_hresult(kind: ErrorKind, hresult: i32) -> Self {
        Self {
            kind,
            hresult: Some(hresult),
        }
    }
}

impl fmt::Display for FacadeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.hresult {
            Some(hr) => write!(f, "{:?}:HRESULT=0x{:08X}", self.kind, hr as u32),
            None => write!(f, "{:?}", self.kind),
        }
    }
}

impl std::error::Error for FacadeError {}

/// Injectable boundary for `IDesktopWallpaper`; tests use an in-memory facade.
///
/// Implementations return owned strings so COM-allocated buffers are released
/// inside the native facade and never escape this boundary.
pub trait DesktopWallpaperFacade {
    fn monitor_count(&mut self) -> Result<u32, FacadeError>;
    fn monitor_id(&mut self, index: u32) -> Result<String, FacadeError>;
    fn monitor_wallpaper(&mut self, monitor_id: &str) -> Result<Option<String>, FacadeError>;
    fn placement(&mut self) -> Result<u32, FacadeError>;
    fn set_monitor_wallpaper(
        &mut self,
        monitor_id: &str,
        path: Option<&str>,
    ) -> Result<SetterResult, FacadeError>;
    fn set_placement(&mut self, placement: u32) -> Result<SetterResult, FacadeError>;
}

/// Result of one explicit facade setter call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SetterResult {
    Applied,
    AlreadyDesired,
}

/// Result of a deliberately read-only local capability probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelfCheck {
    /// Number of active display targets reported by `IDesktopWallpaper`.
    pub monitor_count: u32,
    /// The acquired interface exposes per-monitor wallpaper methods.
    pub per_monitor_wallpaper_api: bool,
    /// The acquired interface exposes global placement methods.
    pub global_placement_api: bool,
}

/// Core-trait adapter backed by a replaceable `IDesktopWallpaper` facade.
pub struct WindowsWallpaperBackend<F> {
    facade: F,
}

impl<F: DesktopWallpaperFacade> WindowsWallpaperBackend<F> {
    /// Build an adapter around a caller-provided facade.
    pub fn with_facade(facade: F) -> Self {
        Self { facade }
    }

    /// Probe the interface and active display count without reading wallpaper
    /// paths or display identifiers and without invoking any setter.
    pub fn self_check(&mut self) -> Result<SelfCheck, FacadeError> {
        Ok(SelfCheck {
            monitor_count: self.facade.monitor_count()?,
            per_monitor_wallpaper_api: true,
            global_placement_api: true,
        })
    }

    /// Return the injected facade, primarily useful to test harnesses.
    pub fn into_facade(self) -> F {
        self.facade
    }
}

#[cfg(windows)]
impl WindowsWallpaperBackend<ComDesktopWallpaper> {
    /// Acquire the Windows desktop-wallpaper COM object on the calling thread.
    pub fn connect() -> Result<Self, FacadeError> {
        Ok(Self::with_facade(ComDesktopWallpaper::connect()?))
    }
}

#[cfg(not(windows))]
impl WindowsWallpaperBackend<()> {
    /// This adapter requires Windows COM.
    pub fn connect() -> Result<Self, FacadeError> {
        Err(FacadeError::new(ErrorKind::UnsupportedPlatform))
    }
}

impl<F: DesktopWallpaperFacade> WallpaperBackend for WindowsWallpaperBackend<F> {
    fn snapshot(&mut self) -> Result<DesktopState, BackendError> {
        let ids_before = enumerate_monitor_ids(&mut self.facade).map_err(backend_error)?;
        let mut monitors = Vec::with_capacity(ids_before.len());
        for monitor_id in &ids_before {
            let path = self
                .facade
                .monitor_wallpaper(monitor_id)
                .map_err(backend_error)?;
            monitors.push(MonitorWallpaper::new(
                monitor_id.clone(),
                path.filter(|value| !value.is_empty()),
            ));
        }
        let placement = self.facade.placement().map_err(backend_error)?;
        let state = DesktopState::new(placement, monitors)
            .map_err(|_| backend_error(FacadeError::new(ErrorKind::InvalidState)))?;

        // Enumeration and reads span multiple COM calls. Compare the complete
        // identity set, not just its count, to catch same-count hot-plug swaps.
        let ids_after = enumerate_monitor_ids(&mut self.facade).map_err(backend_error)?;
        if ids_before != ids_after {
            return Err(backend_error(FacadeError::new(ErrorKind::TopologyChanged)));
        }
        Ok(state)
    }

    fn compare_exchange_monitor(
        &mut self,
        monitor_id: &str,
        expected: &Option<String>,
        desired: &Option<String>,
    ) -> Result<CompareSet, BackendError> {
        if monitor_id.is_empty()
            || monitor_id.chars().count() > 2048
            || monitor_id.chars().any(char::is_control)
        {
            return Err(backend_error(FacadeError::new(ErrorKind::InvalidArgument)));
        }
        if let Some(path) = expected {
            validate_local_windows_path(path)
                .map_err(|_| backend_error(FacadeError::new(ErrorKind::InvalidArgument)))?;
        }
        if let Some(path) = desired {
            validate_local_windows_path(path)
                .map_err(|_| backend_error(FacadeError::new(ErrorKind::InvalidArgument)))?;
        }

        let current = match read_monitor(&mut self.facade, monitor_id) {
            Ok(path) => path,
            Err(error)
                if matches!(error.kind, ErrorKind::NotFound | ErrorKind::TopologyChanged) =>
            {
                return Ok(CompareSet::Conflict)
            }
            Err(error) => return Err(backend_error(error)),
        };
        if &current == desired {
            return Ok(CompareSet::AlreadyDesired);
        }
        if &current != expected {
            return Ok(CompareSet::Conflict);
        }

        // One explicit setter call, after the live-value comparison above.
        // This is best-effort compare-before-write, not an OS-atomic CAS.
        match self
            .facade
            .set_monitor_wallpaper(monitor_id, desired.as_deref())
            .map_err(backend_error)?
        {
            SetterResult::Applied => Ok(CompareSet::Changed),
            SetterResult::AlreadyDesired => Ok(CompareSet::AlreadyDesired),
        }
    }

    fn compare_exchange_placement(
        &mut self,
        expected: u32,
        desired: u32,
    ) -> Result<CompareSet, BackendError> {
        if desired > 5 {
            return Err(backend_error(FacadeError::new(ErrorKind::InvalidArgument)));
        }
        let current = self.facade.placement().map_err(backend_error)?;
        if current == desired {
            return Ok(CompareSet::AlreadyDesired);
        }
        if current != expected {
            return Ok(CompareSet::Conflict);
        }

        // One explicit global setter call after comparing its current value.
        match self.facade.set_placement(desired).map_err(backend_error)? {
            SetterResult::Applied => Ok(CompareSet::Changed),
            SetterResult::AlreadyDesired => Ok(CompareSet::AlreadyDesired),
        }
    }
}

fn enumerate_monitor_ids<F: DesktopWallpaperFacade>(
    facade: &mut F,
) -> Result<Vec<String>, FacadeError> {
    let count = facade.monitor_count()?;
    if count == 0 || count as usize > MAX_DISPLAY_TARGETS {
        return Err(FacadeError::new(ErrorKind::InvalidState));
    }
    let mut ids = Vec::with_capacity(count as usize);
    for index in 0..count {
        ids.push(facade.monitor_id(index)?);
    }
    ids.sort();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(FacadeError::new(ErrorKind::InvalidState));
    }
    Ok(ids)
}

fn read_monitor<F: DesktopWallpaperFacade>(
    facade: &mut F,
    requested_id: &str,
) -> Result<Option<String>, FacadeError> {
    let ids = enumerate_monitor_ids(facade)?;
    if ids
        .binary_search_by(|id| id.as_str().cmp(requested_id))
        .is_err()
    {
        return Err(FacadeError::new(ErrorKind::NotFound));
    }
    facade.monitor_wallpaper(requested_id)
}

fn backend_error(error: FacadeError) -> BackendError {
    BackendError::new(format!("wallpaper_windows:{error}"))
}

fn classify_hresult(result: i32) -> ErrorKind {
    match result as u32 {
        0x8007_0005 => ErrorKind::AccessDenied, // E_ACCESSDENIED
        0x8007_0057 | 0x8000_4003 => ErrorKind::InvalidArgument,
        0x8004_0154 => ErrorKind::ClassUnavailable, // REGDB_E_CLASSNOTREG
        0x8001_0108 | 0x8001_0109 => ErrorKind::Disconnected,
        0x8001_0106 | 0x8004_01F0 => ErrorKind::ApartmentUnavailable,
        0x8007_0490 | 0x8007_0002 | 0x8007_0003 => ErrorKind::NotFound,
        0x8007_000E => ErrorKind::OutOfMemory,
        _ => ErrorKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Count,
        Id(u32),
        Wallpaper(String),
        Placement,
        SetWallpaper(String, Option<String>),
        SetPlacement(u32),
    }

    struct FakeFacade {
        monitors: Vec<(String, Option<String>)>,
        placement: u32,
        calls: Vec<Call>,
        fail_next: Option<FacadeError>,
        next_setter_result: Option<SetterResult>,
    }

    impl FakeFacade {
        fn new() -> Self {
            Self {
                monitors: vec![
                    ("MONITOR-A".into(), Some(r"C:\壁纸\早 🌅.jpg".into())),
                    ("MONITOR-B".into(), Some(r"D:\背景\夜.png".into())),
                ],
                placement: 4,
                calls: Vec::new(),
                fail_next: None,
                next_setter_result: None,
            }
        }

        fn maybe_fail(&mut self) -> Result<(), FacadeError> {
            match self.fail_next.take() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }
    }

    impl DesktopWallpaperFacade for FakeFacade {
        fn monitor_count(&mut self) -> Result<u32, FacadeError> {
            self.calls.push(Call::Count);
            self.maybe_fail()?;
            Ok(self.monitors.len() as u32)
        }

        fn monitor_id(&mut self, index: u32) -> Result<String, FacadeError> {
            self.calls.push(Call::Id(index));
            self.maybe_fail()?;
            self.monitors
                .get(index as usize)
                .map(|entry| entry.0.clone())
                .ok_or_else(|| FacadeError::new(ErrorKind::NotFound))
        }

        fn monitor_wallpaper(&mut self, monitor_id: &str) -> Result<Option<String>, FacadeError> {
            self.calls.push(Call::Wallpaper(monitor_id.to_owned()));
            self.maybe_fail()?;
            self.monitors
                .iter()
                .find(|entry| entry.0 == monitor_id)
                .map(|entry| entry.1.clone())
                .ok_or_else(|| FacadeError::new(ErrorKind::NotFound))
        }

        fn placement(&mut self) -> Result<u32, FacadeError> {
            self.calls.push(Call::Placement);
            self.maybe_fail()?;
            Ok(self.placement)
        }

        fn set_monitor_wallpaper(
            &mut self,
            monitor_id: &str,
            path: Option<&str>,
        ) -> Result<SetterResult, FacadeError> {
            self.calls.push(Call::SetWallpaper(
                monitor_id.to_owned(),
                path.map(str::to_owned),
            ));
            self.maybe_fail()?;
            let entry = self
                .monitors
                .iter_mut()
                .find(|entry| entry.0 == monitor_id)
                .ok_or_else(|| FacadeError::new(ErrorKind::NotFound))?;
            entry.1 = path.map(str::to_owned);
            Ok(self
                .next_setter_result
                .take()
                .unwrap_or(SetterResult::Applied))
        }

        fn set_placement(&mut self, placement: u32) -> Result<SetterResult, FacadeError> {
            self.calls.push(Call::SetPlacement(placement));
            self.maybe_fail()?;
            self.placement = placement;
            Ok(self
                .next_setter_result
                .take()
                .unwrap_or(SetterResult::Applied))
        }
    }

    fn adapter() -> WindowsWallpaperBackend<FakeFacade> {
        WindowsWallpaperBackend::with_facade(FakeFacade::new())
    }

    #[test]
    fn snapshot_enumerates_independent_monitor_paths_and_global_placement() {
        let mut backend = adapter();
        let state = backend.snapshot().unwrap();
        assert_eq!(state.placement, 4);
        assert_eq!(state.monitors.len(), 2);
        assert_eq!(
            state
                .monitors
                .iter()
                .find(|monitor| monitor.monitor_id == "MONITOR-A")
                .unwrap()
                .path
                .as_deref(),
            Some(r"C:\壁纸\早 🌅.jpg")
        );
        assert_eq!(
            state
                .monitors
                .iter()
                .find(|monitor| monitor.monitor_id == "MONITOR-B")
                .unwrap()
                .path
                .as_deref(),
            Some(r"D:\背景\夜.png")
        );
    }

    #[test]
    fn self_check_reads_only_the_count_and_never_reads_personal_state() {
        let mut backend = adapter();
        assert_eq!(
            backend.self_check().unwrap(),
            SelfCheck {
                monitor_count: 2,
                per_monitor_wallpaper_api: true,
                global_placement_api: true,
            }
        );
        let facade = backend.into_facade();
        assert_eq!(facade.calls, vec![Call::Count]);
    }

    #[test]
    fn matching_monitor_state_gets_exactly_one_explicit_setter_call() {
        let mut backend = adapter();
        let result = backend
            .compare_exchange_monitor(
                "MONITOR-A",
                &Some(r"C:\壁纸\早 🌅.jpg".into()),
                &Some(r"E:\New\新しい.png".into()),
            )
            .unwrap();
        assert_eq!(result, CompareSet::Changed);
        let facade = backend.into_facade();
        assert_eq!(
            facade
                .calls
                .iter()
                .filter(|call| matches!(call, Call::SetWallpaper(_, _)))
                .count(),
            1
        );
        assert_eq!(facade.monitors[0].1.as_deref(), Some(r"E:\New\新しい.png"));
    }

    #[test]
    fn external_or_missing_monitor_state_is_not_written() {
        let mut backend = adapter();
        let changed = backend
            .compare_exchange_monitor(
                "MONITOR-A",
                &Some(r"C:\other.png".into()),
                &Some(r"E:\new.png".into()),
            )
            .unwrap();
        let missing = backend
            .compare_exchange_monitor(
                "REMOVED-MONITOR",
                &Some(r"C:\other.png".into()),
                &Some(r"E:\new.png".into()),
            )
            .unwrap();
        assert_eq!(changed, CompareSet::Conflict);
        assert_eq!(missing, CompareSet::Conflict);
        assert!(!backend
            .into_facade()
            .calls
            .iter()
            .any(|call| matches!(call, Call::SetWallpaper(_, _))));
    }

    #[test]
    fn identical_desired_values_are_noops_and_invalid_paths_fail_before_com() {
        let mut backend = adapter();
        assert_eq!(
            backend
                .compare_exchange_monitor(
                    "MONITOR-A",
                    &Some(r"C:\outdated.png".into()),
                    &Some(r"C:\壁纸\早 🌅.jpg".into()),
                )
                .unwrap(),
            CompareSet::AlreadyDesired
        );
        let error = backend
            .compare_exchange_monitor(
                "MONITOR-A",
                &Some(r"C:\壁纸\早 🌅.jpg".into()),
                &Some(r"\\server\share\x.png".into()),
            )
            .unwrap_err();
        assert!(error.to_string().contains("InvalidArgument"));
        let facade = backend.into_facade();
        assert!(!facade
            .calls
            .iter()
            .any(|call| matches!(call, Call::SetWallpaper(_, _))));
    }

    #[test]
    fn invalid_expected_path_is_rejected_without_com_calls() {
        let mut backend = adapter();
        let error = backend
            .compare_exchange_monitor(
                "MONITOR-A",
                &Some(r"\\server\remote.png".into()),
                &Some(r"E:\replacement.png".into()),
            )
            .unwrap_err();
        assert!(error.to_string().contains("InvalidArgument"));
        assert!(backend.into_facade().calls.is_empty());
    }

    #[test]
    fn placement_compare_checks_current_value_and_sets_once() {
        let mut backend = adapter();
        assert_eq!(
            backend.compare_exchange_placement(3, 2).unwrap(),
            CompareSet::Conflict
        );
        assert_eq!(
            backend.compare_exchange_placement(4, 3).unwrap(),
            CompareSet::Changed
        );
        assert_eq!(
            backend.compare_exchange_placement(3, 3).unwrap(),
            CompareSet::AlreadyDesired
        );
        assert!(backend.compare_exchange_placement(3, 6).is_err());
        let facade = backend.into_facade();
        assert_eq!(
            facade
                .calls
                .iter()
                .filter(|call| matches!(call, Call::SetPlacement(_)))
                .count(),
            1
        );
    }

    #[test]
    fn facade_failures_map_to_stable_categories_without_sensitive_values() {
        let mut facade = FakeFacade::new();
        facade.fail_next = Some(FacadeError::with_hresult(
            ErrorKind::AccessDenied,
            0x8007_0005u32 as i32,
        ));
        let mut backend = WindowsWallpaperBackend::with_facade(facade);
        let error = backend.self_check().unwrap_err();
        assert_eq!(error.kind, ErrorKind::AccessDenied);
        assert_eq!(error.hresult, Some(0x8007_0005u32 as i32));
        assert!(!error.to_string().contains("MONITOR"));
        assert!(!error.to_string().contains("壁纸"));
    }

    #[test]
    fn backend_errors_do_not_include_display_ids_or_wallpaper_paths() {
        let mut facade = FakeFacade::new();
        facade.fail_next = Some(FacadeError::with_hresult(
            ErrorKind::AccessDenied,
            0x8007_0005u32 as i32,
        ));
        let mut backend = WindowsWallpaperBackend::with_facade(facade);
        let error = backend.snapshot().unwrap_err().to_string();
        assert!(error.contains("AccessDenied"));
        assert!(error.contains("0x80070005"));
        assert!(!error.contains("MONITOR"));
        assert!(!error.contains("壁纸"));
    }

    #[test]
    fn monitor_topology_change_during_snapshot_is_reported() {
        struct ChangingFacade(FakeFacade, bool);
        impl DesktopWallpaperFacade for ChangingFacade {
            fn monitor_count(&mut self) -> Result<u32, FacadeError> {
                Ok(2)
            }
            fn monitor_id(&mut self, index: u32) -> Result<String, FacadeError> {
                if index == 0 {
                    let id = if self.1 { "MONITOR-C" } else { "MONITOR-A" };
                    self.1 = true;
                    Ok(id.into())
                } else {
                    self.0.monitor_id(index)
                }
            }
            fn monitor_wallpaper(&mut self, id: &str) -> Result<Option<String>, FacadeError> {
                self.0.monitor_wallpaper(id)
            }
            fn placement(&mut self) -> Result<u32, FacadeError> {
                self.0.placement()
            }
            fn set_monitor_wallpaper(
                &mut self,
                id: &str,
                path: Option<&str>,
            ) -> Result<SetterResult, FacadeError> {
                self.0.set_monitor_wallpaper(id, path)
            }
            fn set_placement(&mut self, placement: u32) -> Result<SetterResult, FacadeError> {
                self.0.set_placement(placement)
            }
        }

        let mut backend =
            WindowsWallpaperBackend::with_facade(ChangingFacade(FakeFacade::new(), false));
        let error = backend.snapshot().unwrap_err();
        assert!(error.to_string().contains("TopologyChanged"));
    }

    #[test]
    fn hresult_mapping_preserves_error_classes() {
        let categories = [
            (0x8007_0005u32 as i32, ErrorKind::AccessDenied),
            (0x8007_0057u32 as i32, ErrorKind::InvalidArgument),
            (0x8004_0154u32 as i32, ErrorKind::ClassUnavailable),
            (0x8001_0108u32 as i32, ErrorKind::Disconnected),
            (0x8007_0490u32 as i32, ErrorKind::NotFound),
        ];
        for (hr, expected) in categories {
            assert_eq!(classify_hresult(hr), expected, "0x{:08X}", hr as u32);
        }
    }
}
