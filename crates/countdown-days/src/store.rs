//! Versioned, atomic countdown-days storage.
//!
//! The snapshot comparison and persistent OS lock prevent stale processes from
//! silently replacing a newer event list. The old clock sidecar lives in a
//! different directory and is never read or touched here.

use crate::model::{format_date, parse_date, Document, Event, MAX_EVENTS};
use harbor_calendar_widget::Date;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

const FILE_NAME: &str = "countdown-days-v1.json";
const LOCK_NAME: &str = ".countdown-days-v1.lock";
const VERSION: u32 = 1;
const MAX_BYTES: u64 = 256 * 1024;
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventRecord {
    id: u64,
    title: String,
    date: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    next_id: u64,
    events: Vec<EventRecord>,
    position: Option<(i32, i32)>,
}

impl Record {
    fn from_document(document: &Document) -> Self {
        Self {
            version: VERSION,
            next_id: document.next_id,
            events: document
                .events
                .iter()
                .map(|event| EventRecord {
                    id: event.id,
                    title: event.title.clone(),
                    date: format_date(event.date),
                })
                .collect(),
            position: document.position,
        }
    }

    fn into_document(self) -> Result<Document, String> {
        if self.version != VERSION {
            return Err(format!("尚不支持倒数日配置版本 {}", self.version));
        }
        if self.events.len() > MAX_EVENTS {
            return Err(format!("倒数日配置超过 {MAX_EVENTS} 条事件"));
        }
        let events = self
            .events
            .into_iter()
            .map(|event| {
                Ok(Event {
                    id: event.id,
                    title: event.title,
                    date: parse_date(&event.date)?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let document = Document {
            next_id: self.next_id,
            events,
            position: self.position,
        };
        document.validate()?;
        Ok(document)
    }
}

/// Store for a single independent sidecar.
pub struct Store {
    dir: PathBuf,
    document: Document,
    snapshot: Option<Vec<u8>>,
}

/// `%LOCALAPPDATA%/HarborDesk/CountdownDays`.
pub fn directory() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("HarborDesk").join("CountdownDays"))
        .ok_or_else(|| "找不到有效的 LOCALAPPDATA 倒数日配置目录".to_owned())
}

impl Store {
    /// Load the normal local sidecar. Missing configuration is returned as
    /// defaults without creating directories or files.
    pub fn open() -> Result<Self, String> {
        Self::open_in(&directory()?)
    }

    /// Load from an isolated directory (also used by tests and embedders).
    pub fn open_in(dir: &Path) -> Result<Self, String> {
        let path = dir.join(FILE_NAME);
        let snapshot = read_snapshot(&path)?;
        let document = match &snapshot {
            Some(bytes) => decode(bytes)?,
            None => Document::default(),
        };
        Ok(Self {
            dir: dir.to_owned(),
            document,
            snapshot,
        })
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Commit a deliberate user change. Byte-identical logical state is a
    /// no-op; malformed, newer-version, or stale external files are preserved.
    pub fn save(&mut self, document: &Document) -> Result<(), String> {
        document.validate()?;
        if &self.document == document {
            return Ok(());
        }

        fs::create_dir_all(&self.dir)
            .map_err(|error| format!("创建倒数日配置目录失败：{error}"))?;
        let _lock = WriterLock::acquire(&self.dir.join(LOCK_NAME))?;
        let target = self.dir.join(FILE_NAME);
        if read_snapshot(&target)? != self.snapshot {
            return Err("倒数日配置已被其他进程更改；原文件保持不变".to_owned());
        }

        let mut bytes = serde_json::to_vec_pretty(&Record::from_document(document))
            .map_err(|error| format!("编码倒数日配置失败：{error}"))?;
        bytes.push(b'\n');
        commit_atomic(&self.dir, &target, &bytes, self.snapshot.as_deref())?;
        self.document = document.clone();
        self.snapshot = Some(bytes);
        Ok(())
    }
}

fn decode(bytes: &[u8]) -> Result<Document, String> {
    let record: Record = serde_json::from_slice(bytes)
        .map_err(|error| format!("倒数日配置损坏，原文件保持不变：{error}"))?;
    record.into_document()
}

fn read_snapshot(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取倒数日配置失败：{error}")),
    };
    if !metadata.file_type().is_file() || metadata.len() > MAX_BYTES {
        return Err("倒数日配置文件类型不正确或超过大小限制；原文件保持不变".to_owned());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("倒数日配置不能是重解析点；原文件保持不变".to_owned());
        }
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("读取倒数日配置失败：{error}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("倒数日配置超过大小限制；原文件保持不变".to_owned());
    }
    decode(&bytes)?;
    Ok(Some(bytes))
}

/// Exclusive cross-process lock. On Windows a file share-mode lock is used;
/// Unix uses nonblocking `flock`. A busy UI writer returns promptly.
struct WriterLock {
    #[cfg(windows)]
    _file: File,
    #[cfg(unix)]
    file: File,
}

impl WriterLock {
    fn acquire(path: &Path) -> Result<Self, String> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::{
                Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION},
                Storage::FileSystem::FILE_SHARE_READ,
            };
            options.share_mode(FILE_SHARE_READ);
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
            loop {
                match options.open(path) {
                    Ok(file) => return Ok(Self { _file: file }),
                    Err(error)
                        if matches!(
                            error.raw_os_error(),
                            Some(code)
                                if code == ERROR_SHARING_VIOLATION as i32
                                    || code == ERROR_LOCK_VIOLATION as i32
                        ) =>
                    {
                        if std::time::Instant::now() >= deadline {
                            return Err("倒数日配置正忙，请稍后重试".to_owned());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(error) => return Err(format!("打开倒数日互斥锁失败：{error}")),
                }
            }
        }

        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let file = options
                .open(path)
                .map_err(|error| format!("打开倒数日互斥锁失败：{error}"))?;
            let result = unsafe {
                unix_lock::flock(file.as_raw_fd(), unix_lock::LOCK_EX | unix_lock::LOCK_NB)
            };
            if result != 0 {
                let error = std::io::Error::last_os_error();
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::PermissionDenied
                ) {
                    return Err("倒数日配置正忙，请稍后重试".to_owned());
                }
                return Err(format!("获取倒数日互斥锁失败：{error}"));
            }
            Ok(Self { file })
        }

        #[cfg(not(any(unix, windows)))]
        {
            let _ = (options, path);
            Err("当前平台不支持倒数日跨进程互斥".to_owned())
        }
    }
}

#[cfg(unix)]
impl Drop for WriterLock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        unsafe {
            unix_lock::flock(self.file.as_raw_fd(), unix_lock::LOCK_UN);
        }
    }
}

#[cfg(unix)]
mod unix_lock {
    use std::ffi::c_int;
    pub const LOCK_EX: c_int = 2;
    pub const LOCK_NB: c_int = 4;
    pub const LOCK_UN: c_int = 8;
    unsafe extern "C" {
        pub fn flock(fd: c_int, operation: c_int) -> c_int;
    }
}

fn temp_file(dir: &Path) -> Result<(PathBuf, File), String> {
    for _ in 0..256 {
        let path = dir.join(format!(
            ".countdown-days-{}-{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("创建倒数日临时文件失败：{error}")),
        }
    }
    Err("创建倒数日临时文件失败：临时名称已耗尽".to_owned())
}

#[cfg(windows)]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::GetLastError,
        Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    };
    let from: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
    let ok = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        Err(std::io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        ))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(source, target)
}

fn commit_atomic(
    dir: &Path,
    target: &Path,
    bytes: &[u8],
    expected: Option<&[u8]>,
) -> Result<(), String> {
    let (temporary, mut file) = temp_file(dir)?;
    let result: Result<(), String> = (|| {
        file.write_all(bytes)
            .map_err(|error| format!("写入倒数日临时文件失败：{error}"))?;
        file.sync_all()
            .map_err(|error| format!("同步倒数日临时文件失败：{error}"))?;
        drop(file);
        if read_snapshot(target)?.as_deref() != expected {
            return Err("倒数日配置在原子提交前发生更改".to_owned());
        }
        replace_file(&temporary, target).map_err(|error| format!("原子替换倒数日配置失败：{error}"))
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

pub(crate) fn self_check() -> Result<(), String> {
    let path = std::env::temp_dir().join(format!(
        "HarborCountdownDays-self-check-{}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).map_err(|error| format!("创建倒数日自检目录失败：{error}"))?;
    let result = (|| {
        let mut store = Store::open_in(&path)?;
        let mut changed = store.document().clone();
        changed.add("自检事件", Date::new(2024, 2, 29).unwrap())?;
        store.save(&changed)?;
        let reopened = Store::open_in(&path)?;
        if reopened.document() != &changed {
            return Err("倒数日重开恢复自检失败".to_owned());
        }
        Ok(())
    })();
    let removed = fs::remove_dir_all(&path);
    result?;
    removed.map_err(|error| format!("清理倒数日自检目录失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            loop {
                let dir = std::env::temp_dir().join(format!(
                    "HarborCountdownDays-test-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match fs::create_dir(&dir) {
                    Ok(()) => return Self(dir),
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create temp dir: {error}"),
                }
            }
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            assert!(self.0.starts_with(std::env::temp_dir()));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn date(text: &str) -> Date {
        crate::parse_date(text).unwrap()
    }

    #[test]
    fn open_add_save_and_restart_restore_exact_document() {
        let dir = TempDir::new();
        let mut store = Store::open_in(dir.path()).unwrap();
        assert_eq!(store.document(), &Document::default());
        assert!(!dir.path().join(FILE_NAME).exists());
        let mut doc = store.document().clone();
        doc.add("春节", date("2025-01-29")).unwrap();
        doc.position = Some((-1280, 360));
        store.save(&doc).unwrap();
        let reopened = Store::open_in(dir.path()).unwrap();
        assert_eq!(reopened.document(), &doc);
        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join(FILE_NAME)).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["events"][0]["date"], "2025-01-29");
    }

    #[test]
    fn unchanged_state_does_not_rewrite_file() {
        let dir = TempDir::new();
        let mut store = Store::open_in(dir.path()).unwrap();
        let mut doc = store.document().clone();
        doc.add("A", date("2024-02-29")).unwrap();
        store.save(&doc).unwrap();
        let target = dir.path().join(FILE_NAME);
        let bytes = fs::read(&target).unwrap();
        let modified = fs::metadata(&target).unwrap().modified().unwrap();
        store.save(&doc).unwrap();
        assert_eq!(fs::read(&target).unwrap(), bytes);
        assert_eq!(fs::metadata(&target).unwrap().modified().unwrap(), modified);
    }

    #[test]
    fn damaged_or_future_config_is_read_only_and_original_bytes_survive() {
        let dir = TempDir::new();
        let target = dir.path().join(FILE_NAME);
        for bytes in [
            b"{bad".to_vec(),
            br#"{"version":2,"next_id":1,"events":[],"position":null}"#.to_vec(),
            br#"{"version":1,"next_id":1,"events":[{"id":1,"title":"bad","date":"2023-02-29"}],"position":null}"#.to_vec(),
        ] {
            fs::write(&target, &bytes).unwrap();
            assert!(Store::open_in(dir.path()).is_err());
            assert_eq!(fs::read(&target).unwrap(), bytes);
            assert!(!dir.path().join(LOCK_NAME).exists());
        }
    }

    #[test]
    fn stale_writer_does_not_replace_newer_events() {
        let dir = TempDir::new();
        let mut first = Store::open_in(dir.path()).unwrap();
        let mut stale = Store::open_in(dir.path()).unwrap();
        let mut updated = first.document().clone();
        updated.add("first", date("2024-01-01")).unwrap();
        first.save(&updated).unwrap();
        let original = fs::read(dir.path().join(FILE_NAME)).unwrap();
        let mut loser = stale.document().clone();
        loser.add("stale", date("2025-01-01")).unwrap();
        assert!(stale.save(&loser).is_err());
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), original);
    }

    #[test]
    fn simultaneous_same_snapshot_writers_do_not_lose_update() {
        let dir = TempDir::new();
        let barrier = Arc::new(Barrier::new(3));
        let workers: Vec<_> = ["left", "right"]
            .into_iter()
            .map(|title| {
                let path = dir.path().to_owned();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    let mut store = Store::open_in(&path).unwrap();
                    let mut next = store.document().clone();
                    next.add(title, date("2026-12-11")).unwrap();
                    barrier.wait();
                    store.save(&next)
                })
            })
            .collect();
        barrier.wait();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
        assert_eq!(
            Store::open_in(dir.path()).unwrap().document().events.len(),
            1
        );
    }

    #[test]
    fn busy_writer_lock_is_prompt_and_preserves_target() {
        let dir = TempDir::new();
        let mut store = Store::open_in(dir.path()).unwrap();
        let mut initial = store.document().clone();
        initial.add("original", date("2024-01-01")).unwrap();
        store.save(&initial).unwrap();
        let original = fs::read(dir.path().join(FILE_NAME)).unwrap();
        let held = WriterLock::acquire(&dir.path().join(LOCK_NAME)).unwrap();
        let started = std::time::Instant::now();
        let mut next = initial.clone();
        next.add("busy", date("2025-01-01")).unwrap();
        assert!(store.save(&next).unwrap_err().contains("正忙"));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), original);
        drop(held);
        store.save(&next).unwrap();
    }
}
