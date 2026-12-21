//! The same commands back the native menu, editor and hidden checks.
use super::*;
pub(super) const STYLE_LUME: i32 = 5100;
pub(super) const STYLE_GLASS: i32 = 5120;
pub(super) const LOCK: i32 = 5150;
pub(super) const RESET: i32 = 5151;
pub(super) const NEW: i32 = 5152;
pub(super) const PAUSE_ALL: i32 = 5153;
pub(super) const CLOSE: i32 = 5154;
pub(super) const SHOW_DATE: i32 = 5155;
pub(super) const HOUR24: i32 = 5156;
pub(super) const SHADOW: i32 = 5157;
pub(super) const SCALE: i32 = 5200;
pub(super) const MATERIAL: i32 = 5201;
pub(super) const COLOR: i32 = 5202;
pub(super) const ALPHA: i32 = 5203;
pub(super) const APPLY: i32 = 5204;
pub(super) const X: i32 = 5205;
pub(super) const Y: i32 = 5206;
pub(super) const POSITION: i32 = 5207;
pub(super) const FONT: i32 = 5208;
pub(super) const SIZE: i32 = 5209;
pub(super) const CENTER: i32 = 5160;
pub(super) const CENTER_X: i32 = 5161;
pub fn control_ids() -> Vec<i32> {
    let mut ids = vec![
        ID_EDIT, ID_START, ID_PAUSE, ID_RESUME, ID_RESET, SCALE, MATERIAL, COLOR, ALPHA, APPLY, X,
        Y, POSITION, FONT, SIZE,
    ];
    ids.extend(5300..5308);
    ids
}
unsafe fn append(menu: HMENU, id: i32, label: &str) -> Result<(), String> {
    if AppendMenuW(menu, MF_STRING, id as usize, wide(label).as_ptr()) == 0 {
        Err("写入时钟菜单失败".into())
    } else {
        Ok(())
    }
}
pub fn menu() -> Result<HMENU, String> {
    unsafe {
        let root = CreateMenu();
        if root == 0 {
            return Err("创建时钟菜单失败".into());
        }
        let result = (|| {
            for (family, title) in [
                (Family::Lume, "Lume 样式(&L)"),
                (Family::GlassBoard, "GlassBoard 样式(&G)"),
            ] {
                let pop = CreatePopupMenu();
                if pop == 0 {
                    return Err("创建样式菜单失败".into());
                }
                if AppendMenuW(root, MF_POPUP, pop as usize, wide(title).as_ptr()) == 0 {
                    DestroyMenu(pop);
                    return Err("挂载样式菜单失败".into());
                }
                for slot in 0..if family == Family::Lume { 12 } else { 13 } {
                    let style = Style { family, slot };
                    append(
                        pop,
                        (if family == Family::Lume {
                            STYLE_LUME
                        } else {
                            STYLE_GLASS
                        }) + slot as i32,
                        style.name(),
                    )?;
                    if style.retired() {
                        EnableMenuItem(
                            pop,
                            STYLE_LUME as u32 + slot as u32,
                            MF_BYCOMMAND | MF_GRAYED,
                        );
                    }
                }
            }
            let pop = CreatePopupMenu();
            if pop == 0 {
                return Err("创建外观菜单失败".into());
            }
            if AppendMenuW(
                root,
                MF_POPUP,
                pop as usize,
                wide("外观与实例(&W)").as_ptr(),
            ) == 0
            {
                DestroyMenu(pop);
                return Err("挂载外观菜单失败".into());
            }
            for (id, s) in [
                (LOCK, "锁定位置"),
                (SHOW_DATE, "显示日期"),
                (HOUR24, "24 小时制"),
                (SHADOW, "文字阴影"),
                (CENTER, "工作区居中"),
                (CENTER_X, "水平居中"),
                (RESET, "重置当前样式外观"),
                (NEW, "新建时钟（最多 16 个）"),
                (PAUSE_ALL, "隐藏全部并退出（下次恢复）"),
                (CLOSE, "关闭本时钟"),
            ] {
                append(pop, id, s)?;
            }
            Ok(root)
        })();
        if result.is_err() {
            DestroyMenu(root);
        }
        result
    }
}
pub fn sync_menu(hwnd: HWND) {
    if let Some((p, writable)) = with(|w| (w.appearance.clone(), !w.appearance_read_only)) {
        unsafe {
            let root = GetMenu(hwnd);
            let pop = GetSubMenu(root, 2);
            for (id, on) in [
                (LOCK, p.active().locked),
                (SHOW_DATE, p.active().show_date),
                (HOUR24, p.active().hour24),
                (SHADOW, p.active().text_shadow),
            ] {
                CheckMenuItem(
                    pop,
                    id as u32,
                    MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED },
                );
            }
            for id in [LOCK, SHOW_DATE, HOUR24, SHADOW, CENTER, CENTER_X, RESET] {
                EnableMenuItem(
                    pop,
                    id as u32,
                    MF_BYCOMMAND | if writable { MF_ENABLED } else { MF_GRAYED },
                );
            }
            for (family, index, first, count) in [
                (Family::Lume, 0, STYLE_LUME, 12),
                (Family::GlassBoard, 1, STYLE_GLASS, 13),
            ] {
                let sub = GetSubMenu(root, index);
                for slot in 0..count {
                    let s = Style {
                        family,
                        slot: slot as u8,
                    };
                    let id = (first + slot) as u32;
                    EnableMenuItem(
                        sub,
                        id,
                        MF_BYCOMMAND
                            | if writable && !s.retired() {
                                MF_ENABLED
                            } else {
                                MF_GRAYED
                            },
                    );
                    CheckMenuItem(
                        sub,
                        id,
                        MF_BYCOMMAND
                            | if p.style == s {
                                MF_CHECKED
                            } else {
                                MF_UNCHECKED
                            },
                    );
                }
            }
            EnableMenuItem(
                GetSystemMenu(hwnd, 0),
                SC_MOVE,
                MF_BYCOMMAND
                    | if p.active().locked {
                        MF_GRAYED
                    } else {
                        MF_ENABLED
                    },
            );
            for id in [NEW, PAUSE_ALL] {
                EnableMenuItem(
                    pop,
                    id as u32,
                    MF_BYCOMMAND
                        | if host::can_manage() {
                            MF_ENABLED
                        } else {
                            MF_GRAYED
                        },
                );
            }
            DrawMenuBar(hwnd);
        }
    }
}
fn make(hwnd: HWND, kind: &str, label: &str, id: i32, style: u32) -> Result<(), String> {
    let h = unsafe {
        CreateWindowExW(
            if kind == "EDIT" { WS_EX_CLIENTEDGE } else { 0 },
            wide(kind).as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | if kind == "STATIC" { 0 } else { WS_TABSTOP } | style,
            0,
            0,
            10,
            10,
            hwnd,
            id as isize,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if h == 0 {
        Err(format!("创建外观控件 {id} 失败"))
    } else {
        Ok(())
    }
}
pub fn create_editor(hwnd: HWND) -> Result<(), String> {
    for id in [SCALE, MATERIAL] {
        make(
            hwnd,
            "COMBOBOX",
            "",
            id,
            (CBS_DROPDOWNLIST | WS_VSCROLL as i32) as u32,
        )?;
    }
    for id in [COLOR, ALPHA, X, Y, FONT, SIZE] {
        make(hwnd, "EDIT", "", id, ES_AUTOHSCROLL as u32)?;
        unsafe {
            SendDlgItemMessageW(
                hwnd,
                id,
                0x00c5, // EM_SETLIMITTEXT
                if id == FONT { 120 } else { 16 },
                0,
            );
        }
    }
    make(hwnd, "BUTTON", "应用外观", APPLY, BS_PUSHBUTTON as u32)?;
    make(hwnd, "BUTTON", "应用位置", POSITION, BS_PUSHBUTTON as u32)?;
    unsafe {
        for n in SCALES {
            SendDlgItemMessageW(
                hwnd,
                SCALE,
                CB_ADDSTRING,
                0,
                wide(&format!("{n}%")).as_ptr() as isize,
            );
        }
        for s in ["无材质", "Liquid", "Frosted"] {
            SendDlgItemMessageW(hwnd, MATERIAL, CB_ADDSTRING, 0, wide(s).as_ptr() as isize);
        }
    }
    for (i, label) in [
        "缩放 50–300%",
        "材质",
        "颜色 #RRGGBB",
        "透明度",
        "X 坐标",
        "Y 坐标",
        "字体（空为默认）",
        "GB 字号",
    ]
    .iter()
    .enumerate()
    {
        make(hwnd, "STATIC", label, 5300 + i as i32, 0 /* SS_LEFT */)?;
    }
    sync_editor(hwnd);
    Ok(())
}
pub fn layout_editor(hwnd: HWND, y: i32, s: f32) {
    for (id, x, dy, w) in [
        (5300, 24, -18, 90),
        (5301, 108, -18, 94),
        (5302, 212, -18, 90),
        (5303, 312, -18, 75),
        (5304, 24, 32, 82),
        (5305, 116, 32, 82),
        (5306, 24, 82, 226),
        (5307, 260, 82, 95),
    ] {
        place(hwnd, id, x, y + dy, w, 18, s);
    }
    for (id, x, dy, w, h) in [
        (SCALE, 24, 0, 74, 420),
        (MATERIAL, 108, 0, 94, 120),
        (COLOR, 212, 0, 90, 26),
        (ALPHA, 312, 0, 40, 26),
        (APPLY, 360, 0, 78, 27),
        (X, 24, 50, 82, 26),
        (Y, 116, 50, 82, 26),
        (POSITION, 210, 50, 92, 27),
        (FONT, 24, 100, 226, 26),
        (SIZE, 260, 100, 52, 26),
    ] {
        place(hwnd, id, x, y + dy, w, h, s);
    }
}
fn text(hwnd: HWND, id: i32) -> String {
    let h = unsafe { GetDlgItem(hwnd, id) };
    let mut b = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, b.as_mut_ptr(), 256) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
fn set(hwnd: HWND, id: i32, v: &str) {
    unsafe {
        SetDlgItemTextW(hwnd, id, wide(v).as_ptr());
    }
}
pub fn sync_editor(hwnd: HWND) {
    if let Some((p, writable)) = with(|w| (w.appearance.active().clone(), !w.appearance_read_only))
    {
        unsafe {
            SendDlgItemMessageW(
                hwnd,
                SCALE,
                CB_SETCURSEL,
                SCALES.iter().position(|&n| n == p.scale).unwrap_or(5),
                0,
            );
            SendDlgItemMessageW(
                hwnd,
                MATERIAL,
                CB_SETCURSEL,
                match p.material {
                    Material::None => 0,
                    Material::Liquid => 1,
                    Material::Frosted => 2,
                },
                0,
            );
        }
        set(hwnd, COLOR, &format!("#{:06X}", p.color));
        set(hwnd, ALPHA, &p.alpha.to_string());
        set(hwnd, FONT, &p.font);
        set(hwnd, SIZE, &p.clock_size.to_string());
        let (x, y) = p.position.unwrap_or((0, 0));
        set(hwnd, X, &x.to_string());
        set(hwnd, Y, &y.to_string());
        for id in [
            SCALE, MATERIAL, COLOR, ALPHA, APPLY, X, Y, POSITION, FONT, SIZE,
        ] {
            unsafe {
                EnableWindow(GetDlgItem(hwnd, id), writable as i32);
            }
        }
    }
}
pub fn commit_appearance(hwnd: HWND, next: Preferences, resize: bool) -> Result<(), String> {
    next.validate()?;
    let old = with(|w| w.appearance.clone()).ok_or("时钟状态不存在")?;
    if with(|w| w.appearance_read_only) == Some(true) {
        return Err("外观记录只读".into());
    }
    if old == next {
        return with(|w| match w.appearance_store.as_mut() {
            Some(s) => s.save(next),
            None => Ok(()),
        })
        .unwrap_or_else(|| Err("时钟状态不存在".into()));
    }
    let mut previous_rect: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut previous_rect) } == 0 {
        return Err("读取外观回退位置失败".into());
    }
    // Apply native geometry first. A failed write restores the old native state.
    with(|w| w.appearance = next.clone());
    let geometry = if resize {
        frame::rescale(
            hwnd,
            base_size(),
            Prefs {
                locked: next.active().locked,
                scale: 100,
            },
            next.active().position,
            unsafe { GetDpiForWindow(hwnd) },
        )
    } else {
        Ok(())
    };
    let result = geometry
        .and_then(|_| {
            with(|w| match w.appearance_store.as_mut() {
                Some(s) => s.save(next.clone()),
                None => Ok(()),
            })
            .unwrap_or_else(|| Err("时钟状态消失".into()))
        })
        .and_then(|()| {
            if !harbor_widget_style::native::runtime::is_attached(hwnd) {
                return Ok(());
            }
            let a = next.active();
            let result = harbor_widget_style::native::runtime::update(hwnd, |p| {
                if a.locked != old.active().locked {
                    p.locked = a.locked;
                }
                if a.scale != old.active().scale {
                    p.scale = a.scale;
                }
                let appearance = &mut p.appearances[p.theme];
                if a.material != old.active().material {
                    appearance.material = match a.material {
                        Material::None => harbor_widget_style::Material::None,
                        Material::Liquid => harbor_widget_style::Material::LiquidGlass,
                        Material::Frosted => harbor_widget_style::Material::FrostedGlass,
                    };
                }
                if a.rgb() != old.active().rgb() {
                    appearance.text_color = a.rgb();
                }
                if let Some((x, y)) = a.position {
                    p.bounds.x = x;
                    p.bounds.y = y;
                }
            });
            if result.is_err() {
                // The rich clock catalog and common fields form one editor action.
                // A common Store conflict rolls the journal back with its own CAS.
                if let Some(Err(error)) =
                    with(|w| w.appearance_store.as_mut().map(|s| s.save(old.clone()))).flatten()
                {
                    return Err(format!("统一时钟样式冲突；原外观回退失败：{error}"));
                }
            }
            result
        });
    if let Err(e) = result {
        with(|w| {
            w.appearance = old.clone();
            w.status = format!("外观未保存：{e}");
        });
        if resize {
            unsafe {
                SetWindowPos(
                    hwnd,
                    0,
                    previous_rect.left,
                    previous_rect.top,
                    previous_rect.right - previous_rect.left,
                    previous_rect.bottom - previous_rect.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
        rebuild_fonts(hwnd);
        layout(hwnd);
        invalidate(hwnd);
        return Err(e);
    }
    with(|w| {
        w.cfg.position = next.active().position;
        w.status = format!(
            "{} · {}% · {}",
            next.style.name(),
            next.active().scale,
            if next.style.retired() {
                "旧槽按简约秒钟显示"
            } else {
                "外观已保存"
            }
        );
    });
    rebuild_fonts(hwnd);
    layout(hwnd);
    render::apply_material(hwnd);
    sync_menu(hwnd);
    invalidate(hwnd);
    Ok(())
}
fn editor_apply(hwnd: HWND) -> Result<(), String> {
    let mut p = with(|w| w.appearance.clone()).ok_or("时钟状态不存在")?;
    let a = p.active_mut();
    let si = unsafe { SendDlgItemMessageW(hwnd, SCALE, CB_GETCURSEL, 0, 0) };
    a.scale = *SCALES.get(si as usize).ok_or("请选择 50–300% 缩放")?;
    a.material = match unsafe { SendDlgItemMessageW(hwnd, MATERIAL, CB_GETCURSEL, 0, 0) } {
        0 => Material::None,
        1 => Material::Liquid,
        2 => Material::Frosted,
        _ => return Err("请选择材质".into()),
    };
    let color = text(hwnd, COLOR);
    let c = color.trim().trim_start_matches('#');
    if c.len() != 6 || !c.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("颜色须为 #RRGGBB".into());
    }
    a.color = u32::from_str_radix(c, 16).map_err(|e| e.to_string())?;
    a.alpha = text(hwnd, ALPHA)
        .trim()
        .parse()
        .map_err(|_| "透明度须为 0–255")?;
    a.custom_color = true;
    a.font = text(hwnd, FONT).trim().into();
    a.clock_size = text(hwnd, SIZE)
        .trim()
        .parse()
        .map_err(|_| "字号须为 28–100")?;
    commit_appearance(hwnd, p, true)
}
pub fn command(hwnd: HWND, id: i32, lp: LPARAM) -> bool {
    if id == LOCK && lp == 0 && harbor_widget_style::native::runtime::is_attached(hwnd) {
        if let Some(current) = harbor_widget_style::native::snapshot(hwnd) {
            if let Err(error) = harbor_widget_style::native::runtime::set_layout(
                hwnd,
                Prefs {
                    locked: !current.preferences.locked,
                    scale: current.preferences.scale,
                },
            ) {
                with(|w| w.status = error);
            }
        }
        return true;
    }

    if lp != 0 {
        if (id == APPLY || id == POSITION) && unsafe { IsWindowEnabled(GetDlgItem(hwnd, id)) } != 0
        {
            let result = if id == APPLY {
                editor_apply(hwnd)
            } else {
                (|| {
                    let x = text(hwnd, X).trim().parse().map_err(|_| "X 坐标无效")?;
                    let y = text(hwnd, Y).trim().parse().map_err(|_| "Y 坐标无效")?;
                    let mut p = with(|w| w.appearance.clone()).ok_or("时钟状态不存在")?;
                    p.active_mut().position = Some((x, y));
                    commit_appearance(hwnd, p, true)
                })()
            };
            if let Err(e) = result {
                with(|w| w.status = e);
                invalidate(hwnd);
            }
            return true;
        }
        return false;
    }
    if id == NEW || id == PAUSE_ALL {
        let r = host::request(if id == NEW {
            host::Action::Create
        } else {
            host::Action::Pause
        });
        if let Err(e) = r {
            with(|w| w.status = e);
            invalidate(hwnd);
        }
        return true;
    }
    if id == CLOSE {
        unsafe {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        return true;
    }
    let mut next = match with(|w| w.appearance.clone()) {
        Some(p) => p,
        None => return false,
    };
    let choice = if (STYLE_LUME..STYLE_LUME + 12).contains(&id) {
        Some(Style {
            family: Family::Lume,
            slot: (id - STYLE_LUME) as u8,
        })
    } else if (STYLE_GLASS..STYLE_GLASS + 13).contains(&id) {
        Some(Style {
            family: Family::GlassBoard,
            slot: (id - STYLE_GLASS) as u8,
        })
    } else {
        None
    };
    let result = if let Some(style) = choice {
        next.select(style)
    } else {
        let p = next.active_mut();
        match id {
            LOCK => p.locked = !p.locked,
            RESET => p.reset(),
            SHOW_DATE => p.show_date = !p.show_date,
            HOUR24 => p.hour24 = !p.hour24,
            SHADOW => p.text_shadow = !p.text_shadow,
            CENTER | CENTER_X => {
                let mut r: RECT = unsafe { zeroed() };
                unsafe {
                    GetWindowRect(hwnd, &mut r);
                }
                match frame::work_area(Some((r.left, r.top))) {
                    Ok(a) => {
                        p.position = Some((
                            a.left + (a.right - a.left - (r.right - r.left)) / 2,
                            if id == CENTER_X {
                                r.top
                            } else {
                                a.top + (a.bottom - a.top - (r.bottom - r.top)) / 2
                            },
                        ));
                    }
                    Err(e) => {
                        with(|w| w.status = e);
                        return true;
                    }
                }
            }
            _ => return false,
        }
        Ok(())
    };
    if let Err(e) = result.and_then(|_| commit_appearance(hwnd, next, true)) {
        with(|w| w.status = e);
        invalidate(hwnd);
    } else {
        sync_editor(hwnd);
    }
    true
}
