//! Per-LISTBOX hot row. The native list still owns selection, accessibility, the scroll bar and keyboard.
use super::*;
use windows_sys::Win32::UI::{
    Controls::WM_MOUSELEAVE,
    Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const ID: usize = 0x4854;
// Keep the painted row on its own window. GetWindowSubclass is not exported by
// name in Win10's default (non-v6) common-controls activation context.
const HOT_ROW: *const u16 = windows_sys::w!("HarborDesk.Tray.HotRow");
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
        WM_MOUSEMOVE => update(h, hit(h, l)),
        WM_MOUSELEAVE | WM_NCMOUSEMOVE | WM_MOUSEWHEEL | WM_VSCROLL | WM_KEYDOWN | WM_SIZE
        | WM_CANCELMODE | WM_CAPTURECHANGED | LB_RESETCONTENT | LB_SETTOPINDEX | LB_SETCURSEL => {
            update(h, None)
        }
        WM_SHOWWINDOW if w == 0 => update(h, None),
        WM_NCDESTROY => {
            RemovePropW(h, HOT_ROW);
            RemoveWindowSubclass(h, Some(handle), ID);
        }
        _ => {}
    }
    DefSubclassProc(h, m, w, l)
}
