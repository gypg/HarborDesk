use crate::{decode, encode, validate_local_path, Preferences};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub const FILE_NAME: &str = "application.json";
pub const MAX_BYTES: usize = 65536;
pub(crate) fn nonce() -> String {
    format!(
        "{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}
// AtomicU64
static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub(crate) fn safe_ancestors(path: &Path) -> Result<(), String> {
    for part in path.ancestors() {
        match fs::symlink_metadata(part) {
            Ok(m) => {
                if reparse(&m) || !m.is_dir() {
                    return Err(format!("unsafe directory: {}", part.display()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
pub(crate) fn reparse(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub bytes: Option<Vec<u8>>,
    pub read_only: bool,
}
fn snapshot(path: &Path) -> Result<Snapshot, String> {
    safe_ancestors(path.parent().ok_or("missing parent")?)?;
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Snapshot {
                bytes: None,
                read_only: false,
            })
        }
        Err(e) => return Err(e.to_string()),
    };
    if !m.is_file() || reparse(&m) || m.len() > MAX_BYTES as u64 {
        return Err("preferences are not a regular bounded file".into());
    }
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x00200000);
    }
    let f = o.open(path).map_err(|e| e.to_string())?;
    if reparse(&f.metadata().map_err(|e| e.to_string())?) {
        return Err("reparse file refused".into());
    }
    let mut bytes = Vec::new();
    f.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("preferences exceed 64 KiB".into());
    }
    Ok(Snapshot {
        bytes: Some(bytes),
        read_only: m.permissions().readonly(),
    })
}
pub struct Store {
    path: PathBuf,
    snapshot: Snapshot,
    preferences: Preferences,
    pub migration_pending: bool,
}
impl Store {
    /// Read-only loader for production runtime consumers. Never creates files or
    /// directories, and accepts read-only `application.json` files while keeping
    /// the exact same path, size, reparse and schema validation as `open_in`.
    pub fn read_only_in(local_app_data: &Path) -> Result<(Preferences, bool), String> {
        validate_local_path(local_app_data)?;
        let path = local_app_data
            .join("HarborDesk/Preferences")
            .join(FILE_NAME);
        let before = snapshot(&path)?;
        let (preferences, migration_pending) = match &before.bytes {
            Some(b) => decode(b)?,
            None => (Preferences::default(), false),
        };
        if snapshot(&path)? != before {
            return Err("preferences changed during read; refresh required".into());
        }
        Ok((preferences, migration_pending))
    }
    pub fn open_in(local_app_data: &Path) -> Result<Self, String> {
        validate_local_path(local_app_data)?;
        let path = local_app_data
            .join("HarborDesk/Preferences")
            .join(FILE_NAME);
        let before = snapshot(&path)?;
        let (preferences, migration_pending) = match &before.bytes {
            Some(b) => decode(b)?,
            None => (Preferences::default(), false),
        };
        if snapshot(&path)? != before {
            return Err("preferences changed during read; refresh required".into());
        }
        if before.read_only {
            return Err("preferences are read-only; original bytes preserved".into());
        }
        Ok(Self {
            path,
            snapshot: before,
            preferences,
            migration_pending,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }
    pub fn prepare(&self, next: &Preferences) -> Result<PreparedSave, String> {
        let bytes = encode(next)?;
        if snapshot(&self.path)? != self.snapshot {
            return Err("preferences changed externally; refresh required".into());
        }
        let dir = self.path.parent().unwrap();
        safe_ancestors(dir)?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        safe_ancestors(dir)?;
        let lock = Lock::acquire(dir)?;
        if snapshot(&self.path)? != self.snapshot {
            return Err("preferences changed externally; refresh required".into());
        }
        let changed =
            self.migration_pending || next != &self.preferences || self.snapshot.bytes.is_none();
        let mut prepared = PreparedSave {
            path: self.path.clone(),
            expected: self.snapshot.clone(),
            temp: None,
            backup: None,
            changed,
            _lock: lock,
        };
        if changed {
            let temp = dir.join(format!(".application-{}.tmp", nonce()));
            write_new(&temp, &bytes)?;
            prepared.temp = Some(temp);
            if let Some(original) = &self.snapshot.bytes {
                let backup = dir.join(format!("application.json.before-{}", nonce()));
                write_new(&backup, original)?;
                prepared.backup = Some(backup);
            }
        }
        Ok(prepared)
    }
}
pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // Only remove a file after this process has successfully created it.
    let mut f = File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        f.write_all(bytes)
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())
    })();
    drop(f);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = target.with_extension(format!("{}.tmp", nonce()));
    write_new(&temp, bytes)?;
    if let Err(error) = atomic_replace(&temp, target) {
        let _ = fs::remove_file(temp);
        return Err(error);
    }
    Ok(())
}

pub(crate) fn atomic_replace(temp: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::*;
        let native_temp = fs::canonicalize(temp).map_err(|e| e.to_string())?;
        let native_parent = fs::canonicalize(
            target
                .parent()
                .ok_or("atomic target missing parent")?,
        )
        .map_err(|e| e.to_string())?;
        let native_path = native_parent.join(
            target
                .file_name()
                .ok_or("atomic target missing filename")?,
        );
        let w = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        if unsafe {
            MoveFileExW(
                w(&native_temp).as_ptr(),
                w(&native_path).as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(format!(
                "atomic file commit: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(temp, target).map_err(|e| e.to_string())
    }
}
struct Lock(File);
impl Lock {
    fn acquire(dir: &Path) -> Result<Self, String> {
        let path = dir.join(".application-save.lock");
        let deadline = Instant::now() + Duration::from_millis(300);
        loop {
            if let Ok(m) = fs::symlink_metadata(&path) {
                if reparse(&m) || !m.is_file() {
                    return Err("unsafe preferences lock".into());
                }
            }
            let mut o = File::options();
            o.read(true).write(true).create(true).truncate(false);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                o.share_mode(0).custom_flags(0x00200000);
            }
            match o.open(&path) {
                Ok(f) => {
                    if reparse(&f.metadata().map_err(|e| e.to_string())?) {
                        return Err("unsafe preferences lock".into());
                    }
                    return Ok(Self(f));
                }
                Err(e) => {
                    if Instant::now() >= deadline {
                        return Err(format!("preferences lock timeout: {e}"));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.metadata();
    }
}
pub struct PreparedSave {
    path: PathBuf,
    expected: Snapshot,
    temp: Option<PathBuf>,
    backup: Option<PathBuf>,
    pub changed: bool,
    _lock: Lock,
}
impl PreparedSave {
    pub fn commit(mut self) -> Result<Option<PathBuf>, String> {
        if snapshot(&self.path)? != self.expected {
            return Err("preferences changed before commit; original retained".into());
        }
        if let Some(temp) = &self.temp {
            atomic_replace(temp, &self.path)
                .map_err(|e| e.replace("atomic file commit:", "atomic preferences commit:"))?;
            self.temp = None;
        }
        Ok(self.backup.clone())
    }
}
impl Drop for PreparedSave {
    fn drop(&mut self) {
        if let Some(t) = &self.temp {
            let _ = fs::remove_file(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusive_create_failure_preserves_preexisting_file() {
        let path = std::env::temp_dir().join(format!("harbor-prefs43-collision-{}", nonce()));
        fs::write(&path, b"unrelated existing data").unwrap();
        assert!(write_new(&path, b"new bytes").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"unrelated existing data");
        fs::remove_file(path).unwrap();
    }
}
