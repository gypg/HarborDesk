//! Per-LISTBOX hot row. The native list still owns selection, accessibility, the scroll bar and keyboard.
use super::*;
use windows_sys::Win32::UI::{
    Controls::WM_MOUSELEAVE,
    Input::KeyboardAndMouse::{
        GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    },
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const ID: usize = 0x4854;
// Keep the painted row on its own window. GetWindowSubclass is not exported by
// name in Win10's default (non-v6) common-controls activation context.
const HOT_ROW: *const u16 = windows_sys::w!("HarborDesk.Tray.HotRow");
thread_local! { static STAR_PRESS: std::cell::RefCell<Option<(HWND, shortlist::Item)>> = const {std::cell::RefCell::new(None)}; }

unsafe fn star(h: HWND, l: LPARAM) -> Option<(usize, shortlist::Item)> {
    let i = hit(h, l)?;
    let mut r: RECT = zeroed();
    if SendMessageW(h, LB_GETITEMRECT, i, (&mut r as *mut RECT) as isize) == -1 {
        return None;
    }
    let x = l as i16 as i32;
    let d = dpi(GetParent(h));
    if x < r.right - px(38, d) || x >= r.right - px(4, d) {
        return None;
    }
    app(|a| {
        if a.bookmarks.can_set() {
            a.rows.visible.get(i).cloned()
        } else {
            None
        }
    })
    .flatten()
    .map(|row| (i, row))
}

unsafe fn cancel_star(h: HWND) -> Option<shortlist::Item> {
    let old = STAR_PRESS.with(|p| {
        let mut p = p.borrow_mut();
        if p.as_ref().is_some_and(|(owner, _)| *owner == h) {
            p.take().map(|(_, item)| item)
        } else {
            None
        }
    });
    if old.is_some() && GetCapture() == h {
        ReleaseCapture();
    }
    old
}
pub(super) unsafe fn attach(h: HWND) {
    SetWindowSubclass(h, Some(handle), ID, 0);
}
pub(super) unsafe fn index(h: HWND) -> Option<usize> {
    (GetPropW(h, HOT_ROW) as usize).checked_sub(1)
}
unsafe fn hit(h: HWND, l: LPARAM) -> Option<usize> {
    let p = POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    };
    let mut r: RECT = zeroed();
    if GetClientRect(h, &mut r) == 0 || PtInRect(&r, p) == 0 {
        return None;
    }
    let nearest = SendMessageW(h, LB_ITEMFROMPOINT, 0, l);
    let i = nearest as u16 as usize;
    // LB_ITEMFROMPOINT also returns the nearest row in the blank space below the last item.
    (nearest >> 16 == 0
        && SendMessageW(h, LB_GETITEMRECT, i, (&mut r as *mut RECT) as isize) != -1
        && PtInRect(&r, p) != 0)
        .then_some(i)
}
unsafe fn update(h: HWND, next: Option<usize>) {
    let old = index(h);
    if old == next {
        return;
    }
    if let Some(n) = next {
        if SetPropW(h, HOT_ROW, (n + 1) as isize) == 0 {
            return;
        }
    } else {
        RemovePropW(h, HOT_ROW);
    }
    for n in [old, next].into_iter().flatten() {
        let mut r: RECT = zeroed();
        if SendMessageW(h, LB_GETITEMRECT, n, (&mut r as *mut RECT) as isize) != -1 {
            InvalidateRect(h, &r, 0);
        }
    }
    if old.is_none() && next.is_some() {
        let mut t = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: h,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut t);
    }
}
unsafe extern "system" fn handle(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match m {
        WM_CONTEXTMENU => {
            // 鼠标菜单先选择光标所在的当前行；键盘菜单保留当前选中身份。
            if l != -1 {
                let mut point = POINT { x: l as i16 as i32, y: (l >> 16) as i16 as i32 };
                ScreenToClient(h, &mut point);
                let local = ((point.y as u16 as u32) << 16 | point.x as u16 as u32) as LPARAM;
                if let Some(i) = hit(h, local) { SendMessageW(h, LB_SETCURSEL, i, 0); }
                else { return 0; }
            }
            native_action(GetParent(h), harbor_tray_bridge::Operation::ContextMenu);
            return 0;
        }
        WM_LBUTTONDOWN if let Some((i, row)) = star(h, l) => {
            let parent = GetParent(h);
            SetFocus(h);
            SendMessageW(h, LB_SETCURSEL, i, 0);
            detail(parent, true);
            STAR_PRESS.with(|p| *p.borrow_mut() = Some((h, row)));
            SetCapture(h);
            return 0;
        }
        WM_LBUTTONUP if let Some(down) = cancel_star(h) => {
            if let Some((_, row)) = star(h, l) {
                if down.same_key(&row) {
                    let parent = GetParent(h);
                    app(|a| a.bookmarks.set(parent, &row));
                    sync(parent);
                }
            }
            return 0;
        }
        WM_LBUTTONDBLCLK if star(h, l).is_some() => return 0,
        WM_MOUSEMOVE => update(h, hit(h, l)),
        WM_MOUSELEAVE | WM_NCMOUSEMOVE | WM_MOUSEWHEEL | WM_VSCROLL | WM_KEYDOWN | WM_SIZE
        | WM_CANCELMODE | WM_CAPTURECHANGED | LB_RESETCONTENT | LB_SETTOPINDEX | LB_SETCURSEL => {
            cancel_star(h);
            update(h, None)
        }
        WM_SHOWWINDOW if w == 0 => {
            cancel_star(h);
            update(h, None);
        }
        WM_NCDESTROY => {
            cancel_star(h);
            RemovePropW(h, HOT_ROW);
            RemoveWindowSubclass(h, Some(handle), ID);
        }
        _ => {}
    }
    DefSubclassProc(h, m, w, l)
}
