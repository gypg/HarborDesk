//! Shared window behaviour for standalone widgets. Scaling changes the client
//! layout, not Windows' text-size settings or the monitor's DPI.
mod fonts;
pub use fonts::{ControlFonts, FontRole};

use crate::{Prefs, SCALES};
use std::{
    mem::{size_of, zeroed},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

pub const LOCK: u32 = 4700;
pub const SCALE_FIRST: u32 = 4710;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn choice(old: Prefs, id: u32) -> Option<Prefs> {
    if id == LOCK {
        Some(Prefs {
            locked: !old.locked,
            ..old
        })
    } else {
        SCALES
            .get(id.checked_sub(SCALE_FIRST)? as usize)
            .map(|&scale| Prefs { scale, ..old })
    }
}

/// Attach to the widget's own menu bar. DestroyWindow releases it. On error
/// no unmanaged menu is left behind.
pub fn menu() -> Result<HMENU, String> {
    unsafe {
        let root = CreateMenu();
        let pop = CreatePopupMenu();
        if root == 0 || pop == 0 {
            if root != 0 {
                DestroyMenu(root);
            }
            if pop != 0 {
                DestroyMenu(pop);
            }
            return Err("创建组件菜单失败".into());
        }
        let append =
            |id: u32, s: &str| AppendMenuW(pop, MF_STRING, id as usize, wide(s).as_ptr()) != 0;
        let ok = append(LOCK, "锁定位置(&L)")
            && AppendMenuW(pop, MF_SEPARATOR, 0, null()) != 0
            && SCALES
                .iter()
                .enumerate()
                .all(|(i, n)| append(SCALE_FIRST + i as u32, &format!("缩放 {n}%")))
            && AppendMenuW(root, MF_POPUP, pop as usize, wide("组件(&W)").as_ptr()) != 0;
        if !ok {
            DestroyMenu(pop);
            DestroyMenu(root);
            return Err("写入组件菜单失败".into());
        }
        Ok(root)
    }
}

/// Widget preferences are independent from its data file. A newer widget
/// data schema need not disable safe layout actions, or vice versa.
pub fn sync_menu(h: HWND, p: Prefs, writable: bool) {
    unsafe {
        let pop = GetSubMenu(GetMenu(h), 0);
        if pop == 0 {
            return;
        }
        CheckMenuItem(
            pop,
            LOCK,
            MF_BYCOMMAND | if p.locked { MF_CHECKED } else { MF_UNCHECKED },
        );
        let f = MF_BYCOMMAND | if writable { MF_ENABLED } else { MF_GRAYED };
        EnableMenuItem(pop, LOCK, f);
        for (i, v) in SCALES.iter().enumerate() {
            let id = SCALE_FIRST + i as u32;
            EnableMenuItem(pop, id, f);
            if *v == p.scale {
                CheckMenuRadioItem(
                    pop,
                    SCALE_FIRST,
                    SCALE_FIRST + SCALES.len() as u32 - 1,
                    id,
                    MF_BYCOMMAND,
                );
            }
        }
        let sys = GetSystemMenu(h, 0);
        if sys != 0 {
            EnableMenuItem(
                sys,
                SC_MOVE,
                MF_BYCOMMAND | if p.locked { MF_GRAYED } else { MF_ENABLED },
            );
        }
    }
}

/// Handle user-initiated moves only. Do not filter all WINDOWPOSCHANGING:
/// work-area recovery, DPI changes and explicit scaling still need to fit.
/// # Safety
/// `l` must be the original LPARAM for `msg` from this widget's WndProc.
pub unsafe fn locked_move(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if w as u32 == HTCAPTION => Some(0),
        WM_SYSCOMMAND if w as u32 & 0xfff0 == SC_MOVE => Some(0),
        WM_MOVING if l != 0 => {
            let r = l as *mut RECT;
            if GetWindowRect(h, r) != 0 {
                Some(1)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn fitted(
    work: RECT,
    origin: Option<(i32, i32)>,
    ideal: f64,
    base: [i32; 2],
    nc: [i32; 2],
    margin: i32,
) -> Result<RECT, String> {
    let aw = work
        .right
        .checked_sub(work.left)
        .ok_or("无效的显示器宽度")?;
    let ah = work
        .bottom
        .checked_sub(work.top)
        .ok_or("无效的显示器高度")?;
    if base.iter().any(|&v| v <= 0)
        || aw <= nc[0]
        || ah <= nc[1]
        || !ideal.is_finite()
        || ideal <= 0.
    {
        return Err("组件不能放入当前工作区".into());
    }
    let k = ideal
        .min((aw - nc[0]) as f64 / base[0] as f64)
        .min((ah - nc[1]) as f64 / base[1] as f64);
    let w = ((base[0] as f64 * k).round() as i32).max(1) + nc[0];
    let h = ((base[1] as f64 * k).round() as i32).max(1) + nc[1];
    let (x, y) = origin.unwrap_or((
        work.right - w - margin.min(aw - w),
        work.bottom - h - margin.min(ah - h),
    ));
    let left = x.clamp(work.left, work.right - w);
    let top = y.clamp(work.top, work.bottom - h);
    Ok(RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    })
}

/// Size the content in widget DIPs and keep a complete menu/title on the
/// monitor. The effective content scale may be smaller than the saved choice
/// on a small work area; the preference itself is not overwritten.
pub fn placement(
    base: [i32; 2],
    p: Prefs,
    dpi: u32,
    style: u32,
    ex_style: u32,
    area: RECT,
    origin: Option<(i32, i32)>,
    margin: i32,
) -> Result<RECT, String> {
    let mut nc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let dpi = dpi.max(48);
    if unsafe { AdjustWindowRectExForDpi(&mut nc, style, 1, ex_style, dpi) } == 0 {
        return Err(format!(
            "读取组件边框尺寸：{}",
            std::io::Error::last_os_error()
        ));
    }
    fitted(
        area,
        origin,
        dpi as f64 / 96. * p.scale as f64 / 100.,
        base,
        [nc.right - nc.left, nc.bottom - nc.top],
        (margin.max(0) as f64 * dpi as f64 / 96.).round() as i32,
    )
}

pub fn work_area(at: Option<(i32, i32)>) -> Result<RECT, String> {
    unsafe {
        let pt = at.map_or(POINT { x: 0, y: 0 }, |(x, y)| POINT { x, y });
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if mon == 0 || GetMonitorInfoW(mon, &mut info) == 0 {
            Err("读取组件工作区失败".into())
        } else {
            Ok(info.rcWork)
        }
    }
}

pub fn rescale(
    h: HWND,
    base: [i32; 2],
    p: Prefs,
    anchor: Option<(i32, i32)>,
    dpi: u32,
) -> Result<(), String> {
    unsafe {
        if IsIconic(h) != 0 {
            return Ok(());
        }
        let mut old: RECT = zeroed();
        if GetWindowRect(h, &mut old) == 0 {
            return Err("读取组件位置失败".into());
        }
        let at = anchor.or(Some((old.left, old.top)));
        let r = placement(
            base,
            p,
            dpi,
            GetWindowLongW(h, GWL_STYLE) as u32,
            GetWindowLongW(h, GWL_EXSTYLE) as u32,
            work_area(at)?,
            at,
            0,
        )?;
        if SetWindowPos(
            h,
            0,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_NOZORDER,
        ) == 0
        {
            Err(format!(
                "调整组件尺寸失败：{}",
                std::io::Error::last_os_error()
            ))
        } else {
            Ok(())
        }
    }
}

pub fn client_scale(h: HWND, base: [i32; 2]) -> f32 {
    unsafe {
        let mut r: RECT = zeroed();
        if GetClientRect(h, &mut r) == 0
            || r.right < 1
            || r.bottom < 1
            || base.iter().any(|&v| v < 1)
        {
            return GetDpiForWindow(h).max(96) as f32 / 96.;
        }
        (r.right as f32 / base[0] as f32).min(r.bottom as f32 / base[1] as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locking_intercepts_caption_drag_and_corrects_a_move_rect_in_the_owning_process() {
        struct PrivateWindow(HWND);
        impl Drop for PrivateWindow {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }

        unsafe {
            let h = CreateWindowExW(
                WS_EX_NOACTIVATE,
                wide("STATIC").as_ptr(),
                null(),
                WS_POPUP,
                35,
                45,
                200,
                90,
                0,
                0,
                0,
                null(),
            );
            assert_ne!(h, 0, "{}", std::io::Error::last_os_error());
            let _owner = PrivateWindow(h);
            assert_eq!(
                locked_move(h, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0),
                Some(0)
            );
            assert_eq!(locked_move(h, WM_SYSCOMMAND, SC_MOVE as usize, 0), Some(0));
            assert_eq!(locked_move(h, WM_SYSCOMMAND, SC_CLOSE as usize, 0), None);
            assert_eq!(locked_move(h, WM_MOVING, 0, 0), None);
            let mut old: RECT = zeroed();
            assert_ne!(GetWindowRect(h, &mut old), 0);
            let mut proposed = RECT {
                left: 5,
                top: 15,
                right: 205,
                bottom: 105,
            };
            assert_eq!(
                locked_move(h, WM_MOVING, 0, &mut proposed as *mut RECT as LPARAM),
                Some(1)
            );
            assert_eq!(
                [proposed.left, proposed.top, proposed.right, proposed.bottom],
                [old.left, old.top, old.right, old.bottom]
            );
            assert_eq!(IsWindowVisible(h), 0);
        }
    }
    #[test]
    fn fit_keeps_aspect_and_nonclient_on_a_small_negative_monitor() {
        let a = RECT {
            left: -600,
            top: -10,
            right: 0,
            bottom: 390,
        };
        let r = fitted(a, Some((-23, 300)), 3., [400, 300], [12, 40], 24).unwrap();
        assert_eq!([r.left, r.top, r.right, r.bottom], [-492, -10, 0, 390]);
        let b = fitted(a, None, 0.75, [400, 300], [12, 40], 24).unwrap();
        assert_eq!([b.right - b.left, b.bottom - b.top], [312, 265]);
    }
    #[test]
    fn command_changes_only_requested_preference() {
        let p = Prefs::default();
        let q = choice(p, LOCK).unwrap();
        assert!(q.locked);
        for (n, &s) in SCALES.iter().enumerate() {
            let z = choice(q, SCALE_FIRST + n as u32).unwrap();
            assert!(z.locked);
            assert_eq!(z.scale, s);
        }
        assert!(choice(q, u32::MAX).is_none());
    }
}
