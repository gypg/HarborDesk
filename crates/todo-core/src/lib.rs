//! A versioned JSON-backed todo store suitable for multiple HarborDesk windows
//! and processes. See `README.md` and `schema/tasks-v1.schema.json`.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::error::Error as StdError;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::thread;
use std::time::{Duration, Instant};

pub mod delivery;
pub mod subtasks;
pub use subtasks::{Subtask, SubtaskStore};

pub const STORE_FILE_NAME: &str = "tasks-v1.json";
pub const STORE_VERSION: u64 = 1;
/// Version 3 adds the atomic reminder outbox. Version 2 remains reserved and
/// unsupported. A pre-outbox document stays byte-schema-compatible with v1.
pub const DELIVERY_STORE_VERSION: u64 = 3;
pub const MAX_STORE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_TASKS: usize = 10_000;
pub const MAX_TITLE_CHARS: usize = 256;
pub const MAX_NOTES_BYTES: usize = 16 * 1024;
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(2);

const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(10);
const MAX_ID_BYTES: usize = 36;
const TEMP_FILE_ATTEMPTS: usize = 8;

/// Errors contain no filesystem paths, input text, or serialization details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidInput,
    LimitExceeded,
    NotFound,
    RevisionConflict { expected: u64, actual: u64 },
    UnsupportedVersion,
    CorruptStore,
    LockTimeout,
    Io,
    RandomSource,
    UnsupportedPlatform,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput => f.write_str("invalid todo input"),
            Self::LimitExceeded => f.write_str("todo store limit exceeded"),
            Self::NotFound => f.write_str("todo not found"),
            Self::RevisionConflict { expected, actual } => {
                write!(
                    f,
                    "todo revision conflict (expected {expected}, actual {actual})"
                )
            }
            Self::UnsupportedVersion => f.write_str("unsupported todo store version"),
            Self::CorruptStore => f.write_str("todo store is invalid or corrupt"),
            Self::LockTimeout => f.write_str("todo store is busy"),
            Self::Io => f.write_str("todo store I/O failed"),
            Self::RandomSource => f.write_str("secure random source unavailable"),
            Self::UnsupportedPlatform => f.write_str("platform locking is unavailable"),
        }
    }
}

impl StdError for Error {}

fn io_error(_: io::Error) -> Error {
    Error::Io
}

/// Validated ISO proleptic Gregorian calendar date, years 0001 through 9999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CivilDate {
    year: u16,
    month: u8,
    day: u8,
}

impl CivilDate {
    pub fn new(year: u16, month: u8, day: u8) -> Result<Self, Error> {
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
            return Err(Error::InvalidInput);
        }
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let max_day = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if !(1..=max_day).contains(&day) {
            return Err(Error::InvalidInput);
        }
        Ok(Self { year, month, day })
    }

    pub const fn year(self) -> u16 {
        self.year
    }

    pub const fn month(self) -> u8 {
        self.month
    }

    pub const fn day(self) -> u8 {
        self.day
    }

    pub fn as_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FromStr for CivilDate {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let bytes = value.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return Err(Error::InvalidInput);
        }
        if !bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
        {
            return Err(Error::InvalidInput);
        }
        let year = value[0..4].parse().map_err(|_| Error::InvalidInput)?;
        let month = value[5..7].parse().map_err(|_| Error::InvalidInput)?;
        let day = value[8..10].parse().map_err(|_| Error::InvalidInput)?;
        Self::new(year, month, day)
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl Serialize for CivilDate {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.as_iso())
    }
}

impl<'de> Deserialize<'de> for CivilDate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = <&str>::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

/// Mutable user-authored task content. An absent date and reminder serialize as
/// JSON `null`; a reminder is an absolute Unix UTC timestamp in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskFields {
    pub title: String,
    pub notes: String,
    pub due_date: Option<CivilDate>,
    pub reminder_at_ms: Option<i64>,
}

impl TaskFields {
    pub fn new(
        title: impl Into<String>,
        notes: impl Into<String>,
        due_date: Option<CivilDate>,
        reminder_at_ms: Option<i64>,
    ) -> Result<Self, Error> {
        let fields = Self {
            title: title.into(),
            notes: notes.into(),
            due_date,
            reminder_at_ms,
        };
        fields.validate()?;
        Ok(fields)
    }

    fn validate(&self) -> Result<(), Error> {
        if self.title.trim().is_empty()
            || self.title.chars().count() > MAX_TITLE_CHARS
            || self.notes.len() > MAX_NOTES_BYTES
            || self.title.contains('\0')
            || self.notes.contains('\0')
            || self.reminder_at_ms.is_some_and(|v| v < 0)
        {
            return Err(Error::InvalidInput);
        }
        Ok(())
    }
}

/// Stable UUID v4 identifier and independently versioned row state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub revision: u64,
    pub fields: TaskFields,
    pub completed: bool,
    pub deleted: bool,
    /// Set in the same atomic commit as reminder claiming, so claimed reminders
    /// are never offered again after a restart or clock rollback.
    pub reminder_claimed_at_ms: Option<i64>,
}

impl Task {
    pub fn prepare_import(fields: TaskFields, completed: bool) -> Result<Self, Error> {
        fields.validate()?;
        Ok(Self {
            id: new_id()?,
            revision: 1,
            fields,
            completed,
            deleted: false,
            reminder_claimed_at_ms: None,
        })
    }
}

/// Read-only views. `Today` denotes the exact date supplied by the caller;
/// `Date` selects any other exact calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Query {
    All,
    Today(CivilDate),
    Date(CivilDate),
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderNotice {
    pub task_id: String,
    pub title: String,
    pub notes: String,
    pub due_date: Option<CivilDate>,
    pub scheduled_at_ms: i64,
    /// The task revision immediately before this atomic claim.
    pub revision: u64,
}

/// A single catch-up batch containing every currently overdue reminder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderBatch {
    pub claimed_at_ms: i64,
    pub items: Vec<ReminderNotice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u64,
    tasks: Vec<Task>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deliveries: Vec<delivery::Delivery>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            tasks: Vec::new(),
            deliveries: Vec::new(),
        }
    }
}

impl Document {
    fn validate(&self) -> Result<(), Error> {
        if self.version != STORE_VERSION && self.version != DELIVERY_STORE_VERSION {
            return Err(Error::UnsupportedVersion);
        }
        if self.version == STORE_VERSION && !self.deliveries.is_empty() {
            return Err(Error::CorruptStore);
        }
        if self.tasks.len() > MAX_TASKS {
            return Err(Error::LimitExceeded);
        }
        let mut ids = HashSet::with_capacity(self.tasks.len());
        for task in &self.tasks {
            if !valid_id(&task.id)
                || task.revision == 0
                || task.reminder_claimed_at_ms.is_some_and(|v| v < 0)
                || (task.reminder_claimed_at_ms.is_some() && task.fields.reminder_at_ms.is_none())
                || !ids.insert(task.id.as_str())
            {
                return Err(Error::CorruptStore);
            }
            task.fields.validate().map_err(|_| Error::CorruptStore)?;
        }
        delivery::validate(&self.deliveries)?;
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == MAX_ID_BYTES
        && [8, 13, 18, 23].iter().all(|&i| b[i] == b'-')
        && b.iter().enumerate().all(|(i, byte)| {
            if [8, 13, 18, 23].contains(&i) {
                true
            } else {
                byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()
            }
        })
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}

/// Shared store. Construct with [`Store::open_default`] for the HarborDesk user
/// profile, or [`Store::open`] for an explicitly supplied profile data directory.
#[derive(Debug, Clone)]
pub struct Store {
    directory: PathBuf,
}

impl Store {
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn open_default() -> Result<Self, Error> {
        let root = harbor_app_preferences::resolve_data_root_from_env().ok_or(Error::InvalidInput)?;
        Self::open(root.join("Todo"))
    }

    /// Use an explicit profile data directory. Opening it performs no filesystem
    /// access; read-only operations never create the directory or store file.
    pub fn open(directory: impl AsRef<Path>) -> Result<Self, Error> {
        let directory = directory.as_ref();
        if directory.as_os_str().is_empty() {
            return Err(Error::InvalidInput);
        }
        Ok(Self {
            directory: directory.to_path_buf(),
        })
    }

    fn data_path(&self) -> PathBuf {
        self.directory.join(STORE_FILE_NAME)
    }

    fn lock_path(&self) -> PathBuf {
        self.directory.join("tasks-v1.json.lock")
    }

    /// Read the validated on-disk snapshot; a missing file is an empty store.
    pub fn list(&self, query: Query) -> Result<Vec<Task>, Error> {
        let document = self.read_document()?;
        let mut tasks: Vec<Task> = document
            .tasks
            .into_iter()
            .filter(|task| match query {
                Query::All => !task.deleted,
                Query::Today(date) | Query::Date(date) => {
                    !task.deleted && task.fields.due_date == Some(date)
                }
                Query::Deleted => task.deleted,
            })
            .collect();
        tasks.sort_by(|left, right| {
            left.fields
                .due_date
                .cmp(&right.fields.due_date)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(tasks)
    }

    /// Fetch an active row by its stable identifier.
    pub fn get(&self, id: &str) -> Result<Task, Error> {
        if !valid_id(id) {
            return Err(Error::InvalidInput);
        }
        self.read_document()?
            .tasks
            .into_iter()
            .find(|task| task.id == id && !task.deleted)
            .ok_or(Error::NotFound)
    }

    /// Create one task with revision 1.
    pub fn create(&self, fields: TaskFields) -> Result<Task, Error> {
        let task = Task::prepare_import(fields, false)?;
        self.with_latest(|document| {
            if document.tasks.len() >= MAX_TASKS {
                return Err(Error::LimitExceeded);
            }
            document.tasks.push(task.clone());
            Ok(task)
        })
    }

    pub fn import_prepared(&self, tasks: &[Task]) -> Result<(), Error> {
        let mut ids = HashSet::new();
        for task in tasks {
            task.fields.validate()?;
            if !valid_id(&task.id) || !ids.insert(&task.id) || task.revision != 1
                || task.deleted || task.reminder_claimed_at_ms.is_some() {
                return Err(Error::InvalidInput);
            }
        }
        self.with_latest(|document| {
            let found = document.tasks.iter().filter(|task| ids.contains(&task.id)).count();
            if found == tasks.len() {
                return Ok(());
            }
            if found != 0 { return Err(Error::InvalidInput); }
            if document.tasks.len() + tasks.len() > MAX_TASKS {
                return Err(Error::LimitExceeded);
            }
            document.tasks.extend_from_slice(tasks);
            Ok(())
        })
    }

    pub fn delete_completed(&self, rows: &[(String, u64)]) -> Result<(), Error> {
        let selected: std::collections::HashMap<_, _> = rows.iter().cloned().collect();
        if selected.is_empty() || selected.len() != rows.len() { return Err(Error::InvalidInput); }
        self.with_latest(|document| {
            let mut count = 0;
            for task in &mut document.tasks {
                if let Some(&revision) = selected.get(&task.id) {
                    check_revision(task, revision)?;
                    if task.deleted || !task.completed { return Err(Error::InvalidInput); }
                    bump_revision(task)?;
                    task.deleted = true;
                    count += 1;
                }
            }
            if count != selected.len() { return Err(Error::NotFound); }
            Ok(())
        })
    }

    /// Replace authored fields only when `expected_revision` matches the latest
    /// value read inside the cross-process exclusive lock.
    pub fn update(
        &self,
        id: &str,
        expected_revision: u64,
        fields: TaskFields,
    ) -> Result<Task, Error> {
        if !valid_id(id) || expected_revision == 0 {
            return Err(Error::InvalidInput);
        }
        fields.validate()?;
        self.with_latest(|document| {
            let task = find_active_mut(document, id)?;
            check_revision(task, expected_revision)?;
            bump_revision(task)?;
            if task.fields.reminder_at_ms != fields.reminder_at_ms {
                task.reminder_claimed_at_ms = None;
            }
            task.fields = fields;
            Ok(task.clone())
        })
    }

    /// Change the completion flag using compare-and-swap row revision semantics.
    pub fn set_completed(
        &self,
        id: &str,
        expected_revision: u64,
        completed: bool,
    ) -> Result<Task, Error> {
        self.mutate_active(id, expected_revision, |task| {
            task.completed = completed;
            Ok(())
        })
    }

    /// Soft-delete an active task without discarding its contents or ID.
    pub fn delete(&self, id: &str, expected_revision: u64) -> Result<Task, Error> {
        self.mutate_active(id, expected_revision, |task| {
            task.deleted = true;
            Ok(())
        })
    }

    /// Restore a soft-deleted task. Its already claimed reminder remains claimed.
    pub fn restore(&self, id: &str, expected_revision: u64) -> Result<Task, Error> {
        if !valid_id(id) || expected_revision == 0 {
            return Err(Error::InvalidInput);
        }
        self.with_latest(|document| {
            let task = document
                .tasks
                .iter_mut()
                .find(|task| task.id == id && task.deleted)
                .ok_or(Error::NotFound)?;
            check_revision(task, expected_revision)?;
            bump_revision(task)?;
            task.deleted = false;
            Ok(task.clone())
        })
    }

    /// Atomically claim all active, incomplete reminders due by `now_ms`,
    /// persist their claimed markers, and return them in one catch-up batch.
    /// Use a nonnegative Unix UTC millisecond timestamp for `now_ms`.
    pub fn claim_due(&self, now_ms: i64) -> Result<ReminderBatch, Error> {
        self.publish_due_inner(now_ms, &[], &[], false)
    }

    fn mutate_active(
        &self,
        id: &str,
        expected_revision: u64,
        change: impl FnOnce(&mut Task) -> Result<(), Error>,
    ) -> Result<Task, Error> {
        if !valid_id(id) || expected_revision == 0 {
            return Err(Error::InvalidInput);
        }
        self.with_latest(|document| {
            let task = find_active_mut(document, id)?;
            check_revision(task, expected_revision)?;
            bump_revision(task)?;
            change(task)?;
            Ok(task.clone())
        })
    }

    fn read_document(&self) -> Result<Document, Error> {
        let file = match File::open(self.data_path()) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Document::default()),
            Err(error) => return Err(io_error(error)),
        };
        let size = file.metadata().map_err(io_error)?.len();
        if size > MAX_STORE_BYTES {
            return Err(Error::LimitExceeded);
        }
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(MAX_STORE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err(Error::LimitExceeded);
        }
        let document: Document = serde_json::from_slice(&bytes).map_err(|_| Error::CorruptStore)?;
        if document.version != STORE_VERSION && document.version != DELIVERY_STORE_VERSION {
            return Err(Error::UnsupportedVersion);
        }
        document.validate()?;
        Ok(document)
    }

    fn with_latest<T>(
        &self,
        operation: impl FnOnce(&mut Document) -> Result<T, Error>,
    ) -> Result<T, Error> {
        fs::create_dir_all(&self.directory).map_err(io_error)?;
        let _lock = StoreLock::acquire(&self.lock_path())?;
        let mut document = self.read_document()?;
        let value = operation(&mut document)?;
        document.validate()?;
        self.write_document(&document)?;
        Ok(value)
    }

    fn write_document(&self, document: &Document) -> Result<(), Error> {
        let bytes = serde_json::to_vec(document).map_err(|_| Error::CorruptStore)?;
        atomic_write_bytes(&self.directory, &self.data_path(), STORE_FILE_NAME, &bytes)
    }
}

fn find_active_mut<'a>(document: &'a mut Document, id: &str) -> Result<&'a mut Task, Error> {
    document
        .tasks
        .iter_mut()
        .find(|task| task.id == id && !task.deleted)
        .ok_or(Error::NotFound)
}

fn check_revision(task: &Task, expected: u64) -> Result<(), Error> {
    if task.revision == expected {
        Ok(())
    } else {
        Err(Error::RevisionConflict {
            expected,
            actual: task.revision,
        })
    }
}

fn bump_revision(task: &mut Task) -> Result<(), Error> {
    task.revision = task.revision.checked_add(1).ok_or(Error::LimitExceeded)?;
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

fn new_id() -> Result<String, Error> {
    let mut bytes = [0_u8; 16];
    secure_random(&mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut out = String::with_capacity(36);
    for (i, byte) in bytes.into_iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        use fmt::Write as _;
        write!(&mut out, "{byte:02x}").map_err(|_| Error::RandomSource)?;
    }
    Ok(out)
}

#[cfg(unix)]
fn secure_random(output: &mut [u8]) -> Result<(), Error> {
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(output))
        .map_err(|_| Error::RandomSource)
}

#[cfg(windows)]
fn secure_random(output: &mut [u8]) -> Result<(), Error> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
    }
    let length = u32::try_from(output.len()).map_err(|_| Error::RandomSource)?;
    // BCRYPT_USE_SYSTEM_PREFERRED_RNG (2), with a null algorithm handle.
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), output.as_mut_ptr(), length, 2) };
    if status >= 0 {
        Ok(())
    } else {
        Err(Error::RandomSource)
    }
}

#[cfg(not(any(unix, windows)))]
fn secure_random(_: &mut [u8]) -> Result<(), Error> {
    Err(Error::UnsupportedPlatform)
}

fn atomic_replace(source: &Path, destination: &Path) -> Result<(), Error> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        // Keep the store lock/temp/replace flags; resolve only the native
        // operands so long private profiles use the extended Windows form.
        let source = source.canonicalize().map_err(io_error)?;
        let destination = destination
            .parent()
            .ok_or(Error::InvalidInput)?
            .canonicalize()
            .map_err(io_error)?
            .join(destination.file_name().ok_or(Error::InvalidInput)?);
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
        // MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) } != 0 {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(source, destination).map_err(io_error)
    }
}

fn atomic_write_bytes(
    directory: &Path,
    destination: &Path,
    file_prefix: &str,
    bytes: &[u8],
) -> Result<(), Error> {
    if bytes.len() as u64 > MAX_STORE_BYTES {
        return Err(Error::LimitExceeded);
    }
    let mut temp_path = None;
    let mut temp_file = None;
    for _ in 0..TEMP_FILE_ATTEMPTS {
        let candidate = directory.join(format!(
            "{file_prefix}.tmp-{}-{}",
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
            Err(error) => return Err(io_error(error)),
        }
    }
    let path = temp_path.ok_or(Error::Io)?;
    let mut cleanup = TempFile(path.clone());
    let mut file = temp_file.ok_or(Error::Io)?;
    file.write_all(bytes).map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    drop(file);
    atomic_replace(&path, destination)?;
    cleanup.0 = PathBuf::new();
    sync_parent_directory(directory)?;
    Ok(())
}

fn sync_parent_directory(directory: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        File::open(directory)
            .and_then(|directory| directory.sync_all())
            .map_err(io_error)
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}

#[derive(Debug)]
struct StoreLock {
    file: File,
    #[cfg(windows)]
    overlapped: Overlapped,
}

impl StoreLock {
    fn acquire(path: &Path) -> Result<Self, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(io_error)?;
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
                    })
                }
                Err(error) if is_lock_contention(&error) => {
                    if Instant::now() >= deadline {
                        return Err(Error::LockTimeout);
                    }
                    thread::sleep(LOCK_POLL_INTERVAL);
                }
                Err(error) => return Err(io_error(error)),
            }
        }
    }
}

#[cfg(unix)]
impl Drop for StoreLock {
    fn drop(&mut self) {
        unlock(&self.file, &mut ());
    }
}

#[cfg(windows)]
impl Drop for StoreLock {
    fn drop(&mut self) {
        let Self { file, overlapped } = self;
        unlock(file, overlapped);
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
fn unlock(file: &File, _: ()) {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    let _ = unsafe { flock(file.as_raw_fd(), 8) };
}

#[cfg(unix)]
fn is_lock_contention(error: &io::Error) -> bool {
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
    // LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY; lock the full file.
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
fn unlock(file: &File, overlapped: *mut Overlapped) {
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
    if !overlapped.is_null() {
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
}

#[cfg(windows)]
fn is_lock_contention(error: &io::Error) -> bool {
    error.raw_os_error() == Some(33) // ERROR_LOCK_VIOLATION
}

#[cfg(not(any(unix, windows)))]
fn try_lock(_: &File, _: &mut ()) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no cross-process file locking support",
    ))
}

#[cfg(not(any(unix, windows)))]
fn unlock(_: &File, _: ()) {}

#[cfg(not(any(unix, windows)))]
fn is_lock_contention(_: &io::Error) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_ID: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
            Self(std::env::temp_dir().join(format!("harbor-todo-core-{}-{id}", std::process::id())))
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fields(title: &str, date: Option<&str>, reminder: Option<i64>) -> TaskFields {
        TaskFields::new(
            title,
            "notes",
            date.map(|date| date.parse().unwrap()),
            reminder,
        )
        .unwrap()
    }

    #[test]
    fn dates_accept_valid_gregorian_boundaries_and_reject_invalid_dates() {
        assert_eq!(
            "0001-01-01".parse::<CivilDate>().unwrap().as_iso(),
            "0001-01-01"
        );
        assert!("2000-02-29".parse::<CivilDate>().is_ok());
        assert!("2024-02-29".parse::<CivilDate>().is_ok());
        for invalid in [
            "0000-01-01",
            "1900-02-29",
            "2025-02-29",
            "2024-04-31",
            "2024-13-01",
            "2024-2-01",
            "2024/02/01",
            "2024-01-01T00",
            "１２２４-01-01",
        ] {
            assert!(invalid.parse::<CivilDate>().is_err(), "{invalid}");
        }
    }

    #[test]
    fn read_only_queries_never_create_files_or_directories() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        assert!(store.list(Query::All).unwrap().is_empty());
        assert!(!dir.0.exists());
    }

    #[test]
    fn create_query_complete_delete_and_restore_keep_stable_id() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        let date = "2026-12-11".parse().unwrap();
        let created = store
            .create(fields("today", Some("2026-12-11"), None))
            .unwrap();
        assert_eq!(created.revision, 1);
        assert!(valid_id(&created.id));
        assert_eq!(store.list(Query::Today(date)).unwrap().len(), 1);
        assert_eq!(store.list(Query::Date(date)).unwrap().len(), 1);
        assert_eq!(store.list(Query::All).unwrap()[0].id, created.id);

        let completed = store.set_completed(&created.id, 1, true).unwrap();
        assert_eq!(completed.revision, 2);
        assert!(completed.completed);
        let deleted = store.delete(&created.id, 2).unwrap();
        assert!(deleted.deleted);
        assert!(store.list(Query::All).unwrap().is_empty());
        assert_eq!(store.list(Query::Deleted).unwrap().len(), 1);
        assert_eq!(store.get(&created.id), Err(Error::NotFound));
        let restored = store.restore(&created.id, 3).unwrap();
        assert_eq!(restored.id, created.id);
        assert_eq!(restored.revision, 4);
        assert!(restored.completed);
    }

    #[test]
    fn stale_revision_is_rejected_without_overwriting_data() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        let created = store.create(fields("before", None, None)).unwrap();
        let latest = store
            .update(&created.id, 1, fields("latest", None, None))
            .unwrap();
        assert_eq!(latest.revision, 2);
        assert_eq!(
            store.update(&created.id, 1, fields("stale", None, None)),
            Err(Error::RevisionConflict {
                expected: 1,
                actual: 2
            })
        );
        assert_eq!(store.get(&created.id).unwrap().fields.title, "latest");
    }

    #[test]
    fn reminder_catchup_is_single_batch_and_skips_completed_deleted_future_and_claimed() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        let due = store.create(fields("due", None, Some(100))).unwrap();
        let done = store.create(fields("done", None, Some(80))).unwrap();
        store.set_completed(&done.id, 1, true).unwrap();
        let deleted = store.create(fields("deleted", None, Some(70))).unwrap();
        store.delete(&deleted.id, 1).unwrap();
        store.create(fields("future", None, Some(101))).unwrap();

        let first = store.claim_due(100).unwrap();
        assert_eq!(first.items.len(), 1);
        assert_eq!(first.items[0].task_id, due.id);
        assert_eq!(first.items[0].revision, 1);
        assert_eq!(store.get(&due.id).unwrap().revision, 2);
        assert!(store.claim_due(100).unwrap().items.is_empty());
        let later = store.claim_due(500).unwrap();
        assert_eq!(later.items.len(), 1);
        assert_eq!(later.items[0].title, "future");
        assert!(store.claim_due(500).unwrap().items.is_empty());
        assert_eq!(
            store.get(&due.id).unwrap().reminder_claimed_at_ms,
            Some(100)
        );
    }

    #[test]
    fn reminders_added_with_past_times_are_caught_up_and_edit_can_rearm_them() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        let created = store.create(fields("offline", None, Some(2))).unwrap();
        assert_eq!(store.claim_due(10).unwrap().items.len(), 1);
        let edited = store
            .update(&created.id, 2, fields("offline edited", None, Some(3)))
            .unwrap();
        assert_eq!(edited.reminder_claimed_at_ms, None);
        assert_eq!(store.claim_due(10).unwrap().items.len(), 1);
    }

    #[test]
    fn empty_claim_never_creates_store_or_rewrites_existing_bytes() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        assert!(store.claim_due(1).unwrap().items.is_empty());
        assert!(!dir.0.exists());

        let task = store.create(fields("future", None, Some(100))).unwrap();
        let path = dir.0.join(STORE_FILE_NAME);
        let before = fs::read(&path).unwrap();
        assert!(store.claim_due(50).unwrap().items.is_empty());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(store.get(&task.id).unwrap().revision, 1);
    }

    #[test]
    fn rejects_invalid_fields_ids_and_negative_timestamps() {
        assert!(TaskFields::new("  \n", "", None, None).is_err());
        assert!(TaskFields::new("title", "", None, Some(-1)).is_err());
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        assert_eq!(store.claim_due(-1), Err(Error::InvalidInput));
        assert_eq!(store.get("not-an-id"), Err(Error::InvalidInput));
    }

    #[test]
    fn schema_is_versioned_and_future_and_malformed_records_are_never_rewritten() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        let path = dir.0.join(STORE_FILE_NAME);
        fs::create_dir_all(&dir.0).unwrap();
        for (contents, expected) in [
            (
                br#"{"version":2,"tasks":[]}"#.as_slice(),
                Error::UnsupportedVersion,
            ),
            (
                br#"{"version":1,"tasks":[{"id":"x","revision":1}]}"#,
                Error::CorruptStore,
            ),
            (b"{not-json", Error::CorruptStore),
            (
                br#"{"version":1,"tasks":[],"extra":true}"#,
                Error::CorruptStore,
            ),
        ] {
            fs::write(&path, contents).unwrap();
            assert_eq!(store.list(Query::All).unwrap_err(), expected);
            assert_eq!(
                store.create(fields("must not write", None, None)),
                Err(expected)
            );
            assert_eq!(fs::read(&path).unwrap(), contents);
        }
    }

    #[test]
    fn enforces_store_size_before_json_decoding() {
        let dir = TestDir::new();
        fs::create_dir_all(&dir.0).unwrap();
        fs::write(
            dir.0.join(STORE_FILE_NAME),
            vec![b' '; MAX_STORE_BYTES as usize + 1],
        )
        .unwrap();
        assert_eq!(
            Store::open(&dir.0).unwrap().list(Query::All),
            Err(Error::LimitExceeded)
        );
    }

    #[test]
    fn exact_serialized_task_shape_roundtrips_without_user_path_or_secret_fields() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        let task = store
            .create(fields("schema title", Some("2024-02-29"), Some(5)))
            .unwrap();
        let raw = fs::read_to_string(dir.0.join(STORE_FILE_NAME)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["tasks"][0]["fields"]["due_date"], "2024-02-29");
        assert_eq!(value["tasks"][0]["fields"]["reminder_at_ms"], 5);
        assert_eq!(value["tasks"][0]["id"], task.id);
        assert_eq!(value["tasks"][0]["revision"], 1);
        assert!(value["tasks"][0]["reminder_claimed_at_ms"].is_null());
        assert!(!raw.contains(dir.0.to_string_lossy().as_ref()));
        assert!(!raw.contains("LOCALAPPDATA"));
    }

    #[test]
    fn lock_wait_has_a_fixed_upper_bound() {
        let dir = TestDir::new();
        fs::create_dir_all(&dir.0).unwrap();
        let lock_path = dir.0.join("tasks-v1.json.lock");
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_path = lock_path.clone();
        let worker = thread::spawn(move || {
            let _lock = StoreLock::acquire(&worker_path).unwrap();
            held_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        held_rx.recv().unwrap();
        let start = Instant::now();
        assert!(matches!(
            StoreLock::acquire(&lock_path),
            Err(Error::LockTimeout)
        ));
        assert!(start.elapsed() >= LOCK_TIMEOUT);
        assert!(start.elapsed() < LOCK_TIMEOUT + Duration::from_secs(2));
        release_tx.send(()).unwrap();
        worker.join().unwrap();
    }
}
