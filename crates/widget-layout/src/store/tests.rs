use super::*;
use std::{
    ffi::OsString,
    sync::{Arc, Barrier},
    thread,
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let dir = std::env::temp_dir().join(format!(
                "HarborWidgetLayout-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create isolated directory: {error}"),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn prefs(locked: bool, scale: u16) -> Prefs {
    Prefs { locked, scale }
}

#[test]
fn contract_defaults_and_open_are_side_effect_free() {
    let dir = Scratch::new();
    assert_eq!(Prefs::default(), prefs(false, 100));
    assert_eq!(SCALES, &[75, 100, 125, 150, 200]);

    let store = Store::open_in(dir.path(), Kind::Clock).unwrap();
    assert_eq!(store.prefs(), Prefs::default());
    assert!(!dir.path().join("clock-v1.json").exists());
    assert!(!dir.path().join(".clock-v1.lock").exists());
    assert_eq!(
        open_in(dir.path(), Kind::Clock).unwrap().prefs(),
        store.prefs()
    );
}

#[test]
fn kinds_have_independent_versioned_sidecars_and_snapshots() {
    let dir = Scratch::new();
    let mut clock = Store::open_in(dir.path(), Kind::Clock).unwrap();
    let mut calendar = Store::open_in(dir.path(), Kind::Calendar).unwrap();

    clock.save(prefs(true, 125)).unwrap();
    calendar.save(prefs(false, 150)).unwrap();

    let clock_bytes = fs::read(dir.path().join("clock-v1.json")).unwrap();
    let calendar_bytes = fs::read(dir.path().join("calendar-v1.json")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Record>(&clock_bytes)
            .unwrap()
            .prefs,
        prefs(true, 125)
    );
    assert_eq!(
        serde_json::from_slice::<Record>(&calendar_bytes)
            .unwrap()
            .prefs,
        prefs(false, 150)
    );
    assert_ne!(clock_bytes, calendar_bytes);
    assert_eq!(
        Store::open_in(dir.path(), Kind::Clock).unwrap().prefs(),
        prefs(true, 125)
    );
    assert_eq!(
        Store::open_in(dir.path(), Kind::Calendar).unwrap().prefs(),
        prefs(false, 150)
    );
}

#[test]
fn invalid_scale_does_not_write_or_mutate_the_open_snapshot() {
    let dir = Scratch::new();
    let mut store = Store::open_in(dir.path(), Kind::Clock).unwrap();
    assert!(store.save(prefs(true, 101)).is_err());
    assert_eq!(store.prefs(), Prefs::default());
    assert!(!dir.path().join("clock-v1.json").exists());

    store.save(prefs(true, 75)).unwrap();
    assert_eq!(store.prefs(), prefs(true, 75));
}

#[test]
fn saving_unchanged_defaults_never_creates_a_file_or_lock() {
    let dir = Scratch::new();
    let mut store = Store::open_in(dir.path(), Kind::Clock).unwrap();
    store.save(Prefs::default()).unwrap();
    assert!(!dir.path().join("clock-v1.json").exists());
    assert!(!dir.path().join(".clock-v1.lock").exists());
}

#[test]
fn saving_unchanged_file_preserves_its_exact_bytes_and_timestamp() {
    let dir = Scratch::new();
    let bytes = b"{\n  \"version\": 1,\n  \"prefs\": {\n    \"locked\": true,\n    \"scale\": 125\n  }\n}\n";
    let path = dir.path().join("clock-v1.json");
    fs::write(&path, bytes).unwrap();

    let mut store = Store::open_in(dir.path(), Kind::Clock).unwrap();
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    store.save(prefs(true, 125)).unwrap();

    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
    assert!(!dir.path().join(".clock-v1.lock").exists());
}

#[test]
fn malformed_unsupported_and_invalid_scale_files_are_rejected_untouched() {
    let dir = Scratch::new();
    let path = dir.path().join("clock-v1.json");
    let unsupported_version = serde_json::to_vec(&Record {
        version: SCHEMA_VERSION + 1,
        prefs: Prefs::default(),
    })
    .unwrap();

    for bytes in [
        b"{".to_vec(),
        unsupported_version,
        b"{\"version\":1,\"prefs\":{\"locked\":false,\"scale\":101}}".to_vec(),
        b"{\"version\":1,\"prefs\":{\"locked\":false,\"scale\":100,\"unexpected\":1}}".to_vec(),
    ] {
        fs::write(&path, &bytes).unwrap();
        assert!(Store::open_in(dir.path(), Kind::Clock).is_err());
        assert!(open_in(dir.path(), Kind::Clock).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!dir.path().join(".clock-v1.lock").exists());
    }
}

#[test]
fn oversized_and_non_file_configuration_is_rejected_untouched() {
    let dir = Scratch::new();
    let path = dir.path().join("clock-v1.json");
    let bytes = vec![b'x'; MAX_SIDECAR_BYTES as usize + 1];
    fs::write(&path, &bytes).unwrap();
    assert!(Store::open_in(dir.path(), Kind::Clock).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);

    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(Store::open_in(dir.path(), Kind::Clock).is_err());
    assert!(path.is_dir());
}

#[test]
fn damaged_file_cannot_be_opened_or_saved_and_original_bytes_remain() {
    let dir = Scratch::new();
    let path = dir.path().join("clock-v1.json");
    let bad_files: &[&[u8]] = &[
        b"{damaged config",
        b"{\"version\":1,\"prefs\":{\"locked\":false,\"scale\":99}}",
    ];

    for bad_bytes in bad_files {
        fs::write(&path, bad_bytes).unwrap();
        assert!(Store::open_in(dir.path(), Kind::Clock).is_err());
        assert!(Store::open_in(dir.path(), Kind::Calendar).is_ok());
        assert_eq!(fs::read(&path).unwrap(), *bad_bytes);
        assert!(!dir.path().join(".clock-v1.lock").exists());
    }
}

#[test]
fn stale_open_instance_cannot_replace_another_writers_change() {
    let dir = Scratch::new();
    let mut first = Store::open_in(dir.path(), Kind::Clock).unwrap();
    let mut stale = Store::open_in(dir.path(), Kind::Clock).unwrap();
    first.save(prefs(true, 125)).unwrap();
    let current_bytes = fs::read(dir.path().join("clock-v1.json")).unwrap();

    assert!(stale.save(prefs(false, 200)).is_err());
    assert_eq!(stale.prefs(), Prefs::default());
    assert_eq!(
        fs::read(dir.path().join("clock-v1.json")).unwrap(),
        current_bytes
    );
}

#[test]
fn busy_writer_lock_returns_promptly_and_does_not_change_preferences_or_file() {
    let dir = Scratch::new();
    let mut initial = Store::open_in(dir.path(), Kind::Clock).unwrap();
    initial.save(prefs(false, 125)).unwrap();
    drop(initial);

    let mut waiting = Store::open_in(dir.path(), Kind::Clock).unwrap();
    let target = dir.path().join("clock-v1.json");
    let original = fs::read(&target).unwrap();
    let held = WriterLock::acquire(&dir.path().join(Kind::Clock.lock_name())).unwrap();
    let started = std::time::Instant::now();

    let error = waiting.save(prefs(true, 150)).unwrap_err();
    assert!(error.contains("正忙"), "busy writer error: {error}");
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(waiting.prefs(), prefs(false, 125));
    assert_eq!(fs::read(&target).unwrap(), original);

    drop(held);
    waiting.save(prefs(true, 150)).unwrap();
    assert_eq!(
        Store::open_in(dir.path(), Kind::Clock).unwrap().prefs(),
        prefs(true, 150)
    );
}

#[test]
fn held_writer_with_a_committed_change_reports_snapshot_conflict() {
    let dir = Scratch::new();
    let mut stale = Store::open_in(dir.path(), Kind::Clock).unwrap();
    let original = stale.prefs();
    let target = dir.path().join(Kind::Clock.file_name());
    let held = WriterLock::acquire(&dir.path().join(Kind::Clock.lock_name())).unwrap();
    let mut committed = serde_json::to_vec_pretty(&Record::new(prefs(true, 125))).unwrap();
    committed.push(b'\n');
    commit_atomic(dir.path(), &target, &committed, None).unwrap();

    let started = std::time::Instant::now();
    let error = stale.save(prefs(false, 200)).unwrap_err();
    assert!(error.contains("更改"), "committed writer must be a conflict: {error}");
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(stale.prefs(), original);
    assert_eq!(fs::read(&target).unwrap(), committed);
    drop(held);
}

#[test]
fn held_writer_that_commits_during_wait_reports_snapshot_conflict() {
    let dir = Scratch::new();
    let mut initial = Store::open_in(dir.path(), Kind::Clock).unwrap();
    initial.save(prefs(false, 125)).unwrap();
    let mut stale = Store::open_in(dir.path(), Kind::Clock).unwrap();
    let target = dir.path().join(Kind::Clock.file_name());
    let original = fs::read(&target).unwrap();
    let held = WriterLock::acquire(&dir.path().join(Kind::Clock.lock_name())).unwrap();
    let gate = Arc::new(Barrier::new(2));
    let worker_gate = Arc::clone(&gate);
    let worker = thread::spawn(move || {
        worker_gate.wait();
        let error = stale.save(prefs(true, 200)).unwrap_err();
        (error, stale.prefs())
    });
    gate.wait();
    thread::sleep(std::time::Duration::from_millis(25));
    let mut committed = serde_json::to_vec_pretty(&Record::new(prefs(true, 150))).unwrap();
    committed.push(b'\n');
    commit_atomic(dir.path(), &target, &committed, Some(&original)).unwrap();

    let (error, cached) = worker.join().unwrap();
    assert!(error.contains("更改"), "change while lock held must be a conflict: {error}");
    assert_eq!(cached, prefs(false, 125));
    assert_eq!(fs::read(&target).unwrap(), committed);
    drop(held);
}

#[test]
fn tampering_after_open_refuses_replacement_and_preserves_tampering() {
    let dir = Scratch::new();
    let mut store = Store::open_in(dir.path(), Kind::Clock).unwrap();
    let path = dir.path().join("clock-v1.json");
    let damaged = b"{tampered config";
    fs::write(&path, damaged).unwrap();

    assert!(store.save(prefs(true, 125)).is_err());
    assert_eq!(fs::read(path).unwrap(), damaged);
    assert_eq!(store.prefs(), Prefs::default());
}

#[test]
fn same_component_writers_serialize_and_exactly_one_stale_write_succeeds() {
    let dir = Scratch::new();
    let barrier = Arc::new(Barrier::new(3));
    let mut workers = Vec::new();

    for scale in [75, 200] {
        let path = dir.path().to_owned();
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            let mut store = Store::open_in(&path, Kind::Clock).unwrap();
            barrier.wait();
            store.save(prefs(true, scale))
        }));
    }

    barrier.wait();
    let results: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
    let stored = Store::open_in(dir.path(), Kind::Clock).unwrap().prefs();
    assert!(stored.locked && [75, 200].contains(&stored.scale));
}

#[test]
fn separate_component_writers_save_concurrently_without_conflict() {
    let dir = Scratch::new();
    let barrier = Arc::new(Barrier::new(3));
    let mut workers = Vec::new();

    for (kind, next) in [
        (Kind::Clock, prefs(true, 125)),
        (Kind::Calendar, prefs(false, 200)),
    ] {
        let path = dir.path().to_owned();
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            let mut store = Store::open_in(&path, kind).unwrap();
            barrier.wait();
            store.save(next)
        }));
    }

    barrier.wait();
    for worker in workers {
        worker.join().unwrap().unwrap();
    }

    assert_eq!(
        Store::open_in(dir.path(), Kind::Clock).unwrap().prefs(),
        prefs(true, 125)
    );
    assert_eq!(
        Store::open_in(dir.path(), Kind::Calendar).unwrap().prefs(),
        prefs(false, 200)
    );
    assert!(dir.path().join(Kind::Clock.lock_name()).is_file());
    assert!(dir.path().join(Kind::Calendar.lock_name()).is_file());
}

#[cfg(windows)]
const PROCESS_TEST_DIRECTORY: &str = "HARBOR_WIDGET_LAYOUT_PROCESS_TEST_DIRECTORY";

#[cfg(windows)]
#[test]
fn separate_process_writer_helper() {
    let Some(directory) = std::env::var_os(PROCESS_TEST_DIRECTORY) else {
        return;
    };
    let directory = PathBuf::from(directory);
    let mut stale = Store::open_in(&directory, Kind::Clock).unwrap();
    fs::write(directory.join("child-ready"), "ready").unwrap();
    while !directory.join("allow-child-commit").is_file() {
        thread::sleep(std::time::Duration::from_millis(5));
    }
    let result = stale.save(prefs(false, 200));
    fs::write(
        directory.join("child-result"),
        if result.is_err() { "stale" } else { "saved" },
    )
    .unwrap();
}

#[cfg(windows)]
#[test]
fn independent_process_writers_cannot_overwrite_a_stale_snapshot() {
    use std::process::{Command, Stdio};

    let dir = Scratch::new();
    let mut initial = Store::open_in(dir.path(), Kind::Clock).unwrap();
    initial.save(prefs(true, 125)).unwrap();

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "store::tests::separate_process_writer_helper",
            "--nocapture",
        ])
        .env(PROCESS_TEST_DIRECTORY, dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let ready = dir.path().join("child-ready");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !ready.is_file() && std::time::Instant::now() < deadline {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child exits before opening its stale snapshot"
        );
        thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        ready.is_file(),
        "child opens its snapshot before the parent writes"
    );

    let mut parent = Store::open_in(dir.path(), Kind::Clock).unwrap();
    parent.save(prefs(true, 150)).unwrap();
    fs::write(dir.path().join("allow-child-commit"), "commit").unwrap();

    assert!(child.wait().unwrap().success());
    assert_eq!(
        fs::read_to_string(dir.path().join("child-result")).unwrap(),
        "stale"
    );
    assert_eq!(
        Store::open_in(dir.path(), Kind::Clock).unwrap().prefs(),
        prefs(true, 150)
    );
}

struct ScopedLocalAppData {
    previous: Option<OsString>,
}

impl ScopedLocalAppData {
    fn set(path: &Path) -> Self {
        let previous = std::env::var_os("LOCALAPPDATA");
        unsafe { std::env::set_var("LOCALAPPDATA", path) };
        Self { previous }
    }
}

impl Drop for ScopedLocalAppData {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => unsafe { std::env::set_var("LOCALAPPDATA", value) },
            None => unsafe { std::env::remove_var("LOCALAPPDATA") },
        }
    }
}

#[test]
fn store_open_uses_localappdata_widget_layout_directory() {
    let local = Scratch::new();
    let _env = ScopedLocalAppData::set(local.path());
    let mut store = Store::open(Kind::Calendar).unwrap();
    store.save(prefs(true, 150)).unwrap();

    assert_eq!(
        Store::open_in(
            &local.path().join("HarborDesk").join("WidgetLayout"),
            Kind::Calendar
        )
        .unwrap()
        .prefs(),
        prefs(true, 150)
    );
}

#[test]
fn legacy_clock_timer_file_remains_untouched() {
    let dir = Scratch::new();
    let legacy = dir.path().join("HarborDesk").join("Clock");
    fs::create_dir_all(&legacy).unwrap();
    let legacy_file = legacy.join("clock-v1.json");
    let legacy_bytes = b"legacy clock timer data";
    fs::write(&legacy_file, legacy_bytes).unwrap();

    let layout_dir = dir.path().join("HarborDesk").join("WidgetLayout");
    let mut store = Store::open_in(&layout_dir, Kind::Clock).unwrap();
    store.save(prefs(true, 125)).unwrap();

    assert_eq!(fs::read(&legacy_file).unwrap(), legacy_bytes);
    assert_eq!(
        Store::open_in(&layout_dir, Kind::Clock).unwrap().prefs(),
        prefs(true, 125)
    );
}

#[cfg(windows)]
#[test]
fn ordinary_long_layout_paths_preserve_create_overwrite_conflict_and_neighbor() {
    use std::os::windows::ffi::OsStrExt;
    let scratch = Scratch::new();
    let mut directory = scratch.path().to_owned();
    while directory.as_os_str().encode_wide().count() < 300 {
        directory.push("ordinary-layout-path-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
    }
    fs::create_dir_all(&directory).unwrap();
    let target = directory.join("clock-v1.json");
    let neighbor = directory.join("untouched-neighbor.json");
    assert!(target.is_absolute());
    assert!(!target.as_os_str().encode_wide().collect::<Vec<_>>().starts_with(&[92,92,63,92]));
    assert!(target.as_os_str().encode_wide().count() > 260);
    fs::write(&neighbor, b"layout neighbor").unwrap();
    let mut first = Store::open_in(&directory, Kind::Clock).unwrap();
    let mut stale = Store::open_in(&directory, Kind::Clock).unwrap();
    first.save(prefs(true, 125)).unwrap();
    let saved = fs::read(&target).unwrap();
    assert!(stale.save(prefs(false, 200)).is_err());
    assert_eq!(fs::read(&target).unwrap(), saved);
    first.save(prefs(false, 200)).unwrap();
    assert_eq!(Store::open_in(&directory, Kind::Clock).unwrap().prefs(), prefs(false,200));
    assert_eq!(fs::read(&neighbor).unwrap(), b"layout neighbor");
}
