use super::*;
use harbor_activity_island::update::{self, Button, Canvas, Card, Frame, Phase};
use harbor_app_preferences::{runtime::effective_dpi_scale, Language};
use harbor_studio::updater::{self, island::{self, Notice}};

pub(super) const CHECK: usize = 8251;
pub(super) const LAYOUT: usize = 8252;
const ANIMATE: usize = 1;
const WINDOW_CLASS: &str = "HarborDock.StartupUpdate.v1";

#[derive(Default)]
struct Host {
    attempts: u8,
    popup: Option<Popup>,
}

thread_local! {
    static HOST: RefCell<Host> = RefCell::new(Host::default());
}

fn popup<Output>(action: impl FnOnce(&mut Popup) -> Output) -> Option<Output> {
    HOST.with(|host| host.try_borrow_mut().ok()?.popup.as_mut().map(action))
}

fn enabled() -> bool {
    with(|ui| ui.prefs.update_reminders && ui.action_log.is_none()) == Some(true)
}

pub(super) unsafe fn start(dock: HWND) {
    island::attach(dock);
    if enabled() {
        SetTimer(dock, CHECK, 1600, None);
    }
}

pub(super) unsafe fn check(dock: HWND) {
    KillTimer(dock, CHECK);
    if enabled() {
        let attempt = HOST.with(|slot| {
            let mut host = slot.borrow_mut();
            host.attempts = host.attempts.saturating_add(1);
            host.attempts
        });
        if attempt <= 2 {
            island::check(attempt == 1);
        }
    }
}

pub(super) unsafe fn changed(dock: HWND, automatic: bool) {
    if !enabled() {
        dismiss(dock);
        return;
    }
    match island::current(automatic) {
        Notice::RetryCheck => {
            if HOST.with(|slot| slot.borrow().attempts == 1) {
                SetTimer(dock, CHECK, 60000, None);
            }
        }
        Notice::Show(card) if card.phase == Phase::Offer => {
            if let Some(window) = Popup::new(dock, card) {
                HOST.with(|slot| slot.borrow_mut().popup = Some(window));
                refresh(dock);
            }
        }
        Notice::Show(card) => {
            if popup(|window| window.replace(card)) == Some(false) {
                dismiss(dock);
            }
        }
        Notice::Clear => dismiss(dock),
    }
}

pub(super) unsafe fn refresh(dock: HWND) {
    if !enabled() {
        KillTimer(dock, CHECK);
        dismiss(dock);
        return;
    }
    reposition(dock, false);
}

pub(super) unsafe fn reposition(dock: HWND, reset_clock: bool) {
    popup(|window| {
        if reset_clock {
            if let Some(clock) = &window.clock {
                clock.reset_output();
            }
        }
        window.place(layout(dock));
        if with(|ui| ui.display.suspended || ui.polling != polling::Mode::Idle) == Some(true) {
            KillTimer(dock, LAYOUT);
        } else {
            SetTimer(dock, LAYOUT, 650, None);
        }
    });
}

unsafe fn dismiss(dock: HWND) {
    KillTimer(dock, LAYOUT);
    let previous = HOST.with(|slot| slot.try_borrow_mut().ok()?.popup.take());
    drop(previous);
}

pub(super) unsafe fn stop(dock: HWND) {
    island::attach(0);
    KillTimer(dock, CHECK);
    dismiss(dock);
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    left: i32,
    top: i32,
    scale: f32,
    language: Language,
    reduced: bool,
}

unsafe fn layout(dock: HWND) -> Option<Layout> {
    let (language, percent, reduced, quiet) = with(|ui| (
        ui.prefs.language,
        ui.prefs.interface_scale,
        ui.reduced || ui.policy.pause_background_effects,
        ui.display.suspended || ui.policy.game_mode || ui.polling != polling::Mode::Idle,
    ))?;
    if quiet || fullscreen::foreground_fullscreen() {
        return None;
    }
    let monitor = MonitorFromWindow(dock, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..zeroed() };
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return None;
    }
    let work = info.rcWork;
    let width = work.right - work.left;
    let scale = effective_dpi_scale(GetDpiForWindow(dock).max(96), percent)
        .min(width as f32 / update::SURFACE_WIDTH);
    let surface_width = (update::SURFACE_WIDTH * scale).ceil() as i32;
    let height = (update::SURFACE_HEIGHT * scale).ceil() as i32;
    let left = work.left + (width - surface_width) / 2;
    let mut top = work.top + (8.0 * scale).round() as i32;
    for neighbor in [
        dock,
        FindWindowW(wide(menubar::WINDOW_CLASS).as_ptr(), null()),
        FindWindowW(wide(harbor_activity_island::WINDOW_CLASS).as_ptr(), null()),
    ] {
        let mut bounds = zeroed();
        if neighbor != 0 && IsWindowVisible(neighbor) != 0 && IsIconic(neighbor) == 0
            && GetWindowRect(neighbor, &mut bounds) != 0
            && bounds.left < left + surface_width && bounds.right > left
            && bounds.top < top + height && bounds.bottom > top && bounds.bottom + height <= work.bottom
        {
            top = bounds.bottom;
        }
    }
    Some(Layout { left, top, scale, language, reduced })
}

struct Popup {
    dock: HWND,
    hwnd: HWND,
    canvas: Option<Canvas>,
    layout: Option<Layout>,
    card: Card,
    since: Instant,
    clock: Option<FrameClock>,
    animating: bool,
    hover: Option<Button>,
    pressed: Option<Button>,
}

impl Popup {
    unsafe fn new(dock: HWND, card: Card) -> Option<Self> {
        let instance = GetModuleHandleW(null());
        let class = wide(WINDOW_CLASS);
        let definition = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            hCursor: LoadCursorW(0, IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&definition);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(), wide("HarborDock Update").as_ptr(), WS_POPUP,
            0, 0, 0, 0, 0, 0, instance, null(),
        );
        if hwnd == 0 {
            return None;
        }
        Some(Self {
            dock, hwnd, canvas: None, card, layout: None, since: Instant::now(),
            clock: None, animating: false, hover: None, pressed: None,
        })
    }

    unsafe fn animate(&mut self, active: bool) {
        if active != self.animating {
            self.animating = active;
            if active {
                if self.clock.is_none() {
                    self.clock = FrameClock::new(self.hwnd).ok();
                }
                if let Some(clock) = &self.clock {
                    clock.start();
                } else {
                    SetTimer(self.hwnd, ANIMATE, 16, None);
                }
            } else if let Some(clock) = &self.clock {
                clock.pause();
            } else {
                KillTimer(self.hwnd, ANIMATE);
            }
        }
    }

    unsafe fn reset_pointer(&mut self) {
        self.hover = None;
        self.pressed = None;
        if GetCapture() == self.hwnd {
            ReleaseCapture();
        }
    }

    unsafe fn place(&mut self, layout: Option<Layout>) {
        if self.layout == layout {
            return;
        }
        self.reset_pointer();
        self.layout = layout;
        if layout.is_some() {
            self.paint();
        } else {
            self.animate(false);
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    unsafe fn replace(&mut self, card: Card) -> bool {
        if self.card.version != card.version {
            return false;
        }
        let transition = std::mem::discriminant(&self.card.phase) != std::mem::discriminant(&card.phase);
        if transition {
            self.reset_pointer();
            if card.phase != Phase::Verifying {
                self.since = Instant::now();
            }
        }
        self.card = card;
        if transition || !self.animating {
            self.paint();
        }
        true
    }

    unsafe fn paint(&mut self) {
        let Some(layout) = self.layout else { return };
        let seconds = self.since.elapsed().as_secs_f32();
        let frame = Frame {
            card: &self.card, language: layout.language, seconds, reduced: layout.reduced,
            hover: self.hover, pressed: self.pressed,
        };
        if self.canvas.is_none() {
            self.canvas = Canvas::new().ok();
        }
        let origin = POINT { x: layout.left, y: layout.top };
        if !self.canvas.as_mut().is_some_and(|canvas| canvas.present(self.hwnd, origin, layout.scale, &frame)) {
            self.canvas = None;
            self.place(None);
            return;
        }
        if IsWindowVisible(self.hwnd) == 0 {
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.animate(self.card.phase.animating(seconds, layout.reduced));
    }

    fn hit(&self, position: LPARAM) -> Option<Button> {
        let scale = self.layout?.scale;
        self.card.phase.hit(position as i16 as f32 / scale, (position >> 16) as i16 as f32 / scale)
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        self.clock.take();
        unsafe { DestroyWindow(self.hwnd) };
    }
}

unsafe fn activate(dock: HWND, button: Button, version: &str) {
    match button {
        Button::Later => dismiss(dock),
        Button::Cancel => {
            updater::cancel_download();
        }
        Button::Download | Button::Retry => {
            if island::download(version).is_err()
                && crate::actions::open_studio_page_in_process("updates").is_ok()
            {
                dismiss(dock);
            }
        }
        Button::Restart => {
            if crate::actions::open_studio_page_in_process("updates").is_ok() {
                dismiss(dock);
            }
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, param: WPARAM, position: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_LBUTTONDBLCLK => return 0,
        WM_NCHITTEST => {
            let mut point = POINT { x: position as i16 as i32, y: (position >> 16) as i16 as i32 };
            ScreenToClient(hwnd, &mut point);
            let inside = popup(|window| window.layout.is_some_and(|layout|
                update::contains(point.x as f32 / layout.scale, point.y as f32 / layout.scale)));
            return if inside == Some(true) { HTCLIENT as LRESULT } else { HTTRANSPARENT as LRESULT };
        }
        FRAME => {
            popup(|window| {
                if window.clock.as_ref().is_some_and(|clock| clock.consume(param)) {
                    window.paint();
                }
            });
        }
        WM_TIMER if param == ANIMATE => {
            popup(|window| {
                if window.animating && window.clock.is_none() {
                    window.paint();
                }
            });
        }
        WM_MOUSEMOVE | LEAVE | WM_LBUTTONDOWN => {
            if message == WM_MOUSEMOVE {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
            }
            popup(|window| {
                let hit = if message == LEAVE { None } else { window.hit(position) };
                if message == WM_LBUTTONDOWN && hit.is_some() {
                    window.pressed = hit;
                    SetCapture(hwnd);
                }
                if hit != window.hover || message == WM_LBUTTONDOWN {
                    window.hover = hit;
                    window.paint();
                }
            });
        }
        WM_LBUTTONUP => {
            let action = popup(|window| {
                let pressed = window.pressed.take()?;
                window.paint();
                (window.hit(position) == Some(pressed)).then(|| (window.dock, pressed, window.card.version.clone()))
            }).flatten();
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if let Some((dock, button, version)) = action {
                activate(dock, button, &version);
            }
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            popup(|window| {
                if window.pressed.is_some() {
                    window.reset_pointer();
                    window.paint();
                }
            });
        }
        WM_CLOSE => {
            if let Some(dock) = popup(|window| window.dock) {
                dismiss(dock);
            }
        }
        _ => return DefWindowProcW(hwnd, message, param, position),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_popup_yields_the_top_edge_and_cannot_turn_cancel_into_restart() {
        preview_qa::isolated_desktop(|| run(Run::HoverCheck(exercise)).unwrap());
    }

    fn point(horizontal: i32, vertical: i32) -> LPARAM {
        horizontal as u16 as LPARAM | ((vertical as u16 as LPARAM) << 16)
    }

    unsafe fn next_frame(hwnd: HWND) {
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        let mut message = zeroed();
        while PeekMessageW(&mut message, hwnd, FRAME, FRAME, PM_REMOVE) == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        DispatchMessageW(&message);
    }

    unsafe fn exercise(dock: HWND) -> Result<(), String> {
        assert_eq!(GetShellWindow(), 0);
        let card = |phase| Card { version: "1.0.1".into(), phase };
        for (classic, percent) in [(false, 100), (true, 150)] {
            with(|ui| {
                ui.set_style(classic);
                ui.prefs.interface_scale = percent;
                ui.policy.game_mode = false;
                ui.policy.pause_background_effects = false;
                ui.reduced = false;
                ui.polling = polling::Mode::Idle;
            });
            let initial = layout(dock).unwrap();
            let class = if classic { menubar::WINDOW_CLASS } else { harbor_activity_island::WINDOW_CLASS };
            let neighbor = session_qa::shell_window(class, 0);
            SetWindowPos(neighbor, HWND_TOPMOST, initial.left, initial.top, 300, 48, SWP_NOACTIVATE);
            let foreground = GetForegroundWindow();
            let mut area = layout(dock).unwrap();
            area.reduced = false;
            assert!(area.top >= initial.top + 48);
            let window = Popup::new(dock, card(Phase::Offer)).unwrap();
            let hwnd = window.hwnd;
            HOST.with(|slot| slot.borrow_mut().popup = Some(window));
            popup(|window| window.place(Some(area)));
            assert_ne!(IsWindowVisible(hwnd), 0);
            assert_eq!(GetForegroundWindow(), foreground);
            assert_eq!(SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0), MA_NOACTIVATE as LRESULT);
            let corner = point(area.left, area.top);
            assert_eq!(SendMessageW(hwnd, WM_NCHITTEST, 0, corner), HTTRANSPARENT as LRESULT);
            let position = |across: f32| point((across * area.scale) as i32, (39.0 * area.scale) as i32);
            let primary = position(400.0);
            let secondary = position(300.0);
            SendMessageW(hwnd, WM_LBUTTONDOWN, 1, primary);
            assert_eq!(popup(|window| window.pressed), Some(Some(Button::Download)));
            SendMessageW(hwnd, WM_LBUTTONUP, 0, secondary);
            assert_ne!(IsWindow(hwnd), 0);
            popup(|window| {
                window.replace(card(Phase::Downloading { bytes: 400, total: 1000 }));
                assert!(window.animating);
                assert!(window.clock.is_some());
                window.place(None);
                assert!(!window.animating);
                assert_eq!(IsWindowVisible(hwnd), 0);
                window.place(Some(area));
                assert!(window.animating);
            });
            next_frame(hwnd);
            polling::coverage(dock, true);
            assert_eq!(popup(|window| window.animating), Some(false));
            assert_eq!(IsWindowVisible(hwnd), 0);
            polling::coverage(dock, false);
            assert_eq!(popup(|window| window.animating), Some(true));
            assert_ne!(IsWindowVisible(hwnd), 0);
            SendMessageW(dock, WM_POWERBROADCAST, PBT_APMSUSPEND as usize, 0);
            assert_eq!(popup(|window| window.animating), Some(false));
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert!(layout(dock).is_none());
            SendMessageW(dock, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize, 0);
            let mut message = zeroed();
            assert_ne!(
                PeekMessageW(&mut message, dock, display::RECOVER, display::RECOVER, PM_REMOVE),
                0
            );
            DispatchMessageW(&message);
            assert_eq!(popup(|window| window.animating), Some(true));
            assert_ne!(IsWindowVisible(hwnd), 0);
            next_frame(hwnd);
            SendMessageW(hwnd, WM_LBUTTONDOWN, 1, primary);
            assert_eq!(popup(|window| window.pressed), Some(Some(Button::Cancel)));
            popup(|window| {
                window.replace(card(Phase::Verifying));
                window.replace(card(Phase::Ready));
                assert_eq!(window.hit(primary), Some(Button::Restart));
                assert_eq!(window.pressed, None);
                window.since -= std::time::Duration::from_secs(1);
            });
            SendMessageW(hwnd, WM_LBUTTONUP, 0, primary);
            SendMessageW(hwnd, WM_LBUTTONDBLCLK, 1, primary);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, primary);
            next_frame(hwnd);
            assert_eq!(popup(|window| window.animating), Some(false));
            assert_ne!(IsWindowVisible(hwnd), 0);
            SendMessageW(hwnd, WM_LBUTTONDOWN, 1, secondary);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, secondary);
            assert_eq!(IsWindow(hwnd), 0);
            assert_eq!(GetCapture(), 0);
            DestroyWindow(neighbor);
        }
        Ok(())
    }
}
