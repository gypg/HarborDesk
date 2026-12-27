use super::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

pub(super) const TIMER: usize = 8242;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Display {
    handle: HMONITOR,
    device: [u16; 32],
    bounds: WinRect,
    work: WinRect,
    dpi: u32,
}

impl Display {
    unsafe fn read(handle: HMONITOR) -> Option<Self> {
        let mut info: MONITORINFOEXW = zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if handle == 0 || GetMonitorInfoW(handle, &mut info.monitorInfo) == 0 {
            return None;
        }
        let (mut dpi, mut vertical) = (96, 96);
        if GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) != 0 || dpi == 0 {
            return None;
        }
        Some(Self {
            handle,
            dpi,
            device: info.szDevice,
            bounds: rect(info.monitorInfo.rcMonitor),
            work: rect(info.monitorInfo.rcWork),
        })
    }

    fn placement(self, normal: WinRect, from_dpi: u32, point: POINT) -> Option<WinRect> {
        let scale = |span: i32| {
            (f64::from(span) * f64::from(self.dpi) / f64::from(from_dpi)).round() as i32
        };
        let work = self.work;
        let width = scale(normal.right.checked_sub(normal.left)?).min(work.right - work.left);
        let height = scale(normal.bottom.checked_sub(normal.top)?).min(work.bottom - work.top);
        if width < 1 || height < 1 {
            return None;
        }
        let left = (point.x - width / 2).clamp(work.left, work.right - width);
        let top = (point.y - height / 2).clamp(work.top, work.bottom - height);
        Some(WinRect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        })
    }

    fn workspace(self, screen: WinRect, tool: bool) -> RECT {
        let horizontal = if tool {
            0
        } else {
            self.work.left - self.bounds.left
        };
        let vertical = if tool {
            0
        } else {
            self.work.top - self.bounds.top
        };
        RECT {
            left: screen.left - horizontal,
            top: screen.top - vertical,
            right: screen.right - horizontal,
            bottom: screen.bottom - vertical,
        }
    }
}

struct Ghost(HWND);

impl Ghost {
    unsafe fn show(&mut self, area: WinRect, classic: bool) -> bool {
        if self.0 == 0 {
            let class = wide(if classic {
                "HarborDock.Move.Classic"
            } else {
                "HarborDock.Move.Fusion"
            });
            let module = GetModuleHandleW(null());
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: module,
                lpszClassName: class.as_ptr(),
                hbrBackground: GetSysColorBrush(if classic {
                    COLOR_ACTIVECAPTION
                } else {
                    COLOR_HIGHLIGHT
                }),
                ..zeroed()
            });
            self.0 = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED,
                class.as_ptr(),
                null(),
                WS_POPUP | WS_BORDER,
                0,
                0,
                1,
                1,
                0,
                0,
                module,
                null(),
            );
            if self.0 == 0 || SetLayeredWindowAttributes(self.0, 0, 82, LWA_ALPHA) == 0 {
                self.close();
                return false;
            }
        }
        SetWindowPos(
            self.0,
            HWND_TOPMOST,
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) != 0
    }

    fn close(&mut self) {
        if self.0 != 0 {
            unsafe {
                DestroyWindow(std::mem::take(&mut self.0));
            }
        }
    }
}

impl Drop for Ghost {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Origin {
    display: Display,
    normal: WinRect,
    state: u32,
    restore_max: bool,
    tool: bool,
    thread: u32,
}

impl Origin {
    unsafe fn read(target: WindowTarget) -> Option<Self> {
        let handle = target.hwnd;
        if !target.is_current() || IsHungAppWindow(handle) != 0 || IsWindowEnabled(handle) == 0 {
            return None;
        }
        let display = Display::read(MonitorFromWindow(handle, MONITOR_DEFAULTTONULL))?;
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..zeroed()
        };
        if GetWindowPlacement(handle, &mut placement) == 0 {
            return None;
        }
        Some(Self {
            display,
            normal: rect(placement.rcNormalPosition),
            state: placement.showCmd,
            restore_max: placement.flags & WPF_RESTORETOMAXIMIZED != 0,
            tool: GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0,
            thread: GetWindowThreadProcessId(handle, std::ptr::null_mut()),
        })
    }

    unsafe fn apply(self, target: WindowTarget, destination: Display, screen: WinRect) -> bool {
        if Display::read(destination.handle) != Some(destination)
            || Self::read(target) != Some(self)
        {
            return false;
        }
        let command = match self.state as i32 {
            SW_SHOWMINIMIZED if self.restore_max => SW_SHOWMINIMIZED,
            SW_SHOWMINIMIZED => SW_SHOWMINNOACTIVE,
            SW_SHOWMAXIMIZED => SW_SHOWMAXIMIZED,
            SW_SHOWNORMAL => SW_SHOWNOACTIVATE,
            _ => return false,
        };
        let placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            flags: WPF_ASYNCWINDOWPLACEMENT
                | if self.restore_max {
                    WPF_RESTORETOMAXIMIZED
                } else {
                    0
                },
            showCmd: command as u32,
            ptMinPosition: POINT { x: -1, y: -1 },
            ptMaxPosition: POINT { x: -1, y: -1 },
            rcNormalPosition: destination.workspace(screen, self.tool),
        };
        SetWindowPlacement(target.hwnd, &placement) != 0
    }
}

struct Drag {
    target: WindowTarget,
    start: POINT,
    source: Option<Origin>,
    classic: bool,
    moved: bool,
    preview: Ghost,
    proposal: Option<(Display, WinRect)>,
}

thread_local! { static ACTIVE: RefCell<Option<Drag>> = const { RefCell::new(None) }; }

unsafe fn cursor(hwnd: HWND, position: LPARAM) -> POINT {
    let mut point = POINT {
        x: position as i16 as i32,
        y: (position >> 16) as i16 as i32,
    };
    ClientToScreen(hwnd, &mut point);
    point
}

pub(super) unsafe fn arm(hwnd: HWND, target: WindowTarget, position: LPARAM) {
    let classic = STATE.with(|cell| {
        cell.borrow()
            .gallery
            .as_ref()
            .is_some_and(|gallery| gallery.layout.anchor.macos)
    });
    let drag = Drag {
        target,
        start: cursor(hwnd, position),
        source: Origin::read(target),
        classic,
        moved: false,
        preview: Ghost(0),
        proposal: None,
    };
    ACTIVE.set(Some(drag));
}

pub(super) unsafe fn update(hwnd: HWND, position: LPARAM) -> bool {
    if GetCapture() != hwnd {
        return false;
    }
    ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        let Some(drag) = active.as_mut() else {
            return false;
        };
        let point = cursor(hwnd, position);
        if !drag.moved {
            if point.x.abs_diff(drag.start.x) < GetSystemMetrics(SM_CXDRAG).max(1) as u32
                && point.y.abs_diff(drag.start.y) < GetSystemMetrics(SM_CYDRAG).max(1) as u32
            {
                return false;
            }
            drag.moved = true;
            SetTimer(hwnd, TIMER, 32, None);
        }
        let mut host = zeroed();
        drag.proposal = drag.source.and_then(|source| {
            if GetWindowRect(hwnd, &mut host) == 0 || layout::contains(rect(host), point.x, point.y)
            {
                return None;
            }
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONULL);
            if monitor == source.display.handle {
                return None;
            }
            let destination = Display::read(monitor)?;
            let normal = destination.placement(source.normal, source.display.dpi, point)?;
            let area = if source.state == SW_SHOWMAXIMIZED as u32 {
                destination.work
            } else {
                normal
            };
            drag.preview
                .show(area, drag.classic)
                .then_some((destination, normal))
        });
        if drag.proposal.is_none() {
            drag.preview.close();
        }
        true
    })
}

pub(super) unsafe fn reset(hwnd: HWND) -> bool {
    let drag = ACTIVE.take();
    if drag.is_some() {
        KillTimer(hwnd, TIMER);
    }
    drag.is_some()
}

pub(super) unsafe fn cancel(hwnd: HWND) -> bool {
    let active = reset(hwnd);
    if active && GetCapture() == hwnd {
        ReleaseCapture();
    }
    active
}

pub(super) unsafe fn poll(hwnd: HWND) {
    let lost = ACTIVE.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_none_or(|drag| !drag.target.is_current())
    });
    if lost || GetCapture() != hwnd || GetAsyncKeyState(VK_ESCAPE as i32) < 0 {
        cancel(hwnd);
    }
}

pub(super) unsafe fn finish(hwnd: HWND, position: LPARAM) -> bool {
    let Some(mut drag) = ACTIVE.take() else {
        return false;
    };
    if !drag.moved {
        return false;
    }
    KillTimer(hwnd, TIMER);
    let captured = GetCapture() == hwnd;
    if captured {
        ReleaseCapture();
    }
    drag.preview.close();
    if !captured || GetAsyncKeyState(VK_ESCAPE as i32) < 0 {
        return true;
    }
    if let (Some(source), Some((display, normal))) = (drag.source, drag.proposal) {
        let point = cursor(hwnd, position);
        let mut host = zeroed();
        if GetWindowRect(hwnd, &mut host) != 0
            && !layout::contains(rect(host), point.x, point.y)
            && MonitorFromPoint(point, MONITOR_DEFAULTTONULL) == display.handle
            && source.apply(drag.target, display, normal)
        {
            hide();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::preview_qa::{isolated_desktop, test_windows};

    #[test]
    fn drop_uses_negative_work_area_and_scales_the_restore_rect_once() {
        let display = Display {
            handle: 22,
            dpi: 144,
            device: [0; 32],
            bounds: WinRect {
                left: -1920,
                top: -180,
                right: 0,
                bottom: 900,
            },
            work: WinRect {
                left: -1860,
                top: -130,
                right: 0,
                bottom: 900,
            },
        };
        let source = WinRect {
            left: 200,
            top: 70,
            right: 1000,
            bottom: 670,
        };
        let normal = display
            .placement(source, 96, POINT { x: -1910, y: -160 })
            .unwrap();
        assert_eq!(
            normal,
            WinRect {
                left: -1860,
                top: -130,
                right: -660,
                bottom: 770
            }
        );
        assert_eq!(rect(display.workspace(normal, true)), normal);
        assert_eq!(
            rect(display.workspace(normal, false)),
            WinRect {
                left: -1920,
                top: -180,
                right: -720,
                bottom: 720
            }
        );
        assert_eq!(
            display.placement(source, 48, POINT { x: -10, y: 500 }),
            Some(display.work)
        );
        assert!(display
            .placement(WinRect::default(), 96, POINT { x: -10, y: 200 })
            .is_none());
    }

    #[test]
    fn native_placement_preserves_show_state_and_rejects_changed_display_and_window() {
        isolated_desktop(|| unsafe {
            let handles = test_windows(2);
            let handle = handles[0];
            let target = WindowTarget::capture(handle).unwrap();
            for state in [SW_SHOWNORMAL, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE] {
                ShowWindow(handle, SW_RESTORE);
                ShowWindow(handle, state);
                let source = Origin::read(target).unwrap();
                let display = source.display;
                let normal = display
                    .placement(
                        source.normal,
                        display.dpi,
                        POINT {
                            x: display.work.right - 30,
                            y: display.work.bottom - 30,
                        },
                    )
                    .unwrap();
                let mut changed = display;
                changed.dpi += 24;
                assert!(!source.apply(target, changed, normal));
                assert!(!source.apply(
                    WindowTarget {
                        pid: target.pid + 1,
                        ..target
                    },
                    display,
                    normal
                ));
                assert!(source.apply(target, display, normal));
                let after = Origin::read(target).unwrap();
                assert_eq!(after.state, source.state);
                assert_eq!(after.normal, rect(display.workspace(normal, false)));
                let mut ghost = Ghost(0);
                assert!(ghost.show(normal, state == SW_SHOWNORMAL));
                let preview = ghost.0;
                assert_ne!(IsWindow(preview), 0);
                drop(ghost);
                assert_eq!(IsWindow(preview), 0);
            }
            let source = Origin::read(target).unwrap();
            ShowWindow(handle, SW_RESTORE);
            assert!(!source.apply(target, source.display, source.normal));
            DestroyWindow(handle);
            assert!(!source.apply(target, source.display, source.normal));
            assert_ne!(IsWindow(handles[1]), 0);
            DestroyWindow(handles[1]);
        });
    }
}
