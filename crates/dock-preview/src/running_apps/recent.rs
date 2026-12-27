use super::*;
use std::time::{Duration, Instant};

const VISIBLE: usize = 3;
const HISTORY: usize = 12;

pub(crate) struct RecentItem {
    pub app: RunningApp,
    pub target: Option<WindowTarget>,
}

pub(crate) struct RecentApps {
    enabled: bool,
    last: Option<WindowTarget>,
    items: Vec<RecentItem>,
    launch: Option<(String, Instant)>,
}

impl RecentApps {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            last: None,
            items: Vec::new(),
            launch: None,
        }
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        if enabled != self.enabled {
            *self = Self::new(enabled);
        }
    }

    pub(crate) fn forget(&mut self, path: Option<&Path>) {
        let key = path.map(path_key);
        self.items
            .retain(|item| key.as_ref().is_some_and(|key| *key != item.app.key));
    }

    pub(crate) fn begin_launch(&mut self, path: &Path) -> Option<&RecentItem> {
        let key = path_key(path);
        let item = self.items.iter().find(|item| item.app.key == key)?;
        if self.launch.as_ref().is_some_and(|(last, time)| {
            last == &key && time.elapsed() < Duration::from_millis(1400)
        }) {
            return None;
        }
        self.launch = Some((key, Instant::now()));
        Some(item)
    }

    pub(crate) fn observe(&mut self, cache: &mut HashMap<String, PinArt>) {
        if !self.enabled {
            return;
        }
        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid = 0;
        if hwnd != 0 {
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
            }
        }
        let target = WindowTarget { hwnd, pid };
        if self.last == Some(target) {
            return;
        }
        self.last = Some(target);
        let own_pid = std::process::id();
        if pid == 0 || pid == own_pid || application_pid(hwnd, own_pid) != Some(pid) {
            return;
        }
        if window_title(hwnd).trim().is_empty() {
            self.last = None;
            return;
        }
        if let Some(path) = process_image_path(pid) {
            self.note_target(path, Some(target), cache);
        }
    }

    pub(crate) fn note(&mut self, path: PathBuf, cache: &mut HashMap<String, PinArt>) {
        self.note_target(path, None, cache);
    }

    fn note_target(&mut self, path: PathBuf, target: Option<WindowTarget>, cache: &mut HashMap<String, PinArt>) {
        let key = path_key(&path);
        let name = key.rsplit('\\').next().unwrap_or_default();
        if !self.enabled
            || !name.ends_with(".exe")
            || system_overlay(name)
            || matches!(
                name,
                "msedge.exe"
                    | "applicationframehost.exe"
                    | "harbordock.exe"
                    | "harbordesk.exe"
                    | "runtimebroker.exe"
                    | "dllhost.exe"
                    | "rundll32.exe"
                    | "conhost.exe"
                    | "msedgewebview2.exe"
            )
            || key.contains("\\windowsapps\\")
        {
            return;
        }
        if let Some(index) = self.items.iter().position(|item| item.app.key == key) {
            self.items[..=index].rotate_right(1);
            self.items[0].target = target;
            return;
        }
        let Ok(exe_path) = harbor_dock_pins::checked_item(&path, false) else {
            return;
        };
        let title = friendly_name(&exe_path, "");
        let art = cache
            .entry(key.clone())
            .or_insert_with(|| pin_art::load_from_path_or_hwnd(&exe_path, 0, &title))
            .clone();
        self.items.insert(
            0,
            RecentItem {
                app: RunningApp { key, exe_path, title, art },
                target,
            },
        );
        self.items.truncate(HISTORY);
    }

    pub(crate) fn visible(
        &mut self,
        pinned: &HashSet<String>,
        windows: &WindowGroups,
    ) -> Vec<RunningApp> {
        let mut visible = Vec::with_capacity(VISIBLE);
        self.items.retain(|item| {
            let app = &item.app;
            if pinned.contains(&app.key) {
                return false;
            }
            if visible.len() == VISIBLE || windows.contains_key(&app.key) {
                return true;
            }
            if !app.exe_path.is_file() {
                return false;
            }
            visible.push(app.clone());
            true
        });
        visible
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn recent_history_deduplicates_and_omits_pinned_and_overflow_windows() {
        let root = std::env::temp_dir().join(format!("HarborDock-recent-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut state = RecentApps::new(true);
        let mut cache = HashMap::new();
        let apps: Vec<_> = (0..15)
            .map(|index| root.join(format!("Sample{index}.exe")))
            .collect();
        for app in &apps {
            fs::write(app, []).unwrap();
            state.note(app.clone(), &mut cache);
        }
        assert_eq!(state.items.len(), HISTORY);
        for name in [
            "msedge.exe",
            "ApplicationFrameHost.exe",
            "HarborDock.exe",
            "SearchHost.exe",
        ] {
            let path = root.join(name);
            fs::write(&path, []).unwrap();
            state.note(path.clone(), &mut cache);
            fs::remove_file(path).unwrap();
        }
        assert_eq!(state.items[0].app.exe_path, apps[14]);
        state.note(
            PathBuf::from(apps[5].to_string_lossy().to_uppercase().replace('\\', "/")),
            &mut cache,
        );
        assert_eq!(state.items[0].app.exe_path, apps[5]);
        assert_eq!(
            state
                .items
                .iter()
                .filter(|item| item.app.exe_path == apps[5])
                .count(),
            1
        );
        let pinned = HashSet::from([path_key(&apps[14])]);
        let mut windows = WindowGroups::new();
        for app in &apps[..=MAX_RUNNING_APPS] {
            windows.insert(
                path_key(app),
                vec![AppWindow {
                    target: WindowTarget { pid: 10, hwnd: 11 },
                    program: "sample.exe".into(),
                    title: "Sample".into(),
                    minimized: true,
                }],
            );
        }
        let visible = state.visible(&pinned, &windows);
        assert_eq!(visible.len(), VISIBLE);
        assert_eq!(visible[0].exe_path, apps[13]);
        assert!(!visible
            .iter()
            .any(|item| windows.contains_key(&item.key) || pinned.contains(&item.key)));
        windows.remove(&path_key(&apps[5]));
        assert_eq!(state.visible(&pinned, &windows)[0].exe_path, apps[5]);
        let last = WindowTarget { hwnd: 99, pid: 100 };
        state.note_target(apps[5].clone(), Some(WindowTarget { hwnd: 1, pid: 2 }), &mut cache);
        state.note_target(apps[5].clone(), Some(last), &mut cache);
        assert_eq!(state.begin_launch(&apps[5]).unwrap().target, Some(last));
        assert!(state.begin_launch(&apps[5]).is_none());
        state.forget(Some(&apps[5]));
        assert!(state.begin_launch(&apps[5]).is_none());
        fs::remove_file(&apps[13]).unwrap();
        assert_eq!(state.visible(&pinned, &windows)[0].exe_path, apps[12]);
        state.forget(None);
        assert!(state.items.is_empty());
        state.note(apps[5].clone(), &mut cache);
        state.set_enabled(false);
        state.note(apps[6].clone(), &mut cache);
        assert!(state.items.is_empty());
        for (index, app) in apps.iter().enumerate() {
            if index != 13 {
                fs::remove_file(app).unwrap();
            }
        }
        fs::remove_dir(root).unwrap();
    }
}
