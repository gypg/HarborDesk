//! Owns the window-mode transition. The shell's taskbar, work area and
//! desktop settings are read-only; only our own HWND changes geometry.
use super::*;
use harbor_dock_core::{surface::HEADROOM, BAR_HEIGHT};

type Part = [i32; 5]; // left, top, right, bottom, corner diameter (physical pixels)
pub(super) const REANCHOR: u32 = WM_APP + 351;
pub(super) struct State {
    rect: RECT,
    work: RECT,
    style: i32,
    ex: i32,
    menu: HMENU,
    _events: fullscreen::Watch,
    shape: Vec<Part>,
    pub(super) yielded: bool,
}

pub(super) fn active() -> bool {
    with(|u| u.edge.is_some()).unwrap_or(false)
}
pub(super) unsafe fn menu(h: HWND) -> HMENU {
    with(|u| u.edge.as_ref().map(|s| s.menu))
        .flatten()
        .unwrap_or_else(|| GetMenu(h))
}

fn bounds(work: RECT, dpi: u32) -> Option<[i32; 4]> {
    let (aw, ah) = (
        work.right.checked_sub(work.left)?,
        work.bottom.checked_sub(work.top)?,
    );
    if aw < 1 || ah < 1 {
        return None;
    }
    let scale = (dpi.clamp(48, 384) as f64 / 96.)
        .min(aw as f64 / WIDTH as f64)
        .min(ah as f64 / (chrome::EDGE_H + 8) as f64);
    let px = |n: i32| (n as f64 * scale).round() as i32;
    let (w, h) = (
        px(WIDTH as i32).clamp(1, aw),
        px(chrome::EDGE_H).clamp(1, ah),
    );
    Some([
        work.left + (aw - w) / 2,
        work.bottom - h - px(8).min(ah - h),
        w,
        h,
    ])
}

pub(super) unsafe fn anchor(h: HWND) -> Result<(), String> {
    let area = monitor_work(h)?;
    let [x, y, w, ht] = bounds(area, GetDpiForWindow(h).max(96)).ok_or("工作区尺寸无效")?;
    if SetWindowPos(
        h,
        HWND_TOPMOST,
        x,
        y,
        w,
        ht,
        SWP_NOACTIVATE | SWP_FRAMECHANGED,
    ) == 0
    {
        return Err(format!("贴边定位失败：{}", std::io::Error::last_os_error()));
    }
    Ok(())
}

unsafe fn monitor_work(h: HWND) -> Result<RECT, String> {
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
        Err("读取 Dock 所在显示器工作区失败".into())
    } else {
        Ok(info.rcWork)
    }
}

fn parts(v: View, scene: &Scene) -> Vec<Part> {
    let part = |x: f32, y: f32, w: f32, h: f32, diam: f32| {
        let r = v.rect(x, y, x + w, y + h);
        [r.left, r.top, r.right + 1, r.bottom + 1, v.px(diam).max(1)]
    };
    let mut vec = Vec::with_capacity(5);
    vec.push(part(scene.left, HEADROOM, scene.width, BAR_HEIGHT, 68.));
    for r in scene.slots.iter().filter(|r| r.y < HEADROOM) {
        vec.push(part(r.x, r.y, r.width, r.height, r.width * 0.38));
    }
    if let Some(i) = scene.hot {
        let r = scene.slots[i];
        let half = chrome::label_half(scene, i);
        vec.push(part(
            r.x + r.width / 2. - half,
            (r.y - 32.).max(0.),
            2. * half,
            24.,
            16.,
        ));
    }
    vec
}

pub(super) unsafe fn reshape(h: HWND) -> Result<(), String> {
    if !active() {
        return Ok(());
    }
    let v = view(h);
    let Some(next) = with(|u| {
        let s = u.edge.as_ref()?;
        let next = parts(v, &u.scene);
        (next != s.shape).then_some(next)
    })
    .flatten() else {
        return Ok(());
    };
    let mut region = 0;
    for &[l, t, r, b, d] in &next {
        let extra = CreateRoundRectRgn(l, t, r, b, d, d);
        if extra == 0 {
            if region != 0 {
                DeleteObject(region);
            }
            return Err("创建 Dock 点击轮廓失败".into());
        }
        if region == 0 {
            region = extra;
        } else {
            let result = CombineRgn(region, region, extra, RGN_OR);
            DeleteObject(extra);
            if result == 0 {
                DeleteObject(region);
                return Err("合并 Dock 点击轮廓失败".into());
            }
        }
    }
    if SetWindowRgn(h, region, 0) == 0 {
        DeleteObject(region);
        return Err("设置 Dock 点击轮廓失败".into());
    }
    // The HWND owns region from here. Cache only successful geometry.
    with(|u| {
        if let Some(s) = u.edge.as_mut() {
            s.shape = next;
        }
    });
    Ok(())
}

unsafe fn quiet(h: HWND) {
    pin_ui::cancel(h);
    if GetCapture() == h {
        ReleaseCapture();
    }
    with(|u| {
        u.ticking = false;
        u.tracking = false;
        u.scene.pointer(None);
        u.scene.step(1. / 60., true);
        if let Some(c) = &u.clock {
            c.pause();
        }
    });
    KillTimer(h, TICK);
}

pub(super) unsafe fn recheck(h: HWND) {
    if !active() {
        return;
    }
    let covered = fullscreen::covering(h);
    let changed = with(|u| {
        u.edge
            .as_mut()
            .is_some_and(|s| std::mem::replace(&mut s.yielded, covered) != covered)
    });
    if changed != Some(true) {
        return;
    }
    if covered {
        quiet(h);
        ShowWindow(h, SW_HIDE);
    } else {
        ShowWindow(h, SW_SHOWNOACTIVATE);
        refresh(h);
    }
}

pub(super) unsafe fn fallback(h: HWND, reason: String) {
    if let Some(s) = with(|u| u.edge.take()).flatten() {
        let error = restore(h, s).err().unwrap_or(reason);
        with(|u| u.notice = Some(error));
    }
}

pub(super) unsafe fn reanchor(h: HWND) {
    if active() {
        if let Err(e) = anchor(h) {
            fallback(h, e);
        } else {
            recheck(h);
        }
        refresh(h);
    }
}

unsafe fn flags(h: HWND, index: i32, value: i32) -> Result<(), String> {
    SetLastError(0);
    if SetWindowLongW(h, index, value) == 0 && GetLastError() != 0 {
        return Err(format!("切换窗口样式：{}", std::io::Error::last_os_error()));
    }
    Ok(())
}

unsafe fn restore(h: HWND, s: State) -> Result<(), String> {
    let was_visible = IsWindowVisible(h) != 0;
    let result = (|| {
        flags(
            h,
            GWL_STYLE,
            ((s.style as u32 & !WS_VISIBLE) | if was_visible { WS_VISIBLE } else { 0 }) as i32,
        )?;
        flags(h, GWL_EXSTYLE, s.ex)?;
        if SetMenu(h, s.menu) == 0 {
            return Err("还原窗口菜单失败".into());
        }
        if SetWindowRgn(h, 0, 0) == 0 {
            return Err("移除贴边轮廓失败".into());
        }
        let r = s.rect;
        let after = if s.ex as u32 & WS_EX_TOPMOST == 0 {
            HWND_NOTOPMOST
        } else {
            HWND_TOPMOST
        };
        if SetWindowPos(
            h,
            after,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        ) == 0
        {
            return Err(format!(
                "还原窗口位置失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        DrawMenuBar(h);
        if s.yielded {
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        // Preserve even a deliberate partial overhang. Only clamp if the
        // original monitor/work area no longer has the same bounds.
        if let Ok(now) = monitor_work(h) {
            let edges = |r: RECT| [r.left, r.top, r.right, r.bottom];
            if edges(now) != edges(s.work) {
                display::restore_bounds(h);
            }
        }
        Ok(())
    })();
    drop(s);
    quiet(h);
    InvalidateRect(h, null(), 0);
    result
}

pub(super) unsafe fn toggle(h: HWND) -> Result<(), String> {
    if let Some(s) = with(|u| u.edge.take()).flatten() {
        return restore(h, s);
    }
    let mut rect = zeroed();
    if GetWindowRect(h, &mut rect) == 0 {
        return Err("无法保存原窗口位置".into());
    }
    let style = GetWindowLongW(h, GWL_STYLE);
    let ex = GetWindowLongW(h, GWL_EXSTYLE);
    let old_menu = GetMenu(h);
    let work = monitor_work(h)?;
    let events = fullscreen::Watch::new(h)?;
    quiet(h);
    with(|u| {
        u.edge = Some(State {
            rect,
            work,
            style,
            ex,
            menu: old_menu,
            _events: events,
            shape: Vec::new(),
            yielded: false,
        })
    });
    let change = (|| {
        if SetMenu(h, 0) == 0 {
            return Err("暂存原窗口菜单失败".into());
        }
        flags(
            h,
            GWL_STYLE,
            ((style as u32 & !(STYLE | WS_MAXIMIZE | WS_MINIMIZE)) | WS_POPUP) as i32,
        )?;
        flags(
            h,
            GWL_EXSTYLE,
            ((ex as u32 & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW) as i32,
        )?;
        anchor(h)?;
        reshape(h)?;
        recheck(h);
        InvalidateRect(h, null(), 0);
        Ok(())
    })();
    if change.is_err() {
        if let Some(s) = with(|u| u.edge.take()).flatten() {
            restore(h, s)?;
        }
    }
    change
}

pub(super) unsafe fn finish() {
    // The detached menu no longer belongs to the HWND. The normal attached
    // menu is destroyed automatically by DestroyWindow.
    if let Some(s) = with(|u| u.edge.take()).flatten() {
        if s.menu != 0 {
            DestroyMenu(s.menu);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anchor_obeys_each_work_area_and_its_origin() {
        let work = RECT {
            left: -1900,
            top: 23,
            right: 20,
            bottom: 1023,
        };
        assert_eq!(bounds(work, 96), Some([-1370, 871, 860, 144]));
        assert_eq!(bounds(work, 144), Some([-1585, 795, 1290, 216]));
        let small = RECT {
            left: 10,
            top: 0,
            right: 610,
            bottom: 800,
        };
        let b = bounds(small, 144).unwrap();
        assert_eq!((b[0], b[2]), (10, 600));
        assert!(b[1] + b[3] < 800);
    }
    #[test]
    fn edge_draw_and_input_share_scale_and_cropped_origin() {
        for dpi in [96, 120, 144, 192] {
            let v = View::strip(860 * dpi / 96, chrome::EDGE_H * dpi / 96);
            assert_eq!(v.dpi, dpi as u32);
            let scene = Scene::default();
            assert_eq!(parts(v, &scene).len(), 1);
            let r = v.rect(390.5, 120., 390.5, 120.);
            let (x, y) = v.pos(r.left, r.top);
            assert_eq!(scene.hit(x, y), Some(2));
            assert_eq!(v.oy + v.px(HEADROOM + BAR_HEIGHT), v.h);
            assert!(parts(v, &recording(Pose::Hover)).len() > 1);
        }
    }
}
