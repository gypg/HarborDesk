use harbor_desktop_icon_visibility::{
    fixture::MemoryShell,
    model::{Journal, MemoryJournal, Phase, Session, ShellPort, Snapshot, NO_ICONS},
    store::{FileJournal, RECORD_NAME},
};
use std::path::PathBuf;

#[test]
fn open_refresh_and_close_are_read_only_when_fresh() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    session.refresh().unwrap();
    session.close().unwrap();
    assert_eq!(shell.writes.get(), 0);
    assert_eq!(journal.writes.get(), 0);
}
#[test]
fn hide_and_clean_close_restore_original_visible() {
    let shell = MemoryShell::new(false);
    let mut session = Session::open(shell.clone(), MemoryJournal::default()).unwrap();
    let flags = shell.snapshot().unwrap().flags;
    session.set_hidden(true).unwrap();
    assert!(shell.snapshot().unwrap().hidden());
    session.close().unwrap();
    assert_eq!(shell.snapshot().unwrap().flags, flags);
    assert_eq!(shell.writes.get(), 2);
}
#[test]
fn explicit_show_can_restore_original_hidden() {
    let shell = MemoryShell::new(true);
    let mut session = Session::open(shell.clone(), MemoryJournal::default()).unwrap();
    session.set_hidden(false).unwrap();
    assert!(!shell.snapshot().unwrap().hidden());
    session.close().unwrap();
    assert!(shell.snapshot().unwrap().hidden());
}
#[test]
fn same_choice_never_claims_or_writes() {
    for hidden in [false, true] {
        let shell = MemoryShell::new(hidden);
        let journal = MemoryJournal::default();
        let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
        session.set_hidden(hidden).unwrap();
        session.close().unwrap();
        assert_eq!(shell.writes.get(), 0);
        assert_eq!(journal.writes.get(), 0);
    }
}
#[test]
fn original_state_is_durable_before_shell_write() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    journal.fail.set(true);
    let mut session = Session::open(shell.clone(), journal).unwrap();
    assert!(session.set_hidden(true).is_err());
    assert_eq!(shell.writes.get(), 0);
    assert!(!shell.snapshot().unwrap().hidden());
}
#[test]
fn shell_failure_leaves_prepared_no_automatic_recovery() {
    let shell = MemoryShell::new(false);
    shell.fail.set(true);
    let journal = MemoryJournal::default();
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    assert!(session.set_hidden(true).is_err());
    assert_eq!(session.record.as_ref().unwrap().phase, Phase::Prepared);
    shell.fail.set(false);
    drop(session);
    let mut reopened = Session::open(shell.clone(), journal).unwrap();
    assert!(reopened.restore().is_err());
    reopened.close().unwrap();
    assert_eq!(shell.writes.get(), 0);
}
#[test]
fn applied_persist_failure_never_claims_an_uncertain_write() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    journal.fail_on_write.set(Some(2));
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    assert!(session.set_hidden(true).is_err());
    assert!(shell.snapshot().unwrap().hidden());
    journal.fail_on_write.set(None);
    session.close().unwrap();
    let mut reopened = Session::open(shell.clone(), journal).unwrap();
    assert!(reopened.restore().is_err());
    assert_eq!(shell.writes.get(), 1);
}
#[test]
fn fault_reopen_is_read_only_until_explicit_recovery() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    session.set_hidden(true).unwrap();
    drop(session); // model a killed owner
    let writes = journal.writes.get();
    let mut reopened = Session::open(shell.clone(), journal.clone()).unwrap();
    reopened.refresh().unwrap();
    reopened.close().unwrap();
    assert!(shell.snapshot().unwrap().hidden());
    assert_eq!(journal.writes.get(), writes);
    assert!(reopened.set_hidden(false).is_err());
    reopened.restore().unwrap();
    assert!(!shell.snapshot().unwrap().hidden());
}
#[test]
fn stale_reopen_observation_preserves_journal_until_user_action() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    session.set_hidden(true).unwrap();
    drop(session);
    let bytes = journal.bytes.borrow().clone();
    let writes = journal.writes.get();
    shell.state.borrow_mut().target.explorer_started += 100;
    let mut reopened = Session::open(shell.clone(), journal.clone()).unwrap();
    reopened.refresh().unwrap();
    reopened.close().unwrap();
    assert_eq!(*journal.bytes.borrow(), bytes);
    assert_eq!(journal.writes.get(), writes);
    assert_eq!(shell.writes.get(), 1);
    reopened.restore().unwrap();
    assert!(
        serde_json::from_slice::<serde_json::Value>(journal.bytes.borrow().as_ref().unwrap())
            .unwrap()["record"]
            .is_null()
    );
    assert_eq!(shell.writes.get(), 1);
}
#[test]
fn manual_change_is_not_overwritten_on_close() {
    let shell = MemoryShell::new(false);
    let mut session = Session::open(shell.clone(), MemoryJournal::default()).unwrap();
    session.set_hidden(true).unwrap();
    shell.external_choice(false);
    session.close().unwrap();
    assert_eq!(shell.writes.get(), 1);
    assert!(!shell.snapshot().unwrap().hidden());
}
#[test]
fn observed_manual_aba_never_reacquires_ownership() {
    let shell = MemoryShell::new(false);
    let mut session = Session::open(shell.clone(), MemoryJournal::default()).unwrap();
    session.set_hidden(true).unwrap();
    shell.external_choice(false);
    session.refresh().unwrap();
    shell.external_choice(true);
    session.close().unwrap();
    assert_eq!(shell.writes.get(), 1);
    assert!(shell.snapshot().unwrap().hidden());
}
#[test]
fn witness_catches_unobserved_aba_and_unrelated_preference_changes() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    session.set_hidden(true).unwrap();
    drop(session);
    shell.external_choice(false);
    shell.external_choice(true);
    let mut reopened = Session::open(shell.clone(), journal).unwrap();
    reopened.restore().unwrap();
    assert_eq!(shell.writes.get(), 1);
}
#[test]
fn explorer_restart_or_new_view_never_receives_stale_restore() {
    for change_pid in [true, false] {
        let shell = MemoryShell::new(false);
        let mut session = Session::open(shell.clone(), MemoryJournal::default()).unwrap();
        session.set_hidden(true).unwrap();
        if change_pid {
            shell.state.borrow_mut().target.explorer_started += 1;
        } else {
            shell.state.borrow_mut().target.view_window += 1;
        }
        session.close().unwrap();
        assert_eq!(shell.writes.get(), 1);
        assert!(shell.snapshot().unwrap().hidden());
    }
}
#[test]
fn new_desktop_and_new_session_do_not_inherit_transaction() {
    for session_changed in [true, false] {
        let shell = MemoryShell::new(false);
        let mut session = Session::open(shell.clone(), MemoryJournal::default()).unwrap();
        session.set_hidden(true).unwrap();
        if session_changed {
            shell.state.borrow_mut().target.session += 1;
        } else {
            shell.state.borrow_mut().target.desktop.push_str("-new");
        }
        session.close().unwrap();
        assert_eq!(shell.writes.get(), 1);
    }
}
#[test]
fn changed_other_folder_flags_are_conservative_and_not_reasserted() {
    let shell = MemoryShell::new(false);
    let mut session = Session::open(shell.clone(), MemoryJournal::default()).unwrap();
    session.set_hidden(true).unwrap();
    shell.state.borrow_mut().flags |= 0x400000;
    session.close().unwrap();
    assert_eq!(shell.writes.get(), 1);
    assert_ne!(shell.snapshot().unwrap().flags & 0x400000, 0);
}
#[test]
fn corrupt_future_and_unknown_fields_are_preserved() {
    for raw in [
        b"{".to_vec(),
        b"{\"version\":2,\"record\":null}".to_vec(),
        b"{\"version\":1,\"record\":null,\"unknown\":true}".to_vec(),
        vec![b' '; 16_385],
        vec![0xff],
    ] {
        let shell = MemoryShell::new(false);
        let journal = MemoryJournal::default();
        *journal.bytes.borrow_mut() = Some(raw.clone());
        let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
        assert!(session.blocked.is_some());
        assert!(session.set_hidden(true).is_err());
        assert!(session.restore().is_err());
        session.close().unwrap();
        assert_eq!(*journal.bytes.borrow(), Some(raw));
        assert_eq!(shell.writes.get(), 0);
    }
}
#[test]
fn foreign_journal_bytes_block_mutation_before_shell() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    *journal.bytes.borrow_mut() = Some(b"foreign bytes".to_vec());
    assert!(session.set_hidden(true).is_err());
    assert_eq!(shell.writes.get(), 0);
    assert_eq!(*journal.bytes.borrow(), Some(b"foreign bytes".to_vec()));
}
#[test]
fn restore_intent_failure_does_not_touch_shell() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    session.set_hidden(true).unwrap();
    journal.fail.set(true);
    assert!(session.close().is_err());
    assert_eq!(shell.writes.get(), 1);
}
#[test]
fn restore_commit_failure_leaves_uncertain_record_and_does_not_repeat() {
    let shell = MemoryShell::new(false);
    let journal = MemoryJournal::default();
    let mut session = Session::open(shell.clone(), journal.clone()).unwrap();
    session.set_hidden(true).unwrap();
    journal.fail_on_write.set(Some(4));
    assert!(session.restore().is_err());
    assert!(!shell.snapshot().unwrap().hidden());
    journal.fail_on_write.set(None);
    drop(session);
    let mut reopened = Session::open(shell.clone(), journal).unwrap();
    assert!(reopened.restore().is_err());
    assert_eq!(shell.writes.get(), 2);
}
struct Race(MemoryShell);
impl ShellPort for Race {
    fn snapshot(&self) -> Result<Snapshot, String> {
        self.0.snapshot()
    }
    fn compare_set(&mut self, expected: &Snapshot, hidden: bool) -> Result<Snapshot, String> {
        self.0.external_choice(false);
        self.0.compare_set(expected, hidden)
    }
}
#[test]
fn compare_conflict_keeps_foreign_choice_and_prepared_record() {
    let shell = MemoryShell::new(false);
    let mut session = Session::open(Race(shell.clone()), MemoryJournal::default()).unwrap();
    assert!(session.set_hidden(true).is_err());
    assert_eq!(shell.writes.get(), 0);
    assert_eq!(session.record.unwrap().phase, Phase::Prepared);
}
#[test]
fn flag_mask_preserves_every_other_bit() {
    for bits in [0, 0x20, 0xffffefff] {
        let shell = MemoryShell::new(false);
        shell.state.borrow_mut().flags = bits;
        let mut session = Session::open(shell.clone(), MemoryJournal::default()).unwrap();
        session.set_hidden(true).unwrap();
        assert_eq!(shell.snapshot().unwrap().flags, bits | NO_ICONS);
        session.close().unwrap();
        assert_eq!(shell.snapshot().unwrap().flags, bits);
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "harbor-icons-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
#[test]
fn file_transactions_persist_and_reopen_with_isolated_profile() {
    let tmp = Temp::new();
    let shell = MemoryShell::new(false);
    let mut first = Session::open(shell.clone(), FileJournal::open(&tmp.0).unwrap()).unwrap();
    first.set_hidden(true).unwrap();
    drop(first);
    let saved = std::fs::read(tmp.0.join(RECORD_NAME)).unwrap();
    let mut second = Session::open(shell.clone(), FileJournal::open(&tmp.0).unwrap()).unwrap();
    second.close().unwrap();
    assert_eq!(std::fs::read(tmp.0.join(RECORD_NAME)).unwrap(), saved);
    second.restore().unwrap();
    assert!(!shell.snapshot().unwrap().hidden());
    drop(second);
    assert!(std::fs::read_dir(&tmp.0).unwrap().all(|p| !p
        .unwrap()
        .path()
        .extension()
        .is_some_and(|s| s == "tmp")));
}
#[test]
fn damaged_disk_record_unchanged() {
    let tmp = Temp::new();
    let path = tmp.0.join(RECORD_NAME);
    std::fs::write(&path, b"broken").unwrap();
    let mut session =
        Session::open(MemoryShell::new(false), FileJournal::open(&tmp.0).unwrap()).unwrap();
    assert!(session.set_hidden(true).is_err());
    session.close().unwrap();
    drop(session);
    assert_eq!(std::fs::read(path).unwrap(), b"broken");
}
#[test]
fn file_cas_rejects_external_edit() {
    let tmp = Temp::new();
    let mut journal = FileJournal::open(&tmp.0).unwrap();
    std::fs::write(tmp.0.join(RECORD_NAME), b"other").unwrap();
    assert!(journal.replace(&None, b"new").is_err());
    assert_eq!(journal.load().unwrap().unwrap(), b"other");
}
#[cfg(windows)]
#[test]
fn profile_conflict_and_kernel_target_conflict_release_on_drop() {
    use harbor_desktop_icon_visibility::store::TargetLease;
    let tmp = Temp::new();
    let first = FileJournal::open(&tmp.0).unwrap();
    assert!(FileJournal::open(&tmp.0).is_err());
    drop(first);
    let second = FileJournal::open(&tmp.0).unwrap();
    drop(second);
    let scope = format!("synthetic-test:{}", tmp.0.display());
    let owner = TargetLease::acquire(&scope).unwrap();
    assert!(TargetLease::acquire(&scope).is_err());
    drop(owner);
    assert!(TargetLease::acquire(&scope).is_ok());
}
