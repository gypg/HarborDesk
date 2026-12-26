use super::*;
use crate::storage::{DirectoryGuard, WriterLock, LOCK_FILE, MAX_BYTES};
use std::fs::{self, File, FileTimes};
use std::io;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static NEXT_DIRECTORY: AtomicU32 = AtomicU32::new(0);

struct Scratch {
    path: PathBuf,
    parent: PathBuf,
    name: String,
}

impl Scratch {
    fn new() -> Self {
        let parent = std::env::temp_dir().canonicalize().unwrap();
        loop {
            let name = format!(
                "harbor-dock-appearance-{}-{}",
                std::process::id(),
                NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
            );
            let path = parent.join(&name);
            match fs::create_dir(&path) {
                Ok(()) => return Self { path, parent, name },
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create isolated test directory: {error}"),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

fn reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn remove_test_tree(path: &Path) {
    let metadata = fs::symlink_metadata(path).unwrap();
    if reparse(&metadata) {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x10 != 0 {
                fs::remove_dir(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
        #[cfg(not(windows))]
        fs::remove_file(path).unwrap();
        return;
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            remove_test_tree(&entry.unwrap().path());
        }
        fs::remove_dir(path).unwrap();
    } else {
        if metadata.permissions().readonly() {
            #[cfg(windows)]
            {
                let mut permissions = metadata.permissions();
                permissions.set_readonly(false);
                fs::set_permissions(path, permissions).unwrap();
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
            }
        }
        fs::remove_file(path).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // 删除前核对绝对目标及本次唯一目录；遍历不跟随 junction/symlink。
        assert!(self.path.is_absolute());
        assert_eq!(self.path.parent(), Some(self.parent.as_path()));
        assert_eq!(self.path.file_name().unwrap(), self.name.as_str());
        let metadata = fs::symlink_metadata(&self.path).unwrap();
        assert!(metadata.is_dir() && !reparse(&metadata));
        assert_eq!(self.path.canonicalize().unwrap(), self.path);
        remove_test_tree(&self.path);
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Stamp {
    bytes: Vec<u8>,
    modified: SystemTime,
    identity: u128,
}

fn stamp(path: &Path) -> Stamp {
    let file = File::open(path).unwrap();
    #[cfg(windows)]
    let identity = {
        use std::os::windows::io::AsRawHandle;
        #[repr(C)]
        #[derive(Default)]
        struct Information {
            attributes: u32,
            creation: [u32; 2],
            access: [u32; 2],
            write: [u32; 2],
            volume: u32,
            size_high: u32,
            size_low: u32,
            links: u32,
            index_high: u32,
            index_low: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileInformationByHandle(handle: isize, information: *mut Information) -> i32;
        }
        let mut information = Information::default();
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle() as isize, &mut information) },
            0
        );
        (u128::from(information.volume) << 64)
            | (u128::from(information.index_high) << 32)
            | u128::from(information.index_low)
    };
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata().unwrap();
        (u128::from(metadata.dev()) << 64) | u128::from(metadata.ino())
    };
    #[cfg(not(any(unix, windows)))]
    let identity = 0;
    Stamp {
        bytes: fs::read(path).unwrap(),
        modified: file.metadata().unwrap().modified().unwrap(),
        identity,
    }
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn prefs(preset: Preset) -> Preferences {
    Preferences(preset)
}

#[test]
fn missing_preferences_and_clear_do_not_create_directories() {
    let root = Scratch::new();
    let directory = root.path().join("not-created/Appearance");
    let mut store = Store::open_in(&directory).unwrap();
    assert_eq!(store.prefs(), None);
    assert_eq!(store.read().unwrap(), None);
    store.clear().unwrap();
    store.clear().unwrap();
    assert!(!directory.parent().unwrap().exists());
    assert!(names(root.path()).is_empty());
}

#[test]
fn all_presets_roundtrip_and_explicit_transparent_is_distinct_from_unset() {
    let root = Scratch::new();
    let directory = root.path().join("Appearance");
    let mut store = Store::open_in(&directory).unwrap();
    for (preset, text) in [
        (Preset::Transparent, "transparent"),
        (Preset::Frosted, "frosted"),
        (Preset::Liquid, "liquid"),
        (Preset::Solid, "solid"),
    ] {
        store.save(prefs(preset)).unwrap();
        let bytes = fs::read(directory.join(FILE_NAME)).unwrap();
        assert_eq!(decode(&bytes).unwrap(), Some(prefs(preset)));
        let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(record["version"], 1);
        assert_eq!(record["preset"], text);
        assert_eq!(
            Store::open_in(&directory).unwrap().prefs(),
            Some(prefs(preset))
        );
    }
    store.clear().unwrap();
    assert_eq!(Store::open_in(&directory).unwrap().prefs(), None);
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join(FILE_NAME)).unwrap()).unwrap();
    assert!(record["preset"].is_null());
    store.save(prefs(Preset::Transparent)).unwrap();
    assert_eq!(store.prefs(), Some(prefs(Preset::Transparent)));
}

#[test]
fn same_value_preserves_bytes_timestamp_and_file_identity_without_lock() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    fs::write(&path, b"{ \"version\":1, \"preset\":\"frosted\" }\r\n").unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000)))
        .unwrap();
    let mut store = Store::open_in(root.path()).unwrap();
    let before = stamp(&path);
    store.save(prefs(Preset::Frosted)).unwrap();
    store.save(prefs(Preset::Frosted)).unwrap();
    assert_eq!(stamp(&path), before);
    assert_eq!(names(root.path()), [FILE_NAME]);
}

#[test]
fn repeated_clear_preserves_noncanonical_null_without_lock() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    fs::write(&path, b"{\"preset\": null,\"version\":1}\n").unwrap();
    let before = stamp(&path);
    let mut store = Store::open_in(root.path()).unwrap();
    store.clear().unwrap();
    assert_eq!(store.read().unwrap(), None);
    assert_eq!(stamp(&path), before);
    assert_eq!(names(root.path()), [FILE_NAME]);
}

#[test]
fn clear_changes_only_own_preference_and_keeps_neighbors_and_lock_identity() {
    let root = Scratch::new();
    let directory = root.path().join("Appearance");
    let mut store = Store::open_in(&directory).unwrap();
    store.save(prefs(Preset::Liquid)).unwrap();
    let neighbors = [
        root.path().join("dock-startup-v1.json"),
        directory.join("other-component.json"),
        directory.join("nested/keep.txt"),
    ];
    for path in &neighbors {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"unrelated user bytes").unwrap();
    }
    let stamps: Vec<_> = neighbors.iter().map(|path| stamp(path)).collect();
    let lock = stamp(&directory.join(LOCK_FILE));
    store.clear().unwrap();
    assert_eq!(store.prefs(), None);
    assert_eq!(Store::open_in(&directory).unwrap().prefs(), None);
    for (path, before) in neighbors.iter().zip(stamps) {
        assert_eq!(stamp(path), before);
    }
    assert_eq!(stamp(&directory.join(LOCK_FILE)), lock);
    assert_eq!(
        names(&directory),
        [LOCK_FILE, FILE_NAME, "nested", "other-component.json"]
    );
}

#[test]
fn malformed_current_records_are_rejected_without_writes() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    for bytes in [
        b"{".as_slice(),
        b"\xff\xfe".as_slice(),
        br#"null"#.as_slice(),
        br#"[]"#.as_slice(),
        br#"{}"#.as_slice(),
        br#"{"version":1}"#.as_slice(),
        br#"{"preset":"liquid"}"#.as_slice(),
        br#"{"version":"1","preset":"liquid"}"#.as_slice(),
        br#"{"version":-1,"preset":"liquid"}"#.as_slice(),
        br#"{"version":1,"preset":"unknown"}"#.as_slice(),
        br#"{"version":1,"preset":12}"#.as_slice(),
        br#"{"version":1,"preset":"Frosted"}"#.as_slice(),
        br#"{"version":1,"preset":"liquid","extra":1}"#.as_slice(),
        br#"{"version":1,"version":1,"preset":"liquid"}"#.as_slice(),
        br#"{"version":1,"preset":null,"preset":"liquid"}"#.as_slice(),
        br#"{"version":1,"preset":"liquid"}{}"#.as_slice(),
    ] {
        fs::write(&path, bytes).unwrap();
        let before = stamp(&path);
        assert_eq!(
            Store::open_in(root.path()).unwrap_err(),
            Error::CorruptConfig
        );
        assert_eq!(stamp(&path), before);
        assert_eq!(names(root.path()), [FILE_NAME]);
    }
}

#[test]
fn future_and_old_versions_are_classified_and_preserved() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    for version in [0, 2, u64::MAX] {
        let bytes = format!("{{\"version\":{version},\"new_format\":{{\"material\":[]}}}}");
        fs::write(&path, bytes).unwrap();
        let before = stamp(&path);
        assert_eq!(
            Store::open_in(root.path()).unwrap_err(),
            Error::UnsupportedVersion(version)
        );
        assert_eq!(stamp(&path), before);
        assert_eq!(names(root.path()), [FILE_NAME]);
    }
}

#[test]
fn oversized_and_nonfile_records_are_rejected() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    fs::write(&path, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
    let before = stamp(&path);
    assert_eq!(
        Store::open_in(root.path()).unwrap_err(),
        Error::CorruptConfig
    );
    assert_eq!(stamp(&path), before);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    fs::write(path.join("keep"), b"untouched").unwrap();
    assert_eq!(Store::open_in(root.path()).unwrap_err(), Error::UnsafePath);
    assert_eq!(fs::read(path.join("keep")).unwrap(), b"untouched");
}

#[test]
fn hot_corrupt_future_and_unknown_fields_refuse_save_clear_and_reload_keep_cache() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    for (bytes, expected) in [
        (b"{broken".as_slice(), Error::CorruptConfig),
        (
            br#"{"version":2,"renamed":true}"#.as_slice(),
            Error::UnsupportedVersion(2),
        ),
        (
            br#"{"version":1,"preset":"liquid","unknown":true}"#.as_slice(),
            Error::CorruptConfig,
        ),
    ] {
        fs::write(&path, encode(Some(prefs(Preset::Frosted))).unwrap()).unwrap();
        let mut store = Store::open_in(root.path()).unwrap();
        fs::write(&path, bytes).unwrap();
        let before = stamp(&path);
        assert_eq!(store.save(prefs(Preset::Frosted)), Err(expected.clone()));
        assert_eq!(
            store.save(prefs(Preset::Transparent)),
            Err(expected.clone())
        );
        assert_eq!(store.clear(), Err(expected.clone()));
        assert_eq!(store.read(), Err(expected));
        assert_eq!(store.prefs(), Some(prefs(Preset::Frosted)));
        assert_eq!(stamp(&path), before);
        assert_eq!(names(root.path()), [FILE_NAME]);
    }
}

#[test]
fn stale_save_and_stale_noop_and_clear_conflict_until_explicit_read() {
    let root = Scratch::new();
    let mut first = Store::open_in(root.path()).unwrap();
    let mut second = Store::open_in(root.path()).unwrap();
    first.save(prefs(Preset::Liquid)).unwrap();
    let before = stamp(&root.path().join(FILE_NAME));
    assert_eq!(second.save(prefs(Preset::Frosted)), Err(Error::Conflict));
    assert_eq!(second.clear(), Err(Error::Conflict));
    assert_eq!(second.prefs(), None);
    assert_eq!(stamp(&root.path().join(FILE_NAME)), before);
    assert_eq!(second.read().unwrap(), Some(prefs(Preset::Liquid)));
    second.save(prefs(Preset::Transparent)).unwrap();
    let before = stamp(&root.path().join(FILE_NAME));
    assert_eq!(first.save(prefs(Preset::Liquid)), Err(Error::Conflict));
    assert_eq!(first.clear(), Err(Error::Conflict));
    assert_eq!(stamp(&root.path().join(FILE_NAME)), before);
    first.read().unwrap();
    first.clear().unwrap();
    assert_eq!(first.prefs(), None);
}

#[test]
fn external_format_only_change_is_a_snapshot_conflict() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    fs::write(&path, encode(Some(prefs(Preset::Liquid))).unwrap()).unwrap();
    let mut store = Store::open_in(root.path()).unwrap();
    fs::write(&path, b"{\"preset\":\"liquid\",\"version\":1}\r\n").unwrap();
    let before = stamp(&path);
    assert_eq!(store.save(prefs(Preset::Liquid)), Err(Error::Conflict));
    assert_eq!(store.clear(), Err(Error::Conflict));
    assert_eq!(stamp(&path), before);
    assert_eq!(names(root.path()), [FILE_NAME]);
}

#[test]
fn deleted_file_requires_explicit_reload_before_recreating() {
    let root = Scratch::new();
    let mut store = Store::open_in(root.path()).unwrap();
    store.save(prefs(Preset::Frosted)).unwrap();
    fs::remove_file(root.path().join(FILE_NAME)).unwrap();
    assert_eq!(store.save(prefs(Preset::Frosted)), Err(Error::Conflict));
    assert_eq!(store.clear(), Err(Error::Conflict));
    assert_eq!(store.read().unwrap(), None);
    store.save(prefs(Preset::Liquid)).unwrap();
}

#[test]
fn readonly_preference_allows_read_and_noop_but_refuses_mutation() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    fs::write(&path, encode(Some(prefs(Preset::Transparent))).unwrap()).unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let before = stamp(&path);
    let mut store = Store::open_in(root.path()).unwrap();
    store.save(prefs(Preset::Transparent)).unwrap();
    assert_eq!(store.save(prefs(Preset::Liquid)), Err(Error::ReadOnly));
    assert_eq!(store.clear(), Err(Error::ReadOnly));
    assert_eq!(stamp(&path), before);
    assert_eq!(names(root.path()), [FILE_NAME]);
}

#[test]
fn nonfile_lock_refuses_write_without_touching_preference() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    fs::write(&path, encode(Some(prefs(Preset::Transparent))).unwrap()).unwrap();
    fs::create_dir(root.path().join(LOCK_FILE)).unwrap();
    let before = stamp(&path);
    let mut store = Store::open_in(root.path()).unwrap();
    assert_eq!(store.save(prefs(Preset::Liquid)), Err(Error::UnsafePath));
    assert_eq!(store.clear(), Err(Error::UnsafePath));
    assert_eq!(stamp(&path), before);
    assert_eq!(store.prefs(), Some(prefs(Preset::Transparent)));
}

#[test]
fn readonly_lock_refuses_mutation_and_preserves_lock_and_preference() {
    let root = Scratch::new();
    let path = root.path().join(FILE_NAME);
    let lock = root.path().join(LOCK_FILE);
    fs::write(&path, encode(Some(prefs(Preset::Frosted))).unwrap()).unwrap();
    fs::write(&lock, b"existing lock bytes").unwrap();
    let mut permissions = fs::metadata(&lock).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&lock, permissions).unwrap();
    let before = stamp(&path);
    let before_lock = stamp(&lock);
    let mut store = Store::open_in(root.path()).unwrap();
    assert_eq!(store.save(prefs(Preset::Liquid)), Err(Error::ReadOnly));
    assert_eq!(store.clear(), Err(Error::ReadOnly));
    assert_eq!(store.prefs(), Some(prefs(Preset::Frosted)));
    assert_eq!(stamp(&path), before);
    assert_eq!(stamp(&lock), before_lock);
}

#[test]
fn invalid_directories_are_rejected_before_io() {
    assert_eq!(
        Store::open_in("relative/Appearance").unwrap_err(),
        Error::ProfileDirectoryMustBeAbsolute
    );
    let root = Scratch::new();
    // Windows 的 verbatim PathBuf::join 会规范化 ..，用原始字符串保留坏输入。
    let mut parent_path = root.path().as_os_str().to_os_string();
    #[cfg(windows)]
    parent_path.push(r"\sub\..\Appearance");
    #[cfg(not(windows))]
    parent_path.push("/sub/../Appearance");
    assert_eq!(
        Store::open_in(PathBuf::from(parent_path)).unwrap_err(),
        Error::InvalidProfileDirectory
    );
    assert!(names(root.path()).is_empty());
    fs::write(root.path().join("file"), b"not a directory").unwrap();
    assert_eq!(
        Store::open_in(root.path().join("file/sub")).unwrap_err(),
        Error::UnsafePath
    );
}

#[test]
fn commit_rechecks_snapshot_and_cleans_failed_temporary() {
    let root = Scratch::new();
    let original = encode(Some(prefs(Preset::Transparent))).unwrap();
    let newer = encode(Some(prefs(Preset::Liquid))).unwrap();
    let path = root.path().join(FILE_NAME);
    fs::write(&path, &newer).unwrap();
    let before = stamp(&path);
    let _guard = DirectoryGuard::open(root.path(), true).unwrap();
    let _lock = WriterLock::acquire(root.path()).unwrap();
    assert_eq!(
        storage::commit_atomic(root.path(), &original, Some(&original)),
        Err(Error::Conflict)
    );
    assert_eq!(stamp(&path), before);
    assert_eq!(names(root.path()), [LOCK_FILE, FILE_NAME]);
}

#[test]
fn commit_revalidates_hot_damage_before_replace_and_removes_temporary() {
    let root = Scratch::new();
    let original = encode(Some(prefs(Preset::Transparent))).unwrap();
    let path = root.path().join(FILE_NAME);
    let _guard = DirectoryGuard::open(root.path(), true).unwrap();
    let _lock = WriterLock::acquire(root.path()).unwrap();
    for (bytes, expected) in [
        (b"{damaged".as_slice(), Error::CorruptConfig),
        (
            br#"{"version":2,"new_schema":true}"#.as_slice(),
            Error::UnsupportedVersion(2),
        ),
    ] {
        fs::write(&path, bytes).unwrap();
        let before = stamp(&path);
        assert_eq!(
            storage::commit_atomic(root.path(), &original, None),
            Err(expected)
        );
        assert_eq!(stamp(&path), before);
        assert_eq!(names(root.path()), [LOCK_FILE, FILE_NAME]);
    }
}

#[cfg(windows)]
#[test]
fn windows_blocked_atomic_replace_keeps_old_record_cache_and_cleans_temporary() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = Scratch::new();
    let mut store = Store::open_in(root.path()).unwrap();
    store.save(prefs(Preset::Transparent)).unwrap();
    let path = root.path().join(FILE_NAME);
    let before = stamp(&path);
    let held = File::options()
        .read(true)
        .share_mode(0x1)
        .open(&path)
        .unwrap();
    let started = Instant::now();
    let blocked_result = store.save(prefs(Preset::Liquid));
    eprintln!("APPEARANCE_BLOCKED_RESULT {blocked_result:?} elapsed={:?}", started.elapsed());
    assert!(matches!(blocked_result, Err(Error::Io(_))));
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(store.prefs(), Some(prefs(Preset::Transparent)));
    assert_eq!(stamp(&path), before);
    assert_eq!(names(root.path()), [LOCK_FILE, FILE_NAME]);
    drop(held);
    store.save(prefs(Preset::Liquid)).unwrap();
    assert_eq!(store.prefs(), Some(prefs(Preset::Liquid)));
}

#[test]
fn independent_threads_have_exactly_one_snapshot_winner() {
    let root = Scratch::new();
    let barrier = Arc::new(Barrier::new(3));
    let mut workers = Vec::new();
    for preset in [Preset::Frosted, Preset::Liquid] {
        let directory = root.path().to_owned();
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            let mut store = Store::open_in(directory).unwrap();
            barrier.wait();
            store.save(prefs(preset))
        }));
    }
    barrier.wait();
    let results: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    eprintln!("APPEARANCE_RACE_RESULTS {results:?}");
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| **result == Err(Error::Conflict))
            .count(),
        1
    );
    assert!(matches!(
        Store::open_in(root.path()).unwrap().prefs(),
        Some(Preferences(Preset::Frosted | Preset::Liquid))
    ));
    assert_eq!(names(root.path()), [LOCK_FILE, FILE_NAME]);
}

#[test]
fn concurrent_readers_never_observe_partial_json_during_atomic_replacements() {
    let root = Scratch::new();
    let mut writer = Store::open_in(root.path()).unwrap();
    writer.save(prefs(Preset::Transparent)).unwrap();
    let directory = root.path().to_owned();
    let barrier = Arc::new(Barrier::new(2));
    let done = Arc::new(AtomicBool::new(false));
    let child_done = Arc::clone(&done);
    let child_barrier = Arc::clone(&barrier);
    let reader = thread::spawn(move || {
        child_barrier.wait();
        let mut reads = 0;
        while !child_done.load(Ordering::Acquire) || reads < 100 {
            assert!(Store::open_in(&directory).unwrap().prefs().is_some());
            reads += 1;
        }
        reads
    });
    barrier.wait();
    let result: Result<(), Error> = (|| {
        for index in 0..40 {
            writer.save(prefs(if index % 2 == 0 {
                Preset::Liquid
            } else {
                Preset::Frosted
            }))?;
        }
        Ok(())
    })();
    eprintln!("APPEARANCE_WRITER_RESULT {result:?}");
    done.store(true, Ordering::Release);
    assert!(reader.join().unwrap() >= 100);
    result.unwrap();
    assert_eq!(names(root.path()), [LOCK_FILE, FILE_NAME]);
}

#[cfg(windows)]
#[test]
fn windows_inflight_snapshot_keeps_old_bytes_without_blocking_atomic_replace() {
    use std::io::Read;
    let root = Scratch::new();
    let mut writer = Store::open_in(root.path()).unwrap();
    writer.save(prefs(Preset::Transparent)).unwrap();
    let mut in_flight = storage::open_snapshot_file(&root.path().join(FILE_NAME)).unwrap();

    writer.save(prefs(Preset::Liquid)).unwrap();

    let mut old_bytes = Vec::new();
    in_flight.read_to_end(&mut old_bytes).unwrap();
    assert_eq!(
        decode(&old_bytes).unwrap(),
        Some(prefs(Preset::Transparent))
    );
    assert_eq!(
        Store::open_in(root.path()).unwrap().prefs(),
        Some(prefs(Preset::Liquid))
    );
    assert_eq!(names(root.path()), [LOCK_FILE, FILE_NAME]);
}

#[cfg(windows)]
#[test]
fn windows_snapshot_handle_blocks_in_place_write_but_releases_it_on_close() {
    let root = Scratch::new();
    Store::open_in(root.path())
        .unwrap()
        .save(prefs(Preset::Transparent))
        .unwrap();
    let path = root.path().join(FILE_NAME);
    let before = stamp(&path);
    let in_flight = storage::open_snapshot_file(&path).unwrap();

    let error = File::options()
        .write(true)
        .truncate(true)
        .open(&path)
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(32));
    assert_eq!(stamp(&path), before);

    drop(in_flight);
    let released = File::options().write(true).open(&path).unwrap();
    drop(released);
    assert_eq!(stamp(&path), before);
}

struct TestChild(Option<Child>);

impl TestChild {
    fn spawn(mode: &str, root: &Path, tag: &str) -> Self {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--ignored",
                "--exact",
                "tests::child_process",
                "--nocapture",
            ])
            .env("HARBOR_APPEARANCE_TEST_MODE", mode)
            .env("HARBOR_APPEARANCE_TEST_ROOT", root)
            .env("HARBOR_APPEARANCE_TEST_TAG", tag)
            .env("LOCALAPPDATA", root.join("Local"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Self(Some(command.spawn().unwrap()))
    }

    fn wait_file(&mut self, path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !path.is_file() {
            assert!(
                self.0.as_mut().unwrap().try_wait().unwrap().is_none(),
                "child exited before ready"
            );
            assert!(Instant::now() < deadline, "child ready timeout");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn finish(mut self) -> Output {
        let deadline = Instant::now() + Duration::from_secs(15);
        while self.0.as_mut().unwrap().try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "child exit timeout");
            thread::sleep(Duration::from_millis(5));
        }
        let output = self.0.take().unwrap().wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "child failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }
}

impl Drop for TestChild {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn wait_gate(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !path.is_file() {
        assert!(Instant::now() < deadline, "test gate timeout");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "仅由父测试以隔离进程显式调用"]
fn child_process() {
    let mode = std::env::var("HARBOR_APPEARANCE_TEST_MODE").unwrap();
    let root = PathBuf::from(std::env::var_os("HARBOR_APPEARANCE_TEST_ROOT").unwrap());
    let tag = std::env::var("HARBOR_APPEARANCE_TEST_TAG").unwrap();
    let profile = root.join("Appearance");
    match mode.as_str() {
        "race" => {
            let mut store = Store::open_in(&profile).unwrap();
            fs::write(root.join(format!("{tag}.ready")), b"ready").unwrap();
            wait_gate(&root.join("go"));
            let draft = prefs(if tag == "a" {
                Preset::Frosted
            } else {
                Preset::Liquid
            });
            let result = store.save(draft);
            let outcome = match result {
                Ok(()) => "saved",
                Err(Error::Conflict) => {
                    assert_eq!(store.prefs(), Some(prefs(Preset::Transparent)));
                    "conflict"
                }
                other => panic!("unexpected race result {other:?}"),
            };
            fs::write(root.join(format!("{tag}.result")), outcome).unwrap();
        }
        "hold-lock" => {
            let _guard = DirectoryGuard::open(&profile, false).unwrap();
            let _lock = WriterLock::acquire(&profile).unwrap();
            fs::write(root.join("held.ready"), b"ready").unwrap();
            wait_gate(&root.join("release"));
        }
        "default-path" => {
            let mut store = Store::open().unwrap();
            assert_eq!(store.prefs(), None);
            assert!(!root.join("Local").exists());
            store.save(prefs(Preset::Liquid)).unwrap();
            let mut alternate = Store::open_profile(true).unwrap();
            assert_eq!(alternate.prefs(), None);
            alternate.save(prefs(Preset::Frosted)).unwrap();
            assert_eq!(
                Store::open_profile(true).unwrap().prefs(),
                Some(prefs(Preset::Frosted))
            );
            assert_eq!(Store::open().unwrap().prefs(), Some(prefs(Preset::Liquid)));
            assert!(root
                .join("Local/HarborDesk/Appearance/dock-v1.json")
                .is_file());
        }
        "invalid-env" => {
            std::env::remove_var("LOCALAPPDATA");
            assert_eq!(Store::open().unwrap_err(), Error::MissingLocalAppData);
            std::env::set_var("LOCALAPPDATA", "relative");
            assert_eq!(
                Store::open().unwrap_err(),
                Error::ProfileDirectoryMustBeAbsolute
            );
        }
        other => panic!("unexpected child mode {other}"),
    }
}

#[test]
fn independent_process_race_has_exactly_one_winner() {
    let root = Scratch::new();
    let profile = root.path().join("Appearance");
    Store::open_in(&profile)
        .unwrap()
        .save(prefs(Preset::Transparent))
        .unwrap();
    let mut first = TestChild::spawn("race", root.path(), "a");
    let mut second = TestChild::spawn("race", root.path(), "b");
    first.wait_file(&root.path().join("a.ready"));
    second.wait_file(&root.path().join("b.ready"));
    fs::write(root.path().join("go"), b"go").unwrap();
    first.finish();
    second.finish();
    let mut results = [
        fs::read_to_string(root.path().join("a.result")).unwrap(),
        fs::read_to_string(root.path().join("b.result")).unwrap(),
    ];
    results.sort();
    assert_eq!(results, ["conflict", "saved"]);
    assert!(matches!(
        Store::open_in(&profile).unwrap().prefs(),
        Some(Preferences(Preset::Frosted | Preset::Liquid))
    ));
    assert_eq!(names(&profile), [LOCK_FILE, FILE_NAME]);
}

#[test]
fn cross_process_lock_times_out_and_process_death_releases_it() {
    let root = Scratch::new();
    let profile = root.path().join("Appearance");
    let mut store = Store::open_in(&profile).unwrap();
    store.save(prefs(Preset::Transparent)).unwrap();
    let before = stamp(&profile.join(FILE_NAME));
    let before_lock = stamp(&profile.join(LOCK_FILE));
    let mut child = TestChild::spawn("hold-lock", root.path(), "held");
    child.wait_file(&root.path().join("held.ready"));
    let started = Instant::now();
    assert_eq!(store.save(prefs(Preset::Liquid)), Err(Error::Busy));
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(store.clear(), Err(Error::Busy));
    assert_eq!(store.prefs(), Some(prefs(Preset::Transparent)));
    assert_eq!(stamp(&profile.join(FILE_NAME)), before);
    // 模拟异常退出，证明 OS 释放锁，不依赖删除锁文件。
    drop(child);
    store.save(prefs(Preset::Liquid)).unwrap();
    assert_eq!(stamp(&profile.join(LOCK_FILE)), before_lock);
    assert_eq!(names(&profile), [LOCK_FILE, FILE_NAME]);
}

#[test]
fn separate_profiles_do_not_share_mutex_or_preferences() {
    let root = Scratch::new();
    let first = root.path().join("one");
    let second = root.path().join("two");
    let _first_guard = DirectoryGuard::open(&first, true).unwrap();
    let _held = WriterLock::acquire(&first).unwrap();
    let mut store = Store::open_in(&second).unwrap();
    store.save(prefs(Preset::Frosted)).unwrap();
    store.clear().unwrap();
    assert_eq!(Store::open_in(&first).unwrap().prefs(), None);
    assert_eq!(names(&first), [LOCK_FILE]);
}

#[test]
fn default_path_uses_only_child_localappdata() {
    let root = Scratch::new();
    TestChild::spawn("default-path", root.path(), "env").finish();
    assert_eq!(names(root.path()), ["Local"]);
}

#[test]
fn missing_or_relative_environment_is_rejected_in_isolated_child() {
    let root = Scratch::new();
    TestChild::spawn("invalid-env", root.path(), "env").finish();
    assert!(names(root.path()).is_empty());
}

#[cfg(windows)]
fn directory_link(link: &Path, target: &Path) {
    use std::os::windows::process::CommandExt;
    let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let quote = |path: &Path| path.to_string_lossy().replace('\'', "''");
    let output = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("$ErrorActionPreference='Stop'; $null=New-Item -ItemType Junction -Path '{}' -Target '{}'", quote(link), quote(target)))
        .creation_flags(0x0800_0000)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "create real junction: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(reparse(&fs::symlink_metadata(link).unwrap()));
}

#[cfg(unix)]
fn directory_link(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn reparse_profile_and_ancestor_are_rejected_without_following_target() {
    let root = Scratch::new();
    let target = root.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), b"external bytes").unwrap();
    let before = stamp(&target.join("keep"));
    let link = root.path().join("link");
    let mut opened_before_link = Store::open_in(link.join("new/Appearance")).unwrap();
    directory_link(&link, &target);
    assert_eq!(Store::open_in(&link).unwrap_err(), Error::UnsafePath);
    assert_eq!(
        Store::open_in(link.join("new/Appearance")).unwrap_err(),
        Error::UnsafePath
    );
    assert_eq!(
        opened_before_link.save(prefs(Preset::Liquid)),
        Err(Error::UnsafePath)
    );
    assert_eq!(opened_before_link.clear(), Err(Error::UnsafePath));
    assert_eq!(stamp(&target.join("keep")), before);
    assert_eq!(names(&target), ["keep"]);
}

#[test]
fn reparse_config_and_lock_are_rejected_without_touching_target() {
    let root = Scratch::new();
    let target = root.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), b"external bytes").unwrap();
    let before = stamp(&target.join("keep"));
    for name in [FILE_NAME, LOCK_FILE] {
        let directory = root
            .path()
            .join(if name == FILE_NAME { "config" } else { "lock" });
        fs::create_dir(&directory).unwrap();
        if name == LOCK_FILE {
            fs::write(
                directory.join(FILE_NAME),
                encode(Some(prefs(Preset::Frosted))).unwrap(),
            )
            .unwrap();
        }
        let mut store = Store::open_in(&directory).unwrap();
        directory_link(&directory.join(name), &target);
        if name == FILE_NAME {
            assert_eq!(Store::open_in(&directory).unwrap_err(), Error::UnsafePath);
        }
        assert_eq!(store.save(prefs(Preset::Liquid)), Err(Error::UnsafePath));
        assert_eq!(store.clear(), Err(Error::UnsafePath));
        assert_eq!(stamp(&target.join("keep")), before);
        assert_eq!(names(&target), ["keep"]);
    }
}

#[cfg(windows)]
#[test]
fn ambiguous_win32_directory_names_are_rejected() {
    let root = Scratch::new();
    for name in [
        "Appearance.",
        "Appearance ",
        "space:stream",
        "bad?name",
        "bad|name",
    ] {
        assert_eq!(
            Store::open_in(root.path().join(name)).unwrap_err(),
            Error::InvalidProfileDirectory
        );
    }
    assert!(names(root.path()).is_empty());
}

#[cfg(windows)]
#[test]
fn windows_directory_guard_prevents_ancestor_rename_until_released() {
    let root = Scratch::new();
    let ancestor = root.path().join("ancestor");
    let directory = ancestor.join("Appearance");
    fs::create_dir_all(&directory).unwrap();
    let moved = root.path().join("moved");
    let guard = DirectoryGuard::open(&directory, false).unwrap();
    assert!(fs::rename(&ancestor, &moved).is_err());
    assert!(!moved.exists());
    drop(guard);
    fs::rename(&ancestor, &moved).unwrap();
    assert!(moved.join("Appearance").is_dir());
}

#[test]
fn held_writer_changed_snapshot_is_conflict_after_lock_wait() {
    let root = Scratch::new();
    let mut first = Store::open_in(root.path()).unwrap();
    first.save(prefs(Preset::Transparent)).unwrap();
    let expected = fs::read(root.path().join(FILE_NAME)).unwrap();
    let mut stale = Store::open_in(root.path()).unwrap();
    let directory = root.path().to_owned();
    let ready = Arc::new(Barrier::new(2));
    let child_ready = Arc::clone(&ready);
    let owner = thread::spawn(move || {
        let _directory = DirectoryGuard::open(&directory, true).unwrap();
        let _lock = WriterLock::acquire(&directory).unwrap();
        child_ready.wait();
        thread::sleep(Duration::from_millis(150));
        let bytes = encode(Some(prefs(Preset::Frosted))).unwrap();
        storage::commit_atomic(&directory, &bytes, Some(&expected)).unwrap();
        thread::sleep(Duration::from_millis(500));
    });
    ready.wait();
    let started = Instant::now();
    let result = stale.save(prefs(Preset::Liquid));
    eprintln!("APPEARANCE_HELD_WRITER_RESULT {result:?} elapsed={:?}", started.elapsed());
    owner.join().unwrap();
    assert_eq!(result, Err(Error::Conflict));
    assert_eq!(stale.prefs(), Some(prefs(Preset::Transparent)));
    assert_eq!(Store::open_in(root.path()).unwrap().prefs(), Some(prefs(Preset::Frosted)));
    assert_eq!(names(root.path()), [LOCK_FILE, FILE_NAME]);
}
