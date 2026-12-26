//! Windows background system-tray aggregation for HarborDock Dock, macOS MenuBar,
//! and Quick Control Center. Lets users access hidden/overflow background tray
//! apps even when the native Windows taskbar is completely hidden.

use serde::Serialize;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayAppItem {
    pub id: usize,
    pub name: String,
    pub exe_name: String,
    pub icon: Option<String>,
    pub source: String,
    pub can_menu: bool,
}

#[derive(Clone)]
struct LiveTrayEntry {
    name: String,
    exe_name: String,
    icon: Option<String>,
    source: String,
    uia_identity: Option<harbor_tray_bridge::Identity>,
    #[cfg(windows)]
    raw_hwnd: isize,
    #[cfg(windows)]
    raw_uid: u32,
    #[cfg(windows)]
    raw_callback: u32,
    #[cfg(windows)]
    raw_pid: u32,
}

static LIVE_TRAY: OnceLock<Mutex<Vec<LiveTrayEntry>>> = OnceLock::new();

fn store() -> &'static Mutex<Vec<LiveTrayEntry>> {
    LIVE_TRAY.get_or_init(|| Mutex::new(Vec::new()))
}

fn is_system_noise_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.chars().count() <= 1 {
        return true;
    }
    lower.contains("harbordock")
        || lower == "通知 V 形"
        || lower == "通知 v 形"
        || lower == "显示隐藏的图标"
        || lower == "show hidden icons"
        || lower == "系统托盘溢出"
        || lower == "系统时钟"
        || lower == "显示桌面"
        || lower == "操作中心"
        || lower == "快速设置"
        || lower.starts_with("托盘输入指示器")
        || lower.starts_with("输入指示器")
        || lower.starts_with("输入")
        || lower.starts_with("系统时钟")
        || lower.starts_with("操作中心")
        || lower.contains("action center")
        || lower.contains("input indicator")
        || lower.contains("system clock")
}

#[cfg(windows)]
pub(crate) use win_tray::process_exe_path;

#[cfg(windows)]
mod win_tray {
    use super::*;
    use std::{
        ffi::{c_void, OsString},
        mem::{size_of, zeroed},
        os::windows::ffi::OsStringExt,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST},
        },
        System::{
            Diagnostics::Debug::ReadProcessMemory,
            Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE},
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_VM_OPERATION, PROCESS_VM_READ,
            },
        },
        UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, EnumWindows, FindWindowExW, FindWindowW, GetCursorPos,
            GetDlgCtrlID, GetForegroundWindow, GetLayeredWindowAttributes, GetWindowLongW,
            GetWindowRect, GetWindowThreadProcessId, HWND_TOPMOST, IsIconic, IsWindow,
            IsWindowVisible, PostMessageW, SendMessageTimeoutW, SetForegroundWindow, SetWindowPos,
            ShowWindow, GWL_EXSTYLE, GWL_STYLE, LWA_ALPHA, SMTO_ABORTIFHUNG, SWP_NOACTIVATE,
            SWP_NOSIZE, SW_HIDE, SW_RESTORE, SW_SHOW, WM_COMMAND, WM_LBUTTONDBLCLK,
            WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WS_CHILD, WS_EX_LAYERED,
            WS_EX_TOOLWINDOW,
        },
    };

    const TB_BUTTONCOUNT: u32 = 0x0418;
    const TB_GETBUTTON: u32 = 0x0417;
    const TBSTATE_HIDDEN: u8 = 0x08;
    const WM_CONTEXTMENU_MSG: u32 = 0x007B;
    const NIN_SELECT: u32 = 0x0400;
    const BM_CLICK: u32 = 0x00F5;

    unsafe fn is_overflow_visible(hwnd: HWND) -> bool {
        if hwnd == 0 || IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        ) == 0
            && cloaked != 0
        {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_LAYERED) != 0 {
            let mut key: u32 = 0;
            let mut alpha: u8 = 255;
            let mut flags: u32 = 0;
            if GetLayeredWindowAttributes(hwnd, &mut key, &mut alpha, &mut flags) != 0
                && (flags & LWA_ALPHA) != 0
                && alpha == 0
            {
                return false;
            }
        }
        let mut rc: RECT = zeroed();
        GetWindowRect(hwnd, &mut rc) != 0 && (rc.right - rc.left) > 8 && (rc.bottom - rc.top) > 8
    }

    unsafe fn find_visible_overflow() -> HWND {
        for cls in ["TopLevelWindowForOverflowXamlIsland", "NotifyIconOverflowWindow"] {
            let w = FindWindowW(wide(cls).as_ptr(), null());
            if is_overflow_visible(w) {
                return w;
            }
        }
        0
    }

    /// Opens (or toggles closed) the native Windows system-tray overflow flyout
    /// (`NotifyIconOverflowWindow` on Win10 / `TopLevelWindowForOverflowXamlIsland` on Win11)
    /// anchored cleanly above the clicked Dock icon or cursor, even while `Shell_TrayWnd` is hidden.
    pub fn open_native_overflow(anchor: Option<[i32; 4]>) -> bool {
        unsafe {
            let existing = find_visible_overflow();
            if existing != 0 {
                let _ = ShowWindow(existing, SW_HIDE);
                return true;
            }

            let tray = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            if tray == 0 {
                return false;
            }

            let mut invoked = false;
            let notify = FindWindowExW(tray, 0, wide("TrayNotifyWnd").as_ptr(), null());
            let chevron = if notify != 0 {
                FindWindowExW(notify, 0, wide("Button").as_ptr(), null())
            } else {
                0
            };

            if chevron != 0 && notify != 0 {
                let ctrl_id = GetDlgCtrlID(chevron) as usize;
                let mut res: usize = 0;
                if ctrl_id != 0
                    && SendMessageTimeoutW(
                        notify,
                        WM_COMMAND,
                        ctrl_id,
                        chevron as LPARAM,
                        SMTO_ABORTIFHUNG,
                        500,
                        &mut res,
                    ) != 0
                {
                    invoked = true;
                }
                let wait_start = std::time::Instant::now();
                while find_visible_overflow() == 0
                    && wait_start.elapsed() < std::time::Duration::from_millis(140)
                {
                    std::thread::sleep(std::time::Duration::from_millis(12));
                }
                if find_visible_overflow() == 0 {
                    let mut click_res: usize = 0;
                    if SendMessageTimeoutW(
                        chevron,
                        BM_CLICK,
                        0,
                        0,
                        SMTO_ABORTIFHUNG,
                        500,
                        &mut click_res,
                    ) != 0
                    {
                        invoked = true;
                    }
                }
            } else {
                invoked = harbor_tray_bridge::invoke_overflow_chevron();
            }

            if !invoked {
                return false;
            }

            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(900);
            let mut overflow = find_visible_overflow();
            while overflow == 0 && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(12));
                overflow = find_visible_overflow();
            }
            if overflow == 0 {
                return false;
            }

            let mut rc: RECT = zeroed();
            if GetWindowRect(overflow, &mut rc) == 0 {
                return false;
            }
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w <= 0 || h <= 0 {
                return false;
            }

            let (anchor_pt, above_y, below_y) = if let Some([al, at, ar, ab]) = anchor {
                (
                    POINT {
                        x: (al + ar) / 2,
                        y: (at + ab) / 2,
                    },
                    at - h - 10,
                    ab + 10,
                )
            } else {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                (pt, pt.y - h - 14, pt.y + 14)
            };

            let mon = MonitorFromPoint(anchor_pt, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            let bounds = if GetMonitorInfoW(mon, &mut mi) != 0 {
                mi.rcMonitor
            } else {
                RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                }
            };

            let desired_x = anchor_pt.x - w / 2;
            let desired_y = if above_y >= bounds.top + 8 {
                above_y
            } else if below_y + h <= bounds.bottom - 8 {
                below_y
            } else {
                bounds.bottom - h - 16
            };
            let x = desired_x.clamp(bounds.left + 6, (bounds.right - w - 6).max(bounds.left));
            let y = desired_y.clamp(bounds.top + 6, (bounds.bottom - h - 6).max(bounds.top));

            let _ = SetWindowPos(
                overflow,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = SetForegroundWindow(overflow);
            is_overflow_visible(overflow)
        }
    }

    fn make_wparam(x: i32, y: i32) -> WPARAM {
        (((y as u16) as usize) << 16) | ((x as u16) as usize)
    }

    fn make_lparam(low: u32, high: u32) -> LPARAM {
        ((((high & 0xFFFF) << 16) | (low & 0xFFFF)) as u32) as isize
    }

    unsafe fn bring_pid_window_to_front(target_pid: u32) -> bool {
        if target_pid == 0 {
            return false;
        }
        struct Search {
            pid: u32,
            best_visible: HWND,
            best_hidden: HWND,
        }
        unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
            let s = &mut *(lp as *mut Search);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != s.pid {
                return 1;
            }
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (style & WS_CHILD) != 0 || (ex & WS_EX_TOOLWINDOW) != 0 {
                return 1;
            }
            let mut rc: RECT = zeroed();
            if GetWindowRect(hwnd, &mut rc) == 0 {
                return 1;
            }
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w < 120 || h < 80 {
                return 1;
            }
            if IsWindowVisible(hwnd) != 0 {
                if s.best_visible == 0 {
                    s.best_visible = hwnd;
                }
            } else if s.best_hidden == 0 {
                s.best_hidden = hwnd;
            }
            1
        }
        let mut search = Search {
            pid: target_pid,
            best_visible: 0,
            best_hidden: 0,
        };
        EnumWindows(Some(cb), (&mut search as *mut Search) as LPARAM);
        let chosen = if search.best_visible != 0 {
            search.best_visible
        } else {
            search.best_hidden
        };
        if chosen != 0 {
            let _ = AllowSetForegroundWindow(target_pid);
            let _ = ShowWindow(chosen, if IsIconic(chosen) != 0 { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(chosen);
            return true;
        }
        false
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TbButton64 {
        i_bitmap: i32,
        id_command: i32,
        fs_state: u8,
        fs_style: u8,
        b_reserved: [u8; 6],
        dw_data: usize,
        i_string: isize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TrayData64 {
        hwnd: u64,
        u_id: u32,
        u_callback_message: u32,
        reserved: [u32; 2],
        h_icon: u64,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    pub(crate) fn process_exe_path(pid: u32) -> Option<PathBuf> {
        if pid == 0 {
            return None;
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h == 0 {
                return None;
            }
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(h);
            if !ok || len == 0 {
                return None;
            }
            buf.truncate(len as usize);
            Some(PathBuf::from(OsString::from_wide(&buf)))
        }
    }

    fn read_toolbar_buttons(toolbar: HWND, source_label: &str) -> Vec<LiveTrayEntry> {
        let mut out = Vec::new();
        if toolbar == 0 {
            return out;
        }
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(toolbar, &mut pid);
            if pid == 0 {
                return out;
            }
            let mut count_res: usize = 0;
            if SendMessageTimeoutW(
                toolbar,
                TB_BUTTONCOUNT,
                0,
                0,
                SMTO_ABORTIFHUNG,
                400,
                &mut count_res,
            ) == 0
            {
                return out;
            }
            let count = count_res.min(128);
            if count == 0 {
                return out;
            }
            let proc_handle = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ, 0, pid);
            if proc_handle == 0 {
                return out;
            }
            let remote_buf = VirtualAllocEx(
                proc_handle,
                null(),
                size_of::<TbButton64>(),
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            if remote_buf.is_null() {
                CloseHandle(proc_handle);
                return out;
            }

            for idx in 0..count {
                let mut ok_res: usize = 0;
                let sent = SendMessageTimeoutW(
                    toolbar,
                    TB_GETBUTTON,
                    idx,
                    remote_buf as LPARAM,
                    SMTO_ABORTIFHUNG,
                    250,
                    &mut ok_res,
                );
                if sent == 0 || ok_res == 0 {
                    continue;
                }
                let mut btn: TbButton64 = zeroed();
                let mut read_bytes: usize = 0;
                if ReadProcessMemory(
                    proc_handle,
                    remote_buf,
                    (&mut btn as *mut TbButton64).cast::<c_void>(),
                    size_of::<TbButton64>(),
                    &mut read_bytes,
                ) == 0
                {
                    continue;
                }
                if (btn.fs_state & TBSTATE_HIDDEN) != 0 || btn.dw_data == 0 {
                    continue;
                }
                let mut tdata: TrayData64 = zeroed();
                if ReadProcessMemory(
                    proc_handle,
                    btn.dw_data as *const c_void,
                    (&mut tdata as *mut TrayData64).cast::<c_void>(),
                    size_of::<TrayData64>(),
                    &mut read_bytes,
                ) == 0
                {
                    continue;
                }
                let owner_hwnd = tdata.hwnd as isize;
                if owner_hwnd == 0 || IsWindow(owner_hwnd) == 0 {
                    continue;
                }
                let mut owner_pid: u32 = 0;
                GetWindowThreadProcessId(owner_hwnd, &mut owner_pid);
                if owner_pid == std::process::id() {
                    continue;
                }
                let mut tip = String::new();
                if btn.i_string > 0 {
                    let mut wide_tip = [0u16; 128];
                    if ReadProcessMemory(
                        proc_handle,
                        btn.i_string as *const c_void,
                        wide_tip.as_mut_ptr().cast::<c_void>(),
                        wide_tip.len() * 2,
                        &mut read_bytes,
                    ) != 0
                    {
                        let nul = wide_tip.iter().position(|&c| c == 0).unwrap_or(wide_tip.len());
                        tip = String::from_utf16_lossy(&wide_tip[..nul]).trim().to_string();
                    }
                }
                let exe_path = process_exe_path(owner_pid);
                let exe_name = exe_path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let display_name = if !tip.is_empty() {
                    tip.lines().next().unwrap_or(&tip).trim().to_string()
                } else if !exe_name.is_empty() {
                    exe_name.clone()
                } else {
                    continue;
                };
                if is_system_noise_name(&display_name) {
                    continue;
                }
                let icon = exe_path
                    .as_deref()
                    .and_then(crate::apps::file_icon_data_url);
                out.push(LiveTrayEntry {
                    name: display_name,
                    exe_name,
                    icon,
                    source: source_label.to_string(),
                    uia_identity: None,
                    raw_hwnd: owner_hwnd,
                    raw_uid: tdata.u_id,
                    raw_callback: tdata.u_callback_message,
                    raw_pid: owner_pid,
                });
            }

            VirtualFreeEx(proc_handle, remote_buf, 0, MEM_RELEASE);
            CloseHandle(proc_handle);
        }
        out
    }

    pub fn enumerate_all() -> Vec<LiveTrayEntry> {
        let mut combined: Vec<LiveTrayEntry> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        // 1. Direct Win32 ToolbarWindow32 read (works even when Windows taskbar & overflow window are hidden!)
        unsafe {
            let overflow = FindWindowW(wide("NotifyIconOverflowWindow").as_ptr(), null());
            if overflow != 0 {
                let tb = FindWindowExW(overflow, 0, wide("ToolbarWindow32").as_ptr(), null());
                for entry in read_toolbar_buttons(tb, "overflow") {
                    let key = format!("{}|{}", entry.raw_hwnd, entry.raw_uid);
                    if seen.insert(key) {
                        combined.push(entry);
                    }
                }
            }
            let shell = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            if shell != 0 {
                let notify = FindWindowExW(shell, 0, wide("TrayNotifyWnd").as_ptr(), null());
                if notify != 0 {
                    let pager = FindWindowExW(notify, 0, wide("SysPager").as_ptr(), null());
                    let tb = if pager != 0 {
                        FindWindowExW(pager, 0, wide("ToolbarWindow32").as_ptr(), null())
                    } else {
                        FindWindowExW(notify, 0, wide("ToolbarWindow32").as_ptr(), null())
                    };
                    for entry in read_toolbar_buttons(tb, "tray") {
                        let key = format!("{}|{}", entry.raw_hwnd, entry.raw_uid);
                        if seen.insert(key) {
                            combined.push(entry);
                        }
                    }
                }
            }
        }

        // 2. Supplement with UIA tray-bridge items (covers Win11 XAML taskbar notification area)
        if let Ok(uia_items) = harbor_tray_bridge::read_items() {
            let existing_names: HashSet<String> = combined
                .iter()
                .map(|e| e.name.to_ascii_lowercase())
                .collect();
            for item in uia_items {
                if is_system_noise_name(&item.name) {
                    continue;
                }
                let low = item.name.to_ascii_lowercase();
                if existing_names.contains(&low) {
                    // Attach UIA identity to matching raw entry for reliable fallback
                    if let Some(slot) = combined
                        .iter_mut()
                        .find(|e| e.name.to_ascii_lowercase() == low && e.uia_identity.is_none())
                    {
                        slot.uia_identity = item.identity;
                    }
                    continue;
                }
                combined.push(LiveTrayEntry {
                    name: item.name,
                    exe_name: String::new(),
                    icon: None,
                    source: "uia".to_string(),
                    uia_identity: item.identity,
                    raw_hwnd: 0,
                    raw_uid: 0,
                    raw_callback: 0,
                    raw_pid: 0,
                });
            }
        }

        let _ = null_mut::<c_void>();
        combined
    }

    pub fn invoke_entry(entry: &LiveTrayEntry, right_click: bool, cursor: Option<(i32, i32)>) -> Result<(), String> {
        if entry.raw_hwnd != 0 && entry.raw_callback != 0 {
            unsafe {
                if IsWindow(entry.raw_hwnd) != 0 {
                    let (cx, cy) = cursor.unwrap_or_else(|| {
                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        (pt.x, pt.y)
                    });
                    let v4_wp = make_wparam(cx, cy);
                    if entry.raw_pid != 0 {
                        let _ = AllowSetForegroundWindow(entry.raw_pid);
                    }
                    let _ = SetForegroundWindow(entry.raw_hwnd);
                    if right_click {
                        let _ = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_RBUTTONDOWN as LPARAM,
                        );
                        let _ = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_RBUTTONUP as LPARAM,
                        );
                        let _ = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            v4_wp,
                            make_lparam(WM_CONTEXTMENU_MSG, entry.raw_uid),
                        );
                        let _ = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            v4_wp,
                            make_lparam(WM_RBUTTONUP, entry.raw_uid),
                        );
                    } else {
                        let _ = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_LBUTTONDOWN as LPARAM,
                        );
                        let _ = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_LBUTTONUP as LPARAM,
                        );
                        let _ = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_LBUTTONDBLCLK as LPARAM,
                        );
                        let _ = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            v4_wp,
                            make_lparam(NIN_SELECT, entry.raw_uid),
                        );
                        std::thread::sleep(std::time::Duration::from_millis(85));
                        let fg = GetForegroundWindow();
                        let mut fg_pid = 0u32;
                        if fg != 0 {
                            GetWindowThreadProcessId(fg, &mut fg_pid);
                        }
                        if entry.raw_pid != 0 && fg_pid != entry.raw_pid {
                            let _ = bring_pid_window_to_front(entry.raw_pid);
                        }
                    }
                    return Ok(());
                }
            }
        }
        if let Some(id) = entry.uia_identity.as_ref() {
            let op = if right_click {
                harbor_tray_bridge::Operation::ContextMenu
            } else {
                harbor_tray_bridge::Operation::Focus
            };
            return harbor_tray_bridge::operate(id, op).map_err(|e| e.to_string());
        }
        Err("该后台图标句柄已失效，请刷新列表。".into())
    }
}

pub fn refresh_tray_items() -> Vec<TrayAppItem> {
    #[cfg(windows)]
    let entries = win_tray::enumerate_all();
    #[cfg(not(windows))]
    let entries: Vec<LiveTrayEntry> = Vec::new();

    let out: Vec<TrayAppItem> = entries
        .iter()
        .enumerate()
        .map(|(idx, e)| TrayAppItem {
            id: idx,
            name: e.name.clone(),
            exe_name: e.exe_name.clone(),
            icon: e.icon.clone(),
            source: e.source.clone(),
            can_menu: true,
        })
        .collect();

    if let Ok(mut guard) = store().lock() {
        *guard = entries;
    }
    out
}

pub fn trigger_tray_item(id: usize, right_click: bool) -> Result<String, String> {
    trigger_tray_item_at(id, right_click, None)
}

pub fn current_cursor_pos() -> Option<(i32, i32)> {
    #[cfg(windows)]
    unsafe {
        let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        if windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) != 0 {
            return Some((pt.x, pt.y));
        }
    }
    None
}

pub fn trigger_tray_item_at(
    id: usize,
    right_click: bool,
    cursor: Option<(i32, i32)>,
) -> Result<String, String> {
    let entry = store()
        .lock()
        .ok()
        .and_then(|g| g.get(id).cloned())
        .ok_or_else(|| "后台图标索引已过期，请刷新。".to_string())?;
    #[cfg(windows)]
    {
        win_tray::invoke_entry(&entry, right_click, cursor)?;
    }
    let _ = (right_click, cursor);
    Ok(entry.name)
}

/// Opens the native Windows system-tray overflow popup positioned cleanly next to `anchor`.
/// Returns `true` if the native Windows overflow popup was toggled/shown successfully.
pub fn open_native_tray_overflow(anchor: Option<[i32; 4]>) -> bool {
    #[cfg(windows)]
    {
        win_tray::open_native_overflow(anchor)
    }
    #[cfg(not(windows))]
    {
        let _ = anchor;
        false
    }
}
