use harbor_wallpaper_core::{
    validate_local_windows_path, ApplyOutcome, BackendError, CompareSet, DesktopState, Error,
    MonitorWallpaper, RecoveryOutcome, Store, WallpaperBackend,
};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// User-visible, privacy-safe state of the preview and restore workflow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelStatus {
    Ready,
    ImageSelected,
    PreviewActive,
    Restored,
    Unchanged,
    RecoveryAvailable,
    ExternalChange,
    UnconfirmedOwnership,
    ProtectedJournal,
    TopologyChanged,
    InvalidImage,
    OperationFailed,
    OriginalNotRecoverable,
    RecoveryFailed,
}

impl PanelStatus {
    /// Text suitable for the native status label. It contains no wallpaper
    /// paths, monitor IDs, or raw backend errors.
    pub fn message(self) -> &'static str {
        match self {
            Self::Ready => "选择本机图片；只有点击“应用预览”才会更改桌面。",
            Self::ImageSelected => "图片已选。点击“应用预览”后会用于所有显示器。",
            Self::PreviewActive => "预览已应用。关闭窗口会尝试恢复原壁纸。",
            Self::Restored => "原壁纸已恢复。",
            Self::Unchanged => "所选图片已是当前壁纸，桌面没有更改。",
            Self::RecoveryAvailable => "发现未完成的恢复记录。点击“尝试恢复”可继续安全恢复。",
            Self::ExternalChange => "检测到壁纸已被手动更改；未覆盖该更改，恢复记录仍保留。",
            Self::UnconfirmedOwnership => "预览归属尚未确认；未覆盖当前壁纸，恢复记录仍保留。",
            Self::ProtectedJournal => "恢复记录损坏或版本较新；记录和当前壁纸均保持不变。",
            Self::TopologyChanged => "显示器配置已变化；操作已停止，未继续覆盖壁纸。",
            Self::InvalidImage => "请选择存在的本机 BMP、JPG 或 PNG 图片。",
            Self::OperationFailed => "Windows 未完成预览操作。请检查恢复状态后再试。",
            Self::OriginalNotRecoverable => "无法确认原桌面可完整恢复，未写入壁纸。请先使用单张本地图片并保留原文件。",
            Self::RecoveryFailed => "恢复尚未完成；恢复记录保留，可再次尝试。",
        }
    }
}

/// Testable model behind the native window. The backend is injectable so UI
/// acceptance and unit tests never need to call the real system setter.
pub struct Panel {
    store: Store,
    backend: BackendAdapter,
    selected_image: Option<PathBuf>,
    status: PanelStatus,
    has_pending_record: bool,
    active_session_transaction: bool,
    close_after_warning: bool,
}

struct BackendAdapter(Box<dyn WallpaperBackend>);

impl WallpaperBackend for BackendAdapter {
    fn snapshot(&mut self) -> Result<DesktopState, BackendError> {
        self.0.snapshot()
    }

    fn compare_exchange_monitor(
        &mut self,
        monitor_id: &str,
        expected: &Option<String>,
        desired: &Option<String>,
    ) -> Result<CompareSet, BackendError> {
        self.0
            .compare_exchange_monitor(monitor_id, expected, desired)
    }

    fn compare_exchange_placement(
        &mut self,
        expected: u32,
        desired: u32,
    ) -> Result<CompareSet, BackendError> {
        self.0.compare_exchange_placement(expected, desired)
    }
}

impl Panel {
    /// Open a panel against an isolated profile directory and caller-provided
    /// wallpaper backend. The directory is not created by this constructor.
    pub fn open_in(
        directory: impl AsRef<Path>,
        backend: impl WallpaperBackend + 'static,
    ) -> Result<Self, String> {
        let store = Store::open_in(directory)
            .map_err(|_| "壁纸预览配置目录必须是绝对路径；未访问桌面壁纸。".to_owned())?;
        let mut panel = Self {
            store,
            backend: BackendAdapter(Box::new(backend)),
            selected_image: None,
            status: PanelStatus::Ready,
            has_pending_record: false,
            active_session_transaction: false,
            close_after_warning: false,
        };
        panel.inspect_pending_record();
        Ok(panel)
    }

    pub fn status(&self) -> PanelStatus {
        self.status
    }

    pub fn status_message(&self) -> &'static str {
        self.status.message()
    }

    pub fn selected_image_name(&self) -> Option<String> {
        self.selected_image
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
    }

    pub fn can_choose_image(&self) -> bool {
        !self.has_pending_record
            && !matches!(self.status, PanelStatus::ProtectedJournal)
            && !self.active_session_transaction
    }

    pub fn can_apply_preview(&self) -> bool {
        self.can_choose_image()
            && self.selected_image.is_some()
            && matches!(self.status, PanelStatus::ImageSelected)
    }

    pub fn can_restore(&self) -> bool {
        !matches!(self.status, PanelStatus::ProtectedJournal)
            && (self.has_pending_record || self.active_session_transaction)
    }

    /// Validate and select one local image. This operation only reads file
    /// metadata; it does not inspect or change desktop wallpaper state.
    pub fn select_image(&mut self, path: impl AsRef<Path>) -> PanelStatus {
        if !self.can_choose_image() {
            return self.status;
        }
        let path = path.as_ref();
        if !valid_local_image(path) {
            self.status = PanelStatus::InvalidImage;
            return self.status;
        }
        self.selected_image = Some(path.to_path_buf());
        self.status = PanelStatus::ImageSelected;
        self.close_after_warning = false;
        self.status
    }

    /// Apply the chosen image after taking an exact per-monitor snapshot. This
    /// is the only panel action that can call wallpaper setters.
    pub fn apply_preview(&mut self) -> PanelStatus {
        if !self.can_apply_preview() {
            return self.status;
        }
        let Some(path) = self.selected_image.as_ref() else {
            self.status = PanelStatus::InvalidImage;
            return self.status;
        };
        if !valid_local_image(path) {
            self.status = PanelStatus::InvalidImage;
            return self.status;
        }
        let Some(path_text) = path.to_str() else {
            self.status = PanelStatus::InvalidImage;
            return self.status;
        };

        let original = match self.backend.snapshot() {
            Ok(state) => state,
            Err(_) => {
                self.status = PanelStatus::OriginalNotRecoverable;
                return self.status;
            }
        };
        let candidate = DesktopState {
            placement: original.placement,
            monitors: original
                .monitors
                .iter()
                .map(|monitor| MonitorWallpaper::new(&monitor.monitor_id, Some(path_text.into())))
                .collect(),
        };

        match self.store.apply(&mut self.backend, candidate) {
            Ok(ApplyOutcome::Unchanged) => {
                self.has_pending_record = false;
                self.active_session_transaction = false;
                self.status = PanelStatus::Unchanged;
            }
            Ok(ApplyOutcome::Applied(_)) => {
                self.has_pending_record = true;
                self.active_session_transaction = true;
                self.status = PanelStatus::PreviewActive;
            }
            Err(error) => self.handle_error(error, false),
        }
        self.close_after_warning = false;
        self.status
    }

    /// Explicitly continue restoration from a pending profile WAL.
    pub fn restore(&mut self) -> PanelStatus {
        if !self.can_restore() {
            return self.status;
        }
        self.active_session_transaction = true;
        self.close_after_warning = false;
        match self.store.restore(&mut self.backend) {
            Ok(RecoveryOutcome::NothingPending | RecoveryOutcome::Restored { .. }) => {
                self.has_pending_record = false;
                self.active_session_transaction = false;
                self.status = PanelStatus::Restored;
            }
            Err(error) => self.handle_error(error, true),
        }
        self.status
    }

    /// Closing after an active preview makes one restoration attempt. If the
    /// backend reports a conflict, the first close keeps the window visible so
    /// the user sees that their change was preserved; a subsequent close
    /// leaves the WAL for a later, explicit recovery attempt.
    pub fn request_close(&mut self) -> bool {
        if !self.active_session_transaction {
            return true;
        }
        if self.close_after_warning {
            return true;
        }
        let status = self.restore();
        if matches!(
            status,
            PanelStatus::ExternalChange
                | PanelStatus::UnconfirmedOwnership
                | PanelStatus::ProtectedJournal
                | PanelStatus::TopologyChanged
                | PanelStatus::RecoveryFailed
        ) {
            self.close_after_warning = true;
            false
        } else {
            !self.has_pending_record
        }
    }

    fn inspect_pending_record(&mut self) {
        match self.store.pending() {
            Ok(Some(_)) => {
                self.has_pending_record = true;
                self.status = PanelStatus::RecoveryAvailable;
            }
            Ok(None) => {}
            Err(Error::CorruptJournal | Error::UnsupportedVersion(_)) => {
                self.has_pending_record = true;
                self.status = PanelStatus::ProtectedJournal;
            }
            Err(_) => {
                self.has_pending_record = true;
                self.status = PanelStatus::RecoveryFailed;
            }
        }
    }

    fn handle_error(&mut self, error: Error, recovery_was_explicit: bool) {
        let pending = self.store.pending();
        self.has_pending_record = matches!(pending, Ok(Some(_)) | Err(_));
        if !self.has_pending_record {
            self.active_session_transaction = false;
        } else if recovery_was_explicit || matches!(error, Error::RecoveryPending(_)) {
            self.active_session_transaction = true;
        }
        self.status = match error {
            Error::CorruptJournal | Error::UnsupportedVersion(_) => PanelStatus::ProtectedJournal,
            Error::Conflict(message) | Error::RecoveryPending(message)
                if message.contains("ambiguous_unconfirmed_apply") =>
            {
                PanelStatus::UnconfirmedOwnership
            }
            Error::Conflict(_) => PanelStatus::ExternalChange,
            Error::MonitorTopologyChanged => PanelStatus::TopologyChanged,
            Error::RecoveryPending(_) => PanelStatus::RecoveryFailed,
            Error::Backend(_) | Error::Busy | Error::TransactionPending => {
                if self.has_pending_record {
                    PanelStatus::RecoveryAvailable
                } else {
                    PanelStatus::OperationFailed
                }
            }
            _ if self.has_pending_record => PanelStatus::RecoveryAvailable,
            _ => PanelStatus::OperationFailed,
        };
    }
}

fn is_local_image_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        crate::win32::is_local_image_volume(path)
    }
    #[cfg(not(windows))]
    {
        path.is_absolute()
    }
}

fn valid_local_image(path: &Path) -> bool {
    let Some(path_text) = path.to_str() else {
        return false;
    };
    if !path.is_absolute()
        || validate_local_windows_path(path_text).is_err()
        || !is_local_image_path(path)
        || !matches!(
            path.extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("bmp" | "jpg" | "jpeg" | "png")
        )
        || !matches!(fs::metadata(path), Ok(metadata) if metadata.is_file())
    {
        return false;
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut signature = [0u8; 8];
    let Ok(count) = file.read(&mut signature) else {
        return false;
    };
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("bmp") => count >= 2 && &signature[..2] == b"BM",
        Some("jpg" | "jpeg") => count >= 3 && signature[..3] == [0xff, 0xd8, 0xff],
        Some("png") => count >= 8 && signature == [137, 80, 78, 71, 13, 10, 26, 10],
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::self_check::{TestBackend, TestDirectory};

    #[test]
    fn selecting_and_opening_do_not_write_until_apply_is_requested() {
        let root = TestDirectory::new("selection");
        let image = root.image("selected.png");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let profile = root.path().join("profile");
        let mut panel = Panel::open_in(&profile, backend).unwrap();

        assert!(!profile.exists());
        assert_eq!(panel.select_image(&image), PanelStatus::ImageSelected);
        assert_eq!(observer.setter_calls(), 0);
        assert!(!profile.exists());
        assert_eq!(
            panel.apply_preview(),
            PanelStatus::PreviewActive,
            "only the explicit apply action should invoke the fake setter"
        );
        assert_eq!(observer.setter_calls(), 2);
    }

    #[test]
    fn close_restores_original_wallpapers_and_keeps_original_placement() {
        let root = TestDirectory::new("close-restore");
        let image = root.image("preview.jpg");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let original = observer.state();
        let mut panel = Panel::open_in(root.path().join("profile"), backend).unwrap();

        panel.select_image(image);
        assert_eq!(panel.apply_preview(), PanelStatus::PreviewActive);
        assert_eq!(observer.state().placement, original.placement);
        assert!(panel.request_close(), "successful restoration allows close");
        assert_eq!(panel.status(), PanelStatus::Restored);
        assert_eq!(observer.state(), original);
        assert!(panel.request_close());
        assert!(!root
            .path()
            .join("profile")
            .join("wallpaper-wal-v1.json")
            .exists());
    }

    #[test]
    fn reopened_panel_offers_explicit_recovery_without_restoring_on_open() {
        let root = TestDirectory::new("restart-recovery");
        let image = root.image("preview.png");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let original = observer.state();
        let profile = root.path().join("profile");

        {
            let mut first = Panel::open_in(&profile, backend).unwrap();
            first.select_image(&image);
            assert_eq!(first.apply_preview(), PanelStatus::PreviewActive);
        }
        assert_ne!(observer.state(), original);
        let writes_at_reopen = observer.setter_calls();
        let mut reopened = Panel::open_in(&profile, observer.clone()).unwrap();
        assert_eq!(reopened.status(), PanelStatus::RecoveryAvailable);
        assert!(reopened.can_restore());
        assert_eq!(observer.setter_calls(), writes_at_reopen);
        assert_ne!(observer.state(), original);

        assert_eq!(reopened.restore(), PanelStatus::Restored);
        assert_eq!(observer.state(), original);
        assert!(!profile.join("wallpaper-wal-v1.json").exists());
    }

    #[test]
    fn manual_change_is_reported_and_never_overwritten_on_close_or_recovery() {
        let root = TestDirectory::new("external-change");
        let image = root.image("preview.png");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let monitor = "PANEL-TEST-DISPLAY-1";
        let mut panel = Panel::open_in(root.path().join("profile"), backend).unwrap();
        panel.select_image(image);
        assert_eq!(panel.apply_preview(), PanelStatus::PreviewActive);

        observer.external_set(monitor, r"C:\user-manual-change.png");
        let changed_monitor_writes = observer.set_calls_for(monitor);
        assert!(!panel.request_close());
        assert_eq!(panel.status(), PanelStatus::ExternalChange);
        assert_eq!(
            observer.state().monitors[0].path.as_deref(),
            Some(r"C:\user-manual-change.png")
        );
        assert_eq!(observer.set_calls_for(monitor), changed_monitor_writes);
        assert_eq!(
            observer.state().monitors[1].path.as_deref(),
            Some(r"D:\isolated-test\original-two.png")
        );
        assert!(root
            .path()
            .join("profile")
            .join("wallpaper-wal-v1.json")
            .exists());

        let writes_before_recovery = observer.setter_calls();
        assert_eq!(panel.restore(), PanelStatus::ExternalChange);
        assert_eq!(observer.setter_calls(), writes_before_recovery);
        assert_eq!(observer.set_calls_for(monitor), changed_monitor_writes);
        assert_eq!(
            observer.state().monitors[0].path.as_deref(),
            Some(r"C:\user-manual-change.png")
        );
    }

    #[test]
    fn interrupted_uncertain_write_is_visible_and_never_claimed_on_reopen() {
        let root = TestDirectory::new("uncertain-ownership");
        let image = root.image("preview.png");
        let backend = TestBackend::new().fail_after_first_write();
        let observer = backend.clone();
        let profile = root.path().join("profile");
        let mut panel = Panel::open_in(&profile, backend).unwrap();
        panel.select_image(image);
        assert_eq!(panel.apply_preview(), PanelStatus::UnconfirmedOwnership);
        assert!(panel.status_message().contains("归属尚未确认"));

        let before = observer.state();
        let calls = observer.setter_calls();
        let mut reopened = Panel::open_in(&profile, observer.clone()).unwrap();
        assert_eq!(reopened.status(), PanelStatus::RecoveryAvailable);
        assert_eq!(reopened.restore(), PanelStatus::UnconfirmedOwnership);
        assert_eq!(observer.state(), before);
        assert_eq!(observer.setter_calls(), calls);
    }

    #[test]
    fn corrupt_or_future_journal_is_read_only_and_blocks_apply() {
        for (name, bytes) in [
            ("corrupt", br"{bad json".as_slice().to_vec()),
            (
                "future",
                br#"{"version":999,"transaction_id":"future"}"#.as_slice().to_vec(),
            ),
        ] {
            let root = TestDirectory::new(name);
            let profile = root.path().join("profile");
            fs::create_dir_all(&profile).unwrap();
            let journal = profile.join("wallpaper-wal-v1.json");
            fs::write(&journal, &bytes).unwrap();
            let backend = TestBackend::new();
            let observer = backend.clone();
            let mut panel = Panel::open_in(&profile, backend).unwrap();
            assert_eq!(panel.status(), PanelStatus::ProtectedJournal);
            assert!(!panel.can_apply_preview());
            assert_eq!(panel.restore(), PanelStatus::ProtectedJournal);
            assert_eq!(fs::read(journal).unwrap(), bytes);
            assert_eq!(observer.setter_calls(), 0);
        }
    }

    #[test]
    fn unsupported_image_and_missing_image_are_rejected_before_backend_access() {
        let root = TestDirectory::new("invalid-image");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let mut panel = Panel::open_in(root.path().join("profile"), backend).unwrap();
        assert_eq!(
            panel.select_image(root.path().join("not-found.png")),
            PanelStatus::InvalidImage
        );
        let text = root.image("text.txt");
        assert_eq!(panel.select_image(text), PanelStatus::InvalidImage);
        let malformed = root.path().join("not-a-png.png");
        fs::write(&malformed, b"not a png").unwrap();
        assert_eq!(panel.select_image(malformed), PanelStatus::InvalidImage);
        assert_eq!(observer.setter_calls(), 0);
    }
}
