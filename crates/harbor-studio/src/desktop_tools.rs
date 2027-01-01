//! Native Windows desktop beautification & productivity backend embedded directly
//! inside HarborDock Studio and Quick Control Center (Lume-style unified UX,
//! zero legacy Win32 gray dialog windows).

use harbor_app_preferences::shell_state;
use serde::Serialize;
use std::path::{Path, PathBuf};

pub(crate) mod organizer;
pub(crate) use organizer::organizer_selection;
#[cfg(windows)]
pub mod desktop_layer;
#[cfg(windows)]
pub mod icon_policy;
#[cfg(windows)]
pub mod session;
#[cfg(windows)]
mod taskbar_visibility;
#[cfg(all(test, windows))]
mod taskbar_qa;
#[cfg(windows)]
pub use taskbar_visibility::taskbar_needs_repair;
#[cfg(windows)]
pub use win_impl::hidden_taskbar_rects;

static TASKBAR_LOCK: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

fn restore_lock<Value>(lock: &std::sync::Mutex<Value>) -> Result<std::sync::MutexGuard<'_, Value>, String> {
    #[cfg(windows)]
    if session::paused() {
        return match lock.try_lock() {
            Ok(guard) => Ok(guard),
            Err(std::sync::TryLockError::Poisoned(error)) => Ok(error.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => Err("桌面设置正在变更，稍后重试恢复".into()),
        };
    }
    Ok(lock.lock().unwrap_or_else(|error| error.into_inner()))
}

pub fn apply_saved_taskbar_policy(saved: &shell_state::ShellState) {
    if saved.taskbar_enabled && !harbor_app_preferences::trial::active() {
        if let Err(error) = apply_taskbar_mode(true, &saved.taskbar_effect, TaskbarMode::saved(saved)) {
            harbor_app_preferences::runtime_log::error("taskbar", error);
        }
    }
}

/// Release Explorer for this session while preserving the user's next-launch
/// taskbar policy. Explicitly restoring the desktop still clears that policy.
pub fn restore_taskbar_for_shutdown() -> Result<(), String> {
    if harbor_app_preferences::trial::active() {
        return Ok(());
    }
    let mut live = restore_lock(&TASKBAR_LOCK)?;
    let saved = shell_state::load_from_env();
    let original = live.or(saved.owned_taskbar_original_auto_hide);
    release_taskbar_visuals(original)?;
    if original.is_some() {
        shell_state::update_in_env(|state| {
            state.owned_taskbar_original_auto_hide = None;
        })?;
        *live = None;
    }
    Ok(())
}

pub fn restore_desktop_icons_for_shutdown() -> Result<(), String> {
    #[cfg(windows)]
    icon_policy::release(None)?;
    Ok(())
}

pub(crate) fn reset_desktop_icons() -> Result<(), String> {
    #[cfg(windows)]
    {
        let status = read_desktop_icons_status();
        if status.managed_by.is_none() && status.shell_ready && !status.hidden && status.system_hidden == Some(false) {
            return icon_policy::show();
        }
    }
    restore_desktop_icons_for_shutdown()
}

pub fn restore_organizer_icons() -> Result<(), String> {
    #[cfg(windows)]
    icon_policy::release(Some(shell_state::IconHideSource::Organizer))?;
    Ok(())
}

pub fn hide_organizer_icons() -> Result<(), String> {
    #[cfg(windows)]
    icon_policy::hide(shell_state::IconHideSource::Organizer)?;
    Ok(())
}

pub(crate) fn set_organizer_icon_preference(hide: bool, running: bool) -> Result<(), String> {
    harbor_app_preferences::trial::require_daily()?;
    if running {
        if hide {
            hide_organizer_icons()?;
        } else {
            restore_organizer_icons()?;
        }
    }
    shell_state::update_in_env(|state| {
        state.organizer_hide_icons_on_open = hide;
        if running {
            state.organizer_hide_icons_on_restore = hide;
        }
    })?;
    Ok(())
}

fn should_restore_taskbar_on_shutdown(saved: &shell_state::ShellState) -> bool {
    saved.owned_taskbar_original_auto_hide.is_some()
}

fn should_restore_icons_on_shutdown(saved: &shell_state::ShellState) -> bool {
    saved.owned_desktop_icons_original_hidden == Some(false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TaskbarMode {
    System,
    AutoHide,
    Hidden,
    HiddenExpanded,
}

impl TaskbarMode {
    pub(crate) fn new(auto_hide: bool, fully_hidden: bool, release_space: bool) -> Self {
        match (fully_hidden, release_space, auto_hide) {
            (true, true, _) => Self::HiddenExpanded,
            (true, false, _) => Self::Hidden,
            (false, _, true) => Self::AutoHide,
            _ => Self::System,
        }
    }

    fn saved(state: &shell_state::ShellState) -> Self {
        if state.taskbar_enabled {
            Self::new(state.taskbar_auto_hide, state.taskbar_fully_hidden, state.taskbar_release_space)
        } else {
            Self::preferred(state.taskbar_preference)
        }
    }

    fn preferred(preference: shell_state::TaskbarPreference) -> Self {
        use shell_state::TaskbarVisibility;
        match preference.mode {
            TaskbarVisibility::System => Self::System,
            TaskbarVisibility::Auto => Self::AutoHide,
            TaskbarVisibility::Hidden if preference.expand == Some(true) => Self::HiddenExpanded,
            TaskbarVisibility::Hidden => Self::Hidden,
        }
    }

    fn fully_hidden(self) -> bool {
        matches!(self, Self::Hidden | Self::HiddenExpanded)
    }

    fn system_auto_hide(self, original: bool) -> bool {
        original || matches!(self, Self::AutoHide | Self::HiddenExpanded)
    }
}

pub fn apply_taskbar_policy(
    enabled: bool,
    effect: &str,
    auto_hide: bool,
    fully_hidden: bool,
) -> Result<TaskbarStatus, String> {
    apply_taskbar_mode(enabled, effect, TaskbarMode::new(auto_hide, fully_hidden, false))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WorkInsets {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

#[cfg(windows)]
impl WorkInsets {
    pub(crate) fn from_info(info: &windows_sys::Win32::Graphics::Gdi::MONITORINFO) -> Option<Self> {
        let screen = info.rcMonitor;
        let work = info.rcWork;
        if work.left >= work.right || work.top >= work.bottom
            || work.left < screen.left || work.top < screen.top
            || work.right > screen.right || work.bottom > screen.bottom
        {
            return None;
        }
        Some(Self {
            left: work.left.abs_diff(screen.left),
            top: work.top.abs_diff(screen.top),
            right: screen.right.abs_diff(work.right),
            bottom: screen.bottom.abs_diff(work.bottom),
        })
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarStatus {
    pub enabled: bool,
    pub effect: String,
    pub auto_hide: bool,
    pub fully_hidden: bool,
    pub release_space: bool,
    pub preference: shell_state::TaskbarPreference,
    pub system_auto_hide: Option<bool>,
    pub original_auto_hide: Option<bool>,
    pub system_visible: bool,
    pub taskbar_count: usize,
    pub primary_work_insets: Option<WorkInsets>,
    pub windows_build: u32,
}

impl TaskbarStatus {
    pub(crate) fn mode(&self) -> TaskbarMode {
        TaskbarMode::preferred(self.preference)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopIconsStatus {
    pub hidden: bool,
    pub system_hidden: Option<bool>,
    pub original_system_hidden: Option<bool>,
    pub organizer_hide_on_open: bool,
    pub organizer_hide_on_restore: bool,
    pub manual_hidden: bool,
    pub managed_by: Option<&'static str>,
    pub double_click_hide: bool,
    pub auto_hide_idle: bool,
    pub idle_seconds: u16,
    pub shell_ready: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopItem {
    pub name: String,
    pub path: String,
    pub category: String,
    pub extension: String,
    pub is_dir: bool,
    pub is_game: bool,
    pub size_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::{
        ffi::c_void,
        mem::{size_of, zeroed},
        ptr::null,
    };
    use windows_sys::Win32::{
        Foundation::{BOOL, HWND, LPARAM, WPARAM},
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        UI::{
            Input::KeyboardAndMouse::{
                keybd_event, KEYEVENTF_KEYUP, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE,
                VK_MEDIA_PREV_TRACK,
            },
            Shell::{
                SHAppBarMessage, SHGetSetSettings, ShellExecuteW, ABM_GETSTATE, ABM_SETSTATE,
                ABS_AUTOHIDE, APPBARDATA, SHELLSTATEA, SSF_HIDEICONS,
            },
            WindowsAndMessaging::{
                EnumChildWindows, EnumWindows, FindWindowExW, FindWindowW, GetClassNameW,
                GetParent, GetShellWindow, GetWindowThreadProcessId, IsChild, IsWindow, IsWindowVisible,
                SendMessageTimeoutW, ShowWindowAsync, SystemParametersInfoW, SMTO_ABORTIFHUNG,
                SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER,
                SW_HIDE, SW_SHOWNA, SW_SHOWNORMAL, WM_COMMAND,
            },
        },
    };

    const IDM_SHOWDESKTOPICONS: usize = 0x7402;
    const WCA_ACCENT_POLICY: i32 = 19;

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: i32,
        data: *mut c_void,
        size: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    unsafe fn window_class(hwnd: HWND) -> String {
        let mut buf = [0u16; 96];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }

    pub fn windows_build_number() -> u32 {
        #[repr(C)]
        struct RtlOsVersionInfoW {
            size: u32,
            major: u32,
            minor: u32,
            build: u32,
            platform: u32,
            csd: [u16; 128],
        }
        unsafe {
            let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
            if ntdll == 0 {
                return 0;
            }
            let Some(proc_addr) = GetProcAddress(ntdll, b"RtlGetVersion\0".as_ptr()) else {
                return 0;
            };
            let func: unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32 =
                std::mem::transmute(proc_addr);
            let mut info: RtlOsVersionInfoW = zeroed();
            info.size = size_of::<RtlOsVersionInfoW>() as u32;
            if func(&mut info) == 0 {
                info.build
            } else {
                0
            }
        }
    }

    pub(super) fn find_taskbar_windows() -> Vec<HWND> {
        #[cfg(test)]
        if let Some(windows) = taskbar_qa::windows() {
            return windows;
        }
        struct Collector {
            handles: Vec<HWND>,
            shell_pid: u32,
        }
        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let cls = window_class(hwnd);
            if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
                let col = &mut *(lparam as *mut Collector);
                let mut owner = 0;
                GetWindowThreadProcessId(hwnd, &mut owner);
                if owner == col.shell_pid {
                    col.handles.push(hwnd);
                }
            }
            1
        }
        let mut col = Collector {
            handles: Vec::new(),
            shell_pid: 0,
        };
        unsafe {
            GetWindowThreadProcessId(GetShellWindow(), &mut col.shell_pid);
            if col.shell_pid != 0 {
                EnumWindows(Some(enum_proc), (&mut col as *mut Collector) as LPARAM);
            }
        }
        col.handles
    }

    fn accent_for_effect(effect: &str) -> AccentPolicy {
        match effect {
            // Same flags=2 transparent gradient used by Lume on Windows 10/11 classic taskbar.
            "transparent" => AccentPolicy {
                accent_state: 2,
                accent_flags: 2,
                gradient_color: 0x0000_0000,
                animation_id: 0,
            },
            // Frosted blur behind with subtle cool dark glass tint (AABBGGRR).
            "blur" => AccentPolicy {
                accent_state: 3,
                accent_flags: 2,
                gradient_color: 0x441A_1410,
                animation_id: 0,
            },
            // Deep acrylic blur behind (AABBGGRR).
            "acrylic" => AccentPolicy {
                accent_state: 4,
                accent_flags: 2,
                gradient_color: 0x721E_1612,
                animation_id: 0,
            },
            _ => AccentPolicy {
                accent_state: 0,
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            },
        }
    }

    fn apply_taskbar_accent_handles(handles: &[HWND], effect: &str) -> Result<(), String> {
        unsafe {
            let user32 = GetModuleHandleW(wide("user32.dll").as_ptr());
            if user32 == 0 {
                return Err("无法访问 user32.dll".into());
            }
            let Some(proc_addr) =
                GetProcAddress(user32, b"SetWindowCompositionAttribute\0".as_ptr())
            else {
                return Err("当前系统不支持任务栏透明材质接口".into());
            };
            let set_attr: SetWindowCompositionAttributeFn = std::mem::transmute(proc_addr);
            let mut policy = accent_for_effect(effect);
            let mut data = WindowCompositionAttribData {
                attrib: WCA_ACCENT_POLICY,
                data: (&mut policy as *mut AccentPolicy).cast(),
                size: size_of::<AccentPolicy>(),
            };
            for &hwnd in handles {
                if IsWindow(hwnd) != 0 {
                    let _ = set_attr(hwnd, &mut data);
                }
            }
            Ok(())
        }
    }

    unsafe fn primary_taskbar() -> Option<HWND> {
        #[cfg(test)]
        if let Some(windows) = taskbar_qa::windows() {
            return windows.first().copied();
        }
        let primary = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        let shell_pid = window_pid(GetShellWindow());
        (shell_pid != 0 && window_pid(primary) == shell_pid).then_some(primary)
    }

    unsafe fn app_bar(message: u32, data: &mut APPBARDATA) -> usize {
        #[cfg(test)]
        if let Some(result) = taskbar_qa::message(message, data) {
            return result;
        }
        SHAppBarMessage(message, data)
    }

    fn read_system_taskbar_auto_hide() -> Option<bool> {
        unsafe {
            let primary = primary_taskbar()?;
            let mut abd: APPBARDATA = zeroed();
            abd.cbSize = size_of::<APPBARDATA>() as u32;
            abd.hWnd = primary;
            let state = app_bar(ABM_GETSTATE, &mut abd);
            (IsWindow(primary) != 0).then_some(state & (ABS_AUTOHIDE as usize) != 0)
        }
    }

    pub fn set_system_taskbar_auto_hide(enable: bool) -> Result<(), String> {
        harbor_app_preferences::trial::require_daily()?;
        unsafe {
            let primary = primary_taskbar().ok_or("未找到 Windows 系统任务栏")?;
            let mut abd: APPBARDATA = zeroed();
            abd.cbSize = size_of::<APPBARDATA>() as u32;
            abd.hWnd = primary;
            let current = app_bar(ABM_GETSTATE, &mut abd);
            let next = if enable {
                current | (ABS_AUTOHIDE as usize)
            } else {
                current & !(ABS_AUTOHIDE as usize)
            };
            if next != current {
                abd.lParam = next as isize;
                app_bar(ABM_SETSTATE, &mut abd);
            }
            Ok(())
        }
    }

    fn primary_work_insets() -> Option<WorkInsets> {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
        };
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if monitor == 0 || GetMonitorInfoW(monitor, &mut info) == 0 {
                return None;
            }
            WorkInsets::from_info(&info)
        }
    }

    pub fn read_taskbar_status() -> TaskbarStatus {
        let saved = shell_state::load_from_env();
        let handles = find_taskbar_windows();
        let system_visible = unsafe { primary_taskbar().is_some_and(|primary| IsWindowVisible(primary) != 0) };
        TaskbarStatus {
            enabled: saved.taskbar_enabled,
            effect: saved.taskbar_effect,
            auto_hide: saved.taskbar_auto_hide,
            fully_hidden: saved.taskbar_fully_hidden,
            release_space: saved.taskbar_release_space,
            preference: saved.taskbar_preference,
            system_auto_hide: read_system_taskbar_auto_hide(),
            original_auto_hide: saved.owned_taskbar_original_auto_hide,
            system_visible,
            taskbar_count: handles.len(),
            primary_work_insets: primary_work_insets(),
            windows_build: windows_build_number(),
        }
    }

    pub fn hidden_taskbar_rects() -> Vec<windows_sys::Win32::Foundation::RECT> {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
        if harbor_app_preferences::trial::active() {
            return Vec::new();
        }
        find_taskbar_windows().into_iter().filter_map(|hwnd| {
            if !taskbar_visibility::is_owned(hwnd) || taskbar_visibility::taskbar_needs_repair(hwnd) {
                return None;
            }
            let mut rect = unsafe { zeroed() };
            (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some(rect)
        }).collect()
    }

    pub(crate) fn apply_taskbar_mode(
        enabled: bool,
        effect: &str,
        mode: TaskbarMode,
    ) -> Result<TaskbarStatus, String> {
        harbor_app_preferences::trial::require_daily()?;
        let mut live = restore_lock(&TASKBAR_LOCK)?;
        if session::paused() {
            return Err("Windows 正在结束会话，已暂停任务栏设置".into());
        }
        let saved = shell_state::load_from_env();
        let clean_effect = match effect {
            "default" | "transparent" | "blur" | "acrylic" => effect,
            _ => "transparent",
        };
        let handles = find_taskbar_windows();
        if handles.is_empty() {
            return Err("未检测到 Windows 系统任务栏窗口".into());
        }

        let previous = live.or(saved.owned_taskbar_original_auto_hide);
        let original = previous
            .or_else(read_system_taskbar_auto_hide)
            .ok_or("无法读取 Windows 任务栏原有设置")?;
        if enabled && saved.owned_taskbar_original_auto_hide.is_none() {
            shell_state::update_in_env(|state| state.owned_taskbar_original_auto_hide = Some(original))?;
        }
        if enabled {
            *live = Some(original);
        }
        let verify_change = mode == TaskbarMode::HiddenExpanded || saved.taskbar_release_space;
        let apply = |enabled: bool, effect: &str, mode: TaskbarMode| {
            if !enabled {
                return release_taskbar_visuals(Some(original));
            }
            if mode.fully_hidden() {
                for &hwnd in &handles {
                    taskbar_visibility::remember(hwnd)?;
                }
            }
            let target = mode.system_auto_hide(original);
            set_system_taskbar_auto_hide(target)?;
            if mode.fully_hidden() {
                for &hwnd in &handles {
                    taskbar_visibility::hide(hwnd)?;
                }
            } else {
                taskbar_visibility::restore_all(&handles)?;
                apply_taskbar_accent_handles(&handles, effect)?;
            }
            if verify_change {
                verify_auto_hide(target, read_system_taskbar_auto_hide)?;
            }
            Ok(())
        };
        let result = apply(enabled, clean_effect, mode).and_then(|()| {
            shell_state::update_in_env(|state| {
                state.taskbar_enabled = enabled;
                state.taskbar_effect = clean_effect.to_string();
                state.taskbar_auto_hide = mode == TaskbarMode::AutoHide;
                state.taskbar_fully_hidden = mode.fully_hidden();
                state.taskbar_release_space = mode == TaskbarMode::HiddenExpanded;
                state.owned_taskbar_original_auto_hide = enabled.then_some(original);
            })
        });
        if let Err(error) = result {
            let rollback = if previous.is_some() {
                apply(saved.taskbar_enabled, &saved.taskbar_effect, TaskbarMode::saved(&saved))
            } else {
                release_taskbar_visuals(Some(original)).and_then(|()| {
                    shell_state::update_in_env(|state| state.owned_taskbar_original_auto_hide = None)?;
                    *live = None;
                    Ok(())
                })
            };
            if let Err(restore_error) = rollback {
                return Err(format!("{error}；恢复原任务栏时出错：{restore_error}"));
            }
            return Err(error);
        }
        *live = enabled.then_some(original);
        crate::bridge::reanchor_dock();
        Ok(read_taskbar_status())
    }

    pub(super) fn verify_auto_hide(original: bool, mut read: impl FnMut() -> Option<bool>) -> Result<(), String> {
        let mut matches = 0;
        for attempt in 0..=8 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            if read().ok_or("Windows 任务栏已退出，无法确认自动隐藏设置")? == original {
                matches += 1;
                if matches == 5 {
                    return Ok(());
                }
            } else {
                matches = 0;
            }
        }
        Err("Windows 尚未确认任务栏自动隐藏设置".into())
    }

    pub(super) fn release_taskbar_visuals(restore_auto_hide: Option<bool>) -> Result<(), String> {
        let mut handles = find_taskbar_windows();
        let Some(original) = restore_auto_hide else {
            handles.retain(|&hwnd| taskbar_visibility::is_owned(hwnd));
            return taskbar_visibility::restore_all(&handles);
        };
        if handles.is_empty() {
            return Err("未检测到 Windows 系统任务栏窗口".into());
        }
        let visibility = taskbar_visibility::restore_all(&handles);
        let _ = apply_taskbar_accent_handles(&handles, "default");
        set_system_taskbar_auto_hide(original)?;
        verify_auto_hide(original, read_system_taskbar_auto_hide)?;
        visibility
    }

    pub fn keep_taskbar_effect_alive() {
        if harbor_app_preferences::trial::active() || session::paused() {
            return;
        }
        let Ok(_guard) = TASKBAR_LOCK.try_lock() else { return };
        if session::paused() {
            return;
        }
        let saved = shell_state::load_from_env();
        if !saved.taskbar_enabled || saved.owned_taskbar_original_auto_hide.is_none() {
            return;
        }
        if saved.taskbar_fully_hidden {
            let handles = find_taskbar_windows();
            let new_primary = saved.taskbar_release_space
                && handles.iter().any(|&window| !taskbar_visibility::is_owned(window))
                && unsafe { primary_taskbar() }.is_some_and(|primary| {
                    handles.contains(&primary) && !taskbar_visibility::is_owned(primary)
                });
            if new_primary {
                let result = handles.iter().try_for_each(|&window| taskbar_visibility::remember(window))
                    .and_then(|()| set_system_taskbar_auto_hide(true))
                    .and_then(|()| verify_auto_hide(true, read_system_taskbar_auto_hide));
                if let Err(error) = result {
                    harbor_app_preferences::runtime_log::warn("taskbar", format!("重建后未能确认系统自动隐藏：{error}"));
                }
            }
            let mut repaired = new_primary;
            for hwnd in handles {
                let changed = !taskbar_visibility::is_owned(hwnd) || taskbar_visibility::taskbar_needs_repair(hwnd);
                if taskbar_visibility::hide(hwnd).is_ok() && changed {
                    repaired = true;
                }
            }
            if repaired {
                crate::bridge::reanchor_dock();
            }
            return;
        }
        if saved.taskbar_effect != "default" {
            let _ = apply_taskbar_accent_handles(&find_taskbar_windows(), &saved.taskbar_effect);
        }
    }

    pub(super) fn reset_target(original: Option<bool>, current: Option<bool>, show: bool) -> Option<bool> {
        if !show || current.is_none() {
            return original;
        }
        (original.is_some() || current == Some(true)).then_some(false)
    }

    pub fn reset_taskbar(show: bool) -> Result<TaskbarStatus, String> {
        harbor_app_preferences::trial::require_daily()?;
        let mut live = restore_lock(&TASKBAR_LOCK)?;
        let original = live.or(shell_state::load_from_env().owned_taskbar_original_auto_hide);
        let target = reset_target(original, read_system_taskbar_auto_hide(), show);
        shell_state::update_in_env(|state| {
            state.taskbar_enabled = false;
            if show {
                state.taskbar_effect = "default".into();
                state.taskbar_preference = Default::default();
            }
            state.taskbar_auto_hide = false;
            state.taskbar_fully_hidden = false;
            state.taskbar_release_space = false;
            state.owned_taskbar_original_auto_hide = target;
        })?;
        *live = target;
        release_taskbar_visuals(target)?;
        crate::bridge::reanchor_dock();
        if show {
            if let Some(primary) = unsafe { primary_taskbar() } {
                taskbar_visibility::ensure_visible(primary)?;
                if target.is_none() {
                    verify_auto_hide(false, read_system_taskbar_auto_hide)?;
                }
            }
        }
        if target.is_some() {
            shell_state::update_in_env(|state| state.owned_taskbar_original_auto_hide = None)?;
            *live = None;
        }
        Ok(read_taskbar_status())
    }

    unsafe fn window_pid(window: HWND) -> u32 {
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        pid
    }

    unsafe fn desktop_pair(host: HWND, shell_pid: u32) -> Option<(HWND, HWND)> {
        unsafe extern "system" fn find_list(child: HWND, data: LPARAM) -> BOOL {
            if window_class(child) == "SysListView32" {
                *(data as *mut HWND) = child;
                return 0;
            }
            1
        }
        let pid = window_pid(host);
        if pid == 0 || (shell_pid != 0 && pid != shell_pid) {
            return None;
        }
        let view = FindWindowExW(host, 0, wide("SHELLDLL_DefView").as_ptr(), null());
        if view == 0 || window_pid(view) != pid {
            return None;
        }
        let mut list = FindWindowExW(view, 0, wide("SysListView32").as_ptr(), null());
        if list == 0 {
            EnumChildWindows(view, Some(find_list), (&mut list as *mut HWND) as LPARAM);
        }
        (list != 0 && window_pid(list) == pid && IsChild(view, list) != 0).then_some((view, list))
    }

    pub(super) fn find_desktop_shell_handles() -> Option<(HWND, HWND)> {
        struct Found {
            shell_pid: u32,
            pair: Option<(HWND, HWND)>,
        }
        unsafe extern "system" fn enum_worker(hwnd: HWND, lparam: LPARAM) -> BOOL {
            if window_class(hwnd) == "WorkerW" {
                let found = &mut *(lparam as *mut Found);
                found.pair = desktop_pair(hwnd, found.shell_pid);
                if found.pair.is_some() {
                    return 0;
                }
            }
            1
        }
        unsafe {
            let shell_pid = window_pid(GetShellWindow());
            let progman = FindWindowW(wide("Progman").as_ptr(), null());
            if let Some(pair) = desktop_pair(progman, shell_pid) {
                return Some(pair);
            }
            let mut found = Found { shell_pid, pair: None };
            EnumWindows(Some(enum_worker), (&mut found as *mut Found) as LPARAM);
            found.pair
        }
    }

    pub(super) fn registered_shell() -> bool {
        unsafe { GetShellWindow() != 0 }
    }

    pub(super) fn system_icons_hidden() -> Option<bool> {
        use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        unsafe {
            if !registered_shell() {
                return None;
            }
            let mut value = 0u32;
            let mut size = size_of::<u32>() as u32;
            let stored = match RegGetValueW(
                HKEY_CURRENT_USER,
                windows_sys::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
                windows_sys::core::w!("HideIcons"), RRF_RT_REG_DWORD, std::ptr::null_mut(),
                (&mut value as *mut u32).cast(), &mut size,
            ) {
                ERROR_SUCCESS => value != 0,
                ERROR_FILE_NOT_FOUND => false,
                _ => return None,
            };
            let mut shell: SHELLSTATEA = zeroed();
            SHGetSetSettings(&mut shell, SSF_HIDEICONS, 0);
            Some(hidden_preference(stored, shell._bitfield1))
        }
    }

    pub(super) fn hidden_preference(stored: bool, shell_flags: i32) -> bool {
        const SHELL_STATE_HIDE_ICONS: i32 = 1 << 12;
        stored || shell_flags & SHELL_STATE_HIDE_ICONS != 0
    }

    pub(super) fn ensure_visible_setting(
        mut read: impl FnMut() -> Option<bool>,
        write: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if !read().ok_or("无法读取 Windows 桌面图标设置，稍后重试")? {
            return Ok(());
        }
        write()?;
        for _ in 0..10 {
            if read() == Some(false) {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err("Windows 仍保存着隐藏桌面图标的设置，请在桌面右键菜单的「查看」中勾选「显示桌面图标」".into())
    }

    fn show_system_icons(view: HWND, list: HWND) -> Result<(), String> {
        ensure_visible_setting(system_icons_hidden, || {
            if !registered_shell() || find_desktop_shell_handles() != Some((view, list))
                || unsafe { window_pid(view) != window_pid(GetShellWindow()) }
            {
                return Err("Explorer 桌面已切换，稍后重试恢复图标".into());
            }
            unsafe {
                let mut visible: SHELLSTATEA = zeroed();
                SHGetSetSettings(&mut visible, SSF_HIDEICONS, 1);
            }
            Ok(())
        })
    }

    fn restore_icon_view(view: HWND, list: HWND) -> Result<(), String> {
        use harbor_desktop_icon_visibility::shell::{NativeShell, ViewError};
        use std::time::{Duration, Instant};
        if !registered_shell() || find_desktop_shell_handles() != Some((view, list)) {
            return Err("桌面正在切换，无法确认 Explorer 图标设置".into());
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let deadline = Instant::now() + Duration::from_millis(450);
        std::thread::Builder::new().name("harbor-icon-view".into()).spawn(move || {
            let result = NativeShell::show_desktop_icons(view as u64, deadline);
            let _ = sender.send(result);
        }).map_err(|error| error.to_string())?;
        match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(true)) => harbor_app_preferences::runtime_log::info("desktop-icons", "已清除并复核 Explorer 桌面视图的隐藏标记"),
            Ok(Ok(false)) => {}
            Ok(Err(ViewError::Unavailable(error))) => harbor_app_preferences::runtime_log::warn(
                "desktop-icons", format!("Explorer 视图不可读，改用窗口和系统设置双重确认：{error}")
            ),
            Ok(Err(ViewError::NotRestored(error))) => return Err(error),
            Err(_) => return Err("Explorer 桌面视图响应超时".into()),
        }
        Ok(())
    }

    pub fn read_desktop_icons_status() -> DesktopIconsStatus {
        let saved = shell_state::load_from_env();
        let (shell_ready, hidden) = match find_desktop_shell_handles() {
            Some((_, listview)) => (true, unsafe { IsWindowVisible(listview) == 0 }),
            None => (false, false),
        };
        DesktopIconsStatus {
            hidden,
            system_hidden: system_icons_hidden(),
            original_system_hidden: saved.owned_desktop_icons_system_hidden,
            organizer_hide_on_open: saved.organizer_hide_icons_on_open,
            organizer_hide_on_restore: saved.organizer_hide_icons_on_restore,
            manual_hidden: saved.desktop_icons_manual_hidden,
            managed_by: should_restore_icons_on_shutdown(&saved).then_some(match saved.desktop_icons_hide_source {
                shell_state::IconHideSource::Manual => "manual",
                shell_state::IconHideSource::Organizer => "organizer",
                shell_state::IconHideSource::Idle { .. } => "idle",
            }),
            double_click_hide: saved.desktop_icons_double_click,
            auto_hide_idle: saved.desktop_icons_auto_hide,
            idle_seconds: saved.desktop_icons_idle_seconds,
            shell_ready,
        }
    }

    pub fn set_desktop_icons_hidden(hide: bool) -> Result<DesktopIconsStatus, String> {
        if hide {
            icon_policy::hide(shell_state::IconHideSource::Manual)?;
        } else {
            icon_policy::show()?;
        }
        Ok(read_desktop_icons_status())
    }

    fn confirm_icons(view: HWND, list: HWND, hide: bool) -> Result<bool, String> {
        use std::time::Duration;
        for _ in 0..20 {
            if unsafe { IsWindow(list) == 0 || IsChild(view, list) == 0 } {
                return Err("Explorer 正在重建桌面图标窗口".into());
            }
            if unsafe { IsWindowVisible(list) == 0 } == hide {
                if !hide {
                    std::thread::sleep(Duration::from_millis(90));
                }
                if find_desktop_shell_handles() == Some((view, list))
                    && unsafe { IsWindowVisible(list) == 0 } == hide
                {
                    return Ok(true);
                }
                return Err("Explorer 桌面图标状态尚未稳定".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(false)
    }

    pub(super) fn change_icons(view: HWND, list: HWND, hide: bool, sync_system: bool, sync_view: bool) -> Result<(), String> {
        use std::sync::atomic::{AtomicIsize, Ordering};
        static LAST_TOGGLE: AtomicIsize = AtomicIsize::new(0);
        let view_result = if !hide && sync_system && sync_view {
            restore_icon_view(view, list).inspect_err(|error| {
                harbor_app_preferences::runtime_log::error("desktop-icons", format!("视图复核失败：{error}"));
            })
        } else {
            Ok(())
        };
        if find_desktop_shell_handles() != Some((view, list)) {
            return Err("Explorer 正在重建桌面图标窗口".into());
        }
        if unsafe { IsWindowVisible(list) == 0 } != hide {
            unsafe { ShowWindowAsync(list, if hide { SW_HIDE } else { SW_SHOWNA }); }
        }
        if !hide && sync_system {
            show_system_icons(view, list)?;
        }
        if confirm_icons(view, list, hide)? {
            if !hide && sync_system && system_icons_hidden() != Some(false) {
                return Err("无法确认 Windows 已保存显示图标的设置，稍后重试".into());
            }
            LAST_TOGGLE.store(0, Ordering::Release);
            return view_result;
        }
        if !hide && find_desktop_shell_handles() == Some((view, list))
            && unsafe { IsWindowVisible(GetParent(list)) != 0 && IsWindowVisible(list) == 0 }
            && (sync_system || !registered_shell())
            && LAST_TOGGLE.swap(list, Ordering::AcqRel) != list
        {
            let mut result = 0;
            unsafe {
                SendMessageTimeoutW(view, WM_COMMAND, IDM_SHOWDESKTOPICONS as WPARAM,
                    0, SMTO_ABORTIFHUNG, 200, &mut result);
            }
            if sync_system {
                show_system_icons(view, list)?;
            }
            if confirm_icons(view, list, false)? && (!sync_system || system_icons_hidden() == Some(false)) {
                LAST_TOGGLE.store(0, Ordering::Release);
                harbor_app_preferences::runtime_log::info("desktop-icons", "通过 Explorer 显示命令恢复图标并确认可见");
                return if sync_view && sync_system { restore_icon_view(view, list) } else { Ok(()) };
            }
        }
        Err("未能确认 Explorer 桌面图标显隐状态".into())
    }

    pub fn current_system_wallpaper() -> String {
        let mut buf = [0u16; 1024];
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETDESKWALLPAPER,
                buf.len() as u32,
                buf.as_mut_ptr().cast(),
                0,
            )
        };
        if ok == 0 {
            return String::new();
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    pub fn apply_wallpaper_file(path: &str) -> Result<String, String> {
        harbor_app_preferences::trial::require_daily()?;
        let p = Path::new(path);
        if !p.exists() || !p.is_file() {
            return Err(format!("壁纸文件不存在：{path}"));
        }
        let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let cleaned = abs
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_string();
        let w = wide(&cleaned);
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                w.as_ptr() as *mut c_void,
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        };
        if ok == 0 {
            return Err("应用系统壁纸失败，请确认图片格式受 Windows 支持".into());
        }
        Ok(cleaned)
    }

    #[repr(C)]
    #[allow(non_snake_case)]
    struct OpenFileNameW {
        lStructSize: u32,
        hwndOwner: HWND,
        hInstance: isize,
        lpstrFilter: *const u16,
        lpstrCustomFilter: *mut u16,
        nMaxCustFilter: u32,
        nFilterIndex: u32,
        lpstrFile: *mut u16,
        nMaxFile: u32,
        lpstrFileTitle: *mut u16,
        nMaxFileTitle: u32,
        lpstrInitialDir: *const u16,
        lpstrTitle: *const u16,
        Flags: u32,
        nFileOffset: u16,
        nFileExtension: u16,
        lpstrDefExt: *const u16,
        lCustData: LPARAM,
        lpfnHook: usize,
        lpTemplateName: *const u16,
        pvReserved: *mut c_void,
        dwReserved: u32,
        FlagsEx: u32,
    }

    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> BOOL;
    }

    pub fn pick_wallpaper_file_dialog() -> Result<Option<String>, String> {
        let filter: Vec<u16> = "所有壁纸文件 (*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.gif;*.mp4;*.webm;*.mkv;*.mov)\0*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.gif;*.mp4;*.webm;*.mkv;*.mov\0动态壁纸 (*.mp4;*.webm;*.mkv;*.mov;*.m4v;*.gif)\0*.mp4;*.webm;*.mkv;*.mov;*.m4v;*.gif\0静态图片 (*.jpg;*.jpeg;*.png;*.webp;*.bmp)\0*.jpg;*.jpeg;*.png;*.webp;*.bmp\0所有文件 (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        pick_data_file(&filter, "选择桌面壁纸（支持图片 / GIF / MP4 / WebM / MKV / MOV）")
    }

    pub fn pick_backup_file_dialog() -> Result<Option<String>, String> {
        let filter: Vec<u16> = "HarborDock (*.hdbak)\0*.hdbak\0\0".encode_utf16().collect();
        pick_data_file(&filter, "HarborDock · 选择本地备份 / Select a backup")
    }

    fn pick_data_file(filter: &[u16], label: &str) -> Result<Option<String>, String> {
        let title = wide(label);
        let mut file_buf = vec![0u16; 4096];
        let mut ofn: OpenFileNameW = unsafe { zeroed() };
        ofn.lStructSize = size_of::<OpenFileNameW>() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.nFilterIndex = 1;
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = 0x1000 | 0x0800 | 0x0008;
        let ok = unsafe { GetOpenFileNameW(&mut ofn) };
        if ok == 0 {
            return Ok(None);
        }
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        let chosen = String::from_utf16_lossy(&file_buf[..end]);
        if chosen.trim().is_empty() {
            Ok(None)
        } else {
            Ok(Some(chosen))
        }
    }

    pub fn load_wallpaper_thumbnail_data_url(
        path: &str,
        max_w: i32,
        max_h: i32,
    ) -> Result<String, String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::SIZE;
        use windows::Win32::Graphics::Gdi::{
            DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        };
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Shell::{
            IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY,
        };

        let p = Path::new(path);
        if !p.exists() || !p.is_file() {
            return Err("壁纸文件不存在".into());
        }
        let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let cleaned = abs
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_string();
        let path_w = wide(&cleaned);

        let com_init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        struct ComDrop(bool);
        impl Drop for ComDrop {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let _guard = ComDrop(com_init);

        let factory: IShellItemImageFactory =
            unsafe { SHCreateItemFromParsingName(PCWSTR(path_w.as_ptr()), None) }
                .map_err(|e| format!("无法读取文件缩略图项：{e}"))?;
        let sz = SIZE {
            cx: max_w.clamp(96, 512),
            cy: max_h.clamp(64, 320),
        };
        let hbmp = unsafe {
            factory.GetImage(sz, SIIGBF_THUMBNAILONLY)
        }
        .map_err(|e| format!("生成缩略图失败：{e}"))?;

        let mut bm = BITMAP::default();
        let got = unsafe {
            GetObjectW(
                hbmp.into(),
                size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut c_void),
            )
        };
        if got == 0 || !(1..=512).contains(&bm.bmWidth) || !(1..=512).contains(&bm.bmHeight) {
            unsafe {
                let _ = DeleteObject(hbmp.into());
            }
            return Err("缩略图位图尺寸无效".into());
        }
        let w = bm.bmWidth as usize;
        let h = bm.bmHeight as usize;
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bm.bmWidth,
                biHeight: -bm.bmHeight,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; w * h * 4];
        let hdc = unsafe { GetDC(None) };
        let lines = unsafe {
            GetDIBits(
                hdc,
                hbmp,
                0,
                bm.bmHeight as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        unsafe {
            let _ = ReleaseDC(None, hdc);
            let _ = DeleteObject(hbmp.into());
        }
        if lines == 0 {
            return Err("提取缩略图像素失败".into());
        }
        let mut rgba = bgra;
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let png = crate::apps::encode_rgba_png(w as u32, h as u32, &rgba);
        Ok(format!(
            "data:image/png;base64,{}",
            crate::apps::base64_encode(&png)
        ))
    }

    pub fn send_media_key(action: &str) -> Result<(), String> {
        let vk = match action {
            "playpause" | "toggle" => VK_MEDIA_PLAY_PAUSE as u8,
            "next" => VK_MEDIA_NEXT_TRACK as u8,
            "prev" | "previous" => VK_MEDIA_PREV_TRACK as u8,
            _ => return Err(format!("未知媒体控制指令：{action}")),
        };
        unsafe {
            keybd_event(vk, 0, 0, 0);
            keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
        }
        Ok(())
    }

    pub fn open_shell_uri_or_path(target: &str) -> Result<(), String> {
        let op = wide("open");
        let file = wide(target);
        let rc = unsafe {
            ShellExecuteW(0, op.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL)
        };
        if rc <= 32 {
            Err(format!("无法打开目标：{target}"))
        } else {
            Ok(())
        }
    }

    pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
        let op = wide("open");
        let explorer = wide("explorer.exe");
        let args = wide(&format!("/select,\"{path}\""));
        let rc = unsafe {
            ShellExecuteW(
                0,
                op.as_ptr(),
                explorer.as_ptr(),
                args.as_ptr(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        if rc <= 32 {
            Err(format!("无法在资源管理器定位：{path}"))
        } else {
            Ok(())
        }
    }
}

#[cfg(not(windows))]
mod win_impl {
    use super::*;

    pub fn read_taskbar_status() -> TaskbarStatus {
        let saved = shell_state::load_from_env();
        TaskbarStatus {
            enabled: saved.taskbar_enabled,
            effect: saved.taskbar_effect,
            auto_hide: saved.taskbar_auto_hide,
            fully_hidden: saved.taskbar_fully_hidden,
            release_space: saved.taskbar_release_space,
            preference: saved.taskbar_preference,
            system_auto_hide: None,
            original_auto_hide: None,
            system_visible: false,
            taskbar_count: 0,
            primary_work_insets: None,
            windows_build: 0,
        }
    }

    pub(crate) fn apply_taskbar_mode(
        enabled: bool,
        effect: &str,
        mode: TaskbarMode,
    ) -> Result<TaskbarStatus, String> {
        let _ = (enabled, effect, mode);
        Err("仅支持 Windows".into())
    }

    pub fn keep_taskbar_effect_alive() {}

    pub fn reset_taskbar(_show: bool) -> Result<TaskbarStatus, String> {
        Err("仅支持 Windows".into())
    }

    pub(super) fn release_taskbar_visuals(_restore_auto_hide: Option<bool>) -> Result<(), String> {
        Err("仅支持 Windows".into())
    }

    pub fn read_desktop_icons_status() -> DesktopIconsStatus {
        DesktopIconsStatus {
            hidden: false,
            system_hidden: None,
            original_system_hidden: None,
            organizer_hide_on_open: false,
            organizer_hide_on_restore: false,
            manual_hidden: false,
            managed_by: None,
            double_click_hide: false,
            auto_hide_idle: false,
            idle_seconds: 15,
            shell_ready: false,
        }
    }

    pub fn set_desktop_icons_hidden(_hide: bool) -> Result<DesktopIconsStatus, String> {
        Err("仅支持 Windows".into())
    }

    pub fn current_system_wallpaper() -> String {
        String::new()
    }

    pub fn apply_wallpaper_file(_path: &str) -> Result<String, String> {
        Err("仅支持 Windows".into())
    }

    pub fn pick_wallpaper_file_dialog() -> Result<Option<String>, String> {
        Err("仅支持 Windows".into())
    }

    pub fn pick_backup_file_dialog() -> Result<Option<String>, String> {
        Err("仅支持 Windows".into())
    }

    pub fn load_wallpaper_thumbnail_data_url(
        _path: &str,
        _max_w: i32,
        _max_h: i32,
    ) -> Result<String, String> {
        Err("仅支持 Windows".into())
    }

    pub fn send_media_key(_action: &str) -> Result<(), String> {
        Err("仅支持 Windows".into())
    }

    pub fn open_shell_uri_or_path(_target: &str) -> Result<(), String> {
        Err("仅支持 Windows".into())
    }

    pub fn reveal_in_explorer(_path: &str) -> Result<(), String> {
        Err("仅支持 Windows".into())
    }
}

pub use win_impl::{
    apply_wallpaper_file, current_system_wallpaper,
    keep_taskbar_effect_alive, load_wallpaper_thumbnail_data_url, open_shell_uri_or_path,
    pick_backup_file_dialog, pick_wallpaper_file_dialog, read_desktop_icons_status, read_taskbar_status,
    reset_taskbar, reveal_in_explorer, send_media_key, set_desktop_icons_hidden,
};
pub(crate) use win_impl::apply_taskbar_mode;
use win_impl::release_taskbar_visuals;

pub fn toggle_desktop_icons() -> Result<DesktopIconsStatus, String> {
    let cur = read_desktop_icons_status();
    set_desktop_icons_hidden(!cur.hidden)
}

pub fn save_desktop_icons_prefs(
    double_click_hide: Option<bool>,
    auto_hide_idle: Option<bool>,
    idle_seconds: Option<u16>,
) -> Result<DesktopIconsStatus, String> {
    harbor_app_preferences::trial::require_daily()?;
    shell_state::update_in_env(|s| {
        if let Some(v) = double_click_hide {
            s.desktop_icons_double_click = v;
        }
        if let Some(v) = auto_hide_idle {
            s.desktop_icons_auto_hide = v;
        }
        if let Some(v) = idle_seconds {
            s.desktop_icons_idle_seconds = v.clamp(3, 60);
        }
    })?;
    Ok(read_desktop_icons_status())
}

pub fn trigger_system_snip() -> Result<(), String> {
    open_shell_uri_or_path("ms-screenclip:")
}

pub fn apply_builtin_scene_wallpaper(
    wallpaper_dir: &Path,
    scene_id: &str,
    palette: [[u8; 3]; 3],
) -> Result<String, String> {
    std::fs::create_dir_all(wallpaper_dir)
        .map_err(|e| format!("无法创建壁纸目录：{e}"))?;
    let safe_id: String = scene_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let out_path = wallpaper_dir.join(format!("harbor-scene-{safe_id}.bmp"));
    write_gradient_bmp(&out_path, 1920, 1080, palette)?;
    crate::static_wallpaper::set_system(&out_path.display().to_string())
}

fn write_gradient_bmp(
    path: &Path,
    width: u32,
    height: u32,
    palette: [[u8; 3]; 3],
) -> Result<(), String> {
    let row_bytes = (width as usize * 3 + 3) & !3;
    let img_size = row_bytes * height as usize;
    let file_size = 54 + img_size;
    let mut buf = Vec::with_capacity(file_size);

    buf.extend_from_slice(b"BM");
    buf.extend_from_slice(&(file_size as u32).to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&54u32.to_le_bytes());
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(width as i32).to_le_bytes());
    buf.extend_from_slice(&(height as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&24u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&(img_size as u32).to_le_bytes());
    buf.extend_from_slice(&2835i32.to_le_bytes());
    buf.extend_from_slice(&2835i32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    let c0 = [
        palette[0][0] as f32,
        palette[0][1] as f32,
        palette[0][2] as f32,
    ];
    let c1 = [
        palette[1][0] as f32,
        palette[1][1] as f32,
        palette[1][2] as f32,
    ];
    let c2 = [
        palette[2][0] as f32,
        palette[2][1] as f32,
        palette[2][2] as f32,
    ];
    let wf = (width.saturating_sub(1)).max(1) as f32;
    let hf = (height.saturating_sub(1)).max(1) as f32;
    let pad = row_bytes - width as usize * 3;

    for row in 0..height {
        let y = 1.0 - (row as f32 / hf);
        for col in 0..width {
            let x = col as f32 / wf;
            let diag = (x * 0.62 + y * 0.38).clamp(0.0, 1.0);
            let glow_dx = x - 0.72;
            let glow_dy = y - 0.28;
            let glow = (-((glow_dx * glow_dx + glow_dy * glow_dy) * 4.2)).exp() * 0.48;
            let r = (c0[0] * (1.0 - diag) + c1[0] * diag) * (1.0 - glow) + c2[0] * glow;
            let g = (c0[1] * (1.0 - diag) + c1[1] * diag) * (1.0 - glow) + c2[1] * glow;
            let b = (c0[2] * (1.0 - diag) + c1[2] * diag) * (1.0 - glow) + c2[2] * glow;
            buf.push(b.clamp(0.0, 255.0) as u8);
            buf.push(g.clamp(0.0, 255.0) as u8);
            buf.push(r.clamp(0.0, 255.0) as u8);
        }
        for _ in 0..pad {
            buf.push(0);
        }
    }

    std::fs::write(path, &buf).map_err(|e| format!("生成场景壁纸失败：{e}"))
}

pub fn scan_desktop_items() -> Vec<DesktopItem> {
    classified_items(organizer::desktop_paths().into_values().filter_map(with_metadata), true)
}

fn with_metadata(path: PathBuf) -> Option<(PathBuf, std::fs::Metadata)> {
    let metadata = path.metadata().ok()?;
    Some((path, metadata))
}

fn classified_items(entries: impl Iterator<Item = (PathBuf, std::fs::Metadata)>, detect_games: bool) -> Vec<DesktopItem> {
    let mut items: Vec<_> = entries
        .filter_map(|(path, metadata)| read_desktop_item(&path, &metadata, detect_games))
        .collect();
    items.sort_by_cached_key(|item| (item.category.clone(), item.name.to_lowercase()));
    items
}

pub fn desktop_item_from_path(raw: &str) -> Option<DesktopItem> {
    let path = Path::new(raw);
    desktop_item_with_icon(path, &path.metadata().ok()?)
}

fn desktop_item_with_icon(path: &Path, metadata: &std::fs::Metadata) -> Option<DesktopItem> {
    let mut item = read_desktop_item(path, metadata, false)?;
    item.icon = crate::apps::file_icon_for_metadata(path, metadata);
    Some(item)
}

fn read_desktop_item(path: &Path, meta: &std::fs::Metadata, detect_games: bool) -> Option<DesktopItem> {
    let raw_name = path.file_name()?.to_string_lossy().to_string();
    let is_dir = meta.is_dir();
    let size_bytes = meta.len();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let display_name = if ext == "lnk" || ext == "url" {
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&raw_name)
            .to_string()
    } else {
        raw_name
    };
    let category = if is_dir {
        "folders"
    } else {
        match ext.as_str() {
            "lnk" | "url" | "exe" | "bat" | "cmd" | "appref-ms" => "apps",
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "mp4" | "mkv" | "mov"
            | "mp3" | "flac" | "wav" => "media",
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv"
            | "json" | "zip" | "rar" | "7z" => "docs",
            _ => "other",
        }
    };
    Some(DesktopItem {
        name: display_name,
        path: path.display().to_string(),
        category: category.to_string(),
        is_game: detect_games && category == "apps" && organizer::game_shortcut(path, &ext),
        extension: ext,
        is_dir,
        size_bytes,
        icon: None,
    })
}

pub fn build_auto_organizer_boxes() -> Vec<crate::widget_store::OrganizerBox> {
    let mut boxes = organizer_boxes_for(scan_desktop_items());
    if boxes.is_empty() {
        boxes.push(crate::widget_store::OrganizerBox::default());
    }
    boxes
}

fn organizer_boxes_for(items: Vec<DesktopItem>) -> Vec<crate::widget_store::OrganizerBox> {
    let mut apps = Vec::new();
    let mut games = Vec::new();
    let mut docs = Vec::new();
    let mut media = Vec::new();
    let mut folders = Vec::new();
    for it in items {
        match it.category.as_str() {
            "apps" if it.is_game => games.push(it.path),
            "apps" => apps.push(it.path),
            "docs" => docs.push(it.path),
            "media" => media.push(it.path),
            _ => folders.push(it.path),
        }
    }
    let defs = [
        ("box-apps", "常用应用", "apps", "#38bdf8", apps),
        ("box-games", "游戏", "games", "#fb7185", games),
        ("box-docs", "文档与资料", "docs", "#34d399", docs),
        ("box-media", "图片与媒体", "media", "#a78bfa", media),
        ("box-folders", "文件夹与其他", "folders", "#f59e0b", folders),
    ];
    let mut boxes = Vec::new();
    for (id, title, cat, accent, paths) in defs {
        if !paths.is_empty() {
            boxes.push(crate::widget_store::OrganizerBox {
                id: id.to_string(),
                title: title.to_string(),
                category: cat.to_string(),
                accent: accent.to_string(),
                paths,
                view_mode: "icons".to_string(),
                collapsed: false,
                expanded_height: None,
            });
        }
    }
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_24bit_bmp_header() {
        let dir = std::env::temp_dir().join(format!(
            "harbor-studio-bmp-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("test.bmp");
        write_gradient_bmp(&file, 16, 12, [[16, 24, 48], [32, 82, 160], [100, 190, 255]])
            .unwrap();
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(&bytes[0..2], b"BM");
        assert_eq!(bytes.len(), 54 + 16 * 3 * 12);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shutdown_restore_only_touches_harbor_owned_shell_state() {
        let mut state = shell_state::ShellState::default();
        assert!(!should_restore_taskbar_on_shutdown(&state));
        assert!(!should_restore_icons_on_shutdown(&state));
        state.taskbar_enabled = true;
        state.taskbar_fully_hidden = true;
        assert!(!should_restore_taskbar_on_shutdown(&state));

        state.owned_desktop_icons_original_hidden = Some(true);
        assert!(!should_restore_icons_on_shutdown(&state));

        state.owned_desktop_icons_original_hidden = Some(false);
        assert!(should_restore_icons_on_shutdown(&state));

        state.owned_taskbar_original_auto_hide = Some(true);
        assert!(should_restore_taskbar_on_shutdown(&state));
    }

    #[cfg(windows)]
    #[test]
    fn icon_setting_requires_a_confirmed_read_and_only_writes_if_hidden() {
        assert!(win_impl::hidden_preference(false, 1 << 12));
        assert!(win_impl::hidden_preference(true, 0));
        assert!(!win_impl::hidden_preference(false, (1 << 13) | 1));
        let never_write = || panic!("unexpected settings change");
        win_impl::ensure_visible_setting(|| Some(false), never_write).unwrap();
        assert!(win_impl::ensure_visible_setting(|| None, never_write).is_err());
        let mut states = [Some(true), None, Some(true), Some(false)].into_iter();
        let mut written = false;
        win_impl::ensure_visible_setting(|| states.next().unwrap(), || {
            written = true;
            Ok(())
        }).unwrap();
        assert!(written && states.len() == 0);
        assert!(win_impl::ensure_visible_setting(|| Some(true), || Ok(())).is_err());
        assert!(win_impl::ensure_visible_setting(|| Some(true), || Err("desktop replaced".into())).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn work_insets_follow_monitor_coordinates_and_reject_invalid_areas() {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::MONITORINFO;
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.rcMonitor = RECT { left: -1920, top: -200, right: 0, bottom: 880 };
        info.rcWork = RECT { left: -1908, top: -165, right: -8, bottom: 832 };
        assert_eq!(WorkInsets::from_info(&info), Some(WorkInsets { left: 12, top: 35, right: 8, bottom: 48 }));
        info.rcWork = info.rcMonitor;
        assert_eq!(WorkInsets::from_info(&info), Some(WorkInsets { left: 0, top: 0, right: 0, bottom: 0 }));
        info.rcWork.right = 1;
        assert!(WorkInsets::from_info(&info).is_none());
        info.rcWork = info.rcMonitor;
        info.rcWork.bottom = info.rcWork.top;
        assert!(WorkInsets::from_info(&info).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn taskbar_reopen_selects_the_previous_mode_after_sanitizing_inactive_settings() {
        for mode in [TaskbarMode::Hidden, TaskbarMode::HiddenExpanded, TaskbarMode::AutoHide, TaskbarMode::System] {
            let active = shell_state::ShellState {
                taskbar_enabled: true,
                taskbar_auto_hide: mode == TaskbarMode::AutoHide,
                taskbar_fully_hidden: mode.fully_hidden(),
                taskbar_release_space: mode == TaskbarMode::HiddenExpanded,
                ..Default::default()
            }.sanitized();
            let off = shell_state::ShellState { taskbar_enabled: false, ..active }.sanitized();
            assert!(!off.taskbar_auto_hide && !off.taskbar_fully_hidden && !off.taskbar_release_space);
            assert_eq!(TaskbarMode::saved(&off), mode);
        }
    }

    #[cfg(windows)]
    #[test]
    fn full_hiding_preserves_windows_auto_hide_unless_space_is_explicitly_requested() {
        for original in [true, false] {
            for auto_hide in [true, false] {
                let hidden = TaskbarMode::new(auto_hide, true, false);
                assert!(hidden.fully_hidden());
                assert_eq!(hidden.system_auto_hide(original), original);
            }
            for release in [true, false] {
                assert_eq!(TaskbarMode::new(false, false, release).system_auto_hide(original), original);
                assert!(TaskbarMode::new(true, false, release).system_auto_hide(original));
            }
            let expanded = TaskbarMode::new(false, true, true);
            assert!(expanded.fully_hidden() && expanded.system_auto_hide(original));
            let mut samples = [!original, original, original, original, original, original].into_iter();
            win_impl::verify_auto_hide(original, || samples.next()).unwrap();
            assert_eq!(samples.len(), 0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn taskbar_reset_only_changes_a_known_setting_or_releases_an_existing_claim() {
        for original in [None, Some(false), Some(true)] {
            for current in [None, Some(false), Some(true)] {
                assert_eq!(win_impl::reset_target(original, current, false), original);
            }
            assert_eq!(win_impl::reset_target(original, None, true), original);
            assert_eq!(win_impl::reset_target(original, Some(true), true), Some(false));
            assert_eq!(win_impl::reset_target(original, Some(false), true), original.map(|_| false));
        }
    }

    #[cfg(windows)]
    #[test]
    fn taskbar_restore_needs_a_live_shell_and_confirmed_original_state() {
        for original in [true, false] {
            let mut states = [original, original, !original, original, original, original, original, original].into_iter();
            win_impl::verify_auto_hide(original, || states.next()).unwrap();
            assert_eq!(states.len(), 0);
            assert!(win_impl::verify_auto_hide(original, || None).is_err());
        }
        let mut attempts = 0;
        assert!(win_impl::verify_auto_hide(false, || {
            attempts += 1;
            Some(true)
        }).is_err());
        assert_eq!(attempts, 9);
    }
}
