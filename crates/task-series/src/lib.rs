//! Process-safe sidecar rules for recurring views of Todo v1 tasks.
//!
//! Rules live in `task-series-v1.json`; projections are calculated in memory
//! and never modify either the sidecar during reads or the source Todo v1 file.

use harbor_task_recurrence::{
    CivilDate as RecurrenceDate, Frequency as RecurrenceFrequency,
    MonthlyDay as RecurrenceMonthlyDay, Recurrence as PureRecurrence, RecurrenceError,
};
use harbor_todo_core::{CivilDate, Error as TodoError, Query, Store, Task};
use serde::{Deserialize, Serialize};
pub mod reminders;
use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const STORE_VERSION: u64 = 1;
const FILE_NAME: &str = "task-series-v1.json";
const LOCK_NAME: &str = "task-series-v1.json.lock";
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RULES: usize = 10_000;
const MAX_EXCEPTIONS: usize = 10_000;
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(10);
const MAX_RANGE_DAYS: u32 = 3_660;

/// A validated recurrence frequency. Weekly uses the source task's starting
/// weekday; Monthly uses the source task's starting day with month-end clamp.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Frequency {
    Daily { interval_days: u16 },
    Weekdays,
    Weekly { interval_weeks: u16 },
    Monthly,
}

/// A non-mutating exception action for one projected date.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExceptionState {
    Done,
    Skip,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SeriesRule {
    pub source_id: String,
    pub start: CivilDate,
    pub end: Option<CivilDate>,
    pub frequency: Frequency,
    pub exceptions: BTreeMap<CivilDate, ExceptionState>,
    pub revision: u64,
}

impl SeriesRule {
    fn to_pure_with_start(&self, start: CivilDate) -> Result<PureRecurrence, Error> {
        let frequency = match &self.frequency {
            Frequency::Daily { interval_days } => RecurrenceFrequency::Daily {
                interval_days: *interval_days,
            },
            Frequency::Weekdays => RecurrenceFrequency::Weekdays,
            Frequency::Weekly { interval_weeks } => RecurrenceFrequency::Weekly {
                interval_weeks: *interval_weeks,
                weekdays: vec![to_recurrence_date(start)?.weekday()],
            },
            Frequency::Monthly => RecurrenceFrequency::Monthly {
                interval_months: 1,
                day: RecurrenceMonthlyDay::DayOfMonth(start.day()),
            },
        };
        PureRecurrence::new(
            self.source_id.clone(),
            to_recurrence_date(start)?,
            self.end.map(to_recurrence_date).transpose()?,
            frequency,
            [],
        )
        .map_err(map_recurrence_error)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SeriesSnapshot {
    pub rules: Vec<SeriesRule>,
}

impl SeriesSnapshot {
    /// Project a previously read snapshot without reading or writing either
    /// store. The source task's current `due_date` is the in-memory anchor;
    /// `SeriesRule::start` remains historical metadata only.
    pub fn project_date(
        &self,
        source_tasks: &[Task],
        date: CivilDate,
    ) -> Result<Vec<ProjectedTask>, Error> {
        self.project_range(source_tasks, date, date)
    }

    /// Project one calendar month from this already-read snapshot.
    pub fn project_month(
        &self,
        source_tasks: &[Task],
        year: u16,
        month: u8,
    ) -> Result<Vec<ProjectedTask>, Error> {
        let first = CivilDate::new(year, month, 1).map_err(|_| Error::InvalidDate)?;
        let last = CivilDate::new(year, month, days_in_month(year, month))
            .map_err(|_| Error::InvalidDate)?;
        self.project_range(source_tasks, first, last)
    }

    /// Project an inclusive date range from one stable snapshot. Calendar can
    /// use this to render a month without re-reading the sidecar per cell.
    pub fn project_range(
        &self,
        source_tasks: &[Task],
        from: CivilDate,
        through: CivilDate,
    ) -> Result<Vec<ProjectedTask>, Error> {
        let mut result: Vec<ProjectedTask> = Vec::new();
        self.visit_range(
            source_tasks,
            from,
            through,
            |source, date, is_anchor, state| {
                result.push(ProjectedTask {
                    source: source.clone(),
                    date,
                    occurrence_id: format!("{}/{}", source.id, date),
                    is_anchor,
                    state,
                });
            },
        )?;
        result.sort_by(|left, right| {
            left.date
                .cmp(&right.date)
                .then_with(|| left.occurrence_id.cmp(&right.occurrence_id))
        });
        Ok(result)
    }

    /// Visit matching occurrences while borrowing their source task. This
    /// avoids cloning task notes for consumers such as calendar aggregation.
    pub fn visit_range(
        &self,
        source_tasks: &[Task],
        from: CivilDate,
        through: CivilDate,
        mut visit: impl FnMut(&Task, CivilDate, bool, ProjectionState),
    ) -> Result<(), Error> {
        if through < from {
            return Err(Error::ReversedRange);
        }
        if ordinal(through) - ordinal(from) + 1 > i64::from(MAX_RANGE_DAYS) {
            return Err(Error::RangeTooLarge);
        }
        let by_id: BTreeMap<&str, &Task> = source_tasks
            .iter()
            .map(|task| (task.id.as_str(), task))
            .collect();
        for rule in &self.rules {
            let Some(source) = by_id.get(rule.source_id.as_str()).copied() else {
                continue;
            };
            if source.deleted || source.completed {
                continue;
            }
            let Some(current_start) = source.fields.due_date else {
                continue;
            };
            if rule.end.is_some_and(|end| end < current_start) {
                continue;
            }
            let pure = rule.to_pure_with_start(current_start)?;
            let occurrences = pure
                .occurrences_between(to_recurrence_date(from)?, to_recurrence_date(through)?)
                .map_err(map_recurrence_error)?;
            for occurrence in occurrences {
                let occurrence_date = from_recurrence_date(occurrence.date())?;
                let exception = rule.exceptions.get(&occurrence_date).copied();
                if exception == Some(ExceptionState::Skip) {
                    continue;
                }
                visit(
                    source,
                    occurrence_date,
                    occurrence_date == current_start,
                    if exception == Some(ExceptionState::Done) {
                        ProjectionState::Done
                    } else {
                        ProjectionState::Pending
                    },
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectionState {
    Pending,
    Done,
}

/// One source task projected onto one date. The UUID/date key is stable across
/// query ranges, ordering, source text edits, and exception edits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectedTask {
    pub source: Task,
    pub date: CivilDate,
    pub occurrence_id: String,
    pub is_anchor: bool,
    pub state: ProjectionState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidInput,
    SourceInactive,
    SourceMissing,
    RevisionConflict { expected: u64, actual: u64 },
    NotFound,
    UnsupportedVersion,
    CorruptStore,
    LimitExceeded,
    LockTimeout,
    Io,
    InvalidRule,
    InvalidDate,
    ReversedRange,
    RangeTooLarge,
    Todo(TodoError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput => f.write_str("invalid task-series input"),
            Self::SourceInactive => f.write_str("source todo is completed or deleted"),
            Self::SourceMissing => f.write_str("source todo is missing"),
            Self::RevisionConflict { expected, actual } => {
                write!(
                    f,
                    "task-series revision conflict (expected {expected}, actual {actual})"
                )
            }
            Self::NotFound => f.write_str("task-series rule not found"),
            Self::UnsupportedVersion => f.write_str("unsupported task-series version"),
            Self::CorruptStore => f.write_str("task-series store is invalid or corrupt"),
            Self::LimitExceeded => f.write_str("task-series limit exceeded"),
            Self::LockTimeout => f.write_str("task-series store is busy"),
            Self::Io => f.write_str("task-series store I/O failed"),
            Self::InvalidRule => f.write_str("invalid task-series rule"),
            Self::InvalidDate => f.write_str("invalid Gregorian date"),
            Self::ReversedRange => f.write_str("projection range is reversed"),
            Self::RangeTooLarge => f.write_str("projection range exceeds the day limit"),
            Self::Todo(error) => write!(f, "todo source read failed: {error}"),
        }
    }
}

impl std::error::Error for Error {}

/// Store for `<Todo data directory>/task-series-v1.json`.
#[derive(Clone, Debug)]
pub struct SeriesStore {
    directory: PathBuf,
}

impl SeriesStore {
    /// Open a handle without creating directories, files, or locks.
    pub fn open(todo_data_dir: impl AsRef<Path>) -> Result<Self, Error> {
        let directory = todo_data_dir.as_ref();
        if directory.as_os_str().is_empty() || !directory.is_absolute() {
            return Err(Error::InvalidInput);
        }
        Ok(Self {
            directory: directory.to_path_buf(),
        })
    }

    pub fn path(&self) -> PathBuf {
        self.directory.join(FILE_NAME)
    }

    fn lock_path(&self) -> PathBuf {
        self.directory.join(LOCK_NAME)
    }

    /// Read the sidecar without creating any path or lock.
    pub fn read(&self) -> Result<SeriesSnapshot, Error> {
        read_document(&self.path()).map(Document::into_snapshot)
    }

    pub fn set_rule(
        &self,
        source: &Task,
        frequency: Frequency,
        end: Option<CivilDate>,
        expected_revision: Option<u64>,
    ) -> Result<SeriesRule, Error> {
        let start = active_source_start(source)?;
        validate_bounds(start, end)?;
        validate_frequency(&frequency)?;
        self.mutate(|document| {
            let existing = document.rules.get(&source.id).cloned();
            let actual = existing.as_ref().map_or(0, |rule| rule.revision);
            match expected_revision {
                None if existing.is_some() => {
                    return Err(Error::RevisionConflict {
                        expected: 0,
                        actual,
                    });
                }
                None => {}
                Some(expected) if expected != actual => {
                    return Err(Error::RevisionConflict { expected, actual });
                }
                Some(_) if existing.is_none() => return Err(Error::NotFound),
                Some(_) => {}
            }
            let exceptions = existing
                .as_ref()
                .map_or_else(BTreeMap::new, |rule| rule.exceptions.clone());
            let rule = RuleRecord {
                source_id: source.id.clone(),
                start,
                end,
                frequency: StoredFrequency::from_public(&frequency),
                exceptions,
                revision: existing.as_ref().map_or(0, |rule| rule.revision),
            };
            if existing.as_ref().is_some_and(|old| old == &rule) {
                return Ok(Mutation {
                    value: rule.into_public(),
                    changed: false,
                });
            }
            let revision = document.allocate_revision()?;
            let mut rule = rule;
            rule.revision = revision;
            document.rules.insert(source.id.clone(), rule.clone());
            Ok(Mutation {
                value: rule.into_public(),
                changed: true,
            })
        })
    }

    pub fn remove_rule(&self, source: &Task, expected_revision: u64) -> Result<(), Error> {
        if !valid_uuid(&source.id) {
            return Err(Error::InvalidInput);
        }
        self.mutate(|document| {
            let actual = document
                .rules
                .get(&source.id)
                .map(|rule| rule.revision)
                .ok_or(Error::NotFound)?;
            if actual != expected_revision {
                return Err(Error::RevisionConflict {
                    expected: expected_revision,
                    actual,
                });
            }
            document.rules.remove(&source.id);
            Ok(Mutation {
                value: (),
                changed: true,
            })
        })
    }

    pub fn set_exception(
        &self,
        source: &Task,
        date: CivilDate,
        state: ExceptionState,
        expected_revision: u64,
    ) -> Result<SeriesRule, Error> {
        self.change_exception(source, date, Some(state), expected_revision)
    }

    pub fn clear_exception(
        &self,
        source: &Task,
        date: CivilDate,
        expected_revision: u64,
    ) -> Result<SeriesRule, Error> {
        self.change_exception(source, date, None, expected_revision)
    }

    fn change_exception(
        &self,
        source: &Task,
        date: CivilDate,
        state: Option<ExceptionState>,
        expected_revision: u64,
    ) -> Result<SeriesRule, Error> {
        fs::create_dir_all(&self.directory).map_err(|_| Error::Io)?;
        let lock = SeriesLock::acquire(&self.lock_path())?;
        self.change_exception_locked(&lock, source, date, state, expected_revision)
    }

    fn change_exception_locked(
        &self,
        lock: &SeriesLock,
        source: &Task,
        date: CivilDate,
        state: Option<ExceptionState>,
        expected_revision: u64,
    ) -> Result<SeriesRule, Error> {
        if !valid_uuid(&source.id) {
            return Err(Error::InvalidInput);
        }
        self.mutate_locked(lock, |document| {
            let unchanged = {
                let rule = document.rules.get_mut(&source.id).ok_or(Error::NotFound)?;
                if rule.revision != expected_revision {
                    return Err(Error::RevisionConflict {
                        expected: expected_revision,
                        actual: rule.revision,
                    });
                }
                if let Some(state) = state {
                    // Projection is re-anchored to the source task's current
                    // due date. Validate an exception against that exact
                    // recurrence, not the historical start retained by the
                    // sidecar. Clearing intentionally skips this check so an
                    // exception made stale by a source edit remains removable.
                    let current_start = active_source_start(source)?;
                    let recurrence = rule
                        .clone()
                        .into_public()
                        .to_pure_with_start(current_start)?;
                    let target = to_recurrence_date(date)?;
                    if recurrence
                        .occurrences_between(target, target)
                        .map_err(map_recurrence_error)?
                        .is_empty()
                    {
                        return Err(Error::InvalidRule);
                    }
                    if rule.exceptions.len() >= MAX_EXCEPTIONS
                        && !rule.exceptions.contains_key(&date)
                    {
                        return Err(Error::LimitExceeded);
                    }
                    if rule.exceptions.get(&date).copied() == Some(state) {
                        Some(rule.clone().into_public())
                    } else {
                        rule.exceptions.insert(date, state);
                        None
                    }
                } else if rule.exceptions.remove(&date).is_none() {
                    Some(rule.clone().into_public())
                } else {
                    None
                }
            };
            if let Some(rule) = unchanged {
                return Ok(Mutation {
                    value: rule,
                    changed: false,
                });
            }
            let revision = document.allocate_revision()?;
            let rule = document.rules.get_mut(&source.id).ok_or(Error::NotFound)?;
            rule.revision = revision;
            Ok(Mutation {
                value: rule.clone().into_public(),
                changed: true,
            })
        })
    }

    fn mutate<T>(
        &self,
        operation: impl FnOnce(&mut Document) -> Result<Mutation<T>, Error>,
    ) -> Result<T, Error> {
        fs::create_dir_all(&self.directory).map_err(|_| Error::Io)?;
        let lock = SeriesLock::acquire(&self.lock_path())?;
        self.mutate_locked(&lock, operation)
    }

    fn mutate_locked<T>(
        &self,
        _lock: &SeriesLock,
        operation: impl FnOnce(&mut Document) -> Result<Mutation<T>, Error>,
    ) -> Result<T, Error> {
        let mut document = read_document(&self.path())?;
        document.prepare_allocator()?;
        let mutation = operation(&mut document)?;
        if !mutation.changed {
            return Ok(mutation.value);
        }
        document.validate()?;
        write_document(&self.directory, &self.path(), &document)?;
        Ok(mutation.value)
    }

    pub fn project_date(
        &self,
        source_tasks: &[Task],
        date: CivilDate,
    ) -> Result<Vec<ProjectedTask>, Error> {
        self.read()?.project_date(source_tasks, date)
    }

    pub fn project_month(
        &self,
        source_tasks: &[Task],
        year: u16,
        month: u8,
    ) -> Result<Vec<ProjectedTask>, Error> {
        self.read()?.project_month(source_tasks, year, month)
    }

    pub fn project_date_from_store(
        &self,
        source_store: &Store,
        date: CivilDate,
    ) -> Result<Vec<ProjectedTask>, Error> {
        self.project_date(&source_store.list(Query::All).map_err(Error::Todo)?, date)
    }

    pub fn project_month_from_store(
        &self,
        source_store: &Store,
        year: u16,
        month: u8,
    ) -> Result<Vec<ProjectedTask>, Error> {
        self.project_month(
            &source_store.list(Query::All).map_err(Error::Todo)?,
            year,
            month,
        )
    }
}

struct Mutation<T> {
    value: T,
    changed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u64,
    /// The next never-before-issued rule revision. `0` is accepted only as
    /// the legacy value for documents written before this allocator existed;
    /// it is derived in memory and persisted only by the next real mutation.
    #[serde(default)]
    next_revision: u64,
    rules: BTreeMap<String, RuleRecord>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            next_revision: 1,
            rules: BTreeMap::new(),
        }
    }
}

impl Document {
    fn validate(&self) -> Result<(), Error> {
        if self.version != STORE_VERSION {
            return Err(Error::UnsupportedVersion);
        }
        if self.rules.len() > MAX_RULES {
            return Err(Error::LimitExceeded);
        }
        let maximum_revision = self
            .rules
            .values()
            .map(|rule| rule.revision)
            .max()
            .unwrap_or(0);
        if self.next_revision != 0 && self.next_revision <= maximum_revision {
            return Err(Error::CorruptStore);
        }
        for (id, rule) in &self.rules {
            if id != &rule.source_id
                || !valid_uuid(id)
                || rule.revision == 0
                || rule.exceptions.len() > MAX_EXCEPTIONS
            {
                return Err(Error::CorruptStore);
            }
            validate_bounds(rule.start, rule.end)?;
            validate_frequency(&rule.frequency.to_public()?)?;
        }
        Ok(())
    }

    fn prepare_allocator(&mut self) -> Result<(), Error> {
        if self.next_revision == 0 {
            self.next_revision = self
                .rules
                .values()
                .map(|rule| rule.revision)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or(Error::LimitExceeded)?;
        }
        self.validate()
    }

    fn allocate_revision(&mut self) -> Result<u64, Error> {
        self.prepare_allocator()?;
        let revision = self.next_revision;
        self.next_revision = revision.checked_add(1).ok_or(Error::LimitExceeded)?;
        Ok(revision)
    }

    fn into_snapshot(self) -> SeriesSnapshot {
        SeriesSnapshot {
            rules: self
                .rules
                .into_values()
                .map(RuleRecord::into_public)
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleRecord {
    source_id: String,
    start: CivilDate,
    end: Option<CivilDate>,
    frequency: StoredFrequency,
    exceptions: BTreeMap<CivilDate, ExceptionState>,
    revision: u64,
}

impl RuleRecord {
    fn into_public(self) -> SeriesRule {
        SeriesRule {
            source_id: self.source_id,
            start: self.start,
            end: self.end,
            frequency: self
                .frequency
                .to_public()
                .unwrap_or(Frequency::Daily { interval_days: 1 }),
            exceptions: self.exceptions,
            revision: self.revision,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StoredFrequency {
    Daily { interval_days: u16 },
    Weekdays,
    Weekly { interval_weeks: u16 },
    Monthly,
}

impl StoredFrequency {
    fn from_public(frequency: &Frequency) -> Self {
        match frequency {
            Frequency::Daily { interval_days } => Self::Daily {
                interval_days: *interval_days,
            },
            Frequency::Weekdays => Self::Weekdays,
            Frequency::Weekly { interval_weeks } => Self::Weekly {
                interval_weeks: *interval_weeks,
            },
            Frequency::Monthly => Self::Monthly,
        }
    }

    fn to_public(&self) -> Result<Frequency, Error> {
        Ok(match self {
            Self::Daily { interval_days } => Frequency::Daily {
                interval_days: *interval_days,
            },
            Self::Weekdays => Frequency::Weekdays,
            Self::Weekly { interval_weeks } => Frequency::Weekly {
                interval_weeks: *interval_weeks,
            },
            Self::Monthly => Frequency::Monthly,
        })
    }
}

fn active_source_start(source: &Task) -> Result<CivilDate, Error> {
    if !valid_uuid(&source.id) {
        return Err(Error::InvalidInput);
    }
    if source.deleted || source.completed {
        return Err(Error::SourceInactive);
    }
    source.fields.due_date.ok_or(Error::InvalidInput)
}

fn validate_bounds(start: CivilDate, end: Option<CivilDate>) -> Result<(), Error> {
    if end.is_some_and(|last| last < start) {
        Err(Error::InvalidRule)
    } else {
        Ok(())
    }
}

fn validate_frequency(frequency: &Frequency) -> Result<(), Error> {
    match frequency {
        Frequency::Daily { interval_days: 0 } | Frequency::Weekly { interval_weeks: 0 } => {
            Err(Error::InvalidRule)
        }
        Frequency::Daily { .. }
        | Frequency::Weekdays
        | Frequency::Weekly { .. }
        | Frequency::Monthly => Ok(()),
    }
}

fn to_recurrence_date(date: CivilDate) -> Result<RecurrenceDate, Error> {
    date.as_iso().parse().map_err(|_| Error::InvalidDate)
}

fn from_recurrence_date(date: RecurrenceDate) -> Result<CivilDate, Error> {
    date.to_string().parse().map_err(|_| Error::InvalidDate)
}

fn map_recurrence_error(error: RecurrenceError) -> Error {
    match error {
        RecurrenceError::InvalidDate => Error::InvalidDate,
        RecurrenceError::InvalidRule => Error::InvalidRule,
        RecurrenceError::ReversedRange => Error::ReversedRange,
        RecurrenceError::RangeTooLarge => Error::RangeTooLarge,
    }
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn ordinal(date: CivilDate) -> i64 {
    let year = i64::from(date.year()) - 1;
    let before_year = 365 * year + year / 4 - year / 100 + year / 400;
    let before_month: i64 = (1..date.month())
        .map(|month| i64::from(days_in_month(date.year(), month)))
        .sum();
    before_year + before_month + i64::from(date.day() - 1)
}

fn valid_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && [8, 13, 18, 23].iter().all(|&index| bytes[index] == b'-')
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| [8, 13, 18, 23].contains(&index) || byte.is_ascii_hexdigit())
}

fn read_document(path: &Path) -> Result<Document, Error> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Document::default()),
        Err(_) => return Err(Error::Io),
    };
    let size = file.metadata().map_err(|_| Error::Io)?.len();
    if size > MAX_BYTES {
        return Err(Error::LimitExceeded);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Io)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::LimitExceeded);
    }
    let document: Document = serde_json::from_slice(&bytes).map_err(|_| Error::CorruptStore)?;
    document.validate()?;
    Ok(document)
}

fn write_document(directory: &Path, destination: &Path, document: &Document) -> Result<(), Error> {
    let bytes = serde_json::to_vec(document).map_err(|_| Error::CorruptStore)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::LimitExceeded);
    }
    let mut temporary = None;
    let mut file = None;
    for attempt in 0..8_u32 {
        let candidate = directory.join(format!("{FILE_NAME}.tmp-{}-{attempt}", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(opened) => {
                temporary = Some(candidate);
                file = Some(opened);
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(Error::Io),
        }
    }
    let temporary = temporary.ok_or(Error::Io)?;
    let mut file = file.ok_or(Error::Io)?;
    let result = (|| {
        file.write_all(&bytes).map_err(|_| Error::Io)?;
        file.sync_all().map_err(|_| Error::Io)?;
        drop(file);
        atomic_replace(&temporary, destination)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(windows)]
fn atomic_replace(source: &Path, destination: &Path) -> Result<(), Error> {
    use std::os::windows::ffi::OsStrExt;
    let from: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) } != 0 {
        Ok(())
    } else {
        Err(Error::Io)
    }
}

#[cfg(not(windows))]
fn atomic_replace(source: &Path, destination: &Path) -> Result<(), Error> {
    fs::rename(source, destination).map_err(|_| Error::Io)
}

#[derive(Debug)]
struct SeriesLock {
    file: File,
    #[cfg(windows)]
    overlapped: Overlapped,
}

impl SeriesLock {
    fn acquire(path: &Path) -> Result<Self, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| Error::Io)?;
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
                    thread::sleep(LOCK_POLL);
                }
                Err(_) => return Err(Error::Io),
            }
        }
    }
}

#[cfg(unix)]
impl Drop for SeriesLock {
    fn drop(&mut self) {
        unlock(&self.file);
    }
}

#[cfg(windows)]
impl Drop for SeriesLock {
    fn drop(&mut self) {
        unlock(&self.file, &mut self.overlapped);
    }
}

// Windows reports ERROR_LOCK_VIOLATION as an OS error rather than
// ErrorKind::WouldBlock. Keep the same bounded wait used by the Todo store.
fn is_lock_contention(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        error.raw_os_error() == Some(33)
    }
    #[cfg(not(windows))]
    {
        error.kind() == io::ErrorKind::WouldBlock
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
fn unlock(file: &File) {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    let _ = unsafe { flock(file.as_raw_fd(), 8) };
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
            low: u32,
            high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    if unsafe {
        LockFileEx(
            file.as_raw_handle() as *mut std::ffi::c_void,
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
            low: u32,
            high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    let _ = unsafe {
        UnlockFileEx(
            file.as_raw_handle() as *mut std::ffi::c_void,
            0,
            u32::MAX,
            u32::MAX,
            overlapped,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_todo_core::{Store as TodoStore, TaskFields};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir() -> PathBuf {
        let root = std::env::temp_dir();
        loop {
            let path = root.join(format!(
                "harbor-task-series-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("temp dir: {error}"),
            }
        }
    }

    fn task(id: &str, date: &str) -> Task {
        Task {
            id: id.to_owned(),
            revision: 1,
            fields: TaskFields::new("source", "notes", Some(date.parse().unwrap()), None).unwrap(),
            completed: false,
            deleted: false,
            reminder_claimed_at_ms: None,
        }
    }

    const ABA_TASK_ID: &str = "00000000-0000-4000-8000-000000000009";

    #[test]
    fn competing_reminder_pump_waits_for_the_series_lock() {
        let dir = temp_dir();
        let todo = TodoStore::open(&dir).unwrap();
        todo.create(TaskFields::new("due", "", None, Some(1)).unwrap())
            .unwrap();
        let store = SeriesStore::open(&dir).unwrap();
        let held = SeriesLock::acquire(&store.lock_path()).unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let path = dir.clone();
        let worker = thread::spawn(move || {
            started_tx.send(()).unwrap();
            done_tx.send(reminders::pump(&path, 2)).unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(
            matches!(
                done_rx.recv_timeout(Duration::from_millis(100)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ),
            "a contending lock must wait, not fail with Error::Io"
        );
        drop(held);
        assert_eq!(
            done_rx
                .recv_timeout(LOCK_TIMEOUT)
                .unwrap()
                .unwrap()
                .items
                .len(),
            1
        );
        worker.join().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn revision_allocator_child_worker() {
        let Ok(directory) = std::env::var("HARBOR_TASK_SERIES_ALLOCATOR_WORKER_DIR") else {
            return;
        };
        let store = SeriesStore::open(directory).unwrap();
        let source = task(ABA_TASK_ID, "2026-12-11");
        let recreated = store
            .set_rule(&source, Frequency::Weekdays, None, None)
            .unwrap();
        assert_eq!(recreated.revision, 2);
    }

    #[test]
    fn read_only_missing_sidecar_does_not_create_anything() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        assert_eq!(store.read().unwrap(), SeriesSnapshot::default());
        assert!(!dir.join(FILE_NAME).exists());
        assert!(!dir.join(LOCK_NAME).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn daily_projection_is_in_memory_and_source_flags_hide_then_restore_it() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let mut source = task("00000000-0000-4000-8000-000000000001", "2026-12-11");
        store
            .set_rule(&source, Frequency::Daily { interval_days: 1 }, None, None)
            .unwrap();
        let date: CivilDate = "2026-12-12".parse().unwrap();
        let projected = store.project_date(&[source.clone()], date).unwrap();
        assert_eq!(projected.len(), 1);
        assert!(!projected[0].is_anchor);
        assert_eq!(
            projected[0].occurrence_id,
            format!("{}/2026-12-12", source.id)
        );
        assert_eq!(store.read().unwrap().rules[0].revision, 1);

        source.completed = true;
        assert!(store
            .project_date(&[source.clone()], date)
            .unwrap()
            .is_empty());
        source.completed = false;
        source.deleted = true;
        assert!(store
            .project_date(&[source.clone()], date)
            .unwrap()
            .is_empty());
        source.deleted = false;
        assert_eq!(store.project_date(&[source], date).unwrap().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn weekly_uses_starting_weekday_monthly_clamps_and_anchor_is_not_double_counted() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let source = task("00000000-0000-4000-8000-000000000002", "2024-01-31");
        store
            .set_rule(&source, Frequency::Monthly, None, None)
            .unwrap();
        let month = store.project_month(&[source.clone()], 2024, 2).unwrap();
        assert_eq!(
            month
                .iter()
                .map(|row| row.date.to_string())
                .collect::<Vec<_>>(),
            ["2024-02-29"]
        );
        assert_eq!(month[0].occurrence_id, format!("{}/2024-02-29", source.id));
        assert!(!store
            .project_month(&[source.clone()], 2024, 1)
            .unwrap()
            .is_empty());
        let weekly_source = task("00000000-0000-4000-8000-000000000003", "2026-12-09");
        store
            .set_rule(
                &weekly_source,
                Frequency::Weekly { interval_weeks: 1 },
                None,
                None,
            )
            .unwrap();
        let projected = store.project_month(&[weekly_source], 2026, 12).unwrap();
        let start = to_recurrence_date("2026-12-09".parse().unwrap()).unwrap();
        assert!(projected
            .iter()
            .all(|row| { to_recurrence_date(row.date).unwrap().weekday() == start.weekday() }));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn done_skip_clear_and_revision_conflict_are_persistent_and_cas_protected() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let source = task("00000000-0000-4000-8000-000000000004", "2026-12-11");
        let created = store
            .set_rule(&source, Frequency::Daily { interval_days: 1 }, None, None)
            .unwrap();
        let date: CivilDate = "2026-12-12".parse().unwrap();
        let done = store
            .set_exception(&source, date, ExceptionState::Done, created.revision)
            .unwrap();
        assert_eq!(
            store.project_date(&[source.clone()], date).unwrap()[0].state,
            ProjectionState::Done
        );
        let skipped = store
            .set_exception(&source, date, ExceptionState::Skip, done.revision)
            .unwrap();
        assert!(store
            .project_date(&[source.clone()], date)
            .unwrap()
            .is_empty());
        let cleared = store
            .clear_exception(&source, date, skipped.revision)
            .unwrap();
        assert_eq!(
            store.project_date(&[source.clone()], date).unwrap()[0].state,
            ProjectionState::Pending
        );
        assert_eq!(
            store.set_exception(&source, date, ExceptionState::Done, cleared.revision - 1),
            Err(Error::RevisionConflict {
                expected: cleared.revision - 1,
                actual: cleared.revision
            })
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exception_uses_the_current_source_anchor_when_it_moves_before_historical_start() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let original = task("00000000-0000-4000-8000-000000000015", "2026-01-31");
        let created = store
            .set_rule(&original, Frequency::Monthly, None, None)
            .unwrap();
        let mut moved = original;
        moved.fields.due_date = Some("2026-01-30".parse().unwrap());
        let current_anchor = moved.fields.due_date.unwrap();

        let before = store
            .project_date(&[moved.clone()], current_anchor)
            .unwrap();
        assert_eq!(before.len(), 1);
        assert!(before[0].is_anchor);
        assert_eq!(before[0].state, ProjectionState::Pending);

        let updated = store
            .set_exception(
                &moved,
                current_anchor,
                ExceptionState::Done,
                created.revision,
            )
            .unwrap();
        assert_eq!(updated.start, "2026-01-31".parse().unwrap());
        assert_eq!(
            updated.exceptions.get(&current_anchor),
            Some(&ExceptionState::Done)
        );
        let after = store
            .project_date(&[moved.clone()], current_anchor)
            .unwrap();
        assert_eq!(after.len(), 1);
        assert!(after[0].is_anchor);
        assert_eq!(after[0].state, ProjectionState::Done);

        let reopened = store.read().unwrap();
        assert_eq!(reopened.rules[0].start, "2026-01-31".parse().unwrap());
        assert_eq!(
            reopened.rules[0].exceptions.get(&current_anchor),
            Some(&ExceptionState::Done)
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_current_weekly_and_monthly_occurrences_accept_exceptions_and_stale_ones_clear() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let weekly = task("00000000-0000-4000-8000-000000000016", "2026-12-09");
        let weekly_rule = store
            .set_rule(&weekly, Frequency::Weekly { interval_weeks: 1 }, None, None)
            .unwrap();
        let weekly_non_occurrence: CivilDate = "2026-12-10".parse().unwrap();
        let before_weekly = fs::read(store.path()).unwrap();
        let before_weekly_mtime = fs::metadata(store.path()).unwrap().modified().unwrap();
        assert_eq!(
            store.set_exception(
                &weekly,
                weekly_non_occurrence,
                ExceptionState::Done,
                weekly_rule.revision,
            ),
            Err(Error::InvalidRule)
        );
        assert_eq!(fs::read(store.path()).unwrap(), before_weekly);
        assert_eq!(
            fs::metadata(store.path()).unwrap().modified().unwrap(),
            before_weekly_mtime
        );

        let monthly = task("00000000-0000-4000-8000-000000000017", "2026-01-31");
        let monthly_rule = store
            .set_rule(&monthly, Frequency::Monthly, None, None)
            .unwrap();
        let non_occurrence: CivilDate = "2026-02-27".parse().unwrap();
        let before_monthly = fs::read(store.path()).unwrap();
        let before_monthly_mtime = fs::metadata(store.path()).unwrap().modified().unwrap();
        assert_eq!(
            store.set_exception(
                &monthly,
                non_occurrence,
                ExceptionState::Skip,
                monthly_rule.revision,
            ),
            Err(Error::InvalidRule)
        );
        assert_eq!(fs::read(store.path()).unwrap(), before_monthly);
        assert_eq!(
            fs::metadata(store.path()).unwrap().modified().unwrap(),
            before_monthly_mtime
        );

        // February 28 is the valid clamped occurrence for the Jan 31 anchor.
        let clamped_occurrence: CivilDate = "2026-02-28".parse().unwrap();
        let done = store
            .set_exception(
                &monthly,
                clamped_occurrence,
                ExceptionState::Done,
                monthly_rule.revision,
            )
            .unwrap();
        let mut reanchored = monthly;
        reanchored.fields.due_date = Some("2026-03-31".parse().unwrap());
        let cleared = store
            .clear_exception(&reanchored, clamped_occurrence, done.revision)
            .unwrap();
        assert!(!cleared.exceptions.contains_key(&clamped_occurrence));
        assert!(store
            .read()
            .unwrap()
            .rules
            .iter()
            .find(|rule| rule.source_id == reanchored.id)
            .unwrap()
            .exceptions
            .is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recreated_rule_after_a_new_process_never_reuses_a_stale_revision() {
        use std::process::Command;

        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let source = task(ABA_TASK_ID, "2026-12-11");
        let original = store
            .set_rule(&source, Frequency::Daily { interval_days: 1 }, None, None)
            .unwrap();
        store.remove_rule(&source, original.revision).unwrap();

        let status = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("tests::revision_allocator_child_worker")
            .arg("--nocapture")
            .env("HARBOR_TASK_SERIES_ALLOCATOR_WORKER_DIR", &dir)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());

        let reopened = SeriesStore::open(&dir).unwrap();
        assert_eq!(reopened.read().unwrap().rules[0].revision, 2);
        let date: CivilDate = "2026-12-12".parse().unwrap();
        assert_eq!(
            reopened.set_exception(&source, date, ExceptionState::Done, original.revision),
            Err(Error::RevisionConflict {
                expected: original.revision,
                actual: 2,
            })
        );
        assert_eq!(
            reopened.set_rule(&source, Frequency::Monthly, None, Some(original.revision)),
            Err(Error::RevisionConflict {
                expected: original.revision,
                actual: 2,
            })
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_allocator_is_derived_in_memory_and_migrated_on_the_next_real_write() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let source = task("00000000-0000-4000-8000-000000000010", "2026-12-11");
        store
            .set_rule(&source, Frequency::Daily { interval_days: 1 }, None, None)
            .unwrap();

        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        document.as_object_mut().unwrap().remove("next_revision");
        fs::write(store.path(), serde_json::to_vec(&document).unwrap()).unwrap();
        let legacy_bytes = fs::read(store.path()).unwrap();
        let legacy_mtime = fs::metadata(store.path()).unwrap().modified().unwrap();

        assert_eq!(store.read().unwrap().rules[0].revision, 1);
        assert_eq!(fs::read(store.path()).unwrap(), legacy_bytes);
        assert_eq!(
            fs::metadata(store.path()).unwrap().modified().unwrap(),
            legacy_mtime
        );

        let date: CivilDate = "2026-12-12".parse().unwrap();
        let updated = store
            .set_exception(&source, date, ExceptionState::Done, 1)
            .unwrap();
        assert_eq!(updated.revision, 2);
        let persisted: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        assert_eq!(persisted["next_revision"], 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn source_date_reanchors_projection_and_edits_remain_read_only() {
        let dir = temp_dir();
        let todo_store = TodoStore::open(&dir).unwrap();
        let original_start: CivilDate = "2026-12-11".parse().unwrap();
        let source = todo_store
            .create(TaskFields::new("old title", "old notes", Some(original_start), None).unwrap())
            .unwrap();
        let series_store = SeriesStore::open(&dir).unwrap();
        let rule = series_store
            .set_rule(&source, Frequency::Daily { interval_days: 1 }, None, None)
            .unwrap();
        let done_date: CivilDate = "2026-12-16".parse().unwrap();
        let skipped_date: CivilDate = "2026-12-17".parse().unwrap();
        let rule = series_store
            .set_exception(&source, done_date, ExceptionState::Done, rule.revision)
            .unwrap();
        series_store
            .set_exception(&source, skipped_date, ExceptionState::Skip, rule.revision)
            .unwrap();

        let sidecar_path = series_store.path();
        let todo_path = dir.join(harbor_todo_core::STORE_FILE_NAME);
        let sidecar_bytes = fs::read(&sidecar_path).unwrap();
        let todo_bytes = fs::read(&todo_path).unwrap();
        let sidecar_mtime = fs::metadata(&sidecar_path).unwrap().modified().unwrap();
        let todo_mtime = fs::metadata(&todo_path).unwrap().modified().unwrap();

        let current_start: CivilDate = "2026-12-15".parse().unwrap();
        let mut renamed = source.clone();
        renamed.fields =
            TaskFields::new("renamed title", "renamed notes", Some(current_start), None).unwrap();
        let snapshot = series_store.read().unwrap();
        assert_eq!(snapshot.rules[0].start, original_start);
        let from: CivilDate = "2026-12-15".parse().unwrap();
        let through: CivilDate = "2026-12-17".parse().unwrap();
        let source_tasks = [renamed.clone()];
        let projected = snapshot
            .project_range(&source_tasks, from, through)
            .unwrap();
        assert_eq!(projected.len(), 2);
        assert_eq!(projected[0].date, current_start);
        assert!(projected[0].is_anchor);
        assert_eq!(projected[0].source.fields.title, "renamed title");
        assert_eq!(projected[0].source.fields.notes, "renamed notes");
        assert_eq!(projected[1].date, done_date);
        assert_eq!(projected[1].state, ProjectionState::Done);
        assert!(!projected.iter().any(|row| row.date == skipped_date));

        let mut visited = Vec::new();
        snapshot
            .visit_range(
                &source_tasks,
                from,
                through,
                |borrowed, date, anchor, state| {
                    assert!(std::ptr::eq(borrowed, &source_tasks[0]));
                    visited.push((date, anchor, state));
                },
            )
            .unwrap();
        assert_eq!(
            visited,
            projected
                .iter()
                .map(|row| (row.date, row.is_anchor, row.state))
                .collect::<Vec<_>>()
        );

        let mut undated = renamed.clone();
        undated.fields.due_date = None;
        assert!(snapshot
            .project_range(&[undated], from, through)
            .unwrap()
            .is_empty());

        assert_eq!(fs::read(&sidecar_path).unwrap(), sidecar_bytes);
        assert_eq!(fs::read(&todo_path).unwrap(), todo_bytes);
        assert_eq!(
            fs::metadata(&sidecar_path).unwrap().modified().unwrap(),
            sidecar_mtime
        );
        assert_eq!(
            fs::metadata(&todo_path).unwrap().modified().unwrap(),
            todo_mtime
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn source_date_reanchoring_uses_current_weekday_and_month_day() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();

        let weekly_old = task("00000000-0000-4000-8000-000000000011", "2026-12-09");
        store
            .set_rule(
                &weekly_old,
                Frequency::Weekly { interval_weeks: 1 },
                None,
                None,
            )
            .unwrap();
        let mut weekly_moved = weekly_old.clone();
        weekly_moved.fields.due_date = Some("2026-12-11".parse().unwrap());
        let weekly = store
            .read()
            .unwrap()
            .project_month(&[weekly_moved], 2026, 12)
            .unwrap();
        assert!(weekly
            .iter()
            .all(|row| row.date.to_string().ends_with("-11")
                || row.date.to_string().ends_with("-18")
                || row.date.to_string().ends_with("-25")));
        assert!(weekly
            .iter()
            .any(|row| row.date.to_string() == "2026-12-11" && row.is_anchor));

        let monthly_old = task("00000000-0000-4000-8000-000000000012", "2026-01-31");
        store
            .set_rule(&monthly_old, Frequency::Monthly, None, None)
            .unwrap();
        let mut monthly_moved = monthly_old.clone();
        monthly_moved.fields.due_date = Some("2026-02-14".parse().unwrap());
        let monthly = store
            .read()
            .unwrap()
            .project_month(&[monthly_moved], 2026, 3)
            .unwrap();
        assert_eq!(
            monthly
                .iter()
                .map(|row| row.date.to_string())
                .collect::<Vec<_>>(),
            ["2026-03-14"]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn source_date_after_saved_end_hides_the_entire_projection() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let source = task("00000000-0000-4000-8000-000000000013", "2026-12-11");
        let end: CivilDate = "2026-12-13".parse().unwrap();
        store
            .set_rule(
                &source,
                Frequency::Daily { interval_days: 1 },
                Some(end),
                None,
            )
            .unwrap();

        let mut moved = source;
        moved.fields.due_date = Some("2026-12-15".parse().unwrap());
        let snapshot = store.read().unwrap();
        assert!(snapshot
            .project_month(&[moved], 2026, 12)
            .unwrap()
            .is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_op_rule_and_exception_calls_leave_sidecar_bytes_and_mtime_unchanged() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        let source = task("00000000-0000-4000-8000-000000000014", "2026-12-11");
        let rule = store
            .set_rule(&source, Frequency::Daily { interval_days: 1 }, None, None)
            .unwrap();
        let exception_date: CivilDate = "2026-12-12".parse().unwrap();
        let rule = store
            .set_exception(&source, exception_date, ExceptionState::Done, rule.revision)
            .unwrap();
        let before = fs::read(store.path()).unwrap();
        let mtime = fs::metadata(store.path()).unwrap().modified().unwrap();

        assert_eq!(
            store
                .set_rule(
                    &source,
                    Frequency::Daily { interval_days: 1 },
                    None,
                    Some(rule.revision)
                )
                .unwrap(),
            rule
        );
        assert_eq!(
            store
                .set_exception(&source, exception_date, ExceptionState::Done, rule.revision)
                .unwrap(),
            rule
        );
        let missing_exception_date: CivilDate = "2026-12-13".parse().unwrap();
        assert_eq!(
            store
                .clear_exception(&source, missing_exception_date, rule.revision)
                .unwrap(),
            rule
        );

        assert_eq!(fs::read(store.path()).unwrap(), before);
        assert_eq!(
            fs::metadata(store.path()).unwrap().modified().unwrap(),
            mtime
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bad_and_future_sidecars_are_not_rewritten() {
        let dir = temp_dir();
        let store = SeriesStore::open(&dir).unwrap();
        fs::write(store.path(), br#"{"version":2,"rules":{}}"#).unwrap();
        let before = fs::read(store.path()).unwrap();
        assert_eq!(store.read(), Err(Error::UnsupportedVersion));
        let source = task("00000000-0000-4000-8000-000000000005", "2026-12-11");
        assert_eq!(
            store.set_rule(&source, Frequency::Daily { interval_days: 1 }, None, None),
            Err(Error::UnsupportedVersion)
        );
        assert_eq!(fs::read(store.path()).unwrap(), before);
        fs::write(store.path(), b"broken").unwrap();
        let before = fs::read(store.path()).unwrap();
        assert_eq!(store.read(), Err(Error::CorruptStore));
        assert_eq!(
            store.set_rule(&source, Frequency::Monthly, None, None),
            Err(Error::CorruptStore)
        );
        assert_eq!(fs::read(store.path()).unwrap(), before);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_creators_are_serialized_and_only_one_revision_one_rule_wins() {
        use std::sync::Arc;

        let dir = temp_dir();
        let store = Arc::new(SeriesStore::open(&dir).unwrap());
        let source = task("00000000-0000-4000-8000-000000000006", "2026-12-11");
        let first = {
            let store = Arc::clone(&store);
            let source = source.clone();
            std::thread::spawn(move || {
                store.set_rule(&source, Frequency::Daily { interval_days: 1 }, None, None)
            })
        };
        let second = {
            let store = Arc::clone(&store);
            let source = source.clone();
            std::thread::spawn(move || store.set_rule(&source, Frequency::Weekdays, None, None))
        };
        let first = first.join().unwrap();
        let second = second.join().unwrap();
        assert_eq!(
            [first.is_ok(), second.is_ok()]
                .into_iter()
                .filter(|value| *value)
                .count(),
            1
        );
        assert_eq!(store.read().unwrap().rules.len(), 1);
        assert_eq!(store.read().unwrap().rules[0].revision, 1);
        let raw = fs::read(store.path()).unwrap();
        let _: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
