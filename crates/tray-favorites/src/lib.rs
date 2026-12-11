//! Explicitly selected notification favorites, stored locally per profile.
//!
//! Reads never create files. A call to [`Store::set`] is the only operation
//! that can persist user intent, and it updates just one `(name, ordinal)` key
//! while preserving other writers' changes.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub const FILE_NAME: &str = "tray-favorites-v1.json";
pub const LIMIT: usize = 24;
pub const VERSION: u32 = 1;

const LOCK_FILE: &str = ".tray-favorites-v1.lock";
const MAX_NAME_CHARS: usize = 256;
const MAX_FILE_BYTES: u64 = 64 * 1024;
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(10);
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

/// Identity of one same-named notification in the local notification list.
///
/// `ordinal` is one-based and disambiguates multiple notifications with the
/// same display name. Construct keys with [`Key::new`] so they are valid for
/// storage and comparison.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    name: String,
    ordinal: u32,
}

impl Key {
    /// Construct a key for a notification name and its one-based same-name
    /// ordinal. Names preserve Unicode exactly and are limited to 256 Unicode
    /// scalar values, matching the notification bridge's name limit.
    pub fn new(name: impl Into<String>, ordinal: u32) -> Result<Self, Error> {
        let name = name.into();
        validate_name(&name)?;
        if ordinal == 0 {
            return Err(Error::InvalidKey);
        }
        Ok(Self { name, ordinal })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn ordinal(&self) -> u32 {
        self.ordinal
    }
}

/// Storage errors. Invalid, corrupt and newer data are returned as errors so
/// ordinary user actions cannot replace a configuration they do not parse.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    ProfileDirectoryMustBeAbsolute,
    InvalidKey,
    CorruptConfig,
    UnsupportedVersion(u64),
    LimitExceeded,
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProfileDirectoryMustBeAbsolute => {
                formatter.write_str("tray favorites profile directory must be absolute")
            }
            Self::InvalidKey => formatter.write_str("invalid tray favorite key"),
            Self::CorruptConfig => formatter.write_str("tray favorites configuration is invalid"),
            Self::UnsupportedVersion(version) => {
                write!(
                    formatter,
                    "unsupported tray favorites configuration version {version}"
                )
            }
            Self::LimitExceeded => formatter.write_str("tray favorites limit of 24 items exceeded"),
            Self::Io(message) => write!(formatter, "tray favorites I/O error: {message}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    favorites: Vec<Key>,
}

impl Document {
    fn empty() -> Self {
        Self {
            version: VERSION,
            favorites: Vec::new(),
        }
    }

    fn validate(self) -> Result<Self, Error> {
        if self.version != VERSION {
            return Err(Error::UnsupportedVersion(u64::from(self.version)));
        }
        if self.favorites.len() > LIMIT {
            return Err(Error::LimitExceeded);
        }
        for key in &self.favorites {
            validate_name(&key.name)?;
            if key.ordinal == 0 {
                return Err(Error::CorruptConfig);
            }
        }
        for (index, key) in self.favorites.iter().enumerate() {
            if self.favorites[..index].contains(key) {
                return Err(Error::CorruptConfig);
            }
        }
        Ok(self)
    }
}

/// Profile-scoped favorite store. Opening and reading are side-effect-free.
pub struct Store {
    directory: PathBuf,
    file: PathBuf,
}

impl Store {
    /// Bind the store to one absolute profile directory without creating it.
    pub fn open_in(directory: impl AsRef<Path>) -> Result<Self, Error> {
        let directory = directory.as_ref();
        if !directory.is_absolute() {
            return Err(Error::ProfileDirectoryMustBeAbsolute);
        }
        Ok(Self {
            directory: directory.to_path_buf(),
            file: directory.join(FILE_NAME),
        })
    }

    /// Read the current favorite keys. A missing file means an empty list and
    /// does not create the profile directory or any storage artifacts.
    pub fn read(&self) -> Result<Vec<Key>, Error> {
        Ok(read_document(&self.file)?.favorites)
    }

    /// Explicitly add or remove one favorite key. Under a cross-process lock,
    /// the latest file is reread before changing the key, so concurrent
    /// changes to unrelated keys are preserved. Repeating the current state
    /// is a no-op that does not rewrite the file.
    pub fn set(&self, key: &Key, enabled: bool) -> Result<Vec<Key>, Error> {
        validate_name(&key.name)?;
        if key.ordinal == 0 {
            return Err(Error::InvalidKey);
        }

        fs::create_dir_all(&self.directory)?;
        let _lock = WriterLock::acquire(&self.directory.join(LOCK_FILE))?;
        let mut document = read_document(&self.file)?;
        let position = document.favorites.iter().position(|saved| saved == key);
        match (enabled, position) {
            (true, Some(_)) | (false, None) => return Ok(document.favorites),
            (true, None) if document.favorites.len() >= LIMIT => return Err(Error::LimitExceeded),
            (true, None) => document.favorites.push(key.clone()),
            (false, Some(index)) => {
                document.favorites.remove(index);
            }
        }

        write_document(&self.directory, &self.file, &document)?;
        Ok(document.favorites)
    }
}

fn validate_name(name: &str) -> Result<(), Error> {
    if name.trim().is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(Error::InvalidKey);
    }
    Ok(())
}

fn read_document(path: &Path) -> Result<Document, Error> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Document::empty()),
        Err(error) => return Err(Error::Io(error.to_string())),
    };
    let size = file.metadata()?.len();
    if size > MAX_FILE_BYTES {
        return Err(Error::CorruptConfig);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    Read::by_ref(&mut file)
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Error::CorruptConfig);
    }
    let document: Document = serde_json::from_slice(&bytes).map_err(|_| Error::CorruptConfig)?;
    document.validate()
}

fn write_document(directory: &Path, destination: &Path, document: &Document) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(document).map_err(|_| Error::CorruptConfig)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Error::LimitExceeded);
    }
    let (temporary, mut file) = loop {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let candidate = directory.join(format!(
            ".{FILE_NAME}.{}.{}.tmp",
            std::process::id(),
            sequence
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(Error::Io(error.to_string())),
        }
    };

    let result = (|| {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        atomic_replace(&temporary, destination)?;
        #[cfg(unix)]
        File::open(directory)?.sync_all()?;
        Ok::<(), Error>(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(windows)]
fn atomic_replace(source: &Path, destination: &Path) -> Result<(), Error> {
    use std::os::windows::ffi::OsStrExt;
    let source: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let destination: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(source: *const u16, destination: *const u16, flags: u32) -> i32;
    }

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } != 0
    {
        Ok(())
    } else {
        Err(Error::Io(io::Error::last_os_error().to_string()))
    }
}

#[cfg(not(windows))]
fn atomic_replace(source: &Path, destination: &Path) -> Result<(), Error> {
    fs::rename(source, destination).map_err(Error::from)
}

/// Permanent lock-file handle. OS locking is released when this value drops,
/// including when the owning process exits unexpectedly.
struct WriterLock {
    file: File,
    #[cfg(windows)]
    overlapped: Overlapped,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: isize,
}

impl WriterLock {
    fn acquire(path: &Path) -> Result<Self, Error> {
        let deadline = Instant::now() + LOCK_TIMEOUT;
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;

            const FILE_SHARE_READ: u32 = 0x1;
            loop {
                let file = match OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .share_mode(FILE_SHARE_READ)
                    .open(path)
                {
                    Ok(file) => file,
                    Err(error) if is_lock_conflict(&error) => {
                        if Instant::now() >= deadline {
                            return Err(Error::Io("tray favorites store is busy".into()));
                        }
                        thread::sleep(LOCK_POLL);
                        continue;
                    }
                    Err(error) => return Err(Error::Io(error.to_string())),
                };
                let mut overlapped = Overlapped::default();
                match windows_try_lock(&file, &mut overlapped) {
                    Ok(()) => return Ok(Self { file, overlapped }),
                    Err(error) if is_lock_conflict(&error) => {
                        drop(file);
                        if Instant::now() >= deadline {
                            return Err(Error::Io("tray favorites store is busy".into()));
                        }
                        thread::sleep(LOCK_POLL);
                    }
                    Err(error) => return Err(Error::Io(error.to_string())),
                }
            }
        }

        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;

            const LOCK_EX: i32 = 2;
            const LOCK_NB: i32 = 4;
            unsafe extern "C" {
                fn flock(fd: i32, operation: i32) -> i32;
            }

            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?;
            loop {
                if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
                    return Ok(Self { file });
                }
                let error = io::Error::last_os_error();
                if !matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::PermissionDenied
                ) {
                    return Err(Error::Io(error.to_string()));
                }
                if Instant::now() >= deadline {
                    return Err(Error::Io("tray favorites store is busy".into()));
                }
                thread::sleep(LOCK_POLL);
            }
        }

        #[cfg(not(any(unix, windows)))]
        {
            let _ = (path, deadline);
            Err(Error::Io(
                "cross-process tray favorites locking is unsupported on this platform".into(),
            ))
        }
    }
}

#[cfg(windows)]
fn is_lock_conflict(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33))
}

#[cfg(windows)]
fn windows_try_lock(file: &File, overlapped: &mut Overlapped) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;

    unsafe extern "system" {
        fn LockFileEx(
            file: isize,
            flags: u32,
            reserved: u32,
            bytes_low: u32,
            bytes_high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }

    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x2;
    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x1;
    if unsafe {
        LockFileEx(
            file.as_raw_handle() as isize,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            overlapped,
        )
    } != 0
    {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
impl Drop for WriterLock {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;

        unsafe extern "system" {
            fn UnlockFileEx(
                file: isize,
                reserved: u32,
                bytes_low: u32,
                bytes_high: u32,
                overlapped: *mut Overlapped,
            ) -> i32;
        }

        let _ = unsafe {
            UnlockFileEx(
                self.file.as_raw_handle() as isize,
                0,
                1,
                0,
                &mut self.overlapped,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "harbor-tray-favorites-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn key(name: &str, ordinal: u32) -> Key {
        Key::new(name, ordinal).unwrap()
    }

    #[test]
    fn open_and_read_missing_store_do_not_create_profile_or_file() {
        let root = TestDir::new();
        let profile = root.path().join("not-yet-created");
        let store = Store::open_in(&profile).unwrap();
        assert!(store.read().unwrap().is_empty());
        assert!(!profile.exists());
    }

    #[test]
    fn unicode_keys_same_name_ordinals_and_idempotent_updates() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let store = Store::open_in(&profile).unwrap();
        let one = key("天气提醒 🌤️", 1);
        let two = key("天气提醒 🌤️", 2);
        assert_eq!(store.set(&one, true).unwrap(), [one.clone()]);
        assert_eq!(store.set(&one, true).unwrap(), [one.clone()]);
        assert_eq!(store.set(&two, true).unwrap(), [one.clone(), two.clone()]);
        assert_eq!(store.read().unwrap(), [one.clone(), two.clone()]);
        assert_eq!(store.set(&one, false).unwrap(), [two.clone()]);
        assert_eq!(store.set(&one, false).unwrap(), [two.clone()]);
        assert_eq!(store.read().unwrap(), [two]);
        assert_eq!(
            Store::open_in(&profile).unwrap().read().unwrap(),
            [key("天气提醒 🌤️", 2)]
        );
    }

    #[test]
    fn invalid_keys_are_rejected() {
        assert!(matches!(Key::new("", 1), Err(Error::InvalidKey)));
        assert!(matches!(Key::new(" \t", 1), Err(Error::InvalidKey)));
        assert!(matches!(Key::new("ok", 0), Err(Error::InvalidKey)));
        assert!(matches!(Key::new("bad\nname", 1), Err(Error::InvalidKey)));
        assert!(matches!(
            Key::new("界".repeat(MAX_NAME_CHARS + 1), 1),
            Err(Error::InvalidKey)
        ));
    }

    #[test]
    fn shell_limit_accepts_256_non_bmp_characters_and_round_trips_without_truncation() {
        let name = "🎵".repeat(256);
        assert_eq!(name.chars().count(), 256);
        assert_eq!(name.encode_utf16().count(), 512);
        assert_eq!(name.len(), 1024);

        let selected = Key::new(name.clone(), 1).unwrap();
        let root = TestDir::new();
        let store = Store::open_in(root.path().join("profile")).unwrap();
        assert_eq!(store.set(&selected, true).unwrap(), [selected.clone()]);
        assert_eq!(store.read().unwrap(), [selected]);
    }

    #[test]
    fn name_longer_than_shell_limit_is_rejected_without_truncation_or_storage() {
        let name = "🎵".repeat(257);
        assert_eq!(name.chars().count(), 257);
        assert_eq!(name.encode_utf16().count(), 514);
        assert_eq!(name.len(), 1028);
        assert!(matches!(Key::new(name, 1), Err(Error::InvalidKey)));

        let root = TestDir::new();
        let profile = root.path().join("profile");
        let store = Store::open_in(&profile).unwrap();
        assert!(store.read().unwrap().is_empty());
        assert!(!profile.exists());
    }

    #[test]
    fn repeated_set_does_not_change_file_bytes_or_mtime() {
        let root = TestDir::new();
        let store = Store::open_in(root.path().join("profile")).unwrap();
        let selected = key("系统通知", 1);
        store.set(&selected, true).unwrap();
        let file = root.path().join("profile").join(FILE_NAME);
        let before_bytes = fs::read(&file).unwrap();
        let before_modified = fs::metadata(&file).unwrap().modified().unwrap();
        let before_len = fs::metadata(&file).unwrap().len();
        assert_eq!(store.set(&selected, true).unwrap(), [selected]);
        let after = fs::metadata(&file).unwrap();
        assert_eq!(fs::read(&file).unwrap(), before_bytes);
        assert_eq!(after.modified().unwrap(), before_modified);
        assert_eq!(after.len(), before_len);
    }

    #[test]
    fn new_version_and_corrupt_documents_are_preserved_on_set() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        fs::create_dir_all(&profile).unwrap();
        let file = profile.join(FILE_NAME);
        let store = Store::open_in(&profile).unwrap();
        for bytes in [
            br#"{"version":0,"favorites":[]}"#.as_slice(),
            br#"{"version":99,"favorites":[]}"#.as_slice(),
            b"{broken json".as_slice(),
        ] {
            fs::write(&file, bytes).unwrap();
            let before = fs::read(&file).unwrap();
            assert!(store.set(&key("通知", 1), true).is_err());
            assert_eq!(fs::read(&file).unwrap(), before);
        }
    }

    #[test]
    fn set_enforces_the_twenty_four_item_limit_without_losing_saved_keys() {
        let root = TestDir::new();
        let store = Store::open_in(root.path().join("profile")).unwrap();
        for ordinal in 1..=LIMIT as u32 {
            store.set(&key("same", ordinal), true).unwrap();
        }
        assert_eq!(store.read().unwrap().len(), LIMIT);
        assert_eq!(store.set(&key("same", 25), true), Err(Error::LimitExceeded));
        assert_eq!(store.read().unwrap().len(), LIMIT);
    }

    #[test]
    fn two_processes_updating_different_keys_preserve_both_keys() {
        if std::env::var_os("TRAY_FAVORITES_RACE_CHILD").is_some() {
            race_child();
            return;
        }
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let go = root.path().join("go");
        let mut children = Vec::new();
        for (name, ordinal) in [("写入者甲", 1), ("写入者乙", 2)] {
            let ready = root.path().join(format!("{ordinal}.ready"));
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::two_processes_updating_different_keys_preserve_both_keys",
                    "--nocapture",
                ])
                .env("TRAY_FAVORITES_RACE_CHILD", "1")
                .env("TRAY_FAVORITES_RACE_DIR", &profile)
                .env("TRAY_FAVORITES_RACE_GO", &go)
                .env("TRAY_FAVORITES_RACE_READY", &ready)
                .env("TRAY_FAVORITES_RACE_NAME", name)
                .env("TRAY_FAVORITES_RACE_ORDINAL", ordinal.to_string())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            children.push((child, ready));
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        while children.iter().any(|(_, ready)| !ready.exists()) {
            assert!(
                Instant::now() < deadline,
                "tray favorite race child timed out"
            );
            thread::sleep(Duration::from_millis(10));
        }
        fs::write(go, b"go").unwrap();
        for (mut child, _) in children {
            let status = child.wait().unwrap();
            assert!(
                status.success(),
                "tray favorite race child failed: {status}"
            );
        }

        let favorites = Store::open_in(&profile).unwrap().read().unwrap();
        assert_eq!(favorites.len(), 2);
        assert!(favorites.contains(&key("写入者甲", 1)));
        assert!(favorites.contains(&key("写入者乙", 2)));
        let _: Document =
            serde_json::from_slice(&fs::read(profile.join(FILE_NAME)).unwrap()).unwrap();
    }

    fn race_child() {
        let directory = PathBuf::from(std::env::var_os("TRAY_FAVORITES_RACE_DIR").unwrap());
        let go = PathBuf::from(std::env::var_os("TRAY_FAVORITES_RACE_GO").unwrap());
        let ready = PathBuf::from(std::env::var_os("TRAY_FAVORITES_RACE_READY").unwrap());
        let name = std::env::var("TRAY_FAVORITES_RACE_NAME").unwrap();
        let ordinal = std::env::var("TRAY_FAVORITES_RACE_ORDINAL")
            .unwrap()
            .parse()
            .unwrap();
        let store = Store::open_in(directory).unwrap();
        fs::write(ready, b"ready").unwrap();
        while !go.is_file() {
            thread::sleep(Duration::from_millis(2));
        }
        store.set(&key(&name, ordinal), true).unwrap();
    }
}
