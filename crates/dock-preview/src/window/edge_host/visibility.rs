use super::*;
use harbor_app_preferences::shell_state::DockMode;
use std::time::Duration;
use windows::Win32::Graphics::Dwm::DWMWA_EXTENDED_FRAME_BOUNDS;

const HIDE_DELAY: Duration = Duration::from_millis(450);
const OVERLAP_INTERVAL: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layer {
    Disabled,
    Suppressed,
    Desktop,
    Raised,
}

pub(super) struct Visibility {
    pub mode: DockMode,
    pub topmost: bool,
    manual: bool,
    fullscreen: bool,
    summoned: bool,
    tucked: bool,
    obstructed: bool,
    last_scan: Option<Instant>,
    leave_since: Option<Instant>,
    drag_since: Option<Instant>,
}

impl Visibility {
    pub fn new(mode: DockMode, topmost: bool) -> Self {
        Self {
            mode,
            topmost,
            manual: false,
            fullscreen: false,
            summoned: false,
            tucked: false,
            obstructed: false,
            last_scan: None,
            leave_since: None,
            drag_since: None,
        }
    }

    pub fn layer(&self) -> Layer {
        if self.manual {
            Layer::Disabled
        } else if self.fullscreen {
            Layer::Suppressed
        } else if self.topmost || self.summoned {
            Layer::Raised
        } else if self.tucked {
            Layer::Suppressed
        } else {
            Layer::Desktop
        }
    }

    pub fn set_policy(&mut self, mode: DockMode, topmost: bool) {
        if self.mode == mode && self.topmost == topmost {
            return;
        }
        *self = Self {
            manual: self.manual,
            fullscreen: self.fullscreen,
            ..Self::new(mode, topmost)
        };
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.manual = !enabled;
        self.summoned = enabled && !self.fullscreen && !self.topmost;
        self.leave_since = None;
        self.drag_since = None;
    }

    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        if self.fullscreen != fullscreen {
            self.fullscreen = fullscreen;
            self.summoned = false;
            self.leave_since = None;
            self.drag_since = None;
            self.last_scan = None;
            self.tucked =
                self.mode == DockMode::Auto || self.mode == DockMode::Smart && self.obstructed;
        }
    }

    pub fn pollable(&self) -> bool {
        !self.topmost && !self.manual && !self.fullscreen
    }

    pub fn forced_hidden(&self) -> bool {
        self.manual || self.fullscreen
    }

    pub fn needs_scan(&self, now: Instant) -> bool {
        self.mode == DockMode::Smart
            && self
                .last_scan
                .is_none_or(|time| now.duration_since(time) >= OVERLAP_INTERVAL)
    }

    pub fn step(
        &mut self,
        now: Instant,
        overlap: Option<bool>,
        at_edge: bool,
        left_down: bool,
        keep: bool,
    ) {
        if !self.pollable() {
            return;
        }
        if let Some(blocked) = overlap {
            self.last_scan = Some(now);
            self.obstructed = blocked;
        }
        if !at_edge || !left_down {
            self.drag_since = None;
        }
        if at_edge
            && (!left_down
                || now.duration_since(*self.drag_since.get_or_insert(now))
                    >= Duration::from_millis(300))
        {
            self.summoned = true;
        }
        let tuck = self.mode == DockMode::Auto || self.mode == DockMode::Smart && self.obstructed;
        if !tuck {
            self.tucked = false;
        }
        if keep || at_edge || (!tuck && !self.summoned) {
            self.leave_since = None;
        } else if now.duration_since(*self.leave_since.get_or_insert(now)) >= HIDE_DELAY {
            self.summoned = false;
            self.tucked = tuck;
        }
    }
}

fn overlaps(bar: RECT, frame: RECT) -> bool {
    bar.left.max(frame.left) < bar.right.min(frame.right)
        && bar.top.max(frame.top) < bar.bottom.min(frame.bottom)
}

pub(super) unsafe fn obstructed(bar: RECT) -> bool {
    obstructed_above(bar, Desktop::boundary())
}

unsafe fn obstructed_above(bar: RECT, desktop: Option<Desktop>) -> bool {
    struct Check {
        bar: RECT,
        desktop: Option<Desktop>,
        found: bool,
    }
    unsafe extern "system" fn check_window(hwnd: HWND, data: LPARAM) -> BOOL {
        let check = &mut *(data as *mut Check);
        if check.desktop.is_some_and(|desktop| desktop.is_host(hwnd)) {
            return 0;
        }
        let mut frame: RECT = zeroed();
        if IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || GetWindowRect(hwnd, &mut frame) == 0
            || !overlaps(check.bar, frame)
            || crate::running_apps::application_pid(hwnd, std::process::id()).is_none()
        {
            return 1;
        }
        let mut bounds: RECT = zeroed();
        if DwmGetWindowAttribute(
            WinHwnd(hwnd as _),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .is_ok()
            && bounds.right > bounds.left
            && bounds.bottom > bounds.top
        {
            frame = bounds;
        }
        check.found = overlaps(check.bar, frame);
        i32::from(!check.found)
    }
    let mut check = Check { bar, desktop, found: false };
    EnumWindows(Some(check_window), (&mut check as *mut Check) as LPARAM);
    check.found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_hide_waits_for_menu_drag_preview_and_external_drop() {
        let mut state = Visibility::new(DockMode::Auto, false);
        let start = Instant::now();
        let mut step = |time, edge, drag, keep| {
            state.step(start + Duration::from_millis(time), None, edge, drag, keep);
            state.layer()
        };
        assert_eq!(step(0, false, false, false), Layer::Desktop);
        assert_eq!(step(449, false, false, false), Layer::Desktop);
        assert_eq!(step(450, false, false, false), Layer::Suppressed);
        assert_eq!(step(500, true, true, false), Layer::Suppressed);
        assert_eq!(step(800, true, true, false), Layer::Raised);
        assert_eq!(step(900, false, false, false), Layer::Raised);
        assert_eq!(step(1400, false, false, true), Layer::Raised);
        assert_eq!(step(2000, false, false, false), Layer::Raised);
        assert_eq!(step(2450, false, false, false), Layer::Suppressed);
        assert_eq!(step(2500, true, false, false), Layer::Raised);
    }

    #[test]
    fn reloading_unrelated_preferences_preserves_auto_hide_and_edge_summon() {
        let mut state = Visibility::new(DockMode::Auto, false);
        let start = Instant::now();
        state.step(start, None, false, false, false);
        state.step(start + HIDE_DELAY, None, false, false, false);
        assert_eq!(state.layer(), Layer::Suppressed);
        state.set_policy(DockMode::Auto, false);
        assert_eq!(state.layer(), Layer::Suppressed);
        state.step(start + HIDE_DELAY, None, true, false, false);
        state.set_policy(DockMode::Auto, false);
        assert_eq!(state.layer(), Layer::Raised);
        state.set_policy(DockMode::Desktop, false);
        assert_eq!(state.layer(), Layer::Desktop);
    }

    #[test]
    fn manual_and_fullscreen_override_every_mode_and_topmost() {
        for mode in [DockMode::Desktop, DockMode::Smart, DockMode::Auto] {
            for topmost in [true, false] {
                let mut state = Visibility::new(mode, topmost);
                state.set_fullscreen(true);
                state.step(Instant::now(), Some(false), true, false, true);
                assert_eq!(state.layer(), Layer::Suppressed);
                state.set_enabled(false);
                state.set_fullscreen(false);
                state.step(Instant::now(), Some(false), true, false, true);
                assert_eq!(state.layer(), Layer::Disabled);
                state.set_enabled(true);
                assert_eq!(state.layer(), Layer::Raised);
                state.set_fullscreen(true);
                state.set_fullscreen(false);
                let expected = if topmost {
                    Layer::Raised
                } else if mode == DockMode::Auto {
                    Layer::Suppressed
                } else {
                    Layer::Desktop
                };
                assert_eq!(state.layer(), expected);
            }
        }
    }

    #[test]
    fn private_desktop_window_overlap_and_minimize_restore_dock() {
        crate::window::preview_qa::isolated_desktop(|| unsafe {
            let target = crate::window::preview_qa::test_windows(1)[0];
            let bar = RECT {
                left: 75,
                right: 420,
                top: 100,
                bottom: 154,
            };
            let mut state = Visibility::new(DockMode::Smart, false);
            let start = Instant::now();
            let mut step = |time| {
                let now = start + Duration::from_millis(time);
                state.step(
                    now,
                    state.needs_scan(now).then(|| obstructed(bar)),
                    false,
                    false,
                    false,
                );
                state.layer()
            };
            assert!(obstructed(bar));
            let host = crate::window::session_qa::shell_window("Progman", 0);
            SetWindowPos(host, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let desktop = Desktop::detect(host, host);
            assert!(desktop.is_some());
            assert!(!obstructed_above(bar, desktop));
            assert_eq!(super::super::find_application_ceiling(0, desktop), 0);
            SetWindowPos(target, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            assert!(obstructed_above(bar, desktop));
            assert_eq!(super::super::find_application_ceiling(0, desktop), target);
            DestroyWindow(host);
            assert_eq!(step(0), Layer::Desktop);
            assert_eq!(step(460), Layer::Suppressed);
            ShowWindow(target, SW_SHOWMINNOACTIVE);
            assert_eq!(step(860), Layer::Desktop);
            ShowWindow(target, SW_RESTORE);
            assert_eq!(step(1260), Layer::Desktop);
            assert_eq!(step(1800), Layer::Suppressed);
            SetWindowPos(
                target,
                0,
                520,
                300,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            assert_eq!(step(2200), Layer::Desktop);
            DestroyWindow(target);
        });
    }
}
