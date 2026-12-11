//! Profile-local storage for the user's next-launch dock placement preference.
//!
//! Reads are side-effect-free. [`Store::set`] is the explicit persistence
//! operation; malformed or newer configuration is never replaced.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub const FILE_NAME: &str = "dock-startup-v1.json";
pub const VERSION: u64 = 1;

const LOCK_FILE: &str = ".dock-startup-v1.lock";
const MAX_FILE_BYTES: u64 = 4096;
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(10);
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

/// The requested placement on the next application launch.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Window,
    Edge,
}

/// Errors returned by profile validation and preference storage.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    ProfileDirectoryMustBeAbsolute,
    CorruptConfig,
    UnsupportedVersion(u64),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProfileDirectoryMustBeAbsolute => {
                formatter.write_str("dock startup profile directory must be absolute")
            }
            Self::CorruptConfig => formatter.write_str("dock startup configuration is invalid"),
            Self::UnsupportedVersion(version) => {
                write!(
                    formatter,
                    "unsupported dock startup configuration version {version}"
                )
            }
            Self::Io(message) => write!(formatter, "dock startup I/O error: {message}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u64,
    mode: Mode,
}

impl Document {
    fn new(mode: Mode) -> Self {
        Self {
            version: VERSION,
            mode,
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let document: Self = serde_json::from_slice(bytes).map_err(|_| Error::CorruptConfig)?;
        if document.version != VERSION {
            return Err(Error::UnsupportedVersion(document.version));
        }
        Ok(document)
    }
}

/// Profile-scoped dock placement preference store.
pub struct Store {
    directory: PathBuf,
    file: PathBuf,
}

impl Store {
    /// Bind this store to an absolute profile directory without creating it.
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

    /// Read the saved mode. A missing preference defaults to [`Mode::Window`]
    /// and does not create a directory or file.
    pub fn read(&self) -> Result<Mode, Error> {
        Ok(read_document(&self.file)?.map_or(Mode::Window, |document| document.mode))
    }

    /// Explicitly persist a mode. Writers serialize per profile and a repeated
    /// value does not rewrite the preference file.
    pub fn set(&self, mode: Mode) -> Result<(), Error> {
        fs::create_dir_all(&self.directory)?;
        let _lock = WriterLock::acquire(&self.directory.join(LOCK_FILE))?;
        let existing = read_document(&self.file)?;
        if existing.is_some_and(|document| document.mode == mode) {
            return Ok(());
        }
        write_document(&self.directory, &self.file, &Document::new(mode))
    }
}

fn read_document(path: &Path) -> Result<Option<Document>, Error> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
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
    Document::decode(&bytes).map(Some)
}

fn write_document(directory: &Path, destination: &Path, document: &Document) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(document).map_err(|_| Error::CorruptConfig)?;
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

/// OS lock held for the duration of a serialized read-modify-write operation.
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
                            return Err(Error::Io("dock startup store is busy".into()));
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
                            return Err(Error::Io("dock startup store is busy".into()));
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
                    return Err(Error::Io("dock startup store is busy".into()));
                }
                thread::sleep(LOCK_POLL);
            }
        }

        #[cfg(not(any(unix, windows)))]
        {
            let _ = (path, deadline);
            Err(Error::Io(
                "cross-process dock startup locking is unsupported on this platform".into(),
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
                "harbor-dock-startup-{}-{}",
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

    #[test]
    fn opening_and_reading_missing_preference_defaults_without_creating_files() {
        let root = TestDir::new();
        let profile = root.path().join("profile-not-created");
        let store = Store::open_in(&profile).unwrap();
        assert_eq!(store.read().unwrap(), Mode::Window);
        assert!(!profile.exists());
    }

    #[test]
    fn set_persists_mode_and_reopens_with_saved_preference() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let store = Store::open_in(&profile).unwrap();
        store.set(Mode::Window).unwrap();
        assert_eq!(store.read().unwrap(), Mode::Window);
        assert!(profile.join(FILE_NAME).is_file());

        store.set(Mode::Edge).unwrap();
        assert_eq!(store.read().unwrap(), Mode::Edge);
        assert_eq!(
            Store::open_in(&profile).unwrap().read().unwrap(),
            Mode::Edge
        );
    }

    #[test]
    fn repeated_mode_does_not_rewrite_preference_file() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        let store = Store::open_in(&profile).unwrap();
        store.set(Mode::Edge).unwrap();
        let file = profile.join(FILE_NAME);
        let before_bytes = fs::read(&file).unwrap();
        let before_modified = fs::metadata(&file).unwrap().modified().unwrap();
        assert!(store.set(Mode::Edge).is_ok());
        assert_eq!(fs::read(&file).unwrap(), before_bytes);
        assert_eq!(
            fs::metadata(&file).unwrap().modified().unwrap(),
            before_modified
        );
    }

    #[test]
    fn malformed_and_future_configurations_are_preserved_on_write() {
        let root = TestDir::new();
        let profile = root.path().join("profile");
        fs::create_dir_all(&profile).unwrap();
        let path = profile.join(FILE_NAME);
        let store = Store::open_in(&profile).unwrap();

        for bytes in [
            br#"{"version":2,"mode":"edge"}"#.as_slice(),
            b"{invalid json".as_slice(),
            br#"{"version":1,"mode":"nowhere"}"#.as_slice(),
            br#"{"version":1,"mode":"edge","extra":true}"#.as_slice(),
        ] {
            fs::write(&path, bytes).unwrap();
            let original = fs::read(&path).unwrap();
            assert!(store.read().is_err());
            assert!(store.set(Mode::Window).is_err());
            assert_eq!(fs::read(&path).unwrap(), original);
        }
    }

    #[test]
    fn relative_profile_directory_is_rejected() {
        assert_eq!(
            Store::open_in("relative/profile").err(),
            Some(Error::ProfileDirectoryMustBeAbsolute)
        );
    }

    #[test]
    fn concurrent_process_writes_leave_a_valid_atomic_preference() {
        if std::env::var_os("DOCK_STARTUP_RACE_CHILD").is_some() {
            race_child();
            return;
        }

        let root = TestDir::new();
        let profile = root.path().join("profile");
        let gate = root.path().join("go");
        let mut children = Vec::new();
        for (tag, mode) in [("edge", "edge"), ("window", "window")] {
            let ready = root.path().join(format!("{tag}.ready"));
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::concurrent_process_writes_leave_a_valid_atomic_preference",
                    "--nocapture",
                ])
                .env("DOCK_STARTUP_RACE_CHILD", "1")
                .env("DOCK_STARTUP_RACE_DIR", &profile)
                .env("DOCK_STARTUP_RACE_GATE", &gate)
                .env("DOCK_STARTUP_RACE_READY", &ready)
                .env("DOCK_STARTUP_RACE_MODE", mode)
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            children.push((child, ready));
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        while children.iter().any(|(_, ready)| !ready.exists()) {
            assert!(
                Instant::now() < deadline,
                "dock startup race child timed out"
            );
            thread::sleep(Duration::from_millis(10));
        }
        fs::write(gate, b"go").unwrap();
        for (mut child, _) in children {
            let status = child.wait().unwrap();
            assert!(status.success(), "dock startup race child failed: {status}");
        }

        let mode = Store::open_in(&profile).unwrap().read().unwrap();
        assert!(matches!(mode, Mode::Window | Mode::Edge));
        let bytes = fs::read(profile.join(FILE_NAME)).unwrap();
        let document = Document::decode(&bytes).unwrap();
        assert_eq!(document.mode, mode);
    }

    fn race_child() {
        let profile = PathBuf::from(std::env::var_os("DOCK_STARTUP_RACE_DIR").unwrap());
        let gate = PathBuf::from(std::env::var_os("DOCK_STARTUP_RACE_GATE").unwrap());
        let ready = PathBuf::from(std::env::var_os("DOCK_STARTUP_RACE_READY").unwrap());
        let mode = match std::env::var("DOCK_STARTUP_RACE_MODE").unwrap().as_str() {
            "edge" => Mode::Edge,
            "window" => Mode::Window,
            other => panic!("unexpected test mode {other}"),
        };
        let store = Store::open_in(profile).unwrap();
        fs::write(ready, b"ready").unwrap();
        while !gate.is_file() {
            thread::sleep(Duration::from_millis(2));
        }
        for _ in 0..16 {
            store.set(mode).unwrap();
            thread::yield_now();
        }
    }
}
