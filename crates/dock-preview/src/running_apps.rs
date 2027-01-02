//! Enumerate real visible taskbar application windows for the middle segment
//! of the three-segment Dock (pinned | running apps | system tools), modeled
//! after Lume's `dock_sources.cpp::TaskbarWindow`.
mod identity;
#[cfg(test)]
mod identity_tests;
mod recent;
pub(crate) use recent::RecentApps;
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
        GetCurrentProcessId, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::{Input::KeyboardAndMouse::{IsWindowEnabled, SetActiveWindow}, WindowsAndMessaging::*},
};

pub(crate) const MAX_RUNNING_APPS: usize = 8;
pub(crate) const EDGE_GROUP: &str = "builtin:edge";
const MAX_PERSISTED_RUNNING_ORDER: usize = 64;
const RUNNING_ORDER_FILE: &str = "running-order.json";

pub(crate) fn move_in_order(order: &mut Vec<String>, key: &str, at: usize) -> bool {
    let Some(from) = order.iter().position(|k| k == key) else { return false; };
    let item = order.remove(from);
    let to = at.min(order.len());
    order.insert(to, item);
    from != to
}

pub(crate) fn move_in_visible_order(
    order: &mut Vec<String>,
    visible_keys: &[String],
    key: &str,
    at: usize,
) -> bool {
    let mut active: Vec<String> = visible_keys.to_vec();
    if !move_in_order(&mut active, key, at) {
        return false;
    }
    let active_set: HashSet<&str> = visible_keys.iter().map(String::as_str).collect();
    let mut active_iter = active.into_iter();
    let mut rebuilt = Vec::with_capacity(order.len().max(visible_keys.len()));
    for existing in order.iter() {
        if active_set.contains(existing.as_str()) {
            if let Some(next_active) = active_iter.next() {
                rebuilt.push(next_active);
            }
        } else {
            rebuilt.push(existing.clone());
        }
    }
    rebuilt.extend(active_iter);
    *order = rebuilt;
    true
}

pub(crate) fn load_order(dir: &Path) -> Vec<String> {
    let path = dir.join(RUNNING_ORDER_FILE);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Vec<String>>(&raw) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut clean = Vec::new();
    for entry in parsed {
        let trimmed = entry.trim().to_ascii_lowercase();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            clean.push(trimmed);
            if clean.len() >= MAX_PERSISTED_RUNNING_ORDER {
                break;
            }
        }
    }
    clean
}

pub(crate) fn save_order(dir: &Path, order: &[String]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|err| format!("创建 Dock 配置目录失败：{err}"))?;
    let mut seen = HashSet::new();
    let mut clean = Vec::new();
    for entry in order {
        let trimmed = entry.trim().to_ascii_lowercase();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            clean.push(trimmed);
            if clean.len() >= MAX_PERSISTED_RUNNING_ORDER {
                break;
            }
        }
    }
    let payload = serde_json::to_vec_pretty(&clean).map_err(|err| err.to_string())?;
    let tmp_path = dir.join(format!("{RUNNING_ORDER_FILE}.{}.tmp", std::process::id()));
    let final_path = dir.join(RUNNING_ORDER_FILE);
    std::fs::write(&tmp_path, payload).map_err(|err| format!("写入运行顺序失败：{err}"))?;
    if std::fs::rename(&tmp_path, &final_path).is_err() {
        let _ = std::fs::copy(&tmp_path, &final_path)
            .map_err(|err| format!("保存运行顺序失败：{err}"))?;
        let _ = std::fs::remove_file(&tmp_path);
    }
    Ok(())
}

#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn preview_groups_keep_pins_edge_and_distinct_hosted_windows() {
        let candidates = [(1, "A"), (1, "B"), (2, "C"), (3, "D"), (3, "E"), (4, "Mail"), (4, "Photos"), (5, "Search")]
            .into_iter()
            .enumerate()
            .map(|(index, (pid, title))| AppWindow {
                target: WindowTarget { hwnd: index as HWND + 10, pid },
                program: String::new(),
                title: title.into(),
                minimized: index == 1,
            })
            .collect();
        let pinned = HashSet::from([r"c:\apps\code.exe".into(), r"c:\apps\msedge.exe".into()]);
        let mut lookups = 0;
        let (paths, groups) = group_windows(candidates, &pinned, |pid| {
            lookups += 1;
            Some(PathBuf::from(match pid {
                1 => "C:/Apps/Code.exe",
                2 => r"c:\apps\code.exe",
                3 => "C:/Apps/msedge.exe",
                4 => "C:/Apps/ApplicationFrameHost.exe",
                _ => "C:/Apps/SearchHost.exe",
            }))
        });
        assert_eq!(lookups, 5);
        assert_eq!(paths.len(), 2);
        assert!(paths.contains_key(r"c:\apps\applicationframehost.exe#mail"));
        assert!(paths.contains_key(r"c:\apps\applicationframehost.exe#photos"));
        let code = &groups[r"c:\apps\code.exe"];
        assert_eq!(code.len(), 3);
        assert_eq!(code[0].target.hwnd, 10);
        assert!(code[1].minimized);
        assert_eq!(code[2].target.pid, 2);
        assert_eq!(groups[EDGE_GROUP].len(), 2);
        assert_eq!(groups[EDGE_GROUP], groups[r"c:\apps\msedge.exe"]);
        assert_eq!(groups.len(), 5);
    }

    #[test]
    fn moving_running_apps_preserves_identity_and_both_directions() {
        let mut order = vec!["a".into(), "uwp#one".into(), "uwp#two".into()];
        assert!(move_in_order(&mut order, "a", 2));
        assert_eq!(order, ["uwp#one", "uwp#two", "a"]);
        assert!(move_in_order(&mut order, "a", 0));
        assert!(!move_in_order(&mut order, "closed", 1));
        assert_eq!(order, ["a", "uwp#one", "uwp#two"]);
    }

    #[test]
    fn visible_reorder_preserves_closed_apps_and_persists_roundtrip() {
        let mut persisted = vec![
            "closed_first".into(),
            "alpha.exe".into(),
            "closed_mid".into(),
            "beta.exe".into(),
            "gamma.exe".into(),
        ];
        let visible = vec!["alpha.exe".into(), "beta.exe".into(), "gamma.exe".into()];
        assert!(!move_in_visible_order(&mut persisted, &visible, "alpha.exe", 0));
        assert!(move_in_visible_order(&mut persisted, &visible, "gamma.exe", 0));
        assert_eq!(
            persisted,
            vec!["closed_first", "gamma.exe", "closed_mid", "alpha.exe", "beta.exe"]
        );

        let dir = std::env::temp_dir().join(format!(
            "harbor-dock-running-order-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        save_order(&dir, &persisted).unwrap();
        assert_eq!(load_order(&dir), persisted);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[derive(Clone)]
pub(crate) struct RunningApp {
    pub key: String,
    pub exe_path: PathBuf,
    pub title: String,
    pub art: PinArt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WindowTarget {
    pub hwnd: HWND,
    pub pid: u32,
}

impl WindowTarget {
    pub fn capture(hwnd: HWND) -> Option<Self> {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let target = Self { hwnd, pid };
        target.is_current().then_some(target)
    }

    pub fn is_current(self) -> bool {
        let mut owner = 0;
        unsafe {
            self.pid != 0
                && IsWindow(self.hwnd) != 0
                && IsWindowVisible(self.hwnd) != 0
                && GetWindowThreadProcessId(self.hwnd, &mut owner) != 0
                && owner == self.pid
                && !is_cloaked(self.hwnd)
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AppWindow {
    pub target: WindowTarget,
    pub program: String,
    pub title: String,
    pub minimized: bool,
}

impl AppWindow {
    fn identify(&mut self, program: &str) -> bool {
        if self.title.trim().is_empty() {
            if program == "applicationframehost.exe" {
                return false;
            }
            self.title = friendly_name(Path::new(program), "");
        }
        self.program = program.to_owned();
        true
    }
}

pub(crate) type WindowGroups = HashMap<String, Vec<AppWindow>>;

pub(crate) fn pinned_keys(layout: &harbor_dock_pins::Layout) -> HashSet<String> {
    layout.order().iter().filter_map(|key| layout.program(*key))
        .map(|program| path_key(program.executable())).collect()
}

pub(crate) fn path_key(path: &Path) -> String {
    path.to_string_lossy()
        .trim()
        .replace('/', "\\")
        .to_lowercase()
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
            | "Default IME"
            | "IME"
            | "MSCTFIME UI"
    )
}

pub(crate) fn application_pid(hwnd: HWND, own_pid: u32) -> Option<u32> {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return None;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let app_win = (ex & WS_EX_APPWINDOW) != 0;
        let owner = GetWindow(hwnd, GW_OWNER);
        if !app_win && owner != 0 && IsWindowVisible(owner) != 0 {
            return None;
        }
        if (ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)) != 0 && !app_win {
            return None;
        }
        if is_cloaked(hwnd) || is_shell_class(hwnd) {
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
        Some(pid)
    }
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut (u32, Vec<AppWindow>));
    if let Some(pid) = application_pid(hwnd, ctx.0) {
        let title = window_title(hwnd);
        if title.trim().is_empty() {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if style & (WS_EX_APPWINDOW | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != WS_EX_APPWINDOW {
                return 1;
            }
        }
        ctx.1.push(AppWindow {
            target: WindowTarget { hwnd, pid },
            program: String::new(),
            title,
            minimized: IsIconic(hwnd) != 0,
        });
    }
    1
}

fn system_overlay(name: &str) -> bool {
    matches!(name, "textinputhost.exe" | "searchhost.exe" | "startmenuexperiencehost.exe" | "shellexperiencehost.exe" | "lockapp.exe")
}

fn group_windows(
    candidates: Vec<AppWindow>,
    pinned_keys: &HashSet<String>,
    mut resolve: impl FnMut(u32) -> Option<PathBuf>,
) -> (HashMap<String, PathBuf>, WindowGroups) {
    let mut images = HashMap::new();
    let mut groups = WindowGroups::new();
    let mut paths = HashMap::new();
    for mut window in candidates {
        let pid = window.target.pid;
        let Some(exe) = images.entry(pid).or_insert_with(|| resolve(pid)).as_ref() else {
            continue;
        };
        let key = path_key(exe);
        if key.is_empty() {
            continue;
        }
        // Skip Windows TextInputHost / LockApp / SearchHost system overlays
        let file_lower = exe
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if system_overlay(&file_lower) || !window.identify(&file_lower) {
            continue;
        }
        if file_lower == "msedge.exe" {
            if pinned_keys.contains(&key) {
                groups.entry(key).or_default().push(window.clone());
            }
            groups.entry(EDGE_GROUP.into()).or_default().push(window);
            continue;
        }
        if pinned_keys.contains(&key) {
            groups.entry(key).or_default().push(window);
            continue;
        }
        // For ApplicationFrameHost UWP apps, differentiate by window title so multiple UWP apps stay distinct
        let dedup_key = if file_lower == "applicationframehost.exe" {
            format!("{key}#{}", window.title.to_ascii_lowercase())
        } else {
            key
        };
        paths.entry(dedup_key.clone()).or_insert_with(|| exe.clone());
        groups.entry(dedup_key).or_default().push(window);
    }
    (paths, groups)
}

fn candidates() -> Vec<AppWindow> {
    let own_pid = unsafe { GetCurrentProcessId() };
    let mut ctx = (own_pid, Vec::<AppWindow>::new());
    unsafe {
        EnumWindows(Some(enum_proc), (&mut ctx as *mut _) as LPARAM);
    }
    ctx.1
}

pub(crate) fn overview_windows() -> Vec<AppWindow> {
    let mut windows = candidates();
    let mut programs = HashMap::new();
    windows.retain_mut(|window| {
        let program = programs.entry(window.target.pid).or_insert_with(|| {
            let path = process_image_path(window.target.pid)?;
            let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
            (!system_overlay(&name)).then_some(name)
        });
        let Some(name) = program else { return false };
        window.identify(name)
    });
    windows
}

pub(crate) fn enumerate(
    art_cache: &mut HashMap<String, PinArt>,
    stable_order: &mut Vec<String>,
    pinned_keys: &HashSet<String>,
) -> (Vec<RunningApp>, WindowGroups) {
    let (mut by_key, mut groups) = group_windows(candidates(), pinned_keys, process_image_path);
    identity::link(&mut by_key, &mut groups, stable_order);

    // Maintain stable display order (prevent reshuffling on every Alt+Tab!)
    let mut new_keys: Vec<String> = by_key
        .keys()
        .filter(|key| !stable_order.contains(*key))
        .cloned()
        .collect();
    new_keys.sort();
    stable_order.extend(new_keys);
    if stable_order.len() > MAX_PERSISTED_RUNNING_ORDER {
        let mut kept = Vec::with_capacity(MAX_PERSISTED_RUNNING_ORDER);
        let mut inactive_budget = MAX_PERSISTED_RUNNING_ORDER.saturating_sub(by_key.len());
        for key in stable_order.iter() {
            if by_key.contains_key(key) {
                kept.push(key.clone());
            } else if inactive_budget > 0 {
                kept.push(key.clone());
                inactive_budget -= 1;
            }
        }
        *stable_order = kept;
    }

    let mut apps = Vec::new();
    for key in stable_order.iter() {
        if apps.len() >= MAX_RUNNING_APPS {
            break;
        }
        if let Some(exe) = by_key.get(key) {
            let primary = &groups[key][0];
            let title = friendly_name(exe, &primary.title);
            let art = art_cache
                .entry(key.clone())
                .or_insert_with(|| pin_art::load_from_path_or_hwnd(exe, primary.target.hwnd, &title))
                .clone();
            apps.push(RunningApp {
                key: key.clone(),
                exe_path: exe.clone(),
                title,
                art,
            });
        }
    }
    art_cache.retain(|k, _| by_key.contains_key(k));
    (apps, groups)
}

pub(crate) fn focus_window(target: WindowTarget) {
    if !target.is_current() {
        return;
    }
    unsafe {
        let mut focus = target;
        if IsWindowEnabled(target.hwnd) == 0 {
            focus.hwnd = GetLastActivePopup(target.hwnd);
            if !focus.is_current() || IsWindowEnabled(focus.hwnd) == 0
                || GetAncestor(focus.hwnd, GA_ROOTOWNER) != target.hwnd
            {
                return;
            }
        }
        let local = GetWindowThreadProcessId(focus.hwnd, std::ptr::null_mut()) == GetCurrentThreadId();
        if IsIconic(focus.hwnd) != 0 {
            if local {
                ShowWindow(focus.hwnd, SW_RESTORE);
            } else {
                SendMessageTimeoutW(focus.hwnd, WM_SYSCOMMAND, SC_RESTORE as usize, 0,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK, 180, std::ptr::null_mut());
                if IsIconic(focus.hwnd) != 0 && focus.is_current() {
                    ShowWindowAsync(focus.hwnd, SW_RESTORE);
                }
            }
        }
        if !focus.is_current() {
            return;
        }
        SetForegroundWindow(focus.hwnd);
        if local {
            SetActiveWindow(focus.hwnd);
        }
    }
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static USE_PRIVATE_ACTIVE_WINDOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn activate_or_toggle(target: WindowTarget) -> Result<(), String> {
    if !target.is_current() {
        return Err("该窗口已关闭或收起".into());
    }
    unsafe {
        if IsHungAppWindow(target.hwnd) != 0 {
            return Err("该窗口暂时没有响应".into());
        }
        let foreground = GetForegroundWindow();
        #[cfg(test)]
        let foreground = if USE_PRIVATE_ACTIVE_WINDOW.get() && foreground == 0 && GetShellWindow() == 0 {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow()
        } else {
            foreground
        };
        if foreground == target.hwnd && IsIconic(target.hwnd) == 0
            && IsWindowEnabled(target.hwnd) != 0
        {
            ShowWindow(target.hwnd, SW_MINIMIZE);
        } else {
            focus_window(target);
        }
    }
    Ok(())
}

pub(crate) fn close_window(hwnd: HWND) {
    unsafe {
        if hwnd != 0 && IsWindow(hwnd) != 0 {
            let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}
