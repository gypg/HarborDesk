use super::*;
use harbor_task_series::SeriesStore;
use harbor_todo_core::{Query, Store as TodoStore};
fn require(b: bool, msg: &str) -> Result<(), String> {
    if b {
        Ok(())
    } else {
        Err(msg.into())
    }
}
fn t(s: &str) -> LocalTime {
    LocalTime::parse(s).unwrap()
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self, String> {
        let p = std::env::temp_dir().join(format!(
            "calendar48-native-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&p).map_err(|e| e.to_string())?;
        Ok(Self(p))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn widget(dir: &Path, selected: Date) -> Result<Widget, String> {
    let mut w = Widget::for_self_check(t("2024-12-31 10:00").date, selected)?;
    w.task_link = Some(TaskLink::open_in(dir).map_err(|e| format!("{e:?}"))?);
    w.task_view = w
        .task_link
        .as_mut()
        .unwrap()
        .refresh(&w.state.display_grid());
    w.schedule48 = Some(Host::open(dir)?);
    let layout = Store::open_in(&dir.join("layout"), Kind::Calendar)?;
    w.prefs = layout.prefs();
    w.layout = Some(layout);
    Ok(w)
}
fn editor_text(hwnd: HWND, cid: u32) -> String {
    let mut value = [0u16; 512];
    let n = unsafe {
        GetWindowTextW(
            GetDlgItem(hwnd, cid as i32),
            value.as_mut_ptr(),
            value.len() as i32,
        )
    };
    String::from_utf16_lossy(&value[..n.max(0) as usize])
}
fn axis_click(hwnd: HWND, id_value: &str) -> Result<(), String> {
    click(hwnd, ids::VIEW_DAY);
    let axis = unsafe { GetDlgItem(hwnd, ids::SCHEDULE_AXIS as i32) };
    let agenda = with_widget(|w| w.schedule48.as_ref().unwrap().agenda.clone()).unwrap();
    unsafe {
        SetScrollPos(axis, SB_VERT, 24 * 44 * 4, 1);
    }
    let hits = axis::hits(axis, &agenda);
    require(
        hits.iter()
            .filter(|h| agenda.rows[h.row].span.is_some())
            .all(|h| h.rect.top >= px(72, native::client_scale(hwnd, BASE))),
        "滚出视区的时间块覆盖表头命中区",
    )?;
    let hit = hits
        .iter()
        .find(|h| agenda.rows[h.row].source.id == id_value)
        .ok_or("坐标测试没有可见时间块")?;
    let x = (hit.rect.left + hit.rect.right) / 2;
    let y = (hit.rect.top + hit.rect.bottom) / 2;
    let point = ((y as u32) << 16 | x as u32) as LPARAM;
    unsafe {
        SendMessageW(axis, WM_LBUTTONUP, 0, point);
        SendMessageW(axis, WM_LBUTTONDBLCLK, 0, point);
    }
    let ed = editor::handle();
    require(
        ed != 0
            && editor_text(ed, editor::TITLE) == "跨年会议"
            && editor_text(ed, editor::START) == "2024-12-31 23:30"
            && editor_text(ed, editor::END) == "2025-01-01 01:00",
        "真实轴坐标双击未消费同一UUID起止时间",
    )?;
    editor_click(ed, editor::CANCEL);
    // A minute tick must not scroll a user's manually positioned axis.
    let position = unsafe { GetScrollPos(axis, SB_VERT) };
    NOW.with(|n| n.set(Some(t("2024-12-31 10:01"))));
    unsafe {
        SendMessageW(hwnd, WM_TIMER, TIMER_ID, 0);
    }
    require(
        unsafe { GetScrollPos(axis, SB_VERT) } == position,
        "时钟刷新重置了用户轴滚动",
    )?;
    Ok(())
}
fn editor_click(hwnd: HWND, cid: u32) {
    unsafe {
        SendMessageW(hwnd, WM_COMMAND, cid as usize, 0);
    }
}
fn create_task(hwnd: HWND) -> Result<String, String> {
    click(hwnd, ids::SCHEDULE_NEW);
    let ed = editor::handle();
    require(ed != 0, "新建日程没有打开原生编辑窗口")?;
    require(unsafe { IsWindowVisible(ed) } == 0, "隐藏编辑器意外显示")?;
    editor::set(ed, editor::TITLE, "跨年会议");
    editor::set(ed, editor::NOTES, "来自真实原生编辑器");
    editor::set(ed, editor::START, "2024-12-31 23:30");
    editor::set(ed, editor::END, "2025-01-01 01:00");
    unsafe {
        SendMessageW(GetDlgItem(ed, editor::REPEAT as i32), CB_SETCURSEL, 1, 0);
    }
    editor_click(ed, editor::SAVE);
    require(editor::handle() == 0, "日程原生保存未关闭编辑器")?;
    let dir = with_widget(|w| w.schedule48.as_ref().unwrap().dir.clone()).unwrap();
    let tasks = TodoStore::open(&dir)
        .and_then(|s| s.list(Query::All))
        .map_err(|e| e.to_string())?;
    require(tasks.len() == 1, "原生创建未写入共享待办或产生重复")?;
    Ok(tasks[0].id.clone())
}
fn select(hwnd: HWND, id_value: &str, day: Date) -> Result<(), String> {
    let index = with_widget(|w| {
        w.schedule48
            .as_ref()
            .unwrap()
            .agenda
            .rows
            .iter()
            .position(|r| r.source.id == id_value && r.day == day)
    })
    .flatten()
    .ok_or("看板缺少预期任务")?;
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, ids::BOARD_ROWS as i32),
            LB_SETCURSEL,
            index,
            0,
        );
    }
    with_widget(|w| w.schedule48.as_mut().unwrap().selected = Some((id_value.into(), day)));
    Ok(())
}
fn write_axis_readback(hwnd: HWND, label: &str) -> Result<(), String> {
    let Some(dir) = std::env::var_os("HARBOR_CALENDAR48_OUTPUT") else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    if !dir.is_absolute() {
        return Err("读回目录需要绝对路径".into());
    }
    let axis = unsafe { GetDlgItem(hwnd, ids::SCHEDULE_AXIS as i32) };
    let mut r: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(axis, &mut r) };
    let width = r.right.max(1);
    let height = r.bottom.max(1);
    unsafe {
        let dc = CreateCompatibleDC(0);
        if dc == 0 {
            return Err("创建轴读回DC失败".into());
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut data = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, 0, 0);
        if bitmap == 0 {
            DeleteDC(dc);
            return Err("创建轴读回DIB失败".into());
        }
        let old = SelectObject(dc, bitmap);
        axis::draw(axis, dc);
        GdiFlush();
        let pixels = std::slice::from_raw_parts(data as *const u32, (width * height) as usize);
        let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
        for p in pixels {
            ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(format!("{label}.ppm")), ppm).map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub(crate) fn run() -> Result<(), String> {
    let f = Fixture::new()?;
    let mut hwnd = 0;
    NOW.with(|n| n.set(Some(t("2024-12-31 10:00"))));
    TEST_TODAY.with(|d| d.set(Some(t("2024-12-31 10:00").date)));
    let result = (|| {
        hwnd = create_window(widget(&f.0, t("2024-12-31 10:00").date)?, false)?;
        let id_value = create_task(hwnd)?;
        let todo = TodoStore::open(&f.0).map_err(|e| e.to_string())?;
        let time_bytes = std::fs::read(f.0.join(schedule::FILE_NAME)).map_err(|e| e.to_string())?;
        require(
            TimeStore::open(&f.0)?.times().tasks.contains_key(&id_value),
            "时间侧车未消费共享UUID",
        )?;
        for (theme_index, theme) in CalendarTheme::ALL.into_iter().enumerate() {
            click(hwnd, THEME_MENU_FIRST + theme_index as u32);
            for (view_index, view) in BoardView::ALL.into_iter().enumerate() {
                click(hwnd, ids::VIEW_ALL + view_index as u32);
                update_controls(hwnd);
                let (agenda, actual) = with_widget(|w| {
                    (
                        w.schedule48.as_ref().unwrap().agenda.clone(),
                        w.state.preferences(),
                    )
                })
                .unwrap();
                require(
                    actual.theme == theme && actual.view == view,
                    "日程接入改变主题/视图",
                )?;
                require(agenda.total > 0, "日程板没有消费时间任务")?;
                let axis = unsafe { GetDlgItem(hwnd, ids::SCHEDULE_AXIS as i32) };
                if matches!(view, BoardView::Day | BoardView::Week) {
                    require(
                        unsafe { GetWindowLongW(axis, GWL_STYLE) as u32 } & WS_VISIBLE != 0,
                        "Day/Week 日程轴未显示",
                    )?;
                    require(!agenda.blocks().is_empty(), "Day/Week 起止时间未形成轴块")?;
                    unsafe {
                        SetScrollPos(axis, SB_VERT, 22 * 44, 1);
                    }
                    write_axis_readback(hwnd, &format!("theme-{theme_index}-{view_index}"))?;
                    if view == BoardView::Week {
                        require(
                            agenda.dates.first()
                                == Some(&with_widget(|w| w.state.board_range().0).unwrap()),
                            "周轴起始不符合主题",
                        )?;
                    }
                } else if view == BoardView::All {
                    require(
                        agenda.dates.len() == 14 && agenda.next.is_some(),
                        "All 两周或下一项未呈现",
                    )?;
                    let text = editor_text(hwnd, ids::BOARD_HEADING);
                    require(
                        text.contains("下一项：跨年会议") && text.contains("12-31 23:30"),
                        "All 原生标题未消费下一项名称和开始时间",
                    )?;
                }
            }
        }
        axis_click(hwnd, &id_value)?;
        click(hwnd, ids::VIEW_ALL);
        select(hwnd, &id_value, t("2024-12-31 00:00").date)?;
        todo.create(
            harbor_todo_core::TaskFields::new(
                "外部插入较早任务",
                "",
                Some(schedule::civil(t("2024-12-31 00:00").date)),
                None,
            )
            .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        force_refresh(hwnd);
        require(
            selected_row(hwnd).is_some_and(|r| r.source.id == id_value),
            "列表重排按旧行号切换到其他UUID",
        )?;
        click(hwnd, ids::SCHEDULE_EDIT);
        let ed = editor::handle();
        require(ed != 0, "原生编辑未消费所选任务")?;
        editor::set(ed, editor::TITLE, "草稿跨午夜保持");
        NOW.with(|n| n.set(Some(t("2025-01-01 00:10"))));
        TEST_TODAY.with(|d| d.set(Some(t("2025-01-01 00:10").date)));
        unsafe {
            SendMessageW(hwnd, WM_TIMECHANGE, 0, 0);
        }
        require(editor::handle() == ed, "天切换关闭草稿编辑器")?;
        // Simulate a concurrent sidecar writer, then verify failed UI Save
        // preserves the newer bytes and does not alter the shared task.
        let mut other = TimeStore::open(&f.0)?;
        let mut changed = other.times().clone();
        changed.tasks.get_mut(&id_value).unwrap().duration_minutes = 120;
        other.save(&changed)?;
        let before = std::fs::read(f.0.join("tasks-v1.json")).map_err(|e| e.to_string())?;
        let newer = std::fs::read(f.0.join(schedule::FILE_NAME)).map_err(|e| e.to_string())?;
        editor_click(ed, editor::SAVE);
        require(editor::handle() == ed, "冲突丢失编辑草稿")?;
        require(
            std::fs::read(f.0.join("tasks-v1.json")).map_err(|e| e.to_string())? == before,
            "冲突先改写共享任务",
        )?;
        require(
            std::fs::read(f.0.join(schedule::FILE_NAME)).map_err(|e| e.to_string())? == newer,
            "冲突覆盖较新时间侧车",
        )?;
        editor_click(ed, editor::RELOAD);
        editor_click(ed, editor::SAVE);
        require(editor::handle() == 0, "重载版本后未能保存原输入草稿")?;
        require(
            todo.get(&id_value).map_err(|e| e.to_string())?.fields.title == "草稿跨午夜保持",
            "天切换或重载清除了草稿",
        )?;
        NOW.with(|n| n.set(Some(t("2024-12-31 22:00"))));
        TEST_TODAY.with(|d| d.set(Some(t("2024-12-31 22:00").date)));
        unsafe {
            SendMessageW(hwnd, WM_TIMECHANGE, 0, 0);
        }
        select(hwnd, &id_value, t("2024-12-31 00:00").date)?;
        click(hwnd, ids::SCHEDULE_COMPLETE);
        require(
            !todo.get(&id_value).map_err(|e| e.to_string())?.completed,
            "完成重复项错误完成了整个共享源",
        )?;
        require(
            SeriesStore::open(&f.0)
                .and_then(|s| s.read())
                .map_err(|e| e.to_string())?
                .rules[0]
                .exceptions
                .contains_key(&schedule::civil(t("2024-12-31 00:00").date)),
            "原生完成未写重复例外",
        )?;
        for (i, percent) in harbor_widget_layout::SCALES.iter().enumerate() {
            handle_layout_command(hwnd, native::SCALE_FIRST + i as u32);
            click(hwnd, ids::VIEW_DAY);
            let axis = unsafe { GetDlgItem(hwnd, ids::SCHEDULE_AXIS as i32) };
            let mut r: RECT = unsafe { zeroed() };
            unsafe { GetWindowRect(axis, &mut r) };
            let scale = native::client_scale(hwnd, BASE);
            let disk = Store::open_in(&f.0.join("layout"), Kind::Calendar)?;
            require(
                with_widget(|w| w.prefs.scale) == Some(*percent)
                    && disk.prefs().scale == *percent
                    && (r.right - r.left - px(888, scale)).abs() <= 1
                    && (r.bottom - r.top - px(340, scale)).abs() <= 1,
                &format!("{percent}% 未真实保存/缩放日程轴"),
            )?;
            click(hwnd, ids::SCHEDULE_NEW);
            let ed = editor::handle();
            require(
                ed != 0 && editor_text(ed, editor::START).ends_with("09:00"),
                "缩放后原生编辑入口失效",
            )?;
            editor_click(ed, editor::CANCEL);
        }
        unsafe {
            DestroyWindow(hwnd);
        }
        hwnd = 0;
        let mut w = widget(&f.0, t("2025-01-01 00:00").date)?;
        w.state.set_preferences(CalendarPreferences {
            theme: CalendarTheme::Todo,
            view: BoardView::Day,
        });
        hwnd = create_window(w, false)?;
        require(
            with_widget(|w| {
                w.schedule48
                    .as_ref()
                    .unwrap()
                    .agenda
                    .rows
                    .iter()
                    .any(|r| r.source.id == id_value && r.span.is_some())
            })
            .unwrap_or(false),
            "重启未恢复真实时间块",
        )?;
        // Future/empty/damaged sidecars keep date-only UI usable and retain
        // original bytes through new-task entry and natural system close.
        for bad in [
            b"".as_slice(),
            b"{\"version\":99}".as_slice(),
            b"{".as_slice(),
        ] {
            std::fs::write(f.0.join(schedule::FILE_NAME), bad).map_err(|e| e.to_string())?;
            force_refresh(hwnd);
            update_controls(hwnd);
            click(hwnd, ids::SCHEDULE_NEW);
            require(editor::handle() == 0, "未来/坏记录仍允许破坏性日程写入")?;
            require(
                std::fs::read(f.0.join(schedule::FILE_NAME)).map_err(|e| e.to_string())? == bad,
                "坏/未来记录被原生入口改写",
            )?;
        }
        std::fs::write(f.0.join(schedule::FILE_NAME), time_bytes).map_err(|e| e.to_string())?;
        unsafe {
            DestroyWindow(hwnd);
        }
        hwnd = 0;
        for locked in [false, true] {
            for material in harbor_widget_style::Material::ALL {
                let mut w = widget(&f.0, t("2024-12-31 00:00").date)?;
                w.post_quit = true;
                w.prefs.locked = locked;
                hwnd = create_window(w, false)?;
                style::select_material(hwnd, material)?;
                click(hwnd, ids::SCHEDULE_NEW);
                require(editor::handle() != 0, "关闭路径没有创建真实编辑器")?;
                require(
                    unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0) } != 0,
                    "SC_CLOSE 入队失败",
                )?;
                loop_messages(hwnd)?;
                require(
                    unsafe { IsWindow(hwnd) } == 0
                        && editor::handle() == 0
                        && WIDGET.with(|w| w.borrow().is_none())
                        && style::snapshot(hwnd).is_none(),
                    "SC_CLOSE 留下 HWND、编辑器或 RefCell 状态",
                )?;
                hwnd = 0;
            }
        }
        println!("calendar48: 8 themes x 4 views; real axis coordinate double-click; 5 saved zoom choices with child bounds; create/edit/complete recurrence; clock correction/draft/conflict/restart; 8 queued SC_CLOSE natural WM_QUIT PASS");
        Ok(())
    })();
    if hwnd != 0 && unsafe { IsWindow(hwnd) } != 0 {
        close_editor(hwnd);
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    NOW.with(|n| n.set(None));
    TEST_TODAY.with(|d| d.set(None));
    result
}
pub(crate) fn process(dir: &Path, seed: bool) -> Result<(), String> {
    if !dir.is_absolute() {
        return Err("进程重启夹具需要绝对目录".into());
    }
    NOW.with(|n| n.set(Some(t("2024-12-31 10:00"))));
    let hwnd = create_window(widget(dir, t("2024-12-31 00:00").date)?, false)?;
    let result = (|| {
        if seed {
            let id = create_task(hwnd)?;
            std::fs::write(dir.join("process-task-id"), id).map_err(|e| e.to_string())?;
        } else {
            let id =
                std::fs::read_to_string(dir.join("process-task-id")).map_err(|e| e.to_string())?;
            let agenda = with_widget(|w| w.schedule48.as_ref().unwrap().agenda.clone()).unwrap();
            require(
                agenda.rows.iter().any(|r| {
                    r.source.id == id
                        && r.source.fields.title == "跨年会议"
                        && r.recurring
                        && r.span.is_some()
                }),
                "第二进程未恢复时间、共享UUID和重复规则",
            )?;
        }
        Ok(())
    })();
    unsafe {
        DestroyWindow(hwnd);
    }
    NOW.with(|n| n.set(None));
    result
}
