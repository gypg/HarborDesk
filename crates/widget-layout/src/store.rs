use serde::{Deserialize, Serialize};
#[path = "position.rs"]
mod position;
pub use position::PositionStore;
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

/// Supported HarborDesk widgets. Each kind uses a separate sidecar and lock.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    Clock,
    Calendar,
    CountdownDays,
    Pomodoro,
    TodoAll,
    TodoToday,
    TodoDate,
    Almanac,
    Moments,
    TaskSeries,
    Subtasks,
}

impl Kind {
    const fn file_name(self) -> &'static str {
        match self {
            Self::Clock => "clock-v1.json",
            Self::Calendar => "calendar-v1.json",
            Self::CountdownDays => "countdown-days-v1.json",
            Self::Pomodoro => "pomodoro-v1.json",
            Self::TodoAll => "todo-all-v1.json",
            Self::TodoToday => "todo-today-v1.json",
            Self::TodoDate => "todo-date-v1.json",
            Self::Almanac => "almanac-v1.json",
            Self::Moments => "moments-v1.json",
            Self::TaskSeries => "task-series-v1.json",
            Self::Subtasks => "subtask-layout-v1.json",
        }
    }

    const fn lock_name(self) -> &'static str {
        match self {
            Self::Clock => ".clock-v1.lock",
            Self::Calendar => ".calendar-v1.lock",
            Self::CountdownDays => ".countdown-days-v1.lock",
            Self::Pomodoro => ".pomodoro-v1.lock",
            Self::TodoAll => ".todo-all-v1.lock",
            Self::TodoToday => ".todo-today-v1.lock",
            Self::TodoDate => ".todo-date-v1.lock",
            Self::Almanac => ".almanac-v1.lock",
            Self::Moments => ".moments-v1.lock",
            Self::TaskSeries => ".task-series-v1.lock",
            Self::Subtasks => ".subtask-layout-v1.lock",
        }
    }
}

/// A widget's user-selected fixed-size zoom and lock preference.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prefs {
    pub locked: bool,
    pub scale: u16,
}

impl Prefs {
    const fn defaults() -> Self {
        Self {
            locked: false,
            scale: 100,
        }
    }

    fn validate(self) -> Result<Self, String> {
        if SCALES.contains(&self.scale) {
            Ok(self)
        } else {
            Err(format!("不支持的组件缩放比例：{}%", self.scale))
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self::defaults()
    }
}

/// Supported component zoom values, expressed as percentages.
pub const SCALES: &[u16] = &[75, 100, 125, 150, 200];

const SCHEMA_VERSION: u32 = 1;
const MAX_SIDECAR_BYTES: u64 = 4096;
const LOCK_WAIT_LIMIT: std::time::Duration = std::time::Duration::from_millis(250);
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    prefs: Prefs,
}

impl Record {
    fn new(prefs: Prefs) -> Self {
        Self {
            version: SCHEMA_VERSION,
            prefs,
        }
    }

    fn decode(bytes: &[u8]) -> Result<Prefs, String> {
        let record: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if record.version != SCHEMA_VERSION {
            return Err(format!("不支持的组件布局配置版本：{}", record.version));
        }
        record.prefs.validate()
    }
}

/// Reads and conditionally updates one widget's independently stored preferences.
///
/// An open instance retains the exact on-disk snapshot. Saving under the
/// per-widget operating-system lock checks that snapshot again before the
/// atomic replacement, so stale or concurrent writers never overwrite a
/// change made since [`Store::open`].
pub struct Store {
    dir: PathBuf,
    kind: Kind,
    prefs: Prefs,
    snapshot: Option<Vec<u8>>,
}

/// Opens the widget-layout sidecar under `%LOCALAPPDATA%/HarborDesk/WidgetLayout`.
pub fn open(kind: Kind) -> Result<Store, String> {
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("HarborDesk").join("WidgetLayout"))
        .ok_or_else(|| "找不到有效的 LOCALAPPDATA 配置目录".to_owned())?;
    open_in(&dir, kind)
}

/// Opens a widget-layout sidecar in `dir`, for isolated tests and embedders.
///
/// A missing file produces the documented default without writing to disk.
/// Malformed and newer-version sidecars return an error and remain unchanged.
pub fn open_in(dir: &Path, kind: Kind) -> Result<Store, String> {
    let snapshot = read_snapshot(&dir.join(kind.file_name()))?;
    let prefs = match &snapshot {
        Some(bytes) => Record::decode(bytes)?,
        None => Prefs::defaults(),
    };

    Ok(Store {
        dir: dir.to_owned(),
        kind,
        prefs,
        snapshot,
    })
}

impl Store {
    /// Opens this widget's sidecar below `%LOCALAPPDATA%/HarborDesk/WidgetLayout`.
    pub fn open(kind: Kind) -> Result<Self, String> {
        open(kind)
    }

    /// Opens this widget's sidecar in the supplied directory.
    pub fn open_in(dir: &Path, kind: Kind) -> Result<Self, String> {
        open_in(dir, kind)
    }

    /// Returns the in-memory preferences loaded by `open` or last saved here.
    pub const fn prefs(&self) -> Prefs {
        self.prefs
    }

    /// Saves an explicit preference change; unchanged settings never write.
    ///
    /// The target is re-read under a persistent per-component file lock before
    /// committing, preventing concurrent independent processes from losing an
    /// update or replacing damaged/newer files.
    pub fn save(&mut self, prefs: Prefs) -> Result<(), String> {
        let prefs = prefs.validate()?;
        let target = self.dir.join(self.kind.file_name());
        self.check_snapshot(&target)?;
        if prefs == self.prefs {
            return Ok(());
        }

        fs::create_dir_all(&self.dir)
            .map_err(|error| format!("创建组件布局目录 {} 失败：{error}", self.dir.display()))?;

        let _lock = match WriterLock::acquire(&self.dir.join(self.kind.lock_name())) {
            Ok(lock) => lock,
            Err(error) => {
                // Reject an observed replacement even if its writer still owns
                // the lock while completing durable I/O. An unchanged snapshot
                // retains the original bounded busy/error result.
                self.check_snapshot(&target)?;
                return Err(error);
            }
        };
        self.check_snapshot(&target)?;

        let mut bytes =
            serde_json::to_vec_pretty(&Record::new(prefs)).map_err(|error| error.to_string())?;
        bytes.push(b'\n');

        commit_atomic(&self.dir, &target, &bytes, self.snapshot.as_deref())?;
        self.prefs = prefs;
        self.snapshot = Some(bytes);
        Ok(())
    }

    fn check_snapshot(&self, target: &Path) -> Result<(), String> {
        if read_snapshot(target)? != self.snapshot {
            return Err("组件布局已被其他写入者更改，请重新打开后再保存".to_owned());
        }
        Ok(())
    }
}

/// Read the exact bytes of a bounded, ordinary file. Its caller validates the
/// appropriate schema at open. Both stores compare that validated snapshot
/// byte-for-byte under the writer lock and again at atomic replacement.
fn read_snapshot(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !metadata.file_type().is_file() || metadata.len() > MAX_SIDECAR_BYTES {
        return Err("组件布局文件类型不正确或超过大小限制".to_owned());
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("组件布局文件不能是重解析点".to_owned());
        }
    }

    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .and_then(|file| file.take(MAX_SIDECAR_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_SIDECAR_BYTES {
        return Err("组件布局文件超过大小限制".to_owned());
    }
    Ok(Some(bytes))
}

/// An OS-backed, persistent lock file. The OS releases the exclusive lock on
/// close or process termination; the lock file itself is intentionally kept.
struct WriterLock {
    #[cfg(windows)]
    _file: File,
    #[cfg(not(windows))]
    file: File,
    #[cfg(unix)]
    exclusively_locked: bool,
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

            // Create/open the same permanent inode while denying other writers
            // and deleters. Wait briefly so transient saves can complete.
            options.share_mode(FILE_SHARE_READ);
            let deadline = std::time::Instant::now() + LOCK_WAIT_LIMIT;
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
                            return Err("组件布局正忙，请稍后重试".to_owned());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(error) => {
                        return Err(format!(
                            "打开组件布局互斥锁 {} 失败：{error}",
                            path.display()
                        ))
                    }
                }
            }
        }

        #[cfg(not(windows))]
        let file = options
            .open(path)
            .map_err(|error| format!("打开组件布局互斥锁 {} 失败：{error}", path.display()))?;

        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let result = unsafe {
                unix_lock::flock(file.as_raw_fd(), unix_lock::LOCK_EX | unix_lock::LOCK_NB)
            };
            if result != 0 {
                let error = std::io::Error::last_os_error();
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::PermissionDenied
                ) {
                    return Err("组件布局正忙，请稍后重试".to_owned());
                }
                return Err(format!(
                    "获取组件布局互斥锁 {} 失败：{error}",
                    path.display()
                ));
            }
            return Ok(Self {
                file,
                exclusively_locked: true,
            });
        }

        #[cfg(not(any(unix, windows)))]
        {
            let _ = file;
            Err("当前平台不支持跨写入者组件布局互斥锁".to_owned())
        }
    }
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.exclusively_locked {
            use std::os::fd::AsRawFd;
            unsafe {
                unix_lock::flock(self.file.as_raw_fd(), unix_lock::LOCK_UN);
            }
        }
    }
}

#[cfg(unix)]
mod unix_lock {
    use std::ffi::c_int;

    // Values follow the POSIX flock(2) ABI on Unix platforms; flock is provided
    // by libc, so this keeps locking offline without adding a dependency.
    pub const LOCK_EX: c_int = 2;
    pub const LOCK_NB: c_int = 4;
    pub const LOCK_UN: c_int = 8;

    unsafe extern "C" {
        pub fn flock(fd: c_int, operation: c_int) -> c_int;
    }
}

#[cfg(windows)]
fn commit_atomic(
    dir: &Path,
    target: &Path,
    bytes: &[u8],
    expected: Option<&[u8]>,
) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::GetLastError,
        Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    };

    let (temp, mut file) = loop {
        let temp = dir.join(format!(
            ".widget-layout-{}-{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    };

    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);

        if read_snapshot(target)
            .map_err(std::io::Error::other)?
            .as_deref()
            != expected
        {
            return Err(std::io::Error::other("组件布局在原子提交前发生更改"));
        }

        // Keep the original exact-snapshot check and flags; normalize only the
        // two raw Win32 operands so ordinary long profile paths remain usable.
        let native_temp = fs::canonicalize(&temp)?;
        let native_parent = fs::canonicalize(target.parent()
            .ok_or_else(|| std::io::Error::other("组件布局目标缺少目录"))?)?;
        let native_target = native_parent.join(target.file_name()
            .ok_or_else(|| std::io::Error::other("组件布局目标缺少文件名"))?);
        let from: Vec<u16> = native_temp.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = native_target.as_os_str().encode_wide().chain(Some(0)).collect();
        // Commit via a same-directory atomic rename and request durable completion.
        let committed = unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if committed == 0 {
            return Err(std::io::Error::from_raw_os_error(
                unsafe { GetLastError() } as i32
            ));
        }
        Ok(())
    })();

    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error.to_string());
    }
    Ok(())
}

#[cfg(unix)]
fn commit_atomic(
    dir: &Path,
    target: &Path,
    bytes: &[u8],
    expected: Option<&[u8]>,
) -> Result<(), String> {
    let (temp, mut file) = loop {
        let temp = dir.join(format!(
            ".widget-layout-{}-{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    };

    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if read_snapshot(target)
            .map_err(std::io::Error::other)?
            .as_deref()
            != expected
        {
            return Err(std::io::Error::other("组件布局在原子提交前发生更改"));
        }
        fs::rename(&temp, target)
    })();

    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error.to_string());
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn commit_atomic(
    _dir: &Path,
    _target: &Path,
    _bytes: &[u8],
    _expected: Option<&[u8]>,
) -> Result<(), String> {
    Err("当前平台不支持原子组件布局文件提交".to_owned())
}

#[cfg(test)]
mod tests;
