//! Hidden native .38 checks use only synthetic state and explicit fixture paths.
use super::*;
use std::{fs, path::PathBuf};

fn text(hwnd: HWND, cid: u32) -> String {
    let mut text = vec![0u16; 2048];
    let len = unsafe {
        GetWindowTextW(
            GetDlgItem(hwnd, id(cid)),
            text.as_mut_ptr(),
            text.len() as i32,
        )
    };
    String::from_utf16_lossy(&text[..len.max(0) as usize])
}
fn require(value: bool, message: &str) -> Result<(), String> {
    if value {
        Ok(())
    } else {
        Err(message.into())
    }
}
fn rect(hwnd: HWND) -> Result<RECT, String> {
    let mut rect: RECT = unsafe { zeroed() };
    require(
        unsafe { GetWindowRect(hwnd, &mut rect) } != 0,
        "读取自检控件位置失败",
    )?;
    Ok(rect)
}

pub(super) fn verify(hwnd: HWND) -> Result<(), String> {
    let before =
        with_widget(|w| (w.state.selected(), w.prefs, w.position)).ok_or("日历状态丢失")?;
    require(
        unsafe { IsWindowVisible(hwnd) } == 0,
        "日历原生自检窗口应保持隐藏",
    )?;
    for (i, theme) in CalendarTheme::ALL.into_iter().enumerate() {
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, (THEME_MENU_FIRST + i as u32) as usize, 0);
        }
        require(
            with_widget(|w| w.state.preferences().theme) == Some(theme),
            "主题原生菜单路由失败",
        )?;
        require(
            text(hwnd, ids::THEME_NAME).contains(theme.menu_label()),
            "主题可访问名称未更新",
        )?;
        let menu = unsafe { GetSubMenu(GetMenu(hwnd), 1) };
        require(
            unsafe { GetMenuState(menu, THEME_MENU_FIRST + i as u32, MF_BYCOMMAND) } & MF_CHECKED
                != 0,
            "主题菜单单选状态失败",
        )?;
        let layout = Layout::for_theme(theme);
        let grid = unsafe { GetDlgItem(hwnd, date_id(0)) };
        require(
            (unsafe { GetWindowLongW(grid, GWL_STYLE) } as u32 & WS_VISIBLE != 0)
                == layout.show_grid,
            "主题网格显隐失败",
        )?;
        for (v, view) in BoardView::ALL.into_iter().enumerate() {
            click(hwnd, ids::VIEW_ALL + v as u32);
            require(
                with_widget(|w| w.state.preferences().view) == Some(view),
                "原生四看板按钮路由失败",
            )?;
            require(
                text(hwnd, ids::BOARD_HEADING).starts_with(["All", "Day", "Week", "Month"][v]),
                "看板日期范围未更新",
            )?;
        }
        require(
            with_widget(|w| (w.state.selected(), w.prefs, w.position)) == Some(before),
            "主题/看板改变了选择或位置锁定缩放",
        )?;
    }
    // Real child windows and fonts at every supported component zoom. No top
    // level window is shown or input focus/desktop switched.
    for &percent in harbor_widget_layout::SCALES {
        let scale = f32::from(percent) / 100.;
        unsafe {
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                px(BASE[0], scale) + 40,
                px(BASE[1], scale) + 80,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        rebuild_fonts(hwnd);
        layout_controls(hwnd);
        let effective = native::client_scale(hwnd, BASE);
        for theme in CalendarTheme::ALL {
            select_theme(hwnd, theme);
            let layout = Layout::for_theme(theme);
            for (cid, expected) in [
                (ids::THEME_HEADING, layout.heading),
                (ids::BOARD_ROWS, layout.board_rows),
                (ids::DAY_FIRST, layout.day_cell(0)),
            ] {
                let child = unsafe { GetDlgItem(hwnd, id(cid)) };
                let r = rect(child)?;
                let Rect(_, _, w, h) = expected;
                require(
                    ((r.right - r.left) - px(w, effective)).abs() <= 1
                        && ((r.bottom - r.top) - px(h, effective)).abs() <= 1,
                    "原生缩放后的控件边界不符",
                )?;
                let font = unsafe { SendMessageW(child, WM_GETFONT, 0, 0) };
                let mut lf: LOGFONTW = unsafe { zeroed() };
                require(
                    font != 0
                        && unsafe {
                            GetObjectW(
                                font,
                                std::mem::size_of::<LOGFONTW>() as i32,
                                &mut lf as *mut _ as _,
                            )
                        } != 0,
                    "原生控件缺少可读缩放字体",
                )?;
                let dip = if cid == ids::THEME_HEADING {
                    22
                } else if cid == ids::DAY_FIRST {
                    16
                } else {
                    14
                };
                require(
                    ((-lf.lfHeight) - px(dip, effective)).abs() <= 1,
                    "原生控件字体未同步缩放",
                )?;
            }
        }
    }
    let selected = with_widget(|w| w.state.selected()).ok_or("日历选择丢失")?;
    with_widget(|w| w.state.refresh_today(Date::new(2024, 12, 31).unwrap()));
    update_controls(hwnd);
    TEST_TODAY.with(|s| s.set(Date::new(2025, 1, 1)));
    unsafe {
        SendMessageW(hwnd, WM_TIMER, TIMER_ID, 0);
    }
    require(
        with_widget(|w| w.state.selected()) == Some(selected),
        "跨日刷新改变了浏览选择",
    )?;
    require(
        text(hwnd, ids::THEME_HEADING).contains("2025年1月1日"),
        "今日主题未跨年刷新",
    )?;
    require(
        action_for_message(
            hwnd,
            unsafe { GetDlgItem(hwnd, id(ids::BOARD_ROWS)) },
            VK_DOWN.into(),
        )
        .is_none(),
        "看板方向键被月历截获",
    )?;
    require(
        unsafe { IsWindowVisible(hwnd) } == 0,
        "隐藏自检意外显示了窗口",
    )?;
    Ok(())
}

/// Close/recreate real HWNDs with separate v1/v2/layout fixtures. Uses no
/// default profile directory and does not own the product singleton.
pub(super) fn restart() -> Result<(), String> {
    let temp = Fixture::new()?;
    let date = Date::new(2024, 2, 29).unwrap();
    let chosen = CalendarPreferences {
        theme: CalendarTheme::Island,
        view: BoardView::Week,
    };
    let legacy = Restored {
        selected: date,
        position: Some((120, 90)),
    };
    let (mut data, _) = SettingsStore::open_at(&temp.0)?;
    data.save_if_changed(legacy)?;
    let old = fs::read(temp.0.join("calendar-v1.json")).map_err(|e| e.to_string())?;
    let (mut prefs, _) = PreferencesStore::open_at(&temp.0)?;
    prefs.save_if_changed(chosen)?;
    let mut layout = Store::open_in(&temp.0.join("layout"), Kind::Calendar)?;
    let geometry = Prefs {
        locked: true,
        scale: 125,
    };
    layout.save(geometry)?;
    let make = || -> Result<Widget, String> {
        let (data, saved) = SettingsStore::open_at(&temp.0)?;
        let (prefs, presentation) = PreferencesStore::open_at(&temp.0)?;
        let layout = Store::open_in(&temp.0.join("layout"), Kind::Calendar)?;
        let saved = saved.ok_or("重启丢失 v1 日期")?;
        let mut widget = Widget::for_self_check(date, saved.selected)?;
        widget.state = CalendarState::new_with_preferences(
            date,
            saved.selected,
            presentation.ok_or("重启丢失独立偏好")?,
        )?;
        widget.settings = Some(data);
        widget.preferences = Some(prefs);
        widget.prefs = layout.prefs();
        widget.layout = Some(layout);
        widget.position = saved.position;
        Ok(widget)
    };
    TEST_TODAY.with(|s| s.set(Some(date)));
    let first = create_window(make()?, false)?;
    let result: Result<(), String> = (|| {
        require(
            with_widget(|w| {
                (
                    w.state.selected(),
                    w.state.preferences(),
                    w.prefs,
                    w.position,
                )
            }) == Some((date, chosen, geometry, legacy.position)),
            "首个隐藏窗口恢复失败",
        )?;
        verify_task_rows(first, &temp.0.join("todo"))?;
        click(first, ids::VIEW_MONTH);
        require(
            fs::read(temp.0.join("calendar-v1.json")).map_err(|e| e.to_string())? == old,
            "切换偏好改写了 v1 数据",
        )?;
        // Inject a second writer after open. The menu action must retain UI and disk.
        let (mut other, _) = PreferencesStore::open_at(&temp.0)?;
        let other_value = CalendarPreferences {
            theme: CalendarTheme::Tile,
            view: BoardView::Day,
        };
        other.save_if_changed(other_value)?;
        let before = with_widget(|w| w.state.preferences());
        select_theme(first, CalendarTheme::Countdown);
        require(
            with_widget(|w| w.state.preferences()) == before,
            "并发旧快照没有回退原生主题",
        )?;
        require(
            PreferencesStore::open_at(&temp.0)?.1 == Some(other_value),
            "并发旧快照覆盖了新偏好",
        )?;
        Ok(())
    })();
    unsafe {
        DestroyWindow(first);
    }
    result?;
    let second = create_window(make()?, false)?;
    let result: Result<(), String> = (|| {
        require(
            with_widget(|w| (w.state.preferences(), w.prefs, w.state.selected()))
                == Some((
                    CalendarPreferences {
                        theme: CalendarTheme::Tile,
                        view: BoardView::Day,
                    },
                    geometry,
                    date,
                )),
            "关闭重建后偏好/布局/日期未恢复",
        )?;
        click(second, ids::NEXT_MONTH);
        require(
            SettingsStore::open_at(&temp.0)?
                .1
                .is_some_and(|r| r.selected == Date::new(2024, 3, 29).unwrap()),
            "重启窗口的日期操作未实际保存",
        )?;
        Ok(())
    })();
    unsafe {
        DestroyWindow(second);
    }
    TEST_TODAY.with(|s| s.set(None));
    result
}

fn list_rows(hwnd: HWND) -> Vec<String> {
    let list = unsafe { GetDlgItem(hwnd, id(ids::BOARD_ROWS)) };
    let count = unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) };
    (0..count.max(0))
        .map(|index| {
            let len = unsafe { SendMessageW(list, LB_GETTEXTLEN, index as usize, 0) };
            if len < 0 || len > 8192 {
                return String::new();
            }
            let mut text = vec![0u16; len as usize + 1];
            let copied = unsafe {
                SendMessageW(
                    list,
                    LB_GETTEXT,
                    index as usize,
                    text.as_mut_ptr() as LPARAM,
                )
            };
            String::from_utf16_lossy(&text[..copied.max(0) as usize])
        })
        .collect()
}
fn verify_task_rows(hwnd: HWND, dir: &std::path::Path) -> Result<(), String> {
    use harbor_task_series::{ExceptionState, Frequency, SeriesStore};
    use harbor_todo_core::{CivilDate, Store as TodoStore, TaskFields};
    let todo = TodoStore::open(dir).map_err(|e| format!("{e:?}"))?;
    let due = |m, d| CivilDate::new(2024, m, d).unwrap();
    let create = |title: &str, date| {
        todo.create(TaskFields::new(title, "", date, None).unwrap())
            .map_err(|e| format!("{e:?}"))
    };
    let leap = create("闰日任务", Some(due(2, 29)))?;
    create("下月任务", Some(due(3, 1)))?;
    create("无日期任务", None)?;
    create("往年任务", Some(CivilDate::new(2023, 12, 31).unwrap()))?;
    let source = create("重复任务", Some(due(2, 28)))?;
    let series = SeriesStore::open(dir).map_err(|e| format!("{e:?}"))?;
    let rule = series
        .set_rule(
            &source,
            Frequency::Daily { interval_days: 1 },
            Some(due(3, 2)),
            None,
        )
        .map_err(|e| format!("{e:?}"))?;
    let rule = series
        .set_exception(&source, due(2, 28), ExceptionState::Skip, rule.revision)
        .map_err(|e| format!("{e:?}"))?;
    series
        .set_exception(&source, due(2, 29), ExceptionState::Done, rule.revision)
        .map_err(|e| format!("{e:?}"))?;
    let task_bytes = fs::read(dir.join("tasks-v1.json")).map_err(|e| e.to_string())?;
    let series_bytes = fs::read(series.path()).map_err(|e| e.to_string())?;
    let mut link = TaskLink::open_in(dir).map_err(|e| e.message())?;
    let grid = with_widget(|w| w.state.display_grid()).ok_or("缺少网格")?;
    let view = link.refresh(&grid);
    with_widget(|w| {
        w.task_link = Some(link);
        w.task_view = view;
        w.board_key = None;
    });
    for (view, total) in [
        (BoardView::All, 5),
        (BoardView::Day, 2),
        (BoardView::Week, 5),
        (BoardView::Month, 2),
    ] {
        select_view(hwnd, view);
        update_controls(hwnd);
        let rows = list_rows(hwnd);
        require(rows.len() == total, "真实原生看板行数与日期范围不符")?;
        require(
            rows.iter().any(|r| r.contains("闰日任务")),
            "原生看板缺少闰日任务",
        )?;
        require(
            rows.iter().any(|r| r.contains("[完成][重复]")),
            "原生看板缺少重复完成状态",
        )?;
        require(
            rows.iter().any(|r| r.contains("无日期任务")) == (view == BoardView::All),
            "All 的无日期任务过滤错误",
        )?;
    }
    let list = unsafe { GetDlgItem(hwnd, id(ids::BOARD_ROWS)) };
    unsafe {
        SendMessageW(list, LB_SETCURSEL, 0, 0);
        SendMessageW(
            hwnd,
            WM_COMMAND,
            (ids::BOARD_ROWS | (LBN_DBLCLK << 16)) as usize,
            list as LPARAM,
        );
    }
    require(
        TEST_OPEN_REQUEST.with(Cell::get) == Date::new(2024, 2, 29),
        "看板双击未发送对应日期",
    )?;
    require(
        fs::read(dir.join("tasks-v1.json")).map_err(|e| e.to_string())? == task_bytes,
        "只读看板改写共享待办",
    )?;
    require(
        fs::read(series.path()).map_err(|e| e.to_string())? == series_bytes,
        "只读看板改写重复任务",
    )?;
    let mut fields = leap.fields.clone();
    fields.title = "闰日任务已改名".into();
    todo.update(&leap.id, leap.revision, fields)
        .map_err(|e| format!("{e:?}"))?;
    require(refresh_task_view(), "同计数标题更新没有刷新版本")?;
    update_controls(hwnd);
    require(
        list_rows(hwnd).iter().any(|r| r.contains("已改名")),
        "同计数任务标题未刷新到原生看板",
    )?;
    fs::write(dir.join("tasks-v1.json"), b"").map_err(|e| e.to_string())?;
    require(refresh_task_view(), "损坏快照未触发原生刷新")?;
    update_controls(hwnd);
    let rows = list_rows(hwnd);
    require(
        rows.iter().any(|r| r.contains("已改名")) && rows.iter().any(|r| r.contains("上次成功")),
        "原生看板损坏回退未保留有效任务与异常说明",
    )?;
    require(
        fs::read(dir.join("tasks-v1.json"))
            .map_err(|e| e.to_string())?
            .is_empty(),
        "只读异常回退覆盖了损坏原记录",
    )?;
    Ok(())
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self, String> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("calendar38-native-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        Ok(Self(dir))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let root = std::env::temp_dir();
        if self.0.starts_with(&root) && self.0 != root {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
