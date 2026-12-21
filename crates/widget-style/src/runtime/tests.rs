use super::*;
use std::{fs, process::Command};

pub(crate) struct Fixture(pub PathBuf);
impl Fixture {
    pub(crate) fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "d08-style-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::env::var_os("HARBOR_D08_EVIDENCE").is_none() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn old_calendar_countdown_schema_roundtrips_with_default_fields() {
    for kind in [Kind::Calendar, Kind::CountdownDays] {
        let f = Fixture::new();
        let mut value = serde_json::to_value(Preferences::defaults(kind)).unwrap();
        for name in ["locked", "scale", "theme"] {
            value.as_object_mut().unwrap().remove(name);
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(f.0.join(crate::FILE_NAME), &bytes).unwrap();
        let mut store = Store::open_in(&f.0, kind).unwrap();
        assert_eq!(
            (
                store.preferences().locked,
                store.preferences().scale,
                store.preferences().theme
            ),
            (false, 100, 0)
        );
        let next = store.preferences().clone();
        assert!(!store.save(&next).unwrap());
        assert_eq!(fs::read(f.0.join(crate::FILE_NAME)).unwrap(), bytes);
    }
}

#[test]
fn identity_validation_and_missing_restore_never_create_files() {
    let f = Fixture::new();
    for key in ["", ".", "..", "a/b", "a\\b", "a:b", "空"] {
        assert!(Identity::new(&f.0, Kind::Clock, key).is_err());
    }
    assert!(Identity::new(Path::new("relative"), Kind::Clock, "primary").is_err());
    let identity = Identity::new(&f.0, Kind::Clock, "primary").unwrap();
    assert!(!should_restore(&identity).unwrap());
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 0);
}

#[test]
fn components_instances_themes_restart_and_neighbor_bytes_stay_independent() {
    let f = Fixture::new();
    let legacy = f.0.join("clock-appearance-v1.json");
    fs::write(&legacy, b"original future/legacy bytes\r\n").unwrap();
    for (i, kind) in [
        Kind::Clock,
        Kind::Almanac,
        Kind::Pomodoro,
        Kind::Subtasks,
        Kind::TaskSeries,
        Kind::Moments,
        Kind::TodoAll,
        Kind::TodoToday,
        Kind::TodoDate,
    ]
    .into_iter()
    .enumerate()
    {
        for slot in 0..2 {
            let id = Identity::new(&f.0, kind, &format!("slot-{slot}")).unwrap();
            let mut store = id.open().unwrap();
            let mut next = Seed::default().preferences(kind).unwrap();
            next.enabled = slot == 1;
            next.locked = slot == 0;
            next.scale = 150;
            next.theme = slot;
            next.appearances[slot].panel_color = (i * 100 + slot) as u32;
            store.save(&next).unwrap();
            assert_eq!(id.open().unwrap().preferences(), &next);
            assert_eq!(should_restore(&id).unwrap(), slot == 1);
        }
    }
    assert_eq!(
        fs::read(legacy).unwrap(),
        b"original future/legacy bytes\r\n"
    );
}

#[test]
fn invalid_scale_theme_and_corrupt_bytes_reject_without_replacement() {
    let f = Fixture::new();
    let id = Identity::new(&f.0, Kind::Clock, "one").unwrap();
    let mut store = id.open().unwrap();
    let original = store.preferences().clone();
    for scale in [0, 49, 75, 125, 301] {
        let mut next = original.clone();
        next.scale = scale;
        assert!(store.save(&next).is_err());
    }
    let mut next = original.clone();
    next.theme = 3;
    assert!(store.save(&next).is_err());
    fs::create_dir_all(id.style_directory()).unwrap();
    let path = id.style_directory().join(crate::FILE_NAME);
    fs::write(&path, b"{broken").unwrap();
    assert!(id.open().is_err());
    assert!(store.save(&original).is_err());
    assert_eq!(fs::read(path).unwrap(), b"{broken");
}

#[cfg(windows)]
#[test]
fn ordinary_long_instance_path_creates_overwrites_and_preserves_neighbor() {
    use std::os::windows::ffi::OsStrExt;
    let f = Fixture::new();
    let mut directory = f.0.clone();
    while directory.as_os_str().encode_wide().count() < 310 {
        directory.push("style-instance-ordinary-long-path-xxxxxxxxxxxxxxxxxxxxxxxx");
    }
    let id = Identity::new(&directory, Kind::Subtasks, "parent-identity").unwrap();
    assert!(id.style_directory().as_os_str().encode_wide().count() > 260);
    assert!(!id.style_directory().to_string_lossy().starts_with(r"\\?\"));
    let mut store = id.open().unwrap();
    let mut next = store.preferences().clone();
    next.enabled = true;
    store.save(&next).unwrap();
    let neighbor = id.style_directory().join("original-neighbor.json");
    fs::write(&neighbor, b"original neighbor\r\n").unwrap();
    next.scale = 125;
    next.locked = true;
    next.theme = 2;
    store.save(&next).unwrap();
    assert_eq!(id.open().unwrap().preferences(), &next);
    assert_eq!(fs::read(neighbor).unwrap(), b"original neighbor\r\n");
    assert!(fs::read_dir(id.style_directory()).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .ends_with(".tmp")));
}

// Executes only when explicitly launched by the parent below. Both children
// open the same missing snapshot before the common ready gate is released.
#[test]
fn d08_writer_child() {
    let Some(dir) = std::env::var_os("HARBOR_D08_WRITER_ROOT") else {
        return;
    };
    let tag = std::env::var("HARBOR_D08_WRITER_TAG").unwrap();
    let dir = PathBuf::from(dir);
    let id = Identity::new(&dir, Kind::Pomodoro, "shared").unwrap();
    let mut store = id.open().unwrap();
    fs::write(dir.join(format!("{tag}.ready")), b"opened").unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !dir.join("go").exists() {
        assert!(std::time::Instant::now() < until, "D08 writer gate timeout");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let mut next = store.preferences().clone();
    next.enabled = true;
    next.locked = tag == "a";
    next.scale = if tag == "a" { 125 } else { 150 };
    let result = match store.save(&next) {
        Ok(true) => "saved",
        Err(_) => "conflict",
        Ok(false) => panic!("missing sidecar was not persisted"),
    };
    fs::write(dir.join(format!("{tag}.result")), result).unwrap();
    println!("D08 writer {tag}: {result}");
}

#[test]
fn two_real_processes_open_same_style_snapshot_one_saved_one_conflict() {
    let f = Fixture::new();
    let mut children = Vec::new();
    for tag in ["a", "b"] {
        let stdout = fs::File::create(f.0.join(format!("{tag}.stdout"))).unwrap();
        let stderr = fs::File::create(f.0.join(format!("{tag}.stderr"))).unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runtime::tests::d08_writer_child",
                "--nocapture",
                "--test-threads=2",
            ])
            .env("HARBOR_D08_WRITER_ROOT", &f.0)
            .env("HARBOR_D08_WRITER_TAG", tag)
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .unwrap();
        children.push((tag, child));
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !["a", "b"]
        .iter()
        .all(|tag| f.0.join(format!("{tag}.ready")).exists())
    {
        assert!(
            std::time::Instant::now() < until,
            "D08 process ready timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    fs::write(f.0.join("go"), b"go").unwrap();
    for (tag, mut child) in children {
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "{tag} exited {status}");
                break;
            }
            assert!(
                std::time::Instant::now() < until,
                "D08 process completion timeout"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    let mut outcomes: Vec<_> = ["a", "b"]
        .iter()
        .map(|tag| fs::read_to_string(f.0.join(format!("{tag}.result"))).unwrap())
        .collect();
    outcomes.sort();
    assert_eq!(outcomes, ["conflict", "saved"]);
    if let Some(output) = std::env::var_os("HARBOR_D08_EVIDENCE") {
        let output = PathBuf::from(output).join("two-process");
        fs::create_dir_all(&output).unwrap();
        for tag in ["a", "b"] {
            for ext in ["stdout", "stderr", "result"] {
                fs::copy(
                    f.0.join(format!("{tag}.{ext}")),
                    output.join(format!("{tag}.{ext}")),
                )
                .unwrap();
            }
        }
    }
}
