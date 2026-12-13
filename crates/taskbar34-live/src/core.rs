use serde::{Deserialize, Serialize};

pub const AUTOHIDE: u32 = 1;
pub const PROTOCOL: &str = "harbor-taskbar34-live";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
}
impl Error {
    pub const fn new(code: &'static str) -> Self {
        Self { code }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code)
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub hwnd: u64,
    pub pid: u32,
    pub created: u64,
    pub session: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub identity: Identity,
    pub flags: u32,
}
impl Snapshot {
    pub fn autohide(&self) -> bool {
        self.flags & AUTOHIDE != 0
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Prepared,
    Applied,
    Restoring,
    Yielded,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub version: u32,
    pub protocol: String,
    pub transaction: String,
    pub original: Snapshot,
    pub phase: Phase,
}
pub fn validate(r: &Record) -> Result<(), Error> {
    if r.version != 1
        || r.protocol != PROTOCOL
        || r.original.autohide()
        || r.original.identity.hwnd == 0
        || r.original.identity.pid == 0
        || r.original.identity.created == 0
        || r.transaction.is_empty()
        || r.transaction.len() > 96
        || !r
            .transaction
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(Error::new("journal_invalid"));
    }
    Ok(())
}

/// Implementations recheck identity and state immediately before the setter.
/// There is no public atomic AppBar compare-and-set or writer attribution.
pub trait Shell: Send + 'static {
    fn read(&mut self) -> Result<Snapshot, Error>;
    fn write_auto(&mut self, expected: &Snapshot, value: bool) -> Result<Snapshot, Error>;
    fn setter_calls(&self) -> u64;
    fn injected(&self) -> bool {
        false
    }
}
pub trait Journal: Send + 'static {
    fn load(&mut self) -> Result<Option<Record>, Error>;
    /// Compare the complete previously read record, never overwrite unknown WAL.
    fn replace(&mut self, expected: Option<&Record>, next: Option<&Record>) -> Result<(), Error>;
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Previewing,
    AlreadyEnabled,
    Restored,
    AlreadyRestored,
    NoPending,
    RecoveryPending,
    Yielded,
    Acknowledged,
}

pub struct Controller<S: Shell, J: Journal> {
    pub shell: S,
    pub journal: J,
    record: Option<Record>,
    active: bool,
    lost: bool,
    pub current: Option<Snapshot>,
}
impl<S: Shell, J: Journal> Controller<S, J> {
    pub fn open(shell: S, mut journal: J) -> Result<Self, Error> {
        let record = journal.load()?;
        if let Some(r) = &record {
            validate(r)?;
        }
        Ok(Self {
            shell,
            journal,
            record,
            active: false,
            lost: false,
            current: None,
        })
    }
    pub fn record(&self) -> Option<&Record> {
        self.record.as_ref()
    }
    pub fn active(&self) -> bool {
        self.active
    }
    fn persist(&mut self, next: Option<Record>) -> Result<(), Error> {
        self.journal.replace(self.record.as_ref(), next.as_ref())?;
        self.record = next;
        Ok(())
    }
    fn phase(&mut self, phase: Phase) -> Result<(), Error> {
        let mut next = self.record.clone().ok_or(Error::new("no_pending"))?;
        next.phase = phase;
        self.persist(Some(next))
    }
    pub fn yield_ownership(&mut self) -> Result<Outcome, Error> {
        // In-memory ownership is dropped even when the conflict cannot be saved.
        self.active = false;
        self.lost = true;
        if self.record.is_some() {
            self.phase(Phase::Yielded)?;
        }
        Ok(Outcome::Yielded)
    }
    pub fn inspect(&mut self) -> Result<Snapshot, Error> {
        let state = match self.shell.read() {
            Ok(s) => s,
            Err(e) => {
                if self.active {
                    let _ = self.yield_ownership();
                }
                return Err(e);
            }
        };
        self.current = Some(state.clone());
        if let Some(record) = &self.record {
            // Reopening grants no ownership. A known identity mismatch is
            // nevertheless enough to reject even an explicit stale restore.
            if record.phase != Phase::Yielded
                && (record.original.identity != state.identity
                    || (self.active && !state.autohide()))
            {
                self.yield_ownership()?;
            }
        }
        Ok(state)
    }
    pub fn preview(&mut self, transaction: String) -> Result<Outcome, Error> {
        self.preview_checkpoint(transaction, |_| {})
    }
    pub fn preview_checkpoint(
        &mut self,
        transaction: String,
        checkpoint: impl Fn(&str),
    ) -> Result<Outcome, Error> {
        if self.record.is_some() {
            return Err(Error::new("recovery_pending"));
        }
        let original = self.inspect()?;
        if original.autohide() {
            return Ok(Outcome::AlreadyEnabled);
        }
        let record = Record {
            version: 1,
            protocol: PROTOCOL.into(),
            transaction,
            original: original.clone(),
            phase: Phase::Prepared,
        };
        validate(&record)?;
        self.persist(Some(record))?; // synced WAL precedes every possible mutation
        checkpoint("after_wal");
        let applied = match self.shell.write_auto(&original, true) {
            Ok(s) => s,
            Err(e) => {
                // An unconfirmed call may still have taken effect. Keep its WAL;
                // never silently reassert it or claim automatic ownership.
                if matches!(e.code, "explorer_changed" | "user_changed" | "state_raced") {
                    let _ = self.yield_ownership();
                }
                return Err(e);
            }
        };
        self.current = Some(applied);
        self.active = true;
        checkpoint("after_set");
        self.phase(Phase::Applied)?;
        checkpoint("after_applied");
        Ok(Outcome::Previewing)
    }
    /// `explicit` is true only for the user's Restore/acknowledge button.
    /// Reopening alone never writes to Explorer after an unobserved crash gap.
    pub fn restore(&mut self, explicit: bool) -> Result<Outcome, Error> {
        self.restore_checkpoint(explicit, |_| {})
    }
    pub fn restore_checkpoint(
        &mut self,
        explicit: bool,
        checkpoint: impl Fn(&str),
    ) -> Result<Outcome, Error> {
        let Some(record) = self.record.clone() else {
            return Ok(Outcome::NoPending);
        };
        if self.lost && record.phase != Phase::Yielded {
            return self.yield_ownership();
        }
        if record.phase == Phase::Yielded {
            self.active = false;
            if explicit {
                self.persist(None)?;
                self.lost = false;
                return Ok(Outcome::Acknowledged);
            }
            return Ok(Outcome::Yielded);
        }
        if !explicit && !self.active {
            return Ok(Outcome::RecoveryPending);
        }
        // Read failure suspends automatic ownership. A future retry is explicit.
        let current = match self.inspect() {
            Ok(s) => s,
            Err(e) => {
                self.active = false;
                return Err(e);
            }
        };
        if current.identity != record.original.identity {
            return self.yield_ownership();
        }
        if self
            .record
            .as_ref()
            .is_some_and(|r| r.phase == Phase::Yielded)
        {
            return Ok(Outcome::Yielded);
        }
        if !current.autohide() {
            self.active = false;
            self.persist(None)?;
            return Ok(Outcome::AlreadyRestored);
        }
        self.phase(Phase::Restoring)?;
        checkpoint("before_restore_set");
        self.active = false;
        let restored = match self.shell.write_auto(&current, false) {
            Ok(s) => s,
            Err(e) => {
                if matches!(e.code, "explorer_changed" | "user_changed" | "state_raced") {
                    let _ = self.yield_ownership();
                }
                return Err(e);
            }
        };
        self.current = Some(restored);
        checkpoint("after_restore_set");
        self.persist(None)?;
        Ok(Outcome::Restored)
    }
    pub fn close(&mut self) -> Result<Outcome, Error> {
        self.restore(false)
    }
    /// Explicitly keep the present settings and delete only the matching WAL.
    /// Makes no AppBar read or write; invalid/future WAL still refuses deletion.
    pub fn abandon(&mut self) -> Result<Outcome, Error> {
        if self.record.is_none() {
            return Ok(Outcome::NoPending);
        }
        self.persist(None)?;
        self.active = false;
        self.lost = false;
        Ok(Outcome::Acknowledged)
    }
}
