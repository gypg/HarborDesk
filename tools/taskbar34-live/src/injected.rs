//! Explicit test feature only; a file models an owned Shell, not Explorer.
use crate::{
    guarded::AppBar,
    journal::{atomic_json, read_json, FileJournal},
    Error, Identity, Journal, Snapshot,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub version: u32,
    pub snapshot: Snapshot,
    pub calls: u64,
    pub reject: bool,
    pub ignore: bool,
    pub available: bool,
    pub last_write_had_wal: bool,
}
pub struct FileAppBar {
    pub root: PathBuf,
}
impl FileAppBar {
    pub fn new(root: &Path) -> Self {
        Self { root: root.into() }
    }
    pub fn state(&self) -> Result<State, Error> {
        let s: State = read_json(&self.root.join("owned-shell-v1.json"), "injected_invalid")?;
        if s.version != 1 || s.snapshot.identity.created == 0 {
            return Err(Error::new("injected_invalid"));
        }
        Ok(s)
    }
    pub fn save(&self, s: &State) -> Result<(), Error> {
        atomic_json(&self.root.join("owned-shell-v1.json"), s)
    }
    pub fn init(&self, flags: u32) -> Result<(), Error> {
        if self.root.join("owned-shell-v1.json").exists()
            || FileJournal::new(&self.root).path.exists()
        {
            return Err(Error::new("already_initialized"));
        }
        self.save(&State {
            version: 1,
            snapshot: Snapshot {
                flags,
                identity: Identity {
                    hwnd: 101,
                    pid: 202,
                    created: 303,
                    session: 1,
                },
            },
            calls: 0,
            reject: false,
            ignore: false,
            available: true,
            last_write_had_wal: false,
        })
    }
    pub fn edit(&self, flags: u32, restart: bool) -> Result<(), Error> {
        let mut s = self.state()?;
        s.snapshot.flags = flags;
        if restart {
            s.snapshot.identity.created += 1;
        }
        self.save(&s)
    }
}
impl AppBar for FileAppBar {
    fn snapshot(&mut self) -> Result<Snapshot, Error> {
        let state = self.state()?;
        if !state.available {
            return Err(Error::new("shell_unavailable"));
        }
        Ok(state.snapshot)
    }
    fn set_flags(&mut self, expected: &Snapshot, flags: u32) -> Result<(), Error> {
        let mut state = self.state()?;
        if state.snapshot != *expected {
            return Err(Error::new("state_raced"));
        }
        if (flags ^ expected.flags) & !1 != 0 {
            return Err(Error::new("bit_scope"));
        }
        let record = FileJournal::new(&self.root)
            .load()?
            .ok_or(Error::new("missing_wal"))?;
        if record.original.identity != expected.identity {
            return Err(Error::new("missing_wal"));
        }
        if state.reject {
            return Err(Error::new("setter_rejected"));
        }
        state.calls += 1;
        state.last_write_had_wal = true;
        if !state.ignore {
            state.snapshot.flags = flags;
        }
        self.save(&state)
    }
    fn setter_calls(&self) -> u64 {
        self.state().map(|s| s.calls).unwrap_or(0)
    }
    fn injected(&self) -> bool {
        true
    }
}
