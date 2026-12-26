use crate::lock::WriterLock;
use crate::model::DesktopState;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const JOURNAL_FILE: &str = "wallpaper-wal-v1.json";
pub const JOURNAL_VERSION: u64 = 1;

const LOCK_FILE: &str = ".wallpaper-wal-v1.lock";
const MAX_JOURNAL_BYTES: u64 = 1024 * 1024;
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

/// Backend-reported error. Its text is returned to the caller, not persisted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackendError(pub String);

impl BackendError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

/// Result of a backend compare-and-set. `Conflict` means the observed value
/// differed from the expected value and the backend performed no write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompareSet {
    Changed,
    AlreadyDesired,
    Conflict,
}

/// Replaceable system boundary for observing and changing wallpaper state.
///
/// Compare-and-set methods must serialize their own read/compare/write and
/// must not write when the value differs from `expected`. A Windows backend
/// may need to make this a best-effort short critical section around
/// `IDesktopWallpaper`; this crate deliberately supplies no system backend.
pub trait WallpaperBackend {
    fn snapshot(&mut self) -> Result<DesktopState, BackendError>;

    fn compare_exchange_monitor(
        &mut self,
        monitor_id: &str,
        expected: &Option<String>,
        desired: &Option<String>,
    ) -> Result<CompareSet, BackendError>;

    fn compare_exchange_placement(
        &mut self,
        expected: u32,
        desired: u32,
    ) -> Result<CompareSet, BackendError>;
}

/// Durable phase of an apply/restore transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalPhase {
    Applying,
    Applied,
    Restoring,
}

/// The precise values this transaction is entitled to change or restore.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ComponentClaim {
    Monitor { monitor_id: String },
    Placement,
}

/// Durable ownership progress for a component in the WAL.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnershipStatus {
    /// The intent is durable but the backend result was not durably claimed.
    /// If recovery finds the candidate value, it is ambiguous and is not
    /// overwritten.
    Armed,
    /// The backend reported a successful compare-and-set and that ownership
    /// was persisted. Recovery may restore this component if it still matches
    /// the transaction candidate.
    Owned,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentOwnership {
    pub(crate) component: ComponentClaim,
    pub(crate) status: OwnershipStatus,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Journal {
    version: u64,
    transaction_id: String,
    phase: JournalPhase,
    original: DesktopState,
    candidate: DesktopState,
    pub(crate) ownership: Vec<ComponentOwnership>,
}

impl Journal {
    pub(crate) fn new(original: DesktopState, candidate: DesktopState) -> Self {
        let ownership = Self::new_claims(&original, &candidate)
            .into_iter()
            .map(|component| ComponentOwnership {
                component,
                status: OwnershipStatus::Armed,
            })
            .collect();
        Self {
            version: JOURNAL_VERSION,
            transaction_id: new_transaction_id(),
            phase: JournalPhase::Applying,
            original,
            candidate,
            ownership,
        }
    }

    fn validate(&mut self) -> Result<(), Error> {
        if self.version != JOURNAL_VERSION {
            return Err(Error::UnsupportedVersion(self.version));
        }
        if self.transaction_id.is_empty()
            || self.transaction_id.len() > 96
            || self.transaction_id.chars().any(char::is_control)
        {
            return Err(Error::CorruptJournal);
        }
        self.original
            .validate()
            .map_err(|_| Error::CorruptJournal)?;
        self.candidate
            .validate_candidate()
            .map_err(|_| Error::CorruptJournal)?;
        self.original.normalize();
        self.candidate.normalize();
        if !self.original.same_topology(&self.candidate) {
            return Err(Error::CorruptJournal);
        }
        let expected = Self::new_claims(&self.original, &self.candidate);
        if self
            .ownership
            .iter()
            .map(|entry| entry.component.clone())
            .collect::<Vec<_>>()
            != expected
        {
            return Err(Error::CorruptJournal);
        }
        if self.phase == JournalPhase::Applied
            && self
                .ownership
                .iter()
                .any(|entry| entry.status != OwnershipStatus::Owned)
        {
            return Err(Error::CorruptJournal);
        }
        Ok(())
    }

    fn new_claims(original: &DesktopState, candidate: &DesktopState) -> Vec<ComponentClaim> {
        let mut claims = Vec::new();
        for (before, after) in original.monitors.iter().zip(&candidate.monitors) {
            if before.path != after.path {
                claims.push(ComponentClaim::Monitor {
                    monitor_id: before.monitor_id.clone(),
                });
            }
        }
        if original.placement != candidate.placement {
            claims.push(ComponentClaim::Placement);
        }
        claims
    }
}

fn new_transaction_id() -> String {
    let ticks = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    format!("{}-{ticks}-{sequence}", std::process::id())
}

/// Persisted transaction summary safe for callers to inspect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransactionInfo {
    pub transaction_id: String,
    pub phase: JournalPhase,
    pub original: DesktopState,
    pub candidate: DesktopState,
    pub ownership: Vec<ComponentOwnership>,
}

impl From<&Journal> for TransactionInfo {
    fn from(journal: &Journal) -> Self {
        Self {
            transaction_id: journal.transaction_id.clone(),
            phase: journal.phase,
            original: journal.original.clone(),
            candidate: journal.candidate.clone(),
            ownership: journal.ownership.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ApplyOutcome {
    Unchanged,
    Applied(TransactionInfo),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecoveryOutcome {
    NothingPending,
    Restored { transaction_id: String },
}

/// Transaction store scoped to one absolute profile data directory.
pub struct Store {
    directory: PathBuf,
    journal_path: PathBuf,
}

impl Store {
    /// Bind to an absolute directory without creating it or any files.
    pub fn open_in(directory: impl AsRef<Path>) -> Result<Self, Error> {
        let directory = directory.as_ref();
        if !directory.is_absolute() {
            return Err(Error::ProfileDirectoryMustBeAbsolute);
        }
        Ok(Self {
            directory: directory.to_path_buf(),
            journal_path: directory.join(JOURNAL_FILE),
        })
    }

    /// Read the pending transaction without creating a directory or lock file.
    pub fn pending(&self) -> Result<Option<TransactionInfo>, Error> {
        Ok(read_journal(&self.journal_path)?
            .as_ref()
            .map(TransactionInfo::from))
    }

    /// Save the original state and ownership intent durably, then apply the
    /// candidate using backend compare-and-set operations.
    pub fn apply<B: WallpaperBackend>(
        &self,
        backend: &mut B,
        mut candidate: DesktopState,
    ) -> Result<ApplyOutcome, Error> {
        candidate
            .validate_candidate()
            .map_err(|_| Error::InvalidCandidate)?;
        candidate.normalize();

        fs::create_dir_all(&self.directory)?;
        let _lock = WriterLock::acquire(&self.directory.join(LOCK_FILE))?;
        if read_journal(&self.journal_path)?.is_some() {
            return Err(Error::TransactionPending);
        }

        let mut original = backend
            .snapshot()
            .map_err(|error| Error::Backend(error.to_string()))?;
        original
            .validate()
            .map_err(|_| Error::Backend("backend_returned_invalid_state".into()))?;
        original.normalize();
        if !original.same_topology(&candidate) {
            return Err(Error::MonitorTopologyChanged);
        }

        let mut journal = Journal::new(original, candidate);
        if journal.ownership.is_empty() {
            return Ok(ApplyOutcome::Unchanged);
        }
        // This is the write-ahead record: durable before the first backend call.
        write_journal(&self.directory, &self.journal_path, &journal)?;

        if let Err(failure) =
            apply_claims(backend, &mut journal, &self.directory, &self.journal_path)
        {
            return match restore_journal(backend, &self.journal_path, &self.directory, &mut journal)
            {
                Ok(()) => Err(Error::ApplyFailed(failure)),
                Err(recovery) => Err(Error::RecoveryPending(format!(
                    "{failure}; recovery: {recovery}"
                ))),
            };
        }

        let mut observed = match backend.snapshot() {
            Ok(state) => state,
            Err(error) => {
                return match restore_journal(
                    backend,
                    &self.journal_path,
                    &self.directory,
                    &mut journal,
                ) {
                    Ok(()) => Err(Error::ApplyFailed(error.to_string())),
                    Err(recovery) => Err(Error::RecoveryPending(format!(
                        "candidate verification failed: {error}; recovery: {recovery}"
                    ))),
                };
            }
        };
        if observed.validate().is_err() {
            return Err(Error::RecoveryPending(
                "backend_returned_invalid_state_after_apply".into(),
            ));
        }
        observed.normalize();
        if observed != journal.candidate {
            return match restore_journal(backend, &self.journal_path, &self.directory, &mut journal)
            {
                Ok(()) => Err(Error::ApplyFailed(
                    "backend_state_did_not_match_candidate".into(),
                )),
                Err(recovery) => Err(Error::RecoveryPending(format!(
                    "backend_state_did_not_match_candidate; recovery: {recovery}"
                ))),
            };
        }

        journal.phase = JournalPhase::Applied;
        if let Err(error) = write_journal(&self.directory, &self.journal_path, &journal) {
            return match restore_journal(backend, &self.journal_path, &self.directory, &mut journal)
            {
                Ok(()) => Err(error),
                Err(recovery) => Err(Error::RecoveryPending(format!(
                    "{error}; recovery: {recovery}"
                ))),
            };
        }
        Ok(ApplyOutcome::Applied(TransactionInfo::from(&journal)))
    }

    /// Explicitly restore the original state if this transaction still owns
    /// the current wallpaper values.
    pub fn restore<B: WallpaperBackend>(&self, backend: &mut B) -> Result<RecoveryOutcome, Error> {
        self.recover(backend)
    }

    /// Recover an interrupted apply or restore. Values already at their
    /// original state are left as-is; values no longer matching either the
    /// candidate or original are treated as external changes and never set.
    pub fn recover<B: WallpaperBackend>(&self, backend: &mut B) -> Result<RecoveryOutcome, Error> {
        if !self.journal_path.exists() {
            return Ok(RecoveryOutcome::NothingPending);
        }
        let _lock = WriterLock::acquire(&self.directory.join(LOCK_FILE))?;
        let Some(mut journal) = read_journal(&self.journal_path)? else {
            return Ok(RecoveryOutcome::NothingPending);
        };
        let transaction_id = journal.transaction_id.clone();
        restore_journal(backend, &self.journal_path, &self.directory, &mut journal)?;
        Ok(RecoveryOutcome::Restored { transaction_id })
    }

    pub fn end_preview<B: WallpaperBackend>(&self, backend: &mut B) -> Result<usize, Error> {
        if !self.journal_path.try_exists()? {
            return Ok(0);
        }
        let _lock = WriterLock::acquire(&self.directory.join(LOCK_FILE))?;
        let Some(mut journal) = read_journal(&self.journal_path)? else {
            return Ok(0);
        };
        restore_components(backend, &self.journal_path, &self.directory, &mut journal, true)
    }
}

/// Storage, validation, ownership, or backend error.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    ProfileDirectoryMustBeAbsolute,
    InvalidCandidate,
    CorruptJournal,
    UnsupportedVersion(u64),
    Busy,
    TransactionPending,
    MonitorTopologyChanged,
    Conflict(String),
    ApplyFailed(String),
    RecoveryPending(String),
    Backend(String),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProfileDirectoryMustBeAbsolute => {
                formatter.write_str("wallpaper profile directory must be absolute")
            }
            Self::InvalidCandidate => formatter.write_str("invalid wallpaper candidate state"),
            Self::CorruptJournal => formatter.write_str("wallpaper transaction journal is invalid"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "unsupported wallpaper journal version {version}")
            }
            Self::Busy => formatter.write_str("wallpaper transaction store is busy"),
            Self::TransactionPending => {
                formatter.write_str("a wallpaper transaction already requires recovery")
            }
            Self::MonitorTopologyChanged => {
                formatter.write_str("wallpaper monitor topology differs from the captured state")
            }
            Self::Conflict(component) => {
                write!(formatter, "wallpaper ownership conflict: {component}")
            }
            Self::ApplyFailed(message) => write!(formatter, "wallpaper apply failed: {message}"),
            Self::RecoveryPending(message) => {
                write!(formatter, "wallpaper recovery remains pending: {message}")
            }
            Self::Backend(message) => write!(formatter, "wallpaper backend error: {message}"),
            Self::Io(message) => write!(formatter, "wallpaper journal I/O error: {message}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

fn apply_claims<B: WallpaperBackend>(
    backend: &mut B,
    journal: &mut Journal,
    directory: &Path,
    journal_path: &Path,
) -> Result<(), String> {
    for index in 0..journal.ownership.len() {
        let component = journal.ownership[index].component.clone();
        let observed =
            normalize_backend_state(backend.snapshot().map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
        if !observed.same_topology(&journal.original) {
            return Err("monitor_topology_changed_during_apply".into());
        }
        let result = match &component {
            ComponentClaim::Monitor { monitor_id } => {
                let current = &observed
                    .monitor(monitor_id)
                    .ok_or_else(|| format!("monitor_disappeared:{monitor_id}"))?
                    .path;
                let expected = &journal
                    .original
                    .monitor(monitor_id)
                    .ok_or_else(|| format!("missing_original_monitor:{monitor_id}"))?
                    .path;
                let desired = &journal
                    .candidate
                    .monitor(monitor_id)
                    .ok_or_else(|| format!("missing_candidate_monitor:{monitor_id}"))?
                    .path;
                if current != expected {
                    return Err(format!(
                        "state_changed_before_apply:{}",
                        claim_name(&component)
                    ));
                }
                backend.compare_exchange_monitor(monitor_id, expected, desired)
            }
            ComponentClaim::Placement => {
                if observed.placement != journal.original.placement {
                    return Err("state_changed_before_apply:placement".into());
                }
                backend.compare_exchange_placement(
                    journal.original.placement,
                    journal.candidate.placement,
                )
            }
        }
        .map_err(|error| error.to_string())?;
        match result {
            CompareSet::Changed => {
                // If this flush fails, the prior durable Armed state makes a
                // crash recovery conservative rather than claiming an
                // ambiguous external value as ours.
                journal.ownership[index].status = OwnershipStatus::Owned;
                write_journal(directory, journal_path, journal)
                    .map_err(|error| format!("ownership_flush_failed:{error}"))?;
            }
            CompareSet::AlreadyDesired => {
                return Err(format!("candidate_preexisted:{}", claim_name(&component)));
            }
            CompareSet::Conflict => {
                return Err(claim_name(&component));
            }
        }
    }
    Ok(())
}

fn restore_journal<B: WallpaperBackend>(
    backend: &mut B,
    journal_path: &Path,
    directory: &Path,
    journal: &mut Journal,
) -> Result<(), Error> {
    restore_components(backend, journal_path, directory, journal, false).map(|_| ())
}

fn restore_components<B: WallpaperBackend>(
    backend: &mut B,
    journal_path: &Path,
    directory: &Path,
    journal: &mut Journal,
    keep_external: bool,
) -> Result<usize, Error> {
    journal.phase = JournalPhase::Restoring;
    write_journal(directory, journal_path, journal)?;

    let mut errors = Vec::new();
    let initial = match backend.snapshot() {
        Ok(state) => match normalize_backend_state(state) {
            Ok(state) => Some(state),
            Err(error) => {
                errors.push(error.to_string());
                None
            }
        },
        Err(error) => {
            errors.push(error.to_string());
            None
        }
    };
    if let Some(state) = initial.as_ref() {
        if !keep_external && !state.same_topology(&journal.original) {
            return Err(Error::MonitorTopologyChanged);
        }
    } else {
        return Err(Error::Backend(errors.join("; ")));
    }

    for ownership in &journal.ownership {
        let claim = &ownership.component;
        match claim {
            ComponentClaim::Monitor { monitor_id } => {
                let original = journal
                    .original
                    .monitor(monitor_id)
                    .ok_or(Error::CorruptJournal)?
                    .path
                    .clone();
                let candidate = journal
                    .candidate
                    .monitor(monitor_id)
                    .ok_or(Error::CorruptJournal)?
                    .path
                    .clone();
                let current = match backend.snapshot() {
                    Ok(state) => match normalize_backend_state(state) {
                        Ok(state) => match state.monitor(monitor_id) {
                            Some(monitor) => monitor.path.clone(),
                            None => {
                                errors.push(format!("monitor_disappeared:{monitor_id}"));
                                continue;
                            }
                        },
                        Err(error) => {
                            errors.push(error.to_string());
                            continue;
                        }
                    },
                    Err(error) => {
                        errors.push(error.to_string());
                        continue;
                    }
                };
                if current == original {
                    continue;
                }
                if current != candidate {
                    if !keep_external {
                        errors.push(format!("external_change:{monitor_id}"));
                    }
                    continue;
                }
                if ownership.status == OwnershipStatus::Armed {
                    errors.push(format!("ambiguous_unconfirmed_apply:{monitor_id}"));
                    continue;
                }
                match backend.compare_exchange_monitor(monitor_id, &candidate, &original) {
                    Ok(CompareSet::Changed | CompareSet::AlreadyDesired) => {}
                    Ok(CompareSet::Conflict) => {
                        errors.push(format!("external_change:{monitor_id}"))
                    }
                    Err(error) => errors.push(format!("{monitor_id}: {error}")),
                }
            }
            ComponentClaim::Placement => {
                let current = match backend.snapshot() {
                    Ok(state) => match normalize_backend_state(state) {
                        Ok(state) => state.placement,
                        Err(error) => {
                            errors.push(error.to_string());
                            continue;
                        }
                    },
                    Err(error) => {
                        errors.push(error.to_string());
                        continue;
                    }
                };
                if current == journal.original.placement {
                    continue;
                }
                if current != journal.candidate.placement {
                    if !keep_external {
                        errors.push("external_change:placement".into());
                    }
                    continue;
                }
                if ownership.status == OwnershipStatus::Armed {
                    errors.push("ambiguous_unconfirmed_apply:placement".into());
                    continue;
                }
                match backend.compare_exchange_placement(
                    journal.candidate.placement,
                    journal.original.placement,
                ) {
                    Ok(CompareSet::Changed | CompareSet::AlreadyDesired) => {}
                    Ok(CompareSet::Conflict) => errors.push("external_change:placement".into()),
                    Err(error) => errors.push(format!("placement: {error}")),
                }
            }
        }
    }

    let final_state = backend
        .snapshot()
        .map_err(|error| Error::Backend(error.to_string()))
        .and_then(normalize_backend_state)?;
    if !keep_external && !final_state.same_topology(&journal.original) {
        return Err(Error::MonitorTopologyChanged);
    }
    let mut preserved = 0;
    for ownership in &journal.ownership {
        let claim = &ownership.component;
        match claim {
            ComponentClaim::Monitor { monitor_id } => {
                let expected = &journal
                    .original
                    .monitor(monitor_id)
                    .ok_or(Error::CorruptJournal)?
                    .path;
                let actual = &final_state
                    .monitor(monitor_id)
                    .ok_or(Error::MonitorTopologyChanged)?
                    .path;
                if keep_external && actual != expected && actual != &journal.candidate
                    .monitor(monitor_id).ok_or(Error::CorruptJournal)?.path {
                    preserved += 1;
                    continue;
                }
                if actual != expected && !errors.iter().any(|error| error.contains(monitor_id)) {
                    errors.push(format!("external_change_after_restore:{monitor_id}"));
                }
            }
            ComponentClaim::Placement => {
                if keep_external && final_state.placement != journal.original.placement
                    && final_state.placement != journal.candidate.placement {
                    preserved += 1;
                    continue;
                }
                if final_state.placement != journal.original.placement
                    && !errors.iter().any(|error| error.contains("placement"))
                {
                    errors.push("external_change_after_restore:placement".into());
                }
            }
        }
    }
    if !errors.is_empty() {
        return Err(Error::Conflict(errors.join("; ")));
    }

    match fs::remove_file(journal_path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::Io(error.to_string())),
    }
    #[cfg(unix)]
    File::open(directory)?.sync_all()?;
    Ok(preserved)
}

fn claim_name(claim: &ComponentClaim) -> String {
    match claim {
        ComponentClaim::Monitor { monitor_id } => format!("monitor:{monitor_id}"),
        ComponentClaim::Placement => "placement".into(),
    }
}

fn normalize_backend_state(mut state: DesktopState) -> Result<DesktopState, Error> {
    state
        .validate()
        .map_err(|_| Error::Backend("backend_returned_invalid_state".into()))?;
    state.normalize();
    Ok(state)
}

fn read_journal(path: &Path) -> Result<Option<Journal>, Error> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Error::Io(error.to_string())),
    };
    let size = file.metadata()?.len();
    if size > MAX_JOURNAL_BYTES {
        return Err(Error::CorruptJournal);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    Read::by_ref(&mut file)
        .take(MAX_JOURNAL_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_JOURNAL_BYTES {
        return Err(Error::CorruptJournal);
    }
    let mut journal: Journal = serde_json::from_slice(&bytes).map_err(|_| Error::CorruptJournal)?;
    if journal.version != JOURNAL_VERSION {
        return Err(Error::UnsupportedVersion(journal.version));
    }
    journal.validate()?;
    Ok(Some(journal))
}

pub(crate) fn write_journal(
    directory: &Path,
    destination: &Path,
    journal: &Journal,
) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(journal).map_err(|_| Error::CorruptJournal)?;
    if bytes.len() as u64 > MAX_JOURNAL_BYTES {
        return Err(Error::CorruptJournal);
    }
    let (temporary, mut file) = loop {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let candidate = directory.join(format!(
            ".{JOURNAL_FILE}.{}.{}.tmp",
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
