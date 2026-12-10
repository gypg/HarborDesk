//! Read-only daily task summaries for the calendar widget.
//!
//! This module backs the calendar's read-only per-day task counts and date
//! launch action.

use harbor_todo_core::{CivilDate as TodoDate, Error as TodoError, Query, Store, Task};
use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::SystemTime;

use crate::Date;

/// The Gregorian calendar's fixed Monday-first month grid size.
pub const VISIBLE_DAY_COUNT: usize = 42;
const TODO_STORE_FILE: &str = "tasks-v1.json";

/// Counts for one date in the visible calendar grid.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DayCounts {
    /// The grid date, or `None` for cells outside the supported Gregorian range.
    pub date: Option<Date>,
    /// Active tasks due on this date that are not completed.
    pub pending: u32,
    /// Active tasks due on this date that are completed.
    pub completed: u32,
}

impl DayCounts {
    /// Return the selection payload for this date. The visible task count is
    /// pending work; completed work remains available in `completed`.
    pub fn selection(self) -> Option<SelectedDay> {
        let date = self.date?;
        let iso_date = format_date(date)?;
        Some(SelectedDay {
            iso_date,
            status: format!("此日待办 {} 项", self.pending),
        })
    }
}

/// Values the calendar forwards when the user selects a day.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedDay {
    /// Canonical `YYYY-MM-DD` date argument.
    pub iso_date: String,
    /// Human-readable selected-day summary.
    pub status: String,
}

/// Why the shared task view is stale or unavailable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskLinkError {
    /// The shared store rejected its data or could not be read.
    Store(TodoError),
    /// The store file's metadata could not be inspected.
    FingerprintIo,
    /// The file changed while its snapshot was being read.
    ChangedDuringRead,
}

impl TaskLinkError {
    /// User-visible explanation suitable for the calendar status control.
    pub const fn message(self) -> &'static str {
        match self {
            Self::Store(TodoError::UnsupportedVersion) => "共享待办数据版本暂不支持",
            Self::Store(TodoError::CorruptStore) => "共享待办数据损坏或格式无效",
            Self::Store(TodoError::LockTimeout) => "共享待办数据正被占用，读取超时",
            Self::Store(TodoError::Io) | Self::FingerprintIo => "读取共享待办数据失败",
            Self::ChangedDuringRead => "共享待办数据在读取期间发生变化",
            Self::Store(_) => "共享待办数据暂时不可用",
        }
    }
}

/// One view-model result for a 42-cell calendar grid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TaskLinkView {
    /// Counts from the latest successful read; `None` means no valid snapshot
    /// has been loaded yet, rather than an empty task list.
    pub days: Option<[DayCounts; VISIBLE_DAY_COUNT]>,
    /// True when `days` contains the last known snapshot after a failed reload.
    pub stale: bool,
    /// Present whenever the last attempted refresh failed.
    pub error: Option<TaskLinkError>,
}

impl TaskLinkView {
    /// Build an unavailable view when the shared store cannot be opened.
    pub const fn unavailable(error: TaskLinkError) -> Self {
        Self {
            days: None,
            stale: true,
            error: Some(error),
        }
    }

    /// Counts for a date in the currently visible month grid.
    pub fn counts_for(self, date: Date) -> Option<DayCounts> {
        self.days?
            .iter()
            .copied()
            .find(|counts| counts.date == Some(date))
    }

    /// Visible error text that distinguishes stale data from no usable snapshot.
    pub fn error_message(self) -> Option<String> {
        self.error.map(|error| match self.days {
            Some(_) => format!("{}；当前显示上次成功读取的数据", error.message()),
            None => format!("{}；当前没有可用的待办计数", error.message()),
        })
    }

    /// Return the ISO date and status text for a date in the visible grid.
    pub fn select_day(self, date: Date) -> Option<SelectedDay> {
        self.counts_for(date)?.selection()
    }
}

/// Read-only seam that lets tests exercise caching with an in-memory task list.
trait TaskSource {
    fn list(&self, query: Query) -> Result<Vec<Task>, TodoError>;
}

impl TaskSource for Store {
    fn list(&self, query: Query) -> Result<Vec<Task>, TodoError> {
        Store::list(self, query)
    }
}

/// Cached, read-only connection to the shared todo store.
pub struct TaskLink {
    source: Box<dyn TaskSource>,
    store_path: PathBuf,
    last_attempted: Option<FileFingerprint>,
    last_known_tasks: Option<Vec<Task>>,
    error: Option<TaskLinkError>,
}

impl TaskLink {
    /// Open the shared `%LOCALAPPDATA%/HarborDesk/Todo` store without creating
    /// its directory or file. The first `refresh` performs one `Query::All`.
    pub fn open_default() -> Result<Self, TodoError> {
        let root = std::env::var_os("LOCALAPPDATA").ok_or(TodoError::InvalidInput)?;
        if root.is_empty() {
            return Err(TodoError::InvalidInput);
        }
        let store = Store::open_default()?;
        let store_path = PathBuf::from(root)
            .join("HarborDesk")
            .join("Todo")
            .join(TODO_STORE_FILE);
        Ok(Self::new(Box::new(store), store_path))
    }

    fn new(source: Box<dyn TaskSource>, store_path: PathBuf) -> Self {
        Self {
            source,
            store_path,
            last_attempted: None,
            last_known_tasks: None,
            error: None,
        }
    }

    /// Refresh only after the shared file fingerprint changes, then aggregate
    /// the cached tasks into the caller's current 42 visible dates.
    ///
    /// The only store query is `Query::All`; date grouping is in-memory and this
    /// method never creates, modifies, or removes shared-store files.
    pub fn refresh(&mut self, visible_days: &[Option<Date>; VISIBLE_DAY_COUNT]) -> TaskLinkView {
        let fingerprint = match file_fingerprint(&self.store_path) {
            Ok(fingerprint) => fingerprint,
            Err(()) => {
                // Retry after metadata becomes readable again; no stable
                // fingerprint exists to cache for this failed observation.
                self.last_attempted = None;
                self.error = Some(TaskLinkError::FingerprintIo);
                return self.view(visible_days);
            }
        };

        if self.last_attempted != Some(fingerprint) {
            // Remember the attempted version even on parse/read failure so a
            // stable malformed file does not trigger 42 repeated store reads.
            self.last_attempted = Some(fingerprint);
            match self.source.list(Query::All) {
                Err(error) => self.error = Some(TaskLinkError::Store(error)),
                Ok(tasks) => match file_fingerprint(&self.store_path) {
                    Ok(after_read) if after_read == fingerprint => {
                        self.last_known_tasks = Some(tasks);
                        self.error = None;
                    }
                    Ok(_) => self.error = Some(TaskLinkError::ChangedDuringRead),
                    Err(()) => {
                        self.last_attempted = None;
                        self.error = Some(TaskLinkError::FingerprintIo);
                    }
                },
            }
        }

        self.view(visible_days)
    }

    fn view(&self, visible_days: &[Option<Date>; VISIBLE_DAY_COUNT]) -> TaskLinkView {
        let days = self
            .last_known_tasks
            .as_deref()
            .map(|tasks| aggregate_visible(visible_days, tasks));
        TaskLinkView {
            days,
            stale: self.error.is_some(),
            error: self.error,
        }
    }
}

/// Aggregate a single `Query::All` result without performing any I/O.
pub fn aggregate_visible(
    visible_days: &[Option<Date>; VISIBLE_DAY_COUNT],
    tasks: &[Task],
) -> [DayCounts; VISIBLE_DAY_COUNT] {
    let mut counts = std::array::from_fn(|index| DayCounts {
        date: visible_days[index].filter(|date| date.is_valid()),
        pending: 0,
        completed: 0,
    });
    let mut indices = HashMap::with_capacity(VISIBLE_DAY_COUNT);
    for (index, day) in counts.iter().enumerate() {
        if let Some(date) = day.date {
            indices.insert(date, index);
        }
    }

    for task in tasks.iter().filter(|task| !task.deleted) {
        let Some(due_date) = task.fields.due_date.and_then(from_todo_date) else {
            continue;
        };
        let Some(&index) = indices.get(&due_date) else {
            continue;
        };
        let counter = if task.completed {
            &mut counts[index].completed
        } else {
            &mut counts[index].pending
        };
        *counter = counter.saturating_add(1);
    }
    counts
}

fn from_todo_date(date: TodoDate) -> Option<Date> {
    Date::new(i32::from(date.year()), date.month(), date.day())
}

fn format_date(date: Date) -> Option<String> {
    date.is_valid()
        .then(|| format!("{:04}-{:02}-{:02}", date.year, date.month, date.day))
}

/// Launch the current executable with `--todo-date YYYY-MM-DD`, without a shell.
pub fn open_day(date: Date) -> io::Result<Child> {
    let executable = std::env::current_exe()?;
    todo_command(executable, date)?.spawn()
}

fn todo_command(executable: PathBuf, date: Date) -> io::Result<Command> {
    let iso_date = format_date(date)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid Gregorian date"))?;
    let mut command = Command::new(executable);
    command.arg("--todo-date").arg(iso_date);
    Ok(command)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FileFingerprint {
    exists: bool,
    length: Option<u64>,
    modified: Option<SystemTime>,
    identity: Option<(u64, u64)>,
}

fn file_fingerprint(path: &Path) -> Result<FileFingerprint, ()> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(FileFingerprint {
                exists: false,
                length: None,
                modified: None,
                identity: None,
            });
        }
        Err(_) => return Err(()),
    };
    Ok(fingerprint_from_metadata(path, &metadata))
}

fn fingerprint_from_metadata(path: &Path, metadata: &Metadata) -> FileFingerprint {
    FileFingerprint {
        exists: true,
        length: Some(metadata.len()),
        modified: metadata.modified().ok(),
        identity: file_identity(path, metadata),
    }
}

#[cfg(windows)]
fn file_identity(path: &Path, _: &Metadata) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let file = fs::File::open(path).ok()?;
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: `info` is writable storage for the documented output structure,
    // and `file` keeps the raw handle alive for the duration of the call.
    let succeeded =
        unsafe { GetFileInformationByHandle(file.as_raw_handle() as isize, info.as_mut_ptr()) };
    if succeeded == 0 {
        return None;
    }
    // SAFETY: Windows initialized the full structure when the call succeeded.
    let info = unsafe { info.assume_init() };
    let file_index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Some((u64::from(info.dwVolumeSerialNumber), file_index))
}

#[cfg(unix)]
fn file_identity(_: &Path, metadata: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(not(any(windows, unix)))]
fn file_identity(_: &Path, _: &Metadata) -> Option<(u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            loop {
                let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!(
                    "harbor-calendar-task-link-{}-{serial}",
                    std::process::id()
                ));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create temporary fixture directory: {error}"),
                }
            }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct FakeSource {
        result: RefCell<Result<Vec<Task>, TodoError>>,
        calls: Cell<usize>,
        last_query: Cell<Option<Query>>,
    }

    impl FakeSource {
        fn new(result: Result<Vec<Task>, TodoError>) -> Self {
            Self {
                result: RefCell::new(result),
                calls: Cell::new(0),
                last_query: Cell::new(None),
            }
        }

        fn set_result(&self, result: Result<Vec<Task>, TodoError>) {
            *self.result.borrow_mut() = result;
        }
    }

    fn replace_fixture(path: &Path, bytes: &[u8]) {
        let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let file_name = path
            .file_name()
            .expect("fixture path has a file name")
            .to_string_lossy();
        let staged = path.with_file_name(format!("{file_name}.replacement-{serial}"));
        fs::write(&staged, bytes).unwrap();
        fs::remove_file(path).unwrap();
        fs::rename(staged, path).unwrap();
    }

    impl TaskSource for FakeSource {
        fn list(&self, query: Query) -> Result<Vec<Task>, TodoError> {
            self.calls.set(self.calls.get() + 1);
            self.last_query.set(Some(query));
            self.result.borrow().clone()
        }
    }

    impl TaskSource for Rc<FakeSource> {
        fn list(&self, query: Query) -> Result<Vec<Task>, TodoError> {
            self.as_ref().list(query)
        }
    }

    fn task(id: &str, date: Option<Date>, completed: bool, deleted: bool) -> Task {
        let due_date = date.map(|date| {
            TodoDate::new(date.year as u16, date.month, date.day)
                .expect("fixture date is valid for todo-core")
        });
        Task {
            id: id.to_owned(),
            revision: 1,
            fields: harbor_todo_core::TaskFields::new("fixture", "", due_date, None).unwrap(),
            completed,
            deleted,
            reminder_claimed_at_ms: None,
        }
    }

    fn date_index(days: &[DayCounts; VISIBLE_DAY_COUNT], date: Date) -> usize {
        days.iter()
            .position(|day| day.date == Some(date))
            .expect("date is in the visible grid")
    }

    #[test]
    fn aggregates_pending_completed_and_returns_selection_payload() {
        let first_of_month = Date::new(2024, 3, 1).unwrap();
        let visible = first_of_month.grid();
        let leap_day = Date::new(2024, 2, 29).unwrap();
        let tasks = vec![
            task("pending-a", Some(first_of_month), false, false),
            task("pending-b", Some(first_of_month), false, false),
            task("completed", Some(first_of_month), true, false),
            task("leap-day", Some(leap_day), false, false),
            task("deleted", Some(first_of_month), false, true),
            task("undated", None, false, false),
            task(
                "outside",
                Some(Date::new(2025, 1, 1).unwrap()),
                false,
                false,
            ),
        ];

        let counts = aggregate_visible(&visible, &tasks);
        let selected = counts[date_index(&counts, first_of_month)];
        assert_eq!((selected.pending, selected.completed), (2, 1));
        assert_eq!(
            selected.selection(),
            Some(SelectedDay {
                iso_date: "2024-03-01".to_owned(),
                status: "此日待办 2 项".to_owned(),
            })
        );
        let leap_counts = counts[date_index(&counts, leap_day)];
        assert_eq!((leap_counts.pending, leap_counts.completed), (1, 0));
        assert_eq!(counts.len(), VISIBLE_DAY_COUNT);
    }

    #[test]
    fn one_query_per_fingerprint_and_read_only_store_file() {
        let date = Date::new(2026, 12, 11).unwrap();
        let visible = date.grid();
        let temp = TempDir::new();
        let path = temp.0.join(TODO_STORE_FILE);
        fs::write(&path, b"fixture snapshot A").unwrap();
        let source = Rc::new(FakeSource::new(Ok(vec![task(
            "first",
            Some(date),
            false,
            false,
        )])));
        let mut link = TaskLink::new(Box::new(source.clone()), path.clone());
        let original_bytes = fs::read(&path).unwrap();
        let original_fingerprint = file_fingerprint(&path).unwrap();

        let first = link.refresh(&visible);
        assert!(!first.stale);
        assert_eq!(source.calls.get(), 1);
        assert_eq!(source.last_query.get(), Some(Query::All));
        assert_eq!(fs::read(&path).unwrap(), original_bytes);
        assert_eq!(file_fingerprint(&path).unwrap(), original_fingerprint);

        let second = link.refresh(&visible);
        assert!(!second.stale);
        assert_eq!(
            source.calls.get(),
            1,
            "unchanged fingerprint must not reload"
        );
        assert_eq!(file_fingerprint(&path).unwrap(), original_fingerprint);

        replace_fixture(&path, b"fixture snapshot B is longer");
        let changed_fingerprint = file_fingerprint(&path).unwrap();
        assert_ne!(changed_fingerprint.identity, original_fingerprint.identity);
        source.set_result(Ok(vec![task("second", Some(date), true, false)]));
        let changed = link.refresh(&visible);
        assert!(!changed.stale);
        assert_eq!(
            source.calls.get(),
            2,
            "one reload for the changed fingerprint"
        );
        assert_eq!(source.last_query.get(), Some(Query::All));
        let changed_counts = changed.days.unwrap()[date_index(&changed.days.unwrap(), date)];
        assert_eq!((changed_counts.pending, changed_counts.completed), (0, 1));
        assert_eq!(fs::read(&path).unwrap(), b"fixture snapshot B is longer");
        assert_eq!(file_fingerprint(&path).unwrap(), changed_fingerprint);
    }

    #[test]
    fn corrupt_and_future_errors_keep_last_known_counts_and_mark_stale() {
        let date = Date::new(2026, 12, 11).unwrap();
        let visible = date.grid();
        let temp = TempDir::new();
        let path = temp.0.join(TODO_STORE_FILE);
        fs::write(&path, b"valid snapshot").unwrap();
        let source = Rc::new(FakeSource::new(Ok(vec![task(
            "known",
            Some(date),
            false,
            false,
        )])));
        let mut link = TaskLink::new(Box::new(source.clone()), path.clone());
        let initial = link.refresh(&visible);
        assert_eq!(
            initial.days.unwrap()[date_index(&initial.days.unwrap(), date)].pending,
            1
        );

        replace_fixture(&path, b"{\"version\":2,\"tasks\":[]}");
        source.set_result(Err(TodoError::UnsupportedVersion));
        let future = link.refresh(&visible);
        assert!(future.stale);
        assert_eq!(
            future.error,
            Some(TaskLinkError::Store(TodoError::UnsupportedVersion))
        );
        assert!(future.error_message().unwrap().contains("版本暂不支持"));
        assert_eq!(
            future.days.unwrap()[date_index(&future.days.unwrap(), date)].pending,
            1
        );

        replace_fixture(&path, b"corrupt fixture with different length");
        source.set_result(Err(TodoError::CorruptStore));
        let corrupt = link.refresh(&visible);
        assert!(corrupt.stale);
        assert_eq!(
            corrupt.error,
            Some(TaskLinkError::Store(TodoError::CorruptStore))
        );
        assert_eq!(
            corrupt.days.unwrap()[date_index(&corrupt.days.unwrap(), date)].pending,
            1
        );

        replace_fixture(&path, b"valid recovered fixture, longer again");
        source.set_result(Ok(vec![task("recovered", Some(date), true, false)]));
        let recovered = link.refresh(&visible);
        assert!(!recovered.stale);
        assert_eq!(recovered.error, None);
        let recovered_counts = recovered.days.unwrap()[date_index(&recovered.days.unwrap(), date)];
        assert_eq!(
            (recovered_counts.pending, recovered_counts.completed),
            (0, 1)
        );
    }

    #[test]
    fn first_read_error_is_visible_and_never_faked_as_empty_counts() {
        let date = Date::new(2026, 12, 11).unwrap();
        let visible = date.grid();
        let temp = TempDir::new();
        let path = temp.0.join(TODO_STORE_FILE);
        fs::write(&path, b"future-version-fixture").unwrap();
        let source = Rc::new(FakeSource::new(Err(TodoError::UnsupportedVersion)));
        let mut link = TaskLink::new(Box::new(source.clone()), path);

        let result = link.refresh(&visible);
        assert!(result.stale);
        assert!(result.days.is_none());
        assert!(result
            .error_message()
            .unwrap()
            .contains("当前没有可用的待办计数"));
        assert_eq!(source.calls.get(), 1);
        let unchanged = link.refresh(&visible);
        assert!(unchanged.days.is_none());
        assert_eq!(source.calls.get(), 1, "stable bad file is not reread");
    }

    #[test]
    fn open_day_builds_a_shell_free_canonical_argument_list() {
        assert_eq!(
            format_date(Date::new(2000, 2, 29).unwrap()).as_deref(),
            Some("2000-02-29")
        );
        let command = todo_command(
            PathBuf::from(r"C:\Program Files\HarborDesk\HarborDock.exe"),
            Date::new(2026, 12, 11).unwrap(),
        )
        .unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, ["--todo-date", "2026-12-11"]);
        assert_eq!(
            command.get_program(),
            r"C:\Program Files\HarborDesk\HarborDock.exe"
        );
        assert_eq!(
            todo_command(
                PathBuf::from("unused.exe"),
                Date {
                    year: 2024,
                    month: 2,
                    day: 30
                }
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::InvalidInput
        );
    }
}
