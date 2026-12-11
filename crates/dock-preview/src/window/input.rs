//! Input capture, popup choices, and dispatch. All modal Win32 calls run outside a Ui borrow.
use super::*;
use crate::actions::{self, Action};
use harbor_dock_pins::{gesture::End, Key};
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Item(usize),
    Button(u32),
}
unsafe fn target(h: HWND, x: i32, y: i32) -> Option<Target> {
    let (x, y) = view(h).pos(x, y);
    if (277.0..313.0).contains(&y) {
        BUTTONS
            .iter()
            .find(|(l, r, _, _)| x >= *l as f32 && x < *r as f32)
            .map(|b| Target::Button(b.2))
    } else {
        with(|u| u.scene.hit(x, y)).flatten().map(Target::Item)
    }
}
pub(super) unsafe fn down(h: HWND, l: LPARAM) {
    // A new press replaces a lost/incomplete press. Never carry an old
    // item's gesture over to a toolbar button or an empty patch of window.
    if pin_ui::cancel(h) && GetCapture() == h {
        ReleaseCapture();
    }
    let t = target(h, l as i16 as i32, (l >> 16) as i16 as i32);
    with(|u| u.pressed = t);
    if let Some(Target::Item(id)) = t {
        pin_ui::arm(h, id, l);
    }
    if t.is_some() {
        SetCapture(h);
    }
}
pub(super) unsafe fn up(h: HWND, l: LPARAM) {
    let hit = target(h, l as i16 as i32, (l >> 16) as i16 as i32);
    let down = with(|u| u.pressed.take()).flatten();
    let result = pin_ui::finish(
        h,
        l,
        match hit {
            Some(Target::Item(id)) => Some(id),
            _ => None,
        },
    );
    if GetCapture() == h {
        ReleaseCapture();
    }
    match result {
        End::Move { key, to } => pin_ui::apply_move(h, key, to),
        End::Click(k) => {
            if let Some(id) = with(|u| u.scene.handle(k)).flatten() {
                activate(h, id);
            }
        }
        End::Cancel => {
            if let (Some(Target::Button(a)), Some(Target::Button(b))) = (down, hit) {
                if a == b {
                    command(h, a);
                    return;
                }
            }
            if down.is_some() {
                refresh(h);
                animate(h);
            }
        }
    }
}
pub(super) unsafe fn activate(h: HWND, i: usize) {
    let local = with(|u| u.scene.key(i)).flatten().and_then(|k| {
        if let Key::App(id) = k {
            Some(Action::Pinned(id))
        } else {
            None
        }
    });
    if let Some(a) = local.or_else(|| actions::primary(i)) {
        dispatch(h, i, a);
    }
}
unsafe fn anchor(h: HWND, i: usize) -> Option<harbor_control_center::Bounds> {
    let r = with(|u| u.scene.slots[i])?;
    let v = view(h);
    let r = v.rect(r.x, r.y, r.x + r.width, r.y + r.height);
    let mut a = POINT {
        x: r.left,
        y: r.top,
    };
    let mut b = POINT {
        x: r.right,
        y: r.bottom,
    };
    if ClientToScreen(h, &mut a) == 0 || ClientToScreen(h, &mut b) == 0 {
        return None;
    }
    Some(harbor_control_center::Bounds {
        left: a.x,
        top: a.y,
        right: b.x,
        bottom: b.y,
    })
}
pub(super) unsafe fn dispatch(h: HWND, i: usize, a: Action) {
    let fake = with(|u| {
        u.selected = Some(i);
        u.notice = None;
        if let Some(log) = &mut u.action_log {
            log.push(a);
            true
        } else {
            false
        }
    })
    .unwrap_or(true);
    refresh(h);
    if fake {
        return;
    }
    let r = anchor(h, i);
    if a == Action::Appearance {
        if let Some(r) = r {
            popup(
                h,
                i,
                POINT {
                    x: r.left,
                    y: r.bottom,
                },
            );
        }
        return;
    }
    let program = if let Action::Pinned(id) = a {
        with(|u| u.layout.program(Key::App(id)).cloned()).flatten()
    } else {
        None
    };
    if let Err(e) = actions::execute(h, a, r, program.as_ref()) {
        with(|u| u.notice = Some(e));
        refresh(h);
    }
}
struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            DestroyMenu(self.0);
        }
    }
}
unsafe fn popup(h: HWND, i: usize, pt: POINT) {
    let m = Menu(CreatePopupMenu());
    if m.0 == 0 {
        return;
    }
    update_menu(h);
    let item =
        |id: usize, s: &str, flags: u32| AppendMenuW(m.0, MF_STRING | flags, id, wide(s).as_ptr());
    match i {
        1 => {
            let src = GetSubMenu(edge_host::menu(h), 0);
            let opt = GetSubMenu(edge_host::menu(h), 1);
            for (id, name) in [
                (101, "透明"),
                (102, "磨砂"),
                (103, "液态"),
                (110, "显示倒影"),
                (111, "减少动态效果"),
                (112, "折射网格"),
            ] {
                let menu = if id < 110 { src } else { opt };
                item(
                    id,
                    name,
                    GetMenuState(menu, id as u32, MF_BYCOMMAND) & MF_CHECKED,
                );
            }
        }
        2 => {
            let profile = crate::edge::current_label().unwrap_or_else(|e| e);
            item(
                0,
                &format!("Edge · {}", profile.replace('&', "&&")),
                MF_GRAYED,
            );
            item(201, "新建窗口", 0);
            item(202, "新建 InPrivate 窗口", 0);
            AppendMenuW(m.0, MF_SEPARATOR, 0, null());
            item(214, "打开绑定 Edge 配置；按 Ctrl+H 查看历史记录", 0);
            item(
                215,
                "在这个 Edge 窗口按 Ctrl+Shift+T 恢复关闭的标签页",
                MF_GRAYED,
            );
            item(216, "查看系统最近和常用文档", 0);
            AppendMenuW(m.0, MF_SEPARATOR, 0, null());
            item(203, "恢复默认 Edge 配置", 0);
        }
        7.. => {
            let Some(title) = with(|u| {
                let name = u.scene.name(i);
                if u.scene.pin_art(i).is_some_and(|art| art.is_badge()) {
                    format!("{name} · 通用图标")
                } else {
                    name.to_owned()
                }
            }) else {
                return;
            };
            item(0, &title.replace('&', "&&"), MF_GRAYED);
            item(201, "打开应用", 0);
            AppendMenuW(m.0, MF_SEPARATOR, 0, null());
            item(204, "从 Dock 移除", 0);
        }
        _ => {
            let name = match i {
                0 => "打开 Windows 开始菜单",
                3 => "打开本地音乐队列",
                5 => "搜索应用",
                6 => "打开控制中心",
                _ => return,
            };
            item(201, name, 0);
            if i == 3 {
                item(207, "打开音乐文件夹", 0);
            }
            if i == 5 {
                item(206, "打开系统应用文件夹", 0);
            }
            if i == 6 {
                for &(id, label, action) in actions::PANELS {
                    if action != Action::Center {
                        item(id as usize, label, 0);
                    }
                }
            }
        }
    }
    if edge_host::active() || i == 1 {
        AppendMenuW(m.0, MF_SEPARATOR, 0, null());
        item(
            113,
            if edge_host::active() {
                "还原为窗口\tF8"
            } else {
                "切换为贴边 Dock\tF8"
            },
            0,
        );
        if edge_host::active() {
            item(140, "退出 Dock", 0);
        }
    }
    if with(|u| i < u.scene.slots.len()).unwrap_or(false) {
        let (label, flags) = with(|u| startup_pref::menu_item(&u.startup))
            .unwrap_or_else(|| ("下次启动时贴边".into(), 0));
        AppendMenuW(m.0, MF_SEPARATOR, 0, null());
        item(114, &label, flags);
        let appearance = with(|u| appearance_pref::menu_items(&u.appearance));
        if let Some(items) = appearance {
            for (id, label, flags) in items {
                item(id as usize, &label, flags);
            }
        }
    }
    let id = TrackPopupMenu(
        m.0,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        h,
        null(),
    ) as u32;
    choice(h, i, id);
}
pub(super) unsafe fn choice(h: HWND, i: usize, id: u32) {
    match (i, id) {
        (_, 113 | 140) => command(h, id),
        (_, 114 | appearance_pref::SAVE | appearance_pref::CLEAR) => command(h, id),
        (6, id) if actions::panel(id).is_some() => command(h, id),
        (5, 206) => dispatch(h, i, Action::SystemApps),
        (3, 207) => dispatch(h, i, Action::MusicFolder),
        (1, 101..=103 | 110..=112) => command(h, id),
        (_, 201) => activate(h, i),
        (6, 205) => dispatch(h, i, Action::Weather),
        (7.., 204) => {
            if let Some(k) = with(|u| u.scene.key(i)).flatten() {
                let note = pin_ui::remove(k).unwrap_or_else(|e| e);
                with(|u| u.notice = Some(note));
                refresh(h);
            }
        }
        (2, 202) => dispatch(h, 2, Action::Edge(true)),
        (2, 214) => dispatch(h, 2, Action::EdgeHistory),
        (2, 216) => dispatch(h, 2, Action::EdgeDocuments),
        (2, 203) => {
            let msg = crate::edge::reset()
                .map(|_| "已恢复默认 Edge 配置".to_string())
                .unwrap_or_else(|e| e);
            with(|u| u.notice = Some(msg));
            refresh(h);
        }
        _ => {}
    }
}
pub(super) unsafe fn context(h: HWND, l: LPARAM) {
    let (i, pt) = if l == -1 {
        let Some(i) = with(|u| {
            u.selected
                .or(u.scene.hot)
                .or_else(|| u.edge.as_ref().map(|_| 1))
        })
        .flatten() else {
            return;
        };
        let Some(r) = anchor(h, i) else { return };
        (
            i,
            POINT {
                x: r.left,
                y: r.bottom,
            },
        )
    } else {
        let pt = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        let mut p = pt;
        if ScreenToClient(h, &mut p) == 0 {
            return;
        }
        let i = match target(h, p.x, p.y) {
            Some(Target::Item(i)) => i,
            _ if edge_host::active() => 1,
            _ => return,
        };
        (i, pt)
    };
    with(|u| u.selected = Some(i));
    refresh(h);
    popup(h, i, pt);
}
pub(super) unsafe fn drop_file(h: HWND, w: WPARAM) {
    let msg = actions::drop_path(w as isize)
        .and_then(|(p, file)| {
            if target(h, p.x, p.y) == Some(Target::Item(2)) {
                return crate::edge::bind(&file)
                    .map_err(|e| format!("{e} 普通应用请放到其他图标或间隙。"));
            }
            let (x, y) = view(h).pos(p.x, p.y);
            let at = with(|u| u.scene.insertion(x, y, None))
                .flatten()
                .ok_or("请把应用放到 Dock 图标或间隙上。")?;
            pin_ui::pin(&file, at)
        })
        .unwrap_or_else(|e| e);
    with(|u| u.notice = Some(msg));
    refresh(h);
}
