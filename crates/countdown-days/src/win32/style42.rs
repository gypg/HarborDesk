use super::*;
use harbor_widget_style::{Kind as StyleKind, Material, Store as StyleStore, FILE_NAME};
use std::{fs, path::PathBuf};
pub(super) fn attach(hwnd: HWND, visible: bool) -> Result<(), String> {
    if visible {
        style::attach_default(hwnd, StyleKind::CountdownDays, 0)?;
        let prefs = with(|w| w.prefs).unwrap_or_default();
        frame::rescale(
            hwnd,
            CLIENT_BASE,
            prefs,
            None,
            unsafe { GetDpiForWindow(hwnd) }.max(96),
        )?;
        style::activate(hwnd)
    } else {
        style::attach_memory(hwnd, StyleKind::CountdownDays, 0)
    }
}
pub(super) fn should_restore() -> Result<bool, String> {
    Ok(StyleStore::open_default(StyleKind::CountdownDays)?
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
        let p = std::env::temp_dir().join(format!("countdown-style42-{}-{n}", std::process::id()));
        fs::create_dir(&p).map_err(|e| e.to_string())?;
        Ok(Self(p))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn draft(hwnd: HWND) -> (String, String) {
    (text(hwnd, ids::TITLE_EDIT), text(hwnd, ids::DATE_EDIT))
}
fn text(hwnd: HWND, id: u32) -> String {
    let mut b = vec![0u16; 2048];
    let n = unsafe { GetWindowTextW(control(hwnd, id), b.as_mut_ptr(), b.len() as i32) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
pub(super) fn check() -> Result<(), String> {
    let f = Fixture::new()?;
    let date = Date::new(2024, 2, 29).unwrap();
    let data = f.0.join("data");
    let layout = f.0.join("layout");
    let mut hwnd = 0;
    SUPPRESS_UI.with(|s| s.set(true));
    SUPPRESS_QUIT.with(|s| s.set(true));
    TEST_TODAY.with(|s| s.set(Some(date)));
    let result = (|| {
        let mut events = Store::open_in(&data)?;
        let mut doc = Document::default();
        doc.add("旧记录", date)?;
        events.save(&doc)?;
        doc.add_with_options(
            "百日",
            date,
            EventOptions {
                mode: CountMode::Up,
                ..EventOptions::default()
            },
        )?;
        events.save(&doc)?;
        let v1 = fs::read(data.join("countdown-days-v1.json")).map_err(|e| e.to_string())?;
        let v2 = fs::read(data.join("countdown-days-v2.json")).map_err(|e| e.to_string())?;
        let mut ls = LayoutStore::open_in(&layout, Kind::CountdownDays)?;
        ls.save(Prefs {
            locked: true,
            scale: 125,
        })?;
        STATE.with(|s| {
            *s.borrow_mut() = Some(Widget::open_with_layout(
                &data,
                LayoutStore::open_in(&layout, Kind::CountdownDays),
            ))
        });
        hwnd = build(false)?;
        style::verify_lifecycle_matrix(hwnd, StyleKind::CountdownDays, &f.0.join("state-matrix"))?;
        style::attach_in(hwnd, StyleKind::CountdownDays, 0, &data)?;
        style::fixture_source(hwnd, true);
        style::activate(hwnd)?;
        set_text(hwnd, ids::TITLE_EDIT, "尚未保存的草稿");
        set_text(hwnd, ids::DATE_EDIT, "2028-02-29");
        let before = draft(hwnd);
        style::verify_materials(hwnd, "countdown")?;
        // Ignore data-position persistence in this material experiment, so
        // legacy v1/v2 bytes remain an exact oracle while layout menus run.
        with(|w| w.read_only = true);
        for (scale_index, percent) in harbor_widget_layout::SCALES.iter().enumerate() {
            require(
                layout_choice(hwnd, frame::SCALE_FIRST + scale_index as u32),
                "缩放菜单未路由",
            )?;
            let mut actual: RECT = unsafe { zeroed() };
            unsafe {
                GetWindowRect(hwnd, &mut actual);
            }
            require(
                style::snapshot(hwnd).is_some_and(|s| {
                    s.preferences.bounds.width == actual.right - actual.left
                        && s.preferences.bounds.height == actual.bottom - actual.top
                }),
                "倒数日缩放菜单未同步重启尺寸",
            )?;
            for index in 0..4 {
                unsafe {
                    SendMessageW(
                        hwnd,
                        WM_COMMAND,
                        (style::MATERIAL_FIRST + index) as usize,
                        0,
                    );
                }
                check_control_geometry(hwnd, *percent)?;
                require(draft(hwnd) == before, "材质/缩放清掉了倒数日草稿")?;
                require(
                    with(|w| w.document.clone()) == Some(doc.clone()),
                    "材质改动倒数日规则",
                )?;
                require(
                    unsafe { IsWindowVisible(hwnd) } == 0,
                    "倒数日样式自检窗口意外显示",
                )?;
            }
        }
        // Day rollover refresh remains independent of appearance and draft buffers.
        TEST_TODAY.with(|s| s.set(Date::new(2024, 3, 1)));
        unsafe {
            SendMessageW(hwnd, WM_TIMECHANGE, 0, 0);
        }
        require(draft(hwnd) == before, "天切换丢失草稿")?;
        let old = style::snapshot(hwnd).ok_or("样式宿主丢失")?;
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let mut other = StyleStore::open_in(&data, StyleKind::CountdownDays)?;
        let mut next = other.preferences().clone();
        next.appearances[0].text_color = 0xabcdef;
        other.save(&next)?;
        let bytes = fs::read(data.join(FILE_NAME)).map_err(|e| e.to_string())?;
        require(
            style::select_material(hwnd, Material::Solid).is_err(),
            "倒数日旧快照未拒写",
        )?;
        require(
            style::snapshot(hwnd)
                .is_some_and(|s| s.preferences == old.preferences && s.backend == old.backend),
            "保存失败未回退倒数日原生材质",
        )?;
        require(
            unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } == ex && draft(hwnd) == before,
            "保存失败改变透明状态或草稿",
        )?;
        require(
            fs::read(data.join(FILE_NAME)).map_err(|e| e.to_string())? == bytes,
            "旧快照覆盖新样式文件",
        )?;
        require(
            fs::read(data.join("countdown-days-v1.json")).map_err(|e| e.to_string())? == v1
                && fs::read(data.join("countdown-days-v2.json")).map_err(|e| e.to_string())? == v2,
            "样式覆盖倒数日 v1/v2 字节",
        )?;
        LayoutStore::open_in(&layout, Kind::CountdownDays)?.save(Prefs {
            locked: true,
            scale: 125,
        })?;
        unsafe {
            DestroyWindow(hwnd);
        }
        hwnd = 0;
        STATE.with(|s| {
            *s.borrow_mut() = Some(Widget::open_with_layout(
                &data,
                LayoutStore::open_in(&layout, Kind::CountdownDays),
            ))
        });
        hwnd = build(false)?;
        style::attach_in(hwnd, StyleKind::CountdownDays, 0, &data)?;
        style::fixture_source(hwnd, true);
        require(
            style::snapshot(hwnd).is_some_and(|s| s.preferences == next),
            "重启样式未恢复",
        )?;
        require(
            with(|w| w.prefs)
                == Some(Prefs {
                    locked: true,
                    scale: 125,
                })
                && with(|w| w.document.clone()) == Some(doc),
            "重启丢失旧锁定缩放或事件规则",
        )?;
        unsafe {
            SendMessageW(hwnd, style::SHUTDOWN_MESSAGE, 0, 0);
        }
        hwnd = 0;
        require(
            StyleStore::open_in(&data, StyleKind::CountdownDays)?
                .preferences()
                .enabled,
            "宿主退出错误禁用倒数日",
        )?;
        STATE.with(|s| {
            *s.borrow_mut() = Some(Widget::open_with_layout(
                &data,
                LayoutStore::open_in(&layout, Kind::CountdownDays),
            ))
        });
        hwnd = build(false)?;
        style::attach_in(hwnd, StyleKind::CountdownDays, 0, &data)?;
        unsafe {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        require(unsafe { IsWindow(hwnd) } == 0, "倒数日关闭失败")?;
        hwnd = 0;
        require(
            !StyleStore::open_in(&data, StyleKind::CountdownDays)?
                .preferences()
                .enabled,
            "倒数日关闭未保存禁用",
        )?;
        for locked in [false, true] {
            for (index, material) in Material::ALL.into_iter().enumerate() {
                STATE.with(|slot| {
                    *slot.borrow_mut() = Some(Widget::open_with_layout(
                        &data,
                        LayoutStore::open_in(&layout, Kind::CountdownDays),
                    ));
                });
                with(|w| w.prefs.locked = locked);
                hwnd = build(false)?;
                let dir = f.0.join(format!("system-close-{locked}-{index}"));
                style::attach_in(hwnd, StyleKind::CountdownDays, 0, &dir)?;
                style::fixture_source(hwnd, true);
                style::activate(hwnd)?;
                style::select_material(hwnd, material)?;
                require(
                    unsafe { IsWindowVisible(hwnd) } == 0,
                    "SC_CLOSE 窗口意外显示",
                )?;
                let table = accelerators()?;
                SUPPRESS_QUIT.with(|s| s.set(false));
                let queued = unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0) };
                let closed = if queued != 0 {
                    loop_messages(hwnd, table)
                } else {
                    Err("SC_CLOSE 入队失败".into())
                };
                SUPPRESS_QUIT.with(|s| s.set(true));
                unsafe { DestroyAcceleratorTable(table) };
                closed?;
                require(
                    unsafe { IsWindow(hwnd) } == 0
                        && STATE.with(|slot| slot.borrow().is_none())
                        && FONTS.with(|slot| slot.borrow().is_none())
                        && style::snapshot(hwnd).is_none(),
                    "SC_CLOSE 自然退出后 HWND 或 RefCell 状态残留",
                )?;
                hwnd = 0;
                require(
                    !StyleStore::open_in(&dir, StyleKind::CountdownDays)?
                        .preferences()
                        .enabled,
                    "SC_CLOSE 没有持久化禁用状态",
                )?;
            }
        }
        println!(
            "countdown42 queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed"
        );
        Ok(())
    })();
    if hwnd != 0 && unsafe { IsWindow(hwnd) } != 0 {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    drop_state();
    SUPPRESS_UI.with(|s| s.set(false));
    SUPPRESS_QUIT.with(|s| s.set(false));
    TEST_TODAY.with(|s| s.set(None));
    result
}
