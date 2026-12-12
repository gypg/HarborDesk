//! Versioned, atomic countdown-days storage.
//!
//! The snapshot comparison and persistent OS lock prevent stale processes from
//! silently replacing a newer event list. The old clock sidecar lives in a
//! different directory and is never read or touched here.
//! Plain .35 documents keep using v1. The first rich edit atomically creates
//! v2 while preserving v1 byte-for-byte for rollback. Once v2 exists it remains
//! authoritative, including after all rich events are deleted. Future versions
//! or changed snapshots in either sidecar block writes without touching data.

use crate::model::{
    format_date, parse_date, CountMode, Document, Event, EventOptions, Preset, MAX_EVENTS,
};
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
const V2_FILE_NAME: &str = "countdown-days-v2.json";
const VERSION: u32 = 2;
const MAX_BYTES: u64 = 256 * 1024;
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

// Keep the .35 schema exact, including rejection of even null new fields.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyEventRecord {
    id: u64,
    title: String,
    date: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyRecord {
    version: u32,
    next_id: u64,
    events: Vec<LegacyEventRecord>,
    position: Option<(i32, i32)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventRecord {
    id: u64,
    title: String,
    date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    yearly: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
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
    fn from_document(document: &Document, version: u32) -> Self {
        Self {
            version,
            next_id: document.next_id,
            events: document
                .events
                .iter()
                .map(|event| EventRecord {
                    id: event.id,
                    title: event.title.clone(),
                    date: format_date(event.date),
                    preset: (version == VERSION).then(|| event.options.preset.key().to_owned()),
                    yearly: (version == VERSION).then_some(event.options.yearly),
                    mode: (version == VERSION).then(|| event.options.mode.key().to_owned()),
                })
                .collect(),
            position: document.position,
        }
    }

    fn into_document(self, expected_version: u32) -> Result<Document, String> {
        if self.version != expected_version || !(1..=VERSION).contains(&self.version) {
            return Err(format!("尚不支持倒数日配置版本 {}", self.version));
        }
        if self.events.len() > MAX_EVENTS {
            return Err(format!("倒数日配置超过 {MAX_EVENTS} 条事件"));
        }
        let version = self.version;
        let events = self
            .events
            .into_iter()
            .map(|event| {
                let options = if version == 1 {
                    if event.preset.is_some() || event.yearly.is_some() || event.mode.is_some() {
                        return Err("v1 倒数日包含新字段，原文件保持不变".into());
                    }
                    EventOptions::default()
                } else {
                    EventOptions {
                        preset: Preset::parse(event.preset.as_deref().ok_or("v2 事件缺少预设")?)?,
                        yearly: event.yearly.ok_or("v2 事件缺少年度重复设置")?,
                        mode: CountMode::parse(
                            event.mode.as_deref().ok_or("v2 事件缺少计数方式")?,
                        )?,
                    }
                };
                Ok(Event {
                    id: event.id,
                    title: event.title,
                    date: parse_date(&event.date)?,
                    options,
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
    legacy_snapshot: Option<Vec<u8>>,
    modern_snapshot: Option<Vec<u8>>,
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
        // v2 is authoritative once present. A corrupt/future v2 must not
        // silently fall back and later overwrite richer data.
        let modern_snapshot = read_snapshot(&dir.join(V2_FILE_NAME))?;
        let legacy_snapshot = read_snapshot(&dir.join(FILE_NAME))?;
        let document = if let Some(bytes) = &modern_snapshot {
            decode(bytes, VERSION)?
        } else if let Some(bytes) = &legacy_snapshot {
            decode(bytes, 1)?
        } else {
            Document::default()
        };
        Ok(Self {
            dir: dir.to_owned(),
            document,
            legacy_snapshot,
            modern_snapshot,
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
        // Both files are guarded by the original v1 lock, so a legacy
        // writer and a new writer cannot migrate the same snapshot at once.
        if read_snapshot(&self.dir.join(FILE_NAME))? != self.legacy_snapshot
            || read_snapshot(&self.dir.join(V2_FILE_NAME))? != self.modern_snapshot
        {
            return Err("倒数日配置已被其他进程更改；原文件保持不变".to_owned());
        }
        let use_v2 = self.modern_snapshot.is_some() || document.needs_v2();
        let (name, version, expected) = if use_v2 {
            (V2_FILE_NAME, VERSION, self.modern_snapshot.as_deref())
        } else {
            (FILE_NAME, 1, self.legacy_snapshot.as_deref())
        };
        let target = self.dir.join(name);
        let mut bytes = serde_json::to_vec_pretty(&Record::from_document(document, version))
            .map_err(|error| format!("编码倒数日配置失败：{error}"))?;
        bytes.push(b'\n');
        commit_atomic(&self.dir, &target, &bytes, expected)?;
        self.document = document.clone();
        if use_v2 {
            self.modern_snapshot = Some(bytes);
        } else {
            self.legacy_snapshot = Some(bytes);
        }
        Ok(())
    }
}

fn decode(bytes: &[u8], expected_version: u32) -> Result<Document, String> {
    let damaged = |error: serde_json::Error| format!("倒数日配置损坏，原文件保持不变：{error}");
    let record = if expected_version == 1 {
        let legacy: LegacyRecord = serde_json::from_slice(bytes).map_err(damaged)?;
        Record {
            version: legacy.version,
            next_id: legacy.next_id,
            position: legacy.position,
            events: legacy
                .events
                .into_iter()
                .map(|e| EventRecord {
                    id: e.id,
                    title: e.title,
                    date: e.date,
                    preset: None,
                    yearly: None,
                    mode: None,
                })
                .collect(),
        }
    } else {
        serde_json::from_slice(bytes).map_err(damaged)?
    };
    record.into_document(expected_version)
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
    let version = if path.file_name().is_some_and(|name| name == FILE_NAME) {
        1
    } else {
        VERSION
    };
    decode(&bytes, version)?;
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

    fn rich_options() -> EventOptions {
        EventOptions {
            preset: Preset::Custom,
            yearly: true,
            mode: CountMode::Down,
        }
    }

    #[test]
    fn legacy_35_load_edit_and_read_only_open_preserve_exact_schema() {
        let dir = TempDir::new();
        let path = dir.path().join(FILE_NAME);
        let original = br#"{"version":1,"next_id":8,"events":[{"id":7,"title":"old","date":"2024-02-29"}],"position":[-900,120]}"#;
        fs::write(&path, original).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let mut store = Store::open_in(dir.path()).unwrap();
        assert_eq!(store.document().events[0].options, EventOptions::default());
        store.save(&store.document().clone()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
        let mut doc = store.document().clone();
        doc.edit(7, "edited", date("2025-01-01")).unwrap();
        store.save(&doc).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["events"][0].as_object().unwrap().len(), 3);
        assert!(!dir.path().join(V2_FILE_NAME).exists());
    }

    #[test]
    fn migration_preserves_v1_bytes_mtime_and_reads_it_again_on_rollback() {
        let dir = TempDir::new();
        let legacy = dir.path().join(FILE_NAME);
        let mut store = Store::open_in(dir.path()).unwrap();
        let mut old = Document::default();
        old.add("legacy", date("2024-02-29")).unwrap();
        old.position = Some((-900, 120));
        store.save(&old).unwrap();
        let bytes = fs::read(&legacy).unwrap();
        let modified = fs::metadata(&legacy).unwrap().modified().unwrap();
        let mut next = old.clone();
        next.add_with_options("birthday", date("2024-02-29"), rich_options())
            .unwrap();
        next.add_with_options(
            "anniversary",
            date("2024-01-01"),
            EventOptions {
                mode: CountMode::Up,
                ..EventOptions::default()
            },
        )
        .unwrap();
        next.add_with_options(
            "春节",
            date("2026-02-17"),
            EventOptions {
                preset: Preset::SpringFestival,
                ..EventOptions::default()
            },
        )
        .unwrap();
        store.save(&next).unwrap();
        let modern = dir.path().join(V2_FILE_NAME);
        let raw = fs::read(&modern).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(value["version"], 2);
        assert_eq!(value["events"][1]["yearly"], true);
        assert_eq!(value["events"][2]["mode"], "up");
        assert_eq!(value["events"][3]["preset"], "springFestival");
        assert_eq!(Store::open_in(dir.path()).unwrap().document(), &next);
        assert_eq!(fs::read(&legacy).unwrap(), bytes);
        assert_eq!(fs::metadata(&legacy).unwrap().modified().unwrap(), modified);
        // Removing v2 is an explicit rollback and makes the exact .35 data
        // readable again. No downgrade write occurs automatically.
        fs::remove_file(&modern).unwrap();
        let mut rolled_back = Store::open_in(dir.path()).unwrap();
        assert_eq!(rolled_back.document(), &old);
        let mut edited = old.clone();
        edited
            .edit(1, "rollback edited", date("2024-02-29"))
            .unwrap();
        rolled_back.save(&edited).unwrap();
        assert!(!modern.exists());
        assert_eq!(Store::open_in(dir.path()).unwrap().document(), &edited);
    }

    #[test]
    fn modern_empty_document_remains_authoritative_over_legacy() {
        let dir = TempDir::new();
        let mut store = Store::open_in(dir.path()).unwrap();
        let mut doc = Document::default();
        doc.add("old", date("2024-01-01")).unwrap();
        store.save(&doc).unwrap();
        doc.add_with_options("rich", date("2024-02-29"), rich_options())
            .unwrap();
        store.save(&doc).unwrap();
        doc.events.clear();
        store.save(&doc).unwrap();
        assert_eq!(Store::open_in(dir.path()).unwrap().document(), &doc);
        assert_eq!(doc.next_id, 3);
        assert_eq!(
            decode(&fs::read(dir.path().join(FILE_NAME)).unwrap(), 1)
                .unwrap()
                .events
                .len(),
            1
        );
    }

    #[test]
    fn future_or_malformed_modern_never_falls_back_or_gets_overwritten() {
        let dir = TempDir::new();
        let mut store = Store::open_in(dir.path()).unwrap();
        let mut old = Document::default();
        old.add("old", date("2024-01-01")).unwrap();
        store.save(&old).unwrap();
        let legacy = fs::read(dir.path().join(FILE_NAME)).unwrap();
        let modern = dir.path().join(V2_FILE_NAME);
        let mut changed = old.clone();
        changed
            .add_with_options("new", date("2024-02-29"), rich_options())
            .unwrap();
        for raw in [
            br#"{"version":3,"next_id":1,"events":[],"position":null}"#.as_slice(),
            br#"{"version":2,"next_id":2,"events":[{"id":1,"title":"bad","date":"2024-01-01","preset":"unknown","yearly":false,"mode":"down"}],"position":null}"#.as_slice(),
            br#"{"version":2,"next_id":2,"events":[{"id":1,"title":"bad","date":"2024-01-01","preset":"custom","yearly":false,"mode":"sideways"}],"position":null}"#.as_slice(),
            br#"{"version":2,"next_id":2,"events":[{"id":1,"title":"bad","date":"2024-01-01"}],"position":null}"#.as_slice(),
            br#"{"version":2,"next_id":1,"events":[],"position":null,"future":true}"#.as_slice(),
            b"{broken".as_slice(),
        ] {
            fs::write(&modern,raw).unwrap();let modified=fs::metadata(&modern).unwrap().modified().unwrap();
            assert!(Store::open_in(dir.path()).is_err());assert!(store.save(&changed).is_err());
            assert_eq!(fs::read(&modern).unwrap(),raw);assert_eq!(fs::metadata(&modern).unwrap().modified().unwrap(),modified);
            assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(),legacy);
        }
    }

    #[test]
    fn new_fields_even_null_in_legacy_are_rejected_and_preserved() {
        let dir = TempDir::new();
        for raw in [
            br#"{"version":1,"next_id":2,"events":[{"id":1,"title":"old","date":"2024-01-01","preset":null}],"position":null}"#.as_slice(),
            br#"{"version":1,"next_id":2,"events":[{"id":1,"title":"old","date":"2024-01-01","yearly":true}],"position":null}"#.as_slice(),
        ] {
            fs::write(dir.path().join(FILE_NAME),raw).unwrap();
            assert!(Store::open_in(dir.path()).is_err());assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(),raw);
        }
    }

    #[test]
    fn stale_migration_and_legacy_writer_changes_block_rich_writes() {
        let dir = TempDir::new();
        let mut first = Store::open_in(dir.path()).unwrap();
        let mut stale = Store::open_in(dir.path()).unwrap();
        let mut rich = Document::default();
        rich.add_with_options("rich", date("2024-02-29"), rich_options())
            .unwrap();
        first.save(&rich).unwrap();
        let modern = fs::read(dir.path().join(V2_FILE_NAME)).unwrap();
        assert!(stale.save(&rich).is_err());
        assert_eq!(fs::read(dir.path().join(V2_FILE_NAME)).unwrap(), modern);
        let legacy = br#"{"version":1,"next_id":1,"events":[],"position":null}"#;
        fs::write(dir.path().join(FILE_NAME), legacy).unwrap();
        let mut next = rich.clone();
        next.position = Some((123, 456));
        assert!(first.save(&next).is_err());
        assert_eq!(fs::read(dir.path().join(V2_FILE_NAME)).unwrap(), modern);
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), legacy);
    }
}
