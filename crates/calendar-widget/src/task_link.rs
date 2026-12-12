//! Read-only daily task summaries for the calendar widget.
//!
//! This module backs the calendar's read-only per-day task counts and date
//! launch action.

use harbor_task_series::{Error as SeriesError, ProjectionState, SeriesSnapshot, SeriesStore};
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
    /// The recurring-task sidecar rejected its data or could not be read.
    Series(SeriesError),
    /// Both independently versioned read-only stores failed to load.
    BothStores {
        todo: TodoError,
        series: SeriesError,
    },
    /// The store file's metadata could not be inspected.
    FingerprintIo,
    /// The file changed while its snapshot was being read.
    ChangedDuringRead,
}

impl TaskLinkError {
    /// User-visible explanation suitable for the calendar status control.
    pub fn message(self) -> String {
        match self {
            Self::Store(error) => todo_error_message(error).to_owned(),
            Self::Series(error) => series_error_message(error).to_owned(),
            Self::BothStores { todo, series } => format!(
                "{}；{}",
                todo_error_message(todo),
                series_error_message(series)
            ),
            Self::FingerprintIo => "读取共享待办文件状态失败".to_owned(),
            Self::ChangedDuringRead => "共享待办数据在读取期间发生变化".to_owned(),
        }
    }
}

fn todo_error_message(error: TodoError) -> &'static str {
    match error {
        TodoError::UnsupportedVersion => "共享待办数据版本暂不支持",
        TodoError::CorruptStore => "共享待办数据损坏或格式无效",
        TodoError::LockTimeout => "共享待办数据正被占用，读取超时",
        TodoError::Io => "读取共享待办数据失败",
        TodoError::InvalidInput => "共享待办数据路径无效",
        TodoError::LimitExceeded => "共享待办数据超出容量限制",
        TodoError::NotFound => "共享待办任务不存在",
        TodoError::RevisionConflict { .. } => "共享待办数据版本冲突",
        TodoError::RandomSource => "共享待办数据随机源不可用",
        TodoError::UnsupportedPlatform => "当前平台不支持共享待办数据",
    }
}

fn series_error_message(error: SeriesError) -> &'static str {
    match error {
        SeriesError::InvalidInput => "重复待办数据路径无效",
        SeriesError::SourceInactive => "重复待办源任务已完成或删除",
        SeriesError::SourceMissing => "重复待办源任务不存在",
        SeriesError::RevisionConflict { .. } => "重复待办规则版本冲突",
        SeriesError::NotFound => "重复待办规则不存在",
        SeriesError::UnsupportedVersion => "重复待办数据版本暂不支持",
        SeriesError::CorruptStore => "重复待办数据损坏或格式无效",
        SeriesError::LimitExceeded => "重复待办数据超出容量限制",
        SeriesError::LockTimeout => "重复待办数据正被占用，读取超时",
        SeriesError::Io => "读取重复待办数据失败",
        SeriesError::InvalidRule => "重复待办规则无效",
        SeriesError::InvalidDate => "重复待办日期无效",
        SeriesError::ReversedRange => "重复待办查询日期范围无效",
        SeriesError::RangeTooLarge => "重复待办查询日期范围过大",
        SeriesError::Todo(_) => "读取重复待办源任务失败",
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

trait SeriesSource {
    fn read(&self) -> Result<SeriesSnapshot, SeriesError>;
}

impl TaskSource for Store {
    fn list(&self, query: Query) -> Result<Vec<Task>, TodoError> {
        Store::list(self, query)
    }
}

impl SeriesSource for SeriesStore {
    fn read(&self) -> Result<SeriesSnapshot, SeriesError> {
        SeriesStore::read(self)
    }
}

/// Cached, read-only connection to the shared todo store.
pub struct TaskLink {
    revision: u64,
    source: Box<dyn TaskSource>,
    series_source: Box<dyn SeriesSource>,
    todo_path: PathBuf,
    series_path: PathBuf,
    last_attempted_todo: Option<FileFingerprint>,
    last_attempted_series: Option<FileFingerprint>,
    last_known_tasks: Option<Vec<Task>>,
    last_known_series: Option<SeriesSnapshot>,
    pending_tasks: Option<Vec<Task>>,
    pending_series: Option<SeriesSnapshot>,
    last_good_view: Option<CachedView>,
    #[cfg(test)]
    aggregate_calls: usize,
    todo_error: Option<TodoError>,
    series_error: Option<SeriesError>,
    transient_error: Option<TaskLinkError>,
    projection_error: Option<SeriesError>,
}

impl TaskLink {
    pub(crate) fn snapshot(&self) -> Option<(&[Task], &SeriesSnapshot)> {
        Some((
            self.last_known_tasks.as_deref()?,
            self.last_known_series.as_ref()?,
        ))
    }
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }
    pub(crate) fn board(&self, state: &crate::CalendarState) -> crate::board::Board {
        match (&self.last_known_tasks, &self.last_known_series) {
            (Some(tasks), Some(series)) => crate::board::project(state, tasks, series),
            _ => crate::board::Board {
                error: Some("等待共享待办的有效快照".into()),
                ..Default::default()
            },
        }
    }

    /// Open the shared `%LOCALAPPDATA%/HarborDesk/Todo` store without creating
    /// its directory or file. The first `refresh` performs one `Query::All`.
    pub fn open_default() -> Result<Self, TaskLinkError> {
        let root = std::env::var_os("LOCALAPPDATA")
            .ok_or(TaskLinkError::Store(TodoError::InvalidInput))?;
        if root.is_empty() {
            return Err(TaskLinkError::Store(TodoError::InvalidInput));
        }
        let todo_dir = PathBuf::from(root).join("HarborDesk").join("Todo");
        Self::open_in(&todo_dir)
    }

    pub(crate) fn open_in(todo_dir: &Path) -> Result<Self, TaskLinkError> {
        let store = Store::open(todo_dir).map_err(TaskLinkError::Store)?;
        let series_store = SeriesStore::open(&todo_dir).map_err(TaskLinkError::Series)?;
        let todo_path = todo_dir.join(TODO_STORE_FILE);
        let series_path = series_store.path();
        Ok(Self::new(
            Box::new(store),
            Box::new(series_store),
            todo_path,
            series_path,
        ))
    }

    fn new(
        source: Box<dyn TaskSource>,
        series_source: Box<dyn SeriesSource>,
        todo_path: PathBuf,
        series_path: PathBuf,
    ) -> Self {
        Self {
            revision: 0,
            source,
            series_source,
            todo_path,
            series_path,
            last_attempted_todo: None,
            last_attempted_series: None,
            last_known_tasks: None,
            last_known_series: None,
            pending_tasks: None,
            pending_series: None,
            last_good_view: None,
            #[cfg(test)]
            aggregate_calls: 0,
            todo_error: None,
            series_error: None,
            transient_error: None,
            projection_error: None,
        }
    }

    /// Refresh only after the shared file fingerprint changes, then aggregate
    /// the cached tasks into the caller's current 42 visible dates.
    ///
    /// The only store query is `Query::All`; date grouping is in-memory and this
    /// method never creates, modifies, or removes shared-store files.
    pub fn refresh(&mut self, visible_days: &[Option<Date>; VISIBLE_DAY_COUNT]) -> TaskLinkView {
        let before = match self.fingerprints() {
            Ok(fingerprints) => fingerprints,
            Err(()) => {
                self.transient_error = Some(TaskLinkError::FingerprintIo);
                self.last_attempted_todo = None;
                self.last_attempted_series = None;
                return self.view(visible_days, None);
            }
        };
        let todo_changed = self.last_attempted_todo != Some(before.0);
        let series_changed = self.last_attempted_series != Some(before.1);
        if !todo_changed && !series_changed {
            return self.view(visible_days, Some(before));
        }

        if todo_changed {
            self.last_attempted_todo = Some(before.0);
        }
        if series_changed {
            self.last_attempted_series = Some(before.1);
        }

        // Read only the sidecars whose inexpensive fingerprints changed.
        // Query::All is issued once, never once per visible calendar cell.
        let tasks = todo_changed.then(|| self.source.list(Query::All));
        let series = series_changed.then(|| self.series_source.read());
        match self.fingerprints() {
            Ok(after) if after == before => {
                if let Some(result) = tasks {
                    match result {
                        Ok(tasks) => {
                            self.pending_tasks = Some(tasks);
                            self.todo_error = None;
                        }
                        Err(error) => self.todo_error = Some(error),
                    }
                }
                if let Some(result) = series {
                    match result {
                        Ok(snapshot) => {
                            self.pending_series = Some(snapshot);
                            self.series_error = None;
                        }
                        Err(error) => self.series_error = Some(error),
                    }
                }
                self.transient_error = None;
                if self.todo_error.is_none() && self.series_error.is_none() {
                    if self.pending_tasks.is_some() || self.pending_series.is_some() {
                        self.revision = self.revision.wrapping_add(1);
                    }
                    if let Some(tasks) = self.pending_tasks.take() {
                        self.last_known_tasks = Some(tasks);
                    }
                    if let Some(snapshot) = self.pending_series.take() {
                        self.last_known_series = Some(snapshot);
                    }
                    self.projection_error = None;
                }
            }
            Ok(_) => {
                self.pending_tasks = None;
                self.pending_series = None;
                self.transient_error = Some(TaskLinkError::ChangedDuringRead);
                self.last_attempted_todo = None;
                self.last_attempted_series = None;
            }
            Err(()) => {
                self.pending_tasks = None;
                self.pending_series = None;
                self.transient_error = Some(TaskLinkError::FingerprintIo);
                self.last_attempted_todo = None;
                self.last_attempted_series = None;
            }
        }

        let key = self.fingerprints().ok();
        self.view(visible_days, key)
    }

    fn fingerprints(&self) -> Result<(FileFingerprint, FileFingerprint), ()> {
        Ok((
            file_fingerprint(&self.todo_path)?,
            file_fingerprint(&self.series_path)?,
        ))
    }

    fn view(
        &mut self,
        visible_days: &[Option<Date>; VISIBLE_DAY_COUNT],
        fingerprints: Option<(FileFingerprint, FileFingerprint)>,
    ) -> TaskLinkView {
        let current_error = self.current_error();
        let cached_for_grid = self
            .last_good_view
            .as_ref()
            .filter(|cached| &cached.grid == visible_days)
            .map(|cached| cached.days);

        // Timer refreshes call this method every second. Once both source
        // fingerprints and the complete 42-day grid are unchanged, the
        // previous array is the result and no projection traversal is needed.
        if let (Some(fingerprints), Some(cached)) = (fingerprints, self.last_good_view.as_ref()) {
            if cached.fingerprints == fingerprints && cached.grid == *visible_days {
                return TaskLinkView {
                    days: Some(cached.days),
                    stale: current_error.is_some(),
                    error: current_error,
                };
            }
        }
        if fingerprints.is_none() && current_error.is_some() {
            return TaskLinkView {
                days: cached_for_grid,
                stale: true,
                error: current_error,
            };
        }

        let computed = match (&self.last_known_tasks, &self.last_known_series) {
            (Some(tasks), Some(series)) => {
                #[cfg(test)]
                {
                    self.aggregate_calls += 1;
                }
                match aggregate_visible_with_series(visible_days, tasks, series) {
                    Ok(days) => {
                        if let Some(fingerprints) = fingerprints {
                            self.last_good_view = Some(CachedView {
                                fingerprints,
                                grid: *visible_days,
                                days,
                            });
                        }
                        Some(days)
                    }
                    Err(error) => {
                        self.projection_error = Some(error);
                        None
                    }
                }
            }
            _ => None,
        };
        let error = self.current_error();
        let days = computed.or(cached_for_grid);
        TaskLinkView {
            days,
            stale: error.is_some(),
            error,
        }
    }

    fn current_error(&self) -> Option<TaskLinkError> {
        self.transient_error
            .or_else(|| match (self.todo_error, self.series_error) {
                (Some(todo), Some(series)) => Some(TaskLinkError::BothStores { todo, series }),
                (Some(error), None) => Some(TaskLinkError::Store(error)),
                (None, Some(error)) => Some(TaskLinkError::Series(error)),
                (None, None) => None,
            })
            .or_else(|| self.projection_error.map(TaskLinkError::Series))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CachedView {
    fingerprints: (FileFingerprint, FileFingerprint),
    grid: [Option<Date>; VISIBLE_DAY_COUNT],
    days: [DayCounts; VISIBLE_DAY_COUNT],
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

/// Combine active source tasks with read-only recurring projections for the
/// complete visible 42-day range, including previous/next month cells.
pub fn aggregate_visible_with_series(
    visible_days: &[Option<Date>; VISIBLE_DAY_COUNT],
    tasks: &[Task],
    snapshot: &SeriesSnapshot,
) -> Result<[DayCounts; VISIBLE_DAY_COUNT], SeriesError> {
    let mut counts = aggregate_visible(visible_days, tasks);
    let mut indices = HashMap::with_capacity(VISIBLE_DAY_COUNT);
    let mut first = None;
    let mut last = None;
    for (index, date) in visible_days.iter().copied().enumerate() {
        let Some(date) = date.filter(|date| date.is_valid()) else {
            continue;
        };
        indices.insert(date, index);
        first = Some(first.map_or(date, |value: Date| value.min(date)));
        last = Some(last.map_or(date, |value: Date| value.max(date)));
    }
    let (Some(first), Some(last)) = (first, last) else {
        return Ok(counts);
    };
    let from = to_todo_date(first).ok_or(SeriesError::InvalidDate)?;
    let through = to_todo_date(last).ok_or(SeriesError::InvalidDate)?;
    apply_skipped_anchor_exceptions(&mut counts, &indices, tasks, snapshot);
    snapshot.visit_range(tasks, from, through, |_source, date, is_anchor, state| {
        let Some(date) = from_todo_date(date) else {
            return;
        };
        let Some(&index) = indices.get(&date) else {
            return;
        };
        if is_anchor {
            // Query::All already contributes the source task once at its due
            // date. A Done exception changes that one row's bucket; Pending
            // leaves it as-is. Skip exceptions are omitted by visit_range and
            // are handled before traversal below.
            if state == ProjectionState::Done {
                counts[index].pending = counts[index].pending.saturating_sub(1);
                counts[index].completed = counts[index].completed.saturating_add(1);
            }
            return;
        }
        let counter = match state {
            ProjectionState::Pending => &mut counts[index].pending,
            ProjectionState::Done => &mut counts[index].completed,
        };
        *counter = counter.saturating_add(1);
    })?;
    Ok(counts)
}

fn apply_skipped_anchor_exceptions(
    counts: &mut [DayCounts; VISIBLE_DAY_COUNT],
    indices: &HashMap<Date, usize>,
    tasks: &[Task],
    snapshot: &SeriesSnapshot,
) {
    for rule in &snapshot.rules {
        let Some(source) = tasks.iter().find(|task| task.id == rule.source_id) else {
            continue;
        };
        if source.deleted || source.completed {
            continue;
        }
        let Some(anchor) = source.fields.due_date else {
            continue;
        };
        if rule.end.is_some_and(|end| end < anchor)
            || rule.exceptions.get(&anchor) != Some(&harbor_task_series::ExceptionState::Skip)
        {
            continue;
        }
        let Some(anchor_date) = from_todo_date(anchor) else {
            continue;
        };
        let Some(&index) = indices.get(&anchor_date) else {
            continue;
        };
        if !anchor_is_occurrence(&rule.frequency, anchor_date) {
            continue;
        }
        // Removing one source row is sufficient even though the projection
        // visitor correctly suppresses a skipped occurrence altogether.
        counts[index].pending = counts[index].pending.saturating_sub(1);
    }
}

pub(crate) fn anchor_is_occurrence(
    frequency: &harbor_task_series::Frequency,
    anchor: Date,
) -> bool {
    match frequency {
        harbor_task_series::Frequency::Weekdays => anchor.weekday_mon0() < 5,
        harbor_task_series::Frequency::Daily { .. }
        | harbor_task_series::Frequency::Weekly { .. }
        | harbor_task_series::Frequency::Monthly => true,
    }
}

fn to_todo_date(date: Date) -> Option<TodoDate> {
    TodoDate::new(date.year.try_into().ok()?, date.month, date.day).ok()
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

pub(crate) fn open_all() -> io::Result<Child> {
    Command::new(std::env::current_exe()?).arg("--todo").spawn()
}

/// Launch the current executable with `--recurring-date YYYY-MM-DD`, without
/// a shell. The calendar keeps this separate from the ordinary task view so
/// the receiving process can select the recurring-task route explicitly.
pub fn open_recurring_day(date: Date) -> io::Result<Child> {
    let executable = std::env::current_exe()?;
    recurring_command(executable, date)?.spawn()
}

fn todo_command(executable: PathBuf, date: Date) -> io::Result<Command> {
    let iso_date = format_date(date)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid Gregorian date"))?;
    let mut command = Command::new(executable);
    command.arg("--todo-date").arg(iso_date);
    Ok(command)
}

fn recurring_command(executable: PathBuf, date: Date) -> io::Result<Command> {
    let iso_date = format_date(date)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid Gregorian date"))?;
    let mut command = Command::new(executable);
    command.arg("--recurring-date").arg(iso_date);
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
    use std::collections::BTreeMap;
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

    struct FakeSeriesSource {
        result: RefCell<Result<SeriesSnapshot, SeriesError>>,
        calls: Cell<usize>,
    }

    impl FakeSeriesSource {
        fn new(result: Result<SeriesSnapshot, SeriesError>) -> Self {
            Self {
                result: RefCell::new(result),
                calls: Cell::new(0),
            }
        }

        fn set_result(&self, result: Result<SeriesSnapshot, SeriesError>) {
            *self.result.borrow_mut() = result;
        }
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

    impl SeriesSource for FakeSeriesSource {
        fn read(&self) -> Result<SeriesSnapshot, SeriesError> {
            self.calls.set(self.calls.get() + 1);
            self.result.borrow().clone()
        }
    }

    impl SeriesSource for Rc<FakeSeriesSource> {
        fn read(&self) -> Result<SeriesSnapshot, SeriesError> {
            self.as_ref().read()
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
        let series_path = temp.0.join("task-series-v1.json");
        fs::write(&series_path, b"fixture series snapshot A").unwrap();
        let source = Rc::new(FakeSource::new(Ok(vec![task(
            "first",
            Some(date),
            false,
            false,
        )])));
        let series = Rc::new(FakeSeriesSource::new(Ok(SeriesSnapshot::default())));
        let mut link = TaskLink::new(
            Box::new(source.clone()),
            Box::new(series.clone()),
            path.clone(),
            series_path.clone(),
        );
        let original_bytes = fs::read(&path).unwrap();
        let original_fingerprint = file_fingerprint(&path).unwrap();

        let first = link.refresh(&visible);
        assert!(!first.stale);
        assert_eq!(link.aggregate_calls, 1);
        assert_eq!(source.calls.get(), 1);
        assert_eq!(series.calls.get(), 1);
        assert_eq!(source.last_query.get(), Some(Query::All));
        assert_eq!(fs::read(&path).unwrap(), original_bytes);
        assert_eq!(file_fingerprint(&path).unwrap(), original_fingerprint);

        let second = link.refresh(&visible);
        assert!(!second.stale);
        assert_eq!(second.days, first.days);
        assert_eq!(
            source.calls.get(),
            1,
            "unchanged fingerprint must not reload"
        );
        assert_eq!(series.calls.get(), 1, "unchanged series must not reload");
        assert_eq!(
            link.aggregate_calls, 1,
            "unchanged timer tick reuses the array"
        );
        assert_eq!(file_fingerprint(&path).unwrap(), original_fingerprint);

        let next_month = Date::new(2027, 1, 1).unwrap().grid();
        let moved_month = link.refresh(&next_month);
        assert!(!moved_month.stale);
        assert_eq!(
            link.aggregate_calls, 2,
            "a changed 42-day grid recalculates"
        );
        assert_eq!(source.calls.get(), 1);
        assert_eq!(series.calls.get(), 1);
        assert!(!link.refresh(&visible).stale);
        assert_eq!(link.aggregate_calls, 3, "switching grids recalculates once");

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
        assert_eq!(series.calls.get(), 1, "unchanged series must not reload");
        assert_eq!(
            link.aggregate_calls, 4,
            "todo fingerprint invalidates counts"
        );
        assert_eq!(source.last_query.get(), Some(Query::All));
        let changed_counts = changed.days.unwrap()[date_index(&changed.days.unwrap(), date)];
        assert_eq!((changed_counts.pending, changed_counts.completed), (0, 1));
        assert_eq!(fs::read(&path).unwrap(), b"fixture snapshot B is longer");
        assert_eq!(file_fingerprint(&path).unwrap(), changed_fingerprint);

        replace_fixture(&series_path, b"fixture series snapshot B, longer bytes");
        series.set_result(Ok(SeriesSnapshot::default()));
        let series_changed = link.refresh(&visible);
        assert!(!series_changed.stale);
        assert_eq!(source.calls.get(), 2, "unchanged todo store is not reread");
        assert_eq!(
            series.calls.get(),
            2,
            "series fingerprint triggers one read"
        );
        assert_eq!(
            link.aggregate_calls, 5,
            "series fingerprint invalidates counts"
        );
    }

    #[test]
    fn corrupt_and_future_errors_keep_last_known_counts_and_mark_stale() {
        let date = Date::new(2026, 12, 11).unwrap();
        let visible = date.grid();
        let temp = TempDir::new();
        let path = temp.0.join(TODO_STORE_FILE);
        fs::write(&path, b"valid snapshot").unwrap();
        let series_path = temp.0.join("task-series-v1.json");
        fs::write(&series_path, b"valid series snapshot").unwrap();
        let source = Rc::new(FakeSource::new(Ok(vec![task(
            "known",
            Some(date),
            false,
            false,
        )])));
        let series = Rc::new(FakeSeriesSource::new(Ok(SeriesSnapshot::default())));
        let mut link = TaskLink::new(
            Box::new(source.clone()),
            Box::new(series.clone()),
            path.clone(),
            series_path.clone(),
        );
        let initial = link.refresh(&visible);
        assert_eq!(
            initial.days.unwrap()[date_index(&initial.days.unwrap(), date)].pending,
            1
        );

        let future_series_bytes = br#"{"version":2,"next_revision":1,"rules":{}}"#;
        replace_fixture(&series_path, future_series_bytes);
        series.set_result(Err(SeriesError::UnsupportedVersion));
        let series_future = link.refresh(&visible);
        assert!(series_future.stale);
        assert_eq!(
            series_future.error,
            Some(TaskLinkError::Series(SeriesError::UnsupportedVersion))
        );
        assert!(series_future
            .error_message()
            .unwrap()
            .contains("重复待办数据版本暂不支持"));
        assert_eq!(
            series_future.days.unwrap()[date_index(&series_future.days.unwrap(), date)].pending,
            1,
            "a future sidecar retains the last successful counts"
        );
        assert_eq!(fs::read(&series_path).unwrap(), future_series_bytes);

        replace_fixture(&series_path, b"valid recovered series snapshot");
        series.set_result(Ok(SeriesSnapshot::default()));
        let series_recovered = link.refresh(&visible);
        assert!(!series_recovered.stale);
        assert_eq!(series_recovered.error, None);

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
        let series_path = temp.0.join("task-series-v1.json");
        fs::write(&series_path, b"valid series snapshot").unwrap();
        let source = Rc::new(FakeSource::new(Err(TodoError::UnsupportedVersion)));
        let series = Rc::new(FakeSeriesSource::new(Ok(SeriesSnapshot::default())));
        let mut link = TaskLink::new(
            Box::new(source.clone()),
            Box::new(series),
            path,
            series_path,
        );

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
    fn recurring_counts_borrow_sources_skip_anchor_apply_exceptions_and_cross_month() {
        let anchor = Date::new(2024, 2, 1).unwrap();
        let visible = anchor.grid();
        let source = task("series-source", Some(anchor), false, false);
        let skip_date = TodoDate::new(2024, 2, 2).unwrap();
        let done_date = TodoDate::new(2024, 2, 3).unwrap();
        let snapshot = SeriesSnapshot {
            rules: vec![harbor_task_series::SeriesRule {
                source_id: source.id.clone(),
                start: TodoDate::new(2024, 2, 1).unwrap(),
                end: None,
                frequency: harbor_task_series::Frequency::Daily { interval_days: 1 },
                exceptions: BTreeMap::from([
                    (skip_date, harbor_task_series::ExceptionState::Skip),
                    (done_date, harbor_task_series::ExceptionState::Done),
                ]),
                revision: 1,
            }],
        };

        let counts = aggregate_visible_with_series(&visible, &[source.clone()], &snapshot).unwrap();
        let anchor_counts = counts[date_index(&counts, anchor)];
        assert_eq!((anchor_counts.pending, anchor_counts.completed), (1, 0));
        let skipped = counts[date_index(&counts, Date::new(2024, 2, 2).unwrap())];
        assert_eq!((skipped.pending, skipped.completed), (0, 0));
        let done = counts[date_index(&counts, Date::new(2024, 2, 3).unwrap())];
        assert_eq!((done.pending, done.completed), (0, 1));
        let projected = counts[date_index(&counts, Date::new(2024, 2, 4).unwrap())];
        assert_eq!((projected.pending, projected.completed), (1, 0));
        let next_month_cell = counts[date_index(&counts, Date::new(2024, 3, 1).unwrap())];
        assert_eq!((next_month_cell.pending, next_month_cell.completed), (1, 0));

        for inactive in [
            task("series-source", Some(anchor), true, false),
            task("series-source", Some(anchor), false, true),
        ] {
            let inactive_counts =
                aggregate_visible_with_series(&visible, &[inactive], &snapshot).unwrap();
            let future = inactive_counts[date_index(&inactive_counts, projected.date.unwrap())];
            assert_eq!((future.pending, future.completed), (0, 0));
        }
    }

    #[test]
    fn leap_day_monthly_done_then_daily_skip_refreshes_hot_series_snapshot_once() {
        use harbor_task_series::{ExceptionState, Frequency, SeriesRule};

        let leap_day = Date::new(2024, 2, 29).unwrap();
        let visible = leap_day.grid();
        let monthly = task(
            "monthly",
            Some(Date::new(2024, 1, 31).unwrap()),
            false,
            false,
        );
        let weekly = task(
            "weekly",
            Some(Date::new(2024, 1, 31).unwrap()),
            false,
            false,
        );
        let daily = task("daily", Some(Date::new(2024, 2, 28).unwrap()), false, false);
        let workdays = task(
            "workdays",
            Some(Date::new(2024, 2, 23).unwrap()),
            false,
            false,
        );
        let ordinary = task("ordinary", Some(leap_day), false, false);
        let tasks = vec![
            monthly.clone(),
            weekly.clone(),
            daily.clone(),
            workdays.clone(),
            ordinary,
        ];

        let end = TodoDate::new(2024, 3, 31).unwrap();
        let rule = |source: &Task,
                    frequency: Frequency,
                    exceptions: BTreeMap<TodoDate, ExceptionState>| SeriesRule {
            source_id: source.id.clone(),
            start: source.fields.due_date.unwrap(),
            end: Some(end),
            frequency,
            exceptions,
            revision: 1,
        };
        let date = TodoDate::new(2024, 2, 29).unwrap();
        let snapshot = |monthly_state: Option<ExceptionState>,
                        daily_state: Option<ExceptionState>,
                        workdays_state: Option<ExceptionState>| {
            let mut rules = vec![
                rule(&monthly, Frequency::Monthly, BTreeMap::new()),
                rule(
                    &weekly,
                    Frequency::Weekly { interval_weeks: 2 },
                    BTreeMap::new(),
                ),
                rule(
                    &daily,
                    Frequency::Daily { interval_days: 1 },
                    BTreeMap::new(),
                ),
                rule(&workdays, Frequency::Weekdays, BTreeMap::new()),
            ];
            for (index, state) in [monthly_state, None, daily_state, workdays_state]
                .into_iter()
                .enumerate()
            {
                if let Some(state) = state {
                    rules[index].exceptions.insert(date, state);
                }
            }
            SeriesSnapshot { rules }
        };

        let temp = TempDir::new();
        let todo_path = temp.0.join(TODO_STORE_FILE);
        let series_path = temp.0.join("task-series-v1.json");
        fs::write(&todo_path, b"stable todo fixture").unwrap();
        fs::write(&series_path, b"series state 0").unwrap();
        let todo_source = Rc::new(FakeSource::new(Ok(tasks)));
        let series_source = Rc::new(FakeSeriesSource::new(Ok(snapshot(None, None, None))));
        let mut link = TaskLink::new(
            Box::new(todo_source.clone()),
            Box::new(series_source.clone()),
            todo_path,
            series_path.clone(),
        );

        let day = |view: TaskLinkView| view.counts_for(leap_day).unwrap();
        let initial = link.refresh(&visible);
        assert_eq!((day(initial).pending, day(initial).completed), (4, 0));
        assert_eq!(series_source.calls.get(), 1);
        assert_eq!(link.aggregate_calls, 1);

        // Marking the monthly projection Done leaves the two other recurrences
        // plus the ordinary task pending, with one completed occurrence.
        replace_fixture(&series_path, b"series state 1 monthly done");
        series_source.set_result(Ok(snapshot(Some(ExceptionState::Done), None, None)));
        let monthly_done = link.refresh(&visible);
        assert_eq!(
            (day(monthly_done).pending, day(monthly_done).completed),
            (3, 1)
        );
        assert_eq!(series_source.calls.get(), 2);
        assert_eq!(link.aggregate_calls, 2);

        // One DAILY Skip removes exactly that one pending projection.
        replace_fixture(&series_path, b"series state 2 monthly done daily skip");
        series_source.set_result(Ok(snapshot(
            Some(ExceptionState::Done),
            Some(ExceptionState::Skip),
            None,
        )));
        let daily_skipped = link.refresh(&visible);
        assert_eq!(
            (day(daily_skipped).pending, day(daily_skipped).completed),
            (2, 1)
        );
        assert_eq!(series_source.calls.get(), 3);
        assert_eq!(link.aggregate_calls, 3);
        assert_eq!(
            todo_source.calls.get(),
            1,
            "series edits do not reread todo data"
        );

        // The observed UI result is correct when the recorded sidecar contains
        // both DAILY and WORKDAYS Skip exceptions: only the ordinary item is
        // pending while MONTHLY remains completed.
        replace_fixture(&series_path, b"series state 3 also workdays skip");
        series_source.set_result(Ok(snapshot(
            Some(ExceptionState::Done),
            Some(ExceptionState::Skip),
            Some(ExceptionState::Skip),
        )));
        let both_skipped = link.refresh(&visible);
        assert_eq!(
            (day(both_skipped).pending, day(both_skipped).completed),
            (1, 1)
        );
        assert_eq!(series_source.calls.get(), 4);
        assert_eq!(link.aggregate_calls, 4);

        // Removing only the accidental second Skip restores the expected 2/1.
        replace_fixture(&series_path, b"series state 4 workdays skip removed");
        series_source.set_result(Ok(snapshot(
            Some(ExceptionState::Done),
            Some(ExceptionState::Skip),
            None,
        )));
        let workdays_restored = link.refresh(&visible);
        assert_eq!(
            (
                day(workdays_restored).pending,
                day(workdays_restored).completed
            ),
            (2, 1)
        );
        assert_eq!(series_source.calls.get(), 5);
        assert_eq!(link.aggregate_calls, 5);
    }

    #[test]
    fn anchor_exceptions_update_one_source_row_without_affecting_ordinary_or_inapplicable_rows() {
        use harbor_task_series::{ExceptionState, Frequency, SeriesRule};

        let anchor = Date::new(2024, 2, 29).unwrap();
        let anchor_todo = TodoDate::new(2024, 2, 29).unwrap();
        let source = task("anchor-source", Some(anchor), false, false);
        let ordinary = task("ordinary-same-day", Some(anchor), false, false);
        let rule = |source: &Task,
                    frequency: Frequency,
                    start: TodoDate,
                    end: Option<TodoDate>,
                    exception_date: TodoDate,
                    exception: ExceptionState| SeriesRule {
            source_id: source.id.clone(),
            start,
            end,
            frequency,
            exceptions: BTreeMap::from([(exception_date, exception)]),
            revision: 1,
        };
        let grid = anchor.grid();
        let count = |tasks: &[Task], snapshot: &SeriesSnapshot| {
            let counts = aggregate_visible_with_series(&grid, tasks, snapshot).unwrap();
            counts[date_index(&counts, anchor)]
        };

        let no_exception = SeriesSnapshot {
            rules: vec![rule(
                &source,
                Frequency::Daily { interval_days: 1 },
                anchor_todo,
                Some(TodoDate::new(2024, 3, 31).unwrap()),
                anchor_todo,
                ExceptionState::Done,
            )],
        };
        // The Done rule state converts the active source anchor from pending
        // to completed, while a same-day ordinary task remains pending.
        assert_eq!(
            count(&[source.clone(), ordinary.clone()], &no_exception),
            DayCounts {
                date: Some(anchor),
                pending: 1,
                completed: 1,
            }
        );

        let skipped = SeriesSnapshot {
            rules: vec![rule(
                &source,
                Frequency::Daily { interval_days: 1 },
                anchor_todo,
                Some(TodoDate::new(2024, 3, 31).unwrap()),
                anchor_todo,
                ExceptionState::Skip,
            )],
        };
        assert_eq!(
            count(&[source.clone(), ordinary.clone()], &skipped).pending,
            1
        );
        assert_eq!(
            count(&[source.clone(), ordinary.clone()], &skipped).completed,
            0
        );
        assert_eq!(
            count(
                &[source.clone(), ordinary.clone()],
                &SeriesSnapshot::default()
            )
            .pending,
            2,
            "Undo removes the exception and restores the source anchor to pending"
        );

        let deleted = task("anchor-source", Some(anchor), false, true);
        assert_eq!(count(&[deleted, ordinary.clone()], &skipped).pending, 1);
        let completed = task("anchor-source", Some(anchor), true, false);
        let completed_counts = count(&[completed, ordinary.clone()], &skipped);
        assert_eq!(
            (completed_counts.pending, completed_counts.completed),
            (1, 1)
        );

        let weekend = Date::new(2024, 3, 2).unwrap();
        assert_eq!(weekend.weekday_mon0(), 5);
        let weekend_source = task("weekend-workday", Some(weekend), false, false);
        let weekend_todo = TodoDate::new(2024, 3, 2).unwrap();
        let weekend_grid = weekend.grid();
        // Anchor lies in the next-month cells of this visible February grid.
        assert!(weekend_grid.contains(&Some(weekend)));
        let weekend_rule = SeriesSnapshot {
            rules: vec![rule(
                &weekend_source,
                Frequency::Weekdays,
                weekend_todo,
                Some(TodoDate::new(2024, 3, 31).unwrap()),
                weekend_todo,
                ExceptionState::Skip,
            )],
        };
        let weekend_counts =
            aggregate_visible_with_series(&weekend_grid, &[weekend_source.clone()], &weekend_rule)
                .unwrap();
        assert_eq!(
            weekend_counts[date_index(&weekend_counts, weekend)].pending,
            1
        );

        let ended_source = task("ended-series", Some(weekend), false, false);
        let ended_rule = SeriesSnapshot {
            rules: vec![rule(
                &ended_source,
                Frequency::Daily { interval_days: 1 },
                TodoDate::new(2024, 1, 31).unwrap(),
                Some(TodoDate::new(2024, 3, 1).unwrap()),
                TodoDate::new(2024, 3, 1).unwrap(),
                ExceptionState::Skip,
            )],
        };
        let ended_counts =
            aggregate_visible_with_series(&weekend_grid, &[ended_source], &ended_rule).unwrap();
        assert_eq!(ended_counts[date_index(&ended_counts, weekend)].pending, 1);
    }

    #[test]
    fn hot_snapshot_refresh_applies_anchor_done_skip_and_undo_to_one_source_count() {
        use harbor_task_series::{ExceptionState, Frequency, SeriesRule};

        let anchor = Date::new(2024, 2, 29).unwrap();
        let visible = anchor.grid();
        let anchor_task = task("hot-anchor", Some(anchor), false, false);
        let ordinary = task("ordinary", Some(anchor), false, false);
        let anchor_date = TodoDate::new(2024, 2, 29).unwrap();
        let rule = |state: Option<ExceptionState>| SeriesRule {
            source_id: anchor_task.id.clone(),
            start: anchor_date,
            end: Some(TodoDate::new(2024, 3, 31).unwrap()),
            frequency: Frequency::Daily { interval_days: 1 },
            exceptions: state
                .map(|state| BTreeMap::from([(anchor_date, state)]))
                .unwrap_or_default(),
            revision: 1,
        };
        let snapshot = |state| SeriesSnapshot {
            rules: vec![rule(state)],
        };

        let temp = TempDir::new();
        let todo_path = temp.0.join(TODO_STORE_FILE);
        let series_path = temp.0.join("task-series-v1.json");
        fs::write(&todo_path, b"stable todo anchor fixture").unwrap();
        fs::write(&series_path, b"anchor exception state 0").unwrap();
        let tasks = Rc::new(FakeSource::new(Ok(vec![anchor_task.clone(), ordinary])));
        let series = Rc::new(FakeSeriesSource::new(Ok(snapshot(None))));
        let mut link = TaskLink::new(
            Box::new(tasks),
            Box::new(series.clone()),
            todo_path,
            series_path.clone(),
        );
        let counts = |view: TaskLinkView| view.counts_for(anchor).unwrap();

        let initial = counts(link.refresh(&visible));
        assert_eq!((initial.pending, initial.completed), (2, 0));

        replace_fixture(&series_path, b"anchor exception state 1 done");
        series.set_result(Ok(snapshot(Some(ExceptionState::Done))));
        let done = counts(link.refresh(&visible));
        assert_eq!((done.pending, done.completed), (1, 1));

        replace_fixture(&series_path, b"anchor exception state 2 skip");
        series.set_result(Ok(snapshot(Some(ExceptionState::Skip))));
        let skipped = counts(link.refresh(&visible));
        assert_eq!((skipped.pending, skipped.completed), (1, 0));

        replace_fixture(&series_path, b"anchor exception state 3 undo");
        series.set_result(Ok(snapshot(None)));
        let undone = counts(link.refresh(&visible));
        assert_eq!((undone.pending, undone.completed), (2, 0));
        assert_eq!(series.calls.get(), 4);
        assert_eq!(link.aggregate_calls, 4);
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
        let recurring = recurring_command(
            PathBuf::from(r"C:\Program Files\HarborDesk\HarborDock.exe"),
            Date::new(2026, 12, 11).unwrap(),
        )
        .unwrap();
        let args: Vec<_> = recurring
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, ["--recurring-date", "2026-12-11"]);
        assert_eq!(
            recurring.get_program(),
            r"C:\Program Files\HarborDesk\HarborDock.exe"
        );
    }
}
