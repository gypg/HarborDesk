//! Enumerate real visible taskbar application windows for the middle segment
//! of the three-segment Dock (pinned | running apps | system tools), modeled
//! after Lume's `dock_sources.cpp::TaskbarWindow`.
use crate::pin_art::{self, PinArt};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::HWND as WinHwnd,
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, BOOL, HWND, LPARAM},
    System::Threading::{
        GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::WindowsAndMessaging::*,
};

pub(crate) const MAX_RUNNING_APPS: usize = 8;

#[derive(Clone)]
pub(crate) struct RunningApp {
    pub key: String,
    pub exe_path: PathBuf,
    pub title: String,
    pub hwnd: HWND,
    pub art: PinArt,
}

pub(crate) fn path_key(path: &Path) -> String {
    path.to_string_lossy()
        .trim()
        .replace('/', "\\")
        .to_ascii_lowercase()
}

fn process_image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle == 0 {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        buf.truncate(len as usize);
        Some(PathBuf::from(OsString::from_wide(&buf)))
    }
}

fn window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return String::new();
        }
        buf.truncate(copied as usize);
        String::from_utf16_lossy(&buf)
    }
}

fn friendly_name(path: &Path, title: &str) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    let lower = stem.to_ascii_lowercase();
    match lower.as_str() {
        "harbordock" | "harbordesk" => return "HarborDock 主控台".into(),
        "explorer" => return "文件资源管理器".into(),
        "msedge" => return "Microsoft Edge".into(),
        "chrome" => return "Google Chrome".into(),
        "code" => return "Visual Studio Code".into(),
        "wechat" | "weixin" => return "微信".into(),
        "qq" => return "QQ".into(),
        "notepad" => return "记事本".into(),
        "windowsterminal" | "wt" => return "终端".into(),
        "cmd" => return "命令提示符".into(),
        "powershell" | "pwsh" => return "PowerShell".into(),
        "taskmgr" => return "任务管理器".into(),
        "applicationframehost" => {
            let t = title.trim();
            if !t.is_empty() {
                return t.chars().take(18).collect();
            }
        }
        _ => {}
    }
    if !stem.is_empty() {
        stem.to_string()
    } else {
        title.chars().take(18).collect()
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            WinHwnd(hwnd as _),
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr.is_ok() && cloaked != 0
}

fn is_shell_class(hwnd: HWND) -> bool {
    let mut cls = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32) };
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&cls[..len as usize]);
    matches!(
        name.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "NotifyIconOverflowWindow"
            | "Xaml_WindowedPopupClass"
    )
}

fn is_taskbar_window(hwnd: HWND, own_pid: u32) -> Option<(u32, String)> {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return None;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let app_win = (ex & WS_EX_APPWINDOW) != 0;
        if GetWindow(hwnd, GW_OWNER) != 0 && !app_win {
            return None;
        }
        if (ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)) != 0 && !app_win {
            return None;
        }
        if is_cloaked(hwnd) || is_shell_class(hwnd) {
            return None;
        }
        let title = window_title(hwnd);
        if title.trim().is_empty() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        if pid == own_pid {
            let mut cls = [0u16; 64];
            let len = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
            let is_studio = len > 0
                && String::from_utf16_lossy(&cls[..len as usize])
                    == "HarborDesk.Studio.WebView2.v1";
            if !is_studio {
                return None;
            }
        }
        Some((pid, title))
    }
}

struct RawCandidate {
    hwnd: HWND,
    pid: u32,
    title: String,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut (u32, Vec<RawCandidate>));
    if let Some((pid, title)) = is_taskbar_window(hwnd, ctx.0) {
        ctx.1.push(RawCandidate { hwnd, pid, title });
    }
    1
}

pub(crate) fn enumerate(
    art_cache: &mut HashMap<String, PinArt>,
    stable_order: &mut Vec<String>,
    pinned_keys: &HashSet<String>,
) -> (
    Vec<RunningApp>,
    HashMap<String, HWND>,
    Option<HWND>,
) {
    let own_pid = unsafe { GetCurrentProcessId() };
    let mut ctx = (own_pid, Vec::<RawCandidate>::new());
    unsafe {
        EnumWindows(Some(enum_proc), (&mut ctx as *mut _) as LPARAM);
    }

    let mut active_hwnds: HashMap<String, HWND> = HashMap::new();
    let mut edge_hwnd: Option<HWND> = None;
    let mut by_key: HashMap<String, (PathBuf, String, HWND)> = HashMap::new();

    for cand in ctx.1 {
        let Some(exe) = process_image_path(cand.pid) else {
            continue;
        };
        let key = path_key(&exe);
        if key.is_empty() {
            continue;
        }
        // Skip Windows TextInputHost / LockApp / SearchHost system overlays
        let file_lower = exe
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(
            file_lower.as_str(),
            "textinputhost.exe"
                | "searchhost.exe"
                | "startmenuexperiencehost.exe"
                | "shellexperiencehost.exe"
                | "lockapp.exe"
        ) {
            continue;
        }
        if file_lower == "msedge.exe" {
            edge_hwnd.get_or_insert(cand.hwnd);
            active_hwnds.entry(key).or_insert(cand.hwnd);
            continue;
        }
        active_hwnds.entry(key.clone()).or_insert(cand.hwnd);
        if pinned_keys.contains(&key) {
            continue;
        }
        // For ApplicationFrameHost UWP apps, differentiate by window title so multiple UWP apps stay distinct
        let dedup_key = if file_lower == "applicationframehost.exe" {
            format!("{key}#{}", cand.title.to_ascii_lowercase())
        } else {
            key
        };
        by_key
            .entry(dedup_key)
            .or_insert_with(|| (exe, cand.title, cand.hwnd));
    }

    // Maintain stable display order (prevent reshuffling on every Alt+Tab!)
    stable_order.retain(|k| by_key.contains_key(k));
    for k in by_key.keys() {
        if !stable_order.contains(k) {
            stable_order.push(k.clone());
        }
    }

    let mut apps = Vec::new();
    for key in stable_order.iter().take(MAX_RUNNING_APPS) {
        if let Some((exe, raw_title, hwnd)) = by_key.get(key) {
            let title = friendly_name(exe, raw_title);
            let art = art_cache
                .entry(key.clone())
                .or_insert_with(|| pin_art::load_from_path_or_hwnd(exe, *hwnd, &title))
                .clone();
            apps.push(RunningApp {
                key: key.clone(),
                exe_path: exe.clone(),
                title,
                hwnd: *hwnd,
                art,
            });
        }
    }
    art_cache.retain(|k, _| by_key.contains_key(k));
    (apps, active_hwnds, edge_hwnd)
}

pub(crate) fn live_window_title(hwnd: HWND) -> Option<String> {
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return None;
    }
    let t = window_title(hwnd);
    if t.trim().is_empty() {
        None
    } else {
        Some(t)
    }
}

pub(crate) fn focus_window(hwnd: HWND) {
    unsafe {
        if hwnd == 0 || IsWindow(hwnd) == 0 {
            return;
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetForegroundWindow(hwnd);
    }
}

pub(crate) fn activate_or_toggle(hwnd: HWND) -> Result<(), String> {
    unsafe {
        if hwnd == 0 || IsWindow(hwnd) == 0 {
            return Err("该窗口已关闭".into());
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        } else if GetForegroundWindow() == hwnd {
            ShowWindow(hwnd, SW_MINIMIZE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
        Ok(())
    }
}

pub(crate) fn close_window(hwnd: HWND) {
    unsafe {
        if hwnd != 0 && IsWindow(hwnd) != 0 {
            let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}
