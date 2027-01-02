//! Display changes are coalesced on the UI thread; never recreate a device on each WM_MOVE.
use super::*;
pub(super) const RECOVER: u32 = WM_APP + 348;

#[derive(Default)]
pub(super) struct State {
    pub suspended: bool,
    queued: bool,
    rebuilt: usize,
}

// Restore the whole window to the nearest work area after a monitor goes away.
fn fit(window: RECT, work: RECT) -> Option<[i32; 4]> {
    let avail = [
        work.right.checked_sub(work.left)?,
        work.bottom.checked_sub(work.top)?,
    ];
    if avail.iter().any(|x| *x <= 0) {
        return None;
    }
    let w = window.right.saturating_sub(window.left).clamp(1, avail[0]);
    let h = window.bottom.saturating_sub(window.top).clamp(1, avail[1]);
    Some([
        window.left.clamp(work.left, work.right - w),
        window.top.clamp(work.top, work.bottom - h),
        w,
        h,
    ])
}

pub(super) unsafe fn restore_bounds(h: HWND) {
    if IsIconic(h) != 0 {
        return;
    }
    let mut r: RECT = zeroed();
    let mut m: MONITORINFO = zeroed();
    m.cbSize = size_of::<MONITORINFO>() as u32;
    if GetWindowRect(h, &mut r) == 0
        || GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) == 0
    {
        return;
    }
    if let Some([x, y, w, height]) = fit(r, m.rcWork) {
        if [x, y, w, height] != [r.left, r.top, r.right - r.left, r.bottom - r.top] {
            SetWindowPos(h, 0, x, y, w, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

pub(super) unsafe fn suspend(h: HWND) {
    pin_ui::cancel(h);
    if GetCapture() == h {
        ReleaseCapture();
    }
    with(|u| {
        u.display.suspended = true;
        smooth::readings::poll(u);
        u.ticking = false;
        u.tracking = false;
        u.scene.capsule = Default::default();
        u.scene.pointer(None);
        u.scene.step(1.0 / 60.0, true);
        if let Some(c) = &u.clock {
            c.pause();
        }
    });
    KillTimer(h, TICK);
    update_island::reposition(h, false);
}

pub(super) unsafe fn queue(h: HWND, resume: bool) {
    harbor_app_preferences::display::invalidate();
    let post = with(|u| {
        if resume {
            u.display.suspended = false;
        }
        if u.display.suspended || u.display.queued {
            return false;
        }
        u.display.queued = true;
        true
    })
    .unwrap_or(false);
    if post && PostMessageW(h, RECOVER, 0, 0) == 0 {
        with(|u| u.display.queued = false);
    }
}

pub(super) unsafe fn reset_clocks(dock: HWND) {
    #[cfg(feature = "content-qa")]
    telemetry::content::new_epoch(dock);
    with(|ui| {
        if let Some(clock) = &ui.clock {
            clock.reset_output();
        }
        ui.last = Instant::now();
    });
    update_island::reposition(dock, true);
}

pub(super) unsafe fn rebuild(h: HWND) {
    let active = with(|u| {
        let q = std::mem::take(&mut u.display.queued);
        q && !u.display.suspended
    })
    .unwrap_or(false);
    if !active {
        return;
    }
    if edge_host::active() {
        edge_host::reanchor(h);
    } else {
        restore_bounds(h);
    }
    // Release the old swap chain before binding another to the same window.
    drop(with(|u| (u.live.take(), u.engine.take())));
    let fresh = Live::new(h);
    with(|u| {
        u.display.rebuilt += 1;
        match fresh {
            Ok(l) => {
                u.live = Some(l);
                u.warning = None;
            }
            Err(e) => u.warning = Some(format!("兼容绘制：{e}")),
        }
    });
    reset_clocks(h);
    refresh(h);
}

pub(super) unsafe fn check(h: HWND) -> Result<(), String> {
    // Exercise the real native window and D3D swap chain with notifications. Never power down the host.
    let mut r: RECT = zeroed();
    if GetWindowRect(h, &mut r) == 0 {
        return Err("读取窗口边界失败".into());
    }
    for dpi in [120usize, 192] {
        // Windows' non-client DPI stays physical during a synthetic notification. Supply a suggested
        // rectangle whose actual client area corresponds to the requested layout DPI.
        let mut client: RECT = zeroed();
        if GetWindowRect(h, &mut r) == 0 || GetClientRect(h, &mut client) == 0 {
            return Err("读取窗口边距失败".into());
        }
        let suggestion = RECT {
            left: 0,
            top: 0,
            right: WIDTH as i32 * dpi as i32 / 96 + (r.right - r.left - client.right),
            bottom: CLIENT_H * dpi as i32 / 96 + (r.bottom - r.top - client.bottom),
        };
        SendMessageW(
            h,
            WM_DPICHANGED,
            dpi | (dpi << 16),
            (&suggestion as *const RECT) as isize,
        );
        if view(h).dpi != dpi as u32 {
            return Err(format!("{dpi} DPI: wrong viewport {}", view(h).dpi));
        }
        let _ = live_paint(view(h), false).ok_or("缺少 GPU 渲染器")??;
    }
    SendMessageW(h, WM_POWERBROADCAST, PBT_APMSUSPEND as usize, 0);
    SendMessageW(h, WM_DISPLAYCHANGE, 32, 0);
    if with(|u| (!u.display.suspended, u.display.queued, u.ticking)) != Some((false, false, false))
    {
        return Err("休眠未停帧".into());
    }
    SendMessageW(h, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize, 0);
    SendMessageW(h, WM_DISPLAYCHANGE, 32, 0);
    let mut msg: MSG = zeroed();
    let mut count = 0;
    while PeekMessageW(&mut msg, h, RECOVER, RECOVER, PM_REMOVE) != 0 {
        DispatchMessageW(&msg);
        count += 1;
    }
    if count != 1
        || with(|u| (!u.display.suspended, u.live.is_some(), u.display.rebuilt))
            != Some((true, true, 1))
    {
        return Err("显示恢复事件没有合并或 DXGI 设备未恢复".into());
    }
    live_paint(view(h), false).ok_or("恢复后缺少 GPU 渲染器")??;
    crate::write_stdout_line("PASS hidden window: 120/192 DPI, suspend notification, coalesced display+resume, restored DXGI draw")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_app_preferences::display::connected;
    use std::sync::Arc;

    #[test]
    fn dpi_and_resume_without_display_change_refresh_cached_monitors() {
        unsafe fn exercise(dock: HWND) -> Result<(), String> {
            let initial = connected();
            assert!(!initial.is_empty() && Arc::ptr_eq(&initial, &connected()));
            let mut bounds = zeroed::<RECT>();
            assert_ne!(GetWindowRect(dock, &mut bounds), 0);
            SendMessageW(
                dock,
                WM_DPICHANGED,
                120 | (120 << 16),
                (&bounds as *const RECT) as isize,
            );
            let scaled = connected();
            let dpi_changed = !Arc::ptr_eq(&initial, &scaled);
            SendMessageW(dock, WM_POWERBROADCAST, PBT_APMSUSPEND as usize, 0);
            SendMessageW(dock, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize, 0);
            SendMessageW(dock, WM_POWERBROADCAST, PBT_APMRESUMESUSPEND as usize, 0);
            let mut event = zeroed();
            assert_ne!(PeekMessageW(&mut event, dock, RECOVER, RECOVER, PM_REMOVE), 0);
            DispatchMessageW(&event);
            assert_eq!(PeekMessageW(&mut event, dock, RECOVER, RECOVER, PM_REMOVE), 0);
            assert_eq!(with(|ui| ui.display.rebuilt), Some(1));
            assert!(dpi_changed);
            assert!(!Arc::ptr_eq(&scaled, &connected()));
            Ok(())
        }
        preview_qa::isolated_desktop(|| run(Run::HoverCheck(exercise)).unwrap());
    }

    fn r(x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }
    #[test]
    fn negative_monitor_is_preserved_and_disconnected_window_is_recovered() {
        let win = r(-1600, 44, 900, 420);
        assert_eq!(
            fit(win, r(-1920, 0, 1920, 1040)),
            Some([-1600, 44, 900, 420])
        );
        assert_eq!(fit(win, r(0, 0, 1280, 720)), Some([0, 44, 900, 420]));
        assert_eq!(
            fit(r(-2800, -220, 2000, 1300), r(-1600, -100, 1600, 900)),
            Some([-1600, -100, 1600, 900])
        );
        assert_eq!(fit(win, r(0, 0, 0, 100)), None);
    }
}
