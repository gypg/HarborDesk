use taskbar_preview::{Backend, Controller, Error, Journal, Outcome, Record, Snapshot};
use taskbar_preview::{isolated::{FileBackend, OwnershipLock}, journal::FileJournal};
use std::{fs, path::PathBuf, sync::Mutex};

static SEQ: Mutex<u64> = Mutex::new(0);
struct Fixture { root: PathBuf, _lock: OwnershipLock }
impl Fixture {
    fn new(flags: u32) -> Self {
        let number = { let mut value = SEQ.lock().unwrap(); *value += 1; *value };
        let root = std::env::temp_dir().join(format!("harbor-taskbar-preview-test-{}-{}", std::process::id(), number));
        let lock = OwnershipLock::acquire(&root).unwrap();
        FileBackend::new(&root).initialize(flags).unwrap();
        Self { root, _lock: lock }
    }
    fn controller(&self) -> Controller<FileBackend, FileJournal> {
        Controller::new(FileBackend::new(&self.root), FileJournal::new(&self.root))
    }
    fn wal(&self) -> PathBuf { self.root.join("preview-wal-v1.json") }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // Files stay available until the ownership handle closes; test temp
        // directories are deliberately kept for fault inspection, not swept.
    }
}

#[test]
fn preview_restore_only_one_bit_and_wal_precedes_each_set() {
    let f = Fixture::new(0xa2);
    let mut c = f.controller();
    assert_eq!(c.preview("one".into()).unwrap(), Outcome::Previewing);
    let state = c.backend.state().unwrap();
    assert_eq!(state.snapshot.flags, 0xa3);
    assert!(state.last_write_had_wal);
    assert_eq!(state.isolated_set_calls, 1);
    assert_eq!(c.restore().unwrap(), Outcome::Restored);
    assert_eq!(c.backend.read().unwrap().flags, 0xa2);
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 2);
    assert!(!f.wal().exists());
}

#[test]
fn originally_autohide_is_noop_and_does_not_take_ownership() {
    let f = Fixture::new(3); let mut c = f.controller();
    assert_eq!(c.preview("noop".into()).unwrap(), Outcome::Unchanged);
    assert_eq!(c.restore().unwrap(), Outcome::NoPending);
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 0);
    assert!(!f.wal().exists());
}

#[test]
fn non_autohide_user_bits_survive_restore() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("other-bits".into()).unwrap();
    c.backend.user_flags(0x81, false).unwrap();
    c.restore().unwrap();
    assert_eq!(c.backend.read().unwrap().flags, 0x80);
}

#[test]
fn user_autohide_edit_is_preserved_and_journal_kept() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("user".into()).unwrap();
    c.backend.user_flags(2, true).unwrap();
    let before = fs::read(f.wal()).unwrap();
    assert_eq!(c.restore().unwrap_err().code, "user_changed");
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 1);
    assert_eq!(fs::read(f.wal()).unwrap(), before);
    assert_eq!(c.backend.read().unwrap().flags, 2);
}

#[test]
fn same_value_user_intent_is_a_conflict() {
    let f = Fixture::new(0); let mut c = f.controller();
    c.preview("same-value".into()).unwrap();
    c.backend.user_flags(1, true).unwrap();
    assert_eq!(c.restore().unwrap_err().code, "user_changed");
    assert_eq!(c.backend.read().unwrap().flags, 1);
}

#[test]
fn aba_edit_cannot_be_mistaken_for_our_owned_state() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("aba".into()).unwrap();
    c.backend.user_flags(2, true).unwrap();
    c.backend.user_flags(3, true).unwrap();
    assert_eq!(c.restore().unwrap_err().code, "user_changed");
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 1);
}

#[test]
fn explorer_restart_never_reasserts_or_restores_old_identity() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("restart".into()).unwrap();
    c.backend.restart(0x90).unwrap();
    assert_eq!(c.restore().unwrap_err().code, "explorer_changed");
    assert_eq!(c.backend.read().unwrap().flags, 0x90);
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 1);
    assert!(f.wal().exists());
}

#[test]
fn rejected_set_is_recoverable_without_a_restore_set() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.backend.fault(true, false, true).unwrap();
    assert_eq!(c.preview("reject".into()).unwrap_err().code, "backend_write");
    assert_eq!(c.restore().unwrap(), Outcome::Unchanged);
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 0);
}

#[test]
fn ignored_write_is_not_reported_as_preview_success() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.backend.fault(false, true, true).unwrap();
    assert_eq!(c.preview("ignored".into()).unwrap_err().code, "readback");
    assert!(f.wal().exists());
    assert_eq!(c.restore().unwrap(), Outcome::Unchanged);
}

#[test]
fn unsupported_is_explicit_and_never_writes_wal_or_setter() {
    let f = Fixture::new(0); let mut c = f.controller();
    c.backend.fault(false, false, false).unwrap();
    assert_eq!(c.preview("unsupported".into()).unwrap_err().code, "unsupported");
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 0);
    assert!(!f.wal().exists());
}

#[test]
fn pending_preview_blocks_replacement() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("first".into()).unwrap();
    let before = fs::read(f.wal()).unwrap();
    assert_eq!(c.preview("second".into()).unwrap_err().code, "pending_recovery");
    assert_eq!(fs::read(f.wal()).unwrap(), before);
}

#[test]
fn malformed_future_and_oversized_journals_are_not_overwritten() {
    for (data, code) in [(b"broken".to_vec(), "journal_invalid"),
        (br#"{"version":2,"future":true}"#.to_vec(), "journal_future"),
        (vec![b' '; 32769], "journal_invalid")] {
        let f = Fixture::new(2); let mut c = f.controller();
        fs::write(f.wal(), &data).unwrap();
        assert_eq!(c.preview("blocked".into()).unwrap_err().code, code);
        assert_eq!(c.restore().unwrap_err().code, code);
        assert_eq!(fs::read(f.wal()).unwrap(), data);
        assert_eq!(c.backend.state().unwrap().isolated_set_calls, 0);
    }
}

#[test]
fn duplicate_fields_in_wal_are_rejected() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("dup".into()).unwrap();
    let text = String::from_utf8(fs::read(f.wal()).unwrap()).unwrap();
    let duplicate = text.replacen("\"version\": 1", "\"version\": 1, \"version\": 1", 1);
    fs::write(f.wal(), duplicate.as_bytes()).unwrap();
    assert_eq!(c.restore().unwrap_err().code, "journal_invalid");
    assert_eq!(fs::read(f.wal()).unwrap(), duplicate.as_bytes());
}

#[test]
fn write_ahead_failure_prevents_the_first_setter() {
    let f = Fixture::new(2); let mut c = f.controller();
    // A foreign/stale temp file cannot be truncated by our atomic writer.
    let temp = f.wal().with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&temp, b"keep").unwrap();
    assert_eq!(c.preview("wal-fail".into()).unwrap_err().code, "wal_write");
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 0);
    assert_eq!(fs::read(temp).unwrap(), b"keep");
}

#[test]
fn configuration_lock_is_exclusive_and_releases_without_deleting_user_files() {
    let f = Fixture::new(2);
    assert!(matches!(OwnershipLock::acquire(&f.root), Err(e) if e.code == "busy"));
    assert!(f.root.join("isolated-shell-v1.json").exists());
}

#[test]
fn malformed_backend_is_not_replaced() {
    let f = Fixture::new(2); let mut c = f.controller();
    let path = f.root.join("isolated-shell-v1.json");
    fs::write(&path, b"{\"version\":2}").unwrap();
    assert_eq!(c.preview("bad-backend".into()).unwrap_err().code, "backend_invalid");
    assert_eq!(fs::read(path).unwrap(), b"{\"version\":2}");
    assert!(!f.wal().exists());
}

#[test]
fn wal_prepared_without_set_is_cleared_without_mutation() {
    let f = Fixture::new(2); let mut c = f.controller();
    let original = c.backend.read().unwrap();
    let record = Record {version:1, transaction:"prepared".into(), original,
        phase:taskbar_preview::core::Phase::Prepared};
    c.journal.save(&record).unwrap();
    c.backend.user_flags(0x80, false).unwrap();
    assert_eq!(c.restore().unwrap(), Outcome::Unchanged);
    assert_eq!(c.backend.read().unwrap().flags, 0x80);
    assert_eq!(c.backend.state().unwrap().isolated_set_calls, 0);
}

#[test]
fn restore_set_failure_keeps_retryable_wal() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("retry".into()).unwrap();
    c.backend.fault(true, false, true).unwrap();
    assert_eq!(c.restore().unwrap_err().code, "backend_write");
    assert!(f.wal().exists());
    c.backend.fault(false, false, true).unwrap();
    assert_eq!(c.restore().unwrap(), Outcome::Restored);
}

#[test]
fn restore_ignored_set_is_not_reported_as_restored() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("restore-ignore".into()).unwrap();
    c.backend.fault(false, true, true).unwrap();
    assert_eq!(c.restore().unwrap_err().code, "readback");
    assert!(f.wal().exists());
    c.backend.fault(false, false, true).unwrap();
    c.restore().unwrap();
}

struct ReadOnly;
impl Backend for ReadOnly {
    fn writable(&self) -> bool { false }
    fn read(&mut self) -> Result<Snapshot, Error> { Ok(Snapshot::initial(2)) }
    fn set_owned(&mut self, _: &Snapshot, _: bool, _: &str, _: bool) -> Result<Snapshot, Error> {
        panic!("read-only setter must never be reached")
    }
}
#[derive(Default)]
struct MemJournal(Option<Record>);
impl Journal for MemJournal {
    fn load(&mut self) -> Result<Option<Record>, Error> { Ok(self.0.clone()) }
    fn save(&mut self, record: &Record) -> Result<(), Error> { self.0 = Some(record.clone()); Ok(()) }
    fn clear(&mut self) -> Result<(), Error> { self.0 = None; Ok(()) }
}
#[test]
fn read_only_backend_cannot_enter_mutation() {
    let mut c = Controller::new(ReadOnly, MemJournal::default());
    assert_eq!(c.preview("read-only".into()).unwrap_err().code, "read_only");
    assert!(c.journal.0.is_none());
}

#[test]
fn altered_transaction_cannot_replace_active_journal() {
    let f = Fixture::new(2); let mut c = f.controller();
    c.preview("original".into()).unwrap();
    let before = fs::read(f.wal()).unwrap();
    let mut record = c.journal.load().unwrap().unwrap();
    record.transaction = "other".into();
    assert_eq!(c.journal.save(&record).unwrap_err().code, "journal_changed");
    assert_eq!(fs::read(f.wal()).unwrap(), before);
}

#[test]
fn report_create_only_rejects_existing_even_after_cli_validation() {
    let f = Fixture::new(2);
    let path = f.root.join("report.json");
    let value = serde_json::json!({"ok":true});
    taskbar_preview::journal::new_report(&path, &value).unwrap();
    let before = fs::read(&path).unwrap();
    assert_eq!(taskbar_preview::journal::new_report(&path,&serde_json::json!({"ok":false})).unwrap_err().code,"report_write");
    assert_eq!(fs::read(path).unwrap(),before);
}
