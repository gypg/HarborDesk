//! Input capture, popup choices, and dispatch. All modal Win32 calls run outside a Ui borrow.
use super::*;
use crate::actions::{self, Action};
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
    let t = target(h, l as i16 as i32, (l >> 16) as i16 as i32);
    with(|u| u.pressed = t);
    if t.is_some() {
        SetCapture(h);
    }
}
pub(super) unsafe fn up(h: HWND, l: LPARAM) {
    let hit = target(h, l as i16 as i32, (l >> 16) as i16 as i32);
    let down = with(|u| u.pressed.take()).flatten();
    if GetCapture() == h {
        ReleaseCapture();
    }
    if down != hit {
        return;
    }
    match hit {
        Some(Target::Item(i)) => activate(h, i),
        Some(Target::Button(id)) => command(h, id),
        None => {}
    }
}
pub(super) unsafe fn activate(h: HWND, i: usize) {
    if let Some(a) = actions::primary(i) {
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
unsafe fn dispatch(h: HWND, i: usize, a: Action) {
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
    if let Err(e) = actions::execute(h, a, r) {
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
    let item =
        |id: usize, s: &str, flags: u32| AppendMenuW(m.0, MF_STRING | flags, id, wide(s).as_ptr());
    match i {
        1 => {
            update_menu(h);
            let src = GetSubMenu(GetMenu(h), 0);
            let opt = GetSubMenu(GetMenu(h), 1);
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
            item(0, &format!("Edge · {profile}"), MF_GRAYED);
            item(201, "新建窗口", 0);
            item(202, "新建 InPrivate 窗口", 0);
            AppendMenuW(m.0, MF_SEPARATOR, 0, null());
            item(203, "恢复默认 Edge 配置", 0);
        }
        _ => {
            let name = match i {
                0 => "打开 Windows 开始菜单",
                3 => "打开音乐文件夹",
                5 => "显示所有应用",
                6 => "打开控制中心",
                _ => return,
            };
            item(201, name, 0);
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
        (1, 101..=103 | 110..=112) => command(h, id),
        (_, 201) => activate(h, i),
        (2, 202) => dispatch(h, 2, Action::Edge(true)),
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
        let Some(i) = with(|u| u.selected.or(u.scene.hot)).flatten() else {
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
        let Some(Target::Item(i)) = target(h, p.x, p.y) else {
            return;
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
            if target(h, p.x, p.y) != Some(Target::Item(2)) {
                return Err("请把 Edge 程序或它的快捷方式放到 Edge 图标上。".into());
            }
            crate::edge::bind(&file)
        })
        .unwrap_or_else(|e| e);
    with(|u| u.notice = Some(msg));
    refresh(h);
}
