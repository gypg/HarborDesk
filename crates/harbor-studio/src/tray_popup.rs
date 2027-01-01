//! Windows background system-tray aggregation for HarborDock Dock, macOS MenuBar,
//! and Quick Control Center. Lets users access hidden/overflow background tray
//! apps even when the native Windows taskbar is completely hidden.

use serde::Serialize;
use harbor_tray_favorites::Key;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    thread::{Builder, JoinHandle},
};

pub mod favorites;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayAppItem {
    pub id: usize,
    pub name: String,
    pub exe_name: String,
    pub icon: Option<String>,
    pub source: String,
    pub can_menu: bool,
    pub favorite_key: Option<Key>,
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

impl LiveTrayEntry {
    fn same_icon(&self, other: &Self) -> bool {
        #[cfg(windows)]
        if self.raw_hwnd != 0 || other.raw_hwnd != 0 {
            return self.raw_hwnd == other.raw_hwnd && self.raw_uid == other.raw_uid
                && self.raw_pid == other.raw_pid && self.raw_callback == other.raw_callback
                && self.exe_name == other.exe_name;
        }
        self.uia_identity.is_some() && self.uia_identity == other.uia_identity
    }
}

fn is_system_noise_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    lower.contains("harbordock")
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
        || lower.starts_with("输入法模式图标")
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
        ptr::null,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM},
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
            AllowSetForegroundWindow, FindWindowExW, FindWindowW, GetCursorPos,
            GetDlgCtrlID, GetLayeredWindowAttributes, GetWindowLongW,
            GetWindowRect, GetWindowThreadProcessId, HWND_TOPMOST, IsIconic, IsWindow,
            IsWindowVisible, PostMessageW, SendMessageTimeoutW, SetForegroundWindow, SetWindowPos,
            ShowWindow, GWL_EXSTYLE, LWA_ALPHA, SMTO_ABORTIFHUNG, SWP_NOACTIVATE,
            SWP_NOSIZE, SW_HIDE, WM_COMMAND, WM_LBUTTONDBLCLK,
            WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WS_EX_LAYERED,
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

    fn read_toolbar_buttons(toolbar: HWND, shell_pid: u32, source_label: &str) -> Vec<LiveTrayEntry> {
        let mut out = Vec::new();
        if toolbar == 0 {
            return out;
        }
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(toolbar, &mut pid);
            if pid == 0 || pid != shell_pid {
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

    pub(super) fn enumerate_all() -> Result<Vec<LiveTrayEntry>, String> {
        let mut combined: Vec<LiveTrayEntry> = Vec::new();
        let mut seen = HashSet::new();

        // 1. Direct Win32 ToolbarWindow32 read (works even when Windows taskbar & overflow window are hidden!)
        unsafe {
            let shell = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            let mut owner = 0;
            if shell == 0 || GetWindowThreadProcessId(shell, &mut owner) == 0 {
                return Err("Windows 通知区域尚未就绪，正在重试。".into());
            }
            let toolbar_class = wide("ToolbarWindow32");
            let mut collect = |parent: HWND, source: &str| {
                if parent == 0 { return; }
                let mut toolbar = 0;
                for _ in 0..8 {
                    toolbar = FindWindowExW(parent, toolbar, toolbar_class.as_ptr(), null());
                    if toolbar == 0 { break; }
                    for entry in read_toolbar_buttons(toolbar, owner, source) {
                        if seen.insert((entry.raw_hwnd, entry.raw_uid)) {
                            combined.push(entry);
                        }
                    }
                }
            };
            let overflow = FindWindowW(wide("NotifyIconOverflowWindow").as_ptr(), null());
            let mut overflow_pid = 0;
            if overflow != 0 && GetWindowThreadProcessId(overflow, &mut overflow_pid) != 0 && overflow_pid == owner {
                collect(overflow, "overflow");
            }
            let notify = FindWindowExW(shell, 0, wide("TrayNotifyWnd").as_ptr(), null());
            if notify != 0 {
                let pager = FindWindowExW(notify, 0, wide("SysPager").as_ptr(), null());
                collect(pager, "tray");
                collect(notify, "tray");
            }
        }

        // 2. Supplement with UIA tray-bridge items (covers Win11 XAML taskbar notification area)
        let uia_items = match harbor_tray_bridge::read_items() {
            Ok(items) => items,
            Err(error) if combined.is_empty() => return Err(error.to_string()),
            Err(_) => return Ok(combined),
        };
        for item in uia_items {
            if is_system_noise_name(&item.name) || item.identity.is_none() { continue; }
            let first_line = item.name.lines().next().unwrap_or_default().trim();
            if let Some(slot) = combined.iter_mut().find(|entry| entry.raw_hwnd != 0
                && entry.uia_identity.is_none() && entry.name.eq_ignore_ascii_case(first_line)) {
                slot.uia_identity = item.identity;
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
        Ok(combined)
    }

    pub fn invoke_entry(entry: &LiveTrayEntry, right_click: bool, cursor: Option<(i32, i32)>) -> Result<(), String> {
        if entry.raw_hwnd != 0 && entry.raw_callback != 0 {
            unsafe {
                let mut owner = 0;
                if GetWindowThreadProcessId(entry.raw_hwnd, &mut owner) == 0 || owner != entry.raw_pid {
                    return Err("后台应用已退出，请刷新列表。".into());
                }
                if right_click || entry.uia_identity.is_none() {
                    let (cx, cy) = cursor.unwrap_or_else(|| {
                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        (pt.x, pt.y)
                    });
                    let v4_wp = make_wparam(cx, cy);
                    let _ = AllowSetForegroundWindow(entry.raw_pid);
                    let posted = if right_click {
                        let pressed = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_RBUTTONDOWN as LPARAM,
                        );
                        let released = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_RBUTTONUP as LPARAM,
                        );
                        let menu = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            v4_wp,
                            make_lparam(WM_CONTEXTMENU_MSG, entry.raw_uid),
                        );
                        let modern = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            v4_wp,
                            make_lparam(WM_RBUTTONUP, entry.raw_uid),
                        );
                        pressed | released | menu | modern
                    } else {
                        let pressed = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_LBUTTONDOWN as LPARAM,
                        );
                        let released = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_LBUTTONUP as LPARAM,
                        );
                        let double_click = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            entry.raw_uid as WPARAM,
                            WM_LBUTTONDBLCLK as LPARAM,
                        );
                        let selected = PostMessageW(
                            entry.raw_hwnd,
                            entry.raw_callback,
                            v4_wp,
                            make_lparam(NIN_SELECT, entry.raw_uid),
                        );
                        pressed | released | double_click | selected
                    };
                    if posted == 0 {
                        return Err(format!("Windows 未接受托盘操作：{}", std::io::Error::last_os_error()));
                    }
                    return Ok(());
                }
            }
        }
        if let Some(id) = entry.uia_identity.as_ref() {
            return if right_click {
                harbor_tray_bridge::operate(id, harbor_tray_bridge::Operation::ContextMenu)
            } else {
                harbor_tray_bridge::invoke_default(id)
            }.map_err(|error| error.to_string());
        }
        Err("该后台图标句柄已失效，请刷新列表。".into())
    }
}

#[cfg(windows)]
fn matches_label(name: &str, aliases: &[&str]) -> bool {
    let line = name.lines().next().unwrap_or_default().trim().to_ascii_lowercase();
    aliases.iter().any(|alias| line.strip_prefix(alias).is_some_and(|tail| {
        tail.is_empty() || tail.starts_with([',', '，', ':', '：', '(', '（'])
            || tail.starts_with(" - ") || tail.starts_with(" (")
    }))
}

#[cfg(windows)]
fn choose_resident<'items>(entries: &'items [LiveTrayEntry], pids: &[u32], last_pid: Option<u32>, aliases: &[&str]) -> Result<Option<&'items LiveTrayEntry>, String> {
    let mut candidates: Vec<_> = entries.iter().filter(|entry| {
        entry.raw_hwnd != 0 && entry.raw_pid != 0 && pids.contains(&entry.raw_pid)
    }).collect();
    if let Some(pid) = last_pid.filter(|pid| candidates.iter().any(|item| item.raw_pid == *pid)) {
        candidates.retain(|item| item.raw_pid == pid);
    }
    if candidates.is_empty() && !pids.is_empty() && !aliases.is_empty() {
        candidates.extend(entries.iter().filter(|entry| {
            entry.raw_hwnd == 0 && matches_label(&entry.name, aliases)
        }));
    }
    match candidates.as_slice() {
        [] => Ok(None),
        [only] => Ok(Some(only)),
        _ => Err("有多个匹配的后台图标，请从「后台托盘」选择要打开的账号。".into()),
    }
}

#[cfg(windows)]
pub(crate) fn recall_program(path: &Path, pids: &[u32], last_pid: Option<u32>, aliases: &[&str]) -> Result<bool, String> {
    let entries = win_tray::enumerate_all()?;
    let Some(entry) = choose_resident(&entries, pids, last_pid, aliases)? else { return Ok(false) };
    if !pids.iter().any(|pid| {
        (entry.raw_hwnd == 0 || *pid == entry.raw_pid) && process_exe_path(*pid)
            .is_some_and(|image| image.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
    }) {
        return Err("后台应用状态已变化，请重新选择。".into());
    }
    win_tray::invoke_entry(entry, false, None)?;
    Ok(true)
}

struct Snapshot {
    entries: Result<Vec<LiveTrayEntry>, String>,
    favorites: Option<(usize, Result<Vec<Key>, String>)>,
}

#[derive(Default)]
pub(crate) struct TrayCatalog {
    entries: Vec<(usize, LiveTrayEntry)>,
    next_id: usize,
    reading: Option<JoinHandle<Snapshot>>,
    confirming_loss: bool,
    invoking: Option<JoinHandle<Result<(), String>>>,
    pub(crate) smooth: bool,
    pub(crate) start_favorites: bool,
    pub(crate) pins: favorites::Editor,
    pub(crate) unavailable: Option<String>,
}

impl TrayCatalog {
    pub(crate) fn new(smooth: bool) -> Self {
        Self { smooth, ..Self::default() }
    }

    fn update(&mut self, entries: Vec<LiveTrayEntry>) -> Vec<TrayAppItem> {
        let mut previous = std::mem::take(&mut self.entries);
        for entry in entries {
            let id = if let Some(index) = previous.iter().position(|(_, known)| known.same_icon(&entry)) {
                previous.swap_remove(index).0
            } else {
                self.next_id += 1;
                self.next_id
            };
            self.entries.push((id, entry));
        }
        self.entries.iter().zip(favorites::keys(&self.entries))
            .map(|((id, entry), favorite_key)| TrayAppItem {
                id: *id,
                name: entry.name.clone(),
                exe_name: entry.exe_name.clone(),
                icon: entry.icon.clone(),
                source: entry.source.clone(),
                can_menu: true,
                favorite_key: if self.smooth { favorite_key } else { None },
            }).collect()
    }

    pub(crate) fn refresh(&mut self) -> Result<Option<Vec<TrayAppItem>>, String> {
        if let Some(task) = &self.reading {
            if !task.is_finished() { return Ok(None); }
            let task = self.reading.take().unwrap();
            let confirming = std::mem::take(&mut self.confirming_loss);
            let snapshot = task.join().map_err(|_| "托盘读取线程已退出。".to_string())?;
            if let Some((revision, saved)) = snapshot.favorites {
                if revision == favorites::revision() {
                    self.pins.replace(saved);
                }
            }
            self.unavailable = None;
            let entries = match snapshot.entries {
                Ok(entries) => entries,
                Err(error) if self.smooth => {
                    self.unavailable = Some(error);
                    return Ok(Some(self.update(Vec::new())));
                }
                Err(error) => return Err(error),
            };
            if !confirming && self.entries.iter().any(|(_, known)| {
                !entries.iter().any(|entry| known.same_icon(entry))
            }) {
                self.confirming_loss = true;
                return Ok(None);
            }
            return Ok(Some(self.update(entries)));
        }
        #[cfg(windows)]
        {
            let smooth = self.smooth;
            self.reading = Some(Builder::new().name("harbor-tray-read".into())
                .spawn(move || Snapshot {
                    favorites: smooth.then(|| (favorites::revision(), favorites::read_keys())),
                    entries: if smooth { favorites::published_entries() } else { win_tray::enumerate_all() },
                }).map_err(|error| {
                    self.confirming_loss = false;
                    error.to_string()
                })?);
            Ok(None)
        }
        #[cfg(not(windows))]
        Err("需要 Windows 通知区域。".into())
    }

    pub(crate) fn invoke(&mut self, id: usize, right_click: bool) -> Result<(), String> {
        if self.invoking.is_some() { return Err("正在打开托盘项目。".into()); }
        let entry = self.entries.iter().find(|(key, _)| *key == id)
            .map(|(_, entry)| entry.clone()).ok_or("后台图标已变化，请刷新后重选。")?;
        let cursor = current_cursor_pos();
        self.invoking = Some(Builder::new().name("harbor-tray-invoke".into()).spawn(move || {
            #[cfg(windows)]
            {
                if entry.raw_hwnd != 0 && !win_tray::enumerate_all()?.iter().any(|live| entry.same_icon(live)) {
                    return Err("后台图标已失效，请重新选择。".into());
                }
                win_tray::invoke_entry(&entry, right_click, cursor)
            }
            #[cfg(not(windows))]
            {
                let _ = (entry, cursor, right_click);
                Err("需要 Windows 通知区域。".into())
            }
        }).map_err(|error| error.to_string())?);
        Ok(())
    }

    pub(crate) fn poll_action(&mut self) -> Result<bool, String> {
        let task = self.invoking.as_ref().ok_or("没有待处理的托盘操作。")?;
        if !task.is_finished() { return Ok(false); }
        self.invoking.take().unwrap().join().map_err(|_| "托盘操作线程已退出。")??;
        Ok(true)
    }

    pub(crate) fn show_overflow(&mut self) -> Result<(), String> {
        if self.invoking.is_some() { return Err("正在打开托盘项目。".into()); }
        let anchor = current_cursor_pos().map(|(left, top)| [left, top, left, top]);
        self.invoking = Some(Builder::new().name("harbor-tray-overflow".into()).spawn(move || {
            open_native_tray_overflow(anchor).then_some(())
                .ok_or_else(|| "Windows 暂时无法展开隐藏区。".to_string())
        }).map_err(|error| error.to_string())?);
        Ok(())
    }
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Read-only notification area counts on a Windows desktop"]
    fn tray_source_counts() {
        let accessible = harbor_tray_bridge::read_items().unwrap();
        let entries = win_tray::enumerate_all().unwrap();
        let count = |source: &str| entries.iter().filter(|entry| entry.source == source).count();
        println!("UIA={} tray={} overflow={} accessible-only={} combined={}",
            accessible.len(), count("tray"), count("overflow"), count("uia"), entries.len());
        if let Some(directory) = std::env::var_os("HARBORDOCK_RESIDENT_FIXTURE") {
            let root = PathBuf::from(directory);
            assert_eq!(std::env::var_os("USERPROFILE").unwrap(), root.as_os_str());
            assert!(root.join("Desktop/QQ.exe").is_file());
            let mut names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
            names.sort_unstable();
            assert_eq!(names, ["ClassicApp", "NestedApp", "PrimaryApp", "QQ", "QQ音乐", "X", "输入助手"]);
        }
    }

    #[test]
    fn short_app_names_and_input_tools_are_not_system_controls() {
        for name in ["X", "云", "输入助手", "输入法切换助手"] {
            assert!(!is_system_noise_name(name), "{name}");
        }
        for name in ["", "显示隐藏的图标", "输入指示器", "输入法模式图标", "系统时钟", "HarborDock"] {
            assert!(is_system_noise_name(name), "{name}");
        }
    }

    fn icon(name: &str, pid: u32, uid: u32) -> LiveTrayEntry {
        LiveTrayEntry {
            name: name.into(), exe_name: String::new(), icon: None, source: "tray".into(),
            uia_identity: None, raw_hwnd: pid as isize, raw_uid: uid, raw_callback: 1024, raw_pid: pid,
        }
    }

    #[test]
    fn exact_notification_label_does_not_open_another_app() {
        let entries = [icon("Steam++", 0, 0), icon("QQ音乐", 0, 0), icon("Steam\n在线", 0, 0)];
        let selected = choose_resident(&entries, &[12], None, &["steam"]).unwrap().unwrap();
        assert_eq!(selected.name, "Steam\n在线");
        assert!(choose_resident(&entries, &[12], None, &["qq"]).unwrap().is_none());
        assert!(choose_resident(&entries, &[], None, &["steam++"]).unwrap().is_none());
        assert!(matches_label("微信：有新消息", &["微信"]));
        assert!(!matches_label("Steam++", &["steam"]));
        assert!(!matches_label("微信输入法", &["微信"]));
    }

    #[test]
    fn last_verified_process_wins_and_ambiguous_icons_require_selection() {
        let entries = [icon("QQ", 10, 1), icon("QQ", 11, 1), icon("QQ", 0, 0)];
        assert!(choose_resident(&entries, &[10, 11], None, &["qq"]).is_err());
        assert_eq!(choose_resident(&entries, &[10, 11], Some(11), &["qq"]).unwrap().unwrap().raw_pid, 11);
        assert!(choose_resident(&entries, &[15], Some(10), &[]).unwrap().is_none());
        let multi = [icon("QQ", 0, 0), icon("QQ (2)", 0, 0)];
        assert!(choose_resident(&multi, &[10], None, &["qq"]).is_err());
    }

    fn finish_read(catalog: &mut TrayCatalog, result: Result<Vec<LiveTrayEntry>, String>)
        -> Result<Option<Vec<TrayAppItem>>, String>
    {
        catalog.reading = Some(std::thread::spawn(move || Snapshot { entries: result, favorites: None }));
        while !catalog.reading.as_ref().unwrap().is_finished() {
            std::thread::yield_now();
        }
        catalog.refresh()
    }

    #[test]
    fn confirm_missing_icons_once_without_reassigning_old_ids() {
        let mut catalog = TrayCatalog::default();
        let both = || vec![icon("one", 10, 1), icon("two", 11, 1)];
        let first = catalog.update(both());
        assert!(finish_read(&mut catalog, Ok(vec![icon("one", 10, 1)])).unwrap().is_none());
        assert_eq!(catalog.entries.len(), 2);
        let restored = finish_read(&mut catalog, Ok(both())).unwrap().unwrap();
        assert_eq!(restored[1].id, first[1].id);
        let replaced = || vec![icon("one", 10, 1), icon("other", 12, 1)];
        assert!(finish_read(&mut catalog, Ok(replaced())).unwrap().is_none());
        let next = finish_read(&mut catalog, Ok(replaced())).unwrap().unwrap();
        assert_eq!(next[0].id, first[0].id);
        assert_ne!(next[1].id, first[1].id);
        assert!(catalog.invoke(first[1].id, false).is_err());
        assert!(finish_read(&mut catalog, Ok(vec![])).unwrap().is_none());
        assert!(finish_read(&mut catalog, Ok(vec![])).unwrap().unwrap().is_empty());
        assert!(catalog.entries.is_empty());
    }

    #[test]
    fn failed_refresh_keeps_last_snapshot_until_a_successful_read() {
        let mut catalog = TrayCatalog::default();
        let first = catalog.update(vec![icon("X", 12, 1)]);
        assert!(finish_read(&mut catalog, Ok(vec![])).unwrap().is_none());
        assert_eq!(finish_read(&mut catalog, Err("暂时不可用".into())).unwrap_err(), "暂时不可用");
        assert_eq!(catalog.entries[0].0, first[0].id);
        assert!(finish_read(&mut catalog, Ok(vec![])).unwrap().is_none());
        let next = finish_read(&mut catalog, Ok(vec![icon("X", 12, 1)])).unwrap().unwrap();
        assert_eq!(next[0].id, first[0].id);
    }

    #[test]
    fn refresh_preserves_selection_without_reusing_removed_ids() {
        let mut catalog = TrayCatalog::default();
        let first = catalog.update(vec![icon("one", 10, 1), icon("two", 11, 1)]);
        let next = catalog.update(vec![icon("new", 12, 1), icon("one", 10, 1)]);
        assert_eq!(first[0].id, next[1].id);
        assert_ne!(first[1].id, next[0].id);
        assert!(catalog.invoke(first[1].id, true).is_err());
        assert!(catalog.invoke(0, false).is_err());
        catalog.update(Vec::new());
        assert!(catalog.invoke(first[0].id, false).is_err());
        assert_ne!(first[0].id, catalog.update(vec![icon("one", 10, 1)])[0].id);
    }
}
