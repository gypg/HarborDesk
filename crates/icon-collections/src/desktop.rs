//! 两桌面来源的非递归只读快照；通知只标脏，完整扫描负责对账。
use crate::{
    model::{path_key, stable_id},
    scope, Item, ItemKind, Snapshot,
};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct DesktopRoots {
    pub user: PathBuf,
    pub public: PathBuf,
}
impl DesktopRoots {
    pub fn controlled(user: PathBuf, public: PathBuf) -> Result<Self, String> {
        for p in [&user, &public] {
            scope::ordinary_chain(p)?;
            if !p.is_dir() {
                return Err("桌面来源不是目录".into());
            }
        }
        Ok(Self {
            user: scope::plain(&user)?,
            public: scope::plain(&public)?,
        })
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut paths = vec![self.user.clone()];
        if path_key(&self.user.to_string_lossy()) != path_key(&self.public.to_string_lossy()) {
            paths.push(self.public.clone());
        }
        paths
    }
    #[cfg(windows)]
    pub fn system() -> Result<Self, String> {
        use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
        fn known(id: &windows::core::GUID) -> Result<PathBuf, String> {
            let raw = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) }
                .map_err(|e| e.to_string())?;
            let text = unsafe { raw.to_string() }.map_err(|e| e.to_string());
            unsafe {
                CoTaskMemFree(Some(raw.0.cast()));
            }
            scope::plain(Path::new(&text?))
        }
        Ok(Self {
            user: known(&FOLDERID_Desktop)?,
            public: known(&FOLDERID_PublicDesktop)?,
        })
    }
}

pub struct Scan {
    pub snapshot: Snapshot,
    pub errors: Vec<String>,
}
pub fn scan(roots: &DesktopRoots) -> Scan {
    scan_interruptible(roots, &AtomicBool::new(false))
}
fn scan_interruptible(roots: &DesktopRoots, stop: &AtomicBool) -> Scan {
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    let mut bytes = 0usize;
    for (index, root) in roots.paths().into_iter().enumerate() {
        // 来源不可用不是空桌面，不能因此移除既有引用；
        // 但按 Lume 约定：Public Desktop 在部分系统上不存在时跳过而非判为失败，
        // 且允许 OneDrive Cloud Files 占位根目录（仍严格拒绝 symlink/junction）。
        if index > 0 {
            if let Err(err) = fs::symlink_metadata(&root) {
                if err.kind() == std::io::ErrorKind::NotFound {
                    continue;
                }
            }
        }
        if let Err(e) = scope::ordinary_desktop_root(&root) {
            errors.push(e);
            continue;
        }
        let list = match fs::read_dir(&root) {
            Ok(v) => v,
            Err(e) => {
                errors.push(e.to_string());
                continue;
            }
        };
        for child in list {
            if stop.load(Ordering::Acquire) {
                errors.push("桌面快照收到退出请求".into());
                break;
            }
            let result = (|| -> Result<(), String> {
                let child = match child {
                    Ok(v) => v,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                    Err(e) => return Err(e.to_string()),
                };
                let path = child.path();
                if child.file_name() == scope::DATA_DIR {
                    return Ok(());
                }
                let m = match fs::symlink_metadata(&path) {
                    Ok(v) => v,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                    Err(e) => return Err(e.to_string()),
                };
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if m.file_attributes() & (2 | 4) != 0 {
                        return Ok(());
                    }
                }
                // 不进入目录或重解析点；只记录入口本身。
                let text = path.to_str().ok_or("桌面入口不是有效 Unicode")?.to_owned();
                if !seen.insert(path_key(&text)) {
                    return Ok(());
                }
                bytes += text.len() + 256;
                if bytes > 32 * 1024 * 1024 {
                    return Err("桌面快照超过 32 MiB 资源预算".into());
                }
                #[cfg(windows)]
                let reparse = {
                    use std::os::windows::fs::MetadataExt;
                    m.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let reparse = m.file_type().is_symlink();
                let kind = if m.is_dir() {
                    ItemKind::Folder
                } else if path.extension().is_some_and(|e| {
                    matches!(
                        e.to_str().unwrap_or("").to_ascii_lowercase().as_str(),
                        "lnk" | "url" | "appref-ms"
                    )
                }) {
                    ItemKind::Shortcut
                } else {
                    ItemKind::File
                };
                let application = kind != ItemKind::Folder
                    && if !reparse
                        && path
                            .extension()
                            .is_some_and(|v| v.eq_ignore_ascii_case("lnk"))
                    {
                        crate::shortcut::target(&path)
                            .map(|p| application_path(&p))
                            .unwrap_or(true)
                    } else {
                        application_path(&path)
                    };
                entries.push((
                    Item {
                        id: stable_id(&path_key(&text)),
                        path: text,
                        original_path: None,
                        kind,
                        automatic: true,
                    },
                    application,
                ));
                Ok(())
            })();
            if let Err(e) = result {
                errors.push(e);
            }
        }
    }
    entries.sort_by_key(|(i, _)| path_key(&i.path));
    Scan {
        snapshot: Snapshot {
            entries,
            complete: errors.is_empty(),
        },
        errors,
    }
}
fn application_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "exe" | "com" | "bat" | "cmd" | "msi" | "appref-ms" | "url"
    )
}

pub struct Watcher {
    cancelled: Arc<AtomicBool>,
    stop: mpsc::Sender<()>,
    ready: mpsc::Receiver<Scan>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Watcher {
    pub fn start(roots: DesktopRoots) -> Result<Self, String> {
        let (stop, exit) = mpsc::channel();
        let (send, ready) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        let worker = thread::Builder::new()
            .name("organizer-desktop-read".into())
            .spawn(move || {
                let mut watch = Notifications::new(&roots);
                let mut dirty = Some(Instant::now());
                let mut reconciled = Instant::now();
                let mut pending = None;
                loop {
                    if exit.recv_timeout(Duration::from_millis(50))
                        != Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        break;
                    }
                    if watch.changed() {
                        dirty = Some(Instant::now() + Duration::from_millis(250));
                    }
                    if reconciled.elapsed() >= Duration::from_secs(30) && dirty.is_none() {
                        dirty = Some(Instant::now());
                    }
                    if dirty.is_some_and(|at| Instant::now() >= at) {
                        pending = Some(scan_interruptible(&roots, &worker_cancelled));
                        dirty = None;
                        reconciled = Instant::now();
                    }
                    if let Some(snapshot) = pending.take() {
                        match send.try_send(snapshot) {
                            Ok(()) => {}
                            Err(mpsc::TrySendError::Full(snapshot)) => pending = Some(snapshot),
                            Err(mpsc::TrySendError::Disconnected(_)) => break,
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancelled,
            stop,
            ready,
            worker: Some(worker),
        })
    }
    pub fn poll(&self) -> Option<Scan> {
        self.ready.try_recv().ok()
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        let _ = self.stop.send(());
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }
}

#[cfg(windows)]
struct Notifications(Vec<isize>);
#[cfg(windows)]
impl Notifications {
    fn new(roots: &DesktopRoots) -> Self {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::FindFirstChangeNotificationW;
        Self(
            roots
                .paths()
                .iter()
                .filter_map(|p| {
                    let raw: Vec<_> = p.as_os_str().encode_wide().chain(Some(0)).collect();
                    let h = unsafe {
                        FindFirstChangeNotificationW(raw.as_ptr(), 0, 1 | 2 | 4 | 8 | 16)
                    };
                    (h != -1 && h != 0).then_some(h)
                })
                .collect(),
        )
    }
    fn changed(&mut self) -> bool {
        use windows_sys::Win32::Storage::FileSystem::FindNextChangeNotification;
        #[link(name = "kernel32")]
        extern "system" {
            fn WaitForSingleObject(h: isize, ms: u32) -> u32;
        }
        let mut changed = false;
        for h in &self.0 {
            if unsafe { WaitForSingleObject(*h, 0) } == 0 {
                changed = true;
                unsafe {
                    FindNextChangeNotification(*h);
                }
            }
        }
        changed
    }
}
#[cfg(windows)]
impl Drop for Notifications {
    fn drop(&mut self) {
        for h in &self.0 {
            unsafe {
                windows_sys::Win32::Storage::FileSystem::FindCloseChangeNotification(*h);
            }
        }
    }
}
#[cfg(not(windows))]
struct Notifications;
#[cfg(not(windows))]
impl Notifications {
    fn new(_: &DesktopRoots) -> Self {
        Self
    }
    fn changed(&mut self) -> bool {
        false
    }
}
