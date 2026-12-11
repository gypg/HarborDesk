//! Window lifecycle and paint scheduling. Modal input and shell actions live in distinct modules.
mod appearance_pref;
mod display;
mod edge_host;
mod fullscreen;
mod input;
mod pin_qa;
mod pin_ui;
mod startup_pref;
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
pub enum Run<'a> {
    /// Compatibility name retained for the existing no-argument entry point.
    Interactive,
    /// Explicitly force a normal window, ignoring the saved next-launch mode.
    Windowed,
    EdgeDock,
    DisplayCheck,
    Check,
    Shot(&'a Path),
    GpuFrames(&'a Path),
    PinDrop(&'a Path),
}
fn is_interactive(how: &Run<'_>) -> bool {
    matches!(how, Run::Interactive | Run::Windowed | Run::EdgeDock)
}
struct Ui {
    edge: Option<edge_host::State>,
    display: display::State,
    engine: Option<Renderer>,
    live: Option<Live>,
    clock: Option<FrameClock>,
    tracking: bool,
    pressed: Option<input::Target>,
    gesture: harbor_dock_pins::gesture::Gesture,
    layout: harbor_dock_pins::Layout,
    persist_dir: Option<std::path::PathBuf>,
    action_log: Option<Vec<crate::actions::Action>>,
    notice: Option<String>,
    scene: Scene,
    mode: Mode,
    back: Backdrop,
    reflection: bool,
    reduced: bool,
    selected: Option<usize>,
    warning: Option<String>,
    startup: startup_pref::State,
    appearance: appearance_pref::State,
    last: Instant,
    ticking: bool,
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
    let mut r = zeroed();
    GetClientRect(h, &mut r);
    if edge_host::active() {
        View::strip(r.right, r.bottom)
    } else {
        View::new(r.right, r.bottom)
    }
}
fn paint(dc: HDC, v: View, strict: bool) -> Result<(), String> {
    with(|u| {
        if u.engine.is_none() {
            u.engine = Some(Renderer::new()?);
        }
        u.engine.as_mut().unwrap().selection(u.selected);
        let frame = match u.engine.as_mut().unwrap().frame(
            &u.scene,
            v.dpi,
            u.mode,
            u.back,
            u.reflection,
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
                    u.reflection,
                    true,
                )?
            }
            Err(e) => return Err(e),
        };
        unsafe {
            chrome::paint(
                dc,
                v,
                &frame,
                Chrome {
                    scene: &u.scene,
                    mode: u.mode,
                    backdrop: u.back,
                    reflection: u.reflection,
                    selection: u.selected,
                    warning: u.notice.as_deref().or(u.warning.as_deref()),
                },
            );
        }
        Ok(())
    })
    .unwrap_or_else(|| Err("窗口状态尚未就绪".into()))
}
fn live_paint(v: View, submit: bool) -> Option<Result<(), String>> {
    with(|u| {
        u.live.as_mut().map(|l| {
            l.draw(
                v,
                Chrome {
                    scene: &u.scene,
                    mode: u.mode,
                    backdrop: u.back,
                    reflection: u.reflection,
                    selection: u.selected,
                    warning: u.notice.as_deref().or(u.warning.as_deref()),
                },
                submit,
            )
        })
    })
    .flatten()
}
unsafe fn render_to(dc: HDC, v: View) -> Result<(), String> {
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
    let res = paint(mem, v, false);
    if res.is_ok() {
        BitBlt(dc, 0, 0, v.w, v.h, mem, 0, 0, SRCCOPY);
    }
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    res
}
unsafe fn refresh(h: HWND) {
    if let Err(e) = edge_host::reshape(h) {
        edge_host::fallback(h, e);
    }
    InvalidateRect(h, null(), 0);
}
unsafe fn animate(h: HWND) {
    let start = with(|u| {
        if u.ticking || u.display.suspended || u.edge.as_ref().is_some_and(|s| s.yielded) {
            return false;
        }
        u.ticking = true;
        u.last = Instant::now();
        if let Some(c) = &u.clock {
            c.start();
            false
        } else {
            true
        }
    })
    .unwrap_or(false);
    if start && SetTimer(h, TICK, 16, None) == 0 {
        with(|u| {
            u.ticking = false;
            u.scene.step(1. / 60., true);
        });
        refresh(h);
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
        u.ticking = u.scene.step(dt, u.reduced);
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
    refresh(h);
    UpdateWindow(h);
}
unsafe fn command(h: HWND, id: u32) {
    if let Some(action) = crate::actions::panel(id) {
        input::dispatch(h, 6, action);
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
        update_menu(h);
        refresh(h);
        return;
    }
    if id == 130 {
        MessageBoxW(h,wide("F8：贴到屏幕底部，再按一次还原。贴边时右键也能返回窗口；前台应用全屏时 Dock 会让位。\n\n点九宫格搜索应用：输入名称，用 ↑/↓ 选择，Enter 打开。Esc 清空输入，再按关闭。\n\n把本地 .exe 或 .lnk 放到 Dock 上可以固定应用（最多 4 个）。Edge 图标专门接收 Edge 配置。拖动图标到竖线处松开排序，Esc 取消；右键自选图标可移除。\n\n1 / 2 / 3：透明、磨砂、液态\nR：倒影　B：背景　A：减少动态效果\n方向键或 Tab：选图标　Enter：打开　Esc：退出 Dock").as_ptr(),wide("HarborDesk · 操作说明").as_ptr(),MB_OK|MB_ICONINFORMATION);
        return;
    }
    with(|u| match id {
        101 | 102 | 103 => {
            u.mode = appearance_pref::preview_mode(id).unwrap();
            u.warning = None;
        }
        110 => u.reflection = !u.reflection,
        111 => u.reduced = !u.reduced,
        112 => {
            u.back = if u.back == Backdrop::Harbor {
                Backdrop::Grid
            } else {
                Backdrop::Harbor
            }
        }
        _ => {}
    });
    refresh(h);
    animate(h);
}
unsafe fn make_menu() -> HMENU {
    let menu = CreateMenu();
    let modes = CreatePopupMenu();
    let opts = CreatePopupMenu();
    for (id, s) in [(101, "透明\t1"), (102, "磨砂\t2"), (103, "液态\t3")] {
        AppendMenuW(modes, MF_STRING, id, wide(s).as_ptr());
    }
    for (id, s) in [
        (110, "显示倒影\tR"),
        (111, "减少动态效果\tA"),
        (112, "使用折射网格\tB"),
        (113, "贴边 Dock\tF8"),
        (114, "下次启动时贴边"),
        (appearance_pref::SAVE as usize, "将当前材质用于下次启动"),
        (appearance_pref::CLEAR as usize, "清除启动材质"),
        (130, "操作说明\tF1"),
        (140, "退出\tEsc"),
    ] {
        AppendMenuW(opts, MF_STRING, id, wide(s).as_ptr());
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
    let Some((mode, checks, startup, appearance)) = with(|u| {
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
            [
                (110, u.reflection),
                (111, u.reduced),
                (112, u.back == Backdrop::Grid),
                (113, u.edge.is_some()),
            ],
            startup_pref::menu_item(&u.startup),
            appearance_pref::menu_items(&u.appearance),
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
        103,
        match mode {
            Mode::Transparent => 101,
            Mode::Frosted => 102,
            Mode::Liquid => 103,
        },
        MF_BYCOMMAND,
    );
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
    for (id, label, flags) in appearance {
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
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(h, &mut ps);
            if let Err(e) = render_to(dc, view(h)) {
                let mut r = ps.rcPaint;
                DrawTextW(dc, wide(&e).as_ptr(), -1, &mut r, DT_LEFT | DT_WORDBREAK);
            }
            EndPaint(h, &ps);
            telemetry::finish("gdi");
            0
        }
        WM_MOUSEMOVE => {
            if pin_ui::moved(h, l) {
                return 0;
            }
            let pos = view(h).pos(l as i16 as i32, ((l as usize) >> 16) as i16 as i32);
            let change = with(|u| u.scene.pointer(Some(pos))).unwrap_or(false);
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
            0
        }
        LEAVE => {
            if with(|u| {
                u.tracking = false;
                u.scene.pointer(None)
            }) == Some(true)
            {
                animate(h);
            }
            0
        }
        WM_LBUTTONDOWN => {
            input::down(h, l);
            0
        }
        WM_LBUTTONUP => {
            input::up(h, l);
            0
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            pin_ui::cancel(h);
            DefWindowProcW(h, msg, w, l)
        }
        WM_CONTEXTMENU => {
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
        WM_KEYDOWN => {
            let key = w as u32;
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
            let cmd = match key {
                49..=51 => 101 + key - 49,
                82 => 110,
                65 => 111,
                66 => 112,
                112 => 130,
                119 => 113,
                27 => 140,
                _ => 0,
            };
            if cmd != 0 {
                if l & (1 << 30) == 0 {
                    command(h, cmd);
                }
                return 0;
            }
            if matches!(key, 13 | 32) && l & (1 << 30) == 0 {
                if let Some(i) = with(|u| u.selected).flatten() {
                    input::activate(h, i);
                }
                return 0;
            }
            if matches!(key, 9 | 37 | 39) {
                let backwards = key == 37 || (key == 9 && GetKeyState(VK_SHIFT as i32) < 0);
                with(|u| {
                    let i = u.scene.navigate(u.selected, backwards);
                    u.selected = Some(i);
                    let r = u.scene.slots[i];
                    u.scene.pointer(Some((r.x + r.width / 2., 120.)));
                });
                animate(h);
            }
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
        fullscreen::RECHECK => {
            edge_host::recheck(h);
            0
        }
        edge_host::REANCHOR => {
            edge_host::reanchor(h);
            0
        }
        FRAME => {
            if with(|u| u.clock.as_ref().is_some_and(|c| c.consume(w))) == Some(true) {
                advance(h);
            }
            0
        }
        WM_TIMER if w == TICK => {
            advance(h);
            0
        }
        0x85e1 => {
            telemetry::phase(w);
            0
        }
        WM_SIZE if w == SIZE_MINIMIZED as usize => {
            with(|u| {
                u.ticking = false;
                u.scene.pointer(None);
                u.scene.step(1. / 60., true);
                if let Some(c) = &u.clock {
                    c.pause();
                }
            });
            KillTimer(h, TICK);
            0
        }
        WM_SETTINGCHANGE if w == SPI_SETCLIENTAREAANIMATION as usize => {
            let r = system_reduced();
            with(|u| u.reduced = r);
            animate(h);
            0
        }
        display::RECOVER => {
            display::rebuild(h);
            0
        }
        WM_DISPLAYCHANGE => {
            display::queue(h, false);
            0
        }
        WM_SETTINGCHANGE if w == SPI_SETWORKAREA as usize && edge_host::active() => {
            PostMessageW(h, edge_host::REANCHOR, 0, 0);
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
            if edge_host::active() {
                PostMessageW(h, edge_host::REANCHOR, 0, 0);
            }
            refresh(h);
            0
        }
        WM_DESTROY => {
            edge_host::finish();
            with(|u| {
                u.clock.take();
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
        style: CS_HREDRAW | CS_VREDRAW,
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
    let h = CreateWindowExW(
        0,
        cls.as_ptr(),
        wide("HarborDesk · 交互 Dock").as_ptr(),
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
    for id in [101, 102, 103] {
        SendMessageW(h, WM_COMMAND, id, 0);
        frames.push(chrome::offline(v.w, v.h, |dc| paint(dc, v, true))?);
    }
    if frames.windows(2).any(|w| w[0] == w[1]) {
        return Err("切换材质未改变窗口输出".into());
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
    println!("PASS hidden window: hit, switches, 3 rendered modes, reflection, background, leave");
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
        let (layout, persist_dir, mut notice) =
            pin_ui::initial(is_interactive(&how) || matches!(how, Run::PinDrop(_)));
        let appearance = if is_interactive(&how) {
            appearance_pref::open()
        } else {
            appearance_pref::State::disabled()
        };
        let initial_mode = appearance.initial_mode(Mode::Liquid);
        if let Some(error) = appearance.notice() {
            let error = format!("{error}；本次沿用默认液态");
            notice = Some(match notice {
                Some(prior) => format!("{prior}；{error}"),
                None => error,
            });
        }
        let scene = Scene::from_layout(&layout);
        let state = Ui {
            edge: None,
            display: Default::default(),
            engine: None,
            live: None,
            clock: None,
            tracking: false,
            pressed: None,
            gesture: Default::default(),
            layout,
            persist_dir,
            action_log: (!is_interactive(&how)).then(Vec::new),
            notice,
            scene,
            mode: initial_mode,
            back: Backdrop::Harbor,
            reflection: true,
            reduced: system_reduced(),
            selected: None,
            warning: None,
            startup: if is_interactive(&how) {
                startup_pref::open()
            } else {
                startup_pref::State::unavailable("当前自检不读取启动偏好")
            },
            appearance,
            last: Instant::now(),
            ticking: false,
        };
        UI.with(|s| *s.borrow_mut() = Some(state));
        let h = create()?;
        let live = Live::new(h);
        with(|u| match live {
            Ok(l) => u.live = Some(l),
            Err(e) => u.warning = Some(format!("兼容绘制：{e}")),
        });
        let result = match how {
            Run::Interactive | Run::Windowed | Run::EdgeDock => {
                with(|u| u.clock = FrameClock::new(h).ok());
                windows_sys::Win32::UI::Shell::DragAcceptFiles(h, 1);
                // Resolve placement before the first ShowWindow so a saved edge launch
                // cannot flash its normal window or take focus from a fullscreen app.
                let start_edge = matches!(how, Run::EdgeDock)
                    || (matches!(how, Run::Interactive)
                        && with(|u| startup_pref::wants_edge(&u.startup)) == Some(true));
                if start_edge {
                    if let Err(e) = edge_host::toggle(h) {
                        with(|u| u.notice = Some(e));
                    }
                    if with(|u| u.edge.as_ref().is_some_and(|s| s.yielded)) != Some(true) {
                        ShowWindow(h, SW_SHOWNOACTIVATE);
                    }
                } else {
                    ShowWindow(h, SW_SHOWNORMAL);
                }
                UpdateWindow(h);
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
            Run::Shot(path) => hidden(h, Some(path)),
        };
        if IsWindow(h) != 0 {
            DestroyWindow(h);
        }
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
            for id in [101, 102, 103] {
                assert_eq!(count_id(material, id), 1);
            }
            for id in [113, 114, appearance_pref::SAVE, appearance_pref::CLEAR] {
                assert_eq!(count_id(options, id), 1);
            }
            assert_ne!(DestroyMenu(menu), 0);
        }
    }
}
