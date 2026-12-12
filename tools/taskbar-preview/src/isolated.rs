//! Explicit file-backed fake Shell. No Explorer, registry or AppBar setters.
use crate::{Backend, Error, Snapshot, ABS_AUTOHIDE};
use crate::journal::{atomic_json, read_json};
use serde::{Deserialize, Serialize};
use std::{fs::{self, File, OpenOptions}, path::{Path, PathBuf}};

pub struct OwnershipLock { _file: File }
impl OwnershipLock {
    pub fn acquire(root: &Path) -> Result<Self, Error> {
        fs::create_dir_all(root).map_err(|_| Error::new("backend_write"))?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)] {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let file = options.open(root.join("session.lock")).map_err(|_| Error::new("busy"))?;
        Ok(Self { _file: file })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub version: u32,
    pub snapshot: Snapshot,
    pub isolated_set_calls: u64,
    pub last_write_had_wal: bool,
    pub reject_set: bool,
    pub ignore_set: bool,
}

pub struct FileBackend { pub root: PathBuf }
impl FileBackend {
    pub fn new(root: &Path) -> Self { Self { root: root.into() } }
    pub fn initialize(&self, flags: u32) -> Result<(), Error> {
        let path = self.root.join("isolated-shell-v1.json");
        if path.try_exists().map_err(|_| Error::new("backend_invalid"))?
            || self.root.join("preview-wal-v1.json").exists() {
            return Err(Error::new("already_initialized"));
        }
        self.save(&State { version: 1, snapshot: Snapshot::initial(flags),
            isolated_set_calls: 0, last_write_had_wal: false, reject_set: false, ignore_set: false })
    }
    pub fn state(&self) -> Result<State, Error> {
        let state: State = read_json(&self.root.join("isolated-shell-v1.json"), "backend_invalid")?;
        if state.version != 1 || state.snapshot.revision > u64::MAX - 4
            || state.snapshot.bit_revision > u64::MAX - 4 || state.snapshot.epoch == u64::MAX {
            return Err(Error::new("backend_invalid"));
        }
        Ok(state)
    }
    fn save(&self, state: &State) -> Result<(), Error> {
        atomic_json(&self.root.join("isolated-shell-v1.json"), state, "backend_write")
    }
    /// Simulates an external editor, including ABA/same-value intent. Only an
    /// explicit AUTOHIDE edit invalidates our ownership; other bits are retained.
    pub fn user_flags(&self, flags: u32, touches_autohide: bool) -> Result<(), Error> {
        let mut state = self.state()?;
        if touches_autohide || (flags ^ state.snapshot.flags) & ABS_AUTOHIDE != 0 {
            state.snapshot.bit_revision += 1;
            state.snapshot.owner = None;
            state.snapshot.restored = None;
        }
        state.snapshot.flags = flags;
        state.snapshot.revision += 1;
        self.save(&state)
    }
    pub fn restart(&self, flags: u32) -> Result<(), Error> {
        let mut state = self.state()?;
        state.snapshot.epoch += 1;
        state.snapshot.flags = flags;
        state.snapshot.revision += 1;
        state.snapshot.bit_revision += 1;
        state.snapshot.owner = None;
        state.snapshot.restored = None;
        self.save(&state)
    }
    pub fn fault(&self, reject: bool, ignore: bool, supported: bool) -> Result<(), Error> {
        let mut state = self.state()?;
        state.reject_set = reject;
        state.ignore_set = ignore;
        state.snapshot.supported = supported;
        self.save(&state)
    }
}
impl Backend for FileBackend {
    fn writable(&self) -> bool { true }
    fn read(&mut self) -> Result<Snapshot, Error> { Ok(self.state()?.snapshot) }
    fn set_owned(&mut self, expected: &Snapshot, value: bool, transaction: &str,
        restoring: bool) -> Result<Snapshot, Error> {
        let mut state = self.state()?;
        if state.snapshot != *expected { return Err(Error::new("user_changed")); }
        if !state.snapshot.supported { return Err(Error::new("unsupported")); }
        // Audit the WAL before EVERY fake setter, including recovery setters.
        use crate::{Journal, journal::FileJournal};
        let record = FileJournal::new(&self.root).load()?.ok_or(Error::new("wal_write"))?;
        if record.transaction != transaction { return Err(Error::new("wal_write")); }
        if state.reject_set { return Err(Error::new("backend_write")); }
        state.isolated_set_calls += 1;
        state.last_write_had_wal = true;
        if !state.ignore_set {
            state.snapshot.flags = (state.snapshot.flags & !ABS_AUTOHIDE) | u32::from(value);
            state.snapshot.revision += 1;
            state.snapshot.bit_revision += 1;
            state.snapshot.owner = (!restoring).then(|| transaction.to_owned());
            state.snapshot.restored = restoring.then(|| transaction.to_owned());
        }
        self.save(&state)?;
        Ok(state.snapshot)
    }
}
