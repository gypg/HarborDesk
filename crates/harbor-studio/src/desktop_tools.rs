//! Native Windows desktop beautification & productivity backend embedded directly
//! inside HarborDock Studio and Quick Control Center (Lume-style unified UX,
//! zero legacy Win32 gray dialog windows).

use harbor_app_preferences::shell_state;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub mod desktop_layer;
#[cfg(windows)]
pub mod icon_policy;
#[cfg(windows)]
pub mod session;
#[cfg(windows)]
mod taskbar_visibility;
#[cfg(windows)]
pub use taskbar_visibility::taskbar_needs_repair;

static TASKBAR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn restore_lock(lock: &std::sync::Mutex<()>) -> Result<std::sync::MutexGuard<'_, ()>, String> {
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
        if let Err(error) = apply_taskbar_policy(
            true,
            &saved.taskbar_effect,
            saved.taskbar_auto_hide,
            saved.taskbar_fully_hidden,
        ) {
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
    let _guard = restore_lock(&TASKBAR_LOCK)?;
    let saved = shell_state::load_from_env();
    if !should_restore_taskbar_on_shutdown(&saved) {
        #[cfg(windows)]
        release_taskbar_visuals(None)?;
        return Ok(());
    }
    release_taskbar_visuals(saved.owned_taskbar_original_auto_hide)?;
    shell_state::update_in_env(|state| {
        state.owned_taskbar_original_auto_hide = None;
    })?;
    Ok(())
}

pub fn restore_desktop_icons_for_shutdown() -> Result<(), String> {
    #[cfg(windows)]
    icon_policy::release(None)?;
    Ok(())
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

fn should_restore_taskbar_on_shutdown(saved: &shell_state::ShellState) -> bool {
    saved.owned_taskbar_original_auto_hide.is_some()
}

fn should_restore_icons_on_shutdown(saved: &shell_state::ShellState) -> bool {
    saved.owned_desktop_icons_original_hidden == Some(false)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarStatus {
    pub enabled: bool,
    pub effect: String,
    pub auto_hide: bool,
    pub fully_hidden: bool,
    pub system_auto_hide: bool,
    pub system_visible: bool,
    pub taskbar_count: usize,
    pub windows_build: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopIconsStatus {
    pub hidden: bool,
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
    pub size_bytes: u64,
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
                SHAppBarMessage, ShellExecuteW, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE,
                APPBARDATA,
            },
            WindowsAndMessaging::{
                EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetShellWindow,
                GetWindowThreadProcessId, IsWindow, IsWindowVisible,
                SendMessageTimeoutW, ShowWindowAsync, SystemParametersInfoW, SMTO_ABORTIFHUNG,
                SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER,
                SW_HIDE, SW_SHOWNORMAL, SW_SHOWNOACTIVATE, WM_COMMAND,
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

    fn find_taskbar_windows() -> Vec<HWND> {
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

    fn read_system_taskbar_auto_hide() -> Option<bool> {
        unsafe {
            let primary = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            if primary == 0 {
                return None;
            }
            let mut abd: APPBARDATA = zeroed();
            abd.cbSize = size_of::<APPBARDATA>() as u32;
            abd.hWnd = primary;
            let state = SHAppBarMessage(ABM_GETSTATE, &mut abd);
            (IsWindow(primary) != 0).then_some(state & (ABS_AUTOHIDE as usize) != 0)
        }
    }

    pub fn set_system_taskbar_auto_hide(enable: bool) -> Result<(), String> {
        harbor_app_preferences::trial::require_daily()?;
        unsafe {
            let primary = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            if primary == 0 {
                return Err("未找到 Windows 系统任务栏".into());
            }
            let mut abd: APPBARDATA = zeroed();
            abd.cbSize = size_of::<APPBARDATA>() as u32;
            abd.hWnd = primary;
            let current = SHAppBarMessage(ABM_GETSTATE, &mut abd);
            let next = if enable {
                current | (ABS_AUTOHIDE as usize)
            } else {
                current & !(ABS_AUTOHIDE as usize)
            };
            if next != current {
                abd.lParam = next as isize;
                SHAppBarMessage(ABM_SETSTATE, &mut abd);
            }
            Ok(())
        }
    }

    pub fn read_taskbar_status() -> TaskbarStatus {
        let saved = shell_state::load_from_env();
        let handles = find_taskbar_windows();
        let system_visible = handles.is_empty()
            || handles.iter().any(|&hwnd| unsafe { IsWindowVisible(hwnd) != 0 });
        TaskbarStatus {
            enabled: saved.taskbar_enabled,
            effect: saved.taskbar_effect,
            auto_hide: saved.taskbar_auto_hide,
            fully_hidden: saved.taskbar_fully_hidden,
            system_auto_hide: read_system_taskbar_auto_hide().unwrap_or(false),
            system_visible,
            taskbar_count: handles.len(),
            windows_build: windows_build_number(),
        }
    }

    pub fn apply_taskbar_policy(
        enabled: bool,
        effect: &str,
        auto_hide: bool,
        fully_hidden: bool,
    ) -> Result<TaskbarStatus, String> {
        harbor_app_preferences::trial::require_daily()?;
        let _guard = restore_lock(&TASKBAR_LOCK)?;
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

        let original = saved.owned_taskbar_original_auto_hide
            .or_else(read_system_taskbar_auto_hide)
            .ok_or("无法读取 Windows 任务栏原有设置")?;
        if enabled && saved.owned_taskbar_original_auto_hide.is_none() {
            shell_state::update_in_env(|state| state.owned_taskbar_original_auto_hide = Some(original))?;
        }
        let apply = |enabled: bool, effect: &str, auto_hide: bool, fully_hidden: bool| {
            if !enabled {
                return release_taskbar_visuals(Some(original));
            }
            let release_work_area = auto_hide || fully_hidden;
            set_system_taskbar_auto_hide(release_work_area)?;
            if fully_hidden {
                for &hwnd in &handles {
                    taskbar_visibility::hide(hwnd)?;
                }
                Ok(())
            } else {
                taskbar_visibility::restore_all(&handles)?;
                apply_taskbar_accent_handles(&handles, effect)
            }
        };
        let result = apply(enabled, clean_effect, auto_hide, fully_hidden).and_then(|()| {
            shell_state::update_in_env(|state| {
                state.taskbar_enabled = enabled;
                state.taskbar_effect = clean_effect.to_string();
                state.taskbar_auto_hide = auto_hide;
                state.taskbar_fully_hidden = fully_hidden;
                state.owned_taskbar_original_auto_hide = enabled.then_some(original);
            })
        });
        if let Err(error) = result {
            if saved.owned_taskbar_original_auto_hide.is_some() {
                apply(saved.taskbar_enabled, &saved.taskbar_effect, saved.taskbar_auto_hide, saved.taskbar_fully_hidden)?;
            } else {
                release_taskbar_visuals(Some(original))?;
                shell_state::update_in_env(|state| state.owned_taskbar_original_auto_hide = None)?;
            }
            return Err(error);
        }

        Ok(read_taskbar_status())
    }

    pub(super) fn verify_auto_hide(original: bool, mut read: impl FnMut() -> Option<bool>) -> Result<(), String> {
        for attempt in 0..=8 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            if read().ok_or("Windows 任务栏已退出，无法确认自动隐藏设置")? == original {
                return Ok(());
            }
        }
        Err("Windows 尚未恢复任务栏自动隐藏设置".into())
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
        set_system_taskbar_auto_hide(original)?;
        verify_auto_hide(original, read_system_taskbar_auto_hide)?;
        let _ = apply_taskbar_accent_handles(&handles, "default");
        visibility
    }

    pub fn keep_taskbar_effect_alive() {
        if harbor_app_preferences::trial::active() || session::paused() {
            return;
        }
        let Ok(_guard) = TASKBAR_LOCK.try_lock() else { return };
        let saved = shell_state::load_from_env();
        if !saved.taskbar_enabled || saved.owned_taskbar_original_auto_hide.is_none() {
            return;
        }
        if saved.taskbar_fully_hidden {
            for hwnd in find_taskbar_windows() {
                let _ = taskbar_visibility::hide(hwnd);
            }
            return;
        }
        if saved.taskbar_effect != "default" {
            let _ = apply_taskbar_accent_handles(&find_taskbar_windows(), &saved.taskbar_effect);
        }
    }

    pub fn restore_taskbar_default() -> Result<TaskbarStatus, String> {
        apply_taskbar_policy(false, "default", false, false)
    }

    pub(super) fn find_desktop_shell_handles() -> Option<(HWND, HWND)> {
        unsafe {
            let defview_cls = wide("SHELLDLL_DefView");
            let listview_cls = wide("SysListView32");
            let progman = FindWindowW(wide("Progman").as_ptr(), null());
            if progman != 0 {
                let defview = FindWindowExW(progman, 0, defview_cls.as_ptr(), null());
                if defview != 0 {
                    let listview = FindWindowExW(defview, 0, listview_cls.as_ptr(), null());
                    if listview != 0 {
                        return Some((defview, listview));
                    }
                }
            }
            struct Found {
                pair: Option<(HWND, HWND)>,
            }
            unsafe extern "system" fn enum_worker(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let cls = window_class(hwnd);
                if cls == "WorkerW" {
                    let defview = FindWindowExW(hwnd, 0, wide("SHELLDLL_DefView").as_ptr(), null());
                    if defview != 0 {
                        let listview =
                            FindWindowExW(defview, 0, wide("SysListView32").as_ptr(), null());
                        if listview != 0 {
                            let found = &mut *(lparam as *mut Found);
                            found.pair = Some((defview, listview));
                            return 0;
                        }
                    }
                }
                1
            }
            let mut found = Found { pair: None };
            EnumWindows(Some(enum_worker), (&mut found as *mut Found) as LPARAM);
            found.pair
        }
    }

    pub fn read_desktop_icons_status() -> DesktopIconsStatus {
        let saved = shell_state::load_from_env();
        let (shell_ready, hidden) = match find_desktop_shell_handles() {
            Some((_, listview)) => (true, unsafe { IsWindowVisible(listview) == 0 }),
            None => (false, false),
        };
        DesktopIconsStatus {
            hidden,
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

    pub(super) fn change_icons(defview: HWND, listview: HWND, hide: bool, explicit: bool) -> Result<(), String> {
        unsafe { ShowWindowAsync(listview, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE }); }
        for _ in 0..10 {
            if unsafe { IsWindow(listview) != 0 && (IsWindowVisible(listview) == 0) == hide } {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if explicit && !hide && find_desktop_shell_handles() == Some((defview, listview)) {
            let mut result = 0;
            unsafe {
                SendMessageTimeoutW(defview, WM_COMMAND, IDM_SHOWDESKTOPICONS as WPARAM,
                    0, SMTO_ABORTIFHUNG, 600, &mut result);
                if IsWindowVisible(listview) != 0 {
                    return Ok(());
                }
            }
        }
        Err("桌面图标状态未改变，请重试".into())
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
            IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
            SIIGBF_THUMBNAILONLY,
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
            factory.GetImage(sz, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)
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
        if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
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
        let mut rgba = vec![0u8; w * h * 4];
        for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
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
            system_auto_hide: false,
            system_visible: true,
            taskbar_count: 0,
            windows_build: 0,
        }
    }

    pub fn apply_taskbar_policy(
        enabled: bool,
        effect: &str,
        auto_hide: bool,
        fully_hidden: bool,
    ) -> Result<TaskbarStatus, String> {
        let _ = (enabled, effect, auto_hide, fully_hidden);
        Err("仅支持 Windows".into())
    }

    pub fn keep_taskbar_effect_alive() {}

    pub fn restore_taskbar_default() -> Result<TaskbarStatus, String> {
        Err("仅支持 Windows".into())
    }

    pub(super) fn release_taskbar_visuals(_restore_auto_hide: Option<bool>) -> Result<(), String> {
        Err("仅支持 Windows".into())
    }

    pub fn read_desktop_icons_status() -> DesktopIconsStatus {
        DesktopIconsStatus {
            hidden: false,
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
    apply_taskbar_policy, apply_wallpaper_file, current_system_wallpaper,
    keep_taskbar_effect_alive, load_wallpaper_thumbnail_data_url, open_shell_uri_or_path,
    pick_backup_file_dialog, pick_wallpaper_file_dialog, read_desktop_icons_status, read_taskbar_status,
    restore_taskbar_default, reveal_in_explorer, send_media_key, set_desktop_icons_hidden,
};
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
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        dirs.push(PathBuf::from(profile).join("Desktop"));
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        dirs.push(PathBuf::from(public).join("Desktop"));
    }

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let raw_name = entry.file_name().to_string_lossy().to_string();
            if raw_name.eq_ignore_ascii_case("desktop.ini") || raw_name.starts_with('.') {
                continue;
            }
            let key = path.to_string_lossy().to_ascii_lowercase();
            if !seen.insert(key) {
                continue;
            }
            let meta = entry.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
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
                    "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "mp4" | "mkv"
                    | "mov" | "mp3" | "flac" | "wav" => "media",
                    "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md"
                    | "csv" | "json" | "zip" | "rar" | "7z" => "docs",
                    _ => "other",
                }
            };
            out.push(DesktopItem {
                name: display_name,
                path: path.display().to_string(),
                category: category.to_string(),
                extension: ext,
                is_dir,
                size_bytes,
                icon: crate::apps::file_icon_data_url(&path),
            });
        }
    }
    out.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out.truncate(120);
    out
}

pub fn desktop_item_from_path(raw: &str) -> Option<DesktopItem> {
    let path = PathBuf::from(raw);
    let meta = std::fs::metadata(&path).ok()?;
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
        extension: ext,
        is_dir,
        size_bytes,
        icon: crate::apps::file_icon_data_url(&path),
    })
}

pub fn build_auto_organizer_boxes() -> Vec<crate::widget_store::OrganizerBox> {
    let items = scan_desktop_items();
    let mut apps = Vec::new();
    let mut docs = Vec::new();
    let mut media = Vec::new();
    let mut folders = Vec::new();
    for it in items {
        match it.category.as_str() {
            "apps" => apps.push(it.path),
            "docs" => docs.push(it.path),
            "media" => media.push(it.path),
            _ => folders.push(it.path),
        }
    }
    let defs = [
        ("box-apps", "常用应用", "apps", "#38bdf8", apps),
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
    if boxes.is_empty() {
        boxes.push(crate::widget_store::OrganizerBox::default());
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
    fn taskbar_restore_needs_a_live_shell_and_confirmed_original_state() {
        for original in [true, false] {
            let mut states = [!original, original].into_iter();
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
