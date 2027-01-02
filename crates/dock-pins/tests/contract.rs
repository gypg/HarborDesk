#![cfg(windows)]
use harbor_dock_pins::{store, Builtin, Key, Layout, Program, MAX_PINS};
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::Com::*,
        UI::Shell::{IShellLinkW, ShellLink},
    },
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "harbor-pin-tests-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn exe(&self, n: &str) -> PathBuf {
        let p = self.0.join(n);
        fs::write(&p, b"fixture, never launched").unwrap();
        p
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let p = fs::canonicalize(&self.0).unwrap();
        assert_eq!(
            p.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(p
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("harbor-pin-tests-"));
        let _ = fs::remove_dir_all(p);
    }
}

fn write_link(path: &Path, exe: &Path, args: &str, cwd: &Path) {
    let w = |p: &std::ffi::OsStr| p.encode_wide().chain(Some(0)).collect::<Vec<_>>();
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            l.SetPath(PCWSTR(w(exe.as_os_str()).as_ptr())).unwrap();
            l.SetArguments(PCWSTR(w(args.as_ref()).as_ptr())).unwrap();
            l.SetWorkingDirectory(PCWSTR(w(cwd.as_os_str()).as_ptr()))
                .unwrap();
            let f: IPersistFile = l.cast().unwrap();
            f.Save(PCWSTR(w(path.as_os_str()).as_ptr()), true).unwrap();
        }
        CoUninitialize();
    }
}

#[test]
fn folder_stacks_survive_reopen_and_can_be_unpinned_offline() {
    let root = Temp::new();
    let mut layout = Layout::default();
    let legacy = serde_json::to_value(&layout).unwrap();
    assert!(legacy.get("folders").is_none());
    assert_eq!(serde_json::from_value::<Layout>(legacy).unwrap(), layout);
    let before = layout.clone();
    for index in 0..MAX_PINS {
        layout.pin(Program::resolve(&root.exe(&format!("app{index}.exe"))).unwrap(), 0).unwrap();
    }
    let mut stacks = Vec::new();
    for index in 0..harbor_dock_pins::MAX_FOLDERS {
        let folder = root.0.join(format!("资料.组 {index}"));
        fs::create_dir(&folder).unwrap();
        let key = layout.pin_folder(&folder, 2).unwrap();
        assert!(layout.program(key).is_none());
        assert_eq!(layout.pin_folder(&folder, 1).unwrap(), key);
        assert_eq!(layout.title(key).unwrap(), format!("资料.组 {index}"));
        stacks.push((key, folder));
    }
    assert!(layout.pin_folder(&root.0, 0).is_err());
    assert!(layout.pin_folder(&root.exe("file.txt"), 0).is_err());
    store::commit(&root.0, &before, &layout).unwrap();
    let (key, folder) = &stacks[0];
    fs::remove_dir(folder).unwrap();
    let mut reloaded = store::load(&root.0).unwrap();
    assert_eq!(reloaded, layout);
    assert!(harbor_dock_pins::checked_folder(reloaded.folder(*key).unwrap()).is_err());
    assert!(reloaded.remove(*key));
    store::commit(&root.0, &layout, &reloaded).unwrap();
    assert_eq!(store::load(&root.0).unwrap(), reloaded);
}

#[test]
fn pins_on_both_sides_count_and_lowering_the_limit_only_blocks_new_apps() {
    let root = Temp::new();
    let mut layout = Layout::default();
    let programs: Vec<_> = (0..6)
        .map(|index| Program::resolve(&root.exe(&format!("app{index}.exe"))).unwrap())
        .collect();
    for program in &programs[..4] {
        layout.pin_with_limit(program.clone(), 0, 4).unwrap();
    }
    let first = layout.order()[0];
    assert!(layout.move_to(first, layout.order().len() - 1));
    assert!(layout.pin_limit_reached(4));
    let four = layout.clone();
    assert!(layout.pin_with_limit(programs[4].clone(), 0, 4).is_err());
    assert_eq!(layout, four);
    let default_limit = harbor_app_preferences::ShellState::default().dock_pin_limit;
    let fifth = layout.pin_with_limit(programs[4].clone(), 0, default_limit).unwrap();
    assert_eq!(layout.pin_count(), 5);
    store::commit(&root.0, &Layout::default(), &layout).unwrap();
    let mut opened = store::load(&root.0).unwrap();
    assert!(opened.pin_with_limit(programs[5].clone(), 0, 2).is_err());
    assert_eq!(opened, layout);
    assert_eq!(opened.pin_with_limit(programs[4].clone(), 2, 2).unwrap(), fifth);
    assert_eq!(opened.position(fifth), Some(2));
    opened.pin_folder(&root.0, 0).unwrap();
    assert_eq!(opened.pin_count(), 5);
    assert!(opened.remove(first));
    assert!(!opened.pin_limit_reached(5));
    opened.pin_with_limit(programs[5].clone(), 0, 5).unwrap();
    store::commit(&root.0, &layout, &opened).unwrap();
    assert_eq!(store::load(&root.0).unwrap(), opened);
}

#[test]
fn move_duplicate_remove_and_reopen_keep_stable_keys() {
    let tmp = Temp::new();
    let old = Layout::default();
    let mut l = old.clone();
    let a = Program::resolve(&tmp.exe("应用 A.exe")).unwrap();
    let b = Program::resolve(&tmp.exe("应用 B.exe")).unwrap();
    let ka = l.pin(a.clone(), 4).unwrap();
    let kb = l.pin(b.clone(), 0).unwrap();
    assert_ne!(ka, kb);
    assert!(l.move_to(ka, 1));
    assert_eq!(l.order()[1], ka);
    assert_eq!(l.program(ka), Some(&a));
    assert_eq!(l.pin(a.clone(), 0).unwrap(), ka);
    assert_eq!(l.order().len(), 9);
    assert!(!l.move_to(Key::Builtin(Builtin::Divider), 0));
    assert!(!l.remove(Key::Builtin(Builtin::Start)));
    store::commit(&tmp.0, &old, &l).unwrap();
    assert_eq!(store::load(&tmp.0).unwrap(), l);
    let before = l.clone();
    assert!(l.remove(kb));
    let re = l.pin(b, 3).unwrap();
    assert_ne!(re, kb);
    store::commit(&tmp.0, &before, &l).unwrap();
    assert_eq!(store::load(&tmp.0).unwrap().program(ka), Some(&a));
}
#[test]
fn every_legal_move_uses_final_index_and_preserves_all_other_identities() {
    let base = Layout::default();
    for (from, &key) in base.order().iter().enumerate() {
        for to in 0..base.order().len() {
            let mut layout = base.clone();
            let changed = layout.move_to(key, to);
            if key == Key::Builtin(Builtin::Divider) || from == to {
                assert!(!changed);
                assert_eq!(layout, base);
            } else {
                assert!(changed);
                assert_eq!(layout.order()[to], key);
                assert_eq!(
                    layout
                        .order()
                        .iter()
                        .filter(|v| **v != key)
                        .collect::<Vec<_>>(),
                    base.order()
                        .iter()
                        .filter(|v| **v != key)
                        .collect::<Vec<_>>()
                );
                assert!(layout.validate().is_ok());
            }
        }
        let mut layout = base.clone();
        assert!(!layout.move_to(key, usize::MAX));
        assert_eq!(layout, base);
    }
}

#[test]
fn max_capacity_and_stale_writes_do_not_mutate_the_last_good_file() {
    let t = Temp::new();
    let d = Layout::default();
    let mut l = d.clone();
    for n in 0..MAX_PINS {
        l.pin(Program::resolve(&t.exe(&format!("app{n}.exe"))).unwrap(), n)
            .unwrap();
    }
    let before = l.clone();
    assert!(l
        .pin(Program::resolve(&t.exe("one too many.exe")).unwrap(), 0)
        .is_err());
    assert_eq!(before, l);
    let old = t.0.join("dock-layout-v2.json");
    fs::write(&old, b"old binding").unwrap();
    store::commit(&t.0, &d, &l).unwrap();
    let data = fs::read(t.0.join(store::FILE)).unwrap();
    assert!(store::commit(&t.0, &d, &d).is_err());
    assert_eq!(fs::read(t.0.join(store::FILE)).unwrap(), data);
    assert_eq!(fs::read(old).unwrap(), b"old binding");
}
#[test]
fn unknown_versions_broken_orders_and_damaged_json_are_preserved() {
    let t = Temp::new();
    let good = Layout::default();
    let file = t.0.join(store::FILE);
    let mut version = serde_json::to_value(&good).unwrap();
    version["version"] = 99.into();
    let mut order = serde_json::to_value(&good).unwrap();
    order["order"][1] = order["order"][0].clone();
    for bytes in [
        b"{".to_vec(),
        serde_json::to_vec(&version).unwrap(),
        serde_json::to_vec(&order).unwrap(),
        vec![32; 256 * 1024 + 1],
    ] {
        fs::write(&file, &bytes).unwrap();
        assert!(store::load(&t.0).is_err());
        assert!(store::commit(&t.0, &good, &good).is_err());
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
}
#[test]
fn missing_program_stays_visible_and_removable_without_fallback() {
    let t = Temp::new();
    let exe = t.exe("known.exe");
    let d = Layout::default();
    let mut l = d.clone();
    let key = l.pin(Program::resolve(&exe).unwrap(), 0).unwrap();
    assert_eq!(
        l.program(key).unwrap().local_icon_executable(),
        Some(exe.clone())
    );
    store::commit(&t.0, &d, &l).unwrap();
    fs::remove_file(exe).unwrap();
    let mut loaded = store::load(&t.0).unwrap();
    assert!(loaded
        .program(key)
        .unwrap()
        .local_icon_executable()
        .is_none());
    assert_eq!(loaded.program(key).unwrap().title(), "known");
    assert!(loaded.program(key).unwrap().launch().is_err());
    assert!(loaded.remove(key));
    store::commit(&t.0, &l, &loaded).unwrap();
    assert!(store::load(&t.0).unwrap().program(key).is_none());
}
#[test]
fn only_local_files_are_admitted() {
    for p in [
        r"\\server\share\app.exe",
        r"C:relative.exe",
        r"not-a-drive.exe",
        r"C:\x\..\y.exe",
        r"C:\some.exe:alt",
    ] {
        assert!(Program::resolve(Path::new(p)).is_err());
    }
    let t = Temp::new();
    assert!(Program::resolve(&t.exe("readme.txt")).is_err());
    assert!(Program::resolve(&t.0).is_err());
}

#[test]
fn two_windows_cannot_both_commit_different_changes_from_the_same_base() {
    let t = Temp::new();
    let a = Layout::default();
    let mut b = a.clone();
    let mut c = a.clone();
    b.move_to(Key::Builtin(Builtin::Edge), 0);
    c.move_to(Key::Builtin(Builtin::Apps), 0);
    let gate = std::sync::Barrier::new(2);
    let results = std::thread::scope(|s| {
        let workers = [&b, &c].map(|to| {
            s.spawn(|| {
                gate.wait();
                store::commit(&t.0, &a, to)
            })
        });
        workers.map(|w| w.join().unwrap())
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        store::load(&t.0).unwrap(),
        if results[0].is_ok() { b } else { c }
    );
}
#[test]
fn real_shortcuts_same_exe_keep_their_own_arguments_and_working_directories() {
    let t = Temp::new();
    let exe = t.0.join("应用 记录器.exe");
    let rs = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/argv_recorder.rs");
    assert!(std::process::Command::new(
        std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into())
    )
    .arg(rs)
    .arg("--crate-name")
    .arg("pin_argv_recorder")
    .arg("-o")
    .arg(&exe)
    .current_dir(&t.0)
    .status()
    .unwrap()
    .success());
    let mut l = Layout::default();
    let mut rows = Vec::new();
    for i in [1, 2] {
        let cwd = t.0.join(format!("工作区 {i}"));
        fs::create_dir(&cwd).unwrap();
        fs::write(cwd.join("pin-fixture.token"), b"owned HarborDesk pin test").unwrap();
        let source = t.0.join(format!("会话 {i}.lnk"));
        let args = format!(r#""--profile=会话 {i}" "" "C:\示例 目录" --index={i}"#);
        write_link(&source, &exe, &args, &cwd);
        let p = Program::resolve(&source).unwrap();
        assert_eq!(p.arguments(), args);
        assert_eq!(p.executable(), exe);
        let k = l.pin(p, 0).unwrap();
        rows.push((k, cwd, source));
    }
    assert_ne!(rows[0].0, rows[1].0);
    assert!(l.move_to(rows[0].0, 4));
    store::commit(&t.0, &Layout::default(), &l).unwrap();
    let l = store::load(&t.0).unwrap();
    for (i, (key, cwd, _)) in rows.iter().enumerate() {
        let mut child = l.program(*key).unwrap().launch().unwrap();
        assert!(child.wait().unwrap().success());
        let argv = fs::read_to_string(cwd.join("pin-fixture.argv")).unwrap();
        assert_eq!(
            argv,
            format!("--profile=会话 {0}\n\nC:\\示例 目录\n--index={0}", i + 1)
        );
        let receipt = cwd.join("pin-fixture.argv");
        fs::remove_file(&receipt).unwrap();
        fs::write(cwd.join("pin-fixture.count-enabled"), []).unwrap();
        l.program(*key).unwrap().open_interactive().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while fs::read_to_string(&receipt).ok().as_ref() != Some(&argv) {
            assert!(std::time::Instant::now() < deadline, "{receipt:?}");
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let launches = fs::read_dir(cwd).unwrap().flatten().filter(|entry| {
            entry.path().extension().is_some_and(|extension| extension == "launch")
        });
        assert_eq!(launches.count(), 1);
    }
    let (k, cwd, source) = &rows[0];
    fs::remove_file(cwd.join("pin-fixture.argv")).unwrap();
    write_link(source, &exe, "--list", cwd);
    assert!(l.program(*k).unwrap().open_interactive().unwrap_err().contains("改变"));
    assert!(l
        .program(*k)
        .unwrap()
        .launch()
        .unwrap_err()
        .contains("改变"));
    assert!(!cwd.join("pin-fixture.argv").exists());
}
