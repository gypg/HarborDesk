use super::*;
use crate::profile::{snapshot, validate_date};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Barrier,
    },
    time::{Duration, SystemTime},
};
static SERIAL: AtomicU32 = AtomicU32::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        loop {
            let p = std::env::temp_dir().join(format!(
                "harbor-settings-test-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn root(&self) -> PathBuf {
        self.0.join("本地配置 🛟")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn put(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn paths(root: &Path) -> [PathBuf; 3] {
    let p = Profile::new(root).unwrap();
    [
        p.startup_directory().join(harbor_dock_startup::FILE_NAME),
        p.appearance_directory()
            .join(harbor_dock_appearance::FILE_NAME),
        p.layout_directory(Component::Clock, "")
            .unwrap()
            .join("clock-v1.json"),
    ]
}
fn populate(root: &Path) {
    let mut c = Controller::open_in(root).unwrap();
    c.edit_startup(Mode::Edge).unwrap();
    c.save_startup().unwrap();
    c.edit_appearance(Some(Preset::Liquid)).unwrap();
    c.save_appearance().unwrap();
    c.edit_layout(Prefs {
        locked: true,
        scale: 150,
    })
    .unwrap();
    c.save_layout().unwrap();
}
#[test]
fn open_refresh_cancel_selection_and_unchanged_save_never_create_profile() {
    let t = Temp::new();
    let root = t.root();
    let mut c = Controller::open_in(&root).unwrap();
    assert_eq!(c.startup().draft, Some(Mode::Window));
    assert_eq!(c.appearance().draft, Some(None));
    c.edit_startup(Mode::Edge).unwrap();
    c.cancel_startup();
    c.refresh_startup();
    c.save_startup().unwrap();
    c.edit_appearance(Some(Preset::Liquid)).unwrap();
    c.cancel_appearance();
    c.refresh_appearance();
    c.save_appearance().unwrap();
    for &component in COMPONENTS {
        c.select_layout(component, "2024-02-29").unwrap();
        c.edit_layout(Prefs {
            locked: true,
            scale: 200,
        })
        .unwrap();
        c.cancel_layout();
        c.refresh_layout();
        c.save_layout().unwrap();
    }
    assert!(!root.exists());
}
#[test]
fn writes_are_readable_by_the_existing_v1_product_apis() {
    let t = Temp::new();
    let root = t.root();
    populate(&root);
    let p = Profile::new(&root).unwrap();
    assert_eq!(
        harbor_dock_startup::Store::open_in(p.startup_directory())
            .unwrap()
            .read()
            .unwrap(),
        Mode::Edge
    );
    assert_eq!(
        harbor_dock_appearance::Store::open_in(p.appearance_directory())
            .unwrap()
            .prefs(),
        Some(harbor_dock_appearance::Preferences(Preset::Liquid))
    );
    assert_eq!(
        harbor_widget_layout::Store::open_in(
            &p.layout_directory(Component::Clock, "").unwrap(),
            harbor_widget_layout::Kind::Clock
        )
        .unwrap()
        .prefs(),
        Prefs {
            locked: true,
            scale: 150
        }
    );
    let raw = fs::read_to_string(&paths(&root)[1]).unwrap();
    assert!(raw.contains("\"version\": 1"));
    assert!(!raw.contains("settings-panel"));
}
#[test]
fn previous_product_writes_are_loaded_and_clear_uses_existing_null_format() {
    let t = Temp::new();
    let root = t.root();
    let p = Profile::new(&root).unwrap();
    harbor_dock_startup::Store::open_in(p.startup_directory())
        .unwrap()
        .set(Mode::Edge)
        .unwrap();
    harbor_dock_appearance::Store::open_in(p.appearance_directory())
        .unwrap()
        .save(harbor_dock_appearance::Preferences(Preset::Frosted))
        .unwrap();
    let mut c = Controller::open_in(&root).unwrap();
    assert_eq!(c.startup().draft, Some(Mode::Edge));
    assert_eq!(c.appearance().draft, Some(Some(Preset::Frosted)));
    c.edit_appearance(None).unwrap();
    c.save_appearance().unwrap();
    assert_eq!(
        harbor_dock_appearance::Store::open_in(p.appearance_directory())
            .unwrap()
            .prefs(),
        None
    );
    assert!(fs::read_to_string(&paths(&root)[1])
        .unwrap()
        .contains("\"preset\": null"));
    assert_eq!(c.startup().saved, Some(Mode::Edge));
}
#[test]
fn layout_paths_match_real_window_scopes_and_all_five_scales_roundtrip() {
    let t = Temp::new();
    let root = t.root();
    let p = Profile::new(&root).unwrap();
    let desk = root.join("HarborDesk");
    let expected = [
        (Component::Clock, "WidgetLayout"),
        (Component::Calendar, "WidgetLayout"),
        (Component::CountdownDays, "WidgetLayout"),
        (Component::Pomodoro, "WidgetLayout"),
        (Component::TodoAll, "Todo/WidgetLayout/TodoAll"),
        (Component::TodoToday, "Todo/WidgetLayout/TodoToday"),
        (Component::TodoDate, "Todo/WidgetLayout/TodoDate-2024-02-29"),
        (Component::Almanac, "Almanac/WidgetLayout"),
        (
            Component::AlmanacDate,
            "Almanac/DateInstances/2024-02-29/WidgetLayout",
        ),
        (Component::Moments, "Moments/WidgetLayout"),
        (
            Component::TaskSeries,
            "TaskSeries/Date/2024-02-29/WidgetLayout",
        ),
        (Component::Subtasks, "WidgetLayout"),
    ];
    assert_eq!(expected.len(), COMPONENTS.len());
    let mut c = Controller::open_in(&root).unwrap();
    for (component, suffix) in expected {
        let dir = p.layout_directory(component, "2024-02-29").unwrap();
        assert_eq!(dir, desk.join(suffix));
        c.select_layout(component, "2024-02-29").unwrap();
        for &scale in SCALES {
            let prefs = Prefs {
                locked: scale != 100,
                scale,
            };
            c.edit_layout(prefs).unwrap();
            c.save_layout().unwrap();
            assert_eq!(
                harbor_widget_layout::Store::open_in(&dir, component.kind())
                    .unwrap()
                    .prefs(),
                prefs
            );
        }
    }
}
#[test]
fn exact_date_validation_and_invalid_retarget_keep_the_draft() {
    for date in ["2024-02-29", "2000-02-29", "0001-01-01", "9999-12-31"] {
        validate_date(date).unwrap();
    }
    for date in [
        "1900-02-29",
        "2023-02-29",
        "0000-01-01",
        "2024-13-01",
        "2024-00-01",
        "2024-01-00",
        "2024-4-02",
        "2024-04-31",
        "../2024-01",
        "２０２４-01-01",
        "2024-01-01/..",
    ] {
        assert!(validate_date(date).is_err(), "{date}");
    }
    let t = Temp::new();
    let mut c = Controller::open_in(&t.root()).unwrap();
    c.edit_layout(Prefs {
        locked: true,
        scale: 75,
    })
    .unwrap();
    assert!(c.select_layout(Component::TodoDate, "2023-02-29").is_err());
    assert_eq!(c.component(), Component::Clock);
    assert!(c.layout().dirty());
    assert!(c
        .edit_layout(Prefs {
            locked: false,
            scale: 80
        })
        .is_err());
}
#[test]
fn old_future_and_damaged_groups_are_read_only_and_preserve_exact_bytes() {
    let cases: [[&[u8]; 3]; 4] = [
        [
            br#"{"version":0,"mode":"window"}"#,
            br#"{"version":0,"preset":"liquid"}"#,
            br#"{"version":0,"prefs":{"locked":true,"scale":100}}"#,
        ],
        [
            br#"{"version":99,"mode":"edge"}"#,
            br#"{"version":99,"unknown":true}"#,
            br#"{"version":99,"prefs":{"locked":true,"scale":100}}"#,
        ],
        [
            b"broken startup\x00",
            b"broken material\x00",
            b"broken layout\x00",
        ],
        [
            br#"{"version":1,"mode":"window","extra":1}"#,
            br#"{"version":1}"#,
            br#"{"version":1,"prefs":{"locked":false,"scale":77}}"#,
        ],
    ];
    for docs in cases {
        let t = Temp::new();
        let root = t.root();
        let ps = paths(&root);
        for (p, b) in ps.iter().zip(docs) {
            put(p, b);
        }
        let mut c = Controller::open_in(&root).unwrap();
        assert!(c.startup().read_only && c.appearance().read_only && c.layout().read_only);
        assert!(c.edit_startup(Mode::Edge).is_err());
        assert!(c.edit_appearance(None).is_err());
        assert!(c.edit_layout(Prefs::default()).is_err());
        assert!(c.save_startup().is_err());
        assert!(c.save_appearance().is_err());
        assert!(c.save_layout().is_err());
        c.refresh_startup();
        c.refresh_appearance();
        c.refresh_layout();
        c.cancel_startup();
        c.cancel_appearance();
        c.cancel_layout();
        for (p, b) in ps.iter().zip(docs) {
            assert_eq!(fs::read(p).unwrap(), b);
        }
    }
}
#[test]
fn external_damage_or_future_change_blocks_stale_saves_then_refresh_recovers() {
    for bad in [b"bad".as_slice(), br#"{"version":88}"#.as_slice()] {
        let t = Temp::new();
        let root = t.root();
        populate(&root);
        let ps = paths(&root);
        let originals = ps.iter().map(|p| fs::read(p).unwrap()).collect::<Vec<_>>();
        let mut c = Controller::open_in(&root).unwrap();
        c.edit_startup(Mode::Window).unwrap();
        c.edit_appearance(Some(Preset::Transparent)).unwrap();
        c.edit_layout(Prefs::default()).unwrap();
        for p in &ps {
            fs::write(p, bad).unwrap();
        }
        assert!(c.save_startup().is_err());
        assert!(c.save_appearance().is_err());
        assert!(c.save_layout().is_err());
        assert!(c.startup().read_only && c.appearance().read_only && c.layout().read_only);
        for (p, bytes) in ps.iter().zip(originals) {
            assert_eq!(fs::read(p).unwrap(), bad);
            fs::write(p, bytes).unwrap();
        }
        c.refresh_startup();
        c.refresh_appearance();
        c.refresh_layout();
        c.edit_startup(Mode::Window).unwrap();
        c.save_startup().unwrap();
        c.edit_appearance(None).unwrap();
        c.save_appearance().unwrap();
        c.edit_layout(Prefs::default()).unwrap();
        c.save_layout().unwrap();
    }
}
#[test]
fn valid_external_change_and_even_whitespace_conflict_refresh_only_one_group() {
    let t = Temp::new();
    let root = t.root();
    populate(&root);
    let ps = paths(&root);
    let mut c = Controller::open_in(&root).unwrap();
    c.edit_startup(Mode::Window).unwrap();
    c.edit_appearance(Some(Preset::Frosted)).unwrap();
    c.edit_layout(Prefs {
        locked: false,
        scale: 200,
    })
    .unwrap();
    let mut bytes = fs::read(&ps[0]).unwrap();
    bytes.push(b' ');
    fs::write(&ps[0], &bytes).unwrap();
    assert!(c.save_startup().is_err());
    assert!(c.startup().notice.contains("外部"));
    assert_eq!(fs::read(&ps[0]).unwrap(), bytes);
    assert!(c.appearance().dirty() && c.layout().dirty());
    c.save_appearance().unwrap();
    c.save_layout().unwrap();
    assert_eq!(c.appearance().saved, Some(Some(Preset::Frosted)));
}
#[test]
fn stale_noop_saves_also_check_external_bytes() {
    let t = Temp::new();
    let root = t.root();
    populate(&root);
    let mut c = Controller::open_in(&root).unwrap();
    let ps = paths(&root);
    for p in &ps {
        let mut bytes = fs::read(p).unwrap();
        bytes.push(b' ');
        fs::write(p, bytes).unwrap();
    }
    assert!(c.save_startup().is_err());
    assert!(c.save_appearance().is_err());
    assert!(c.save_layout().is_err());
}

#[test]
fn actual_legacy_api_writers_are_detected_before_each_group_save() {
    let t = Temp::new();
    let root = t.root();
    let profile = Profile::new(&root).unwrap();
    let mut c = Controller::open_in(&root).unwrap();
    c.edit_startup(Mode::Edge).unwrap();
    c.edit_appearance(Some(Preset::Transparent)).unwrap();
    c.edit_layout(Prefs {
        locked: true,
        scale: 125,
    })
    .unwrap();
    harbor_dock_startup::Store::open_in(profile.startup_directory())
        .unwrap()
        .set(Mode::Edge)
        .unwrap();
    harbor_dock_appearance::Store::open_in(profile.appearance_directory())
        .unwrap()
        .save(harbor_dock_appearance::Preferences(Preset::Liquid))
        .unwrap();
    harbor_widget_layout::Store::open_in(
        &profile.layout_directory(Component::Clock, "").unwrap(),
        Component::Clock.kind(),
    )
    .unwrap()
    .save(Prefs {
        locked: false,
        scale: 200,
    })
    .unwrap();
    let files = paths(&root);
    let expected = files
        .iter()
        .map(|p| fs::read(p).unwrap())
        .collect::<Vec<_>>();
    assert!(c.save_startup().is_err());
    assert!(c.appearance().dirty() && c.layout().dirty());
    assert!(c.save_appearance().is_err());
    assert!(c.layout().dirty());
    assert!(c.save_layout().is_err());
    for (file, bytes) in files.iter().zip(expected) {
        assert_eq!(fs::read(file).unwrap(), bytes);
    }
    assert_eq!(c.startup().saved, Some(Mode::Edge));
    assert_eq!(c.appearance().saved, Some(Some(Preset::Liquid)));
    assert_eq!(
        c.layout().saved,
        Some(Prefs {
            locked: false,
            scale: 200
        })
    );
}
#[test]
fn unchanged_saves_preserve_bytes_and_old_mtime() {
    let t = Temp::new();
    let root = t.root();
    populate(&root);
    let ps = paths(&root);
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    for p in &ps {
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(time))
            .unwrap();
    }
    let before = ps
        .iter()
        .map(|p| {
            (
                fs::read(p).unwrap(),
                fs::metadata(p).unwrap().modified().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let mut c = Controller::open_in(&root).unwrap();
    c.save_startup().unwrap();
    c.save_appearance().unwrap();
    c.save_layout().unwrap();
    for (p, (bytes, modified)) in ps.iter().zip(before) {
        assert_eq!(fs::read(p).unwrap(), bytes);
        assert_eq!(fs::metadata(p).unwrap().modified().unwrap(), modified);
    }
}
#[test]
fn corrupt_single_group_does_not_block_other_two() {
    let t = Temp::new();
    let root = t.root();
    let ps = paths(&root);
    put(&ps[1], b"keep me");
    let mut c = Controller::open_in(&root).unwrap();
    c.edit_startup(Mode::Edge).unwrap();
    c.save_startup().unwrap();
    c.edit_layout(Prefs {
        locked: true,
        scale: 125,
    })
    .unwrap();
    c.save_layout().unwrap();
    assert!(c.appearance().read_only);
    assert_eq!(fs::read(&ps[1]).unwrap(), b"keep me");
}
#[test]
fn cancel_and_layout_target_change_do_not_touch_other_drafts_or_files() {
    let t = Temp::new();
    let root = t.root();
    let mut c = Controller::open_in(&root).unwrap();
    c.edit_startup(Mode::Edge).unwrap();
    c.edit_appearance(Some(Preset::Transparent)).unwrap();
    c.edit_layout(Prefs {
        locked: true,
        scale: 200,
    })
    .unwrap();
    c.select_layout(Component::Calendar, "").unwrap();
    assert!(!c.layout().dirty());
    assert!(c.startup().dirty() && c.appearance().dirty());
    c.cancel_startup();
    assert!(c.appearance().dirty());
    assert!(!root.exists());
}
#[test]
fn profiles_and_dated_windows_remain_independent() {
    let t = Temp::new();
    let a = t.root();
    let b = t.0.join("second");
    populate(&a);
    let c = Controller::open_in(&b).unwrap();
    assert_eq!(c.startup().saved, Some(Mode::Window));
    assert!(!b.exists());
    let mut c = Controller::open_in(&a).unwrap();
    c.select_layout(Component::TodoDate, "2024-02-29").unwrap();
    c.edit_layout(Prefs {
        locked: true,
        scale: 75,
    })
    .unwrap();
    c.save_layout().unwrap();
    c.select_layout(Component::TodoDate, "2024-03-01").unwrap();
    assert_eq!(c.layout().saved, Some(Prefs::default()));
}
#[test]
fn oversized_or_non_file_config_is_read_only() {
    let t = Temp::new();
    let root = t.root();
    let ps = paths(&root);
    put(&ps[0], &vec![b'x'; 4097]);
    fs::create_dir_all(&ps[1]).unwrap();
    let c = Controller::open_in(&root).unwrap();
    assert!(c.startup().read_only && c.appearance().read_only);
    assert!(!c.layout().read_only);
}
#[test]
fn panel_startup_lock_has_bounded_wait_and_keeps_conflicting_file() {
    let t = Temp::new();
    let root = t.root();
    populate(&root);
    let p = Profile::new(&root).unwrap();
    let ps = paths(&root);
    let bytes = fs::read(&ps[0]).unwrap();
    let mut c = Controller::open_in(&root).unwrap();
    c.edit_startup(Mode::Window).unwrap();
    let _lock = crate::profile::PanelLock::acquire(&p.startup_directory()).unwrap();
    let start = std::time::Instant::now();
    assert!(c.save_startup().is_err());
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_eq!(fs::read(&ps[0]).unwrap(), bytes);
}
#[test]
fn independent_groups_can_save_concurrently() {
    let t = Temp::new();
    let root = t.root();
    let gate = Arc::new(Barrier::new(3));
    let threads = (0..3)
        .map(|group| {
            let root = root.clone();
            let gate = gate.clone();
            std::thread::spawn(move || {
                let mut c = Controller::open_in(&root).unwrap();
                gate.wait();
                match group {
                    0 => {
                        c.edit_startup(Mode::Edge).unwrap();
                        c.save_startup()
                    }
                    1 => {
                        c.edit_appearance(Some(Preset::Frosted)).unwrap();
                        c.save_appearance()
                    }
                    _ => {
                        c.edit_layout(Prefs {
                            locked: true,
                            scale: 75,
                        })
                        .unwrap();
                        c.save_layout()
                    }
                }
                .unwrap();
            })
        })
        .collect::<Vec<_>>();
    for t in threads {
        t.join().unwrap();
    }
    let c = Controller::open_in(&root).unwrap();
    assert_eq!(c.startup().saved, Some(Mode::Edge));
    assert_eq!(c.appearance().saved, Some(Some(Preset::Frosted)));
    assert_eq!(c.layout().saved.unwrap().scale, 75);
}
#[test]
fn two_processes_use_the_same_profile_without_losing_conflicts() {
    for group in ["startup", "appearance", "layout"] {
        let t = Temp::new();
        let root = t.root();
        let executable = std::env::current_exe().unwrap();
        let logs = std::env::var_os("HARBOR_BATCH_STAGE_DIRECTORY")
            .map(PathBuf::from)
            .unwrap_or_else(|| t.0.clone())
            .join(format!(
                "settings-writers-{}-{}-{group}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        fs::create_dir(&logs).unwrap();
        let mut children = (0..2)
            .map(|n| {
                std::process::Command::new(&executable)
                    .args(["--exact", "tests::writer_child", "--ignored", "--nocapture"])
                    .env("HARBOR_SETTINGS_TEST_ROOT", &root)
                    .env("HARBOR_SETTINGS_TEST_SYNC", &t.0)
                    .env("HARBOR_SETTINGS_TEST_GROUP", group)
                    .env("HARBOR_SETTINGS_TEST_NUMBER", n.to_string())
                    .stdout(fs::File::create(logs.join(format!("writer{n}.stdout.log"))).unwrap())
                    .stderr(fs::File::create(logs.join(format!("writer{n}.stderr.log"))).unwrap())
                    .spawn()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !(t.0.join("ready0").exists() && t.0.join("ready1").exists()) {
            if std::time::Instant::now() > deadline {
                for c in &mut children {
                    let _ = c.kill();
                }
                panic!("child did not stage draft");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        fs::write(t.0.join("go"), b"go").unwrap();
        let mut statuses = Vec::new();
        for (n, child) in children.iter_mut().enumerate() {
            while child.try_wait().unwrap().is_none() {
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    panic!("writer timeout");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let status = child.wait().unwrap();
            let stdout = fs::read_to_string(logs.join(format!("writer{n}.stdout.log"))).unwrap();
            let stderr = fs::read_to_string(logs.join(format!("writer{n}.stderr.log"))).unwrap();
            println!("{group} writer{n}: {status}\nstdout:\n{stdout}\nstderr:\n{stderr}");
            fs::write(logs.join(format!("writer{n}.exit.txt")), status.to_string()).unwrap();
            if let Ok(result) = fs::read(t.0.join(format!("result{n}"))) {
                fs::write(logs.join(format!("writer{n}.result.txt")), result).unwrap();
            }
            statuses.push(status);
        }
        assert!(
            statuses.iter().all(|status| status.success()),
            "{group}: writer exits {statuses:?}; child logs: {}",
            logs.display()
        );
        let results = (0..2)
            .map(|i| fs::read_to_string(t.0.join(format!("result{i}"))).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            results.iter().filter(|s| s.as_str() == "saved").count(),
            1,
            "{group}: {results:?}"
        );
        assert_eq!(
            results.iter().filter(|s| s.as_str() == "conflict").count(),
            1
        );
        let c = Controller::open_in(&root).unwrap();
        assert!(!c.startup().read_only && !c.appearance().read_only && !c.layout().read_only);
    }
}
#[test]
#[ignore = "subprocess fixture, started by two_processes_use_the_same_profile_without_losing_conflicts"]
fn writer_child() {
    let root = PathBuf::from(std::env::var_os("HARBOR_SETTINGS_TEST_ROOT").unwrap());
    let sync = PathBuf::from(std::env::var_os("HARBOR_SETTINGS_TEST_SYNC").unwrap());
    let n = std::env::var("HARBOR_SETTINGS_TEST_NUMBER").unwrap();
    let group = std::env::var("HARBOR_SETTINGS_TEST_GROUP").unwrap();
    let mut c = Controller::open_in(&root).unwrap();
    match group.as_str() {
        "startup" => c.edit_startup(Mode::Edge),
        "appearance" => c.edit_appearance(Some(Preset::Liquid)),
        _ => c.edit_layout(Prefs {
            locked: true,
            scale: 200,
        }),
    }
    .unwrap();
    fs::write(sync.join(format!("ready{n}")), b"ready").unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while !sync.join("go").exists() {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
    let result = match group.as_str() {
        "startup" => c.save_startup(),
        "appearance" => c.save_appearance(),
        _ => c.save_layout(),
    };
    let message = if result.is_ok() {
        "saved"
    } else {
        let error = result.unwrap_err();
        assert!(error.contains("更改"), "{group} writer{n}: {error}");
        "conflict"
    };
    fs::write(sync.join(format!("result{n}")), message).unwrap();
}
#[test]
fn snapshot_detects_metadata_read_only() {
    let t = Temp::new();
    let root = t.root();
    populate(&root);
    let path = paths(&root)[2].clone();
    let original = fs::metadata(&path).unwrap().permissions();
    let mut ro = original.clone();
    ro.set_readonly(true);
    fs::set_permissions(&path, ro).unwrap();
    assert!(snapshot(&path).unwrap().read_only);
    let mut c = Controller::open_in(&root).unwrap();
    assert!(c.layout().read_only);
    assert!(c.edit_layout(Prefs::default()).is_err());
    fs::set_permissions(path, original).unwrap();
}
#[test]
fn relative_and_nonlocal_profile_paths_are_rejected_before_open() {
    assert!(Controller::open_in(Path::new("relative")).is_err());
    #[cfg(windows)]
    for p in [
        r"\\server\share\profile",
        r"\\?\UNC\server\share",
        r"\\.\C:\profile",
        r"C:\bad:stream",
        r"C:\profile\..\other",
    ] {
        assert!(Controller::open_in(Path::new(p)).is_err(), "{p}");
    }
}
