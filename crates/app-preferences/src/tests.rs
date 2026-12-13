use super::*;
use startup::*;
use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("harbor-prefs43-{}", crate::store::nonce())))
    }
    fn path(&self) -> PathBuf {
        self.0.join("HarborDesk/Preferences/application.json")
    }
    fn put(&self, bytes: &[u8]) {
        fs::create_dir_all(self.path().parent().unwrap()).unwrap();
        fs::write(self.path(), bytes).unwrap();
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if self.0.parent() == Some(std::env::temp_dir().as_path()) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
#[derive(Default)]
struct FakeState {
    entry: Entry,
    writes: usize,
    fail_before: bool,
    fail_after: bool,
    fail_rollback: bool,
    read_error: bool,
    blocked: bool,
    change_file: Option<PathBuf>,
    external_after: Option<Entry>,
}
struct Fake(Rc<RefCell<FakeState>>);
impl StartupBackend for Fake {
    fn description(&self) -> &str {
        "memory-test-only"
    }
    fn read(&self) -> Result<Observation, String> {
        let s = self.0.borrow();
        if s.read_error {
            return Err("injected read failure".into());
        }
        Ok(Observation {
            entry: s.entry.clone(),
            disabled_by_windows: s.blocked,
        })
    }
    fn compare_exchange(&mut self, expected: &Entry, next: &Entry) -> Result<(), String> {
        let mut s = self.0.borrow_mut();
        if &s.entry != expected {
            return Err("external startup conflict".into());
        }
        s.writes += 1;
        if s.fail_before || (s.fail_rollback && s.writes > 1) {
            return Err("injected before write".into());
        }
        s.entry = next.clone();
        if s.writes == 1 {
            if let Some(p) = &s.change_file {
                fs::write(p, b"external edit").unwrap();
            }
            if let Some(other) = s.external_after.clone() {
                s.entry = other;
            }
            if s.fail_after {
                return Err("injected after write".into());
            }
        }
        Ok(())
    }
}
fn executable() -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(r"C:\Harbor QA 🛟\HarborDock.exe")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/tmp/HarborDock.exe")
    }
}
fn session(t: &Temp) -> (Session, Rc<RefCell<FakeState>>) {
    let fake = Rc::new(RefCell::new(FakeState::default()));
    (
        Session::open(&t.0, &executable(), Box::new(Fake(fake.clone()))).unwrap(),
        fake,
    )
}
#[test]
fn defaults_roundtrip_and_no_automatic_startup() {
    let p = Preferences::default();
    assert!(!p.autostart);
    assert_eq!(decode(&encode(&p).unwrap()).unwrap(), (p, false));
}
#[test]
fn real_language_theme_and_scale_values_roundtrip() {
    for l in [
        Language::SimplifiedChinese,
        Language::TraditionalChinese,
        Language::English,
    ] {
        for th in [Theme::System, Theme::Dark, Theme::Light] {
            for scale in INTERFACE_SCALES {
                let p = Preferences {
                    language: l,
                    ui_theme: th,
                    interface_scale: *scale,
                    ..Preferences::default()
                };
                assert_eq!(decode(&encode(&p).unwrap()).unwrap().0, p);
            }
        }
    }
}
#[test]
fn all_fields_and_unicode_paths_roundtrip() {
    let base = executable().parent().unwrap().to_owned();
    let p = Preferences {
        autostart: true,
        balanced_mode: false,
        game_mode: true,
        auto_game_mode: true,
        game_programs: vec![executable().to_string_lossy().into()],
        data_directory: base.to_string_lossy().into(),
        wallpaper_directory: base.to_string_lossy().into(),
        update_reminders: false,
        ..Preferences::default()
    };
    assert_eq!(decode(&encode(&p).unwrap()).unwrap().0, p);
}
#[test]
fn v1_is_read_only_migration_until_save_and_keeps_original_backup() {
    let t = Temp::new();
    let original = br#"{"version":1,"language":"en","autostart":false,"balancedMode":false}"#;
    t.put(original);
    let (mut s, f) = session(&t);
    assert_eq!(s.draft.as_ref().unwrap().language, Language::English);
    assert_eq!(fs::read(t.path()).unwrap(), original);
    assert_eq!(f.borrow().writes, 0);
    let r = s.save_explicit().unwrap();
    assert_eq!(fs::read(r.backup.unwrap()).unwrap(), original);
    assert_eq!(decode(&fs::read(t.path()).unwrap()).unwrap().1, false);
}
#[test]
fn unknown_future_corrupt_missing_and_duplicate_fields_preserve_original() {
    for b in [
        br#"{"version":77,"preserve":true}"#.as_slice(),
        b"corrupt\x00",
        br#"{"version":2,"preferences":{}}"#,
        br#"{"version":1,"language":"en","autostart":false,"balancedMode":true,"unknown":1}"#,
        br#"{"version":1,"version":1,"language":"en","autostart":false,"balancedMode":true}"#,
    ] {
        let t = Temp::new();
        t.put(b);
        let (mut s, f) = session(&t);
        assert!(s.read_only());
        assert!(s.save_explicit().is_err());
        assert_eq!(fs::read(t.path()).unwrap(), b);
        assert_eq!(f.borrow().writes, 0);
    }
}
#[test]
fn utf8_bom_is_accepted_without_rewrite_on_open() {
    let t = Temp::new();
    let mut b = vec![0xEF, 0xBB, 0xBF];
    b.extend(encode(&Preferences::default()).unwrap());
    t.put(&b);
    let _s = Store::open_in(&t.0).unwrap();
    assert_eq!(fs::read(t.path()).unwrap(), b);
}
#[test]
fn opening_editing_cancel_refresh_have_zero_side_effects() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    p.game_mode = true;
    s.edit(p).unwrap();
    assert!(s.dirty());
    s.cancel();
    assert!(!s.dirty());
    s.refresh();
    assert!(!t.0.exists());
    assert_eq!(f.borrow().writes, 0);
}
#[test]
fn successful_save_and_explicit_enable_disable_have_readback() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    s.edit(p).unwrap();
    let receipt = s.save_explicit().unwrap();
    assert!(receipt.file_changed && receipt.startup_changed);
    assert!(s.registered() && s.effective_autostart());
    let mut p = s.draft.clone().unwrap();
    p.autostart = false;
    s.edit(p).unwrap();
    s.save_explicit().unwrap();
    assert!(!s.registered());
    assert_eq!(f.borrow().writes, 2);
}
#[test]
fn same_state_save_keeps_bytes_and_modified_time() {
    let t = Temp::new();
    t.put(&encode(&Preferences::default()).unwrap());
    let time = fs::metadata(t.path()).unwrap().modified().unwrap();
    let before = fs::read(t.path()).unwrap();
    let (mut s, f) = session(&t);
    let r = s.save_explicit().unwrap();
    assert!(!r.file_changed && !r.startup_changed);
    assert_eq!(fs::metadata(t.path()).unwrap().modified().unwrap(), time);
    assert_eq!(fs::read(t.path()).unwrap(), before);
    assert_eq!(f.borrow().writes, 0);
}
#[test]
fn invalid_draft_fails_before_any_system_write_and_reverts_draft() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    p.interface_scale = 77;
    s.edit(p).unwrap();
    assert!(s.save_explicit().is_err());
    assert_eq!(s.draft.as_ref().unwrap().interface_scale, 100);
    assert_eq!(f.borrow().writes, 0);
    assert!(!t.0.exists());
}
#[test]
fn externally_changed_file_blocks_stale_save_and_keeps_external_bytes() {
    let t = Temp::new();
    t.put(&encode(&Preferences::default()).unwrap());
    let (mut s, f) = session(&t);
    t.put(b"external edit");
    assert!(s.save_explicit().is_err());
    assert!(s.read_only());
    assert_eq!(fs::read(t.path()).unwrap(), b"external edit");
    assert_eq!(f.borrow().writes, 0);
}
#[test]
fn two_sessions_detect_conflicts_including_whitespace() {
    let t = Temp::new();
    t.put(&encode(&Preferences::default()).unwrap());
    let (mut a, _) = session(&t);
    let (mut b, _) = session(&t);
    let mut p = a.draft.clone().unwrap();
    p.language = Language::English;
    a.edit(p).unwrap();
    a.save_explicit().unwrap();
    assert!(b.save_explicit().is_err());
    assert_eq!(b.draft.unwrap().language, Language::English);
}
#[test]
fn external_startup_change_is_preserved() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    f.borrow_mut().entry = Entry {
        value_type: 3,
        bytes: Some(vec![1, 2, 3]),
    };
    assert!(s.save_explicit().is_err());
    assert_eq!(f.borrow().writes, 0);
    assert!(!t.path().exists());
}
#[test]
fn foreign_startup_values_are_never_overwritten() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    let foreign = Entry {
        value_type: 1,
        bytes: Some(vec![0, 0]),
    };
    f.borrow_mut().entry = foreign.clone();
    s.refresh();
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    s.edit(p).unwrap();
    assert!(s.save_explicit().is_err());
    assert_eq!(f.borrow().entry, foreign);
    assert_eq!(f.borrow().writes, 0);
}
#[test]
fn startup_failure_before_write_keeps_preferences() {
    let t = Temp::new();
    let original = encode(&Preferences::default()).unwrap();
    t.put(&original);
    let (mut s, f) = session(&t);
    f.borrow_mut().fail_before = true;
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    s.edit(p).unwrap();
    assert!(s.save_explicit().is_err());
    assert_eq!(fs::read(t.path()).unwrap(), original);
    assert!(s.last_receipt.rollback_succeeded);
    assert!(!s.last_receipt.file_changed);
}

#[test]
fn held_preferences_lock_is_bounded_and_preserves_original() {
    let t = Temp::new();
    let original = encode(&Preferences::default()).unwrap();
    t.put(&original);
    let a = Store::open_in(&t.0).unwrap();
    let b = Store::open_in(&t.0).unwrap();
    let mut next = a.preferences().clone();
    next.game_mode = true;
    let held = a.prepare(&next).unwrap();
    let start = std::time::Instant::now();
    assert!(b.prepare(&next).is_err());
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(fs::read(t.path()).unwrap(), original);
    drop(held);
    b.prepare(&next).unwrap().commit().unwrap();
}

#[test]
fn shared_preferences_save_preserves_all_existing_product_data() {
    let t = Temp::new();
    let paths = [
        "HarborDesk/Dock/startup.json",
        "HarborDesk/Appearance/appearance.json",
        "HarborDesk/Clock/layout.json",
        "HarborDesk/Wallpaper/library.json",
        "HarborDesk/User/notes.txt",
    ];
    for relative in paths {
        let p = t.0.join(relative);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, relative.as_bytes()).unwrap();
    }
    let (mut s, f) = session(&t);
    let mut next = s.draft.clone().unwrap();
    next.language = Language::English;
    s.edit(next).unwrap();
    s.save_explicit().unwrap();
    for relative in paths {
        assert_eq!(fs::read(t.0.join(relative)).unwrap(), relative.as_bytes());
    }
    assert_eq!(f.borrow().writes, 0);
}
#[test]
fn failure_after_startup_write_rolls_back_raw_value() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    f.borrow_mut().fail_after = true;
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    s.edit(p).unwrap();
    assert!(s.save_explicit().is_err());
    assert_eq!(f.borrow().entry, Entry::default());
    assert!(s.last_receipt.rollback_attempted && s.last_receipt.rollback_succeeded);
    assert!(!t.path().exists());
}
#[test]
fn commit_conflict_rolls_back_startup_without_overwriting_external_file() {
    let t = Temp::new();
    t.put(&encode(&Preferences::default()).unwrap());
    let (mut s, f) = session(&t);
    f.borrow_mut().change_file = Some(t.path());
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    s.edit(p).unwrap();
    assert!(s.save_explicit().is_err());
    assert_eq!(fs::read(t.path()).unwrap(), b"external edit");
    assert_eq!(f.borrow().entry, Entry::default());
    assert!(s.last_receipt.rollback_succeeded);
}
#[test]
fn rollback_failure_is_explicit_and_actual_startup_read_back() {
    let t = Temp::new();
    t.put(&encode(&Preferences::default()).unwrap());
    let (mut s, f) = session(&t);
    {
        let mut f = f.borrow_mut();
        f.change_file = Some(t.path());
        f.fail_rollback = true;
    }
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    s.edit(p).unwrap();
    assert!(s.save_explicit().is_err());
    assert!(s.last_receipt.rollback_attempted && !s.last_receipt.rollback_succeeded);
    assert!(s.registered());
    assert!(s.notice.contains("rollback_succeeded=false"));
}
#[test]
fn rollback_never_clobbers_external_startup_replacement() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    let foreign = Entry {
        value_type: 3,
        bytes: Some(vec![42]),
    };
    {
        let mut f = f.borrow_mut();
        f.fail_after = true;
        f.external_after = Some(foreign.clone());
    }
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    s.edit(p).unwrap();
    assert!(s.save_explicit().is_err());
    assert_eq!(f.borrow().entry, foreign);
    assert!(!s.last_receipt.rollback_succeeded);
}
#[test]
fn startup_read_failure_is_visible_and_blocks_save() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    f.borrow_mut().read_error = true;
    s.refresh();
    assert!(s.startup.is_err());
    assert!(s.save_explicit().is_err());
    assert!(!t.path().exists());
    assert_eq!(f.borrow().writes, 0);
}
#[test]
fn os_disabled_registration_is_not_reported_as_effective() {
    let t = Temp::new();
    let (mut s, f) = session(&t);
    f.borrow_mut().blocked = true;
    s.refresh();
    let mut p = s.draft.clone().unwrap();
    p.autostart = true;
    s.edit(p).unwrap();
    s.save_explicit().unwrap();
    assert!(s.registered() && !s.effective_autostart());
    assert!(s.notice.contains("Windows Startup Apps"));
}
#[test]
fn read_only_and_oversized_files_are_preserved() {
    for size in [50, MAX_BYTES + 1] {
        let t = Temp::new();
        let bytes = if size == 50 {
            encode(&Preferences::default()).unwrap()
        } else {
            vec![b'x'; size]
        };
        t.put(&bytes);
        let permissions = fs::metadata(t.path()).unwrap().permissions();
        if size == 50 {
            let mut ro = permissions.clone();
            ro.set_readonly(true);
            fs::set_permissions(t.path(), ro).unwrap();
        }
        assert!(Store::open_in(&t.0).is_err());
        assert_eq!(fs::read(t.path()).unwrap(), bytes);
        fs::set_permissions(t.path(), permissions).unwrap();
    }
}
#[test]
fn nonfile_store_path_and_nonlocal_paths_are_rejected() {
    let t = Temp::new();
    fs::create_dir_all(t.path()).unwrap();
    assert!(Store::open_in(&t.0).is_err());
    for p in ["relative", "../other"] {
        assert!(Store::open_in(Path::new(p)).is_err());
    }
    #[cfg(windows)]
    for p in [
        r"\\server\share",
        r"C:\x\..\y",
        r"C:\x:stream",
        r"C:\NUL",
        r"C:\folder.",
    ] {
        assert!(validate_local_path(Path::new(p)).is_err(), "{p}");
    }
}
#[test]
fn games_paths_limits_duplicates_and_scales_are_validated() {
    let mut p = Preferences::default();
    p.game_programs = vec![executable().display().to_string(); 17];
    assert!(p.validate().is_err());
    p.game_programs.truncate(2);
    assert!(p.validate().is_err());
    p.game_programs = vec!["game.exe".into()];
    assert!(p.validate().is_err());
    p.game_programs.clear();
    p.interface_scale = 99;
    assert!(p.validate().is_err());
}
#[test]
fn runtime_balanced_manual_and_auto_game_modes_have_real_policy_output() {
    let mut p = Preferences::default();
    assert_eq!(p.runtime_policy(&[]).recommended_sample_ms, 1000);
    p.balanced_mode = false;
    assert_eq!(p.runtime_policy(&[]).recommended_sample_ms, 500);
    let game = executable().display().to_string();
    p.game_programs.push(game.clone());
    p.auto_game_mode = true;
    assert!(!p.runtime_policy(&[]).game_mode);
    assert!(p.runtime_policy(&[&game]).pause_background_effects);
    p.auto_game_mode = false;
    p.game_mode = true;
    assert_eq!(p.runtime_policy(&[]).recommended_sample_ms, 2000);
}
#[test]
fn directory_resolution_only_expresses_migration_intent() {
    let t = Temp::new();
    let mut p = Preferences::default();
    let current = t.0.join("current");
    let result = p.directories(&current, &current);
    assert_eq!(result.requested_data, current);
    assert!(!result.data_migration_required);
    p.data_directory = t.0.join("next").display().to_string();
    assert!(p.directories(&current, &current).data_migration_required);
    assert!(!t.0.exists());
}
#[test]
fn quoted_startup_commands_validate_and_preserve_raw_types() {
    let c = command(&executable()).unwrap();
    assert_eq!(c.value_type, 1);
    assert!(same_command(&c, &c));
    let mut malformed = c.clone();
    malformed.bytes.as_mut().unwrap().pop();
    assert!(!same_command(&malformed, &c));
    assert!(command(Path::new("relative.exe")).is_err());
}
#[test]
fn prepared_transaction_rechecks_before_commit_and_removes_temp() {
    let t = Temp::new();
    t.put(&encode(&Preferences::default()).unwrap());
    let store = Store::open_in(&t.0).unwrap();
    let mut next = store.preferences().clone();
    next.game_mode = true;
    let prepared = store.prepare(&next).unwrap();
    t.put(b"external edit");
    assert!(prepared.commit().is_err());
    let files = fs::read_dir(t.path().parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(!files.iter().any(|s| s.ends_with(".tmp")));
}
#[cfg(windows)]
#[test]
fn real_hkcu_backend_enable_disable_foreign_value_and_neighbor_cleanup() {
    use crate::registry::TemporaryKey;
    let qa = TemporaryKey::new().unwrap();
    let path = qa.path().to_owned();
    assert!(path.starts_with(r"Software\HarborDesk.Settings43QA-"));
    let neighbor = Entry {
        value_type: REG_BINARY_FOR_TEST,
        bytes: Some(vec![0, 255, 42, 0]),
    };
    qa.put_neighbor(&neighbor).unwrap();
    let mut backend = qa.backend();
    let empty = backend.read().unwrap().entry;
    let enabled = command(&executable()).unwrap();
    backend.compare_exchange(&empty, &enabled).unwrap();
    assert_eq!(backend.read().unwrap().entry, enabled);
    assert_eq!(qa.neighbor().unwrap(), neighbor);
    assert!(backend.compare_exchange(&empty, &Entry::default()).is_err());
    backend
        .compare_exchange(&enabled, &Entry::default())
        .unwrap();
    assert_eq!(qa.neighbor().unwrap(), neighbor);
    let t = Temp::new();
    let foreign = Entry {
        value_type: 3,
        bytes: Some(vec![0, 1, 2]),
    };
    qa.put_owned(&foreign).unwrap();
    let mut s = Session::open(&t.0, &executable(), Box::new(qa.backend())).unwrap();
    assert!(s.save_explicit().is_err());
    assert_eq!(qa.owned().unwrap(), foreign);
    assert_eq!(qa.neighbor().unwrap(), neighbor);
    println!("QA_HKCU path={path} enable_readback=true disable_readback=true neighbor_preserved=true foreign_preserved=true");
    qa.close().unwrap();
    println!("QA_HKCU cleanup=true real_run_written=false");
}
#[cfg(windows)]
const REG_BINARY_FOR_TEST: u32 = 3;

#[cfg(windows)]
#[test]
fn ordinary_long_preferences_commit_preserves_create_overwrite_cas_and_neighbor() {
    use std::os::windows::ffi::OsStrExt;
    let temp = Temp::new();
    let mut root = temp.0.join("ordinary-preferences-boundary");
    while root.as_os_str().encode_wide().count() < 300 {
        root.push("owned-preferences-path-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
    }
    assert!(root.is_absolute());
    assert!(!root.as_os_str().encode_wide().collect::<Vec<_>>().starts_with(&[92,92,63,92]));
    fs::create_dir_all(&root).unwrap();
    let neighbor = root.join("untouched-neighbor.bin");
    fs::write(&neighbor, b"preferences neighbor").unwrap();
    let original = Store::open_in(&root).unwrap();
    assert!(!original.path().exists());
    assert!(original.path().as_os_str().encode_wide().count() > 260);
    let mut first = original.preferences().clone();
    first.language = Language::English;
    first.ui_theme = Theme::Dark;
    first.interface_scale = 125;
    assert!(original.prepare(&first).unwrap().commit().unwrap().is_none());
    let stale = Store::open_in(&root).unwrap();
    let live = Store::open_in(&root).unwrap();
    assert_eq!(live.preferences(), &first);
    let mut second = first.clone();
    second.interface_scale = 200;
    let backup = live.prepare(&second).unwrap().commit().unwrap().unwrap();
    assert_eq!(decode(&fs::read(backup).unwrap()).unwrap().0, first);
    assert!(stale.prepare(&first).is_err());
    let current = Store::open_in(&root).unwrap();
    assert_eq!(current.preferences(), &second);
    let pending = current.prepare(&first).unwrap();
    fs::write(current.path(), b"concurrent external preferences").unwrap();
    assert!(pending.commit().is_err());
    assert_eq!(fs::read(current.path()).unwrap(), b"concurrent external preferences");
    assert_eq!(fs::read(neighbor).unwrap(), b"preferences neighbor");
}
