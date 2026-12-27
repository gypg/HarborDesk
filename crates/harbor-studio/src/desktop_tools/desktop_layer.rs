use std::{mem::size_of, ptr::null};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{BOOL, HWND, LPARAM},
        Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_EXCLUDED_FROM_PEEK},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::*,
    },
};

const PLACE: u32 = SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER | SWP_NOACTIVATE;

unsafe fn owner(window: HWND) -> u32 {
    let mut process = 0;
    GetWindowThreadProcessId(window, &mut process);
    process
}

unsafe fn local(window: HWND) -> bool {
    window != 0 && GetWindowThreadProcessId(window, std::ptr::null_mut()) == GetCurrentThreadId()
}

unsafe fn topmost(window: HWND) -> bool {
    GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
}

unsafe fn desktop_class(window: HWND) -> bool {
    let mut name = [0u16; 16];
    let length = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32);
    let class = &name[..length as usize];
    class.iter().copied().eq("Progman".encode_utf16())
        || class.iter().copied().eq("WorkerW".encode_utf16())
}

pub fn exclude_from_peek(window: HWND, exclude: bool) {
    unsafe {
        if local(window) {
            let value = i32::from(exclude);
            DwmSetWindowAttribute(
                window,
                DWMWA_EXCLUDED_FROM_PEEK as u32,
                (&value as *const i32).cast(),
                size_of::<i32>() as u32,
            );
        }
    }
}

#[derive(Clone, Copy)]
pub struct Desktop(HWND);

impl Desktop {
    pub fn foreground() -> Option<Self> {
        unsafe { Self::detect(GetShellWindow(), GetForegroundWindow()) }
    }

    pub fn for_surface(surface: HWND) -> Option<Self> {
        unsafe { Self::detect_for(GetShellWindow(), GetForegroundWindow(), surface) }
    }

    pub fn boundary() -> Option<Self> {
        unsafe { Self::find(GetShellWindow(), 0, None) }
    }

    pub fn detect(shell: HWND, foreground: HWND) -> Option<Self> {
        Self::detect_for(shell, foreground, 0)
    }

    pub fn detect_for(shell: HWND, foreground: HWND, surface: HWND) -> Option<Self> {
        Self::find(shell, foreground, Some(surface))
    }

    fn find(shell: HWND, foreground: HWND, surface: Option<HWND>) -> Option<Self> {
        unsafe {
            if shell == 0 || super::session::paused() {
                return None;
            }
            let process = owner(shell);
            if process == 0 {
                return None;
            }
            let root = if foreground == 0 { 0 } else { GetAncestor(foreground, GA_ROOT) };
            let active = root != 0 && owner(root) == process && desktop_class(root);
            let stop = match surface {
                None => 0,
                Some(_) if active => 0,
                Some(window) if local(window) && IsWindowVisible(window) != 0 => window,
                _ => return None,
            };
            struct Search {
                root: HWND,
                shell: HWND,
                stop: HWND,
                process: u32,
                host: HWND,
            }
            unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
                let search = &mut *(data as *mut Search);
                if window == search.stop {
                    return 0;
                }
                if owner(window) == search.process
                    && IsWindowVisible(window) != 0
                    && IsIconic(window) == 0
                    && desktop_class(window)
                    && (window == search.root
                        || window == search.shell
                        || FindWindowExW(window, 0, w!("SHELLDLL_DefView"), null()) != 0)
                {
                    search.host = window;
                    return 0;
                }
                1
            }
            let mut search = Search {
                root,
                shell,
                stop,
                process,
                host: 0,
            };
            EnumWindows(Some(visit), (&mut search as *mut Search) as LPARAM);
            (search.host != 0).then_some(Self(search.host))
        }
    }

    pub fn is_host(self, window: HWND) -> bool {
        self.0 == window
    }

    unsafe fn covers(self, surface: HWND) -> bool {
        struct Order {
            desktop: HWND,
            surface: HWND,
            covered: bool,
        }
        unsafe extern "system" fn compare(window: HWND, data: LPARAM) -> BOOL {
            let order = &mut *(data as *mut Order);
            if window == order.desktop {
                order.covered = true;
                return 0;
            }
            i32::from(window != order.surface)
        }
        let mut order = Order {
            desktop: self.0,
            surface,
            covered: false,
        };
        EnumWindows(Some(compare), (&mut order as *mut Order) as LPARAM);
        order.covered
    }

    unsafe fn insert(self, surface: HWND, anchor: HWND) {
        let mut sibling = GetWindow(self.0, GW_HWNDPREV);
        for _ in 0..128 {
            if sibling == surface {
                return;
            }
            if sibling == 0 || topmost(sibling) {
                if anchor == 0 {
                    SetWindowPos(surface, HWND_TOP, 0, 0, 0, 0, PLACE);
                }
                return;
            }
            if anchor == 0 || sibling == anchor || IsWindowVisible(sibling) != 0 {
                SetWindowPos(surface, sibling, 0, 0, 0, 0, PLACE);
                return;
            }
            sibling = GetWindow(sibling, GW_HWNDPREV);
        }
    }

    pub fn reconcile(self, surface: HWND, pinned: bool) {
        unsafe {
            if !local(surface) || self.is_host(surface) || IsWindow(self.0) == 0 {
                return;
            }
            let restore = IsIconic(surface) != 0 || IsWindowVisible(surface) == 0;
            if restore {
                ShowWindow(surface, SW_SHOWNOACTIVATE);
            }
            let raised = topmost(surface);
            if pinned {
                if !raised {
                    SetWindowPos(surface, HWND_TOPMOST, 0, 0, 0, 0, PLACE);
                }
                return;
            }
            if raised {
                SetWindowPos(surface, HWND_NOTOPMOST, 0, 0, 0, 0, PLACE);
            } else if !restore && !self.covers(surface) {
                return;
            }
            self.insert(surface, 0);
            if !self.covers(surface) {
                return;
            }
            let anchor = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                null(),
                WS_DISABLED | WS_POPUP,
                0,
                0,
                0,
                0,
                0,
                0,
                GetModuleHandleW(null()),
                null(),
            );
            if anchor != 0 {
                SetWindowPos(anchor, HWND_TOPMOST, 0, 0, 0, 0, PLACE);
                SetWindowPos(anchor, HWND_NOTOPMOST, 0, 0, 0, 0, PLACE);
                if local(anchor)
                    && !topmost(anchor)
                    && IsWindowVisible(anchor) == 0
                    && GetWindow(anchor, GW_OWNER) == 0
                    && !self.covers(anchor)
                {
                    self.insert(surface, anchor);
                }
                DestroyWindow(anchor);
            }
        }
    }
}
