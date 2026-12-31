use super::*;
use startup::*;
use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};
struct Temp(PathBuf);

#[test]
fn desktop_scene_overlay_survives_restart_without_rewriting_user_preferences() {
    use shell_state::DesktopScene::*;
    let temp = Temp::new();
    let original = Preferences {
        auto_game_mode: true,
        game_programs: vec![temp.0.join("Game.exe").display().to_string()],
        ..Preferences::default()
    };
    let bytes = encode(&original).unwrap();
    temp.put(&bytes);
    for mac in [true, false] {
        for (scene, period) in [(Work, 1000), (Game, 2000), (Media, 500), (Custom, 2000)] {
            shell_state::update_in(&temp.0, |state| {
                state.set_desktop_style(mac);
                state.desktop_scene = scene;
            }).unwrap();
            let effective = runtime::load_for_consumer(&temp.0).unwrap();
            let policy = effective.runtime_policy(&[&original.game_programs[0]]);
            assert_eq!(policy.recommended_sample_ms, period);
            assert_eq!(policy.pause_background_effects, period == 2000);
            assert_eq!(fs::read(temp.path()).unwrap(), bytes);
            assert_eq!(shell_state::load_in(&temp.0).desktop_scene, scene);
        }
        assert_eq!(runtime::load_for_consumer(&temp.0).unwrap(), original);
    }
}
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
    let legacy = crate::startup::legacy_command(&executable()).unwrap();
    assert_ne!(legacy, c);
    assert!(same_command(&legacy, &c));
    assert!(!same_command(&c, &legacy));
    assert_eq!(c.value_type, 1);
    assert!(same_command(&c, &c));
    let mut malformed = c.clone();
    malformed.bytes.as_mut().unwrap().pop();
    assert!(!same_command(&malformed, &c));
    assert!(command(Path::new("relative.exe")).is_err());
    let base = r"C:\";
    let suffix = r"\HarborDock.exe";
    let boundary_len = 255 - 2 - base.len() - suffix.len();
    let boundary = PathBuf::from(format!("{base}{}{suffix}", "a".repeat(boundary_len)));
    assert_eq!(format!("\"{}\"", boundary.display()).encode_utf16().count(), 255);
    assert_eq!(command(&boundary).unwrap(), crate::startup::legacy_command(&boundary).unwrap());
    let too_long_len = 260 - 2 - base.len() - suffix.len();
    let too_long = PathBuf::from(format!("{base}{}{suffix}", "a".repeat(too_long_len)));
    assert!(command(&too_long).is_err());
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

#[test]
fn data_migration_roundtrip_rollback_to_default_and_wallpaper_resolution() {
    let t = Temp::new();
    let local = t.0.join("Local");
    let default_root = default_data_root(&local);
    let dock_file = default_root.join("Dock/dock-startup-v1.json");
    let todo_file = default_root.join("Todo/任务-🛟.json");
    let wall_file = default_root.join("Wallpapers/scene.bin");
    fs::create_dir_all(dock_file.parent().unwrap()).unwrap();
    fs::create_dir_all(todo_file.parent().unwrap()).unwrap();
    fs::create_dir_all(wall_file.parent().unwrap()).unwrap();
    fs::write(&dock_file, b"{\"version\":1,\"mode\":\"edge\"}\n").unwrap();
    fs::write(&todo_file, b"unicode-todo-payload-42").unwrap();
    fs::write(&wall_file, &[7u8; 512]).unwrap();

    // Save preferences first so Preferences/application.json exists and stays anchored.
    let store = Store::open_in(&local).unwrap();
    let mut prefs = Preferences::default();
    prefs.language = Language::English;
    prefs.ui_theme = Theme::Dark;
    store.prepare(&prefs).unwrap().commit().unwrap();
    let prefs_path = store.path().to_owned();
    let prefs_bytes = fs::read(&prefs_path).unwrap();

    assert_eq!(resolve_data_root(&local), default_root);
    assert_eq!(resolve_wallpaper_root(&local), default_root.join("Wallpapers"));

    // Migrate default -> custom A.
    let target_a = t.0.join("MovedData-A");
    let r1 = migrate_data_directory(&local, target_a.to_str().unwrap()).unwrap();
    assert!(!r1.noop);
    assert_eq!(r1.files_migrated, 3);
    assert_eq!(r1.target, target_a);
    assert!(r1.source_cleanup_warnings.is_empty());
    assert_eq!(resolve_data_root(&local), target_a);
    assert_eq!(resolve_wallpaper_root(&local), target_a.join("Wallpapers"));
    assert_eq!(fs::read(target_a.join("Dock/dock-startup-v1.json")).unwrap(), b"{\"version\":1,\"mode\":\"edge\"}\n");
    assert_eq!(fs::read(target_a.join("Todo/任务-🛟.json")).unwrap(), b"unicode-todo-payload-42");
    assert_eq!(fs::read(target_a.join("Wallpapers/scene.bin")).unwrap(), vec![7u8; 512]);
    // Preferences remain anchored under default LOCALAPPDATA/HarborDesk/Preferences.
    assert_eq!(fs::read(&prefs_path).unwrap(), prefs_bytes);
    assert!(!default_root.join("Dock").exists());
    assert!(!target_a.join("Preferences").exists());

    // Same target is a clean no-op.
    let noop = migrate_data_directory(&local, target_a.to_str().unwrap()).unwrap();
    assert!(noop.noop);
    assert_eq!(noop.files_migrated, 0);

    // Explicit wallpaperDirectory overrides data root's Wallpapers folder.
    let custom_wall = t.0.join("CustomWalls");
    let store2 = Store::open_in(&local).unwrap();
    let mut prefs2 = store2.preferences().clone();
    prefs2.wallpaper_directory = custom_wall.to_string_lossy().into_owned();
    store2.prepare(&prefs2).unwrap().commit().unwrap();
    assert_eq!(resolve_wallpaper_root(&local), custom_wall);

    // Migrate custom A -> custom B (existing empty directory).
    let target_b = t.0.join("MovedData-B");
    fs::create_dir(&target_b).unwrap();
    let r2 = migrate_data_directory(&local, target_b.to_str().unwrap()).unwrap();
    assert!(!r2.noop);
    assert_eq!(r2.files_migrated, 3);
    assert!(r2.pointer_backup.is_some());
    assert_eq!(resolve_data_root(&local), target_b);
    assert_eq!(fs::read(target_b.join("Todo/任务-🛟.json")).unwrap(), b"unicode-todo-payload-42");
    assert!(!target_a.join("Todo").exists());

    // Migrate back to default ("") for seamless upgrade/rollback preservation.
    let r3 = migrate_data_directory(&local, "").unwrap();
    assert!(!r3.noop);
    assert_eq!(r3.target, default_root);
    assert_eq!(resolve_data_root(&local), default_root);
    assert_eq!(fs::read(&dock_file).unwrap(), b"{\"version\":1,\"mode\":\"edge\"}\n");
    assert_eq!(fs::read(&todo_file).unwrap(), b"unicode-todo-payload-42");
    assert_eq!(fs::read(&prefs_path).unwrap(), encode(&prefs2).unwrap());
}

#[test]
fn data_migration_faults_conflicts_and_lock_roll_back_cleanly() {
    use crate::migration::{migrate_data_directory_with_fault, MigrationFault};

    let t = Temp::new();
    let local = t.0.join("Local");
    let default_root = default_data_root(&local);
    let sample = default_root.join("Dock/config.json");
    fs::create_dir_all(sample.parent().unwrap()).unwrap();
    fs::write(&sample, b"sentinel-bytes").unwrap();

    // 1. Overlapping / nested target refused.
    let nested = default_root.join("SubTarget");
    assert!(migrate_data_directory(&local, nested.to_str().unwrap()).is_err());
    assert!(migrate_data_directory(&local, local.to_str().unwrap()).is_err());

    // 2. Non-empty target refused, leaving both source & target intact.
    let occupied = t.0.join("Occupied");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("existing.txt"), b"keep-me").unwrap();
    assert!(migrate_data_directory(&local, occupied.to_str().unwrap()).is_err());
    assert_eq!(fs::read(occupied.join("existing.txt")).unwrap(), b"keep-me");
    assert_eq!(fs::read(&sample).unwrap(), b"sentinel-bytes");

    // 3. Copy interruption rolls back staging & keeps source/pointer intact.
    let target_copy = t.0.join("FailCopy");
    assert!(migrate_data_directory_with_fault(
        &local,
        target_copy.to_str().unwrap(),
        Some(MigrationFault::FailDuringCopy)
    )
    .is_err());
    assert!(!target_copy.exists());
    assert_eq!(fs::read(&sample).unwrap(), b"sentinel-bytes");
    assert_eq!(resolve_data_root(&local), default_root);

    // 4. Pointer commit failure rolls back newly created target completely.
    let target_commit = t.0.join("FailCommitNew");
    assert!(migrate_data_directory_with_fault(
        &local,
        target_commit.to_str().unwrap(),
        Some(MigrationFault::FailDuringPointerCommit)
    )
    .is_err());
    assert!(!target_commit.exists());
    assert_eq!(fs::read(&sample).unwrap(), b"sentinel-bytes");
    assert_eq!(resolve_data_root(&local), default_root);

    // 5. Pointer commit failure on existing empty target removes promoted entries.
    let target_empty = t.0.join("FailCommitEmpty");
    fs::create_dir(&target_empty).unwrap();
    assert!(migrate_data_directory_with_fault(
        &local,
        target_empty.to_str().unwrap(),
        Some(MigrationFault::FailDuringPointerCommit)
    )
    .is_err());
    assert!(fs::read_dir(&target_empty).unwrap().next().is_none());
    assert_eq!(fs::read(&sample).unwrap(), b"sentinel-bytes");
    assert_eq!(resolve_data_root(&local), default_root);

    // 6. Cross-process external pointer modification aborts before touching target.
    let target_conflict = t.0.join("FailConflict");
    let err = migrate_data_directory_with_fault(
        &local,
        target_conflict.to_str().unwrap(),
        Some(MigrationFault::SimulateExternalPointerConflict),
    )
    .unwrap_err();
    assert!(err.contains("externally"));
    assert!(!target_conflict.exists());
    assert_eq!(fs::read(&sample).unwrap(), b"sentinel-bytes");

    // 7. Held migration lock fails cleanly within bounded timeout.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let lock_path = crate::migration::preferences_dir(&local).join(".data-migration.lock");
        let _held = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(&lock_path)
            .unwrap();
        let target_locked = t.0.join("FailLocked");
        let err = migrate_data_directory(&local, target_locked.to_str().unwrap()).unwrap_err();
        assert!(err.contains("lock timeout"));
        assert!(!target_locked.exists());
    }
}

#[test]
fn read_only_consumer_load_and_theme_palette_rules() {
    let t = Temp::new();
    let store = Store::open_in(&t.0).unwrap();
    let mut prefs = Preferences::default();
    prefs.language = Language::TraditionalChinese;
    prefs.ui_theme = Theme::Dark;
    prefs.interface_scale = 150;
    store.prepare(&prefs).unwrap().commit().unwrap();

    // Mark file OS read-only: writable Store::open_in rejects, consumer load succeeds!
    let mut perm = fs::metadata(store.path()).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(store.path(), perm.clone()).unwrap();
    assert!(Store::open_in(&t.0).is_err());
    assert_eq!(load_for_consumer(&t.0).unwrap(), prefs);
    perm.set_readonly(false);
    fs::set_permissions(store.path(), perm).unwrap();

    // High Contrast always overrides Light/Dark/System for accessibility.
    let hc = UiThemePalette::from_inputs(Theme::Light, true, 0x0000_0000, 0x00FF_FFFF, 0x0000_FF00, false);
    assert!(hc.high_contrast && hc.dark && hc.background == 0x0000_0000 && hc.foreground == 0x00FF_FFFF);
    let dark = UiThemePalette::from_inputs(Theme::Dark, false, 0x00FF_FFFF, 0x0000_0000, 0x00D4_7800, false);
    assert!(dark.dark && !dark.high_contrast);
    let light = UiThemePalette::from_inputs(Theme::Light, false, 0x0000_0000, 0x00FF_FFFF, 0x00D4_7800, true);
    assert!(!light.dark && !light.high_contrast);
    let sys_dark = UiThemePalette::from_inputs(Theme::System, false, 0x00FF_FFFF, 0x0000_0000, 0x00D4_7800, true);
    assert!(sys_dark.dark);
    assert_eq!(tr(Language::SimplifiedChinese, "简", "繁", "EN"), "简");
    assert_eq!(tr(Language::TraditionalChinese, "简", "繁", "EN"), "繁");
    assert_eq!(tr(Language::English, "简", "繁", "EN"), "EN");
    assert_eq!(scale_dip(100, 144, 150), 225);

    #[cfg(windows)]
    {
        let mut surface = crate::runtime::ThemeSurface::new(Preferences::default());
        assert_eq!(
            surface.apply(&prefs).unwrap(),
            vec!["language", "uiTheme", "interfaceScale"]
        );
        assert!(surface.palette().dark || surface.palette().high_contrast);
        assert_eq!(surface.language(), Language::TraditionalChinese);
        assert_eq!(surface.interface_scale(), 150);

        // Live process observation detects current test executable when listed in game_programs.
        let current = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let mut game_prefs = Preferences::default();
        game_prefs.auto_game_mode = true;
        game_prefs.game_programs = vec![current.clone()];
        let policy = crate::runtime::current_runtime_policy(&game_prefs);
        assert!(policy.game_mode);
        assert!(policy.pause_background_effects);
        assert_eq!(policy.recommended_sample_ms, 2000);
    }
}
