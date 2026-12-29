use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
        FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    },
    System::Threading::WaitForSingleObject,
};

struct Registration(HANDLE);

impl Registration {
    fn open(root: &Path) -> Option<Self> {
        let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        let handle = unsafe { FindFirstChangeNotificationW(wide.as_ptr(), 0, filter) };
        (handle != INVALID_HANDLE_VALUE && handle != 0).then(|| Self(handle))
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0); }
    }
}

#[derive(Default)]
pub(super) struct DirectoryChanges {
    pub(super) roots: Vec<PathBuf>,
    handles: Vec<Registration>,
    refresh: Option<Instant>,
}

impl DirectoryChanges {
    fn register(&mut self, roots: Vec<PathBuf>) {
        self.handles = roots.iter().filter_map(|root| Registration::open(root)).collect();
        let retry = if self.handles.len() == roots.len() { 60 } else { 2 };
        self.refresh = Some(Instant::now() + Duration::from_secs(retry));
        self.roots = roots;
    }

    pub(super) fn triggered(&mut self) -> bool {
        if self.refresh.is_none_or(|deadline| Instant::now() >= deadline) {
            self.register(super::desktop_roots());
            return true;
        }
        let mut changed = false;
        for handle in &self.handles {
            match unsafe { WaitForSingleObject(handle.0, 0) } {
                WAIT_TIMEOUT => continue,
                WAIT_OBJECT_0 if unsafe { FindNextChangeNotification(handle.0) } != 0 => changed = true,
                _ => {
                    self.refresh = None;
                    return true;
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn notification_rearms_after_create_and_rename_and_closes_cleanly() {
        let root = std::env::temp_dir().join(harbor_update_installer::nonce());
        fs::create_dir(&root).unwrap();
        let mut watcher = DirectoryChanges::default();
        watcher.register(vec![root.clone()]);
        assert_eq!(watcher.handles.len(), 1);
        assert!(!watcher.triggered());
        for path in ["download.part", "完成.zip"] {
            if path.ends_with("part") {
                fs::write(root.join(path), "data").unwrap();
            } else {
                fs::rename(root.join("download.part"), root.join(path)).unwrap();
            }
            assert_eq!(unsafe { WaitForSingleObject(watcher.handles[0].0, 1000) }, WAIT_OBJECT_0);
            assert!(watcher.triggered());
        }
        drop(watcher);
        fs::remove_file(root.join("完成.zip")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
