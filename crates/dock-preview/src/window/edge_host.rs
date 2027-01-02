//! Owns the window-mode transition. The shell's taskbar, work area and
//! desktop settings are read-only; only our own HWND changes geometry.
mod slide;
mod visibility;
use super::*;
use harbor_studio::bridge::DOCK_TEMPORARILY_HIDDEN;
use harbor_studio::desktop_tools::desktop_layer::{self, Desktop};
use visibility::{Layer, Visibility};
use harbor_dock_core::reflection::Edge;
use harbor_dock_core::BAR_HEIGHT;
#[cfg(test)]
use harbor_dock_core::surface::HEADROOM;

use windows::Win32::{
    Foundation::HWND as WinHwnd,
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
};

#[cfg(test)]
type Part = [i32; 5]; // left, top, right, bottom, corner diameter (physical pixels)
pub(super) const REANCHOR: u32 = harbor_studio::bridge::REANCHOR_DOCK;
const SUMMON_KEEP_PAD: i32 = 22;

fn dock_work(mon: RECT, mut work: RECT, hidden: &[RECT]) -> RECT {
    for bar in hidden {
        if bar.right <= bar.left || bar.bottom <= bar.top {
            continue;
        }
        if bar.left <= work.left && bar.right >= work.right {
            if bar.bottom == mon.bottom && bar.top == work.bottom {
                work.bottom = mon.bottom;
            } else if bar.top == mon.top && bar.bottom == work.top {
                work.top = mon.top;
            }
        } else if bar.top <= work.top && bar.bottom >= work.bottom {
            if bar.left == mon.left && bar.right == work.left {
                work.left = mon.left;
            } else if bar.right == mon.right && bar.left == work.right {
                work.right = mon.right;
            }
        }
    }
    work
}

fn edge_occupied(mon: RECT, work: RECT, edge: Edge) -> bool {
    if work.right <= work.left || work.bottom <= work.top {
        return false;
    }
    match edge {
        Edge::Bottom => work.bottom < mon.bottom,
        Edge::Top => work.top > mon.top,
        Edge::Left => work.left > mon.left,
        Edge::Right => work.right < mon.right,
    }
}

fn cursor_at_summon_edge(pt: POINT, mon: RECT, work: RECT, dock_rc: RECT, edge: Edge) -> bool {
    if pt.x < mon.left || pt.x >= mon.right || pt.y < mon.top || pt.y >= mon.bottom {
        return false;
    }
    let occupied = edge_occupied(mon, work, edge);
    let bounds = if occupied { work } else { mon };
    if pt.x < bounds.left || pt.x >= bounds.right || pt.y < bounds.top || pt.y >= bounds.bottom {
        return false;
    }
    let depth = if occupied { 4 } else { 3 };
    let dock_valid = dock_rc.right > dock_rc.left && dock_rc.bottom > dock_rc.top;
    let mw = (mon.right - mon.left).max(1);
    let mh = (mon.bottom - mon.top).max(1);
    let in_along_span = match edge {
        Edge::Bottom | Edge::Top => {
            if dock_valid {
                pt.x >= dock_rc.left - SUMMON_KEEP_PAD && pt.x <= dock_rc.right + SUMMON_KEEP_PAD
            } else {
                pt.x >= mon.left + mw / 8 && pt.x <= mon.right - mw / 8
            }
        }
        Edge::Left | Edge::Right => {
            if dock_valid {
                pt.y >= dock_rc.top - SUMMON_KEEP_PAD && pt.y <= dock_rc.bottom + SUMMON_KEEP_PAD
            } else {
                pt.y >= mon.top + mh / 8 && pt.y <= mon.bottom - mh / 8
            }
        }
    };
    if !in_along_span {
        return false;
    }
    match edge {
        Edge::Bottom => bounds.bottom - pt.y <= depth,
        Edge::Top => pt.y - bounds.top < depth,
        Edge::Left => pt.x - bounds.left < depth,
        Edge::Right => bounds.right - pt.x <= depth,
    }
}

fn cursor_in_summon_keep_zone(pt: POINT, mon: RECT, work: RECT, dock_rc: RECT, edge: Edge) -> bool {
    let in_dock = dock_rc.right > dock_rc.left
        && dock_rc.bottom > dock_rc.top
        && pt.x >= dock_rc.left - SUMMON_KEEP_PAD
        && pt.x <= dock_rc.right + SUMMON_KEEP_PAD
        && pt.y >= dock_rc.top - SUMMON_KEEP_PAD
        && pt.y <= dock_rc.bottom + SUMMON_KEEP_PAD;
    in_dock || cursor_at_summon_edge(pt, mon, work, dock_rc, edge)
}

unsafe fn is_cursor_over_taskbar(pt: POINT) -> bool {
    let hit = WindowFromPoint(pt);
    if hit == 0 {
        return false;
    }
    let root = GetAncestor(hit, GA_ROOT);
    let target = if root != 0 { root } else { hit };
    let mut cls = [0u16; 48];
    let len = GetClassNameW(target, cls.as_mut_ptr(), cls.len() as i32);
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&cls[..len as usize]);
    name == "Shell_TrayWnd" || name == "Shell_SecondaryTrayWnd"
}
pub(super) struct State {
    rect: RECT,
    work: RECT,
    hidden_taskbars: Vec<RECT>,
    style: i32,
    ex: i32,
    menu: HMENU,
    _events: Option<fullscreen::Watch>,
    visibility: Visibility,
    slide: slide::Slide,
}

impl State {
    pub(super) fn hidden(&self) -> bool {
        !self.slide.moving() && matches!(self.visibility.layer(), Layer::Disabled | Layer::Suppressed)
    }

    pub(super) fn advance(&mut self, seconds: f32, reduced: bool, classic: bool) -> bool {
        self.slide.advance(seconds, reduced, classic)
    }

    pub(super) fn view(&self, view: View) -> View {
        self.slide.view(view)
    }
}

pub(super) fn is_topmost() -> bool {
    with(|ui| ui.edge.as_ref().is_some_and(|state| state.visibility.topmost)).unwrap_or(false)
}

unsafe fn reveal(hwnd: HWND) {
    if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        refresh(hwnd);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    apply_z_order(hwnd);
}

pub(super) unsafe fn start(hwnd: HWND) {
    if with(|ui| {
        let Some(state) = ui.edge.as_mut() else { return false };
        if state.hidden() || !ui.motion.launch || ui.reduced || ui.policy.pause_background_effects {
            return false;
        }
        state.slide.retarget(false, false);
        state.slide.retarget(true, true);
        true
    }) == Some(true) {
        refresh(hwnd);
        animate(hwnd);
    }
}

pub(super) unsafe fn hide_at_rest(hwnd: HWND) -> bool {
    if with(|ui| ui.edge.as_ref().is_some_and(State::hidden)) != Some(true) {
        return false;
    }
    quiet(hwnd);
    ShowWindow(hwnd, SW_HIDE);
    true
}

unsafe fn transition(hwnd: HWND, mutate: impl FnOnce(&mut Visibility)) -> bool {
    let Some((after, moving)) = with(|ui| {
        let state = ui.edge.as_mut()?;
        let policy = &mut state.visibility;
        let before = policy.layer();
        let forced = policy.forced_hidden();
        mutate(policy);
        let after = policy.layer();
        let allow_motion = !forced && !policy.forced_hidden()
            && !ui.reduced && !ui.policy.pause_background_effects && !ui.display.suspended;
        if before == after && (!state.slide.moving() || allow_motion) {
            return None;
        }
        state.slide.retarget(matches!(after, Layer::Raised | Layer::Desktop), allow_motion && ui.motion.edge);
        Some((after, state.slide.moving()))
    }).flatten() else { return false };
    if after == Layer::Suppressed {
        SetPropW(hwnd, DOCK_TEMPORARILY_HIDDEN, 1);
    } else {
        RemovePropW(hwnd, DOCK_TEMPORARILY_HIDDEN);
    }
    if hide_at_rest(hwnd) {
        return true;
    }
    if !matches!(after, Layer::Suppressed | Layer::Disabled) {
        reveal(hwnd);
    }
    if moving {
        animate(hwnd);
    } else {
        refresh(hwnd);
    }
    true
}

pub(super) unsafe fn toggle_enabled(hwnd: HWND) {
    transition(hwnd, |policy| policy.set_enabled(policy.layer() == Layer::Disabled));
}

pub(super) unsafe fn show(hwnd: HWND) {
    if !transition(hwnd, |policy| policy.set_enabled(true))
        && with(|ui| ui.edge.as_ref().is_some_and(|edge| !edge.hidden())) == Some(true)
    {
        reveal(hwnd);
    }
}

pub(super) unsafe fn reveal_for_edit(dock: HWND) {
    transition(dock, |policy| {
        if policy.pollable() {
            policy.set_enabled(true);
        }
    });
    with(|ui| {
        if let Some(state) = &mut ui.edge {
            state.slide.advance(0., true, ui.macos_style);
        }
    });
}

pub(super) unsafe fn set_topmost(hwnd: HWND, topmost: bool) {
    transition(hwnd, |policy| policy.set_policy(policy.mode, topmost));
}

pub(super) unsafe fn reload(hwnd: HWND, shell: &harbor_app_preferences::ShellState) {
    transition(hwnd, |policy| policy.set_policy(shell.dock_mode, shell.dock_topmost));
}

unsafe fn find_application_ceiling(dock_hwnd: HWND, desktop: Option<Desktop>) -> HWND {
    let own_pid = windows_sys::Win32::System::Threading::GetCurrentProcessId();
    let mut shell_pid: u32 = 0;
    let shell = GetShellWindow();
    if shell != 0 {
        GetWindowThreadProcessId(shell, &mut shell_pid);
    }
    struct Ctx {
        dock: HWND,
        desktop: Option<Desktop>,
        own_pid: u32,
        shell_pid: u32,
        last: HWND,
    }
    unsafe extern "system" fn cb(w: HWND, lp: LPARAM) -> BOOL {
        let ctx = &mut *(lp as *mut Ctx);
        if ctx.desktop.is_some_and(|desktop| desktop.is_host(w)) {
            return 0;
        }
        if w == ctx.dock || IsWindowVisible(w) == 0 || IsIconic(w) != 0 {
            return 1;
        }
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOPMOST) != 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, &mut pid);
        if pid == ctx.own_pid {
            // Allow HarborDock's own Studio window to cover the Dock just like any app
            let mut cls = [0u16; 64];
            let n = GetClassNameW(w, cls.as_mut_ptr(), cls.len() as i32);
            if n > 0 {
                let name = String::from_utf16_lossy(&cls[..n as usize]);
                if name != "HarborDesk.Studio.WebView2.v1" {
                    return 1;
                }
            } else {
                return 1;
            }
        }
        if ctx.shell_pid != 0 && pid == ctx.shell_pid {
            let mut cls = [0u16; 32];
            let n = GetClassNameW(w, cls.as_mut_ptr(), cls.len() as i32);
            if n > 0 {
                let name = String::from_utf16_lossy(&cls[..n as usize]);
                if name == "Progman" || name == "WorkerW" {
                    return 1;
                }
            }
        }
        let mut r: RECT = zeroed();
        if GetWindowRect(w, &mut r) == 0 || r.right <= r.left || r.bottom <= r.top {
            return 1;
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            WinHwnd(w as _),
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return 1;
        }
        ctx.last = w;
        1
    }
    let mut ctx = Ctx {
        dock: dock_hwnd,
        desktop,
        own_pid,
        shell_pid,
        last: 0,
    };
    EnumWindows(Some(cb), (&mut ctx as *mut Ctx) as LPARAM);
    ctx.last
}

/// Apply Lume-style desktop layer placement:
/// - When `topmost` or edge-`summoned`, float as `HWND_TOPMOST`.
/// - Otherwise sit strictly below ordinary application windows (above wallpaper),
///   so browser/IDE/game windows naturally cover the Dock instead of being blocked.
pub(super) unsafe fn apply_z_order(h: HWND) {
    if IsWindowVisible(h) != 0 {
        place(h, Desktop::for_surface(h));
    }
}

pub(super) unsafe fn maintain_desktop(dock: HWND) {
    if active() {
        if let Some(desktop) = Desktop::for_surface(dock) {
            place(dock, Some(desktop));
        }
    }
}

pub(super) unsafe fn place(h: HWND, desktop: Option<Desktop>) {
    let Some(layer) = with(|ui| {
        if ui.polling != polling::Mode::Idle || ui.display.suspended {
            return None;
        }
        ui.edge.as_ref().map(|state| state.visibility.layer())
    }).flatten()
    else {
        return;
    };
    if matches!(layer, Layer::Disabled | Layer::Suppressed) {
        return;
    }
    if let Some(desktop) = desktop {
        desktop.reconcile(h, layer == Layer::Raised);
        return;
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if layer == Layer::Raised {
        SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, flags);
        return;
    }
    // Demote out of topmost band first, then insert behind the lowest ordinary app window.
    if (GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST) != 0 {
        SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
    }
    let ceiling = find_application_ceiling(h, Desktop::boundary());
    let after = if ceiling != 0 { ceiling } else { HWND_TOP };
    SetWindowPos(h, after, 0, 0, 0, 0, flags);
}

/// Edge-trigger summon: moving the pointer to the Dock's screen edge lifts the Dock
/// temporarily above apps; leaving the Dock area restores desktop-layer placement.
pub(super) unsafe fn poll_edge_summon(h: HWND) {
    let now = Instant::now();
    let Some((edge, dragging, scan, layer)) = with(|ui| {
        let policy = &ui.edge.as_ref()?.visibility;
        (policy.pollable() && !ui.display.suspended).then(||
            (ui.dock_edge, ui.pressed.is_some() || ui.drop_hint.is_some() || ui.scene.edit.is_some() || ui.sizing.draft.is_some(), policy.needs_scan(now), policy.layer()))
    }).flatten() else { return };
    let mut pt: POINT = zeroed();
    if GetCursorPos(&mut pt) == 0 {
        return;
    }
    let mut mon_info: MONITORINFO = zeroed();
    mon_info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mon_info) == 0 {
        return;
    }
    let mon = mon_info.rcMonitor;
    let work = with(|ui| ui.edge.as_ref().map(|state| dock_work(mon, mon_info.rcWork, &state.hidden_taskbars)))
        .flatten().unwrap_or(mon_info.rcWork);
    let mut dock_rc: RECT = zeroed();
    let _ = GetWindowRect(h, &mut dock_rc);

    let overlap = if scan {
        let viewport = resting_view(h);
        let mut origin: POINT = zeroed();
        ClientToScreen(h, &mut origin);
        with(|ui| {
            let plate = ui.scene.plate();
            viewport.rect(plate.x, plate.y, plate.x + plate.width, plate.y + plate.height)
        }).map(|mut bar| {
            OffsetRect(&mut bar, origin.x, origin.y);
            visibility::obstructed(bar)
        })
    } else { None };
    let at_edge = cursor_at_summon_edge(pt, mon, work, dock_rc, edge)
        && !is_cursor_over_taskbar(pt) && GetAsyncKeyState(VK_RBUTTON as i32) >= 0;
    let inside = cursor_in_summon_keep_zone(pt, mon, work, dock_rc, edge)
        && (layer == Layer::Raised || WindowFromPoint(pt) == h);
    let keep = inside || dragging || modern_menu::is_open() || window_preview::is_open() || IsWindowEnabled(h) == 0;
    let left_down = GetAsyncKeyState(VK_LBUTTON as i32) < 0;
    transition(h, |policy| {
        policy.step_at(now, overlap, at_edge, left_down, keep, Some((pt.x, pt.y)))
    });
}

pub(super) fn active() -> bool {
    with(|u| u.edge.is_some()).unwrap_or(false)
}
pub(super) fn current_edge() -> Edge {
    with(|u| u.dock_edge).unwrap_or(Edge::Bottom)
}
pub(super) unsafe fn set_edge(h: HWND, edge: Edge) {
    let changed = with(|u| {
        let prev = std::mem::replace(&mut u.dock_edge, edge);
        prev != edge
    })
    .unwrap_or(false);
    if !changed {
        return;
    }
    if active() {
        reanchor(h);
    } else {
        refresh(h);
    }
}
pub(super) unsafe fn menu(h: HWND) -> HMENU {
    with(|u| u.edge.as_ref().map(|s| s.menu))
        .flatten()
        .unwrap_or_else(|| GetMenu(h))
}

#[cfg(test)]
fn bounds(work: RECT, dpi: u32) -> Option<[i32; 4]> {
    bounds_for(work, dpi, Edge::Bottom)
}

#[cfg(test)]
fn bounds_for(work: RECT, dpi: u32, edge: Edge) -> Option<[i32; 4]> {
    bounds_for_width(work, dpi, edge, WIDTH as f32, false)
}

#[cfg(test)]
fn bounds_for_width(
    work: RECT,
    dpi: u32,
    edge: Edge,
    canvas_width: f32,
    macos_style: bool,
) -> Option<[i32; 4]> {
    bounds_for_strip(work, dpi, edge, canvas_width, chrome::EDGE_H, macos_style)
}

fn bounds_for_strip(
    work: RECT,
    dpi: u32,
    edge: Edge,
    canvas_width: f32,
    depth: i32,
    macos_style: bool,
) -> Option<[i32; 4]> {
    let (aw, ah) = (
        work.right.checked_sub(work.left)?,
        work.bottom.checked_sub(work.top)?,
    );
    if aw < 1 || ah < 1 {
        return None;
    }
    let vertical = matches!(edge, Edge::Left | Edge::Right);
    let (along_avail, depth_avail) = if vertical { (ah, aw) } else { (aw, ah) };
    let cw = canvas_width.max(1.) as f64;
    let margin_dip = if macos_style { 6 } else { 8 };
    let scale = (dpi.clamp(48, 384) as f64 / 96.)
        .min(along_avail as f64 / cw)
        .min(depth_avail as f64 / (depth + margin_dip) as f64);
    let px = |n: i32| (n as f64 * scale).round() as i32;
    let margin = px(margin_dip);
    let length = (cw * scale).round() as i32;
    if vertical {
        let w = px(depth).clamp(1, aw);
        let h = length.clamp(1, ah);
        let x = match edge {
            Edge::Left => work.left + margin.min(aw - w),
            Edge::Right => work.right - w - margin.min(aw - w),
            _ => unreachable!(),
        };
        let y = work.top + (ah - h) / 2;
        Some([x, y, w, h])
    } else {
        let w = length.clamp(1, aw);
        let h = px(depth).clamp(1, ah);
        let x = work.left + (aw - w) / 2;
        let y = match edge {
            Edge::Top => work.top + margin.min(ah - h),
            Edge::Bottom => work.bottom - h - margin.min(ah - h),
            _ => unreachable!(),
        };
        Some([x, y, w, h])
    }
}

fn fit(
    work: RECT,
    dpi: u32,
    edge: Edge,
    scene: &mut Scene,
    size: harbor_app_preferences::shell_state::DockSize,
) -> Option<[i32; 4]> {
    let available = match edge {
        Edge::Left | Edge::Right => work.bottom.checked_sub(work.top)?,
        _ => work.right.checked_sub(work.left)?,
    };
    if available < 1 {
        return None;
    }
    let size = size.constrained(scene.macos_style);
    let standard = (dpi as f32).min(available as f32 * 96. / WIDTH as f32);
    let effective = (standard * size.scale as f32 / 100.).round().clamp(48., 384.);
    let span = available as f32 * 96. / effective;
    scene.fit_strip(crate::scene::sizing::Strip { size, span });
    let depth = chrome::EDGE_H + (scene.bar_height() - BAR_HEIGHT).max(0.).ceil() as i32;
    bounds_for_strip(work, effective as u32, edge, scene.canvas_width, depth, scene.macos_style)
}

pub(super) unsafe fn anchor(h: HWND) -> Result<(), String> {
    position(h, false)
}

pub(super) unsafe fn position(h: HWND, resizing: bool) -> Result<(), String> {
    let monitor = monitor_info(h)?;
    let dpi = GetDpiForWindow(h).max(96);
    let [x, y, w, ht] = with(|ui| {
        let area = ui.edge.as_ref().map(|state| dock_work(monitor.rcMonitor, monitor.rcWork, &state.hidden_taskbars))
            .unwrap_or(monitor.rcWork);
        let size = ui.sizing.draft.unwrap_or(ui.dock_size);
        let bounds = fit(area, dpi, ui.dock_edge, &mut ui.scene, size)?;
        sizing::publish_minimum(h, &ui.scene);
        Some(bounds)
    }).flatten().ok_or("工作区尺寸无效")?;
    let topmost = with(|ui| ui.edge.as_ref().is_some_and(|state| state.visibility.layer() == Layer::Raised)).unwrap_or(false);
    if SetWindowPos(
        h,
        if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST },
        x,
        y,
        w,
        ht,
        SWP_NOACTIVATE | if resizing { SWP_NOZORDER } else { SWP_FRAMECHANGED },
    ) == 0
    {
        return Err(format!("贴边定位失败：{}", std::io::Error::last_os_error()));
    }
    if !topmost && !resizing {
        apply_z_order(h);
    }
    Ok(())
}

unsafe fn monitor_work(h: HWND) -> Result<RECT, String> {
    Ok(monitor_info(h)?.rcWork)
}

unsafe fn monitor_info(h: HWND) -> Result<MONITORINFO, String> {
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
        Err("读取 Dock 所在显示器工作区失败".into())
    } else {
        Ok(info)
    }
}

#[cfg(test)]
fn parts(v: View, scene: &Scene) -> Vec<Part> {
    let part = |x: f32, y: f32, w: f32, h: f32, diam: f32| {
        let r = v.rect(x, y, x + w, y + h);
        [r.left, r.top, r.right + 1, r.bottom + 1, v.px(diam).max(1)]
    };
    let mut vec = Vec::with_capacity(5);
    let plate = scene.plate();
    vec.push(part(plate.x, plate.y, plate.width, plate.height, 68.));
    for r in scene.slots.iter().filter(|r| r.y < plate.y) {
        vec.push(part(r.x, r.y, r.width, r.height, r.width * 0.38));
    }
    if let Some(i) = scene.hot {
        let r = scene.slots[i];
        let half = chrome::label_half(scene, i);
        let tip = v.tooltip_rect(r, half);
        vec.push([tip.left, tip.top, tip.right + 1, tip.bottom + 1, v.px(16.).max(1)]);
    }
    vec
}

pub(super) unsafe fn reshape(h: HWND) -> Result<(), String> {
    if !active() {
        return Ok(());
    }
    // Layered per-pixel alpha via UpdateLayeredWindow replaces 1-bit SetWindowRgn clipping,
    // providing smooth GPU anti-aliased corners and automatic click-through on alpha=0 pixels.
    let _ = SetWindowRgn(h, 0, 0);
    Ok(())
}

pub(super) unsafe fn quiet(h: HWND) {
    sizing::cancel(h);
    file_drop::clear();
    window_preview::hide();
    hover_label::hide();
    pin_ui::cancel(h);
    if GetCapture() == h {
        ReleaseCapture();
    }
    with(|u| {
        u.ticking = false;
        u.tracking = false;
        u.scene.capsule = Default::default();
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
    polling::coverage(h, covered);
    if !transition(h, |policy| policy.set_fullscreen(covered)) && !covered {
        apply_z_order(h);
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
        let hidden_taskbars = harbor_studio::desktop_tools::hidden_taskbar_rects();
        with(|ui| {
            if let Some(state) = ui.edge.as_mut() {
                state.hidden_taskbars = hidden_taskbars;
                state.slide.advance(0.0, true, ui.macos_style);
            }
        });
        if let Err(e) = anchor(h) {
            fallback(h, e);
        } else {
            recheck(h);
            if hide_at_rest(h) {
                return;
            }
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
    with(|ui| ui.scene.fit_strip(Default::default()));
    RemovePropW(h, harbor_studio::bridge::DOCK_MIN_LENGTH);
    desktop_layer::exclude_from_peek(h, false);
    polling::coverage(h, false);
    RemovePropW(h, DOCK_TEMPORARILY_HIDDEN);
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
        if s.visibility.layer() == Layer::Suppressed {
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
    let hidden_taskbars = harbor_studio::desktop_tools::hidden_taskbar_rects();
    let events = (!cfg!(feature = "content-qa")).then(|| fullscreen::Watch::new(h)).transpose()?;
    quiet(h);
    let saved = harbor_app_preferences::shell_state::load_from_env();
    with(|u| {
        u.edge = Some(State {
            rect,
            work,
            hidden_taskbars,
            style,
            ex,
            menu: old_menu,
            _events: events,
            visibility: Visibility::new(saved.dock_mode, saved.dock_topmost),
            slide: slide::Slide::visible(),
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
            ((ex as u32 & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW | WS_EX_LAYERED) as i32,
        )?;
        desktop_layer::exclude_from_peek(h, true);
        anchor(h)?;
        reshape(h)?;
        recheck(h);
        refresh(h);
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
pub(super) unsafe fn check_desktop_auto_hide(dock: HWND, desktop: Option<Desktop>) {
    let start = Instant::now();
    let step = |millis, edge| {
        let now = start + std::time::Duration::from_millis(millis);
        transition(dock, |policy| policy.step(now, None, edge, false, false));
        place(dock, desktop);
        IsWindowVisible(dock) != 0
    };
    assert!(step(0, false));
    assert!(!step(500, false));
    assert!(!step(1000, false));
    assert!(step(1100, true));
    transition(dock, |policy| policy.set_fullscreen(true));
    assert!(!step(1200, true));
    transition(dock, |policy| policy.set_fullscreen(false));
    assert!(!step(1300, false));
    assert!(step(1400, true));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_taskbar_releases_only_its_own_strip_for_placement_and_summon() {
        let physical = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let work = RECT { top: 25, bottom: 1032, ..physical };
        let taskbar = RECT { top: work.bottom, ..physical };
        let cursor = POINT { x: 955, y: 1079 };
        let adjusted = dock_work(physical, work, &[taskbar]);
        assert_eq!(adjusted.top, 25);
        assert_eq!(adjusted.bottom, 1080);
        assert_eq!(bounds(adjusted, 96).unwrap()[1] - bounds(work, 96).unwrap()[1], 48);
        assert!(cursor_at_summon_edge(cursor, physical, adjusted, adjusted, Edge::Bottom));
        assert!(!cursor_at_summon_edge(cursor, physical, work, adjusted, Edge::Bottom));
        assert_eq!(dock_work(physical, work, &[]).bottom, 1032);
        let appbar = RECT { bottom: 1000, ..work };
        assert_eq!(dock_work(physical, appbar, &[taskbar]).bottom, 1000);
        let left = RECT { left: -1920, right: 0, ..physical };
        let other = RECT { bottom: 1032, ..left };
        assert_eq!(dock_work(left, other, &[taskbar]).bottom, 1032);
        let side = RECT { right: -1872, ..left };
        let inset = RECT { left: side.right, ..left };
        assert_eq!(dock_work(left, inset, &[side]).left, -1920);
    }
    #[test]
    fn sizing_fits_work_area_and_preserves_icon_shape_and_hits() {
        use crate::scene::sizing::EditMode;
        use harbor_app_preferences::shell_state::{DockSize, DockStyle};
        for (width, height) in [(1920, 1040), (1024, 728), (3840, 2120)] {
            let work = RECT { left: -width, top: -280, right: 0, bottom: height - 280 };
            for style in [DockStyle::Fusion, DockStyle::Classic, DockStyle::Smooth] {
                let mut scene = Scene::default();
                scene.set_style(style);
                scene.edit = Some(EditMode::Plate);
                for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                    for dpi in [96, 120, 144, 192] {
                        for scale in [50, 70, 100, 140] {
                            let base = DockSize { scale, ..DockSize::default() };
                            fit(work, dpi, edge, &mut scene, base).unwrap();
                            let icon = scene.slots[2];
                            let gap = scene.slots[3].x - icon.x;
                            for thickness in [70, 100, 200] {
                                let size = DockSize { length: 100, thickness, ..base };
                                let [left, top, across, down] = fit(work, dpi, edge, &mut scene, size).unwrap();
                                assert!(left >= work.left && top >= work.top);
                                assert!(left + across <= work.right && top + down <= work.bottom);
                                let view = View::strip_on_width(across, down, edge, scene.canvas_width);
                                let plate = scene.plate();
                                let bounds = view.rect(plate.x, plate.y, plate.x + plate.width, plate.y + plate.height);
                                if matches!(edge, Edge::Left | Edge::Right) {
                                    assert!((bounds.bottom - bounds.top - height).abs() <= 1);
                                } else {
                                    assert!((bounds.right - bounds.left - width).abs() <= 1);
                                }
                                assert_eq!(scene.slots[2].width, icon.width);
                                assert!((scene.slots[3].x - scene.slots[2].x - gap).abs() < 0.01);
                                for (grip, area) in scene.grips() {
                                    let bounds = view.rect(area.x, area.y, area.x + area.width, area.y + area.height);
                                    assert!(bounds.left >= 0 && bounds.top >= 0);
                                    assert!(bounds.right <= across && bounds.bottom <= down);
                                    let (along, depth) = view.pos((bounds.left + bounds.right) / 2, (bounds.top + bounds.bottom) / 2);
                                    assert_eq!(scene.grip_at(along, depth), Some(grip));
                                }
                                for &slot in &scene.order {
                                    if scene.is_separator(slot) {
                                        continue;
                                    }
                                    let tile = scene.slots[slot];
                                    assert_eq!(tile.width, tile.height);
                                    assert!(tile.y >= plate.y && tile.y + tile.height <= plate.y + plate.height);
                                    let bounds = view.rect(tile.x, tile.y, tile.x + tile.width, tile.y + tile.height);
                                    let (along, depth) = view.pos((bounds.left + bounds.right) / 2, (bounds.top + bounds.bottom) / 2);
                                    assert_eq!(scene.hit(along, depth), Some(slot));
                                    if slot == 0 {
                                        assert!(scene.left_segment_insertion(along, depth).is_some());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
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
    #[test]
    fn all_four_edges_anchor_hit_and_shape_consistently() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        assert_eq!(bounds_for(work, 96, Edge::Bottom), Some([530, 888, 860, 144]));
        assert_eq!(bounds_for(work, 96, Edge::Top), Some([530, 8, 860, 144]));
        assert_eq!(bounds_for(work, 96, Edge::Left), Some([8, 90, 144, 860]));
        assert_eq!(bounds_for(work, 96, Edge::Right), Some([1768, 90, 144, 860]));
        let scene = Scene::default();
        let hover = recording(Pose::Hover);
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            let [_, _, w, h] = bounds_for(work, 96, edge).unwrap();
            let v = View::strip_on(w, h, edge);
            assert_eq!(v.dpi, 96);
            assert_eq!(v.dock_edge, edge);
            assert_eq!(parts(v, &scene).len(), 1);
            assert!(parts(v, &hover).len() > 1);
            let r = v.rect(390.5, 120., 390.5, 120.);
            let (x, y) = v.pos(r.left, r.top);
            assert_eq!(scene.hit(x, y), Some(2), "hit failed for {edge:?}");
            let tip = v.tooltip_rect(hover.slots[2], chrome::label_half(&hover, 2));
            assert!(tip.right > tip.left && tip.bottom > tip.top);
            assert!(tip.left >= 0 && tip.top >= 0 && tip.right <= w && tip.bottom <= h);
        }
    }
    #[test]
    fn crowded_four_sections_keep_each_icon_clickable_on_both_styles_and_all_edges() {
        use crate::running_apps::{RunningApp, WindowGroups, MAX_RUNNING_APPS};
        use harbor_dock_pins::{Layout, Program, MAX_FOLDERS, MAX_PINS};
        use std::fs;
        let root = std::env::temp_dir().join(format!("HarborDock-full-shelf-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut layout = Layout::default();
        for index in 0..MAX_PINS {
            let app = root.join(format!("app{index}.exe"));
            fs::write(&app, []).unwrap();
            layout.pin(Program::resolve(&app).unwrap(), 0).unwrap();
        }
        let mut folders = Vec::new();
        for index in 0..MAX_FOLDERS {
            let folder = root.join(format!("stack{index}"));
            fs::create_dir(&folder).unwrap();
            folders.push(layout.pin_folder(&folder, 0).unwrap());
        }
        let apps: Vec<_> = (0..MAX_RUNNING_APPS + 3).map(|index| RunningApp {
            key: format!("app{index}"), exe_path: root.join(format!("live{index}.exe")),
            title: format!("App {index}"), art: crate::pin_art::folder(false),
        }).collect();
        let (running, recent) = apps.split_at(MAX_RUNNING_APPS);
        let work = RECT { left: -1280, top: -40, right: 0, bottom: 680 };
        let mut scene = Scene::from_layout(&layout);
        for classic in [false, true] {
            scene.set_macos_style(classic);
            scene.sync_running(&layout, running, recent, WindowGroups::new(), Some(("回收站", 1)), WIDTH as f32);
            assert_eq!(scene.visible_running_keys().len(), MAX_RUNNING_APPS);
            assert_eq!(scene.order.iter().filter(|&&slot| scene.is_separator(slot)).count(), 3);
            assert_eq!(scene.order.iter().filter(|&&slot| scene.is_recent(slot)).count(), 3);
            for key in &folders {
                let slot = scene.handle(*key).unwrap();
                assert_eq!(scene.pin_art(slot).unwrap().generation(), crate::pin_art::folder(classic).generation());
                assert!(!scene.is_recent(slot) && scene.preview(slot).is_none());
            }
            for dpi in [96, 120, 144, 192] {
                for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
                    let [_, _, width, height] = bounds_for_width(work, dpi, edge, scene.canvas_width, classic).unwrap();
                    let view = View::strip_on_width(width, height, edge, scene.canvas_width);
                    for slot in scene.order.clone() {
                        if scene.is_separator(slot) { continue; }
                        let rect = scene.slots[slot];
                        let bounds = view.rect(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                        assert!(bounds.left >= 0 && bounds.top >= 0 && bounds.right <= width && bounds.bottom <= height);
                        let (along, depth) = view.pos((bounds.left + bounds.right) / 2, (bounds.top + bounds.bottom) / 2);
                        assert_eq!(scene.hit(along, depth), Some(slot));
                        if scene.is_recent(slot) {
                            assert!(scene.preview(slot).is_none() && scene.running_key(slot).is_none());
                            assert!(scene.running_insertion(scene.slots[4].x + 2., depth, slot).is_none());
                        }
                        scene.pointer(Some((along, depth)));
                        scene.step(1. / 60., true);
                        assert!(scene.left + scene.width <= scene.canvas_width + 0.1);
                        scene.pointer(None);
                        scene.step(1. / 60., true);
                    }
                }
            }
        }
        for index in 0..MAX_PINS { fs::remove_file(root.join(format!("app{index}.exe"))).unwrap(); }
        for index in 0..MAX_FOLDERS { fs::remove_dir(root.join(format!("stack{index}"))).unwrap(); }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn summon_edge_ignores_windows_taskbar_and_never_oscillates() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let dock = RECT { left: 530, top: 888, right: 1390, bottom: 1032 };
        for y in [1040, 1055, 1070, 1079] {
            for x in [200, 530, 960, 1390, 1700] {
                let pt = POINT { x, y };
                assert!(
                    !cursor_at_summon_edge(pt, mon, work, dock, Edge::Bottom),
                    "taskbar cursor ({x},{y}) must not summon Dock"
                );
            }
        }
        assert!(!cursor_at_summon_edge(POINT { x: 300, y: 1038 }, mon, work, dock, Edge::Bottom));
        assert!(cursor_at_summon_edge(POINT { x: 960, y: 1038 }, mon, work, dock, Edge::Bottom));
        assert!(cursor_in_summon_keep_zone(POINT { x: 960, y: 1038 }, mon, work, dock, Edge::Bottom));

        let full_work = mon;
        let dock_full = RECT { left: 530, top: 928, right: 1390, bottom: 1072 };
        assert!(cursor_at_summon_edge(POINT { x: 960, y: 1079 }, mon, full_work, dock_full, Edge::Bottom));
        assert!(cursor_in_summon_keep_zone(POINT { x: 960, y: 1079 }, mon, full_work, dock_full, Edge::Bottom));

        for (w, d, edge) in [
            (work, dock, Edge::Bottom),
            (full_work, dock_full, Edge::Bottom),
            (RECT { left: 0, top: 40, right: 1920, bottom: 1080 }, RECT { left: 530, top: 48, right: 1390, bottom: 192 }, Edge::Top),
            (RECT { left: 60, top: 0, right: 1920, bottom: 1080 }, RECT { left: 68, top: 110, right: 212, bottom: 970 }, Edge::Left),
            (RECT { left: 0, top: 0, right: 1860, bottom: 1080 }, RECT { left: 1708, top: 110, right: 1852, bottom: 970 }, Edge::Right),
        ] {
            for x in (0..1920).step_by(37) {
                for y in (0..1080).step_by(3) {
                    let pt = POINT { x, y };
                    if cursor_at_summon_edge(pt, mon, w, d, edge) {
                        assert!(
                            cursor_in_summon_keep_zone(pt, mon, w, d, edge),
                            "keep zone must contain summon edge at ({x},{y}) for {edge:?}"
                        );
                    }
                }
            }
        }
    }
}
