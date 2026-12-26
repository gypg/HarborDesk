use super::*;
use harbor_app_preferences::shell_state::{CornerAction, HotCorners};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Spot {
    monitor: HMONITOR,
    index: usize,
}

fn corner(point: POINT, screen: RECT) -> Option<usize> {
    const BAND: i32 = 5;
    if !(screen.left..screen.right).contains(&point.x)
        || !(screen.top..screen.bottom).contains(&point.y)
    {
        return None;
    }
    let right = point.x >= screen.right - BAND;
    let bottom = point.y >= screen.bottom - BAND;
    if (!right && point.x >= screen.left + BAND) || (!bottom && point.y >= screen.top + BAND) {
        return None;
    }
    Some(usize::from(right) + 2 * usize::from(bottom))
}

#[derive(Clone, Copy)]
enum Phase {
    Ready,
    Waiting(Spot, Instant),
    WaitForExit,
}

pub(super) struct State {
    config: HotCorners,
    phase: Phase,
}

impl State {
    pub(super) fn new(config: HotCorners) -> Self {
        Self {
            config,
            phase: Phase::WaitForExit,
        }
    }

    pub(super) fn configure(&mut self, config: HotCorners) {
        if self.config != config {
            *self = Self::new(config);
        }
    }

    fn step(&mut self, now: Instant, spot: Option<Spot>, blocked: bool) -> Option<i32> {
        let Some(spot) = spot else {
            self.phase = Phase::Ready;
            return None;
        };
        if blocked {
            self.phase = Phase::WaitForExit;
        }
        let action = match self.config.actions[spot.index] {
            CornerAction::Off => {
                self.phase = Phase::Ready;
                return None;
            }
            CornerAction::Spotlight => hotkeys::HK_SPOTLIGHT,
            CornerAction::WindowOverview => hotkeys::HK_WINDOW_OVERVIEW,
            CornerAction::Launcher => hotkeys::HK_LAUNCHER,
            CornerAction::QuickCenter => hotkeys::HK_QUICK_CENTER,
        };
        match self.phase {
            Phase::WaitForExit => None,
            Phase::Waiting(previous, since) if previous == spot => {
                if now.duration_since(since) < Duration::from_millis(self.config.dwell_ms.into()) {
                    return None;
                }
                self.phase = Phase::WaitForExit;
                Some(action)
            }
            _ => {
                self.phase = Phase::Waiting(spot, now);
                None
            }
        }
    }
}

pub(super) unsafe fn poll(dock: HWND) {
    if harbor_app_preferences::trial::active() {
        return;
    }
    let Some(busy) = with(|ui| {
        if ui.action_log.is_some() || ui.corners.config.actions == [CornerAction::Off; 4] {
            return None;
        }
        Some(
            ui.display.suspended
                || ui.policy.game_mode
                || ui.pressed.is_some()
                || ui.running_drag.is_some(),
        )
    })
    .flatten() else {
        return;
    };
    let mut point: POINT = zeroed();
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetCursorPos(&mut point) == 0 {
        with(|ui| ui.corners.phase = Phase::WaitForExit);
        return;
    }
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONULL);
    if monitor == 0 || GetMonitorInfoW(monitor, &mut info) == 0 {
        with(|ui| ui.corners.phase = Phase::WaitForExit);
        return;
    }
    let spot = corner(point, info.rcMonitor).map(|index| Spot { monitor, index });
    let blocked = spot.is_some()
        && (busy
            || modern_menu::is_open()
            || window_preview::is_open()
            || IsWindowEnabled(dock) == 0
            || GetCapture() != 0
            || [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
                .iter()
                .any(|&key| GetAsyncKeyState(key as i32) < 0)
            || fullscreen::foreground_fullscreen());
    if let Some(action) = with(|ui| ui.corners.step(Instant::now(), spot, blocked)).flatten() {
        hotkeys::handle(dock, action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_use_physical_screen_bounds_and_dispatch_once_per_entry() {
        let screen = RECT {
            left: -1920,
            top: -120,
            right: 0,
            bottom: 960,
        };
        let mut state = State::new(HotCorners {
            actions: [
                CornerAction::Spotlight,
                CornerAction::WindowOverview,
                CornerAction::Launcher,
                CornerAction::QuickCenter,
            ],
            dwell_ms: 550,
        });
        let start = Instant::now();
        for (horizontal, vertical, action) in [
            (-1920, -120, hotkeys::HK_SPOTLIGHT),
            (-1, -120, hotkeys::HK_WINDOW_OVERVIEW),
            (-1917, 958, hotkeys::HK_LAUNCHER),
            (-4, 957, hotkeys::HK_QUICK_CENTER),
        ] {
            let spot = corner(
                POINT {
                    x: horizontal,
                    y: vertical,
                },
                screen,
            )
            .map(|index| Spot { monitor: 1, index });
            state.step(start, None, false);
            assert_eq!(state.step(start, spot, false), None);
            assert_eq!(
                state.step(start + Duration::from_millis(549), spot, false),
                None
            );
            assert_eq!(
                state.step(start + Duration::from_millis(550), spot, false),
                Some(action)
            );
            assert_eq!(
                state.step(start + Duration::from_secs(4), spot, false),
                None
            );
        }
        for (horizontal, vertical) in [(-1921, -120), (-6, 959), (-1, 960), (0, 959), (-1, 950)] {
            assert!(corner(
                POINT {
                    x: horizontal,
                    y: vertical
                },
                screen
            )
            .is_none());
        }
    }

    #[test]
    fn fullscreen_drag_and_reconfiguration_require_exit_before_another_dwell() {
        let mut config = HotCorners::default();
        config.actions[0] = CornerAction::Spotlight;
        let mut state = State::new(config);
        let start = Instant::now();
        let spot = Some(Spot {
            monitor: 2,
            index: 0,
        });
        let mut step = |millis, position, blocked| {
            state.step(start + Duration::from_millis(millis), position, blocked)
        };
        assert_eq!(step(0, spot, false), None);
        step(25, None, false);
        step(30, spot, false);
        assert_eq!(step(590, spot, true), None);
        assert_eq!(step(2000, spot, false), None);
        step(2100, None, false);
        step(2200, spot, false);
        assert_eq!(
            step(
                2700,
                Some(Spot {
                    monitor: 3,
                    index: 0
                }),
                false
            ),
            None
        );
        assert_eq!(step(2800, spot, false), None);
        assert_eq!(step(3350, spot, false), Some(hotkeys::HK_SPOTLIGHT));
        config.dwell_ms = 300;
        state.configure(config);
        assert_eq!(
            state.step(start + Duration::from_secs(6), spot, false),
            None
        );
        state.step(start, None, false);
        state.step(start, spot, false);
        assert_eq!(
            state.step(start + Duration::from_millis(300), spot, false),
            Some(hotkeys::HK_SPOTLIGHT)
        );
    }
}
