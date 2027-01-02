//! Window lifecycle and paint scheduling. Modal input and shell actions live in distinct modules.
mod appearance_pref;
#[cfg(test)]
mod cadence_qa;
#[cfg(feature = "content-qa")]
mod content_qa;
#[cfg(feature = "content-qa")]
pub(crate) mod qa_host;
mod display;
mod drag_ghost;
mod edge_host;
mod feedback;
mod file_drop;
mod folder_stack;
mod fullscreen;
mod hot_corners;
mod hotkeys;
mod hover_label;
mod input;
pub(crate) mod menubar;
mod modern_menu;
mod pin_qa;
mod pin_ui;
mod polling;
#[cfg(test)]
pub(crate) mod preview_qa;
#[cfg(test)]
mod session_qa;
mod sizing;
mod smooth;
mod startup_pref;
mod theme_pref;
mod theme_qa;
mod tray;
mod update_island;
mod volume_flyout;
mod window_preview;
pub(crate) use window_preview::run_standalone as run_window_overview;
pub(crate) use theme_pref::cli as theme_cli;
use crate::{
    capture,
    chrome::{self, wide, Chrome, View, BUTTONS, CLIENT_H},
    render::{Backdrop, Renderer},
    scene::{recording, Pose, Scene, WIDTH},
};
use crate::{
    frame_clock::{FrameClock, FRAME},
    live::Live,
    telemetry,
};
use harbor_app_preferences::{
    runtime::{current_runtime_policy, preferences_changed_message},
    shell_state::DockStyle,
    tr, Preferences, RuntimePolicy,
};
use harbor_dock_core::reflection::Edge;
use harbor_dock_optics::Mode;
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    path::Path,
    ptr::null,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const LEAVE: u32 = 0x02a3;
const TICK: usize = 1;
const RUNNING_POLL_TIMER: usize = 2;
const EDGE_SUMMON_TIMER: usize = 3;
pub enum Run<'a> {
    /// Compatibility name retained for the existing no-argument entry point.
    Interactive,
    /// Explicitly force a normal window, ignoring the saved next-launch mode.
    Windowed,
    EdgeDock,
    EdgeDockOn {
        edge: Edge,
        mode: Option<Mode>,
    },
    DisplayCheck,
    ThemeCheck,
    #[cfg(test)]
    SessionCheck,
    #[cfg(test)]
    DesktopCheck,
    #[cfg(test)]
    HoverCheck(unsafe fn(HWND) -> Result<(), String>),
    #[cfg(test)]
    CadenceCheck,
    #[cfg(test)]
    PollingCheck,
    Check,
    Shot(&'a Path),
    GpuFrames(&'a Path),
    PinDrop(&'a Path),
}
fn is_interactive(how: &Run<'_>) -> bool {
    matches!(
        how,
        Run::Interactive | Run::Windowed | Run::EdgeDock | Run::EdgeDockOn { .. }
    )
}
struct Ui {
    edge: Option<edge_host::State>,
    dock_edge: Edge,
    display: display::State,
    engine: Option<Renderer>,
    live: Option<Live>,
    clock: Option<FrameClock>,
    tracking: bool,
    pressed: Option<input::Target>,
    suppress_app_double_click: bool,
    drop_hint: Option<file_drop::Hint>,
    drop_registered: bool,
    gesture: harbor_dock_pins::gesture::Gesture,
    running_drag: Option<pin_ui::RunningDrag>,
    layout: harbor_dock_pins::Layout,
    persist_dir: Option<std::path::PathBuf>,
    action_log: Option<Vec<crate::actions::Action>>,
    notice: Option<String>,
    scene: Scene,
    mode: Mode,
    back: Backdrop,
    reflection: bool,
    macos_style: bool,
    smooth_feed: Option<smooth::Feed>,
    readings: smooth::readings::Source,
    tray_feed: smooth::pins::Feed,
    dock_size: harbor_app_preferences::shell_state::DockSize,
    sizing: sizing::Editor,
    motion: harbor_app_preferences::shell_state::DockMotion,
    corners: hot_corners::State,
    shell_message: u32,
    reduced: bool,
    selected: Option<usize>,
    warning: Option<String>,
    startup: startup_pref::State,
    appearance: appearance_pref::State,
    theme: theme_pref::State,
    palette: Option<harbor_dock_theme::Palette>,
    tray: Option<tray::TrayIcon>,
    prefs: Preferences,
    policy: RuntimePolicy,
    last: Instant,
    ticking: bool,
    polling: polling::Mode,
    session_watch: harbor_performance_panel::SessionWatch,
    running_art_cache: std::collections::HashMap<String, crate::pin_art::PinArt>,
    running_order: Vec<String>,
    running_signature: Vec<String>,
    recent: crate::running_apps::RecentApps,
    pin_limit: usize,
    show_recycle_bin: bool,
    recycle_bin: crate::actions::RecycleBin,
}

impl Ui {
    fn set_style(&mut self, style: impl Into<DockStyle>) {
        let style = style.into();
        self.macos_style = style == DockStyle::Classic;
        if style != DockStyle::Smooth {
            self.smooth_feed = None;
            self.tray_feed.invalidate();
        }
        self.scene.set_style(style);
        smooth::readings::poll(self);
        if !self.scene.apps_visible() { self.selected = None; }
        self.running_signature.clear();
    }

    fn draw_reflections(&self) -> bool {
        self.reflection && self.scene.style() == DockStyle::Fusion && !self.policy.pause_background_effects
    }

    fn pin_limit_reached(&self) -> bool {
        self.layout.pin_limit_reached(self.pin_limit)
    }

    unsafe fn apply_behavior(&mut self, shell: &harbor_app_preferences::ShellState) {
        self.scene.smooth_joined = shell.smooth_joined;
        self.motion = shell.dock_motion();
        self.dock_size = shell.dock_size();
        self.corners.configure(shell.hot_corners());
        self.reduced = self.motion.reduced || system_reduced();
        self.reflection = shell.dock_reflection;
        self.recent.set_enabled(shell.dock_recent_apps);
        self.pin_limit = shell.dock_pin_limit;
        self.show_recycle_bin = shell.dock_recycle_bin();
    }

    unsafe fn apply_look(&mut self, shell: &harbor_app_preferences::ShellState, material: bool, theme: bool) {
        if material {
            self.appearance = appearance_pref::open(shell.dock_profile());
            self.mode = self.appearance.initial_mode(Mode::Liquid);
            self.notice = self.appearance.notice();
        }
        if theme {
            self.theme = theme_pref::State::open(shell);
            self.palette = self.theme.palette(theme_pref::system_colors());
            if let Some(message) = self.theme.notice() {
                self.notice = Some(message);
            }
        }
    }
}

fn dock_title(prefs: &Preferences) -> &'static str {
    tr(
        prefs.language,
        "HarborDesk · 交互 Dock",
        "HarborDesk · 互動 Dock",
        "HarborDesk · Interactive Dock",
    )
}
unsafe fn reload_preferences(h: HWND) {
    let title = with(|u| {
        u.prefs = harbor_app_preferences::load_from_env();
        u.policy = current_runtime_policy(&u.prefs);
        dock_title(&u.prefs)
    });
    if let Some(title) = title {
        SetWindowTextW(h, wide(title).as_ptr());
        update_island::refresh(h);
        refresh(h);
    }
}
thread_local! {static UI:RefCell<Option<Ui>>=const{RefCell::new(None)};}
fn with<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    UI.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}
unsafe fn system_reduced() -> bool {
    let mut anim: i32 = 1;
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        (&mut anim as *mut i32).cast(),
        0,
    );
    anim == 0
}
unsafe fn view(h: HWND) -> View {
    let rest = resting_view(h);
    with(|ui| ui.edge.as_ref().map_or(rest, |state| state.view(rest))).unwrap_or(rest)
}

unsafe fn resting_view(h: HWND) -> View {
    let mut r = zeroed();
    GetClientRect(h, &mut r);
    if edge_host::active() {
        let cw = with(|u| u.scene.canvas_width).unwrap_or(WIDTH as f32);
        View::strip_on_width(r.right, r.bottom, edge_host::current_edge(), cw)
    } else {
        View::new(r.right, r.bottom)
    }
}

unsafe fn sync_running_apps(h: HWND) {
    if !edge_host::active() || modern_menu::is_open() {
        return;
    }
    let resized = with(|u| {
        // Never mutate scene slots mid-drag
        if u.pressed.is_some() || u.sizing.dragging() {
            return None;
        }
        let pinned_keys = crate::running_apps::pinned_keys(&u.layout);
        let (apps, windows) = crate::running_apps::enumerate(
            &mut u.running_art_cache,
            &mut u.running_order,
            &pinned_keys,
        );
        u.recent.observe(&mut u.running_art_cache);
        let recent = u.recent.visible(&pinned_keys, &windows);
        let mut sig: Vec<String> = apps.iter().map(|app| app.key.clone()).collect();
        sig.extend(recent.iter().map(|app| format!("recent:{}", app.key)));
        let recycle_bin = if u.show_recycle_bin {
            let label = tr(u.prefs.language, if u.macos_style { "废纸篓" } else { "回收站" }, "資源回收筒", "Recycle Bin");
            let count = if u.action_log.is_none() { u.recycle_bin.poll() } else { 0 };
            sig.push(format!("recycle:{label}:{count}"));
            Some((label, count))
        } else {
            sig.push("recycle:off".to_string());
            None
        };
        if sig == u.running_signature {
            return u.scene.update_windows(windows).then_some(false);
        }
        u.running_signature = sig;
        u.selected = u.selected.filter(|&slot| u.scene.is_layout_item(slot));
        let changed_width = u.scene.sync_running(&u.layout, &apps, &recent, windows, recycle_bin, WIDTH as f32);
        sizing::publish_minimum(h, &u.scene);
        Some(changed_width)
    })
    .flatten();
    if let Some(changed_width) = resized {
        if changed_width {
            let _ = edge_host::anchor(h);
        }
        refresh(h);
    }
}
fn paint(target: HDC, view: View, strict: bool) -> Result<(), String> {
    paint_content(target, view, strict).map(|_| ())
}
fn paint_content(dc: HDC, v: View, strict: bool) -> Result<bool, String> {
    with(|u| {
        if u.engine.is_none() {
            u.engine = Some(Renderer::new()?);
        }
        u.engine.as_mut().unwrap().selection(u.selected);
        u.engine.as_mut().unwrap().palette(u.palette);
        let reflection = u.draw_reflections();
        let frame = match u.engine.as_mut().unwrap().frame(
            &u.scene,
            v.dpi,
            u.mode,
            u.back,
            reflection,
            true,
        ) {
            Ok(p) => p,
            Err(e) if !strict && u.mode != Mode::Transparent => {
                u.mode = Mode::Transparent;
                u.warning = Some(format!("已切到透明：{e}"));
                u.engine.as_mut().unwrap().frame(
                    &u.scene,
                    v.dpi,
                    u.mode,
                    u.back,
                    reflection,
                    true,
                )?
            }
            Err(e) => return Err(e),
        };
        let content_ready = unsafe {
            chrome::paint(
                dc,
                v,
                &frame,
                Chrome {
                    scene: &u.scene,
                    mode: u.mode,
                    backdrop: u.back,
                    reflection,
                    macos_style: u.macos_style,
                    selection: u.selected,
                    warning: u.notice.as_deref().or(u.warning.as_deref()),
                    palette: u.palette,
                },
            )
        };
        Ok(content_ready)
    })
    .unwrap_or_else(|| Err("窗口状态尚未就绪".into()))
}
fn live_paint(v: View, submit: bool) -> Option<Result<(), String>> {
    with(|u| {
        let reflection = u.draw_reflections();
        u.live.as_mut().map(|l| {
            l.draw(
                v,
                Chrome {
                    scene: &u.scene,
                    mode: u.mode,
                    backdrop: u.back,
                    reflection,
                    macos_style: u.macos_style,
                    selection: u.selected,
                    warning: u.notice.as_deref().or(u.warning.as_deref()),
                    palette: u.palette,
                },
                submit,
            )
        })
    })
    .flatten()
}
unsafe fn render_to(_dock: HWND, dc: HDC, v: View) -> Result<(), String> {
    if let Some(res) = live_paint(v, true) {
        match res {
            Ok(()) => {
                telemetry::finish("dxgi");
                return Ok(());
            }
            Err(e) => {
                with(|u| {
                    u.live = None;
                    u.warning = Some(format!("兼容绘制：{e}"));
                });
            }
        }
    }

    if v.w < 1 || v.h < 1 {
        return Ok(());
    }
    #[cfg(feature = "content-qa")]
    let attempt = telemetry::content::begin(
        _dock, v.w, v.h, telemetry::content::Backend::GdiBitBlt, true,
    );
    let mem = CreateCompatibleDC(dc);
    if mem == 0 {
        return paint(dc, v, false);
    }
    let bmp = CreateCompatibleBitmap(dc, v.w, v.h);
    if bmp == 0 {
        DeleteDC(mem);
        return paint(dc, v, false);
    }
    let old = SelectObject(mem, bmp);
    let result = paint_content(mem, v, false);
    if result.is_ok() {
        #[cfg(feature = "content-qa")]
        attempt.submit(|| {
            let copied = BitBlt(dc, 0, 0, v.w, v.h, mem, 0, 0, SRCCOPY) != 0;
            copied && old != 0 && old != -1 && result.as_ref().is_ok_and(|ready| *ready)
        });
        #[cfg(not(feature = "content-qa"))]
        BitBlt(dc, 0, 0, v.w, v.h, mem, 0, 0, SRCCOPY);
    }
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    result.map(|_| ())
}
unsafe fn refresh(h: HWND) {
    if let Err(e) = edge_host::reshape(h) {
        edge_host::fallback(h, e);
    }
    if edge_host::active() {
        let frame_view = view(h);
        prepare_smooth_motion(h, frame_view);
        if let Some(Ok(())) = live_paint(frame_view, true) {
            telemetry::finish("layered");
            return;
        }
    }
    InvalidateRect(h, null(), 0);
}
unsafe fn prepare_smooth_motion(dock: HWND, frame_view: View) {
    if with(|ui| ui.scene.smooth.is_some()) != Some(true) {
        return;
    }
    let rest = if frame_view.edge { resting_view(dock) } else { frame_view };
    let mut origin = POINT { x: 0, y: 0 };
    let mapped = ClientToScreen(dock, &mut origin) != 0;
    if with(|ui| {
        let moving = if mapped {
            smooth::layout_wire::prepare(ui, rest, [origin.x as f32, origin.y as f32])
        } else {
            ui.scene.smooth_layout_tween = Default::default();
            false
        };
        smooth::progress::prepare(ui, frame_view) || moving
    }) == Some(true) {
        animate(dock);
    }
}
unsafe fn animate(h: HWND) {
    let timer_ms = with(|u| {
        if u.ticking || u.display.suspended || u.polling == polling::Mode::Locked || u.edge.as_ref().is_some_and(edge_host::State::hidden) {
            return None;
        }
        u.ticking = true;
        u.last = Instant::now();
        if u.policy.pause_background_effects {
            return Some(66u32);
        }
        if let Some(c) = &u.clock {
            c.start();
            None
        } else if u.policy.balanced {
            Some(33u32)
        } else {
            Some(16u32)
        }
    })
    .flatten();
    if let Some(ms) = timer_ms {
        if SetTimer(h, TICK, ms, None) == 0 {
            with(|u| {
                u.ticking = false;
                u.scene.step(1. / 60., true);
                if let Some(edge) = u.edge.as_mut() {
                    edge.advance(0.0, true, u.macos_style);
                }
            });
            if !edge_host::hide_at_rest(h) {
                refresh(h);
            }
        }
    }
}
unsafe fn advance(h: HWND) {
    let more = with(|u| {
        if !u.ticking {
            return false;
        }
        let now = Instant::now();
        let dt = (now - u.last).as_secs_f32();
        u.last = now;
        telemetry::step();
        let reduced = u.reduced || u.policy.pause_background_effects;
        u.ticking = u.scene.step(dt, reduced);
        if let Some(edge) = u.edge.as_mut() {
            u.ticking |= edge.advance(dt, reduced, u.macos_style);
        }
        telemetry::pose(u.scene.width, u.scene.hot);
        if !u.ticking {
            if let Some(c) = &u.clock {
                c.pause();
            }
        }
        u.ticking
    })
    .unwrap_or(false);
    if !more {
        KillTimer(h, TICK);
    }
    if edge_host::hide_at_rest(h) {
        return;
    }
    refresh(h);
    UpdateWindow(h);
    hover_label::sync(h);
}
fn layout_edge(edge: &str) -> Edge {
    match edge {
        "top" => Edge::Top,
        "left" => Edge::Left,
        "right" => Edge::Right,
        _ => Edge::Bottom,
    }
}

unsafe fn command(h: HWND, id: u32) {
    use harbor_studio::bridge::{EDIT_DOCK_PLATE, EDIT_DOCK_SCALE, SYNC_DOCK_SIZE};
    match id as usize {
        EDIT_DOCK_SCALE | EDIT_DOCK_PLATE => return sizing::begin(h, id as usize),
        SYNC_DOCK_SIZE => return sizing::reload(h),
        _ => {}
    }
    let saved_layout = id as usize == harbor_studio::quick_setup::APPLY_SAVED_LAYOUT;
    let saved_style = id as usize == harbor_studio::quick_setup::APPLY_SAVED_STYLE;
    if matches!(id, 113 | 121..=124 | 182 | 187 | 188 | smooth::STYLE) || saved_layout || saved_style {
        sizing::cancel(h);
    }
    if matches!(id, smooth::ACTIVITY | smooth::CONTROLS | smooth::TRAY) || smooth::EXTRA_BUTTONS.contains(&id) {
        smooth::open(h, id);
        return;
    }
    if let Some(action) = crate::actions::panel(id) {
        input::dispatch(h, 6, action);
        return;
    }
    if id as usize == harbor_studio::bridge::OPEN_SPOTLIGHT {
        let _ = crate::actions::open_spotlight_in_process();
        return;
    }
    if id as usize == harbor_studio::bridge::OPEN_WINDOW_OVERVIEW {
        window_preview::toggle_overview();
        return;
    }
    if id == 180 {
        let _ = crate::actions::open_launcher_in_process();
        return;
    }
    if id == 181 {
        let interactive = with(|u| u.action_log.is_none()).unwrap_or(false);
        if let Err(error) = harbor_studio::bridge::toggle_activity_island(
            interactive, crate::actions::open_activity_island_in_process,
        ) {
            with(|ui| ui.notice = Some(error));
            refresh(h);
        }
        return;
    }
    if id as usize == harbor_studio::bridge::SYNC_SMOOTH_LAYOUT {
        if with(|ui| ui.action_log.is_none()) == Some(true) {
            let layout = harbor_app_preferences::smooth_layout::load_from_env();
            if with(|ui| ui.scene.section_order != layout.order || ui.scene.hidden_modules != layout.hidden
                || ui.scene.smooth_items != layout.items) == Some(true) {
                if with(|ui| ui.scene.smooth.is_some()) == Some(true) {
                    sizing::cancel(h);
                    if pin_ui::cancel(h) && GetCapture() == h {
                        ReleaseCapture();
                    }
                    window_preview::hide();
                    hover_label::hide();
                    with(|ui| {
                        ui.scene.set_pressed(None);
                        ui.selected = None;
                        ui.drop_hint = None;
                        ui.tray_feed.invalidate();
                    });
                }
                let resized = with(|ui| {
                    let previous = ui.scene.canvas_width;
                    ui.scene.set_smooth_layout(layout.order, layout.hidden, layout.items);
                    sizing::publish_minimum(h, &ui.scene);
                    smooth::poll(ui);
                    (ui.scene.canvas_width - previous).abs() > 1.
                });
                if resized == Some(true) && edge_host::active() {
                    let _ = edge_host::anchor(h);
                }
                refresh(h);
                animate(h);
            }
        }
        return;
    }
    if id as usize == harbor_studio::bridge::SYNC_DOCK_BEHAVIOR {
        let shell = harbor_app_preferences::shell_state::load_from_env();
        sizing::cancel(h);
        let changed = with(|ui| ui.dock_size != shell.dock_size()).unwrap_or(false);
        with(|ui| ui.apply_behavior(&shell));
        edge_host::reload(h, &shell);
        if changed {
            edge_host::reanchor(h);
        }
        sync_running_apps(h);
        update_menu(h);
        refresh(h);
        return;
    }
    if matches!(id as usize, harbor_studio::bridge::SYNC_DOCK_MATERIAL | harbor_studio::bridge::SYNC_DOCK_THEME) {
        if with(|ui| ui.action_log.is_none()) == Some(true) {
            let shell = harbor_app_preferences::shell_state::load_from_env();
            let material = id as usize == harbor_studio::bridge::SYNC_DOCK_MATERIAL;
            with(|ui| ui.apply_look(&shell, material, !material));
            if !material {
                window_preview::theme_changed();
            }
            update_menu(h);
            refresh(h);
            harbor_studio::notify_studio_state_changed();
        }
        return;
    }
    if id == 182 {
        if edge_host::active() {
            edge_host::toggle_enabled(h);
        } else if IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
        } else {
            ShowWindow(h, SW_SHOWNORMAL);
        }
        if with(smooth::poll) == Some(true) { refresh(h); }
        harbor_studio::notify_studio_state_changed();
        return;
    }
    if id == 183 {
        let interactive = with(|u| u.action_log.is_none()).unwrap_or(false);
        if edge_host::active() {
            let next = !edge_host::is_topmost();
            edge_host::set_topmost(h, next);
            if interactive {
                let _ = harbor_app_preferences::shell_state::update_in_env(|s| s.dock_topmost = next);
            }
        } else if interactive {
            let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                s.dock_topmost = !s.dock_topmost;
            });
        }
        return;
    }
    if id == 184 {
        let _ = crate::actions::open_studio_page_in_process("island");
        return;
    }
    if id == 185 {
        pin_ui::reload_from_disk(h);
        return;
    }
    if id as usize == harbor_studio::quick_setup::APPLY_SAVED_MENUBAR {
        if with(|ui| ui.action_log.is_none()).unwrap_or(false) {
            if harbor_app_preferences::shell_state::load_from_env().menubar_enabled {
                let _ = crate::actions::open_menubar_in_process();
            } else {
                crate::actions::close_menubar_in_process();
            }
        }
        return;
    }
    if id == 186 {
        let interactive = with(|u| u.action_log.is_none()).unwrap_or(false);
        if let Ok(now_open) = crate::actions::toggle_menubar_in_process() {
            if interactive {
                let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                    s.menubar_enabled = now_open;
                });
            }
        }
        harbor_studio::notify_studio_state_changed();
        return;
    }
    if matches!(id, 187 | 188 | smooth::STYLE) || saved_layout || saved_style {
        let style = match id {
            188 => DockStyle::Classic,
            smooth::STYLE => DockStyle::Smooth,
            _ => DockStyle::Fusion,
        };
        let interactive = with(|u| u.action_log.is_none()).unwrap_or(false);
        if !interactive {
            if !saved_layout && !saved_style {
                with(|ui| {
                    ui.dock_size = Default::default();
                    ui.set_style(style);
                });
                edge_host::reanchor(h);
                update_menu(h);
            }
            return;
        }
        let shell = if saved_layout || saved_style {
            let state = harbor_app_preferences::shell_state::load_from_env();
            edge_host::set_edge(h, layout_edge(&state.dock_edge));
            state
        } else {
            match harbor_app_preferences::shell_state::update_in_env(|state| {
                state.set_dock_style(style);
            }) {
                Ok(state) => state,
                Err(error) => {
                    with(|ui| ui.notice = Some(error));
                    refresh(h);
                    return;
                }
            }
        };
        let (menubar, island) = (shell.menubar_enabled, shell.island_enabled);
        let sync_island = saved_layout || shell.dock_style() != DockStyle::Smooth;
        if !menubar {
            crate::actions::close_menubar_in_process();
        }
        if sync_island && !island {
            crate::actions::close_activity_island_in_process();
        }
        with(|ui| {
            if ui.scene.style() != shell.dock_style() {
                ui.apply_look(&shell, true, true);
            }
            ui.set_style(shell.dock_style());
            ui.apply_behavior(&shell);
            smooth::poll(ui);
        });
        window_preview::theme_changed();
        if sync_island && island && FindWindowW(wide(harbor_activity_island::WINDOW_CLASS).as_ptr(), null()) == 0 {
            let _ = crate::actions::open_activity_island_in_process();
        }
        if menubar {
            let _ = crate::actions::open_menubar_in_process();
        }
        sync_running_apps(h);
        edge_host::reanchor(h);
        update_menu(h);
        refresh(h);
        harbor_studio::notify_studio_state_changed();
        return;
    }
    if id == 189 {
        let interactive = with(|u| u.action_log.is_none()).unwrap_or(false);
        if interactive {
            let _ = harbor_app_preferences::shell_state::update_in_env(|state| {
                state.menubar_topmost = !state.menubar_topmost;
            });
        }
        let bar = FindWindowW(wide(menubar::WINDOW_CLASS).as_ptr(), null());
        if bar != 0 {
            let _ = PostMessageW(bar, WM_COMMAND, menubar::CMD_SYNC_TOPMOST, 0);
        }
        return;
    }
    if id == 190 {
        let interactive = with(|u| u.action_log.is_none()).unwrap_or(false);
        if interactive {
            let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                s.menubar_auto_hide = !s.menubar_auto_hide;
            });
        }
        let bar = FindWindowW(wide(menubar::WINDOW_CLASS).as_ptr(), null());
        if bar != 0 {
            let _ = PostMessageW(bar, WM_COMMAND, menubar::CMD_SYNC_AUTO_HIDE, 0);
        }
        return;
    }
    if id == 191 || id == 192 {
        let want_edge = id == 192;
        if want_edge && !edge_host::active() {
            if let Err(e) = edge_host::toggle(h) {
                with(|u| u.notice = Some(e));
            }
        }
        if edge_host::active() {
            edge_host::show(h);
        } else {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            } else if IsWindowVisible(h) == 0 {
                ShowWindow(h, SW_SHOWNORMAL);
            }
            SetForegroundWindow(h);
        }
        return;
    }
    if id == 193 {
        let _ = crate::actions::open_tray_popup_in_process(None);
        return;
    }
    if id == 194 {
        let _ = harbor_studio::toggle_live_wallpaper_paused();
        return;
    }
    if id == 195 {
        let cur = harbor_studio::desktop_tools::read_desktop_icons_status();
        let _ = harbor_studio::desktop_tools::set_desktop_icons_hidden(!cur.hidden);
        harbor_studio::notify_studio_state_changed();
        return;
    }
    if id == 196 {
        let _ = crate::actions::open_studio_page_in_process("updates");
        return;
    }
    if id == 197 {
        if with(|u| u.action_log.is_none()).unwrap_or(false) {
            let saved_shell = harbor_app_preferences::shell_state::load_from_env();
            hotkeys::sync(h, saved_shell.global_hotkeys_enabled);
            harbor_studio::notify_studio_state_changed();
        }
        return;
    }
    if (200..=217).contains(&id) {
        let page = harbor_studio::bridge::studio_code_to_page((id - 200) as usize);
        let _ = crate::actions::open_studio_page_in_process(page);
        return;
    }
    if id == 140 {
        DestroyWindow(h);
        return;
    }
    if id == 113 {
        if let Err(e) = edge_host::toggle(h) {
            with(|u| u.notice = Some(e));
            refresh(h);
        }
        return;
    }
    if matches!(id, 121..=124) {
        let edge = match id {
            121 => Edge::Bottom,
            122 => Edge::Top,
            123 => Edge::Left,
            _ => Edge::Right,
        };
        edge_host::set_edge(h, edge);
        if with(|u| u.action_log.is_none()).unwrap_or(false) {
            let edge_key = match edge {
                Edge::Top => "top",
                Edge::Left => "left",
                Edge::Right => "right",
                Edge::Bottom => "bottom",
            };
            let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                s.dock_edge = edge_key.to_string();
            });
        }
        update_menu(h);
        return;
    }
    if id == 114 {
        let result = with(|u| startup_pref::toggle(&mut u.startup))
            .unwrap_or_else(|| Err("窗口状态尚未就绪".into()));
        with(|u| {
            u.notice = Some(result.unwrap_or_else(|error| error));
        });
        update_menu(h);
        refresh(h);
        return;
    }
    if matches!(id, appearance_pref::SAVE | appearance_pref::CLEAR) {
        let note = with(|u| appearance_pref::command(&mut u.appearance, u.mode, id))
            .unwrap_or_else(|| "窗口状态尚未就绪".into());
        with(|u| u.notice = Some(note));
        harbor_studio::notify_studio_state_changed();
        update_menu(h);
        refresh(h);
        return;
    }
    if matches!(
        id,
        theme_pref::DARK | theme_pref::LIGHT | theme_pref::ORIGINAL
    ) {
        let system = theme_pref::system_colors();
        with(|u| {
            u.notice = Some(u.theme.command(id));
            u.palette = u.theme.palette(system);
        });
        window_preview::theme_changed();
        harbor_studio::notify_studio_state_changed();
        update_menu(h);
        refresh(h);
        return;
    }
    if id == 130 {
        MessageBoxW(h,wide("F8：贴到屏幕边缘（支持底/顶/左/右四边停靠），再按一次还原。贴边时右键也能切换停靠边缘或返回窗口；前台应用全屏时 Dock 会让位。\n\n点九宫格搜索应用：输入名称，用 ↑/↓ 选择，Enter 打开。Esc 清空输入，再按关闭。\n\n把运行中或最近的应用拖到固定区，或放入本地 .exe、.lnk。Edge 图标专门接收 Edge 配置。在「桌面美化 → Dock 栏 → 位置与行为」调整自选应用上限。\n\n沿栏拖动只换位。向桌面拖出，看到红色「松开取消固定」再松手，也可以右键取消固定。Esc 取消拖动。\n\n1 / 2 / 3 / 4：透明、磨砂、液态、实心\nR：倒影　B：背景　A：减少动态效果\n方向键或 Tab：选图标　Enter：打开　Esc：退出 Dock").as_ptr(),wide("HarborDesk · 操作说明").as_ptr(),MB_OK|MB_ICONINFORMATION);
        return;
    }
    with(|u| match id {
        101 | 102 | 103 | 104 => {
            u.mode = appearance_pref::preview_mode(id).unwrap();
            u.warning = None;
        }
        110 if u.scene.style() == DockStyle::Fusion => {
            u.reflection = !u.reflection;
            if u.action_log.is_none() {
                let next = u.reflection;
                let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                    s.dock_reflection = next;
                });
            }
        }
        111 => {
            if u.action_log.is_some() {
                u.reduced = !u.reduced;
            } else {
                match harbor_app_preferences::shell_state::update_in_env(|shell| {
                    let motion = shell.update_dock_motion();
                    motion.reduced = !motion.reduced;
                }) {
                    Ok(shell) => u.apply_behavior(&shell),
                    Err(error) => u.notice = Some(error),
                }
            }
        }
        112 => {
            u.back = if u.back == Backdrop::Harbor {
                Backdrop::Grid
            } else {
                Backdrop::Harbor
            }
        }
        _ => {}
    });
    if matches!(id, 110 | 111) && with(|ui| ui.action_log.is_none()) == Some(true) {
        harbor_studio::notify_studio_state_changed();
    }
    refresh(h);
    animate(h);
}
unsafe fn make_menu() -> HMENU {
    let menu = CreateMenu();
    let modes = CreatePopupMenu();
    let opts = CreatePopupMenu();
    for (id, s) in [
        (101, "透明\t1"),
        (102, "磨砂\t2"),
        (103, "液态\t3"),
        (104, "实心\t4"),
    ] {
        AppendMenuW(modes, MF_STRING, id, wide(s).as_ptr());
    }
    for (id, s) in [
        (110, "显示倒影\tR"),
        (111, "减少动态效果\tA"),
        (112, "使用折射网格\tB"),
        (113, "贴边 Dock\tF8"),
        (121, "停靠底部"),
        (122, "停靠顶部"),
        (123, "停靠左侧"),
        (124, "停靠右侧"),
        (114, "下次启动时贴边"),
        (appearance_pref::SAVE as usize, "将当前材质用于下次启动"),
        (appearance_pref::CLEAR as usize, "清除启动材质"),
        (130, "操作说明\tF1"),
        (140, "退出\tEsc"),
    ] {
        AppendMenuW(opts, MF_STRING, id, wide(s).as_ptr());
    }
    for (id, label) in theme_pref::LABELS {
        AppendMenuW(opts, MF_STRING, id as usize, wide(label).as_ptr());
    }
    AppendMenuW(menu, MF_POPUP, modes as usize, wide("材质(&M)").as_ptr());
    AppendMenuW(menu, MF_POPUP, opts as usize, wide("选项(&V)").as_ptr());
    let panels = CreatePopupMenu();
    for &(id, label, _) in crate::actions::PANELS {
        AppendMenuW(panels, MF_STRING, id as usize, wide(label).as_ptr());
    }
    AppendMenuW(menu, MF_POPUP, panels as usize, wide("面板(&P)").as_ptr());
    menu
}
unsafe fn update_menu(h: HWND) {
    let menu = edge_host::menu(h);
    if menu == 0 {
        return;
    }
    let Some((mode, dock_edge, reflections, checks, startup, appearance, theme)) = with(|u| {
        startup_pref::refresh(&mut u.startup);
        let before = u.appearance.notice();
        appearance_pref::refresh(&mut u.appearance);
        if let Some(note) = u
            .appearance
            .notice()
            .filter(|note| Some(note) != before.as_ref())
        {
            u.notice = Some(note);
        }
        (
            u.mode,
            u.dock_edge,
            u.scene.style() == DockStyle::Fusion,
            [
                (110, u.scene.style() == DockStyle::Fusion && u.reflection),
                (111, u.reduced),
                (112, u.back == Backdrop::Grid),
                (113, u.edge.is_some()),
            ],
            startup_pref::menu_item(&u.startup),
            appearance_pref::menu_items(&u.appearance),
            u.theme.items(),
        )
    }) else {
        return;
    };
    // Menu APIs may synchronously enter USER32; release the Ui borrow first.
    let m = GetSubMenu(menu, 0);
    let o = GetSubMenu(menu, 1);
    CheckMenuRadioItem(
        m,
        101,
        104,
        match mode {
            Mode::Transparent => 101,
            Mode::Frosted => 102,
            Mode::Liquid => 103,
            Mode::Solid => 104,
        },
        MF_BYCOMMAND,
    );
    CheckMenuRadioItem(
        o,
        121,
        124,
        match dock_edge {
            Edge::Bottom => 121,
            Edge::Top => 122,
            Edge::Left => 123,
            Edge::Right => 124,
        },
        MF_BYCOMMAND,
    );
    EnableMenuItem(o, 110, MF_BYCOMMAND | if reflections { MF_ENABLED } else { MF_GRAYED });
    for (id, on) in checks {
        CheckMenuItem(
            o,
            id,
            MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED },
        );
    }
    let (label, flags) = startup;
    ModifyMenuW(
        o,
        114,
        MF_BYCOMMAND | MF_STRING | flags,
        114,
        wide(&label).as_ptr(),
    );
    for (id, label, flags) in appearance.into_iter().chain(theme) {
        ModifyMenuW(
            o,
            id,
            MF_BYCOMMAND | MF_STRING | flags,
            id as usize,
            wide(&label).as_ptr(),
        );
    }
}
unsafe extern "system" fn proc_(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    use harbor_studio::desktop_tools::{icon_policy, session};
    if let Some(result) = modern_menu::accessibility_message(h, msg, w, l) {
        return result;
    }
    #[cfg(feature = "content-qa")]
    if let Some(result) = qa_host::filter(h, msg, w, l) {
        return result;
    }
    match msg {
        theme_qa::CAPTURE_FRAME => match theme_qa::capture_current(h, w) {
            Ok(()) => 1,
            Err(error) => {
                with(|u| u.notice = Some(error));
                0
            }
        },
        tray::CALLBACK_MSG => {
            tray::handle_event(h, w, l, edge_host::active());
            0
        }
        WM_HOTKEY => {
            let _ = hotkeys::handle(h, w as i32);
            0
        }
        message if message >= 0xc000 && with(|ui| ui.shell_message == message) == Some(true) => {
            feedback::shell_event(h, w as u32, l);
            0
        }
        m if m != 0
            && with(|u| u.tray.as_ref().is_some_and(|t| t.taskbar_created_msg() == m))
                == Some(true) =>
        {
            with(|u| {
                if let Some(icon) = u.tray.as_mut() {
                    icon.re_register();
                }
            });
            feedback::register(h);
            harbor_studio::desktop_tools::keep_taskbar_effect_alive();
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOVE | WM_SHOWWINDOW => {
            if (msg == WM_MOVE || w != 0) && IsIconic(h) == 0
                && with(|ui| {
                    ui.scene.smooth.is_some() && ui.live.is_some()
                        && matches!(ui.mode, Mode::Liquid | Mode::Frosted)
                }) == Some(true)
            {
                InvalidateRect(h, null(), 0);
            }
            DefWindowProcW(h, msg, w, l)
        }
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(h, &mut ps);
            let frame_view = view(h);
            prepare_smooth_motion(h, frame_view);
            if edge_host::active() {
                let _ = live_paint(frame_view, true);
                EndPaint(h, &ps);
                telemetry::finish("layered");
                return 0;
            }
            if let Err(e) = render_to(h, dc, frame_view) {
                let mut r = ps.rcPaint;
                DrawTextW(dc, wide(&e).as_ptr(), -1, &mut r, DT_LEFT | DT_WORDBREAK);
            }
            EndPaint(h, &ps);
            telemetry::finish("gdi");
            0
        }
        WM_MOUSEWHEEL if smooth::wheel(h, w, l) => 0,
        WM_MOUSEMOVE | LEAVE if with(|ui| ui.drop_hint.is_some()) == Some(true) => 0,
        WM_MOUSEMOVE => {
            if sizing::active() {
                sizing::moved(h, l);
                return 0;
            }
            if pin_ui::moved(h, l) {
                hover_label::hide();
                return 0;
            }
            let viewport = view(h);
            let horizontal = l as i16 as i32;
            let vertical = (l >> 16) as i16 as i32;
            let pos = viewport.pos(horizontal, vertical);
            let change = with(|ui| {
                let hover = ui.scene.card_at(viewport, horizontal, vertical);
                let old = std::mem::replace(&mut ui.scene.capsule.hover, hover);
                ui.scene.pointer(Some(pos)) || old != hover
            }).unwrap_or(false);
            if telemetry::track_system_cursor() && with(|u| !u.tracking) == Some(true) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                if TrackMouseEvent(&mut track) != 0 {
                    with(|u| u.tracking = true);
                }
            }
            if change {
                animate(h);
            }
            hover_label::sync(h);
            0
        }
        LEAVE => {
            if sizing::active() {
                with(|ui| ui.tracking = false);
                return 0;
            }
            if with(|u| {
                u.tracking = false;
                let hovered = u.scene.capsule.hover.take().is_some();
                u.scene.pointer(None) || hovered
            }) == Some(true)
            {
                animate(h);
            }
            hover_label::hide();
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let handled = with(|ui| std::mem::take(&mut ui.suppress_app_double_click)).unwrap_or(false);
            if sizing::active() {
                sizing::down(h, l, msg == WM_LBUTTONDBLCLK);
            } else if msg != WM_LBUTTONDBLCLK || !handled {
                input::down(h, l);
            }
            0
        }
        WM_LBUTTONUP => {
            if sizing::active() {
                sizing::up(h, l);
            } else {
                input::up(h, l);
            }
            0
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            file_drop::clear();
            sizing::lost_capture(h);
            pin_ui::cancel(h);
            if with(|u| u.scene.set_pressed(None)) == Some(true) {
                animate(h);
            }
            hover_label::hide();
            DefWindowProcW(h, msg, w, l)
        }
        WM_CONTEXTMENU => {
            if sizing::cancel(h) {
                return 0;
            }
            if pin_ui::cancel(h) {
                if GetCapture() == h {
                    ReleaseCapture();
                }
                return 0;
            }
            input::context(h, l);
            0
        }
        WM_DROPFILES => {
            input::drop_file(h, w);
            0
        }
        WM_KILLFOCUS => {
            smooth::card::close(h);
            DefWindowProcW(h, msg, w, l)
        }
        WM_KEYDOWN => {
            let key = w as u32;
            if key == 27 && sizing::cancel(h) {
                return 0;
            }
            if key == 27 && pin_ui::cancel(h) {
                if GetCapture() == h {
                    ReleaseCapture();
                }
                return 0;
            }
            // A key repeat while the mouse is held must not dispatch a second
            // action. Esc above still cancels without closing the Dock.
            if with(|u| u.pressed.is_some()).unwrap_or(false) {
                return 0;
            }
            if smooth::card::key(h, key, l & (1 << 30) != 0) {
                return 0;
            }
            let cmd = match key {
                49..=52 => 101 + key - 49,
                82 => 110,
                65 => 111,
                66 => 112,
                112 => 130,
                119 => 113,
                27 if !edge_host::active() => 140,
                _ => 0,
            };
            if key == 27 && edge_host::active() {
                with(|u| {
                    u.selected = None;
                    u.notice = None;
                });
                refresh(h);
                return 0;
            }
            if cmd != 0 {
                if l & (1 << 30) == 0 {
                    command(h, cmd);
                }
                return 0;
            }
            if matches!(key, 13 | 32) && l & (1 << 30) == 0 {
                if let Some(i) = with(|ui| ui.selected.filter(|_| ui.scene.apps_visible())).flatten() {
                    input::activate(h, i);
                }
                return 0;
            }
            if matches!(key, 9 | 37 | 38 | 39 | 40) {
                let backwards =
                    matches!(key, 37 | 38) || (key == 9 && GetKeyState(VK_SHIFT as i32) < 0);
                with(|u| {
                    if !u.scene.apps_visible() { return; }
                    let i = u.scene.navigate(u.selected, backwards);
                    u.selected = Some(i);
                    let r = u.scene.slots[i];
                    u.scene.pointer(Some((r.x + r.width / 2., 120.)));
                });
                animate(h);
            }
            0
        }
        WM_COMMAND if w == harbor_studio::bridge::PREVIEW_DOCK_SIZE => {
            sizing::preview(h, l as usize);
            0
        }
        WM_COMMAND => {
            command(h, (w & 0xffff) as u32);
            0
        }
        WM_INITMENUPOPUP => {
            update_menu(h);
            0
        }
        _ if harbor_performance_panel::session_message(msg, w) => {
            if let Some(paused) = with(|ui| ui.session_watch.update(msg, w, l)).flatten() {
                polling::session(h, paused);
            }
            isize::from(msg == WM_POWERBROADCAST)
        }
        fullscreen::RECHECK if polling::locked() => 0,
        fullscreen::RECHECK => {
            if w != 0 {
                harbor_studio::desktop_tools::keep_taskbar_effect_alive();
            } else {
                if l != 0 && edge_host::active() {
                    with(|ui| ui.recent.observe(&mut ui.running_art_cache));
                }
                edge_host::recheck(h);
            }
            0
        }
        edge_host::REANCHOR => {
            sizing::cancel(h);
            edge_host::reanchor(h);
            0
        }
        FRAME => {
            if with(|u| u.clock.as_ref().is_some_and(|c| c.consume(w))) == Some(true) {
                advance(h);
            }
            0
        }
        harbor_studio::updater::island::CHANGED => {
            update_island::changed(h, w != 0);
            0
        }
        WM_TIMER if w == harbor_studio::desktop_tools::session::SHELL_RETRY => {
            harbor_studio::desktop_tools::session::retry_startup(h);
            0
        }
        WM_TIMER if w == update_island::CHECK => {
            update_island::check(h);
            0
        }
        WM_TIMER if w == update_island::LAYOUT => {
            update_island::refresh(h);
            0
        }
        WM_TIMER if w == TICK => {
            advance(h);
            0
        }
        WM_TIMER if w == sizing::TIMEOUT => {
            if with(|ui| ui.sizing.dragging()) != Some(true) {
                KillTimer(h, sizing::TIMEOUT);
                sizing::cancel(h);
            }
            0
        }
        WM_TIMER if w == feedback::CLEAR_LAUNCH => {
            feedback::clear_launch(h);
            0
        }
        WM_TIMER if matches!(w, RUNNING_POLL_TIMER | EDGE_SUMMON_TIMER | icon_policy::IDLE_TIMER) && polling::locked() => 0,
        WM_TIMER if w == RUNNING_POLL_TIMER && polling::covered() => {
            edge_host::recheck(h);
            0
        }
        WM_TIMER if w == RUNNING_POLL_TIMER => {
            edge_host::maintain_desktop(h);
            let tint_changed = with(|ui| {
                if !ui.theme.follows_wallpaper() || ui.palette.is_some_and(|colors| colors.high_contrast) {
                    return false;
                }
                let next = ui.theme.palette(None);
                std::mem::replace(&mut ui.palette, next) != next
            }) == Some(true);
            if tint_changed {
                window_preview::theme_changed();
            }
            let changed = with(|ui| {
                if ui.prefs.game_mode || !ui.prefs.auto_game_mode || ui.prefs.game_programs.is_empty() {
                    return false;
                }
                let next = current_runtime_policy(&ui.prefs);
                let changed = next != ui.policy;
                ui.policy = next;
                changed
            });
            let status_changed = with(smooth::poll) == Some(true);
            if tint_changed || changed == Some(true) || status_changed {
                refresh(h);
            }
            sync_running_apps(h);
            harbor_studio::desktop_tools::keep_taskbar_effect_alive();
            icon_policy::refresh(h);
            0
        }
        WM_TIMER if w == icon_policy::IDLE_TIMER => {
            icon_policy::idle();
            0
        }
        icon_policy::CLICK => {
            icon_policy::click(w, l);
            0
        }
        WM_TIMER if w == EDGE_SUMMON_TIMER && polling::covered() => 0,
        WM_TIMER if w == EDGE_SUMMON_TIMER => {
            if sizing::active() && GetAsyncKeyState(VK_ESCAPE as i32) < 0 {
                sizing::cancel(h);
            }
            edge_host::poll_edge_summon(h);
            if !sizing::active() {
                window_preview::tick(h);
            }
            hover_label::sync(h);
            hot_corners::poll(h);
            if IsWindowVisible(h) != 0 && IsIconic(h) == 0 {
                let pins_changed = smooth::pins::tick(h);
                if with(smooth::tick) == Some(true) || pins_changed {
                    InvalidateRect(h, null(), 0);
                }
            }
            0
        }
        #[cfg(feature = "content-qa")]
        0x85e2 => content_qa::query(h, w, l),
        0x85e1 => {
            telemetry::phase(w);
            0
        }
        WM_SYSCOMMAND if w as u32 & 0xfff0 == SC_MINIMIZE && edge_host::active() => 0,
        WM_SIZE if w == SIZE_MINIMIZED as usize => {
            with(|u| {
                u.ticking = false;
                smooth::readings::poll(u);
                u.scene.capsule = Default::default();
                u.scene.pointer(None);
                u.scene.step(1. / 60., true);
                if let Some(c) = &u.clock {
                    c.pause();
                }
            });
            KillTimer(h, TICK);
            if edge_host::active() {
                PostMessageW(h, fullscreen::RECHECK, 0, 0);
            }
            0
        }
        WM_SETTINGCHANGE if w == SPI_SETCLIENTAREAANIMATION as usize => {
            let r = system_reduced();
            with(|u| u.reduced = r || u.motion.reduced);
            animate(h);
            0
        }
        display::RECOVER => {
            display::rebuild(h);
            0
        }
        WM_DISPLAYCHANGE => {
            sizing::cancel(h);
            display::queue(h, false);
            0
        }
        WM_SETTINGCHANGE if w == SPI_SETWORKAREA as usize && edge_host::active() => {
            PostMessageW(h, edge_host::REANCHOR, 0, 0);
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            if msg == WM_SETTINGCHANGE && w == SPI_SETDESKWALLPAPER as usize {
                crate::wallpaper_blur::wallpaper_changed();
            }
            if msg == WM_THEMECHANGED
                || msg == WM_SYSCOLORCHANGE
                || w == SPI_SETHIGHCONTRAST as usize
                || w == SPI_SETDESKWALLPAPER as usize
            {
                let system = theme_pref::system_colors();
                with(|u| u.palette = u.theme.palette(system));
                window_preview::theme_changed();
            }
            reload_preferences(h);
            0
        }
        m if m != 0 && m == preferences_changed_message() => {
            reload_preferences(h);
            0
        }
        WM_POWERBROADCAST if w == PBT_APMSUSPEND as usize => {
            display::suspend(h);
            1
        }
        WM_POWERBROADCAST
            if w == PBT_APMRESUMEAUTOMATIC as usize || w == PBT_APMRESUMESUSPEND as usize =>
        {
            display::queue(h, true);
            1
        }
        WM_DPICHANGED => {
            sizing::cancel(h);
            harbor_app_preferences::display::invalidate();
            if l != 0 {
                let r = *(l as *const RECT);
                SetWindowPos(
                    h,
                    0,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            display::reset_clocks(h);
            if edge_host::active() {
                PostMessageW(h, edge_host::REANCHOR, 0, 0);
            }
            refresh(h);
            0
        }
        WM_QUERYENDSESSION | WM_ENDSESSION if GetWindowLongPtrW(h, GWLP_USERDATA) != 0 => {
            let result = session::handle(h, msg, w != 0, true);
            if msg == WM_ENDSESSION && w != 0 {
                hotkeys::unregister_all(h);
            }
            result
        }
        WM_DESTROY => {
            update_island::stop(h);
            file_drop::detach(h);
            if SetWindowLongPtrW(h, GWLP_USERDATA, 0) != 0 {
                with(|ui| std::mem::take(&mut ui.session_watch));
                let _ = session::release(h);
                hotkeys::unregister_all(h);
                crate::actions::close_managed_windows();
            }
            KillTimer(h, RUNNING_POLL_TIMER);
            KillTimer(h, EDGE_SUMMON_TIMER);
            KillTimer(h, sizing::TIMEOUT);
            feedback::release(h);
            hover_label::destroy();
            window_preview::destroy();
            edge_host::finish();
            with(|u| {
                u.clock.take();
                u.tray.take();
            });
            telemetry::save();
            KillTimer(h, TICK);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}
pub fn error(s: &str) {
    unsafe {
        MessageBoxW(
            0,
            wide(s).as_ptr(),
            wide("HarborDesk Dock").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
unsafe fn create() -> Result<HWND, String> {
    let inst = GetModuleHandleW(null());
    let cls = wide("HarborDesk.IndependentDock.Interactive");
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: Some(proc_),
        hInstance: inst,
        lpszClassName: cls.as_ptr(),
        hCursor: LoadCursorW(0, IDC_ARROW),
        hIcon: LoadIconW(inst, 1usize as *const u16),
        ..zeroed()
    };
    if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(format!("注册窗口：{}", std::io::Error::last_os_error()));
    }
    let menu = make_menu();
    let dpi = GetDpiForSystem().max(96);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: (WIDTH as u32 * dpi / 96) as i32,
        bottom: CLIENT_H * dpi as i32 / 96,
    };
    AdjustWindowRectExForDpi(&mut r, STYLE, 1, 0, dpi);
    let mut work: RECT = zeroed();
    let mut w = r.right - r.left;
    let mut ht = r.bottom - r.top;
    if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) != 0 {
        let ratio = ((work.right - work.left) as f64 / w as f64)
            .min((work.bottom - work.top) as f64 / ht as f64)
            .min(1.);
        w = (w as f64 * ratio) as i32;
        ht = (ht as f64 * ratio) as i32;
    }
    let title = with(|u| dock_title(&u.prefs)).unwrap_or("HarborDesk · 交互 Dock");
    let h = CreateWindowExW(
        0,
        cls.as_ptr(),
        wide(title).as_ptr(),
        STYLE,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        w,
        ht,
        0,
        menu,
        inst,
        null(),
    );
    if h == 0 {
        DestroyMenu(menu);
        Err(format!("创建窗口：{}", std::io::Error::last_os_error()))
    } else if let Err(error) = harbor_app_preferences::trial::mark_window(h) {
        DestroyWindow(h);
        Err(error)
    } else {
        Ok(h)
    }
}
fn gpu_pixels(v: View) -> Result<Vec<u32>, String> {
    live_paint(v, false).ok_or_else(|| {
        with(|u| u.warning.clone())
            .flatten()
            .unwrap_or_else(|| "DXGI 未启用".into())
    })??;
    with(|u| u.live.as_ref().unwrap().capture()).unwrap()
}
fn gpu_frames(dir: &Path) -> Result<(), String> {
    std::fs::create_dir(dir).map_err(|e| e.to_string())?;
    for dpi in [96, 120, 144] {
        let [w, _] = crate::render::wh(dpi);
        let h = (CLIENT_H * dpi as i32 + 48) / 96;
        let v = View::new(w as i32, h);
        for (name, pose) in [
            ("rest", Pose::Rest),
            ("hover", Pose::Hover),
            ("return", Pose::Return),
        ] {
            with(|u| {
                u.scene = recording(pose);
                u.mode = Mode::Liquid;
                u.back = Backdrop::Harbor;
            });
            capture::bmp(
                &dir.join(format!("{name}-{dpi}.bmp")),
                &gpu_pixels(v)?,
                [w, h as usize],
            )?;
        }
        if dpi == 96 {
            for (name, mode) in [
                ("liquid", Mode::Liquid),
                ("frosted", Mode::Frosted),
                ("transparent", Mode::Transparent),
                ("solid", Mode::Solid),
            ] {
                with(|u| {
                    u.scene = Scene::default();
                    u.mode = mode;
                    u.back = Backdrop::Grid;
                });
                capture::bmp(
                    &dir.join(format!("grid-{name}.bmp")),
                    &gpu_pixels(v)?,
                    [w, h as usize],
                )?;
            }
        }
    }
    Ok(())
}
unsafe fn hidden(h: HWND, shot: Option<&Path>) -> Result<(), String> {
    if IsWindowVisible(h) != 0 {
        return Err("自检窗口出现在桌面".into());
    }
    let v = view(h);
    if let Some(path) = shot {
        with(|u| u.scene = recording(Pose::Hover));
        let pix = if with(|u| u.live.is_some()) == Some(true) {
            gpu_pixels(v)?
        } else {
            chrome::offline(v.w, v.h, |dc| paint(dc, v, true))?
        };
        return capture::bmp(path, &pix, [v.w as usize, v.h as usize]);
    }
    let lp = |x: f32, y: f32| {
        ((v.px(x) + v.ox) as isize & 65535) | (((v.px(y) + v.oy) as isize & 65535) << 16)
    };
    SendMessageW(h, WM_MOUSEMOVE, 0, lp(390.5, 120.));
    SendMessageW(h, WM_LBUTTONDOWN, 0, lp(390.5, 120.));
    SendMessageW(h, WM_LBUTTONUP, 0, lp(390.5, 120.));
    if with(|u| u.selected) != Some(Some(2)) {
        return Err("点中 Edge 的路由错误".into());
    }
    SendMessageW(h, WM_LBUTTONDOWN, 0, lp(390., 120.));
    SendMessageW(h, WM_LBUTTONUP, 0, lp(454., 120.));
    SendMessageW(h, WM_KEYDOWN, 13, 0);
    SendMessageW(h, WM_KEYDOWN, 13, 1 << 30);
    input::choice(h, 2, 202);
    if with(|u| u.action_log.clone()).flatten()
        != Some(vec![
            crate::actions::Action::Edge(false),
            crate::actions::Action::Edge(false),
            crate::actions::Action::Edge(true),
        ])
    {
        return Err("点击、取消、Enter 或隐私窗口路由错误".into());
    }
    let mut frames = Vec::new();
    for id in [101, 102, 103, 104] {
        SendMessageW(h, WM_COMMAND, id, 0);
        frames.push(chrome::offline(v.w, v.h, |dc| paint(dc, v, true))?);
    }
    for i in 0..frames.len() {
        for j in (i + 1)..frames.len() {
            if frames[i] == frames[j] {
                return Err("切换材质未改变窗口输出".into());
            }
        }
    }
    SendMessageW(h, WM_COMMAND, 188, 0);
    SendMessageW(h, WM_KEYDOWN, 82, 0);
    let options = GetSubMenu(edge_host::menu(h), 1);
    let reflection_state = GetMenuState(options, 110, MF_BYCOMMAND);
    if reflection_state & (MF_GRAYED | MF_DISABLED) == 0 || reflection_state & MF_CHECKED != 0
        || with(|ui| ui.scene.macos_style && ui.reflection && !ui.draw_reflections()) != Some(true)
    {
        return Err("macOS 经典未禁用倒影或修改了海港融合设置".into());
    }
    chrome::offline(v.w, v.h, |dc| paint(dc, v, true))?;
    SendMessageW(h, WM_COMMAND, 187, 0);
    let reflection_state = GetMenuState(options, 110, MF_BYCOMMAND);
    if reflection_state & (MF_GRAYED | MF_DISABLED) != 0 || reflection_state & MF_CHECKED == 0
        || with(|ui| !ui.scene.macos_style && ui.reflection) != Some(true)
    {
        return Err("切回海港融合没有保留倒影设置".into());
    }
    SendMessageW(h, WM_KEYDOWN, 82, 0);
    SendMessageW(h, WM_KEYDOWN, 66, 0);
    if with(|u| (!u.reflection, u.back)) != Some((true, Backdrop::Grid)) {
        return Err("背景/倒影快捷键未生效".into());
    }
    SendMessageW(h, LEAVE, 0, 0);
    if with(|u| u.scene.hot) != Some(None) {
        return Err("移出后仍悬停".into());
    }
    crate::write_stdout_line("PASS hidden window: hit, switches, 3 rendered modes, reflection, background, leave")?;
    Ok(())
}
pub fn run(how: Run<'_>) -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if let Run::PinDrop(dir) = how {
            std::fs::create_dir(dir).map_err(|e| format!("请提供尚不存在的验收目录：{e}"))?;
            let local = std::path::absolute(dir)
                .map_err(|e| e.to_string())?
                .join("local");
            std::fs::create_dir(&local).map_err(|e| e.to_string())?;
            std::env::set_var("LOCALAPPDATA", local);
        }
        let desktop = is_interactive(&how) && !cfg!(feature = "content-qa");
        let _activity_session = desktop.then(harbor_activity_island::activities::Session::default);
        let (layout, persist_dir, mut notice) =
            pin_ui::initial(is_interactive(&how) || matches!(how, Run::PinDrop(_)));
        let saved_shell = if desktop {
            harbor_app_preferences::shell_state::migrate_display_modes()
        } else if is_interactive(&how) {
            harbor_app_preferences::shell_state::load_from_env()
        } else {
            harbor_app_preferences::ShellState::default()
        };
        let appearance = if is_interactive(&how) {
            appearance_pref::open(saved_shell.dock_profile())
        } else {
            appearance_pref::State::disabled()
        };
        let saved_edge = layout_edge(&saved_shell.dock_edge);
        let (dock_edge, mode_override) = match how {
            Run::EdgeDockOn { edge, mode } => (edge, mode),
            _ => (saved_edge, None),
        };
        let initial_mode = mode_override.unwrap_or_else(|| appearance.initial_mode(Mode::Liquid));
        if let Some(error) = appearance.notice() {
            let error = format!("{error}；本次沿用默认液态");
            notice = Some(match notice {
                Some(prior) => format!("{prior}；{error}"),
                None => error,
            });
        }
        let theme = if is_interactive(&how) {
            theme_pref::State::open(&saved_shell)
        } else {
            theme_pref::State::disabled()
        };
        if let Some(error) = theme.notice() {
            notice = Some(match notice {
                Some(prior) => format!("{prior}；{error}"),
                None => error,
            });
        }
        let palette = if is_interactive(&how) {
            theme.palette(theme_pref::system_colors())
        } else {
            None
        };
        let prefs = if is_interactive(&how) {
            harbor_app_preferences::load_from_env()
        } else {
            Preferences::default()
        };
        let policy = current_runtime_policy(&prefs);
        let mut scene = Scene::from_layout(&layout);
        if is_interactive(&how) {
            let saved_layout = harbor_app_preferences::smooth_layout::load_from_env();
            scene.set_smooth_layout(saved_layout.order, saved_layout.hidden, saved_layout.items);
        }
        scene.smooth_joined = saved_shell.smooth_joined;
        scene.set_style(saved_shell.dock_style());
        let initial_running_order = persist_dir
            .as_deref()
            .map(crate::running_apps::load_order)
            .unwrap_or_default();
        let state = Ui {
            edge: None,
            dock_edge,
            display: Default::default(),
            engine: None,
            live: None,
            clock: None,
            tracking: false,
            pressed: None,
            suppress_app_double_click: false,
            drop_hint: None,
            drop_registered: false,
            gesture: Default::default(),
            running_drag: None,
            layout,
            persist_dir,
            action_log: (!is_interactive(&how)).then(Vec::new),
            notice,
            scene,
            mode: initial_mode,
            back: Backdrop::Harbor,
            reflection: saved_shell.dock_reflection,
            macos_style: is_interactive(&how) && saved_shell.desktop_style == "macos",
            smooth_feed: None,
            readings: Default::default(),
            tray_feed: Default::default(),
            dock_size: saved_shell.dock_size(),
            sizing: sizing::Editor::default(),
            reduced: system_reduced() || saved_shell.dock_motion().reduced,
            motion: saved_shell.dock_motion(),
            corners: hot_corners::State::new(saved_shell.hot_corners()),
            shell_message: 0,
            selected: None,
            warning: None,
            startup: if desktop {
                startup_pref::open()
            } else {
                startup_pref::State::unavailable("当前自检不读取启动偏好")
            },
            appearance,
            theme,
            palette,
            tray: None,
            prefs,
            policy,
            last: Instant::now(),
            ticking: false,
            polling: polling::Mode::Idle,
            session_watch: Default::default(),
            running_art_cache: std::collections::HashMap::new(),
            running_order: initial_running_order,
            running_signature: Vec::new(),
            recent: crate::running_apps::RecentApps::new(is_interactive(&how) && saved_shell.dock_recent_apps),
            pin_limit: saved_shell.dock_pin_limit,
            show_recycle_bin: saved_shell.dock_recycle_bin(),
            recycle_bin: Default::default(),
        };
        UI.with(|s| *s.borrow_mut() = Some(state));
        let h = create()?;
        #[cfg(feature = "content-qa")]
        if let Err(error) = telemetry::content::start(h) {
            DestroyWindow(h);
            UI.with(|slot| slot.borrow_mut().take());
            return Err(format!("窗口测量未能在隔离环境中启动：{error}"));
        }
        with(|ui| ui.readings.bind(h));
        SetWindowLongPtrW(h, GWLP_USERDATA, desktop as isize);
        let mut desktop_guard = if desktop {
            match crate::desktop_guard::start() {
                Ok(guard) => guard,
                Err(error) => {
                    DestroyWindow(h);
                    UI.with(|slot| slot.borrow_mut().take());
                    return Err(format!("桌面恢复保护启动失败，已取消本次接管：{error}"));
                }
            }
        } else {
            None
        };
        let live = Live::new(h);
        with(|u| match live {
            Ok(l) => u.live = Some(l),
            Err(e) => u.warning = Some(format!("兼容绘制：{e}")),
        });
        let result = match how {
            #[cfg(feature = "content-qa")]
            Run::Interactive | Run::EdgeDock if !desktop => qa_host::replay(h, matches!(how, Run::EdgeDock)),
            Run::Interactive | Run::Windowed | Run::EdgeDock | Run::EdgeDockOn { .. } => {
                harbor_studio::desktop_tools::session::request_early_shutdown();
                with(|u| {
                    u.clock = FrameClock::new(h).ok();
                    u.tray = Some(tray::TrayIcon::register(h));
                });
                feedback::register(h);
                let _file_drop = file_drop::register(h);
                // Resolve placement before the first ShowWindow so a saved edge launch
                // cannot flash its normal window or take focus from a fullscreen app.
                let start_edge = matches!(how, Run::EdgeDock | Run::EdgeDockOn { .. })
                    || (matches!(how, Run::Interactive)
                        && with(|u| startup_pref::wants_edge(&u.startup)) == Some(true));
                if start_edge {
                    if let Err(e) = edge_host::toggle(h) {
                        with(|u| u.notice = Some(e));
                    }
                    if with(|u| u.edge.as_ref().is_some_and(edge_host::State::hidden)) != Some(true) {
                        edge_host::start(h);
                        ShowWindow(h, SW_SHOWNOACTIVATE);
                        sync_running_apps(h);
                        edge_host::apply_z_order(h);
                        refresh(h);
                    }
                } else {
                    ShowWindow(h, SW_SHOWNORMAL);
                }
                let watch = harbor_performance_panel::SessionWatch::listen(h);
                with(|ui| ui.session_watch = watch);
                polling::start(h);
                if with(smooth::poll) == Some(true) {
                    refresh(h);
                }
                harbor_studio::desktop_tools::session::apply_startup(h, &saved_shell);
                harbor_studio::desktop_tools::icon_policy::refresh(h);
                if saved_shell.menubar_enabled {
                    let _ = crate::actions::open_menubar_in_process();
                } else if saved_shell.desktop_style != "macos" && saved_shell.island_enabled {
                    let _ = crate::actions::open_activity_island_in_process();
                }
                if with(|u| u.action_log.is_none()).unwrap_or(false) {
                    update_island::start(h);
                    hotkeys::sync(h, saved_shell.global_hotkeys_enabled);
                    harbor_studio::restore_saved_glass_widgets();
                    harbor_studio::restore_saved_live_wallpaper_async();
                    if matches!(how, Run::Interactive)
                        && saved_shell.onboarding_version < harbor_studio::quick_setup::ONBOARDING_VERSION
                    {
                        let _ = crate::actions::open_studio_in_process();
                    }
                    let _ = std::thread::Builder::new()
                        .name("harbor-launcher-prewarm".into())
                        .spawn(|| {
                            std::thread::sleep(std::time::Duration::from_millis(1400));
                            harbor_studio::prewarm_launcher_catalog();
                        });
                }
                UpdateWindow(h);
                harbor_studio::notify_studio_state_changed();
                harbor_app_preferences::runtime_log::info("desktop-session", "Dock 窗口及消息循环已就绪");
                let mut m = zeroed();
                loop {
                    match GetMessageW(&mut m, 0, 0, 0) {
                        -1 => break Err(format!("消息循环：{}", std::io::Error::last_os_error())),
                        0 => break Ok(()),
                        _ => {
                            TranslateMessage(&m);
                            DispatchMessageW(&m);
                        }
                    }
                }
            }
            Run::GpuFrames(dir) => gpu_frames(dir),
            Run::PinDrop(dir) => pin_qa::check(h, dir),
            Run::Check => hidden(h, None),
            Run::DisplayCheck => display::check(h),
            Run::ThemeCheck => theme_qa::check(h),
            #[cfg(test)]
            Run::SessionCheck => session_qa::check(h),
            #[cfg(test)]
            Run::DesktopCheck => session_qa::show_desktop(h),
            #[cfg(test)]
            Run::HoverCheck(check) => check(h),
            #[cfg(test)]
            Run::CadenceCheck => cadence_qa::sweep(h),
            #[cfg(test)]
            Run::PollingCheck => polling::measure(h),
            Run::Shot(path) => hidden(h, Some(path)),
        };
        if IsWindow(h) != 0 {
            DestroyWindow(h);
        }
        if desktop && harbor_studio::desktop_tools::session::recovery_needed() {
            if let Some(guard) = &mut desktop_guard {
                guard.handoff();
            }
        }
        drag_ghost::hide();
        window_preview::destroy();
        UI.with(|s| s.borrow_mut().take());
        result
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;

    #[test]
    fn only_user_facing_runs_may_open_startup_material_preferences() {
        for how in [Run::Interactive, Run::Windowed, Run::EdgeDock] {
            assert!(is_interactive(&how));
        }
        for how in [
            Run::Check,
            Run::DisplayCheck,
            Run::ThemeCheck,
            Run::Shot(Path::new("unused.bmp")),
            Run::GpuFrames(Path::new("unused")),
            Run::PinDrop(Path::new("unused")),
        ] {
            assert!(!is_interactive(&how));
        }
    }

    #[test]
    fn options_contain_unique_material_commands_and_existing_material_ids() {
        unsafe {
            let menu = make_menu();
            assert_ne!(menu, 0);
            let material = GetSubMenu(menu, 0);
            let options = GetSubMenu(menu, 1);
            let count_id = |menu, id| {
                (0..GetMenuItemCount(menu))
                    .filter(|&index| GetMenuItemID(menu, index) == id)
                    .count()
            };
            for id in [101, 102, 103, 104] {
                assert_eq!(count_id(material, id), 1);
            }
            for id in [
                113,
                114,
                121,
                122,
                123,
                124,
                appearance_pref::SAVE,
                appearance_pref::CLEAR,
                theme_pref::DARK,
                theme_pref::LIGHT,
                theme_pref::ORIGINAL,
            ] {
                assert_eq!(count_id(options, id), 1);
            }
            assert_ne!(DestroyMenu(menu), 0);
        }
    }
}
