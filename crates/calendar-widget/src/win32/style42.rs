use super::*;
use harbor_widget_style::{Kind as StyleKind, Material, Store as StyleStore, FILE_NAME};
use std::{fs, path::PathBuf};
pub(super) fn attach(hwnd: HWND, visible: bool) -> Result<(), String> {
    let profile = with_widget(|w| w.state.preferences().theme as usize).unwrap_or(0);
    if visible {
        style::attach_default(hwnd, StyleKind::Calendar, profile)?;
        // Legacy layout remains authoritative for lock/scale, including an
        // edit made by .38 while this independent sidecar was untouched.
        let prefs = with_widget(|w| w.prefs).unwrap_or_default();
        native::rescale(
            hwnd,
            BASE,
            prefs,
            None,
            unsafe { GetDpiForWindow(hwnd) }.max(96),
        )?;
        style::activate(hwnd)
    } else {
        style::attach_memory(hwnd, StyleKind::Calendar, profile)
    }
}
pub(super) fn should_restore() -> Result<bool, String> {
    Ok(StyleStore::open_default(StyleKind::Calendar)?
        .preferences()
        .enabled)
}
fn require(value: bool, message: &str) -> Result<(), String> {
    if value {
        Ok(())
    } else {
        Err(message.into())
    }
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self, String> {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("calendar-style42-{}-{n}", std::process::id()));
        fs::create_dir(&p).map_err(|e| e.to_string())?;
        Ok(Self(p))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub(super) fn check() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let date = Date::new(2024, 2, 29).unwrap();
    TEST_TODAY.with(|s| s.set(Some(date)));
    let mut hwnd = 0;
    let result = (|| {
        let (mut legacy, _) = SettingsStore::open_at(&fixture.0)?;
        legacy.save_if_changed(Restored {
            selected: date,
            position: Some((100, 80)),
        })?;
        let (mut prefs, _) = PreferencesStore::open_at(&fixture.0)?;
        prefs.save_if_changed(CalendarPreferences {
            theme: CalendarTheme::Spacious,
            view: BoardView::All,
        })?;
        let bytes = fs::read(fixture.0.join("calendar-v1.json")).map_err(|e| e.to_string())?;
        let mut widget = Widget::for_self_check(date, date)?;
        widget.settings = Some(legacy);
        widget.preferences = Some(prefs);
        widget.layout = Some(Store::open_in(&fixture.0.join("layout"), Kind::Calendar)?);
        hwnd = create_window(widget, false)?;
        style::verify_lifecycle_matrix(hwnd, StyleKind::Calendar, &fixture.0.join("state-matrix"))?;
        style::attach_in(hwnd, StyleKind::Calendar, 0, &fixture.0)?;
        style::fixture_source(hwnd, true);
        style::activate(hwnd)?;
        for (i, theme) in CalendarTheme::ALL.into_iter().enumerate() {
            click(hwnd, THEME_MENU_FIRST + i as u32);
            require(
                with_widget(|w| w.state.preferences().theme) == Some(theme),
                "样式矩阵主题入口失败",
            )?;
            require(
                style::snapshot(hwnd).is_some_and(|s| s.profile == i),
                "日历外观槽未跟随主题",
            )?;
            style::verify_materials(hwnd, &format!("calendar-{i}"))?;
            for view in 0..4 {
                click(hwnd, ids::VIEW_ALL + view);
                for material in 0..4 {
                    unsafe {
                        SendMessageW(
                            hwnd,
                            WM_COMMAND,
                            (style::MATERIAL_FIRST + material) as usize,
                            0,
                        );
                    }
                    require(
                        with_widget(|w| w.state.selected()) == Some(date),
                        "材质改变了选择日期",
                    )?;
                    require(
                        with_widget(|w| w.state.preferences().view)
                            == Some(BoardView::ALL[view as usize]),
                        "材质改变了看板视图",
                    )?;
                }
            }
        }
        require(
            fs::read(fixture.0.join("calendar-v1.json")).map_err(|e| e.to_string())? == bytes,
            "样式矩阵改写了旧日历字节",
        )?;
        // Real layout-menu commands must keep sidecar dimensions synchronized.
        for (index, percent) in harbor_widget_layout::SCALES.iter().enumerate() {
            handle_layout_command(hwnd, native::SCALE_FIRST + index as u32);
            let mut actual: RECT = unsafe { zeroed() };
            unsafe {
                GetWindowRect(hwnd, &mut actual);
            }
            require(
                style::snapshot(hwnd).is_some_and(|s| {
                    s.preferences.bounds.width == actual.right - actual.left
                        && s.preferences.bounds.height == actual.bottom - actual.top
                }),
                "缩放菜单未同步样式重启尺寸",
            )?;
            require(
                with_widget(|w| w.prefs.scale) == Some(*percent),
                "样式接入后缩放菜单失败",
            )?;
            require(
                unsafe { GetDlgItem(hwnd, id(ids::DAY_TODOS)) } != 0
                    && unsafe { GetDlgItem(hwnd, id(ids::ALMANAC)) } != 0
                    && unsafe { GetDlgItem(hwnd, id(ids::RECURRING)) } != 0,
                "材质接入丢失待办/黄历/重复入口",
            )?;
            require(
                unsafe { IsWindowVisible(hwnd) } == 0,
                "日历矩阵显示了测试窗口",
            )?;
        }
        // Changed snapshots must roll back the actual layered style and model.
        let before = style::snapshot(hwnd).ok_or("样式宿主丢失")?;
        let mut other = StyleStore::open_in(&fixture.0, StyleKind::Calendar)?;
        let mut next = other.preferences().clone();
        next.appearances[7].panel_color = 0x123456;
        other.save(&next)?;
        let disk = fs::read(fixture.0.join(FILE_NAME)).map_err(|e| e.to_string())?;
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        require(
            style::select_material(hwnd, Material::Solid).is_err(),
            "旧快照样式写入未拒绝",
        )?;
        require(
            style::snapshot(hwnd).is_some_and(|s| {
                s.preferences == before.preferences && s.backend == before.backend
            }),
            "冲突未回退材质状态",
        )?;
        require(
            unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } == ex,
            "冲突未回退原生透明标志",
        )?;
        require(
            fs::read(fixture.0.join(FILE_NAME)).map_err(|e| e.to_string())? == disk,
            "冲突改写新样式字节",
        )?;
        unsafe {
            DestroyWindow(hwnd);
        }
        hwnd = 0;
        // Recreate from disk, then host shutdown retains enabled; user close disables.
        hwnd = create_window(Widget::for_self_check(date, date)?, false)?;
        style::attach_in(hwnd, StyleKind::Calendar, 7, &fixture.0)?;
        style::fixture_source(hwnd, true);
        require(
            style::snapshot(hwnd).is_some_and(|s| s.preferences == next),
            "日历重启丢失样式偏好",
        )?;
        unsafe {
            SendMessageW(hwnd, style::SHUTDOWN_MESSAGE, 0, 0);
        }
        hwnd = 0;
        require(
            StyleStore::open_in(&fixture.0, StyleKind::Calendar)?
                .preferences()
                .enabled,
            "宿主退出错误地禁用了组件",
        )?;
        hwnd = create_window(Widget::for_self_check(date, date)?, false)?;
        style::attach_in(hwnd, StyleKind::Calendar, 7, &fixture.0)?;
        unsafe {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        require(unsafe { IsWindow(hwnd) } == 0, "日历用户关闭未销毁窗口")?;
        hwnd = 0;
        require(
            !StyleStore::open_in(&fixture.0, StyleKind::Calendar)?
                .preferences()
                .enabled,
            "用户关闭未保存禁用",
        )?;
        // Protected sidecars still allow explicit native opening/closing.
        for bad in [
            b"".as_slice(),
            b"{\"version\":99}".as_slice(),
            b"{".as_slice(),
        ] {
            fs::write(fixture.0.join(FILE_NAME), bad).map_err(|e| e.to_string())?;
            hwnd = create_window(Widget::for_self_check(date, date)?, false)?;
            style::attach_in(hwnd, StyleKind::Calendar, 0, &fixture.0)?;
            require(style::activate(hwnd).is_err(), "坏/未来样式文件应拒写")?;
            unsafe {
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            hwnd = 0;
            require(
                fs::read(fixture.0.join(FILE_NAME)).map_err(|e| e.to_string())? == bad,
                "坏/未来样式原字节被改写",
            )?;
        }
        // Exercise the actual production message loop: the default branch
        // handles queued SC_CLOSE, re-enters WM_CLOSE/WM_NCDESTROY and posts
        // WM_QUIT. No direct DestroyWindow or forced process exit is used.
        for locked in [false, true] {
            for (index, material) in Material::ALL.into_iter().enumerate() {
                let mut widget = Widget::for_self_check(date, date)?;
                widget.post_quit = true;
                widget.prefs.locked = locked;
                hwnd = create_window(widget, false)?;
                let dir = fixture.0.join(format!("system-close-{locked}-{index}"));
                style::attach_in(hwnd, StyleKind::Calendar, 0, &dir)?;
                style::fixture_source(hwnd, true);
                style::activate(hwnd)?;
                style::select_material(hwnd, material)?;
                require(
                    unsafe { IsWindowVisible(hwnd) } == 0,
                    "SC_CLOSE 窗口意外显示",
                )?;
                require(
                    unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0) } != 0,
                    "SC_CLOSE 入队失败",
                )?;
                loop_messages(hwnd)?;
                require(
                    unsafe { IsWindow(hwnd) } == 0
                        && WIDGET.with(|slot| slot.borrow().is_none())
                        && style::snapshot(hwnd).is_none(),
                    "SC_CLOSE 自然退出后 HWND 或 RefCell 状态残留",
                )?;
                hwnd = 0;
                require(
                    !StyleStore::open_in(&dir, StyleKind::Calendar)?
                        .preferences()
                        .enabled,
                    "SC_CLOSE 没有持久化禁用状态",
                )?;
            }
        }
        println!("calendar42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed");
        Ok(())
    })();
    if hwnd != 0 && unsafe { IsWindow(hwnd) } != 0 {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    TEST_TODAY.with(|s| s.set(None));
    result
}
