use crate::{core::validate, Error, Journal, Record};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 32 * 1024;
pub struct RootLock {
    _file: File,
    _directories: crate::paths::DirectoryGuard,
}
/// Acquired/released on the worker thread (Win32 mutexes are thread-owned).
pub trait Lease: Send + 'static {
    fn enter(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
impl Lease for RootLock {}
impl RootLock {
    pub fn acquire(root: &Path) -> Result<Self, Error> {
        let directories = crate::paths::pin_directory(root, true)?;
        crate::paths::reject_leaf(&root.join("live-owner.lock"))?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0).custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let file = options
            .open(root.join("live-owner.lock"))
            .map_err(|_| Error::new("busy"))?;
        crate::paths::verify_regular(&file)?;
        Ok(Self {
            _file: file,
            _directories: directories,
        })
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path, code: &'static str) -> Result<T, Error> {
    let _directories =
        crate::paths::pin_directory(path.parent().ok_or(Error::new("storage_path"))?, false)?;
    let file = crate::paths::read_regular(path).map_err(|e| {
        if e.code == "reparse_rejected" {
            e
        } else {
            Error::new(code)
        }
    })?;
    if file.metadata().map_err(|_| Error::new(code))?.len() > LIMIT {
        return Err(Error::new(code));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::new(code))?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::new(code));
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::new(code))
}
pub fn new_report(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| Error::new("report_write"))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| Error::new("report_write"))?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| Error::new("report_write"))
}

/// Only replaces this module's own small files, using a fresh sibling temp.
pub fn atomic_json(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    let _directories =
        crate::paths::pin_directory(path.parent().ok_or(Error::new("storage_path"))?, false)?;
    crate::paths::reject_leaf(path)?;
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| Error::new("wal_write"))?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = path.with_extension(format!("tmp-{}-{nonce}", std::process::id()));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| Error::new("wal_write"))?;
    let result = (|| {
        f.write_all(&bytes)
            .and_then(|_| f.sync_all())
            .map_err(|_| Error::new("wal_write"))?;
        drop(f);
        replace(&temp, path).map_err(|_| Error::new("wal_write"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let a: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let b: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    if unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}

pub struct FileJournal {
    pub path: PathBuf,
}
impl FileJournal {
    pub fn new(root: &Path) -> Self {
        Self {
            path: root.join("live-autohide-wal-v1.json"),
        }
    }
}
impl Journal for FileJournal {
    fn load(&mut self) -> Result<Option<Record>, Error> {
        let _directories = crate::paths::pin_directory(
            self.path.parent().ok_or(Error::new("storage_path"))?,
            false,
        )?;
        crate::paths::reject_leaf(&self.path)?;
        match self.path.try_exists() {
            Ok(false) => return Ok(None),
            Err(_) => return Err(Error::new("journal_invalid")),
            _ => (),
        }
        let raw: serde_json::Value = read_json(&self.path, "journal_invalid")?;
        if raw
            .get("version")
            .and_then(|v| v.as_u64())
            .is_some_and(|v| v > 1)
        {
            return Err(Error::new("journal_future"));
        }
        // Deserialize the ORIGINAL bytes to reject duplicate and unknown keys.
        let record: Record = read_json(&self.path, "journal_invalid")?;
        validate(&record)?;
        Ok(Some(record))
    }
    fn replace(&mut self, expected: Option<&Record>, next: Option<&Record>) -> Result<(), Error> {
        if self.load()?.as_ref() != expected {
            return Err(Error::new("journal_changed"));
        }
        if let Some(record) = next {
            validate(record)?;
            atomic_json(&self.path, record)
        } else {
            match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err(Error::new("wal_write")),
            }
        }
    }
}
