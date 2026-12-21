use super::*;
use app::startup::Entry;
use std::fs;
fn require(yes: bool, description: &str) -> Result<(), String> {
    if yes {
        Ok(())
    } else {
        Err(format!("application settings native QA: {description}"))
    }
}
fn click(hwnd: HWND, id: i32) {
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            id as usize | ((BN_CLICKED as usize) << 16),
            GetDlgItem(hwnd, id),
        )
    };
}
fn choose(hwnd: HWND, id: i32, index: usize) {
    select(hwnd, id, index);
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            id as usize | ((CBN_SELCHANGE as usize) << 16),
            GetDlgItem(hwnd, id),
        )
    };
}
fn toggle(hwnd: HWND, id: i32, value: bool) {
    check(hwnd, id, value);
    click(hwnd, id);
}
fn receipt(case: &str) {
    println!("{{\"native_case\":\"{case}\",\"status\":\"PASS\"}}");
}
pub(super) fn exercise(root: &Path) -> Result<(), String> {
    let qa = TemporaryKey::new()?;
    let qa_path = qa.path().to_owned();
    let neighbor = Entry {
        value_type: 3,
        bytes: Some(vec![0, 0xFF, 42, 0, 19]),
    };
    qa.put_neighbor(&neighbor)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let window = create(0, Session::open(root, &exe, Box::new(qa.backend()))?)?;
    let hwnd = window.hwnd;
    require(
        unsafe { IsWindowVisible(hwnd) } == 0,
        "window became visible",
    )?;
    require(!root.exists(), "open created profile")?;
    for id in TABS {
        let h = unsafe { GetDlgItem(hwnd, *id) };
        require(h != 0, "missing control")?;
        require(
            unsafe { GetWindowLongPtrW(h, GWL_STYLE) } & WS_TABSTOP as isize != 0,
            "control cannot receive Tab",
        )?;
    }
    let mut previous = unsafe { GetDlgItem(hwnd, *TABS.last().unwrap()) };
    for id in TABS {
        let next = unsafe { GetNextDlgTabItem(hwnd, previous, 0) };
        require(unsafe { GetDlgCtrlID(next) } == *id, "tab order mismatch")?;
        previous = next;
    }
    receipt("controls_hidden_tab_order");
    choose(hwnd, LANG, 2);
    toggle(hwnd, AUTOSTART, true);
    toggle(hwnd, GAME, true);
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            SAVE as usize | ((BN_SETFOCUS as usize) << 16),
            GetDlgItem(hwnd, SAVE),
        )
    };
    require(
        !root.exists() && qa.owned()?.bytes.is_none(),
        "focus or editing saved configuration",
    )?;
    click(hwnd, CANCEL);
    click(hwnd, REFRESH);
    require(
        !root.exists() && qa.owned()?.bytes.is_none(),
        "cancel/reload wrote configuration",
    )?;
    require(
        selected(hwnd, LANG) == 0 && !checked(hwnd, AUTOSTART) && !checked(hwnd, GAME),
        "cancel did not restore draft",
    )?;
    receipt("edit_focus_cancel_reload_zero_write");
    choose(hwnd, LANG, 2);
    choose(hwnd, THEME, 2);
    choose(hwnd, ZOOM, 2);
    toggle(hwnd, AUTOSTART, true);
    toggle(hwnd, BALANCED, false);
    toggle(hwnd, GAME, true);
    toggle(hwnd, AUTO_GAME, true);
    toggle(hwnd, UPDATES, false);
    let game = root.join("Games 🛟/QA.exe");
    let data = root.join("future-data");
    let wallpaper = root.join("future-wallpaper");
    set_text(hwnd, GAMES, &game.display().to_string());
    set_text(hwnd, DATA, &data.display().to_string());
    set_text(hwnd, WALLPAPER, &wallpaper.display().to_string());
    // EN_CHANGE is delivered by the actual EDIT controls. Save also collects
    // their current text, so an edit cannot be lost when Save takes focus.
    click(hwnd, SAVE);
    let saved = window
        .state()
        .session
        .saved
        .as_ref()
        .ok_or("saved preferences unavailable")?;
    require(
        saved.language == Language::English
            && saved.ui_theme == Theme::Dark
            && saved.interface_scale == 125,
        "language/theme/scale save mismatch",
    )?;
    require(
        saved.autostart
            && !saved.balanced_mode
            && saved.game_mode
            && saved.auto_game_mode
            && !saved.update_reminders,
        "boolean save mismatch",
    )?;
    require(
        saved.game_programs == vec![game.display().to_string()]
            && saved.data_directory == data.display().to_string()
            && saved.wallpaper_directory == wallpaper.display().to_string(),
        "EDIT content not committed by Save",
    )?;
    require(
        window.state().session.registered() && window.state().session.effective_autostart(),
        "QA startup readback mismatch",
    )?;
    require(qa.neighbor()? == neighbor, "neighbor changed on enable")?;
    require(
        !data.exists() && !wallpaper.exists(),
        "directory preference moved/created data",
    )?;
    receipt("explicit_save_all_fields_and_qa_startup");
    require(
        get_text(hwnd, TITLE) == "Application settings",
        "English was only persisted",
    )?;
    require(
        window.state().visual.background == 0x0018_1412
            && window.state().applied == vec!["language", "uiTheme", "interfaceScale"],
        "consumer application receipt missing",
    )?;
    require(
        (window.state().font_scale - unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96. * 1.25)
            .abs()
            < 0.01,
        "UI font scale not applied",
    )?;
    receipt("english_dark_scale_actual_consumer");
    choose(hwnd, LANG, 1);
    click(hwnd, SAVE);
    require(
        get_text(hwnd, TITLE) == "通用設定",
        "Traditional Chinese did not apply",
    )?;
    choose(hwnd, LANG, 0);
    choose(hwnd, THEME, 1);
    click(hwnd, SAVE);
    require(
        get_text(hwnd, TITLE) == "通用设置" && window.state().visual.background == 0x00F7_F5F5,
        "Simplified Chinese/light did not apply",
    )?;
    receipt("traditional_simplified_and_light_actual_consumer");
    for (index, percent) in app::INTERFACE_SCALES.iter().enumerate() {
        choose(hwnd, ZOOM, index);
        click(hwnd, SAVE);
        let expect = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96. * *percent as f32 / 100.;
        require(
            (window.state().font_scale - expect).abs() < 0.01,
            "one of five scales did not apply",
        )?;
        reveal(hwnd, EXIT);
        let mut r: RECT = unsafe { zeroed() };
        let mut c: RECT = unsafe { zeroed() };
        unsafe {
            GetWindowRect(GetDlgItem(hwnd, EXIT), &mut r);
            MapWindowPoints(0, hwnd, &mut r as *mut _ as *mut POINT, 2);
            GetClientRect(hwnd, &mut c);
        }
        require(
            r.left >= 0 && r.top >= 0 && r.right <= c.right && r.bottom <= c.bottom,
            "scaled Close button not reachable",
        )?;
    }
    receipt("five_scales_and_native_scroll_reachability");
    let path = window.state().session.path();
    let before = fs::read(&path).map_err(|e| e.to_string())?;
    set_text(hwnd, DATA, "relative-path");
    click(hwnd, SAVE);
    require(
        fs::read(&path).unwrap() == before && get_text(hwnd, DATA) == data.display().to_string(),
        "validation failure did not restore saved state",
    )?;
    require(
        get_text(hwnd, STATUS).contains("save failed"),
        "validation failure status missing",
    )?;
    receipt("invalid_draft_save_failure_reverts_ui");
    toggle(hwnd, AUTOSTART, false);
    click(hwnd, SAVE);
    require(
        qa.owned()?.bytes.is_none() && qa.neighbor()? == neighbor,
        "QA disable touched neighbor",
    )?;
    receipt("qa_disable_and_neighbor_preservation");
    let valid = fs::read(&path).map_err(|e| e.to_string())?;
    fs::write(&path, b"external damaged profile").map_err(|e| e.to_string())?;
    click(hwnd, SAVE);
    require(
        window.state().session.read_only()
            && unsafe { IsWindowEnabled(GetDlgItem(hwnd, SAVE)) } == 0,
        "external damage did not lock UI",
    )?;
    require(
        fs::read(&path).unwrap() == b"external damaged profile",
        "external damaged profile overwritten",
    )?;
    fs::write(&path, &valid).map_err(|e| e.to_string())?;
    click(hwnd, REFRESH);
    require(
        !window.state().session.read_only(),
        "repaired profile could not reload",
    )?;
    receipt("external_file_guard_and_reload_recovery");
    let foreign = Entry {
        value_type: 3,
        bytes: Some(vec![17, 0, 42]),
    };
    qa.put_owned(&foreign)?;
    click(hwnd, REFRESH);
    toggle(hwnd, AUTOSTART, true);
    click(hwnd, SAVE);
    require(
        qa.owned()? == foreign && qa.neighbor()? == neighbor,
        "foreign startup value overwritten",
    )?;
    require(
        get_text(hwnd, STATUS).contains("another installation"),
        "startup ownership failure not visible",
    )?;
    receipt("foreign_startup_preserved_and_failure_visible");
    qa.put_owned(&Entry::default())?;
    click(hwnd, REFRESH);
    choose(hwnd, LANG, 1);
    choose(hwnd, ZOOM, 1);
    click(hwnd, SAVE);
    let parent = crate::win32::create_window(Controller::open_in(root)?)?;
    require(
        text(parent.hwnd, HEADING) == "統一設定"
            && parent.state().visual.preferences.language == Language::TraditionalChinese
            && parent.state().visual.preferences.ui_theme == Theme::Light
            && parent.state().visual.preferences.interface_scale == 100,
        "original settings groups did not consume shared visual preferences",
    )?;
    require(
        unsafe { IsWindowVisible(parent.hwnd) } == 0,
        "legacy settings preview became visible",
    )?;
    drop(parent);
    receipt("original_settings_consume_shared_language_theme_scale");
    // Exercise explicit atomic data directory migration and rollback back to default via MIGRATE_DATA.
    let sentinel_file = root.join("HarborDesk/Dock/dock-startup-v1.json");
    fs::create_dir_all(sentinel_file.parent().unwrap()).map_err(|e| e.to_string())?;
    fs::write(&sentinel_file, b"{\"version\":1,\"mode\":\"edge\"}\n").map_err(|e| e.to_string())?;
    let migrated_target = root.join("migrated-data-qa");
    set_text(hwnd, DATA, &migrated_target.display().to_string());
    click(hwnd, MIGRATE_DATA);
    require(
        app::resolve_data_root(root) == migrated_target
            && fs::read(migrated_target.join("Dock/dock-startup-v1.json"))
                .ok()
                .as_deref()
                == Some(b"{\"version\":1,\"mode\":\"edge\"}\n")
            && path.exists(),
        "explicit data migration did not atomically move data while keeping Preferences anchored",
    )?;
    // Roll back cleanly to default directory via empty DATA path.
    set_text(hwnd, DATA, "");
    click(hwnd, MIGRATE_DATA);
    require(
        app::resolve_data_root(root) == root.join("HarborDesk")
            && fs::read(&sentinel_file).ok().as_deref()
                == Some(b"{\"version\":1,\"mode\":\"edge\"}\n"),
        "rollback migration back to default data root failed",
    )?;
    let _ = fs::remove_dir_all(&migrated_target);
    receipt("atomic_data_directory_migration_and_rollback");
    choose(hwnd, LANG, 2);
    let before = fs::read(&path).unwrap();
    let font = window.state().fonts.as_ref().unwrap().get(FontRole::Body);
    let brush = window.state().visual.brush;
    let msg = MSG {
        message: WM_KEYDOWN,
        wParam: VK_ESCAPE as usize,
        ..unsafe { zeroed() }
    };
    require(
        key(hwnd, &msg) && !window.alive(),
        "Escape did not close window",
    )?;
    drop(window);
    let mut lf: LOGFONTW = unsafe { zeroed() };
    require(
        unsafe { GetObjectW(font, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as _) } == 0,
        "font not released",
    )?;
    require(
        unsafe { GetObjectW(brush, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as _) } == 0,
        "brush not released",
    )?;
    require(
        fs::read(&path).unwrap() == before && qa.neighbor()? == neighbor,
        "Escape saved draft",
    )?;
    receipt("escape_cancel_fonts_brush_released");
    qa.close()?;
    println!("{{\"native_case\":\"qa_key_cleanup\",\"status\":\"PASS\",\"key\":\"{}\",\"temporary_hkcu\":true,\"neighbor_preserved\":true,\"real_run_written\":false}}",qa_path.replace('\\',"\\\\"));
    Ok(())
}
