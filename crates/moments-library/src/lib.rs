//! Profile-scoped, offline path library for the Moments widget.
//!
//! The crate manages only explicit absolute photo/video paths and selection
//! state. It neither enumerates directories nor decodes, moves, or deletes
//! media. A missing or unreadable media file remains in the list so the host
//! can report the player error without losing neighboring entries.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;

pub const LIMIT: usize = 60;
pub const CONFIG_FILE: &str = "moments-library-v1.json";
pub const CONFIG_VERSION: u32 = 1;
const MAX_CONFIG_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PATH_BYTES: usize = 32_768;
const WRITER_LOCK_FILE: &str = ".moments-library-v1.writer.lock";
const WRITER_LOCK_ATTEMPTS: usize = 100;
const WRITER_LOCK_DELAY: Duration = Duration::from_millis(10);
static TEMP_SEQUENCE: Mutex<u64> = Mutex::new(0);

/// Photos and video files accepted by the Lume Moments file chooser.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaKind {
    Photo,
    Video,
}

impl MediaKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp" | "tif" | "tiff" | "heic" | "heif" => {
                Some(Self::Photo)
            }
            "mp4" | "m4v" | "mov" | "wmv" | "avi" | "mkv" | "webm" => Some(Self::Video),
            _ => None,
        }
    }
}

/// A stored path and the media type inferred from its extension.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaItem {
    path: PathBuf,
    kind: MediaKind,
}

impl MediaItem {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub const fn kind(&self) -> MediaKind {
        self.kind
    }

    /// Check availability without changing or removing the stored item.
    pub fn availability(&self) -> Availability {
        match fs::metadata(&self.path) {
            Ok(metadata) if metadata.is_file() => Availability::Available,
            Ok(_) => Availability::NotAFile,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Availability::Missing,
            Err(_) => Availability::Inaccessible,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Available,
    Missing,
    NotAFile,
    Inaccessible,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReadOnlyReason {
    CorruptConfig,
    InvalidConfig,
    OversizedConfig,
    UnsupportedVersion(u64),
    ExternalChange,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LibraryMode {
    Writable,
    ReadOnly(ReadOnlyReason),
}

#[derive(Debug)]
pub enum LibraryError {
    ProfileDirectoryMustBeAbsolute,
    PathMustBeAbsolute,
    PathNotLocal,
    PathNotUnicode,
    PathTooLong,
    ReadOnly(ReadOnlyReason),
    ExternalChange,
    WriterBusy,
    Io(io::Error),
    Encode(String),
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProfileDirectoryMustBeAbsolute => {
                f.write_str("profile data directory must be absolute")
            }
            Self::PathMustBeAbsolute => f.write_str("media path must be absolute"),
            Self::PathNotLocal => {
                f.write_str("media path must be a local absolute Windows drive path")
            }
            Self::PathNotUnicode => f.write_str("media path is not representable as Unicode"),
            Self::PathTooLong => f.write_str("media path exceeds the storage limit"),
            Self::ReadOnly(reason) => write!(f, "moments library is read-only: {reason:?}"),
            Self::ExternalChange => f.write_str(
                "moments library configuration changed after it was opened; refusing to overwrite it",
            ),
            Self::WriterBusy => f.write_str("moments library profile is busy with another writer"),
            Self::Io(error) => write!(f, "moments library I/O error: {error}"),
            Self::Encode(error) => write!(f, "moments library serialization error: {error}"),
        }
    }
}

impl std::error::Error for LibraryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for LibraryError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ImportReport {
    pub added: usize,
    pub duplicates: usize,
    pub unsupported: usize,
    pub non_absolute: usize,
    pub too_long: usize,
    pub limit_reached: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredConfig {
    version: u32,
    items: Vec<String>,
    current: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ConfigSnapshot {
    Missing,
    Bytes(Vec<u8>),
}

/// In-memory media list backed by one versioned sidecar inside a profile's
/// data directory. Use a different directory for each application profile.
pub struct Library {
    config_path: PathBuf,
    items: Vec<MediaItem>,
    current: Option<usize>,
    mode: LibraryMode,
    snapshot: ConfigSnapshot,
}

impl Library {
    /// Open (or initialize in memory) a profile-specific library.
    ///
    /// Opening a new profile does not create the profile directory or write a
    /// default empty file. Damaged and unknown-version files open read-only.
    pub fn open_in(profile_data_dir: impl AsRef<Path>) -> Result<Self, LibraryError> {
        let profile_data_dir = profile_data_dir.as_ref();
        if !profile_data_dir.is_absolute() {
            return Err(LibraryError::ProfileDirectoryMustBeAbsolute);
        }
        let config_path = profile_data_dir.join(CONFIG_FILE);
        let mut library = Self {
            config_path,
            items: Vec::new(),
            current: None,
            mode: LibraryMode::Writable,
            snapshot: ConfigSnapshot::Missing,
        };
        let bytes = match read_config_bytes(&library.config_path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(library),
            Err(error) => return Err(LibraryError::Io(error)),
        };
        library.snapshot = ConfigSnapshot::Bytes(bytes.clone());
        if bytes.len() as u64 > MAX_CONFIG_BYTES {
            library.mode = LibraryMode::ReadOnly(ReadOnlyReason::OversizedConfig);
            return Ok(library);
        }
        let value: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => {
                library.mode = LibraryMode::ReadOnly(ReadOnlyReason::CorruptConfig);
                return Ok(library);
            }
        };
        let version = match value.get("version").and_then(serde_json::Value::as_u64) {
            Some(version) => version,
            None => {
                library.mode = LibraryMode::ReadOnly(ReadOnlyReason::CorruptConfig);
                return Ok(library);
            }
        };
        if version != u64::from(CONFIG_VERSION) {
            library.mode = LibraryMode::ReadOnly(ReadOnlyReason::UnsupportedVersion(version));
            return Ok(library);
        }
        let stored: StoredConfig = match serde_json::from_value(value) {
            Ok(stored) => stored,
            Err(_) => {
                library.mode = LibraryMode::ReadOnly(ReadOnlyReason::InvalidConfig);
                return Ok(library);
            }
        };
        if stored.items.len() > LIMIT {
            library.mode = LibraryMode::ReadOnly(ReadOnlyReason::InvalidConfig);
            return Ok(library);
        }

        let mut keys = Vec::with_capacity(stored.items.len());
        for value in &stored.items {
            let path = Path::new(value);
            let kind = match validate_path(path) {
                Ok(kind) => kind,
                Err(_) => {
                    library.mode = LibraryMode::ReadOnly(ReadOnlyReason::InvalidConfig);
                    return Ok(library);
                }
            };
            let key = path_key(path);
            if !keys.iter().any(|known| known == &key) {
                keys.push(key);
                library.items.push(MediaItem {
                    path: path.to_path_buf(),
                    kind,
                });
            }
        }
        library.current = match stored.current {
            Some(value) => {
                let path = Path::new(&value);
                if validate_path(path).is_err() {
                    library.mode = LibraryMode::ReadOnly(ReadOnlyReason::InvalidConfig);
                    library.items.clear();
                    return Ok(library);
                }
                let key = path_key(path);
                match library
                    .items
                    .iter()
                    .position(|item| path_key(item.path()) == key)
                {
                    Some(index) => Some(index),
                    None => {
                        library.mode = LibraryMode::ReadOnly(ReadOnlyReason::InvalidConfig);
                        library.items.clear();
                        return Ok(library);
                    }
                }
            }
            None if library.items.is_empty() => None,
            None => Some(0),
        };
        Ok(library)
    }

    pub fn items(&self) -> &[MediaItem] {
        &self.items
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current(&self) -> Option<&MediaItem> {
        self.current.and_then(|index| self.items.get(index))
    }

    pub fn mode(&self) -> &LibraryMode {
        &self.mode
    }

    pub fn is_read_only(&self) -> bool {
        matches!(self.mode, LibraryMode::ReadOnly(_))
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    /// Append explicitly selected absolute paths in caller order. Duplicate
    /// full paths are skipped; equal file names in different directories stay
    /// independent. Missing files are retained for the host to report.
    pub fn import_paths<I, P>(&mut self, paths: I) -> Result<ImportReport, LibraryError>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        self.ensure_writable()?;
        let mut report = ImportReport::default();
        let mut next = self.items.clone();
        let mut first_added = None;
        for input in paths {
            let path = input.as_ref();
            let kind = match validate_path(path) {
                Ok(kind) => kind,
                Err(LibraryError::PathMustBeAbsolute | LibraryError::PathNotLocal) => {
                    report.non_absolute += 1;
                    continue;
                }
                Err(LibraryError::PathTooLong) => {
                    report.too_long += 1;
                    continue;
                }
                Err(_) => {
                    report.unsupported += 1;
                    continue;
                }
            };
            let key = path_key(path);
            if next.iter().any(|item| path_key(item.path()) == key) {
                report.duplicates += 1;
                continue;
            }
            if next.len() >= LIMIT {
                report.limit_reached += 1;
                continue;
            }
            if first_added.is_none() {
                first_added = Some(next.len());
            }
            next.push(MediaItem {
                path: path.to_path_buf(),
                kind,
            });
            report.added += 1;
        }
        if let Some(index) = first_added {
            self.commit(next, Some(index))?;
        }
        Ok(report)
    }

    /// Select a stored row and persist that selection for the next launch.
    pub fn select(&mut self, index: usize) -> Result<bool, LibraryError> {
        if index >= self.items.len() || self.current == Some(index) {
            return Ok(false);
        }
        self.commit(self.items.clone(), Some(index))?;
        Ok(true)
    }

    /// Advance one row with wraparound. Missing media remains selectable.
    pub fn next(&mut self) -> Result<bool, LibraryError> {
        self.step(1)
    }

    /// Move to the previous row with wraparound. Missing media remains selectable.
    pub fn previous(&mut self) -> Result<bool, LibraryError> {
        self.step(-1)
    }

    fn step(&mut self, direction: isize) -> Result<bool, LibraryError> {
        if self.items.len() < 2 {
            return Ok(false);
        }
        let current = self.current.unwrap_or(0);
        let count = self.items.len() as isize;
        let next = (current as isize + direction).rem_euclid(count) as usize;
        self.select(next)
    }

    /// Remove only a library record. The media file is never touched.
    pub fn remove(&mut self, index: usize) -> Result<bool, LibraryError> {
        self.ensure_writable()?;
        if index >= self.items.len() {
            return Ok(false);
        }
        let mut next = self.items.clone();
        next.remove(index);
        let selection = match (self.current, next.len()) {
            (_, 0) => None,
            (Some(current), _) if index < current => Some(current - 1),
            (Some(current), len) if index == current => Some(current.min(len - 1)),
            (Some(current), _) => Some(current),
            (None, _) => Some(0),
        };
        self.commit(next, selection)?;
        Ok(true)
    }

    pub fn remove_current(&mut self) -> Result<bool, LibraryError> {
        match self.current {
            Some(index) => self.remove(index),
            None => Ok(false),
        }
    }

    fn ensure_writable(&self) -> Result<(), LibraryError> {
        match &self.mode {
            LibraryMode::Writable => Ok(()),
            LibraryMode::ReadOnly(reason) => Err(LibraryError::ReadOnly(reason.clone())),
        }
    }

    fn commit(
        &mut self,
        items: Vec<MediaItem>,
        current: Option<usize>,
    ) -> Result<(), LibraryError> {
        self.ensure_writable()?;
        if self.items == items && self.current == current {
            return Ok(());
        }
        let stored = StoredConfig {
            version: CONFIG_VERSION,
            items: items
                .iter()
                .map(|item| {
                    item.path()
                        .to_str()
                        .ok_or(LibraryError::PathNotUnicode)
                        .map(str::to_owned)
                })
                .collect::<Result<_, _>>()?,
            current: current
                .map(|index| {
                    items
                        .get(index)
                        .and_then(|item| item.path().to_str())
                        .map(str::to_owned)
                        .ok_or(LibraryError::Encode(
                            "selection index is not present".into(),
                        ))
                })
                .transpose()?,
        };
        let bytes = serde_json::to_vec_pretty(&stored)
            .map_err(|error| LibraryError::Encode(error.to_string()))?;
        if bytes.len() as u64 > MAX_CONFIG_BYTES {
            return Err(LibraryError::Encode(
                "serialized profile exceeds 8 MiB".into(),
            ));
        }

        let parent = self.config_path.parent().ok_or_else(|| {
            LibraryError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "config has no parent",
            ))
        })?;
        let _writer_lock = match WriterLock::acquire(parent) {
            Ok(lock) => lock,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                return Err(LibraryError::WriterBusy)
            }
            Err(error) => return Err(LibraryError::Io(error)),
        };
        if !snapshot_matches(&self.config_path, &self.snapshot)? {
            self.mode = LibraryMode::ReadOnly(ReadOnlyReason::ExternalChange);
            return Err(LibraryError::ExternalChange);
        }
        atomic_replace(&self.config_path, &bytes)?;
        self.items = items;
        self.current = current;
        self.snapshot = ConfigSnapshot::Bytes(bytes);
        Ok(())
    }
}

fn validate_path(path: &Path) -> Result<MediaKind, LibraryError> {
    if !path.is_absolute() {
        return Err(LibraryError::PathMustBeAbsolute);
    }
    let text = path.to_str().ok_or(LibraryError::PathNotUnicode)?;
    validate_local_path_text(text)?;
    if text.len() > MAX_PATH_BYTES {
        return Err(LibraryError::PathTooLong);
    }
    MediaKind::from_path(path).ok_or(LibraryError::Encode("unsupported media extension".into()))
}

fn validate_local_path_text(text: &str) -> Result<(), LibraryError> {
    #[cfg(windows)]
    {
        let bytes = text.as_bytes();
        let is_absolute_drive_path = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/');
        if !is_absolute_drive_path {
            return Err(LibraryError::PathNotLocal);
        }

        // The first colon belongs to the drive designator. A later colon is
        // an NTFS alternate data stream separator, not a normal media path.
        if text[2..].contains(':') {
            return Err(LibraryError::PathNotLocal);
        }

        // Do not accept paths that escape their drive root lexically. This is
        // checked before any availability/metadata query by validate_path.
        if text
            .split(|character| character == '\\' || character == '/')
            .any(|component| component == "..")
        {
            return Err(LibraryError::PathNotLocal);
        }
    }

    #[cfg(not(windows))]
    let _ = text;
    Ok(())
}

fn path_key(path: &Path) -> String {
    let mut key = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\\");
    #[cfg(windows)]
    {
        key = key.to_lowercase();
    }
    key
}

fn read_config_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn snapshot_matches(path: &Path, expected: &ConfigSnapshot) -> io::Result<bool> {
    let actual = match read_config_bytes(path)? {
        Some(bytes) => ConfigSnapshot::Bytes(bytes),
        None => ConfigSnapshot::Missing,
    };
    Ok(actual == *expected)
}

struct WriterLock {
    file: File,
}

impl WriterLock {
    fn acquire(profile_dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(profile_dir)?;
        let lock_path = profile_dir.join(WRITER_LOCK_FILE);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(lock_path)?;
        for attempt in 0..WRITER_LOCK_ATTEMPTS {
            match try_lock(&file) {
                Ok(()) => return Ok(Self { file }),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if attempt + 1 < WRITER_LOCK_ATTEMPTS {
                        thread::sleep(WRITER_LOCK_DELAY);
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "another process is writing this moments profile",
        ))
    }
}

#[cfg(unix)]
fn try_lock(file: &File) -> io::Result<()> {
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;

    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }

    let result = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
    if result == 0 {
        Ok(())
    } else {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::WouldBlock {
            Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "another process is writing this moments profile",
            ))
        } else {
            Err(error)
        }
    }
}

#[cfg(windows)]
fn try_lock(file: &File) -> io::Result<()> {
    use std::ffi::c_void;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        event: *mut c_void,
    }

    unsafe extern "system" {
        fn LockFileEx(
            file: *mut c_void,
            flags: u32,
            reserved: u32,
            bytes_low: u32,
            bytes_high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }

    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        event: std::ptr::null_mut(),
    };
    let result = unsafe {
        LockFileEx(
            file.as_raw_handle() as *mut c_void,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if result != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::WouldBlock || error.raw_os_error() == Some(33) {
        Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "another process is writing this moments profile",
        ))
    } else {
        Err(error)
    }
}

#[cfg(windows)]
impl Drop for WriterLock {
    fn drop(&mut self) {
        use std::ffi::c_void;

        #[repr(C)]
        struct Overlapped {
            internal: usize,
            internal_high: usize,
            offset: u32,
            offset_high: u32,
            event: *mut c_void,
        }

        unsafe extern "system" {
            fn UnlockFileEx(
                file: *mut c_void,
                reserved: u32,
                bytes_low: u32,
                bytes_high: u32,
                overlapped: *mut Overlapped,
            ) -> i32;
        }

        let mut overlapped = Overlapped {
            internal: 0,
            internal_high: 0,
            offset: 0,
            offset_high: 0,
            event: std::ptr::null_mut(),
        };
        unsafe {
            let _ = UnlockFileEx(
                self.file.as_raw_handle() as *mut c_void,
                0,
                1,
                0,
                &mut overlapped,
            );
        }
    }
}

fn atomic_replace(destination: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "config has no parent"))?;
    fs::create_dir_all(parent)?;
    let file_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "config name is not Unicode"))?;
    let (temporary, mut file) = loop {
        let id = {
            let mut sequence = TEMP_SEQUENCE
                .lock()
                .expect("temporary file sequence poisoned");
            let id = *sequence;
            *sequence = sequence.wrapping_add(1);
            id
        };
        let candidate = parent.join(format!(".{file_name}.{}.{}.tmp", std::process::id(), id));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, destination)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use std::time::{Duration, Instant};

    static TEST_ID: AtomicUsize = AtomicUsize::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "harbor-moments-library-test-{}-{}",
                std::process::id(),
                TEST_ID.fetch_add(1, AtomicOrdering::Relaxed)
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

    fn p(dir: &Path, name: &str) -> PathBuf {
        dir.join(name)
    }

    #[test]
    fn default_empty_open_does_not_write_or_create_profile() {
        let root = TestDir::new();
        let profile = root.path().join("new-profile");
        let library = Library::open_in(&profile).unwrap();
        assert!(library.items().is_empty());
        assert_eq!(library.current_index(), None);
        assert_eq!(library.mode(), &LibraryMode::Writable);
        assert!(!profile.exists());
    }

    #[test]
    fn imports_preserve_order_dedupe_full_paths_and_enforce_sixty() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let dir_a = root.path().join("a");
        let dir_b = root.path().join("b");
        let first = p(&dir_a, "same.jpg");
        let same_name_other_dir = p(&dir_b, "same.jpg");
        let video = p(root.path(), "movie.MP4");
        let paths = vec![
            first.clone(),
            same_name_other_dir.clone(),
            first.clone(),
            video.clone(),
            p(root.path(), "notes.txt"),
        ];
        let mut library = Library::open_in(&profile).unwrap();
        let report = library.import_paths(paths).unwrap();
        assert_eq!(report.added, 3);
        assert_eq!(report.duplicates, 1);
        assert_eq!(report.unsupported, 1);
        assert_eq!(
            library
                .items()
                .iter()
                .map(|item| item.path())
                .collect::<Vec<_>>(),
            [&first, &same_name_other_dir, &video]
        );
        assert_eq!(library.items()[2].kind(), MediaKind::Video);

        let sixty = (0..LIMIT + 3)
            .map(|n| p(root.path(), &format!("{n}.png")))
            .collect::<Vec<_>>();
        let mut capped = Library::open_in(root.path().join("cap-profile")).unwrap();
        let report = capped.import_paths(sixty).unwrap();
        assert_eq!(report.added, LIMIT);
        assert_eq!(report.limit_reached, 3);
        assert_eq!(capped.items().len(), LIMIT);
    }

    #[test]
    fn selection_wraparound_and_current_item_restore_after_restart() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let first = p(root.path(), "first.png");
        let second = p(root.path(), "second.mov");
        let mut library = Library::open_in(&profile).unwrap();
        library
            .import_paths([first.clone(), second.clone()])
            .unwrap();
        assert_eq!(library.current().unwrap().path(), first);
        assert!(library.next().unwrap());
        assert_eq!(library.current().unwrap().path(), second);
        drop(library);

        let mut restored = Library::open_in(&profile).unwrap();
        assert_eq!(restored.current_index(), Some(1));
        assert_eq!(restored.current().unwrap().path(), second);
        assert!(restored.next().unwrap());
        assert_eq!(restored.current().unwrap().path(), first);
        assert!(restored.previous().unwrap());
        assert_eq!(restored.current().unwrap().path(), second);
    }

    #[test]
    fn remove_only_forgets_record_and_missing_media_does_not_prune_neighbors() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let present = p(root.path(), "present.jpg");
        let missing = p(root.path(), "missing.webp");
        fs::write(&present, b"not decoded by the library").unwrap();
        let mut library = Library::open_in(&profile).unwrap();
        library
            .import_paths([present.clone(), missing.clone()])
            .unwrap();
        assert_eq!(library.items()[0].availability(), Availability::Available);
        assert_eq!(library.items()[1].availability(), Availability::Missing);
        assert!(library.select(1).unwrap());
        drop(library);

        let mut restored = Library::open_in(&profile).unwrap();
        assert_eq!(restored.items().len(), 2);
        assert_eq!(restored.current().unwrap().path(), missing);
        assert!(restored.remove_current().unwrap());
        assert_eq!(restored.items().len(), 1);
        assert_eq!(restored.items()[0].path(), present);
        assert!(present.is_file(), "remove must never delete media");
    }

    #[test]
    fn damaged_and_future_configuration_are_read_only_and_byte_preserving() {
        let root = TestDir::new();
        for (folder, bytes, reason) in [
            ("broken", b"{oops".as_slice(), ReadOnlyReason::CorruptConfig),
            (
                "future",
                br#"{"version":2,"items":[],"current":null}"#.as_slice(),
                ReadOnlyReason::UnsupportedVersion(2),
            ),
        ] {
            let profile = root.path().join(folder);
            fs::create_dir_all(&profile).unwrap();
            let config = profile.join(CONFIG_FILE);
            fs::write(&config, bytes).unwrap();
            let original = fs::read(&config).unwrap();
            let mut library = Library::open_in(&profile).unwrap();
            assert_eq!(library.mode(), &LibraryMode::ReadOnly(reason));
            assert!(matches!(
                library.import_paths([p(root.path(), "cannot-add.png")]),
                Err(LibraryError::ReadOnly(_))
            ));
            assert_eq!(fs::read(&config).unwrap(), original);
        }
    }

    #[test]
    fn invalid_version_one_shape_is_read_only_and_preserved() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        fs::create_dir_all(&profile).unwrap();
        let config = profile.join(CONFIG_FILE);
        let raw = br#"{"version":1,"items":["relative.jpg"],"current":null}"#;
        fs::write(&config, raw).unwrap();
        let library = Library::open_in(&profile).unwrap();
        assert_eq!(
            library.mode(),
            &LibraryMode::ReadOnly(ReadOnlyReason::InvalidConfig)
        );
        assert_eq!(fs::read(config).unwrap(), raw);
    }

    #[test]
    fn profiles_are_independent_and_unchanged_actions_do_not_rewrite() {
        let root = TestDir::new();
        let profile_a = root.path().join("profile-a");
        let profile_b = root.path().join("profile-b");
        let mut a = Library::open_in(&profile_a).unwrap();
        let b = Library::open_in(&profile_b).unwrap();
        let media = p(root.path(), "one.jpg");
        a.import_paths([media.clone()]).unwrap();
        let original = fs::read(a.config_path()).unwrap();
        assert!(!a.select(0).unwrap());
        assert!(!a.next().unwrap());
        assert_eq!(fs::read(a.config_path()).unwrap(), original);
        assert!(b.items().is_empty());
        assert!(!profile_b.join(CONFIG_FILE).exists());
        assert!(a.config_path().is_file());
        let parsed: serde_json::Value = serde_json::from_slice(&original).unwrap();
        assert_eq!(parsed["version"], CONFIG_VERSION);
    }

    #[test]
    fn import_rejects_relative_path_without_touching_valid_entries() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let mut library = Library::open_in(&profile).unwrap();
        let good = p(root.path(), "ok.heic");
        library.import_paths([good.clone()]).unwrap();
        let report = library
            .import_paths([PathBuf::from("relative.jpg")])
            .unwrap();
        assert_eq!(report.non_absolute, 1);
        assert_eq!(library.items().len(), 1);
        assert_eq!(library.items()[0].path(), good);
    }

    #[test]
    fn stale_writer_preserves_external_corrupt_bytes_and_becomes_read_only() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let first = p(root.path(), "first.jpg");
        let second = p(root.path(), "second.jpg");
        let mut seed = Library::open_in(&profile).unwrap();
        seed.import_paths([first]).unwrap();
        let mut stale = Library::open_in(&profile).unwrap();
        let corrupt = b"{external-corrupt";
        fs::write(stale.config_path(), corrupt).unwrap();

        assert!(matches!(
            stale.import_paths([second.clone()]),
            Err(LibraryError::ExternalChange)
        ));
        assert_eq!(
            stale.mode(),
            &LibraryMode::ReadOnly(ReadOnlyReason::ExternalChange)
        );
        assert_eq!(fs::read(stale.config_path()).unwrap(), corrupt);
        assert!(matches!(
            stale.import_paths([second]),
            Err(LibraryError::ReadOnly(ReadOnlyReason::ExternalChange))
        ));
    }

    #[test]
    fn stale_writer_preserves_external_future_bytes_and_recovery_can_write() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let first = p(root.path(), "first.jpg");
        let second = p(root.path(), "second.jpg");
        let mut seed = Library::open_in(&profile).unwrap();
        seed.import_paths([first]).unwrap();
        let valid_v1 = fs::read(seed.config_path()).unwrap();
        let mut stale = Library::open_in(&profile).unwrap();
        let future = br#"{"version":99,"items":[],"current":null,"future":true}"#;
        fs::write(stale.config_path(), future).unwrap();

        assert!(matches!(
            stale.import_paths([second.clone()]),
            Err(LibraryError::ExternalChange)
        ));
        assert_eq!(fs::read(stale.config_path()).unwrap(), future);

        fs::write(stale.config_path(), valid_v1).unwrap();
        let mut recovered = Library::open_in(&profile).unwrap();
        assert_eq!(recovered.mode(), &LibraryMode::Writable);
        recovered.import_paths([second.clone()]).unwrap();
        assert_eq!(recovered.items().len(), 2);
        assert_eq!(recovered.items()[1].path(), second);
    }

    #[test]
    fn stale_writer_preserves_external_valid_v1_bytes() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let first = p(root.path(), "first.jpg");
        let external = p(root.path(), "external.jpg");
        let stale_item = p(root.path(), "stale.jpg");
        let mut seed = Library::open_in(&profile).unwrap();
        seed.import_paths([first]).unwrap();
        let mut stale = Library::open_in(&profile).unwrap();

        let mut external_writer = Library::open_in(&profile).unwrap();
        external_writer.import_paths([external.clone()]).unwrap();
        let external_bytes = fs::read(stale.config_path()).unwrap();

        assert!(matches!(
            stale.import_paths([stale_item]),
            Err(LibraryError::ExternalChange)
        ));
        assert_eq!(fs::read(stale.config_path()).unwrap(), external_bytes);
        let reopened = Library::open_in(&profile).unwrap();
        assert_eq!(reopened.items().len(), 2);
        assert_eq!(reopened.items()[1].path(), external);
    }

    #[test]
    fn two_process_writers_allow_one_snapshot_match() {
        if std::env::var_os("MOMENTS_LIBRARY_RACE_CHILD").is_some() {
            race_child_entrypoint();
            return;
        }

        let root = TestDir::new();
        let profile = root.path().join("profile");
        let go = root.path().join("go");
        let mut children = Vec::new();
        for (name, item_name) in [("a", "writer-a.jpg"), ("b", "writer-b.jpg")] {
            let ready = root.path().join(format!("{name}.ready"));
            let result = root.path().join(format!("{name}.result"));
            let item = p(root.path(), item_name);
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::two_process_writers_allow_one_snapshot_match",
                    "--nocapture",
                ])
                .env("MOMENTS_LIBRARY_RACE_CHILD", "1")
                .env("MOMENTS_LIBRARY_RACE_PROFILE", &profile)
                .env("MOMENTS_LIBRARY_RACE_READY", &ready)
                .env("MOMENTS_LIBRARY_RACE_GO", &go)
                .env("MOMENTS_LIBRARY_RACE_RESULT", &result)
                .env("MOMENTS_LIBRARY_RACE_ITEM", &item)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            children.push((child, ready, result));
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        while children.iter().any(|(_, ready, _)| !ready.exists()) {
            if Instant::now() >= deadline {
                for (child, _, _) in &mut children {
                    let _ = child.kill();
                }
                panic!("race child did not reach its pre-write barrier");
            }
            thread::sleep(Duration::from_millis(10));
        }
        fs::write(&go, b"go").unwrap();

        let mut results = Vec::new();
        for (child, _, result) in children {
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "race child failed: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            results.push(String::from_utf8(fs::read(result).unwrap()).unwrap());
        }
        assert_eq!(
            results
                .iter()
                .filter(|result| result.as_str() == "ok")
                .count(),
            1
        );
        assert_eq!(
            results
                .iter()
                .filter(|result| result.as_str() != "ok")
                .count(),
            1
        );

        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(profile.join(CONFIG_FILE)).unwrap()).unwrap();
        assert_eq!(value["version"], CONFIG_VERSION);
        assert_eq!(value["items"].as_array().unwrap().len(), 1);
        assert!(fs::read_dir(&profile)
            .unwrap()
            .filter_map(Result::ok)
            .all(|entry| !entry.file_name().to_string_lossy().ends_with(".tmp")));
    }

    fn race_child_entrypoint() {
        let profile = PathBuf::from(std::env::var_os("MOMENTS_LIBRARY_RACE_PROFILE").unwrap());
        let ready = PathBuf::from(std::env::var_os("MOMENTS_LIBRARY_RACE_READY").unwrap());
        let go = PathBuf::from(std::env::var_os("MOMENTS_LIBRARY_RACE_GO").unwrap());
        let result = PathBuf::from(std::env::var_os("MOMENTS_LIBRARY_RACE_RESULT").unwrap());
        let item = PathBuf::from(std::env::var_os("MOMENTS_LIBRARY_RACE_ITEM").unwrap());
        let mut library = Library::open_in(profile).unwrap();
        fs::write(ready, b"ready").unwrap();
        while !go.exists() {
            thread::sleep(Duration::from_millis(2));
        }
        let outcome = match library.import_paths([item]) {
            Ok(report) if report.added == 1 => "ok",
            Err(LibraryError::ExternalChange | LibraryError::WriterBusy) => "conflict",
            Err(error) => panic!("unexpected race child error: {error}"),
            Ok(report) => panic!("unexpected race child report: {report:?}"),
        };
        fs::write(result, outcome).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_local_path_lexer_accepts_only_drive_absolute_paths() {
        for path in [r"C:\Pictures\one.jpg", r"D:/Clips/one.mp4"] {
            assert!(validate_local_path_text(path).is_ok());
        }
        for path in [
            r"C:relative.jpg",
            r"\\server\share\one.jpg",
            r"\\?\C:\one.jpg",
            r"\\.\PhysicalDrive0\one.jpg",
            r"C:\folder\..\one.jpg",
            r"C:\one.jpg:thumbnail",
            r"C:\folder\name:stream.jpg",
        ] {
            assert!(matches!(
                validate_local_path_text(path),
                Err(LibraryError::PathNotLocal)
            ));
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_import_rejects_remote_and_lexically_unsafe_paths_before_metadata() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let mut library = Library::open_in(&profile).unwrap();
        let report = library
            .import_paths([
                PathBuf::from(r"\\server\share\missing.jpg"),
                PathBuf::from(r"\\?\C:\missing.jpg"),
                PathBuf::from(r"C:\missing\..\photo.jpg"),
                PathBuf::from(r"C:\missing.jpg:stream"),
            ])
            .unwrap();
        assert_eq!(report.non_absolute, 4);
        assert!(library.items().is_empty());
        assert!(!profile.exists());
    }

    #[cfg(windows)]
    #[test]
    fn windows_open_rejects_non_local_json_paths_and_preserves_raw_bytes() {
        for (index, path) in [
            r"\\server\share\one.jpg",
            r"\\?\C:\one.jpg",
            r"C:\folder\..\one.jpg",
            r"C:\one.jpg:stream",
        ]
        .into_iter()
        .enumerate()
        {
            let root = TestDir::new();
            let profile = root.path().join(format!("profile-{index}"));
            fs::create_dir_all(&profile).unwrap();
            let escaped = serde_json::to_string(path).unwrap();
            let raw = format!(r#"{{"version":1,"items":[{escaped}],"current":null}}"#).into_bytes();
            let config = profile.join(CONFIG_FILE);
            fs::write(&config, &raw).unwrap();

            let library = Library::open_in(&profile).unwrap();
            assert_eq!(
                library.mode(),
                &LibraryMode::ReadOnly(ReadOnlyReason::InvalidConfig)
            );
            assert_eq!(fs::read(config).unwrap(), raw);
        }
    }
}
