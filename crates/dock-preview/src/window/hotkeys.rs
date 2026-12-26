//! Global system hotkeys registered on the interactive HarborDock host window.
//! Registration conflicts with third-party tools (e.g. PowerToys) are captured
//! per hotkey without blocking the remaining shortcuts, and persisted to
//! `%LOCALAPPDATA%\HarborDesk\hotkeys-status.json` for Studio visibility.

use std::fs;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_NOREPEAT, MOD_SHIFT, VK_SPACE,
};

pub(super) const HK_LAUNCHER: i32 = 9101;
pub(super) const HK_QUICK_CENTER: i32 = 9102;
pub(super) const HK_CAPTURE: i32 = 9103;
pub(super) const HK_DESKTOP_ICONS: i32 = 9104;
pub(super) const HK_LIVE_WP_PAUSE: i32 = 9105;
pub(super) const HK_ISLAND: i32 = 9106;
pub(super) const HK_SPOTLIGHT: i32 = 9107;
pub(super) const HK_WINDOW_OVERVIEW: i32 = 9108;

#[derive(Clone, Copy)]
pub(super) struct HotkeySpec {
    pub id: i32,
    pub key_id: &'static str,
    pub combo: &'static str,
    pub label: &'static str,
    pub modifiers: u32,
    pub vk: u32,
}

pub(super) const HOTKEYS: &[HotkeySpec] = &[
    HotkeySpec {
        id: HK_LAUNCHER,
        key_id: "launcher",
        combo: "Alt + Space",
        label: "呼出应用启动台",
        modifiers: MOD_ALT | MOD_NOREPEAT,
        vk: VK_SPACE as u32,
    },
    HotkeySpec {
        id: HK_SPOTLIGHT,
        key_id: "spotlight",
        combo: "Alt + Shift + S",
        label: "聚焦搜索",
        modifiers: MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
        vk: b'S' as u32,
    },
    HotkeySpec {
        id: HK_WINDOW_OVERVIEW,
        key_id: "windowOverview",
        combo: "Alt + Shift + W",
        label: "窗口总览",
        modifiers: MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
        vk: b'W' as u32,
    },
    HotkeySpec {
        id: HK_QUICK_CENTER,
        key_id: "quickCenter",
        combo: "Alt + Shift + C",
        label: "呼出快捷控制中心",
        modifiers: MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
        vk: b'C' as u32,
    },
    HotkeySpec {
        id: HK_CAPTURE,
        key_id: "capture",
        combo: "Alt + Shift + A",
        label: "区域截图与标注",
        modifiers: MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
        vk: b'A' as u32,
    },
    HotkeySpec {
        id: HK_DESKTOP_ICONS,
        key_id: "desktopIcons",
        combo: "Alt + Shift + D",
        label: "隐藏 / 恢复系统桌面图标",
        modifiers: MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
        vk: b'D' as u32,
    },
    HotkeySpec {
        id: HK_LIVE_WP_PAUSE,
        key_id: "liveWallpaperPause",
        combo: "Alt + Shift + P",
        label: "暂停 / 恢复动态壁纸",
        modifiers: MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
        vk: b'P' as u32,
    },
    HotkeySpec {
        id: HK_ISLAND,
        key_id: "island",
        combo: "Alt + Shift + I",
        label: "打开 / 切换灵动岛",
        modifiers: MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
        vk: b'I' as u32,
    },
];

fn status_file_path() -> Option<PathBuf> {
    harbor_app_preferences::local_app_data_from_env()
        .map(|d| d.join("HarborDesk").join("hotkeys-status.json"))
}

fn write_status(enabled: bool, rows: &[(&HotkeySpec, bool)]) {
    let Some(path) = status_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut items = Vec::with_capacity(rows.len());
    for (spec, registered) in rows {
        items.push(format!(
            r#"{{"id":"{}","combo":"{}","label":"{}","registered":{}}}"#,
            spec.key_id,
            spec.combo,
            spec.label,
            if *registered { "true" } else { "false" }
        ));
    }
    let body = format!(
        r#"{{"enabled":{},"items":[{}]}}"#,
        if enabled { "true" } else { "false" },
        items.join(",")
    );
    let _ = fs::write(path, body);
}

pub(super) unsafe fn sync(hwnd: HWND, enabled: bool) {
    let enabled = enabled && !harbor_app_preferences::trial::active();
    unregister_all(hwnd);
    let mut rows = Vec::with_capacity(HOTKEYS.len());
    for spec in HOTKEYS {
        let ok = if enabled {
            RegisterHotKey(hwnd, spec.id, spec.modifiers, spec.vk) != 0
        } else {
            false
        };
        rows.push((spec, ok));
    }
    write_status(enabled, &rows);
}

pub(super) unsafe fn unregister_all(hwnd: HWND) {
    for spec in HOTKEYS {
        let _ = UnregisterHotKey(hwnd, spec.id);
    }
}

pub(super) unsafe fn handle(hwnd: HWND, id: i32) -> bool {
    if harbor_app_preferences::trial::active() {
        return false;
    }
    match id {
        HK_LAUNCHER => {
            let _ = crate::actions::open_launcher_in_process();
            true
        }
        HK_SPOTLIGHT => {
            super::command(hwnd, harbor_studio::bridge::OPEN_SPOTLIGHT as u32);
            true
        }
        HK_WINDOW_OVERVIEW => {
            super::command(hwnd, harbor_studio::bridge::OPEN_WINDOW_OVERVIEW as u32);
            true
        }
        HK_QUICK_CENTER => {
            let _ = crate::actions::open_quick_center_in_process(None);
            true
        }
        HK_CAPTURE => {
            super::command(hwnd, 168);
            true
        }
        HK_DESKTOP_ICONS => {
            super::command(hwnd, 195);
            true
        }
        HK_LIVE_WP_PAUSE => {
            super::command(hwnd, 194);
            true
        }
        HK_ISLAND => {
            super::command(hwnd, 174);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_specs_have_unique_ids_and_keys() {
        let mut ids = std::collections::HashSet::new();
        let mut keys = std::collections::HashSet::new();
        let mut chords = std::collections::HashSet::new();
        for spec in HOTKEYS {
            assert!(chords.insert((spec.modifiers & !MOD_NOREPEAT, spec.vk)));
            assert!(ids.insert(spec.id), "duplicate hotkey id {}", spec.id);
            assert!(keys.insert(spec.key_id), "duplicate key_id {}", spec.key_id);
            assert!(!spec.combo.is_empty());
            assert!(!spec.label.is_empty());
        }
    }
}
