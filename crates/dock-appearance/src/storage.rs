//! 存储策略沿用 dock-startup / widget-layout：永久锁文件、快照比较、
//! 同目录临时文件及原子替换。此模块另检查路径链并在 Windows 固定祖先目录。

use crate::{decode, Error, Preferences, FILE_NAME};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub(super) const LOCK_FILE: &str = ".dock-v1.lock";
pub(super) const MAX_BYTES: u64 = 4096;
pub(super) const LOCK_WAIT: Duration = Duration::from_millis(250);
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

#[cfg(windows)]
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;

fn is_reparse(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    false
}

fn ordinary_file(metadata: &Metadata) -> Result<(), Error> {
    if is_reparse(metadata) || !metadata.is_file() {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

#[allow(dead_code)]
fn metadata_if_present(path: &Path) -> Result<Option<Metadata>, Error> {
    metadata_if_present_until(path, Instant::now() + LOCK_WAIT)
}

fn metadata_if_present_until(path: &Path, deadline: Instant) -> Result<Option<Metadata>, Error> {
    match retry_read_io_until(deadline, || fs::symlink_metadata(path)) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Windows 目录句柄不共享 DELETE，阻止读写期间把祖先换成 junction。
pub(super) struct DirectoryGuard {
    _directories: Vec<File>,
}

impl DirectoryGuard {
    pub(super) fn open(directory: &Path, create: bool) -> Result<Option<Self>, Error> {
        Self::open_until(directory, create, Instant::now() + LOCK_WAIT)
    }

    fn open_until(directory: &Path, create: bool, deadline: Instant) -> Result<Option<Self>, Error> {
        let mut guard = Self {
            _directories: Vec::new(),
        };
        for path in directory.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if path.as_os_str().is_empty() {
                continue;
            }
            let metadata = match metadata_if_present_until(path, deadline)? {
                Some(metadata) => metadata,
                None if !create => return Ok(None),
                None => {
                    match fs::create_dir(path) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error.into()),
                    }
                    fs::symlink_metadata(path)?
                }
            };
            if is_reparse(&metadata) || !metadata.is_dir() {
                return Err(Error::UnsafePath);
            }
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                const READ_ATTRIBUTES: u32 = 0x80;
                const BACKUP_SEMANTICS: u32 = 0x0200_0000;
                options
                    .access_mode(READ_ATTRIBUTES)
                    .share_mode(0x1 | 0x2)
                    .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS);
            }
            let handle = retry_read_io_until(deadline, || options.open(path))?;
            let metadata = handle.metadata()?;
            if is_reparse(&metadata) || !metadata.is_dir() {
                return Err(Error::UnsafePath);
            }
            guard._directories.push(handle);
        }
        Ok(Some(guard))
    }
}

pub(super) struct Snapshot {
    pub(super) bytes: Option<Vec<u8>>,
    pub(super) read_only: bool,
}

impl Snapshot {
    pub(super) fn preferences(&self) -> Result<Option<Preferences>, Error> {
        self.bytes.as_deref().map_or(Ok(None), decode)
    }
}

pub(super) fn read_snapshot(directory: &Path) -> Result<Snapshot, Error> {
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        let snapshot = read_snapshot_once(directory, deadline)?;
        if snapshot.bytes.is_some()
            || Instant::now() >= deadline
            || metadata_if_present_until(&directory.join(LOCK_FILE), deadline)?.is_none()
        {
            return Ok(snapshot);
        }
        // ReplaceFile 的名称切换期间，新打开者可短暂得到 FILE_NOT_FOUND。
        // 永久写入锁已存在时有界重读，避免把这段过渡当成偏好被清除。
        thread::sleep(Duration::from_millis(5));
    }
}

fn read_snapshot_once(directory: &Path, deadline: Instant) -> Result<Snapshot, Error> {
    let Some(_guard) = DirectoryGuard::open_until(directory, false, deadline)? else {
        return Ok(Snapshot {
            bytes: None,
            read_only: false,
        });
    };
    let path = directory.join(FILE_NAME);
    let Some(metadata) = metadata_if_present_until(&path, deadline)? else {
        return Ok(Snapshot {
            bytes: None,
            read_only: false,
        });
    };
    ordinary_file(&metadata)?;
    if metadata.len() > MAX_BYTES {
        return Err(Error::CorruptConfig);
    }
    let file = match open_snapshot_file_until(&path, deadline) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Snapshot {
                bytes: None,
                read_only: false,
            });
        }
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata()?;
    ordinary_file(&metadata)?;
    if metadata.len() > MAX_BYTES {
        return Err(Error::CorruptConfig);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::CorruptConfig);
    }
    Ok(Snapshot {
        bytes: Some(bytes),
        read_only: metadata.permissions().readonly(),
    })
}

#[allow(dead_code)]
pub(super) fn open_snapshot_file(path: &Path) -> io::Result<File> {
    open_snapshot_file_until(path, Instant::now() + LOCK_WAIT)
}

fn open_snapshot_file_until(path: &Path, deadline: Instant) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 与 Lume PreferencesFile 一致：读句柄允许原子替换，仍读取原来的
        // 文件对象；不共享 WRITE，防止读到外部原地写入的一半内容。
        options
            .share_mode(0x1 | 0x4)
            .custom_flags(OPEN_REPARSE_POINT);
    }
    retry_read_io_until(deadline, || options.open(path))
}

/// 永久锁文件避免删除重建导致不同写入者锁住不同文件；关闭即释放锁。
pub(super) struct WriterLock {
    _file: File,
}

impl WriterLock {
    pub(super) fn acquire(directory: &Path) -> Result<Self, Error> {
        let path = directory.join(LOCK_FILE);
        let deadline = Instant::now() + LOCK_WAIT;
        loop {
            if let Some(metadata) = metadata_if_present_until(&path, deadline)? {
                ordinary_file(&metadata)?;
                if metadata.permissions().readonly() {
                    return Err(Error::ReadOnly);
                }
            }
            let mut options = OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(0x1).custom_flags(OPEN_REPARSE_POINT);
            }
            let file = match options.open(&path) {
                Ok(file) => file,
                Err(error) if lock_conflict(&error) => {
                    if Instant::now() >= deadline {
                        return Err(Error::Busy);
                    }
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            ordinary_file(&file.metadata()?)?;
            #[cfg(unix)]
            {
                use std::os::fd::AsRawFd;
                unsafe extern "C" {
                    fn flock(fd: i32, operation: i32) -> i32;
                }
                const LOCK_EX: i32 = 2;
                const LOCK_NB: i32 = 4;
                if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } != 0 {
                    let error = io::Error::last_os_error();
                    if !lock_conflict(&error) {
                        return Err(error.into());
                    }
                    drop(file);
                    if Instant::now() >= deadline {
                        return Err(Error::Busy);
                    }
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
            }
            #[cfg(not(any(unix, windows)))]
            return Err(Error::Io("当前平台不支持外观配置写入锁".into()));
            #[cfg(any(unix, windows))]
            return Ok(Self { _file: file });
        }
    }
}

fn lock_conflict(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(32 | 33))
    }
    #[cfg(not(windows))]
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::PermissionDenied
    )
}

struct Temporary {
    path: PathBuf,
    file: Option<File>,
    committed: bool,
}

impl Temporary {
    fn create(directory: &Path) -> Result<Self, Error> {
        for _ in 0..128 {
            let path = directory.join(format!(
                ".dock-v1-{}-{}.tmp",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(0).custom_flags(OPEN_REPARSE_POINT);
            }
            match options.open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        path,
                        file: Some(file),
                        committed: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(Error::Busy)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// 调用者持有目录 guard 与写入锁；提交前再次验证内容与文件类型。
pub(super) fn commit_atomic(
    directory: &Path,
    bytes: &[u8],
    expected: Option<&[u8]>,
) -> Result<(), Error> {
    let mut temporary = Temporary::create(directory)?;
    let file = temporary.file.as_mut().expect("new temporary has a file");
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(temporary.file.take());

    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        // 已持有写入锁；首次创建没有旧文件，不等待自身的名称切换。
        let current = read_snapshot_once(directory, deadline)?;
        current.preferences()?;
        if current.bytes.as_deref() != expected {
            return Err(Error::Conflict);
        }
        if current.read_only {
            return Err(Error::ReadOnly);
        }
        match atomic_replace(
            &temporary.path,
            &directory.join(FILE_NAME),
            current.bytes.is_some(),
        ) {
            Ok(()) => break,
            Err(error) if transient_replace_conflict(&error) && Instant::now() < deadline => {
                // Windows 的短暂读句柄/索引器可阻止重命名；每次重试前都重新
                // 验证快照，避免等待期间覆盖了另一个写入者的内容。
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error.into()),
        }
    }
    temporary.committed = true;
    #[cfg(unix)]
    File::open(directory)?.sync_all()?;
    Ok(())
}

#[cfg(windows)]
fn atomic_replace(source: &Path, destination: &Path, replacing_existing: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(source: *const u16, destination: *const u16, flags: u32) -> i32;
        fn ReplaceFileW(
            replaced: *const u16,
            replacement: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut std::ffi::c_void,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }
    let source: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let destination: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    const WRITE_THROUGH: u32 = 0x8;
    // GlassBoard 的 File.Replace 路径允许共享 DELETE 的旧快照继续读取。
    // Win10 的 MoveFileEx 即使读句柄共享 DELETE，也会拒绝覆盖该文件。
    let replaced = unsafe {
        if replacing_existing {
            ReplaceFileW(
                destination.as_ptr(),
                source.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } else {
            MoveFileExW(source.as_ptr(), destination.as_ptr(), WRITE_THROUGH)
        }
    };
    if replaced == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn atomic_replace(source: &Path, destination: &Path, _replacing_existing: bool) -> io::Result<()> {
    fs::rename(source, destination)
}

fn transient_replace_conflict(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

fn retry_read_io_until<T>(deadline: Instant, mut read: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match read() {
            Err(error) if transient_replace_conflict(&error) && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            result => return result,
        }
    }
}


#[cfg(test)]
mod retry_budget_tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_snapshot_deadline_is_not_reset_between_read_steps() {
        let deadline = Instant::now() + LOCK_WAIT;
        let first: io::Result<()> = retry_read_io_until(deadline, || Err(io::Error::from_raw_os_error(32)));
        assert_eq!(first.unwrap_err().raw_os_error(), Some(32));
        let mut calls = 0;
        let second: io::Result<()> = retry_read_io_until(deadline, || {
            calls += 1;
            Err(io::Error::from_raw_os_error(32))
        });
        assert_eq!(second.unwrap_err().raw_os_error(), Some(32));
        assert_eq!(calls, 1);
    }
}
