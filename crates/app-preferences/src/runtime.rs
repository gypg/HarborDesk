//! Shared runtime consumer helpers for all HarborDesk windows and subsystems:
//! - trilingual text helper (`zh-CN`, `zh-TW`, `en`)
//! - DPI * interfaceScale math
//! - system / light / dark / High Contrast theme palette & RAII Win32 brush
//! - cross-window `HarborDesk.PreferencesChanged.v1` broadcast message
//! - lightweight live game-program observation for `RuntimePolicy`
//! - read-only preference & active data/wallpaper directory resolution

use crate::{
    migration::{resolve_data_root, resolve_wallpaper_root},
    Consumer, Language, Preferences, RuntimePolicy, Store, Theme,
};
use std::path::{Path, PathBuf};

pub const PREFERENCES_CHANGED_MESSAGE: &str = "HarborDesk.PreferencesChanged.v1";

/// Trilingual string selector matching `Language`.
pub fn tr<'a>(lang: Language, zh_cn: &'a str, zh_tw: &'a str, en: &'a str) -> &'a str {
    match lang {
        Language::SimplifiedChinese => zh_cn,
        Language::TraditionalChinese => zh_tw,
        Language::English => en,
    }
}

/// Combined DPI and user interface scale multiplier (`DPI/96 * interfaceScale/100`).
pub fn effective_dpi_scale(dpi: u32, interface_scale: u16) -> f32 {
    let d = dpi.max(96) as f32 / 96.0;
    let s = interface_scale.clamp(75, 200) as f32 / 100.0;
    d * s
}

/// Scales a logical DIP dimension by both monitor DPI and user `interfaceScale`.
pub fn scale_dip(dip: i32, dpi: u32, interface_scale: u16) -> i32 {
    (dip as f32 * effective_dpi_scale(dpi, interface_scale)).round() as i32
}

/// Read-only consumer load from a `LOCALAPPDATA` root. Never writes files.
pub fn load_for_consumer(local_app_data: &Path) -> Result<Preferences, String> {
    let (mut preferences, _) = Store::read_only_in(local_app_data)?;
    crate::shell_state::load_in(local_app_data).desktop_scene.apply(&mut preferences);
    Ok(preferences)
}

/// Resolves `LOCALAPPDATA` from the current environment.
pub fn profile_path() -> Option<PathBuf> {
    crate::trial::root().cloned().or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
}

pub fn local_app_data_from_env() -> Option<PathBuf> {
    profile_path().filter(|path| path.is_absolute())
}

/// Loads effective preferences from `LOCALAPPDATA`, falling back cleanly to defaults.
pub fn load_from_env() -> Preferences {
    local_app_data_from_env()
        .and_then(|root| load_for_consumer(&root).ok())
        .unwrap_or_default()
}

/// Resolves the active HarborDesk data root from `LOCALAPPDATA` (honoring `data-root.json`).
pub fn resolve_data_root_from_env() -> Option<PathBuf> {
    local_app_data_from_env().map(|root| resolve_data_root(&root))
}

/// Resolves the active wallpaper library root from `LOCALAPPDATA` (honoring `wallpaperDirectory`
/// and `data-root.json`).
pub fn resolve_wallpaper_root_from_env() -> Option<PathBuf> {
    local_app_data_from_env().map(|root| resolve_wallpaper_root(&root))
}

/// Win32 COLORREF (`0x00BBGGRR`) UI palette resolved from `Theme` + OS accessibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiThemePalette {
    pub background: u32,
    pub surface: u32,
    pub foreground: u32,
    pub muted: u32,
    pub accent: u32,
    pub dark: bool,
    pub high_contrast: bool,
}

impl UiThemePalette {
    pub fn from_inputs(
        theme: Theme,
        high_contrast: bool,
        system_window_bg: u32,
        system_window_fg: u32,
        system_highlight: u32,
        system_prefers_dark: bool,
    ) -> Self {
        if high_contrast {
            let dark = colorref_is_dark(system_window_bg);
            return Self {
                background: system_window_bg,
                surface: system_window_bg,
                foreground: system_window_fg,
                muted: system_window_fg,
                accent: system_highlight,
                dark,
                high_contrast: true,
            };
        }
        let use_dark = match theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => system_prefers_dark,
        };
        if use_dark {
            Self {
                background: 0x0018_1412,
                surface: 0x0026_1F1C,
                foreground: 0x00F8_F4F2,
                muted: 0x00AA_9B94,
                accent: 0x00FF_8F2F,
                dark: true,
                high_contrast: false,
            }
        } else {
            Self {
                background: 0x00F7_F5F5,
                surface: 0x00FF_FFFF,
                foreground: 0x001F_1D1D,
                muted: 0x0073_6E6E,
                accent: 0x00FF_840A,
                dark: false,
                high_contrast: false,
            }
        }
    }
}

fn colorref_is_dark(color: u32) -> bool {
    let r = (color & 0xFF) as u32;
    let g = ((color >> 8) & 0xFF) as u32;
    let b = ((color >> 16) & 0xFF) as u32;
    (r * 299 + g * 587 + b * 114) < 128_000
}

#[cfg(not(windows))]
pub fn resolve_theme_palette(theme: Theme) -> UiThemePalette {
    UiThemePalette::from_inputs(
        theme,
        false,
        0x00FF_FFFF,
        0x0000_0000,
        0x00D4_7800,
        false,
    )
}

#[cfg(not(windows))]
pub fn current_runtime_policy(prefs: &Preferences) -> RuntimePolicy {
    prefs.runtime_policy(&[])
}

#[cfg(windows)]
mod win32 {
    use super::*;
    use std::{
        ffi::OsString,
        mem::{size_of, zeroed},
        os::windows::ffi::OsStringExt,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, RECT},
        System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD},
    };

    const SPI_GETHIGHCONTRAST: u32 = 0x0042;
    const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;
    const COLOR_WINDOW: i32 = 5;
    const COLOR_WINDOWTEXT: i32 = 8;
    const COLOR_HIGHLIGHT: i32 = 13;
    const HWND_BROADCAST: HWND = 0xFFFF;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE: HANDLE = -1;

    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        dw_flags: u32,
        lpsz_default_scheme: *mut u16,
    }

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut std::ffi::c_void,
            f_win_ini: u32,
        ) -> i32;
        fn GetSysColor(index: i32) -> u32;
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> i32;
        fn FillRect(hdc: isize, rect: *const RECT, brush: isize) -> i32;
        fn GetForegroundWindow() -> HWND;
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateSolidBrush(color: u32) -> isize;
        fn DeleteObject(obj: isize) -> i32;
        fn SetTextColor(hdc: isize, color: u32) -> u32;
        fn SetBkColor(hdc: isize, color: u32) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
        fn QueryFullProcessImageNameW(
            process: HANDLE,
            flags: u32,
            name: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
        fn Process32FirstW(snapshot: HANDLE, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: HANDLE, entry: *mut ProcessEntry32W) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn is_high_contrast() -> bool {
        let mut hc = HighContrastW {
            cb_size: size_of::<HighContrastW>() as u32,
            dw_flags: 0,
            lpsz_default_scheme: null_mut(),
        };
        unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                hc.cb_size,
                (&mut hc as *mut HighContrastW).cast(),
                0,
            ) != 0
                && (hc.dw_flags & HCF_HIGHCONTRASTON) != 0
        }
    }

    fn system_apps_prefer_dark(fallback_bg: u32) -> bool {
        let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let value_name = wide("AppsUseLightTheme");
        let mut key: HKEY = 0;
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) } == 0
        {
            let mut value: u32 = 1;
            let mut kind: u32 = 0;
            let mut len: u32 = size_of::<u32>() as u32;
            let rc = unsafe {
                RegQueryValueExW(
                    key,
                    value_name.as_ptr(),
                    null(),
                    &mut kind,
                    (&mut value as *mut u32).cast(),
                    &mut len,
                )
            };
            unsafe { RegCloseKey(key) };
            if rc == 0 && kind == REG_DWORD && len == size_of::<u32>() as u32 {
                return value == 0;
            }
        }
        colorref_is_dark(fallback_bg)
    }

    pub fn resolve_theme_palette(theme: Theme) -> UiThemePalette {
        let bg = unsafe { GetSysColor(COLOR_WINDOW) };
        let fg = unsafe { GetSysColor(COLOR_WINDOWTEXT) };
        let accent = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
        let hc = is_high_contrast();
        let sys_dark = if matches!(theme, Theme::System) && !hc {
            system_apps_prefer_dark(bg)
        } else {
            false
        };
        UiThemePalette::from_inputs(theme, hc, bg, fg, accent, sys_dark)
    }

    pub fn preferences_changed_message() -> u32 {
        static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *MSG.get_or_init(|| unsafe {
            RegisterWindowMessageW(wide(PREFERENCES_CHANGED_MESSAGE).as_ptr())
        })
    }

    pub fn broadcast_preferences_changed() {
        let msg = preferences_changed_message();
        if msg != 0 {
            unsafe {
                PostMessageW(HWND_BROADCAST, msg, 0, 0);
            }
        }
    }

    fn query_process_image_path(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle == 0 || handle == INVALID_HANDLE {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
        unsafe { CloseHandle(handle) };
        if ok == 0 || len == 0 {
            return None;
        }
        Some(OsString::from_wide(&buf[..len as usize]).to_string_lossy().into_owned())
    }

    /// Returns the full executable path of the current foreground window's process, if accessible.
    pub fn observe_foreground_executable() -> Option<String> {
        let fg = unsafe { GetForegroundWindow() };
        if fg == 0 {
            return None;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, &mut pid) };
        query_process_image_path(pid)
    }

    /// Lightweight observation for `auto_game_mode`: returns full paths of currently
    /// running processes whose executable basename matches at least one configured game
    /// in `configured_games`. Performs zero syscalls when `configured_games` is empty.
    pub fn observe_running_game_executables(configured_games: &[String]) -> Vec<String> {
        if configured_games.is_empty() {
            return Vec::new();
        }
        let target_names: Vec<String> = configured_games
            .iter()
            .filter_map(|p| Path::new(p).file_name())
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .collect();
        if target_names.is_empty() {
            return Vec::new();
        }

        let mut found = Vec::new();
        if let Some(fg) = observe_foreground_executable() {
            let fg_name = Path::new(&fg)
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if target_names.iter().any(|t| t == &fg_name) {
                found.push(fg);
            }
        }

        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == 0 || snap == INVALID_HANDLE {
            return found;
        }
        let mut entry: ProcessEntry32W = unsafe { zeroed() };
        entry.dw_size = size_of::<ProcessEntry32W>() as u32;
        if unsafe { Process32FirstW(snap, &mut entry) } != 0 {
            loop {
                let end = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let exe_name = OsString::from_wide(&entry.sz_exe_file[..end])
                    .to_string_lossy()
                    .to_ascii_lowercase();
                if target_names.iter().any(|t| t == &exe_name) {
                    if let Some(full) = query_process_image_path(entry.th32_process_id) {
                        if !found.iter().any(|existing| existing.eq_ignore_ascii_case(&full)) {
                            found.push(full);
                        }
                    }
                }
                if unsafe { Process32NextW(snap, &mut entry) } == 0 {
                    break;
                }
            }
        }
        unsafe { CloseHandle(snap) };
        found
    }

    /// Evaluates live `RuntimePolicy` using `prefs` and lightweight process observation
    /// (only enumerates processes if `prefs.auto_game_mode && !prefs.game_programs.is_empty()`).
    pub fn current_runtime_policy(prefs: &Preferences) -> RuntimePolicy {
        if !prefs.game_mode && prefs.auto_game_mode && !prefs.game_programs.is_empty() {
            let observed = observe_running_game_executables(&prefs.game_programs);
            let refs: Vec<&str> = observed.iter().map(String::as_str).collect();
            prefs.runtime_policy(&refs)
        } else {
            prefs.runtime_policy(&[])
        }
    }

    /// Reusable Win32 theme + language + scale consumer surface with RAII `HBRUSH`.
    pub struct ThemeSurface {
        preferences: Preferences,
        palette: UiThemePalette,
        brush: isize,
        surface_brush: isize,
    }

    impl ThemeSurface {
        pub fn new(preferences: Preferences) -> Self {
            let palette = resolve_theme_palette(preferences.ui_theme);
            let brush = unsafe { CreateSolidBrush(palette.background) };
            let surface_brush = unsafe { CreateSolidBrush(palette.surface) };
            Self {
                preferences,
                palette,
                brush,
                surface_brush,
            }
        }

        pub fn from_env() -> Self {
            Self::new(load_from_env())
        }

        pub fn reload_from_env(&mut self) -> Result<Vec<&'static str>, String> {
            let prefs = load_from_env();
            self.apply(&prefs)
        }

        pub fn preferences(&self) -> &Preferences {
            &self.preferences
        }

        pub fn palette(&self) -> UiThemePalette {
            self.palette
        }

        pub fn tokens(&self) -> crate::ui_kit::UiTokens {
            crate::ui_kit::UiTokens::from_palette(self.palette)
        }

        pub fn apply_chrome(&self, hwnd: HWND) {
            crate::ui_kit::apply_window_chrome(hwnd, self.palette);
        }

        pub fn skin_window(&self, hwnd: HWND, opts: &crate::ui_kit::SkinOptions) {
            crate::ui_kit::skin_window(hwnd, self.palette, opts);
        }

        pub fn language(&self) -> Language {
            self.preferences.language
        }

        pub fn interface_scale(&self) -> u16 {
            self.preferences.interface_scale
        }

        pub fn brush(&self) -> isize {
            self.brush
        }

        pub fn surface_brush(&self) -> isize {
            if self.surface_brush != 0 {
                self.surface_brush
            } else {
                self.brush
            }
        }

        pub fn erase_background(&self, hwnd: HWND, hdc: isize) -> isize {
            if self.brush == 0 {
                return 0;
            }
            let mut r: RECT = unsafe { zeroed() };
            unsafe {
                GetClientRect(hwnd, &mut r);
                FillRect(hdc, &r, self.brush);
            }
            1
        }

        pub fn ctl_color(&self, hdc: isize, is_edit: bool) -> isize {
            let (bg, br) = if is_edit {
                (self.palette.surface, self.surface_brush())
            } else {
                (self.palette.background, self.brush)
            };
            unsafe {
                SetTextColor(hdc, self.palette.foreground);
                SetBkColor(hdc, bg);
            }
            br
        }

        pub fn ctl_color_card(&self, hdc: isize, muted: bool) -> isize {
            let fg = if muted {
                self.palette.muted
            } else {
                self.palette.foreground
            };
            unsafe {
                SetTextColor(hdc, fg);
                SetBkColor(hdc, self.palette.surface);
            }
            self.surface_brush()
        }

        pub fn ctl_color_muted(&self, hdc: isize) -> isize {
            unsafe {
                SetTextColor(hdc, self.palette.muted);
                SetBkColor(hdc, self.palette.background);
            }
            self.brush
        }
    }

    impl Consumer for ThemeSurface {
        fn apply(&mut self, preferences: &Preferences) -> Result<Vec<&'static str>, String> {
            preferences.validate()?;
            let next = Self::new(preferences.clone());
            if next.brush == 0 {
                return Err("failed to create theme background brush".into());
            }
            *self = next;
            Ok(vec!["language", "uiTheme", "interfaceScale"])
        }
    }

    impl Drop for ThemeSurface {
        fn drop(&mut self) {
            if self.brush != 0 {
                unsafe { DeleteObject(self.brush) };
                self.brush = 0;
            }
            if self.surface_brush != 0 {
                unsafe { DeleteObject(self.surface_brush) };
                self.surface_brush = 0;
            }
        }
    }
}

#[cfg(windows)]
pub use win32::{
    broadcast_preferences_changed, current_runtime_policy, observe_foreground_executable,
    observe_running_game_executables, preferences_changed_message, resolve_theme_palette,
    ThemeSurface,
};
