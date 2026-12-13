//! Offline local music queue state for HarborDesk.
//!
//! Files are added only from paths explicitly supplied by the caller. The
//! crate never scans folders, decodes audio, starts a player, or modifies media.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

pub const CONFIG_FILE: &str = "music-queue-v1.json";
pub const CONFIG_VERSION: u64 = 1;
pub const MAX_TRACKS: usize = 10_000;
pub const MAX_CONFIG_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_PATH_BYTES: usize = 32_768;
const LOCK_FILE: &str = "music-queue-v1.json.lock";
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(10);
const TEMP_ATTEMPTS: usize = 8;

/// Persisted entry; identity is a random UUID created at first successful add.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Track {
    id: String,
    path: PathBuf,
}

impl Track {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// File name shown to a host UI; distinct directories may share this name.
    pub fn title(&self) -> &str {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AddReport {
    pub added: usize,
    pub duplicates: usize,
    pub unsupported: usize,
    pub non_absolute: usize,
    pub non_local: usize,
    pub not_regular_files: usize,
    pub unreadable: usize,
    pub non_unicode: usize,
    pub path_too_long: usize,
    pub limit_reached: usize,
}

impl AddReport {
    pub fn skipped(&self) -> usize {
        self.duplicates
            + self.unsupported
            + self.non_absolute
            + self.non_local
            + self.not_regular_files
            + self.unreadable
            + self.non_unicode
            + self.path_too_long
            + self.limit_reached
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReadOnlyReason {
    CorruptConfig,
    InvalidConfig,
    OversizedConfig,
    UnsupportedVersion(u64),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LibraryMode {
    Writable,
    ReadOnly(ReadOnlyReason),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibraryError {
    ProfileDirectoryMustBeAbsolute,
    ReadOnly,
    InvalidId,
    NotFound,
    WriterBusy,
    LimitExceeded,
    RandomSourceUnavailable,
    Io,
    Serialization,
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ProfileDirectoryMustBeAbsolute => "music profile directory must be absolute",
            Self::ReadOnly => "music queue is read-only",
            Self::InvalidId => "invalid track ID",
            Self::NotFound => "track not found",
            Self::WriterBusy => "music queue is busy",
            Self::LimitExceeded => "music queue limit exceeded",
            Self::RandomSourceUnavailable => "secure random source unavailable",
            Self::Io => "music queue I/O failed",
            Self::Serialization => "music queue serialization failed",
        })
    }
}

impl std::error::Error for LibraryError {}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Document {
    version: u64,
    tracks: Vec<StoredTrack>,
    cursor: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredDocument {
    version: u64,
    tracks: Vec<StoredTrack>,
    cursor: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredTrack {
    id: String,
    path: String,
}

impl Default for StoredDocument {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            tracks: Vec::new(),
            cursor: None,
        }
    }
}

impl Document {
    fn from_stored(stored: StoredDocument) -> Result<Self, ReadOnlyReason> {
        if stored.version != CONFIG_VERSION {
            return Err(ReadOnlyReason::UnsupportedVersion(stored.version));
        }
        if stored.tracks.len() > MAX_TRACKS {
            return Err(ReadOnlyReason::InvalidConfig);
        }
        let mut ids = HashSet::with_capacity(stored.tracks.len());
        let mut paths = HashSet::with_capacity(stored.tracks.len());
        for track in &stored.tracks {
            if !valid_id(&track.id)
                || !ids.insert(track.id.as_str())
                || !valid_persisted_path(&track.path)
                || !paths.insert(path_identity(&track.path))
            {
                return Err(ReadOnlyReason::InvalidConfig);
            }
        }
        if stored
            .cursor
            .as_ref()
            .is_some_and(|cursor| !ids.contains(cursor.as_str()))
        {
            return Err(ReadOnlyReason::InvalidConfig);
        }
        Ok(Self {
            version: stored.version,
            tracks: stored.tracks,
            cursor: stored.cursor,
        })
    }

    fn to_stored(&self) -> StoredDocument {
        StoredDocument {
            version: CONFIG_VERSION,
            tracks: self.tracks.clone(),
            cursor: self.cursor.clone(),
        }
    }

    fn validate(&self) -> Result<(), LibraryError> {
        if self.version != CONFIG_VERSION || self.tracks.len() > MAX_TRACKS {
            return Err(LibraryError::LimitExceeded);
        }
        let mut ids = HashSet::with_capacity(self.tracks.len());
        let mut paths = HashSet::with_capacity(self.tracks.len());
        for track in &self.tracks {
            if !valid_id(&track.id)
                || !ids.insert(track.id.as_str())
                || !valid_persisted_path(&track.path)
                || !paths.insert(path_identity(&track.path))
            {
                return Err(LibraryError::Serialization);
            }
        }
        if self
            .cursor
            .as_ref()
            .is_some_and(|id| !ids.contains(id.as_str()))
        {
            return Err(LibraryError::Serialization);
        }
        Ok(())
    }
}

enum Loaded {
    Missing,
    Valid(Document),
    ReadOnly(ReadOnlyReason),
}

/// Queue state backed by a versioned profile-local JSON file.
pub struct MusicLibrary {
    profile_dir: PathBuf,
    config_path: PathBuf,
    tracks: Vec<Track>,
    cursor: Option<String>,
    mode: LibraryMode,
}

impl MusicLibrary {
    /// Open `%LOCALAPPDATA%/HarborDesk/Music` without creating it.
    pub fn open_default() -> Result<Self, LibraryError> {
        let root = std::env::var_os("LOCALAPPDATA").ok_or(LibraryError::Io)?;
        Self::open_in(PathBuf::from(root).join("HarborDesk").join("Music"))
    }

    /// Open a profile directory without writing a default configuration.
    pub fn open_in(profile_dir: impl AsRef<Path>) -> Result<Self, LibraryError> {
        let profile_dir = profile_dir.as_ref();
        if !profile_dir.is_absolute() || !is_local_absolute(profile_dir) {
            return Err(LibraryError::ProfileDirectoryMustBeAbsolute);
        }
        let config_path = profile_dir.join(CONFIG_FILE);
        let mut library = Self {
            profile_dir: profile_dir.to_path_buf(),
            config_path,
            tracks: Vec::new(),
            cursor: None,
            mode: LibraryMode::Writable,
        };
        match load_document(&library.config_path)? {
            Loaded::Missing => {}
            Loaded::Valid(document) => library.apply_document(document),
            Loaded::ReadOnly(reason) => library.mode = LibraryMode::ReadOnly(reason),
        }
        Ok(library)
    }

    pub fn mode(&self) -> &LibraryMode {
        &self.mode
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn cursor_id(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    pub fn current(&self) -> Option<&Track> {
        self.cursor
            .as_deref()
            .and_then(|id| self.tracks.iter().find(|track| track.id == id))
    }

    /// Add only the explicitly supplied files. Unsupported, missing, unreadable,
    /// duplicate, or otherwise invalid selections are counted and skipped.
    pub fn add_selected_files<I, P>(&mut self, paths: I) -> Result<AddReport, LibraryError>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        self.add_resolving(paths, |path| fs::canonicalize(path))
    }

    fn add_resolving<I, P>(
        &mut self,
        paths: I,
        resolve: impl Fn(&Path) -> io::Result<PathBuf>,
    ) -> Result<AddReport, LibraryError>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        self.ensure_writable()?;
        let mut report = AddReport::default();
        let mut candidates = Vec::new();
        for path in paths {
            match prepare_selected_file(path.as_ref(), &mut report, &resolve) {
                Some(path) => candidates.push(path),
                None => continue,
            }
        }
        if candidates.is_empty() {
            return Ok(report);
        }
        self.transact(|document| {
            let mut changed = false;
            let mut seen: HashSet<_> = document
                .tracks
                .iter()
                .map(|t| path_identity(&t.path))
                .collect();
            for path in candidates {
                let path_text = path.to_str().ok_or(LibraryError::Serialization)?;
                if !seen.insert(path_identity(path_text)) {
                    report.duplicates += 1;
                    continue;
                }
                if document.tracks.len() >= MAX_TRACKS {
                    report.limit_reached += 1;
                    continue;
                }
                let id = fresh_id(document)?;
                document.tracks.push(StoredTrack {
                    id,
                    path: path_text.to_owned(),
                });
                report.added += 1;
                changed = true;
            }
            if document.cursor.is_none() && !document.tracks.is_empty() {
                document.cursor = Some(document.tracks[0].id.clone());
                changed = true;
            }
            Ok((report, changed))
        })
    }

    /// Remove a queue entry by stable ID. Media files are never modified.
    pub fn remove(&mut self, id: &str) -> Result<Track, LibraryError> {
        if !valid_id(id) {
            return Err(LibraryError::InvalidId);
        }
        self.transact(|document| {
            let index = document
                .tracks
                .iter()
                .position(|track| track.id == id)
                .ok_or(LibraryError::NotFound)?;
            let removed = document.tracks.remove(index);
            if document.cursor.as_deref() == Some(id) {
                document.cursor = if document.tracks.is_empty() {
                    None
                } else {
                    Some(
                        document.tracks[index.min(document.tracks.len() - 1)]
                            .id
                            .clone(),
                    )
                };
            }
            Ok((Track::from(removed), true))
        })
    }

    /// Select the displayed track by its stable ID, even if a different process edited the list.
    pub fn select(&mut self, id: &str) -> Result<Track, LibraryError> {
        if !valid_id(id) {
            return Err(LibraryError::InvalidId);
        }
        self.transact(|document| {
            let track = document
                .tracks
                .iter()
                .find(|track| track.id == id)
                .ok_or(LibraryError::NotFound)?
                .clone();
            let changed = document.cursor.as_deref() != Some(id);
            document.cursor = Some(track.id.clone());
            Ok((track.into(), changed))
        })
    }

    /// Advance in the user's insertion order, wrapping at either end; persist the cursor.
    pub fn next(&mut self) -> Result<Option<Track>, LibraryError> {
        self.move_cursor(true)
    }

    /// Move backward in insertion order, wrapping at either end; persist the cursor.
    pub fn previous(&mut self) -> Result<Option<Track>, LibraryError> {
        self.move_cursor(false)
    }

    /// Reload a profile after external repair. This operation is read-only.
    pub fn reload(&mut self) -> Result<(), LibraryError> {
        match load_document(&self.config_path)? {
            Loaded::Missing => {
                self.tracks.clear();
                self.cursor = None;
                self.mode = LibraryMode::Writable;
            }
            Loaded::Valid(document) => {
                self.apply_document(document);
                self.mode = LibraryMode::Writable;
            }
            Loaded::ReadOnly(reason) => {
                self.mode = LibraryMode::ReadOnly(reason);
            }
        }
        Ok(())
    }

    fn move_cursor(&mut self, forward: bool) -> Result<Option<Track>, LibraryError> {
        self.ensure_writable()?;
        if self.tracks.is_empty()
            && !self
                .config_path
                .try_exists()
                .map_err(|_| LibraryError::Io)?
        {
            return Ok(None);
        }
        let selected = self.transact(|document| {
            if document.tracks.is_empty() {
                return Ok((None, false));
            }
            let next_index = match document
                .cursor
                .as_deref()
                .and_then(|id| document.tracks.iter().position(|track| track.id == id))
            {
                None if forward => 0,
                None => document.tracks.len() - 1,
                Some(index) if forward => (index + 1) % document.tracks.len(),
                Some(index) => (index + document.tracks.len() - 1) % document.tracks.len(),
            };
            let next_id = document.tracks[next_index].id.clone();
            let changed = document.cursor.as_deref() != Some(next_id.as_str());
            document.cursor = Some(next_id.clone());
            Ok((Some(next_id), changed))
        })?;
        Ok(selected.and_then(|id| self.tracks.iter().find(|track| track.id == id).cloned()))
    }

    fn ensure_writable(&self) -> Result<(), LibraryError> {
        if self.mode == LibraryMode::Writable {
            Ok(())
        } else {
            Err(LibraryError::ReadOnly)
        }
    }

    fn transact<T>(
        &mut self,
        operation: impl FnOnce(&mut Document) -> Result<(T, bool), LibraryError>,
    ) -> Result<T, LibraryError> {
        self.ensure_writable()?;
        fs::create_dir_all(&self.profile_dir).map_err(|_| LibraryError::Io)?;
        let _lock = FileLock::acquire(&self.profile_dir.join(LOCK_FILE))?;
        let mut document = match load_document(&self.config_path)? {
            Loaded::Missing => StoredDocument::default(),
            Loaded::Valid(document) => document.to_stored(),
            Loaded::ReadOnly(reason) => {
                self.mode = LibraryMode::ReadOnly(reason);
                return Err(LibraryError::ReadOnly);
            }
        };
        let mut document_view = Document {
            version: document.version,
            tracks: std::mem::take(&mut document.tracks),
            cursor: document.cursor.take(),
        };
        let (value, changed) = operation(&mut document_view)?;
        document_view.validate()?;
        if changed {
            write_document(&self.profile_dir, &self.config_path, &document_view)?;
        }
        self.apply_document(document_view);
        Ok(value)
    }

    fn apply_document(&mut self, document: Document) {
        self.tracks = document.tracks.into_iter().map(Track::from).collect();
        self.cursor = document.cursor;
    }
}

impl From<StoredTrack> for Track {
    fn from(track: StoredTrack) -> Self {
        Self {
            id: track.id,
            path: PathBuf::from(track.path),
        }
    }
}

fn prepare_selected_file(
    path: &Path,
    report: &mut AddReport,
    resolve: &impl Fn(&Path) -> io::Result<PathBuf>,
) -> Option<PathBuf> {
    if !path.is_absolute() {
        report.non_absolute += 1;
        return None;
    }
    if !is_local_absolute(path) {
        report.non_local += 1;
        return None;
    }
    if !is_supported_audio(path) {
        report.unsupported += 1;
        return None;
    }
    let text = match path.to_str() {
        Some(text) => text,
        None => {
            report.non_unicode += 1;
            return None;
        }
    };
    if text.len() > MAX_PATH_BYTES {
        report.path_too_long += 1;
        return None;
    }
    let canonical = match resolve(path) {
        Ok(path) => path,
        Err(_) => {
            report.unreadable += 1;
            return None;
        }
    };
    // A local link can point outside the accepted namespace or at a non-audio
    // target. Reject that entry before opening it or starting a queue write.
    if !is_local_absolute(&canonical) {
        report.non_local += 1;
        return None;
    }
    if !is_supported_audio(&canonical) {
        report.unsupported += 1;
        return None;
    }
    let metadata = match fs::metadata(&canonical) {
        Ok(metadata) => metadata,
        Err(_) => {
            report.unreadable += 1;
            return None;
        }
    };
    if !metadata.is_file() {
        report.not_regular_files += 1;
        return None;
    }
    let mut file = match File::open(&canonical) {
        Ok(file) => file,
        Err(_) => {
            report.unreadable += 1;
            return None;
        }
    };
    let mut probe = [0u8; 1];
    if file.read(&mut probe).is_err() {
        report.unreadable += 1;
        return None;
    }
    if canonical.as_os_str().to_str().is_none() {
        report.non_unicode += 1;
        return None;
    }
    if canonical.as_os_str().to_string_lossy().len() > MAX_PATH_BYTES {
        report.path_too_long += 1;
        return None;
    }
    Some(canonical)
}

fn is_supported_audio(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "mp3"
            | "hstream" // versioned online descriptor, decoded only by the configured native transport
            | "m4a"
            | "m4b"
            | "aac"
            | "flac"
            | "wav"
            | "wave"
            | "ogg"
            | "oga"
            | "opus"
            | "wma"
            | "aif"
            | "aiff"
            | "alac"
            | "amr"
    )
}

fn valid_persisted_path(path: &str) -> bool {
    if path.len() > MAX_PATH_BYTES || !path.contains('.') {
        return false;
    }
    let path = Path::new(path);
    path.is_absolute() && is_local_absolute(path) && is_supported_audio(path)
}

#[cfg(windows)]
fn is_local_absolute(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    if !path.is_absolute() {
        return false;
    }
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    )
}

#[cfg(not(windows))]
fn is_local_absolute(path: &Path) -> bool {
    path.is_absolute()
}

fn path_identity(path: &str) -> String {
    #[cfg(windows)]
    {
        path.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && [8, 13, 18, 23].iter().all(|&index| bytes[index] == b'-')
        && bytes.iter().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                true
            } else {
                byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()
            }
        })
        && bytes[14] == b'4'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

fn fresh_id(document: &Document) -> Result<String, LibraryError> {
    for _ in 0..TEMP_ATTEMPTS {
        let id = new_id()?;
        if document.tracks.iter().all(|track| track.id != id) {
            return Ok(id);
        }
    }
    Err(LibraryError::RandomSourceUnavailable)
}

fn new_id() -> Result<String, LibraryError> {
    let mut bytes = [0u8; 16];
    secure_random(&mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut result = String::with_capacity(36);
    for (index, byte) in bytes.into_iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            result.push('-');
        }
        use fmt::Write as _;
        write!(&mut result, "{byte:02x}").map_err(|_| LibraryError::RandomSourceUnavailable)?;
    }
    Ok(result)
}

#[cfg(unix)]
fn secure_random(output: &mut [u8]) -> Result<(), LibraryError> {
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(output))
        .map_err(|_| LibraryError::RandomSourceUnavailable)
}

#[cfg(windows)]
fn secure_random(output: &mut [u8]) -> Result<(), LibraryError> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
    }
    let length = u32::try_from(output.len()).map_err(|_| LibraryError::RandomSourceUnavailable)?;
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), output.as_mut_ptr(), length, 2) };
    if status >= 0 {
        Ok(())
    } else {
        Err(LibraryError::RandomSourceUnavailable)
    }
}

#[cfg(not(any(unix, windows)))]
fn secure_random(_: &mut [u8]) -> Result<(), LibraryError> {
    Err(LibraryError::RandomSourceUnavailable)
}

fn load_document(path: &Path) -> Result<Loaded, LibraryError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        Err(_) => return Err(LibraryError::Io),
    };
    let size = file.metadata().map_err(|_| LibraryError::Io)?.len();
    if size > MAX_CONFIG_BYTES {
        return Ok(Loaded::ReadOnly(ReadOnlyReason::OversizedConfig));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| LibraryError::Io)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Ok(Loaded::ReadOnly(ReadOnlyReason::OversizedConfig));
    }
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => return Ok(Loaded::ReadOnly(ReadOnlyReason::CorruptConfig)),
    };
    let Some(version) = value.get("version").and_then(serde_json::Value::as_u64) else {
        return Ok(Loaded::ReadOnly(ReadOnlyReason::CorruptConfig));
    };
    if version != CONFIG_VERSION {
        return Ok(Loaded::ReadOnly(ReadOnlyReason::UnsupportedVersion(
            version,
        )));
    }
    let stored: StoredDocument = match serde_json::from_value(value) {
        Ok(stored) => stored,
        Err(_) => return Ok(Loaded::ReadOnly(ReadOnlyReason::CorruptConfig)),
    };
    match Document::from_stored(stored) {
        Ok(document) => Ok(Loaded::Valid(document)),
        Err(reason) => Ok(Loaded::ReadOnly(reason)),
    }
}

fn write_document(
    directory: &Path,
    destination: &Path,
    document: &Document,
) -> Result<(), LibraryError> {
    let bytes =
        serde_json::to_vec(&document.to_stored()).map_err(|_| LibraryError::Serialization)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(LibraryError::LimitExceeded);
    }
    let mut temp_path = None;
    let mut temp_file = None;
    for _ in 0..TEMP_ATTEMPTS {
        let candidate = directory.join(format!(
            "{CONFIG_FILE}.tmp-{}-{}",
            std::process::id(),
            new_id()?
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temp_path = Some(candidate);
                temp_file = Some(file);
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(LibraryError::Io),
        }
    }
    let source = temp_path.ok_or(LibraryError::Io)?;
    let mut cleanup = TempFile(source.clone());
    let mut file = temp_file.ok_or(LibraryError::Io)?;
    file.write_all(&bytes).map_err(|_| LibraryError::Io)?;
    file.sync_all().map_err(|_| LibraryError::Io)?;
    drop(file);
    atomic_replace(&source, destination)?;
    cleanup.0.clear();
    sync_directory(directory)?;
    Ok(())
}

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn atomic_replace(source: &Path, destination: &Path) -> Result<(), LibraryError> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        // std file I/O accepts long ordinary paths; the raw Win32 rename must
        // use the same canonical extended absolute spelling for both operands.
        let source = fs::canonicalize(source).map_err(|_| LibraryError::Io)?;
        let parent = fs::canonicalize(destination.parent().ok_or(LibraryError::Io)?)
            .map_err(|_| LibraryError::Io)?;
        let destination = parent.join(destination.file_name().ok_or(LibraryError::Io)?);
        let from: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        }
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) } != 0 {
            Ok(())
        } else {
            Err(LibraryError::Io)
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(source, destination).map_err(|_| LibraryError::Io)
    }
}

fn sync_directory(directory: &Path) -> Result<(), LibraryError> {
    #[cfg(unix)]
    {
        File::open(directory)
            .and_then(|file| file.sync_all())
            .map_err(|_| LibraryError::Io)
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}

#[derive(Debug)]
struct FileLock {
    file: File,
    #[cfg(windows)]
    overlapped: Overlapped,
}

impl FileLock {
    fn acquire(path: &Path) -> Result<Self, LibraryError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| LibraryError::Io)?;
        let deadline = Instant::now() + LOCK_TIMEOUT;
        #[cfg(windows)]
        let mut overlapped = Overlapped::default();
        #[cfg(unix)]
        let mut overlapped = ();
        loop {
            match try_lock(&file, &mut overlapped) {
                Ok(()) => {
                    return Ok(Self {
                        file,
                        #[cfg(windows)]
                        overlapped,
                    });
                }
                Err(error) if lock_contended(&error) => {
                    if Instant::now() >= deadline {
                        return Err(LibraryError::WriterBusy);
                    }
                    thread::sleep(LOCK_POLL);
                }
                Err(_) => return Err(LibraryError::Io),
            }
        }
    }
}

#[cfg(unix)]
impl Drop for FileLock {
    fn drop(&mut self) {
        unlock(&self.file, &mut ());
    }
}

#[cfg(windows)]
impl Drop for FileLock {
    fn drop(&mut self) {
        unlock(&self.file, &mut self.overlapped);
    }
}

#[cfg(unix)]
fn try_lock(file: &File, _: &mut ()) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    if unsafe { flock(file.as_raw_fd(), 2 | 4) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(unix)]
fn unlock(file: &File, _: &mut ()) {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    let _ = unsafe { flock(file.as_raw_fd(), 8) };
}

#[cfg(unix)]
fn lock_contended(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
}

#[cfg(windows)]
#[repr(C)]
#[derive(Debug, Default)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: *mut std::ffi::c_void,
}

#[cfg(windows)]
fn try_lock(file: &File, overlapped: &mut Overlapped) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LockFileEx(
            file: *mut std::ffi::c_void,
            flags: u32,
            reserved: u32,
            length_low: u32,
            length_high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    if unsafe {
        LockFileEx(
            file.as_raw_handle().cast(),
            0x2 | 0x1,
            0,
            u32::MAX,
            u32::MAX,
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
fn unlock(file: &File, overlapped: &mut Overlapped) {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn UnlockFileEx(
            file: *mut std::ffi::c_void,
            reserved: u32,
            length_low: u32,
            length_high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    let _ = unsafe {
        UnlockFileEx(
            file.as_raw_handle().cast(),
            0,
            u32::MAX,
            u32::MAX,
            overlapped,
        )
    };
}

#[cfg(windows)]
fn lock_contended(error: &io::Error) -> bool {
    error.raw_os_error() == Some(33)
}

#[cfg(not(any(unix, windows)))]
fn try_lock(_: &File, _: &mut ()) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "locking unavailable",
    ))
}

#[cfg(not(any(unix, windows)))]
fn unlock(_: &File, _: &mut ()) {}

#[cfg(not(any(unix, windows)))]
fn lock_contended(_: &io::Error) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    #[cfg(windows)]
    #[test]
    fn native_atomic_replace_preserves_new_existing_and_neighbor_long_paths() {
        use std::os::windows::ffi::OsStrExt;
        let base = std::env::var_os("HARBOR_BATCH_STAGE_DIRECTORY")
            .map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        assert!(base.is_absolute());
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let mut directory = base.join(format!("music-native-path-{}-{id}", std::process::id()));
        while directory.as_os_str().encode_wide().count() < 300 {
            directory.push("ordinary-path-segment-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
        }
        fs::create_dir_all(&directory).unwrap();
        let source = directory.join("queue-index-owned-temporary.json");
        let target = directory.join("music-queue-v1.json");
        let neighbor = directory.join("untouched-neighbor.json");
        assert!(source.is_absolute());
        assert!(!source.as_os_str().encode_wide().collect::<Vec<_>>().starts_with(&[92, 92, 63, 92]));
        assert!(source.as_os_str().encode_wide().count() > 260);
        fs::write(&neighbor, b"keep neighbor").unwrap();
        fs::write(&source, b"new queue preimage").unwrap();
        atomic_replace(&source, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new queue preimage");
        assert!(!source.exists());
        fs::write(&source, b"replacement queue").unwrap();
        atomic_replace(&source, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"replacement queue");
        assert_eq!(fs::read(&neighbor).unwrap(), b"keep neighbor");
        assert!(!source.exists());
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            Self(
                std::env::temp_dir()
                    .join(format!("harbor-music-library-{}-{id}", std::process::id())),
            )
        }

        fn file(&self, folder: &str, name: &str) -> PathBuf {
            let directory = self.0.join(folder);
            fs::create_dir_all(&directory).unwrap();
            let path = directory.join(name);
            fs::write(&path, b"test audio bytes").unwrap();
            path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn explicitly_selected_files_skip_invalid_entries_and_keep_same_names() {
        let dir = TestDir::new();
        let first = dir.file("one", "song.mp3");
        let second = dir.file("two", "song.mp3");
        let unsupported = dir.file("three", "notes.txt");
        let missing = dir.0.join("missing.mp3");
        let non_file = dir.0.join("four.mp3");
        fs::create_dir_all(&non_file).unwrap();
        let profile = dir.0.join("profile");
        let mut library = MusicLibrary::open_in(&profile).unwrap();

        let report = library
            .add_selected_files([
                first.clone(),
                second.clone(),
                first.clone(),
                unsupported,
                missing,
                non_file,
                PathBuf::from("relative.mp3"),
            ])
            .unwrap();
        assert_eq!(report.added, 2);
        assert_eq!(report.duplicates, 1);
        assert_eq!(report.unsupported, 1);
        assert_eq!(report.unreadable, 1);
        assert_eq!(report.not_regular_files, 1);
        assert_eq!(report.non_absolute, 1);
        assert_eq!(library.tracks().len(), 2);
        assert_ne!(library.tracks()[0].id(), library.tracks()[1].id());
        assert_eq!(library.tracks()[0].title(), "song.mp3");
        assert_eq!(library.tracks()[1].title(), "song.mp3");
        assert_ne!(library.tracks()[0].path(), library.tracks()[1].path());
    }

    #[test]
    fn selected_order_navigation_removal_and_reopen_restore_cursor() {
        let dir = TestDir::new();
        let first = dir.file("a", "same.mp3");
        let second = dir.file("b", "same.mp3");
        let third = dir.file("c", "third.flac");
        let profile = dir.0.join("profile");
        let mut library = MusicLibrary::open_in(&profile).unwrap();
        assert_eq!(
            library
                .add_selected_files([first, second, third])
                .unwrap()
                .added,
            3
        );

        let ids: Vec<String> = library
            .tracks()
            .iter()
            .map(|track| track.id().to_owned())
            .collect();
        let albums: Vec<_> = library
            .tracks()
            .iter()
            .map(|t| {
                t.path()
                    .parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
            })
            .collect();
        assert_eq!(albums, ["a", "b", "c"]);
        let last = library.previous().unwrap().unwrap();
        assert_eq!(last.id(), ids.last().unwrap());
        let first_again = library.next().unwrap().unwrap();
        assert_eq!(first_again.id(), ids[0]);
        let next_id = library.next().unwrap().unwrap().id().to_owned();

        let reopened = MusicLibrary::open_in(&profile).unwrap();
        assert_eq!(reopened.tracks(), library.tracks());
        assert_eq!(reopened.cursor_id(), Some(next_id.as_str()));
        assert_eq!(reopened.current().unwrap().id(), next_id);
        let removed = library.remove(&next_id).unwrap();
        assert_eq!(removed.id(), next_id);
        assert!(!library.tracks().iter().any(|track| track.id() == next_id));
        assert!(library.cursor_id().is_some());
    }

    #[test]
    fn canonical_target_is_classified_per_item_and_valid_neighbor_commits() {
        let dir = TestDir::new();
        let mask = dir.file("links", "looks-like-audio.wav");
        let text = dir.file("target", "notes.txt");
        let audio = dir.file("target", "real.WAV");
        let mut library = MusicLibrary::open_in(dir.0.join("profile")).unwrap();
        // Inject only resolution: file checks, import, profile write and reload are real.
        let report = library
            .add_resolving([&mask, &audio], |p| {
                fs::canonicalize(if p == mask { &text } else { p })
            })
            .unwrap();
        assert_eq!(
            (report.added, report.unsupported, report.skipped()),
            (1, 1, 1)
        );
        library.reload().unwrap();
        assert_eq!(library.current().unwrap().title(), "real.WAV");
    }

    #[test]
    fn stale_views_follow_the_durable_queue_through_empty_and_refill() {
        let dir = TestDir::new();
        let profile = dir.0.join("profile");
        let mut a = MusicLibrary::open_in(&profile).unwrap();
        let mut b = MusicLibrary::open_in(&profile).unwrap();
        assert_eq!(a.next().unwrap(), None);
        assert!(!profile.exists());
        b.add_selected_files([dir.file("b", "track.wav")]).unwrap();
        let old = a.previous().unwrap().unwrap();
        b.remove(old.id()).unwrap();
        assert_eq!(a.next().unwrap(), None);
        assert!(a.tracks().is_empty());
        b.add_selected_files([dir.file("a", "new.wav"), dir.file("b", "new.wav")])
            .unwrap();
        let second = b.tracks()[1].clone();
        assert_eq!(a.select(second.id()).unwrap(), second);
        assert_eq!(a.select(old.id()), Err(LibraryError::NotFound));
        b.reload().unwrap();
        assert_eq!(b.current(), Some(&second));
    }

    #[test]
    fn read_only_open_and_read_operations_do_not_create_profile_files() {
        let dir = TestDir::new();
        let profile = dir.0.join("not-created");
        let library = MusicLibrary::open_in(&profile).unwrap();
        assert!(library.tracks().is_empty());
        assert_eq!(library.current(), None);
        assert!(!profile.exists());
    }

    #[test]
    fn corrupt_future_and_invalid_documents_stay_byte_identical_and_read_only() {
        let dir = TestDir::new();
        fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(CONFIG_FILE);
        for (bytes, reason) in [
            (b"{broken".as_slice(), ReadOnlyReason::CorruptConfig),
            (
                br#"{"version":2,"tracks":[],"cursor":null}"#.as_slice(),
                ReadOnlyReason::UnsupportedVersion(2),
            ),
            (
                br#"{"version":1,"tracks":[{"id":"bad","path":"/tmp/song.mp3"}],"cursor":null}"#,
                ReadOnlyReason::InvalidConfig,
            ),
            (
                br#"{"version":1,"tracks":[],"cursor":null,"extra":true}"#,
                ReadOnlyReason::CorruptConfig,
            ),
        ] {
            fs::write(&path, bytes).unwrap();
            let mut library = MusicLibrary::open_in(&dir.0).unwrap();
            assert_eq!(library.mode(), &LibraryMode::ReadOnly(reason));
            assert_eq!(
                library.add_selected_files(Vec::<PathBuf>::new()),
                Err(LibraryError::ReadOnly)
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn media_paths_are_never_modified_by_queue_removal() {
        let dir = TestDir::new();
        let media = dir.file("album", "title.wav");
        let original = fs::read(&media).unwrap();
        let profile = dir.0.join("profile");
        let mut library = MusicLibrary::open_in(&profile).unwrap();
        let id = library.add_selected_files([media.clone()]).unwrap();
        assert_eq!(id.added, 1);
        let track_id = library.tracks()[0].id().to_owned();
        library.remove(&track_id).unwrap();
        assert_eq!(fs::read(media).unwrap(), original);
    }
}
