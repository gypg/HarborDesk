use super::*;
use crate::store::{write_journal, Journal};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier, Mutex};

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "harbor-wallpaper-core-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone)]
struct MemoryBackend {
    state: Arc<Mutex<DesktopState>>,
    fail_monitor_once: Option<String>,
    require_journal_before_mutation: Option<PathBuf>,
}

impl MemoryBackend {
    fn new(state: DesktopState) -> Self {
        Self {
            state: Arc::new(Mutex::new(state)),
            fail_monitor_once: None,
            require_journal_before_mutation: None,
        }
    }

    fn with_journal_assert(mut self, path: PathBuf) -> Self {
        self.require_journal_before_mutation = Some(path);
        self
    }

    fn fail_monitor_once(mut self, monitor_id: &str) -> Self {
        self.fail_monitor_once = Some(monitor_id.into());
        self
    }

    fn state(&self) -> DesktopState {
        self.state.lock().unwrap().clone()
    }

    fn externally_set_monitor(&self, monitor_id: &str, path: Option<&str>) {
        let mut state = self.state.lock().unwrap();
        let monitor = state
            .monitors
            .iter_mut()
            .find(|monitor| monitor.monitor_id == monitor_id)
            .unwrap();
        monitor.path = path.map(str::to_owned);
    }
}

impl MemoryBackend {
    fn before_write(&mut self) {
        if let Some(path) = &self.require_journal_before_mutation {
            let bytes =
                fs::read(path).expect("WAL must be durable before the first backend mutation");
            let journal: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(journal["version"], JOURNAL_VERSION);
            assert!(journal["original"].is_object());
            assert!(journal["candidate"].is_object());
            assert!(journal["ownership"].is_array());
            self.require_journal_before_mutation = None;
        }
    }
}

impl WallpaperBackend for MemoryBackend {
    fn snapshot(&mut self) -> Result<DesktopState, BackendError> {
        Ok(self.state())
    }

    fn compare_exchange_monitor(
        &mut self,
        monitor_id: &str,
        expected: &Option<String>,
        desired: &Option<String>,
    ) -> Result<CompareSet, BackendError> {
        if self.fail_monitor_once.as_deref() == Some(monitor_id) {
            self.fail_monitor_once = None;
            return Err(BackendError::new(format!(
                "injected failure for {monitor_id}"
            )));
        }
        self.before_write();
        let mut state = self.state.lock().unwrap();
        let monitor = state
            .monitors
            .iter_mut()
            .find(|monitor| monitor.monitor_id == monitor_id)
            .ok_or_else(|| BackendError::new("monitor missing"))?;
        if &monitor.path == desired {
            return Ok(CompareSet::AlreadyDesired);
        }
        if &monitor.path != expected {
            return Ok(CompareSet::Conflict);
        }
        monitor.path.clone_from(desired);
        Ok(CompareSet::Changed)
    }

    fn compare_exchange_placement(
        &mut self,
        expected: u32,
        desired: u32,
    ) -> Result<CompareSet, BackendError> {
        self.before_write();
        let mut state = self.state.lock().unwrap();
        if state.placement == desired {
            return Ok(CompareSet::AlreadyDesired);
        }
        if state.placement != expected {
            return Ok(CompareSet::Conflict);
        }
        state.placement = desired;
        Ok(CompareSet::Changed)
    }
}

fn original_state() -> DesktopState {
    DesktopState::new(
        3,
        vec![
            MonitorWallpaper::new("DISPLAY-A", Some(r"C:\旧壁纸\朝 🌅.jpg".into())),
            MonitorWallpaper::new("DISPLAY-B", Some(r"D:\背景\静かな夜.png".into())),
        ],
    )
    .unwrap()
}

fn candidate_state() -> DesktopState {
    DesktopState::new(
        4,
        vec![
            MonitorWallpaper::new("DISPLAY-A", Some(r"E:\Wallpapers\新しい 🌿.png".into())),
            MonitorWallpaper::new("DISPLAY-B", Some(r"E:\Wallpapers\新しい 🌿.png".into())),
        ],
    )
    .unwrap()
}

fn store_at(directory: &Path) -> Store {
    Store::open_in(directory).unwrap()
}

#[test]
fn open_pending_and_recover_missing_profile_are_read_only() {
    let root = TestDir::new();
    let profile = root.path().join("not-created");
    let store = store_at(&profile);
    assert_eq!(store.pending().unwrap(), None);
    assert_eq!(
        store
            .recover(&mut MemoryBackend::new(original_state()))
            .unwrap(),
        RecoveryOutcome::NothingPending
    );
    assert!(!profile.exists());
}

#[test]
fn apply_persists_original_candidate_and_claims_before_backend_changes_then_restores() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    let store = store_at(&profile);
    let original = original_state();
    let candidate = candidate_state();
    let mut backend =
        MemoryBackend::new(original.clone()).with_journal_assert(profile.join(JOURNAL_FILE));

    let result = store.apply(&mut backend, candidate.clone()).unwrap();
    let ApplyOutcome::Applied(info) = result else {
        panic!("candidate differed from original and must create a journal")
    };
    assert_eq!(backend.state(), candidate);
    assert_eq!(info.phase, JournalPhase::Applied);
    assert_eq!(info.original, original);
    assert_eq!(info.candidate, candidate);
    assert_eq!(info.ownership.len(), 3);
    assert!(matches!(
        store.pending().unwrap().unwrap().phase,
        JournalPhase::Applied
    ));

    assert_eq!(
        store.restore(&mut backend).unwrap(),
        RecoveryOutcome::Restored {
            transaction_id: info.transaction_id
        }
    );
    assert_eq!(backend.state(), original);
    assert!(!profile.join(JOURNAL_FILE).exists());
}

#[test]
fn a_new_store_recovers_an_interrupted_partial_apply() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    fs::create_dir_all(&profile).unwrap();
    let original = original_state();
    let candidate = candidate_state();
    let mut journal = Journal::new(original.clone(), candidate.clone());

    // Simulate process death after one monitor write and after its Owned claim
    // was durably flushed, but before the next monitor and Applied phase.
    let mut partial = original.clone();
    partial.monitors[0].path = candidate.monitors[0].path.clone();
    journal.ownership[0].status = OwnershipStatus::Owned;
    write_journal(&profile, &profile.join(JOURNAL_FILE), &journal).unwrap();
    let mut backend = MemoryBackend::new(partial);

    let reopened = store_at(&profile);
    let pending = reopened.pending().unwrap().unwrap();
    assert_eq!(pending.phase, JournalPhase::Applying);
    assert_eq!(
        reopened.recover(&mut backend).unwrap(),
        RecoveryOutcome::Restored {
            transaction_id: pending.transaction_id,
        }
    );
    assert_eq!(backend.state(), original);
    assert!(!profile.join(JOURNAL_FILE).exists());
}

#[test]
fn an_armed_but_unconfirmed_candidate_is_not_assumed_to_be_owned_after_a_crash() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    fs::create_dir_all(&profile).unwrap();
    let original = original_state();
    let candidate = candidate_state();
    let journal = Journal::new(original.clone(), candidate.clone());
    write_journal(&profile, &profile.join(JOURNAL_FILE), &journal).unwrap();

    // Model a crash between a backend mutation and the WAL flush that marks
    // that component Owned. Recovery leaves this ambiguous candidate intact.
    let mut uncertain = original;
    uncertain.monitors[0].path = candidate.monitors[0].path.clone();
    let mut backend = MemoryBackend::new(uncertain.clone());
    let store = store_at(&profile);
    assert!(matches!(
        store.recover(&mut backend),
        Err(Error::Conflict(_))
    ));
    assert_eq!(backend.state(), uncertain);
    assert!(profile.join(JOURNAL_FILE).is_file());
}

#[test]
fn apply_failure_rolls_back_owned_components_and_removes_completed_wal() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    let store = store_at(&profile);
    let original = original_state();
    let mut backend = MemoryBackend::new(original.clone()).fail_monitor_once("DISPLAY-B");
    let error = store.apply(&mut backend, candidate_state()).unwrap_err();
    assert!(matches!(error, Error::ApplyFailed(_)), "{error:?}");
    assert_eq!(backend.state(), original);
    assert!(!profile.join(JOURNAL_FILE).exists());
}

#[test]
fn external_wallpaper_change_is_never_overwritten_and_other_owned_components_recover() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    let store = store_at(&profile);
    let original = original_state();
    let mut backend = MemoryBackend::new(original.clone());
    store.apply(&mut backend, candidate_state()).unwrap();

    let external = r"C:\Users\local user\桌面\my choice.png";
    backend.externally_set_monitor("DISPLAY-A", Some(external));
    let error = store.recover(&mut backend).unwrap_err();
    assert!(matches!(error, Error::Conflict(_)), "{error:?}");
    let after = backend.state();
    assert_eq!(
        after.monitor("DISPLAY-A").unwrap().path.as_deref(),
        Some(external)
    );
    assert_eq!(after.monitor("DISPLAY-B"), original.monitor("DISPLAY-B"));
    assert_eq!(after.placement, original.placement);
    assert!(profile.join(JOURNAL_FILE).is_file());
}

#[test]
fn interrupted_session_unwinds_preview_before_restoring_owned_monitors() {
    let root = TestDir::new();
    let session = root.path().join("session");
    let preview = root.path().join("preview");
    let original = original_state();
    let mut backend = MemoryBackend::new(original.clone());
    let applied = candidate_state();
    let mut temporary = applied.clone();
    for monitor in &mut temporary.monitors {
        monitor.path = Some(r"C:\Pictures\preview.jpg".into());
    }
    store_at(&session).apply(&mut backend, applied.clone()).unwrap();
    store_at(&preview).apply(&mut backend, temporary).unwrap();
    let external = r"C:\Pictures\personal.jpg";
    backend.externally_set_monitor("DISPLAY-A", Some(external));
    assert_eq!(store_at(&preview).end_preview(&mut backend).unwrap(), 1);
    assert_eq!(backend.state().monitor("DISPLAY-B"), applied.monitor("DISPLAY-B"));
    assert_eq!(store_at(&session).end_preview(&mut backend).unwrap(), 1);
    assert_eq!(backend.state().monitor("DISPLAY-A").unwrap().path.as_deref(), Some(external));
    assert_eq!(backend.state().monitor("DISPLAY-B"), original.monitor("DISPLAY-B"));
    assert_eq!(backend.state().placement, original.placement);
    assert!(store_at(&preview).pending().unwrap().is_none());
    assert!(store_at(&session).pending().unwrap().is_none());
}

#[test]
fn ending_preview_keeps_external_monitor_and_frees_the_next_preview() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    let original = original_state();
    let mut backend = MemoryBackend::new(original.clone());
    store_at(&profile).apply(&mut backend, candidate_state()).unwrap();
    let external = r"C:\Pictures\personal.jpg";
    backend.externally_set_monitor("DISPLAY-A", Some(external));
    let store = store_at(&profile);
    assert_eq!(store.end_preview(&mut backend).unwrap(), 1);
    assert_eq!(backend.state().monitor("DISPLAY-A").unwrap().path.as_deref(), Some(external));
    assert_eq!(backend.state().monitor("DISPLAY-B"), original.monitor("DISPLAY-B"));
    assert_eq!(backend.state().placement, original.placement);
    assert!(store.pending().unwrap().is_none());
    let before = backend.state();
    store.apply(&mut backend, candidate_state()).unwrap();
    assert_eq!(store.end_preview(&mut backend).unwrap(), 0);
    assert_eq!(backend.state(), before);
    assert_eq!(store.end_preview(&mut backend).unwrap(), 0);
}

#[test]
fn corrupt_and_future_journals_are_read_only_byte_for_byte() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    fs::create_dir_all(&profile).unwrap();
    let path = profile.join(JOURNAL_FILE);
    let store = store_at(&profile);
    let mut backend = MemoryBackend::new(original_state());

    for bytes in [
        b"{this is damaged".to_vec(),
        br#"{"version":99,"transaction_id":"future","phase":"applying","original":{},"candidate":{},"ownership":[]}"#.to_vec(),
    ] {
        fs::write(&path, &bytes).unwrap();
        let before = fs::read(&path).unwrap();
        assert!(store.pending().is_err());
        assert!(store.recover(&mut backend).is_err());
        assert!(store.apply(&mut backend, candidate_state()).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert_eq!(backend.state(), original_state());
}

#[test]
fn competing_store_writers_cannot_replace_an_active_owners_transaction() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    let backend = MemoryBackend::new(original_state());
    let barrier = Arc::new(Barrier::new(3));
    let mut threads = Vec::new();

    for path in [
        r"E:\One\第一.png".to_string(),
        r"F:\Two\第二.png".to_string(),
    ] {
        let directory = profile.clone();
        let barrier = barrier.clone();
        let mut worker_backend = backend.clone();
        threads.push(std::thread::spawn(move || {
            let store = store_at(&directory);
            let candidate = DesktopState::new(
                3,
                vec![
                    MonitorWallpaper::new("DISPLAY-A", Some(path.clone())),
                    MonitorWallpaper::new("DISPLAY-B", Some(path)),
                ],
            )
            .unwrap();
            barrier.wait();
            store.apply(&mut worker_backend, candidate)
        }));
    }
    barrier.wait();

    let results: Vec<_> = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(Error::TransactionPending)))
            .count(),
        1
    );
    let store = store_at(&profile);
    assert!(store.pending().unwrap().is_some());
    store.recover(&mut backend.clone()).unwrap();
    assert_eq!(backend.state(), original_state());
}

#[test]
fn identical_candidate_is_a_noop_without_creating_a_journal() {
    let root = TestDir::new();
    let profile = root.path().join("profile");
    let store = store_at(&profile);
    let original = original_state();
    let mut backend = MemoryBackend::new(original.clone());
    assert_eq!(
        store.apply(&mut backend, original).unwrap(),
        ApplyOutcome::Unchanged
    );
    assert!(!profile.join(JOURNAL_FILE).exists());
}
