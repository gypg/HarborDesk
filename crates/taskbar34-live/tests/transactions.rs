use harbor_taskbar34_live::{
    guarded::{AppBar, Guarded},
    journal::{FileJournal, RootLock},
};
use harbor_taskbar34_live::{
    Controller, Error, Identity, Journal, Outcome, Phase, Record, Shell, Snapshot,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone, Default)]
struct MemoryWal {
    record: Arc<Mutex<Option<Record>>>,
    fail: Arc<Mutex<bool>>,
}
impl Journal for MemoryWal {
    fn load(&mut self) -> Result<Option<Record>, Error> {
        Ok(self.record.lock().unwrap().clone())
    }
    fn replace(&mut self, expected: Option<&Record>, next: Option<&Record>) -> Result<(), Error> {
        if *self.fail.lock().unwrap() {
            return Err(Error::new("wal_write"));
        }
        let mut r = self.record.lock().unwrap();
        if r.as_ref() != expected {
            return Err(Error::new("journal_changed"));
        }
        *r = next.cloned();
        Ok(())
    }
}
struct Fake {
    state: Snapshot,
    calls: u64,
    wal: MemoryWal,
    reads: VecDeque<Snapshot>,
    reject: bool,
    ignore: bool,
    delay: usize,
    pending: Option<u32>,
    final_race: bool,
    available: bool,
}
impl Fake {
    fn new(flags: u32, wal: MemoryWal) -> Self {
        Self {
            state: Snapshot {
                flags,
                identity: Identity {
                    hwnd: 1,
                    pid: 2,
                    created: 3,
                    session: 1,
                },
            },
            calls: 0,
            wal,
            reads: VecDeque::new(),
            reject: false,
            ignore: false,
            delay: 0,
            pending: None,
            final_race: false,
            available: true,
        }
    }
}
impl AppBar for Fake {
    fn snapshot(&mut self) -> Result<Snapshot, Error> {
        if !self.available {
            return Err(Error::new("shell_unavailable"));
        }
        if let Some(s) = self.reads.pop_front() {
            self.state = s;
        }
        if self.delay == 0 {
            if let Some(flags) = self.pending.take() {
                self.state.flags = flags;
            }
        }
        Ok(self.state.clone())
    }
    fn set_flags(&mut self, expected: &Snapshot, flags: u32) -> Result<(), Error> {
        if self.final_race {
            self.state.flags ^= 2;
        }
        if self.state != *expected {
            return Err(Error::new("state_raced"));
        }
        assert_eq!(
            (flags ^ expected.flags) & !1,
            0,
            "setter changed other bits"
        );
        assert!(
            self.wal.record.lock().unwrap().is_some(),
            "setter without WAL"
        );
        if self.reject {
            return Err(Error::new("setter_rejected"));
        }
        self.calls += 1;
        if !self.ignore {
            if self.delay > 0 {
                self.pending = Some(flags);
            } else {
                self.state.flags = flags;
            }
        }
        Ok(())
    }
    fn setter_calls(&self) -> u64 {
        self.calls
    }
    fn wait(&mut self) {
        self.delay = self.delay.saturating_sub(1);
    }
    fn injected(&self) -> bool {
        true
    }
}
type C = Controller<Guarded<Fake>, MemoryWal>;
#[test]
fn stale_wal_reopen_never_restores_even_with_same_auto_bit() {
    let mut c = setup(2);
    begin(&mut c);
    let wal = c.journal.clone();
    c.shell.api.state.identity.created += 1;
    let mut reopened = Controller::open(c.shell, wal).unwrap();
    assert!(!reopened.active());
    reopened.inspect().unwrap();
    assert_eq!(reopened.record().unwrap().phase, Phase::Yielded);
    assert_eq!(reopened.close().unwrap(), Outcome::Yielded);
    assert_eq!(reopened.shell.api.state.flags, 3);
    assert_eq!(reopened.shell.setter_calls(), 1);
    assert_eq!(reopened.restore(true).unwrap(), Outcome::Acknowledged);
    assert_eq!(reopened.shell.setter_calls(), 1);
}
#[test]
fn yielded_wal_survives_restart_and_does_not_reacquire_same_bit() {
    let mut c = setup(2);
    begin(&mut c);
    c.shell.api.state.flags = 2;
    c.inspect().unwrap();
    c.shell.api.state.flags = 3;
    let wal = c.journal.clone();
    let mut reopened = Controller::open(c.shell, wal).unwrap();
    assert!(!reopened.active());
    reopened.inspect().unwrap();
    assert_eq!(reopened.close().unwrap(), Outcome::Yielded);
    assert_eq!(reopened.restore(true).unwrap(), Outcome::Acknowledged);
    assert_eq!(reopened.shell.api.state.flags, 3);
    assert_eq!(reopened.shell.setter_calls(), 1);
}
#[test]
fn abandon_keeps_current_bit_without_any_setter() {
    let mut c = setup(2);
    begin(&mut c);
    let wal = c.journal.clone();
    let mut c = Controller::open(c.shell, wal).unwrap();
    assert_eq!(c.abandon().unwrap(), Outcome::Acknowledged);
    assert!(c.record().is_none());
    assert_eq!(c.shell.setter_calls(), 1);
    assert_eq!(c.shell.api.state.flags, 3);
}
fn setup(flags: u32) -> C {
    let wal = MemoryWal::default();
    Controller::open(Guarded::new(Fake::new(flags, wal.clone())), wal).unwrap()
}
fn begin(c: &mut C) {
    assert_eq!(c.preview("test-1".into()).unwrap(), Outcome::Previewing);
}

#[test]
fn opening_and_refresh_do_not_write() {
    let mut c = setup(2);
    c.inspect().unwrap();
    assert_eq!(c.shell.setter_calls(), 0);
    assert_eq!(c.close().unwrap(), Outcome::NoPending);
}
#[test]
fn explicit_preview_and_close_restore() {
    let mut c = setup(2);
    begin(&mut c);
    assert_eq!(c.shell.api.state.flags, 3);
    assert_eq!(c.close().unwrap(), Outcome::Restored);
    assert_eq!(c.shell.api.state.flags, 2);
    assert_eq!(c.shell.setter_calls(), 2);
    assert!(c.record().is_none());
}
#[test]
fn originally_enabled_is_not_owned() {
    let mut c = setup(3);
    assert_eq!(c.preview("x".into()).unwrap(), Outcome::AlreadyEnabled);
    assert!(c.record().is_none());
    assert_eq!(c.close().unwrap(), Outcome::NoPending);
    assert_eq!(c.shell.setter_calls(), 0);
}
#[test]
fn current_other_bits_survive_restore() {
    let mut c = setup(2);
    begin(&mut c);
    c.shell.api.state.flags = 0x81;
    assert_eq!(c.close().unwrap(), Outcome::Restored);
    assert_eq!(c.shell.api.state.flags, 0x80);
}
#[test]
fn current_other_bits_are_merged_at_apply() {
    let mut c = setup(2);
    let a = c.shell.api.state.clone();
    let mut b = a.clone();
    b.flags = 0x80;
    c.shell.api.reads = VecDeque::from([a, b]);
    begin(&mut c);
    assert_eq!(c.shell.api.state.flags, 0x81);
}
#[test]
fn changed_auto_before_apply_is_not_overwritten() {
    let mut c = setup(2);
    let a = c.shell.api.state.clone();
    let mut b = a.clone();
    b.flags = 3;
    c.shell.api.reads = VecDeque::from([a, b]);
    assert_eq!(c.preview("x".into()).unwrap_err().code, "user_changed");
    assert_eq!(c.shell.setter_calls(), 0);
    assert_eq!(c.record().unwrap().phase, Phase::Yielded);
}
#[test]
fn changed_explorer_before_apply_is_not_written() {
    let mut c = setup(2);
    let a = c.shell.api.state.clone();
    let mut b = a.clone();
    b.identity.created += 1;
    c.shell.api.reads = VecDeque::from([a, b]);
    assert_eq!(c.preview("x".into()).unwrap_err().code, "explorer_changed");
    assert_eq!(c.shell.setter_calls(), 0);
}
#[test]
fn last_snapshot_race_aborts() {
    let mut c = setup(2);
    c.shell.api.final_race = true;
    assert_eq!(c.preview("x".into()).unwrap_err().code, "state_raced");
    assert_eq!(c.shell.setter_calls(), 0);
    assert_eq!(c.shell.api.state.flags, 0);
}
#[test]
fn wal_failure_prevents_setter() {
    let mut c = setup(2);
    *c.journal.fail.lock().unwrap() = true;
    assert_eq!(c.preview("x".into()).unwrap_err().code, "wal_write");
    assert_eq!(c.shell.setter_calls(), 0);
}
#[test]
fn rejected_setter_retains_prepared_wal() {
    let mut c = setup(2);
    c.shell.api.reject = true;
    assert_eq!(c.preview("x".into()).unwrap_err().code, "setter_rejected");
    assert_eq!(c.record().unwrap().phase, Phase::Prepared);
    assert_eq!(c.close().unwrap(), Outcome::RecoveryPending);
}
#[test]
fn ignored_setter_is_bounded_and_not_success() {
    let mut c = setup(2);
    c.shell.api.ignore = true;
    assert_eq!(
        c.preview("x".into()).unwrap_err().code,
        "confirmation_timeout"
    );
    assert_eq!(c.shell.setter_calls(), 1);
    assert!(!c.active());
    assert!(c.record().is_some());
}
#[test]
fn asynchronous_change_is_confirmed() {
    let mut c = setup(2);
    c.shell.api.delay = 4;
    begin(&mut c);
    assert_eq!(c.shell.setter_calls(), 1);
}
#[test]
fn observed_user_change_yields_permanently() {
    let mut c = setup(2);
    begin(&mut c);
    c.shell.api.state.flags = 2;
    c.inspect().unwrap();
    c.shell.api.state.flags = 3;
    c.inspect().unwrap();
    assert_eq!(c.close().unwrap(), Outcome::Yielded);
    assert_eq!(c.restore(true).unwrap(), Outcome::Acknowledged);
    assert_eq!(c.shell.setter_calls(), 1);
    assert_eq!(c.shell.api.state.flags, 3);
}
#[test]
fn explorer_restart_yields() {
    let mut c = setup(2);
    begin(&mut c);
    c.shell.api.state.identity.created += 1;
    assert_eq!(c.close().unwrap(), Outcome::Yielded);
    assert_eq!(c.shell.setter_calls(), 1);
}
#[test]
fn write_before_restore_is_also_durable() {
    let mut c = setup(2);
    begin(&mut c);
    *c.journal.fail.lock().unwrap() = true;
    assert_eq!(c.restore(true).unwrap_err().code, "wal_write");
    assert_eq!(c.shell.setter_calls(), 1);
    assert_eq!(c.shell.api.state.flags, 3);
}
#[test]
fn restored_bit_before_reopen_needs_no_write() {
    let mut c = setup(2);
    begin(&mut c);
    let wal = c.journal.clone();
    c.shell.api.state.flags = 2;
    let mut reopened = Controller::open(c.shell, wal).unwrap();
    assert_eq!(reopened.restore(true).unwrap(), Outcome::AlreadyRestored);
    assert_eq!(reopened.shell.setter_calls(), 1);
}
#[test]
fn reopen_is_read_only_until_explicit_restore() {
    let mut c = setup(2);
    begin(&mut c);
    let wal = c.journal.clone();
    let mut reopened = Controller::open(c.shell, wal).unwrap();
    reopened.inspect().unwrap();
    assert_eq!(reopened.close().unwrap(), Outcome::RecoveryPending);
    assert_eq!(reopened.shell.setter_calls(), 1);
    assert_eq!(reopened.restore(true).unwrap(), Outcome::Restored);
    assert_eq!(reopened.shell.setter_calls(), 2);
}
#[test]
fn invalid_record_is_rejected() {
    let mut c = setup(2);
    begin(&mut c);
    let mut bad = c.record().unwrap().clone();
    bad.original.flags = 3;
    *c.journal.record.lock().unwrap() = Some(bad);
    assert!(Controller::open(c.shell, c.journal).is_err());
}
#[test]
fn external_wal_replacement_blocks_restore() {
    let mut c = setup(2);
    begin(&mut c);
    c.journal
        .record
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .transaction = "other".into();
    assert_eq!(c.restore(true).unwrap_err().code, "journal_changed");
    assert_eq!(c.shell.setter_calls(), 1);
}
#[test]
fn interrupted_prepared_transaction_requires_explicit_restore() {
    let mut c = setup(2);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        c.preview_checkpoint("cut".into(), |point| {
            if point == "after_wal" {
                panic!("cut")
            }
        })
    }));
    assert!(result.is_err());
    assert_eq!(c.shell.setter_calls(), 0);
    let wal = c.journal.clone();
    let mut c = Controller::open(c.shell, wal).unwrap();
    assert_eq!(c.close().unwrap(), Outcome::RecoveryPending);
    assert_eq!(c.restore(true).unwrap(), Outcome::AlreadyRestored);
}
#[test]
fn interrupted_after_set_is_recoverable() {
    let mut c = setup(2);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        c.preview_checkpoint("cut".into(), |p| {
            if p == "after_set" {
                panic!("cut")
            }
        })
    }));
    assert!(result.is_err());
    let wal = c.journal.clone();
    let mut c = Controller::open(c.shell, wal).unwrap();
    assert_eq!(c.restore(true).unwrap(), Outcome::Restored);
}
#[test]
fn interrupted_restoration_does_not_double_write() {
    let mut c = setup(2);
    begin(&mut c);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        c.restore_checkpoint(true, |p| {
            if p == "after_restore_set" {
                panic!("cut")
            }
        })
    }));
    assert!(result.is_err());
    let wal = c.journal.clone();
    let mut c = Controller::open(c.shell, wal).unwrap();
    assert_eq!(c.restore(true).unwrap(), Outcome::AlreadyRestored);
    assert_eq!(c.shell.setter_calls(), 2);
}
#[test]
fn failed_conflict_persistence_still_drops_in_memory_ownership() {
    let mut c = setup(2);
    begin(&mut c);
    *c.journal.fail.lock().unwrap() = true;
    c.shell.api.state.flags = 2;
    assert_eq!(c.inspect().unwrap_err().code, "wal_write");
    c.shell.api.state.flags = 3;
    assert_eq!(c.restore(true).unwrap_err().code, "wal_write");
    assert_eq!(c.shell.setter_calls(), 1);
    *c.journal.fail.lock().unwrap() = false;
    assert_eq!(c.restore(true).unwrap(), Outcome::Yielded);
    assert_eq!(c.restore(true).unwrap(), Outcome::Acknowledged);
    assert_eq!(c.shell.setter_calls(), 1);
}
#[test]
fn disappearing_shell_does_not_regain_ownership_after_return() {
    let mut c = setup(2);
    begin(&mut c);
    c.shell.api.available = false;
    assert_eq!(c.inspect().unwrap_err().code, "shell_unavailable");
    assert!(!c.active());
    c.shell.api.available = true;
    assert_eq!(c.close().unwrap(), Outcome::Yielded);
    assert_eq!(c.restore(true).unwrap(), Outcome::Acknowledged);
    assert_eq!(c.shell.setter_calls(), 1);
}
#[test]
fn process_reuse_same_pid_and_hwnd_different_birth_is_not_owned() {
    let mut c = setup(2);
    begin(&mut c);
    c.shell.api.state.identity.created += 100;
    assert_eq!(c.restore(true).unwrap(), Outcome::Yielded);
    assert_eq!(c.shell.setter_calls(), 1);
}
#[test]
fn failed_post_set_persistence_is_still_restored_on_close() {
    let mut c = setup(2);
    let fail = c.journal.fail.clone();
    assert_eq!(
        c.preview_checkpoint("post-set".into(), move |p| if p == "after_set" {
            *fail.lock().unwrap() = true;
        })
        .unwrap_err()
        .code,
        "wal_write"
    );
    assert!(c.active());
    *c.journal.fail.lock().unwrap() = false;
    assert_eq!(c.close().unwrap(), Outcome::Restored);
    assert_eq!(c.shell.setter_calls(), 2);
}
#[test]
fn unobserved_aba_is_an_explicit_api_boundary() {
    let mut c = setup(2);
    begin(&mut c);
    c.shell.api.state.flags = 2;
    c.shell.api.state.flags = 3;
    assert_eq!(c.inspect().unwrap().flags, 3);
    assert!(
        c.active(),
        "AppBar carries no writer history; do not invent attribution"
    );
    let wal = c.journal.clone();
    let mut c = Controller::open(c.shell, wal).unwrap();
    assert_eq!(c.close().unwrap(), Outcome::RecoveryPending);
    assert_eq!(c.shell.setter_calls(), 1);
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "harbor-taskbar34-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn malformed_future_duplicate_and_oversize_wal_preserved() {
    let root = Temp::new();
    let mut wal = FileJournal::new(&root.0);
    for bytes in [
        b"{broken".to_vec(),
        b"{\"version\":2,\"future\":true}".to_vec(),
        b"{\"version\":1,\"version\":1}".to_vec(),
        vec![b' '; 33000],
    ] {
        std::fs::write(&wal.path, &bytes).unwrap();
        assert!(wal.load().is_err());
        assert!(wal.replace(None, None).is_err());
        assert_eq!(std::fs::read(&wal.path).unwrap(), bytes);
    }
}
#[test]
fn disk_wal_roundtrip_and_compare_before_replace() {
    let root = Temp::new();
    let mut wal = FileJournal::new(&root.0);
    let mut c = setup(2);
    begin(&mut c);
    let r = c.record().unwrap();
    wal.replace(None, Some(r)).unwrap();
    assert_eq!(wal.load().unwrap().as_ref(), Some(r));
    let mut other = r.clone();
    other.transaction = "other".into();
    assert_eq!(
        wal.replace(Some(&other), None).unwrap_err().code,
        "journal_changed"
    );
    wal.replace(Some(r), None).unwrap();
    assert!(wal.load().unwrap().is_none());
}
#[test]
fn root_lock_releases_and_rejects_second_owner() {
    let root = Temp::new();
    let lock = RootLock::acquire(&root.0).unwrap();
    assert!(RootLock::acquire(&root.0).is_err());
    drop(lock);
    assert!(RootLock::acquire(&root.0).is_ok());
}
