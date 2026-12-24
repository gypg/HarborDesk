//! Lightweight, schema-tolerant persisted shell state for Dock and Activity Island
//! (`%LOCALAPPDATA%\HarborDesk\shell-state.json`).
//! Kept separate from `Preferences` (`deny_unknown_fields`) to preserve full
//! backward compatibility with existing preferences files and tests.

use crate::{runtime::local_app_data_from_env, store, INTERFACE_SCALES};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const SHELL_STATE_FILE: &str = "shell-state.json";
const MAX_SHELL_STATE_BYTES: usize = 8192;
static STATE_IO_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShellState {
    pub onboarding_version: u16,
    pub onboarding_status: String,
    pub minimal_beauty_enabled: bool,
    pub network_mode: String,
    pub custom_proxy_url: String,
    pub cloudflare_acceleration_enabled: bool,
    pub cloudflare_preferred_ips: std::collections::BTreeMap<String, String>,
    pub desktop_style: String,
    pub menubar_enabled: bool,
    pub menubar_topmost: bool,
    pub menubar_auto_hide: bool,
    pub dock_topmost: bool,
    pub dock_edge: String,
    pub dock_reflection: bool,
    pub island_enabled: bool,
    pub island_topmost: bool,
    pub island_auto_hide: bool,
    pub island_scale_percent: u16,
    pub island_offset_x: i32,
    pub island_top_y: Option<i32>,
    pub island_shape: String,
    pub island_material: String,
    pub island_hide_fullscreen: bool,
    pub island_hover_expand: bool,
    pub island_show_battery: bool,
    pub island_care_water_mins: u16,
    pub island_care_stand_mins: u16,
    pub taskbar_enabled: bool,
    pub taskbar_effect: String,
    pub taskbar_auto_hide: bool,
    pub taskbar_fully_hidden: bool,
    pub owned_taskbar_original_auto_hide: Option<bool>,
    pub desktop_icons_double_click: bool,
    pub desktop_icons_auto_hide: bool,
    pub desktop_icons_idle_seconds: u16,
    pub owned_desktop_icons_original_hidden: Option<bool>,
    pub live_wallpaper_path: String,
    pub live_wallpaper_muted: bool,
    pub live_wallpaper_pause_fullscreen: bool,
    pub live_wallpaper_pause_maximized: bool,
    pub live_wallpaper_pause_battery: bool,
    pub live_wallpaper_display_mode: String,
    pub global_hotkeys_enabled: bool,
    pub shell_display_mode: String,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            onboarding_version: 0,
            onboarding_status: String::new(),
            minimal_beauty_enabled: false,
            network_mode: "auto".to_string(),
            custom_proxy_url: String::new(),
            cloudflare_acceleration_enabled: false,
            cloudflare_preferred_ips: std::collections::BTreeMap::new(),
            desktop_style: "fusion".to_string(),
            menubar_enabled: false,
            menubar_topmost: true,
            menubar_auto_hide: false,
            dock_topmost: false,
            dock_edge: "bottom".to_string(),
            dock_reflection: true,
            island_enabled: true,
            island_topmost: false,
            island_auto_hide: true,
            island_scale_percent: 100,
            island_offset_x: 0,
            island_top_y: None,
            island_shape: "capsule".to_string(),
            island_material: "obsidian".to_string(),
            island_hide_fullscreen: true,
            island_hover_expand: false,
            island_show_battery: true,
            island_care_water_mins: 0,
            island_care_stand_mins: 0,
            taskbar_enabled: false,
            taskbar_effect: "transparent".to_string(),
            taskbar_auto_hide: false,
            taskbar_fully_hidden: false,
            owned_taskbar_original_auto_hide: None,
            desktop_icons_double_click: false,
            desktop_icons_auto_hide: false,
            desktop_icons_idle_seconds: 15,
            owned_desktop_icons_original_hidden: None,
            live_wallpaper_path: String::new(),
            live_wallpaper_muted: true,
            live_wallpaper_pause_fullscreen: true,
            live_wallpaper_pause_maximized: true,
            live_wallpaper_pause_battery: true,
            live_wallpaper_display_mode: "primary".to_string(),
            global_hotkeys_enabled: true,
            shell_display_mode: "primary".to_string(),
        }
    }
}

impl ShellState {
    pub fn sanitized(mut self) -> Self {
        self.network_mode = match self.network_mode.trim().to_ascii_lowercase().as_str() {
            "cloudflare-direct" => "cloudflare-direct".to_string(),
            "custom-proxy" => "custom-proxy".to_string(),
            _ => "auto".to_string(),
        };
        self.custom_proxy_url = self.custom_proxy_url.trim().to_string();
        if self.custom_proxy_url.len() > 256
            || self
                .custom_proxy_url
                .chars()
                .any(|ch| ch.is_control() || ch.is_whitespace())
        {
            self.custom_proxy_url.clear();
        }
        let normalized_style = match self.desktop_style.trim().to_ascii_lowercase().as_str() {
            "macos" => "macos",
            _ => "fusion",
        };
        self.desktop_style = normalized_style.to_string();
        let normalized_edge = match self.dock_edge.trim().to_ascii_lowercase().as_str() {
            "top" => "top",
            "left" => "left",
            "right" => "right",
            _ => "bottom",
        };
        self.dock_edge = normalized_edge.to_string();
        if !INTERFACE_SCALES.contains(&self.island_scale_percent) {
            self.island_scale_percent = 100;
        }
        self.island_offset_x = self.island_offset_x.clamp(-3000, 3000);
        if let Some(y) = self.island_top_y {
            self.island_top_y = Some(y.clamp(0, 2000));
        }
        let normalized_shape = match self.island_shape.trim().to_ascii_lowercase().as_str() {
            "notch" | "standard" => "notch",
            _ => "capsule",
        };
        self.island_shape = normalized_shape.to_string();
        let normalized_mat = match self.island_material.trim().to_ascii_lowercase().as_str() {
            "liquid" | "liquid-glass" => "liquid",
            "frosted" | "frosted-glass" => "frosted",
            "acrylic" => "acrylic",
            _ => "obsidian",
        };
        self.island_material = normalized_mat.to_string();
        self.island_care_water_mins = if self.island_care_water_mins == 0 {
            0
        } else {
            self.island_care_water_mins.clamp(15, 240)
        };
        self.island_care_stand_mins = if self.island_care_stand_mins == 0 {
            0
        } else {
            self.island_care_stand_mins.clamp(15, 240)
        };
        let normalized_tb = match self.taskbar_effect.trim().to_ascii_lowercase().as_str() {
            "default" => "default",
            "blur" => "blur",
            "acrylic" => "acrylic",
            _ => "transparent",
        };
        self.taskbar_effect = normalized_tb.to_string();
        self.desktop_icons_idle_seconds = self.desktop_icons_idle_seconds.clamp(3, 60);
        self.live_wallpaper_path = self.live_wallpaper_path.trim().to_string();
        if self.live_wallpaper_path.len() > 1024 {
            self.live_wallpaper_path.clear();
        }
        let dm = self.live_wallpaper_display_mode.trim().to_ascii_lowercase();
        self.live_wallpaper_display_mode = if dm == "span" {
            "span".to_string()
        } else if let Some(rest) = dm.strip_prefix("monitor:") {
            if let Ok(idx) = rest.parse::<usize>() {
                if idx < 8 {
                    format!("monitor:{idx}")
                } else {
                    "primary".to_string()
                }
            } else {
                "primary".to_string()
            }
        } else {
            "primary".to_string()
        };
        let sm = self.shell_display_mode.trim().to_ascii_lowercase();
        self.shell_display_mode = if sm == "cursor" {
            "cursor".to_string()
        } else if let Some(rest) = sm.strip_prefix("monitor:") {
            if let Ok(idx) = rest.parse::<usize>() {
                if idx < 8 {
                    format!("monitor:{idx}")
                } else {
                    "primary".to_string()
                }
            } else {
                "primary".to_string()
            }
        } else {
            "primary".to_string()
        };
        self
    }
}

pub fn path_in(local_app_data: &Path) -> PathBuf {
    local_app_data.join("HarborDesk").join(SHELL_STATE_FILE)
}

/// Read-only load from a `LOCALAPPDATA` root. Never creates files or directories.
/// Returns safe defaults when missing, unreadable, oversized, or malformed.
pub fn load_in(local_app_data: &Path) -> ShellState {
    let path = path_in(local_app_data);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return ShellState::default();
    };
    if !meta.is_file() || store::reparse(&meta) || meta.len() > MAX_SHELL_STATE_BYTES as u64 {
        return ShellState::default();
    }
    let Ok(file) = fs::File::open(&path) else {
        return ShellState::default();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_SHELL_STATE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_SHELL_STATE_BYTES
    {
        return ShellState::default();
    }
    serde_json::from_slice::<ShellState>(&bytes)
        .map(ShellState::sanitized)
        .unwrap_or_default()
}

/// Atomically writes `ShellState` into `<local_app_data>\HarborDesk\shell-state.json`.
pub fn save_in(local_app_data: &Path, state: &ShellState) -> Result<(), String> {
    let _guard = STATE_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    save_in_locked(local_app_data, state)
}

fn save_in_locked(local_app_data: &Path, state: &ShellState) -> Result<(), String> {
    let clean = state.clone().sanitized();
    let path = path_in(local_app_data);
    let parent = path.parent().ok_or("missing shell-state parent directory")?;
    store::safe_ancestors(parent)?;
    fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;

    let payload = serde_json::to_vec_pretty(&clean).map_err(|e| e.to_string())?;
    let tmp_name = format!("{SHELL_STATE_FILE}.{}.tmp", store::nonce());
    let tmp_path = parent.join(tmp_name);
    {
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)
            .map_err(|e| format!("写入临时配置失败：{e}"))?;
        f.write_all(&payload)
            .and_then(|()| f.sync_all())
            .map_err(|e| {
                let _ = fs::remove_file(&tmp_path);
                format!("落盘配置失败：{e}")
            })?;
    }

    if let Err(err) = replace_file(&tmp_path, &path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Loads current `ShellState`, applies `mutate`, and atomically saves the result.
/// Preserves fields managed by other components (e.g. Dock vs Activity Island).
pub fn update_in(
    local_app_data: &Path,
    mutate: impl FnOnce(&mut ShellState),
) -> Result<ShellState, String> {
    let _guard = STATE_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut current = load_in(local_app_data);
    mutate(&mut current);
    let clean = current.sanitized();
    save_in_locked(local_app_data, &clean)?;
    Ok(clean)
}

pub fn load_from_env() -> ShellState {
    local_app_data_from_env()
        .map(|root| load_in(&root))
        .unwrap_or_default()
}

pub fn update_in_env(mutate: impl FnOnce(&mut ShellState)) -> Result<ShellState, String> {
    let root = local_app_data_from_env().ok_or("LOCALAPPDATA 未设置")?;
    update_in(&root, mutate)
}

#[cfg(windows)]
fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(
            lpExistingFileName: *const u16,
            lpNewFileName: *const u16,
            dwFlags: u32,
        ) -> i32;
    }
    let src: Vec<u16> = from.as_os_str().encode_wide().chain([0]).collect();
    let dst: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
    let ok = unsafe {
        MoveFileExW(
            src.as_ptr(),
            dst.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(format!(
            "替换配置文件失败：{}",
            std::io::Error::last_os_error()
        ))
    }
}

#[cfg(not(windows))]
fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    fs::rename(from, to).map_err(|e| format!("替换配置文件失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "harbor-shell-state-{tag}-{}",
            store::nonce()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_returns_defaults_without_creating_anything() {
        let root = temp_root("missing");
        let state = load_in(&root);
        assert_eq!(state, ShellState::default());
        assert!(!path_in(&root).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn partial_updates_preserve_sibling_fields_and_sanitize_scale() {
        let root = temp_root("update");
        let s1 = update_in(&root, |s| {
            s.dock_topmost = true;
            s.dock_edge = "invalid-edge".to_string();
            s.dock_reflection = false;
            s.island_scale_percent = 999;
        })
        .unwrap();
        assert!(s1.dock_topmost);
        assert_eq!(s1.dock_edge, "bottom");
        assert!(!s1.dock_reflection);
        assert_eq!(s1.island_scale_percent, 100);

        let s2 = update_in(&root, |s| {
            s.desktop_style = "macos".to_string();
            s.menubar_enabled = true;
            s.menubar_topmost = true;
            s.dock_edge = "left".to_string();
            s.island_topmost = true;
            s.island_auto_hide = true;
            s.island_scale_percent = 125;
            s.taskbar_enabled = true;
            s.taskbar_effect = "acrylic".to_string();
            s.desktop_icons_idle_seconds = 120;
        })
        .unwrap();
        assert_eq!(s2.desktop_style, "macos");
        assert!(s2.menubar_enabled);
        assert!(s2.menubar_topmost);
        assert!(s2.dock_topmost);
        assert_eq!(s2.dock_edge, "left");
        assert!(!s2.dock_reflection);
        assert!(s2.island_topmost);
        assert!(s2.island_auto_hide);
        assert_eq!(s2.island_scale_percent, 125);
        assert!(s2.taskbar_enabled);
        assert_eq!(s2.taskbar_effect, "acrylic");
        assert_eq!(s2.desktop_icons_idle_seconds, 60);
        assert_eq!(load_in(&root), s2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_json_falls_back_cleanly_to_defaults() {
        let root = temp_root("corrupt");
        let path = path_in(&root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{not-valid-json").unwrap();
        assert_eq!(load_in(&root), ShellState::default());
        let _ = fs::remove_dir_all(&root);
    }
}
