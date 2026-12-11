use harbor_wallpaper_core::{
    BackendError, CompareSet, DesktopState, MonitorWallpaper, WallpaperBackend,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

#[derive(Clone)]
pub(crate) struct TestBackend {
    shared: Arc<Mutex<TestState>>,
}

struct TestState {
    desktop: DesktopState,
    setters: usize,
    setter_history: Vec<(Option<String>, Option<String>)>,
    fail_after_first_write: bool,
}

impl TestBackend {
    pub(crate) fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(TestState {
                desktop: DesktopState::new(
                    4,
                    vec![
                        MonitorWallpaper::new(
                            "PANEL-TEST-DISPLAY-1",
                            Some(r"C:\isolated-test\original-one.jpg".into()),
                        ),
                        MonitorWallpaper::new(
                            "PANEL-TEST-DISPLAY-2",
                            Some(r"D:\isolated-test\original-two.png".into()),
                        ),
                    ],
                )
                .unwrap(),
                setters: 0,
                setter_history: Vec::new(),
                fail_after_first_write: false,
            })),
        }
    }

    #[cfg(test)]
    pub(crate) fn fail_after_first_write(self) -> Self {
        self.shared.lock().unwrap().fail_after_first_write = true;
        self
    }

    pub(crate) fn setter_calls(&self) -> usize {
        self.shared.lock().unwrap().setters
    }

    pub(crate) fn set_calls_for(&self, monitor_id: &str) -> usize {
        self.shared
            .lock()
            .unwrap()
            .setter_history
            .iter()
            .filter(|(id, _)| id.as_deref() == Some(monitor_id))
            .count()
    }

    pub(crate) fn state(&self) -> DesktopState {
        self.shared.lock().unwrap().desktop.clone()
    }

    pub(crate) fn external_set(&self, monitor_id: &str, path: &str) {
        let mut state = self.shared.lock().unwrap();
        let monitor = state
            .desktop
            .monitors
            .iter_mut()
            .find(|monitor| monitor.monitor_id == monitor_id)
            .expect("test monitor exists");
        monitor.path = Some(path.into());
    }

    fn after_set(
        &self,
        monitor_id: Option<&str>,
        desired: Option<&str>,
    ) -> Result<CompareSet, BackendError> {
        let mut state = self.shared.lock().unwrap();
        state.setters += 1;
        state
            .setter_history
            .push((monitor_id.map(str::to_owned), desired.map(str::to_owned)));
        let fail = state.fail_after_first_write && state.setters == 1;
        if fail {
            state.fail_after_first_write = false;
        }
        if fail {
            Err(BackendError::new("injected outcome ambiguity"))
        } else {
            Ok(CompareSet::Changed)
        }
    }
}

impl WallpaperBackend for TestBackend {
    fn snapshot(&mut self) -> Result<DesktopState, BackendError> {
        Ok(self.state())
    }

    fn compare_exchange_monitor(
        &mut self,
        monitor_id: &str,
        expected: &Option<String>,
        desired: &Option<String>,
    ) -> Result<CompareSet, BackendError> {
        {
            let mut state = self.shared.lock().unwrap();
            let Some(monitor) = state
                .desktop
                .monitors
                .iter_mut()
                .find(|monitor| monitor.monitor_id == monitor_id)
            else {
                return Ok(CompareSet::Conflict);
            };
            if &monitor.path == desired {
                return Ok(CompareSet::AlreadyDesired);
            }
            if &monitor.path != expected {
                return Ok(CompareSet::Conflict);
            }
            monitor.path.clone_from(desired);
        }
        self.after_set(Some(monitor_id), desired.as_deref())
    }

    fn compare_exchange_placement(
        &mut self,
        expected: u32,
        desired: u32,
    ) -> Result<CompareSet, BackendError> {
        {
            let mut state = self.shared.lock().unwrap();
            if state.desktop.placement == desired {
                return Ok(CompareSet::AlreadyDesired);
            }
            if state.desktop.placement != expected {
                return Ok(CompareSet::Conflict);
            }
            state.desktop.placement = desired;
        }
        self.after_set(None, None)
    }
}

pub(crate) struct TestDirectory(PathBuf);

impl TestDirectory {
    pub(crate) fn new(purpose: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "harbor-wallpaper-panel-{}-{}-{purpose}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create isolated wallpaper-panel test directory");
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn image(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        let bytes: &[u8] = match path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("bmp") => b"BM\x00\x00",
            Some("jpg" | "jpeg") => b"\xff\xd8\xff\x00",
            _ => b"\x89PNG\r\n\x1a\n",
        };
        fs::write(&path, bytes).expect("write isolated image fixture");
        path
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn run() -> Result<(), String> {
    let root = TestDirectory::new("self-check");
    let image = root.image("preview.png");
    let backend = TestBackend::new();
    let observer = backend.clone();
    let original = observer.state();
    let profile = root.path().join("isolated-profile");
    let mut panel = super::Panel::open_in(&profile, backend)?;
    if profile.exists() || observer.setter_calls() != 0 {
        return Err("isolated panel open was not read-only".into());
    }
    if panel.select_image(&image) != super::PanelStatus::ImageSelected
        || observer.setter_calls() != 0
        || profile.exists()
    {
        return Err("isolated image selection changed state before explicit apply".into());
    }
    if panel.apply_preview() != super::PanelStatus::PreviewActive
        || observer.setter_calls() != original.monitors.len()
    {
        return Err("injected preview apply failed".into());
    }
    if panel.restore() != super::PanelStatus::Restored
        || observer.state() != original
        || observer.setter_calls() != original.monitors.len() * 2
        || profile.join("wallpaper-wal-v1.json").exists()
    {
        return Err("injected preview restore failed".into());
    }
    Ok(())
}
