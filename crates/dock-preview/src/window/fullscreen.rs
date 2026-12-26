//! Foreground full-screen detection and edge-Dock wakeups.
//!
//! Create `Watch` only while the Dock is edge-attached, on its message-loop thread;
//! drop it when leaving edge mode. WinEvent callbacks are out-of-context and only
//! post `RECHECK` to this process's registered Dock windows.
use std::{
    mem::zeroed,
    sync::{Mutex, OnceLock},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW, GWL_STYLE,
        WM_APP, WS_CAPTION, WS_CHILD, WS_THICKFRAME,
    },
};

pub(super) const RECHECK: u32 = WM_APP + 350;

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_DESKTOPSWITCH: u32 = 0x0020;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_STATECHANGE: u32 = 0x800a;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800b;
const OBJID_WINDOW: i32 = 0;
const CHILDID_SELF: i32 = 0;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const GWL_STYLE_INDEX: i32 = GWL_STYLE;

// Keep this FFI local: enabling windows-sys' Accessibility feature is unnecessary
// for the WinEventHook entry points used here.
type WinEventHook = isize;
type WinEventProc = Option<unsafe extern "system" fn(WinEventHook, u32, HWND, i32, i32, u32, u32)>;
#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: isize,
        callback: WinEventProc,
        process_id: u32,
        thread_id: u32,
        flags: u32,
    ) -> WinEventHook;
    fn UnhookWinEvent(hook: WinEventHook) -> i32;
}

fn watched_docks() -> &'static Mutex<Vec<isize>> {
    static DOCKS: OnceLock<Mutex<Vec<isize>>> = OnceLock::new();
    DOCKS.get_or_init(|| Mutex::new(Vec::new()))
}

fn lock_docks() -> std::sync::MutexGuard<'static, Vec<isize>> {
    watched_docks()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A set of system-wide, out-of-context event hooks active only during edge mode.
pub(super) struct Watch {
    dock: HWND,
    hooks: Vec<WinEventHook>,
}

impl Watch {
    pub(super) fn new(dock: HWND) -> Result<Self, String> {
        if dock == 0 || unsafe { IsWindow(dock) } == 0 {
            return Err("创建全屏监听失败：Dock 窗口句柄无效".into());
        }
        {
            let mut docks = lock_docks();
            if docks.contains(&dock) {
                return Err("创建全屏监听失败：该 Dock 已在监听".into());
            }
            docks.push(dock);
        }

        let mut hooks = Vec::with_capacity(6);
        for event in [
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_DESKTOPSWITCH,
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_HIDE,
            EVENT_OBJECT_STATECHANGE,
        ] {
            let hook = unsafe {
                SetWinEventHook(
                    event,
                    event,
                    0,
                    Some(on_win_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if hook == 0 {
                let error = std::io::Error::last_os_error();
                for installed in hooks.drain(..) {
                    unsafe {
                        UnhookWinEvent(installed);
                    }
                }
                lock_docks().retain(|&registered| registered != dock);
                return Err(format!("安装全屏窗口事件监听 {event:#06x} 失败：{error}"));
            }
            hooks.push(hook);
        }
        Ok(Self { dock, hooks })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Remove the receiver first; an already queued callback then has no target.
        lock_docks().retain(|&registered| registered != self.dock);
        for hook in self.hooks.drain(..) {
            unsafe {
                UnhookWinEvent(hook);
            }
        }
    }
}

unsafe extern "system" fn on_win_event(
    _hook: WinEventHook,
    event: u32,
    hwnd: HWND,
    object_id: i32,
    child_id: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    let repair_taskbar = event == EVENT_OBJECT_SHOW
        && hwnd != 0
        && object_id == OBJID_WINDOW
        && child_id == CHILDID_SELF
        && harbor_studio::desktop_tools::taskbar_needs_repair(hwnd);
    if !repair_taskbar && event != EVENT_SYSTEM_FOREGROUND && event != EVENT_SYSTEM_DESKTOPSWITCH {
        if hwnd == 0
            || object_id != OBJID_WINDOW
            || child_id != CHILDID_SELF
            || hwnd != GetForegroundWindow()
        {
            return;
        }
    }

    // The hook callback runs on the installing thread. Posting, rather than
    // inspecting or changing any other window here, keeps the callback bounded.
    let docks = lock_docks().clone();
    for dock in docks {
        unsafe {
            PostMessageW(dock, RECHECK, usize::from(repair_taskbar), isize::from(event == EVENT_SYSTEM_FOREGROUND));
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct WindowFacts {
    visible: bool,
    minimized: bool,
    same_process_as_dock: bool,
    shell_surface: bool,
    borderless: bool,
}

fn covers_monitor(window: RECT, monitor: RECT) -> bool {
    window.right > window.left
        && window.bottom > window.top
        && monitor.right > monitor.left
        && monitor.bottom > monitor.top
        && window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

fn is_fullscreen_candidate(facts: WindowFacts, window: RECT, monitor: RECT) -> bool {
    facts.visible
        && !facts.minimized
        && !facts.same_process_as_dock
        && !facts.shell_surface
        && facts.borderless
        && covers_monitor(window, monitor)
}

unsafe fn shell_surface(hwnd: HWND) -> bool {
    let mut name = [0u16; 96];
    let length = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
    if length <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&name[..length as usize]);
    [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
    ]
    .iter()
    .any(|known| name.eq_ignore_ascii_case(known))
}

/// Returns true only when the real foreground window is a visible, borderless
/// window covering the Dock monitor's physical `rcMonitor` bounds.
pub(super) fn covering(dock: HWND) -> bool {
    if dock == 0 || unsafe { IsWindow(dock) } == 0 {
        return false;
    }
    foreground_covers(Some(dock))
}

pub(super) fn foreground_fullscreen() -> bool {
    foreground_covers(None)
}

fn foreground_covers(reference: Option<HWND>) -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground == 0 || Some(foreground) == reference || IsWindow(foreground) == 0 {
            return false;
        }

        let mut monitor_info: MONITORINFO = zeroed();
        monitor_info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let monitor = MonitorFromWindow(reference.unwrap_or(foreground), MONITOR_DEFAULTTONEAREST);
        if monitor == 0 || GetMonitorInfoW(monitor, &mut monitor_info) == 0 {
            return false;
        }

        let mut bounds: RECT = zeroed();
        if GetWindowRect(foreground, &mut bounds) == 0 {
            return false;
        }
        let style = GetWindowLongW(foreground, GWL_STYLE_INDEX) as u32;
        let mut process_id = 0;
        GetWindowThreadProcessId(foreground, &mut process_id);
        let facts = WindowFacts {
            visible: IsWindowVisible(foreground) != 0,
            minimized: IsIconic(foreground) != 0,
            same_process_as_dock: process_id == std::process::id(),
            shell_surface: shell_surface(foreground),
            borderless: style & (WS_CAPTION | WS_THICKFRAME | WS_CHILD) == 0,
        };
        is_fullscreen_candidate(facts, bounds, monitor_info.rcMonitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn fullscreen_facts() -> WindowFacts {
        WindowFacts {
            visible: true,
            minimized: false,
            same_process_as_dock: false,
            shell_surface: false,
            borderless: true,
        }
    }

    #[test]
    fn accepts_a_borderless_window_covering_a_negative_origin_monitor() {
        let screen = rect(-1920, -120, 0, 960);
        assert!(is_fullscreen_candidate(
            fullscreen_facts(),
            rect(-1920, -120, 0, 960),
            screen
        ));
        assert!(is_fullscreen_candidate(
            fullscreen_facts(),
            rect(-2000, -200, 20, 1000),
            screen
        ));
    }

    #[test]
    fn rejects_a_window_on_another_monitor_or_with_even_a_one_pixel_gap() {
        let screen = rect(0, 0, 1920, 1080);
        let facts = fullscreen_facts();
        assert!(!is_fullscreen_candidate(
            facts,
            rect(-1920, 0, 0, 1080),
            screen
        ));
        assert!(!is_fullscreen_candidate(
            facts,
            rect(0, 0, 1919, 1080),
            screen
        ));
        assert!(!is_fullscreen_candidate(
            facts,
            rect(0, 1, 1920, 1080),
            screen
        ));
    }

    #[test]
    fn maximized_work_area_window_does_not_count_as_fullscreen() {
        let screen = rect(0, 0, 1920, 1080);
        let taskbar_work_area = rect(0, 0, 1920, 1040);
        assert!(!is_fullscreen_candidate(
            fullscreen_facts(),
            taskbar_work_area,
            screen
        ));
        let mut decorated = fullscreen_facts();
        decorated.borderless = false;
        assert!(!is_fullscreen_candidate(decorated, screen, screen));
    }

    #[test]
    fn hidden_minimized_shell_and_own_process_windows_are_ignored() {
        let screen = rect(0, 0, 1920, 1080);
        let bounds = screen;
        for facts in [
            WindowFacts {
                visible: false,
                ..fullscreen_facts()
            },
            WindowFacts {
                minimized: true,
                ..fullscreen_facts()
            },
            WindowFacts {
                same_process_as_dock: true,
                ..fullscreen_facts()
            },
            WindowFacts {
                shell_surface: true,
                ..fullscreen_facts()
            },
            WindowFacts {
                borderless: false,
                ..fullscreen_facts()
            },
        ] {
            assert!(!is_fullscreen_candidate(facts, bounds, screen));
        }
    }

    #[test]
    fn malformed_or_empty_rectangles_never_cover_a_monitor() {
        let screen = rect(0, 0, 1920, 1080);
        let facts = fullscreen_facts();
        assert!(!is_fullscreen_candidate(facts, rect(0, 0, 0, 1080), screen));
        assert!(!is_fullscreen_candidate(
            facts,
            rect(0, 0, 1920, 1080),
            rect(0, 0, 0, 1080)
        ));
        assert!(!is_fullscreen_candidate(facts, rect(4, 0, 3, 1080), screen));
    }

    #[test]
    fn native_win_event_hooks_install_and_uninstall_without_changing_foreground() {
        let dock = unsafe { GetDesktopWindow() };
        assert_ne!(dock, 0);
        assert!(Watch::new(0).is_err());
        let foreground_before = unsafe { GetForegroundWindow() };
        let watch = Watch::new(dock).expect("install real out-of-context WinEvent hooks");
        assert_eq!(watch.hooks.len(), 6);
        assert!(watch.hooks.iter().all(|&hook| hook != 0));
        assert!(lock_docks().contains(&dock));
        assert!(Watch::new(dock).is_err());
        drop(watch);
        assert!(!lock_docks().contains(&dock));
        drop(Watch::new(dock).expect("reinstall hooks after clean unhook"));
        assert_eq!(unsafe { GetForegroundWindow() }, foreground_before);
    }
}
