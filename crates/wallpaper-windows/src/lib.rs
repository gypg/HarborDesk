//! Windows `IDesktopWallpaper` adapter for `harbor-wallpaper-core`.
//!
//! Compare-before-write checks the live value immediately before each setter
//! call. The Windows API does not expose an atomic compare-and-set operation;
//! another desktop writer can still race between that read and the setter.

use harbor_wallpaper_core::{
    validate_local_windows_path, BackendError, CompareSet, DesktopState, DisplayRect,
    MonitorWallpaper, WallpaperBackend,
};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_DISPLAY_TARGETS: usize = 64;

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub mod workerw;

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
    WallpaperModeUnavailable,
    PreflightRejected,
    Other,
}

/// Windows desktop-wallpaper service state reported by `GetStatus`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WallpaperServiceState {
    Normal,
    Slideshow,
    Disabled,
    Unsupported(u32),
}

/// User background mode read from Explorer's per-user `BackgroundType` value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemBackgroundMode {
    Picture,
    SolidColor,
    Slideshow,
    Spotlight,
    Unsupported(u32),
    Unavailable,
}

/// Stable, privacy-safe reason a preview or restoration preflight was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreviewRefusal {
    WallpaperServiceNotStatic,
    SystemModeNotStatic,
    SystemModeUnavailable,
    OriginalPathMissing,
    OriginalFileUnavailable,
    ExternalStateChanged,
}

impl PreviewRefusal {
    /// Short user-facing explanation without wallpaper paths or display IDs.
    pub const fn message(self) -> &'static str {
        match self {
            Self::WallpaperServiceNotStatic => "Windows 壁纸服务当前不是普通静态模式。",
            Self::SystemModeNotStatic => "Windows 背景模式不是单张图片。",
            Self::SystemModeUnavailable => "无法确认 Windows 背景模式。",
            Self::OriginalPathMissing => "原壁纸没有可恢复的图片路径。",
            Self::OriginalFileUnavailable => "原壁纸文件不存在、为空或不可读取。",
            Self::ExternalStateChanged => "壁纸状态已被外部更改，未覆盖该更改。",
        }
    }
}

/// A privacy-safe error from the injectable COM facade.
///
/// Errors deliberately omit wallpaper paths and monitor identifiers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FacadeError {
    pub kind: ErrorKind,
    pub hresult: Option<i32>,
    pub refusal: Option<PreviewRefusal>,
}

impl FacadeError {
    pub const fn new(kind: ErrorKind) -> Self {
        Self {
            kind,
            hresult: None,
            refusal: None,
        }
    }

    pub const fn with_hresult(kind: ErrorKind, hresult: i32) -> Self {
        Self {
            kind,
            hresult: Some(hresult),
            refusal: None,
        }
    }

    fn refused(reason: PreviewRefusal) -> Self {
        Self {
            kind: ErrorKind::PreflightRejected,
            hresult: None,
            refusal: Some(reason),
        }
    }
}

impl fmt::Display for FacadeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.hresult, self.refusal) {
            (Some(hr), Some(reason)) => write!(
                f,
                "{:?}:{:?}:HRESULT=0x{:08X}",
                self.kind, reason, hr as u32
            ),
            (Some(hr), None) => write!(f, "{:?}:HRESULT=0x{:08X}", self.kind, hr as u32),
            (None, Some(reason)) => write!(f, "{:?}:{:?}", self.kind, reason),
            (None, None) => write!(f, "{:?}", self.kind),
        }
    }
}

impl std::error::Error for FacadeError {}

/// Injectable boundary for `IDesktopWallpaper`; tests use an in-memory facade.
///
/// Implementations return owned strings so COM-allocated buffers are released
/// inside the native facade and never escape this boundary.
pub trait DesktopWallpaperFacade {
    fn wallpaper_service_state(&mut self) -> Result<WallpaperServiceState, FacadeError>;
    fn system_background_mode(&mut self) -> Result<SystemBackgroundMode, FacadeError>;
    fn monitor_count(&mut self) -> Result<u32, FacadeError>;
    fn monitor_id(&mut self, index: u32) -> Result<String, FacadeError>;
    fn monitor_wallpaper(&mut self, monitor_id: &str) -> Result<Option<String>, FacadeError>;
    fn monitor_rect(&mut self, _monitor_id: &str) -> Result<DisplayRect, FacadeError> {
        Err(FacadeError::new(ErrorKind::UnsupportedOperation))
    }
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
    /// Read-only state checks; neither field contains a path or monitor ID.
    pub wallpaper_service_state: WallpaperServiceState,
    pub system_background_mode: SystemBackgroundMode,
    /// True only for the explicitly supported static picture configuration.
    pub static_picture_mode_supported: bool,
}

/// Core-trait adapter backed by a replaceable `IDesktopWallpaper` facade.
pub struct WindowsWallpaperBackend<F> {
    facade: F,
    last_snapshot: Option<DesktopState>,
    last_refusal: Option<PreviewRefusal>,
}

impl<F: DesktopWallpaperFacade> WindowsWallpaperBackend<F> {
    /// Build an adapter around a caller-provided facade.
    pub fn with_facade(facade: F) -> Self {
        Self {
            facade,
            last_snapshot: None,
            last_refusal: None,
        }
    }

    /// Probe the interface and active display count without reading wallpaper
    /// paths or display identifiers and without invoking any setter.
    pub fn self_check(&mut self) -> Result<SelfCheck, FacadeError> {
        let wallpaper_service_state = self.facade.wallpaper_service_state()?;
        let system_background_mode = self.facade.system_background_mode()?;
        Ok(SelfCheck {
            monitor_count: self.facade.monitor_count()?,
            per_monitor_wallpaper_api: true,
            global_placement_api: true,
            wallpaper_service_state,
            system_background_mode,
            static_picture_mode_supported: wallpaper_service_state == WallpaperServiceState::Normal
                && system_background_mode == SystemBackgroundMode::Picture,
        })
    }

    /// Last refusal category, if a preview or restore compare-and-set was
    /// stopped by the recoverability preflight. It contains no private data.
    pub fn last_refusal(&self) -> Option<PreviewRefusal> {
        self.last_refusal
    }

    /// Return the injected facade, primarily useful to test harnesses.
    pub fn into_facade(self) -> F {
        self.facade
    }

    /// Read-only per-monitor inventory with physical bounds (never writes wallpaper state).
    pub fn monitor_bounds(&mut self) -> Result<BTreeMap<String, DisplayRect>, FacadeError> {
        let ids = enumerate_monitor_ids(&mut self.facade)?;
        let mut out = BTreeMap::new();
        for (idx, id) in ids.into_iter().enumerate() {
            let rect = self.facade.monitor_rect(&id).unwrap_or_else(|_| {
                DisplayRect::new((idx as i32) * 1920, 0, ((idx as i32) + 1) * 1920, 1080)
            });
            out.insert(id, rect);
        }
        Ok(out)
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
        self.last_snapshot = Some(state.clone());
        Ok(state)
    }

    fn compare_exchange_monitor(
        &mut self,
        monitor_id: &str,
        expected: &Option<String>,
        desired: &Option<String>,
    ) -> Result<CompareSet, BackendError> {
        self.last_refusal = None;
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
        } else {
            let error = FacadeError::refused(PreviewRefusal::OriginalPathMissing);
            self.last_refusal = error.refusal;
            return Err(backend_error(error));
        }

        let live = match read_desktop_state(&mut self.facade) {
            Ok(state) => state,
            Err(error)
                if matches!(error.kind, ErrorKind::NotFound | ErrorKind::TopologyChanged) =>
            {
                self.last_refusal = Some(PreviewRefusal::ExternalStateChanged);
                return Ok(CompareSet::Conflict);
            }
            Err(error) => return Err(backend_error(error)),
        };
        let Some(previous) = self.last_snapshot.as_ref() else {
            self.last_refusal = Some(PreviewRefusal::ExternalStateChanged);
            return Ok(CompareSet::Conflict);
        };
        if previous != &live {
            self.last_refusal = Some(PreviewRefusal::ExternalStateChanged);
            return Ok(CompareSet::Conflict);
        }
        let Some(current) = live
            .monitors
            .iter()
            .find(|monitor| monitor.monitor_id == monitor_id)
            .map(|monitor| monitor.path.clone())
        else {
            self.last_refusal = Some(PreviewRefusal::ExternalStateChanged);
            return Ok(CompareSet::Conflict);
        };
        if &current == desired {
            return Ok(CompareSet::AlreadyDesired);
        }
        if &current != expected {
            self.last_refusal = Some(PreviewRefusal::ExternalStateChanged);
            return Ok(CompareSet::Conflict);
        }

        if let Err(error) = self.check_preview_recoverability(&live) {
            self.last_refusal = error.refusal;
            return Err(backend_error(error));
        }
        if !readable_original_path(desired.as_deref().expect("None rejected above")) {
            let error = FacadeError::refused(PreviewRefusal::OriginalFileUnavailable);
            self.last_refusal = error.refusal;
            return Err(backend_error(error));
        }

        // One explicit setter call, after the live-value comparison above.
        // This is best-effort compare-before-write, not an OS-atomic CAS.
        let result = match self
            .facade
            .set_monitor_wallpaper(monitor_id, desired.as_deref())
            .map_err(backend_error)?
        {
            SetterResult::Applied => Ok(CompareSet::Changed),
            SetterResult::AlreadyDesired => Ok(CompareSet::AlreadyDesired),
        }?;
        if let Some(snapshot) = self.last_snapshot.as_mut() {
            if let Some(monitor) = snapshot
                .monitors
                .iter_mut()
                .find(|entry| entry.monitor_id == monitor_id)
            {
                monitor.path.clone_from(desired);
            }
        }
        self.last_refusal = None;
        Ok(result)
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

impl<F: DesktopWallpaperFacade> WindowsWallpaperBackend<F> {
    fn check_preview_recoverability(&mut self, live: &DesktopState) -> Result<(), FacadeError> {
        let service_state = self
            .facade
            .wallpaper_service_state()
            .map_err(|_| FacadeError::refused(PreviewRefusal::SystemModeUnavailable))?;
        if service_state != WallpaperServiceState::Normal {
            return Err(FacadeError::refused(
                PreviewRefusal::WallpaperServiceNotStatic,
            ));
        }
        match self
            .facade
            .system_background_mode()
            .map_err(|_| FacadeError::refused(PreviewRefusal::SystemModeUnavailable))?
        {
            SystemBackgroundMode::Picture => {}
            SystemBackgroundMode::Unavailable => {
                return Err(FacadeError::refused(PreviewRefusal::SystemModeUnavailable));
            }
            SystemBackgroundMode::SolidColor
            | SystemBackgroundMode::Slideshow
            | SystemBackgroundMode::Spotlight
            | SystemBackgroundMode::Unsupported(_) => {
                return Err(FacadeError::refused(PreviewRefusal::SystemModeNotStatic));
            }
        }
        if live.monitors.iter().any(|monitor| {
            monitor
                .path
                .as_deref()
                .is_none_or(|path| !readable_original_path(path))
        }) {
            return Err(FacadeError::refused(
                if live.monitors.iter().any(|monitor| monitor.path.is_none()) {
                    PreviewRefusal::OriginalPathMissing
                } else {
                    PreviewRefusal::OriginalFileUnavailable
                },
            ));
        }
        Ok(())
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

fn read_desktop_state<F: DesktopWallpaperFacade>(
    facade: &mut F,
) -> Result<DesktopState, FacadeError> {
    let ids_before = enumerate_monitor_ids(facade)?;
    let mut monitors = Vec::with_capacity(ids_before.len());
    for monitor_id in &ids_before {
        let path = facade.monitor_wallpaper(monitor_id)?;
        monitors.push(MonitorWallpaper::new(
            monitor_id.clone(),
            path.filter(|value| !value.is_empty()),
        ));
    }
    let placement = facade.placement()?;
    let state = DesktopState::new(placement, monitors)
        .map_err(|_| FacadeError::new(ErrorKind::InvalidState))?;
    if ids_before != enumerate_monitor_ids(facade)? {
        return Err(FacadeError::new(ErrorKind::TopologyChanged));
    }
    Ok(state)
}

fn readable_original_path(path: &str) -> bool {
    if path.is_empty() || validate_local_windows_path(path).is_err() {
        return false;
    }
    let path = Path::new(path);
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() || metadata.len() == 0 {
        return false;
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut first_byte = [0u8; 1];
    matches!(file.read(&mut first_byte), Ok(1))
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
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_FILES: AtomicU32 = AtomicU32::new(0);

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Count,
        Id(u32),
        Wallpaper(String),
        Placement,
        WallpaperServiceState,
        SystemBackgroundMode,
        SetWallpaper(String, Option<String>),
        SetPlacement(u32),
    }

    struct TestFiles {
        root: PathBuf,
        first: String,
        second: String,
    }

    impl TestFiles {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "harbor-wallpaper-adapter-{}-{}",
                std::process::id(),
                NEXT_FILES.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            let first = root.join("original-one.png");
            let second = root.join("original-two.png");
            fs::write(&first, b"\x89PNG\r\n\x1a\nfixture-one").unwrap();
            fs::write(&second, b"\x89PNG\r\n\x1a\nfixture-two").unwrap();
            Self {
                root,
                first: first.to_string_lossy().into_owned(),
                second: second.to_string_lossy().into_owned(),
            }
        }

        fn image(&self, name: &str) -> String {
            let path = self.root.join(name);
            fs::write(&path, b"\x89PNG\r\n\x1a\npreview").unwrap();
            path.to_string_lossy().into_owned()
        }
    }

    impl Drop for TestFiles {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    struct FakeFacade {
        monitors: Vec<(String, Option<String>)>,
        placement: u32,
        calls: Vec<Call>,
        fail_next: Option<FacadeError>,
        next_setter_result: Option<SetterResult>,
        service_state: WallpaperServiceState,
        background_mode: SystemBackgroundMode,
        files: TestFiles,
    }

    impl FakeFacade {
        fn new() -> Self {
            let files = TestFiles::new();
            Self {
                monitors: vec![
                    ("MONITOR-A".into(), Some(files.first.clone())),
                    ("MONITOR-B".into(), Some(files.second.clone())),
                ],
                placement: 4,
                calls: Vec::new(),
                fail_next: None,
                next_setter_result: None,
                service_state: WallpaperServiceState::Normal,
                background_mode: SystemBackgroundMode::Picture,
                files,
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
        fn wallpaper_service_state(&mut self) -> Result<WallpaperServiceState, FacadeError> {
            self.calls.push(Call::WallpaperServiceState);
            self.maybe_fail()?;
            Ok(self.service_state)
        }

        fn system_background_mode(&mut self) -> Result<SystemBackgroundMode, FacadeError> {
            self.calls.push(Call::SystemBackgroundMode);
            self.maybe_fail()?;
            Ok(self.background_mode)
        }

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
        let facade = backend.into_facade();
        assert_eq!(
            state
                .monitors
                .iter()
                .find(|monitor| monitor.monitor_id == "MONITOR-A")
                .unwrap()
                .path
                .as_deref(),
            Some(facade.files.first.as_str())
        );
        assert_eq!(
            state
                .monitors
                .iter()
                .find(|monitor| monitor.monitor_id == "MONITOR-B")
                .unwrap()
                .path
                .as_deref(),
            Some(facade.files.second.as_str())
        );
    }

    #[test]
    fn self_check_reads_only_status_mode_and_count_not_wallpaper_paths() {
        let mut backend = adapter();
        assert_eq!(
            backend.self_check().unwrap(),
            SelfCheck {
                monitor_count: 2,
                per_monitor_wallpaper_api: true,
                global_placement_api: true,
                wallpaper_service_state: WallpaperServiceState::Normal,
                system_background_mode: SystemBackgroundMode::Picture,
                static_picture_mode_supported: true,
            }
        );
        let facade = backend.into_facade();
        assert_eq!(
            facade.calls,
            vec![
                Call::WallpaperServiceState,
                Call::SystemBackgroundMode,
                Call::Count
            ]
        );
    }

    #[test]
    fn matching_monitor_state_gets_exactly_one_explicit_setter_call() {
        let facade = FakeFacade::new();
        let original = facade.monitors[0].1.clone().unwrap();
        let candidate = facade.files.image("preview.png");
        let mut backend = WindowsWallpaperBackend::with_facade(facade);
        backend.snapshot().unwrap();
        let result = backend
            .compare_exchange_monitor("MONITOR-A", &Some(original), &Some(candidate.clone()))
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
        assert_eq!(facade.monitors[0].1.as_deref(), Some(candidate.as_str()));
    }

    #[test]
    fn preview_preflight_rejects_every_non_explicitly_supported_mode() {
        let rejected = [
            (
                WallpaperServiceState::Slideshow,
                SystemBackgroundMode::Picture,
                PreviewRefusal::WallpaperServiceNotStatic,
            ),
            (
                WallpaperServiceState::Disabled,
                SystemBackgroundMode::Picture,
                PreviewRefusal::WallpaperServiceNotStatic,
            ),
            (
                WallpaperServiceState::Unsupported(99),
                SystemBackgroundMode::Picture,
                PreviewRefusal::WallpaperServiceNotStatic,
            ),
            (
                WallpaperServiceState::Normal,
                SystemBackgroundMode::SolidColor,
                PreviewRefusal::SystemModeNotStatic,
            ),
            (
                WallpaperServiceState::Normal,
                SystemBackgroundMode::Slideshow,
                PreviewRefusal::SystemModeNotStatic,
            ),
            (
                WallpaperServiceState::Normal,
                SystemBackgroundMode::Spotlight,
                PreviewRefusal::SystemModeNotStatic,
            ),
            (
                WallpaperServiceState::Normal,
                SystemBackgroundMode::Unsupported(99),
                PreviewRefusal::SystemModeNotStatic,
            ),
            (
                WallpaperServiceState::Normal,
                SystemBackgroundMode::Unavailable,
                PreviewRefusal::SystemModeUnavailable,
            ),
        ];

        for (service_state, background_mode, refusal) in rejected {
            let mut facade = FakeFacade::new();
            facade.service_state = service_state;
            facade.background_mode = background_mode;
            let original = facade.monitors[0].1.clone().unwrap();
            let candidate = facade.files.image("mode-preview.png");
            let mut backend = WindowsWallpaperBackend::with_facade(facade);
            backend.snapshot().unwrap();

            let error = backend
                .compare_exchange_monitor("MONITOR-A", &Some(original), &Some(candidate))
                .unwrap_err();
            assert!(error.to_string().contains("PreflightRejected"));
            assert_eq!(backend.last_refusal(), Some(refusal));
            assert!(!backend
                .into_facade()
                .calls
                .iter()
                .any(|call| matches!(call, Call::SetWallpaper(_, _))));
        }
    }

    #[test]
    fn missing_or_unreadable_path_on_any_target_blocks_before_first_setter() {
        for invalid_original in 0..4 {
            let mut facade = FakeFacade::new();
            let second = facade.monitors[1].1.clone().unwrap();
            match invalid_original {
                0 => facade.monitors[1].1 = None,
                1 => fs::remove_file(&second).unwrap(),
                2 => fs::write(&second, []).unwrap(),
                3 => {
                    let directory = facade.files.root.join("not-a-file.png");
                    fs::create_dir(&directory).unwrap();
                    facade.monitors[1].1 = Some(directory.to_string_lossy().into_owned());
                }
                _ => unreachable!(),
            }
            let first = facade.monitors[0].1.clone().unwrap();
            let candidate = facade.files.image("all-targets-preview.png");
            let mut backend = WindowsWallpaperBackend::with_facade(facade);
            backend.snapshot().unwrap();

            let error = backend
                .compare_exchange_monitor("MONITOR-A", &Some(first), &Some(candidate))
                .unwrap_err();
            assert!(error.to_string().contains("PreflightRejected"));
            assert_eq!(
                backend.last_refusal(),
                Some(if invalid_original == 0 {
                    PreviewRefusal::OriginalPathMissing
                } else {
                    PreviewRefusal::OriginalFileUnavailable
                })
            );
            assert!(!backend
                .into_facade()
                .calls
                .iter()
                .any(|call| matches!(call, Call::SetWallpaper(_, _))));
        }
    }

    #[test]
    fn restoring_after_switch_to_slideshow_keeps_the_external_mode() {
        let facade = FakeFacade::new();
        let original = facade.monitors[0].1.clone().unwrap();
        let candidate = facade.files.image("restore-preview.png");
        let mut backend = WindowsWallpaperBackend::with_facade(facade);
        backend.snapshot().unwrap();
        assert_eq!(
            backend
                .compare_exchange_monitor(
                    "MONITOR-A",
                    &Some(original.clone()),
                    &Some(candidate.clone()),
                )
                .unwrap(),
            CompareSet::Changed
        );
        backend.facade.background_mode = SystemBackgroundMode::Slideshow;
        let setters_before_restore = backend
            .facade
            .calls
            .iter()
            .filter(|call| matches!(call, Call::SetWallpaper(_, _)))
            .count();

        let error = backend
            .compare_exchange_monitor("MONITOR-A", &Some(candidate.clone()), &Some(original))
            .unwrap_err();
        assert!(error.to_string().contains("SystemModeNotStatic"));
        assert_eq!(
            backend.last_refusal(),
            Some(PreviewRefusal::SystemModeNotStatic)
        );
        assert_eq!(
            backend
                .facade
                .calls
                .iter()
                .filter(|call| matches!(call, Call::SetWallpaper(_, _)))
                .count(),
            setters_before_restore
        );
        assert_eq!(
            backend.facade.monitors[0].1.as_deref(),
            Some(candidate.as_str())
        );
    }

    #[test]
    fn setting_none_is_rejected_before_the_native_facade() {
        let mut backend = adapter();
        backend.snapshot().unwrap();
        let expected = backend
            .last_snapshot
            .as_ref()
            .unwrap()
            .monitors
            .iter()
            .find(|monitor| monitor.monitor_id == "MONITOR-A")
            .unwrap()
            .path
            .clone();
        let error = backend
            .compare_exchange_monitor("MONITOR-A", &expected, &None)
            .unwrap_err();
        assert!(error.to_string().contains("OriginalPathMissing"));
        assert_eq!(
            backend.last_refusal(),
            Some(PreviewRefusal::OriginalPathMissing)
        );
        assert!(!backend
            .into_facade()
            .calls
            .iter()
            .any(|call| matches!(call, Call::SetWallpaper(_, _))));
    }

    #[test]
    fn external_or_missing_monitor_state_is_not_written() {
        let facade = FakeFacade::new();
        let old = facade.monitors[0].1.clone().unwrap();
        let candidate = facade.files.image("other-preview.png");
        let mut backend = WindowsWallpaperBackend::with_facade(facade);
        backend.snapshot().unwrap();
        let changed = backend
            .compare_exchange_monitor(
                "MONITOR-A",
                &Some(r"C:\other.png".into()),
                &Some(candidate.clone()),
            )
            .unwrap();
        let missing = backend
            .compare_exchange_monitor("REMOVED-MONITOR", &Some(old), &Some(candidate))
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
        let current = backend
            .snapshot()
            .unwrap()
            .monitors
            .iter()
            .find(|monitor| monitor.monitor_id == "MONITOR-A")
            .unwrap()
            .path
            .clone()
            .unwrap();
        assert_eq!(
            backend
                .compare_exchange_monitor(
                    "MONITOR-A",
                    &Some(r"C:\outdated.png".into()),
                    &Some(current.clone()),
                )
                .unwrap(),
            CompareSet::AlreadyDesired
        );
        let error = backend
            .compare_exchange_monitor(
                "MONITOR-A",
                &Some(current),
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
            fn wallpaper_service_state(&mut self) -> Result<WallpaperServiceState, FacadeError> {
                self.0.wallpaper_service_state()
            }
            fn system_background_mode(&mut self) -> Result<SystemBackgroundMode, FacadeError> {
                self.0.system_background_mode()
            }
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
