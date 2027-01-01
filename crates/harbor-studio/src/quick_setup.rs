//! First-run choices and the four-feature desktop preset.
use harbor_app_preferences::shell_state::{self, DesktopLayout, DockStyle, ShellState};
use serde_json::{json, Value};

pub const ONBOARDING_VERSION: u16 = 1;
pub const APPLY_SAVED_LAYOUT: usize = 198;
pub const APPLY_SAVED_MENUBAR: usize = 199;
pub const APPLY_SAVED_STYLE: usize = 8202;

const LAYOUTS: [(&str, &str, &str, DockStyle); 5] = [
    ("fusion", "海港融合", "bottom", DockStyle::Fusion),
    ("macos", "macOS 经典", "bottom", DockStyle::Classic),
    ("smooth", "Smooth 分区", "bottom", DockStyle::Smooth),
    ("left", "左侧 Dock", "left", DockStyle::Fusion),
    ("right", "右侧 Dock", "right", DockStyle::Classic),
];

fn preset(state: &ShellState, edge: &str, style: DockStyle) -> DesktopLayout {
    let original = state.layout_before_presets.clone().unwrap_or_else(|| state.desktop_layout());
    DesktopLayout { edge: edge.into(), ..original.with_style(style) }
}

pub(crate) fn layout_options(state: &ShellState) -> Value {
    let current = state.desktop_layout();
    let presets: Vec<_> = LAYOUTS.into_iter().map(|(key, title, edge, style)| {
        let layout = preset(state, edge, style);
        json!({"key":key, "title":title, "edge":layout.edge, "menubar":layout.menubar,
            "active":layout == current})
    }).collect();
    json!({"presets":presets, "canUndo":state.layout_before_presets.is_some()})
}

fn preview_layout(state: &mut ShellState, edge: &str, style: DockStyle) {
    let current = state.desktop_layout();
    let layout = preset(state, edge, style);
    if layout != current {
        state.layout_before_presets.get_or_insert(current);
        state.set_desktop_layout(layout);
    }
}

fn undo_layout(state: &mut ShellState) {
    if let Some(previous) = state.layout_before_presets.take() {
        state.set_desktop_layout(previous);
    }
}

pub(crate) fn choose_layout(key: &str) -> Result<String, String> {
    match key {
        "undo" => {
            shell_state::update_in_env(undo_layout)?;
            Ok("已恢复试选前的布局".into())
        }
        "keep" => {
            shell_state::update_in_env(|state| state.layout_before_presets = None)?;
            Ok("已保留当前布局".into())
        }
        _ => {
            let (_, title, edge, style) = LAYOUTS.into_iter().find(|(id, ..)| *id == key).ok_or("未知桌面布局")?;
            shell_state::update_in_env(|state| preview_layout(state, edge, style))?;
            Ok(format!("已选择「{title}」布局"))
        }
    }
}

pub fn configure_minimal_shell(state: &mut ShellState) {
    state.minimal_beauty_enabled = true;
    let style = state.dock_style();
    state.set_dock_style(style);
    if style == DockStyle::Fusion {
        state.island_auto_hide = false;
    }
    state.taskbar_enabled = true;
    state.taskbar_effect = "default".into();
    state.taskbar_auto_hide = false;
    state.taskbar_fully_hidden = true;
}

/// Keep personal collections. A first use populates category views without
/// moving the user's desktop files.
pub fn prepare_organizer(
    data: &mut crate::widget_store::GlassWidgetStoreData,
    auto_boxes: Vec<crate::widget_store::OrganizerBox>,
) -> Result<String, String> {
    if data.organizer_boxes.is_empty() {
        data.organizer_boxes = auto_boxes;
    }
    if data.organizer_single_window {
        if let Some(host) = data.saved_organizer_host() {
            data.auto_restore_widgets = true;
            data.retain_organizer_host(Some(&host));
            return Ok(host);
        }
    }
    let first = data.organizer_boxes.first().ok_or("无法创建桌面收纳分类")?;
    let key = format!("organizer:{}", first.id);
    data.auto_restore_widgets = true;
    data.retain_organizer_host(Some(&key));
    if !data.open_widgets.contains(&key) {
        data.open_widgets.push(key.clone());
    }
    Ok(key)
}

pub fn open_organizer(key: &str) -> Result<(), String> {
    #[cfg(windows)]
    if crate::host::reuse_organizer(key)? {
        return Ok(());
    }
    if crate::is_glass_widget_running(key) {
        return Ok(());
    }
    let kind = key.to_string();
    std::thread::Builder::new().name("harbor-minimal-organizer".into()).spawn(move || {
        if let Err(error) = crate::show_glass_widget(&kind) {
            harbor_app_preferences::runtime_log::error("organizer", &error);
            if !crate::is_any_organizer_running() {
                let _ = crate::desktop_tools::restore_organizer_icons();
            }
        }
    }).map_err(|e| format!("启动桌面收纳失败：{e}"))?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
        let cls: Vec<u16> = crate::widget_store::widget_window_class(key).encode_utf16().chain([0]).collect();
        for _ in 0..150 {
            if unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) } != 0 {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    Err("收纳窗口尚未就绪，已保留系统桌面图标，请稍后重试".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_previews_restore_only_the_first_layout_across_restarts() {
        let original = ShellState {
            dock_edge: "top".into(),
            island_enabled: false,
            menubar_enabled: false,
            taskbar_enabled: true,
            taskbar_fully_hidden: true,
            live_wallpaper_path: "D:/personal.mp4".into(),
            ..ShellState::default()
        };
        let mut state = original.clone();
        for (_, _, edge, style) in LAYOUTS {
            let mut direct = original.clone();
            preview_layout(&mut direct, edge, style);
            preview_layout(&mut state, edge, style);
            preview_layout(&mut state, edge, style);
            assert_eq!(state, direct);
            assert_eq!(state.layout_before_presets, Some(original.desktop_layout()));
            assert!(state.taskbar_fully_hidden);
            assert_eq!(layout_options(&state)["presets"].as_array().unwrap().iter()
                .filter(|entry| entry["active"] == true).count(), 1);
        }
        state = serde_json::from_slice::<ShellState>(&serde_json::to_vec(&state).unwrap()).unwrap().sanitized();
        state.taskbar_fully_hidden = false;
        state.taskbar_auto_hide = true;
        state.dock_reflection = !original.dock_reflection;
        undo_layout(&mut state);
        assert_eq!(state.desktop_layout(), original.desktop_layout());
        assert!(state.layout_before_presets.is_none());
        assert!(state.taskbar_auto_hide && !state.taskbar_fully_hidden);
        assert_ne!(state.dock_reflection, original.dock_reflection);
        assert_eq!(state.live_wallpaper_path, original.live_wallpaper_path);
    }

    #[test]
    fn smooth_presets_keep_the_original_island_even_after_previewing_classic() {
        for enabled in [true, false] {
            let mut state = ShellState { island_enabled: enabled, ..Default::default() };
            preview_layout(&mut state, "bottom", DockStyle::Classic);
            preview_layout(&mut state, "bottom", DockStyle::Smooth);
            assert_eq!(state.island_enabled, enabled);
            configure_minimal_shell(&mut state);
            assert_eq!(state.island_enabled, enabled);
            assert!(!state.menubar_enabled);
        }
    }

    #[test]
    fn minimal_preset_is_idempotent_and_preserves_wallpaper_and_personal_choices() {
        let mut state = ShellState { live_wallpaper_path: "D:/personal.mp4".into(),
            desktop_style: "macos".into(), menubar_enabled: true, ..ShellState::default() };
        let original = state.clone();
        configure_minimal_shell(&mut state);
        assert_eq!(state.desktop_style, "macos");
        assert!(state.menubar_enabled && state.taskbar_fully_hidden && !state.island_enabled);
        assert!(state.taskbar_enabled && !state.taskbar_auto_hide && !state.taskbar_release_space);
        assert_eq!(state.island_auto_hide, original.island_auto_hide);
        assert_eq!(state.live_wallpaper_path, original.live_wallpaper_path);
        assert_eq!(state.live_wallpaper_muted, original.live_wallpaper_muted);
        assert_eq!(state.global_hotkeys_enabled, original.global_hotkeys_enabled);
        let once = state.clone();
        configure_minimal_shell(&mut state);
        assert_eq!(state, once);
        state.desktop_style = "fusion".into();
        configure_minimal_shell(&mut state);
        assert!(state.island_enabled && !state.menubar_enabled && !state.island_auto_hide);
    }

    #[test]
    fn organizer_keeps_custom_boxes_and_does_not_duplicate_on_repeat() {
        let mut data = crate::widget_store::GlassWidgetStoreData::default();
        data.organizer_boxes.push(crate::widget_store::OrganizerBox {
            id: "custom".into(), paths: vec!["D:/work.txt".into()], ..Default::default()
        });
        assert_eq!(prepare_organizer(&mut data, vec![]).unwrap(), "organizer:custom");
        prepare_organizer(&mut data, vec![]).unwrap();
        assert_eq!(data.organizer_boxes[0].paths, ["D:/work.txt"]);
        assert_eq!(data.open_widgets, ["organizer:custom"]);
    }

    #[test]
    fn organizer_keeps_empty_personal_boxes() {
        let mut data = crate::widget_store::GlassWidgetStoreData::default();
        data.organizer_boxes.push(crate::widget_store::OrganizerBox {
            id: "personal-empty".into(), title: "我的收藏".into(), ..Default::default()
        });
        prepare_organizer(&mut data, vec![Default::default()]).unwrap();
        assert_eq!(data.organizer_boxes[0].id, "personal-empty");
        assert_eq!(data.organizer_boxes[0].title, "我的收藏");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires an isolated LOCALAPPDATA and a running test Dock; changes and restores the desktop"]
    fn native_minimal_setup_and_restore() {
        assert_eq!(std::env::var("HARBORDOCK_NATIVE_SETUP_CHECK").as_deref(), Ok("1"));
        let before = harbor_app_preferences::shell_state::load_from_env();
        let before_icons = crate::desktop_tools::read_desktop_icons_status().hidden;
        let before_taskbar = crate::desktop_tools::read_taskbar_status();
        let wallpaper = crate::desktop_tools::current_system_wallpaper();
        let mut bridge = crate::bridge::StudioBridge::new("overview");
        let mut proofs = Vec::new();
        let outcome = (|| -> Result<(), String> {
            for round in 1..=2 {
                let (_, reply) = bridge.handle_message(r#"{"id":"preset","action":"applyMinimalBeauty"}"#);
                if reply["ok"].as_bool() != Some(true) { return Err(reply.to_string()); }
                std::thread::sleep(std::time::Duration::from_millis(300));
                let state = bridge.full_state_json();
                for (label, actual, expected) in [
                    ("dock.running", state["dock"]["running"].as_bool(), true),
                    ("dock.visible", state["dock"]["visible"].as_bool(), true),
                    ("island.running", state["activityIsland"]["running"].as_bool(), before.desktop_layout().with_style(before.dock_style()).island),
                    ("menuBar.running", state["menuBar"]["running"].as_bool(), before.desktop_style == "macos"),
                    ("taskbar.hidden", state["taskbar"]["systemVisible"].as_bool(), false),
                    ("icons.hidden", state["desktopIcons"]["hidden"].as_bool(), true),
                ] {
                    if actual != Some(expected) { return Err(format!("round {round}: {label}={actual:?}")); }
                }
                if !crate::is_any_organizer_running() { return Err("收纳窗口没有运行".into()); }
                if crate::desktop_tools::current_system_wallpaper() != wallpaper {
                    return Err("系统壁纸发生变化".into());
                }
                let saved = harbor_app_preferences::shell_state::load_from_env();
                if saved.desktop_style != before.desktop_style || (saved.dock_style() == DockStyle::Fusion && saved.island_auto_hide)
                    || saved.live_wallpaper_path != before.live_wallpaper_path {
                    return Err("风格、顶部组件或壁纸偏好不正确".into());
                }
                proofs.push(serde_json::json!({"round":round,"taskbar":state["taskbar"],
                    "desktopIcons":state["desktopIcons"],"dock":state["dock"],
                    "organizerCount":crate::widget_store::load().open_widgets.len(),"wallpaperPreserved":true}));
            }
            Ok(())
        })();
        // Always release the real desktop, including after a failed assertion.
        let (_, restored) = bridge.handle_message(r#"{"id":"restore","action":"restoreSystemDesktop"}"#);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let desktop_restored = !crate::desktop_tools::read_desktop_icons_status().hidden
            && crate::desktop_tools::read_taskbar_status().system_visible
            && !crate::is_any_organizer_running();
        let _ = crate::desktop_tools::apply_taskbar_mode(before_taskbar.enabled,
            &before_taskbar.effect, before_taskbar.mode());
        let _ = crate::desktop_tools::set_desktop_icons_hidden(before_icons);
        let _ = harbor_app_preferences::shell_state::update_in_env(|s| *s = before);
        if let Some(path) = std::env::var_os("HARBORDOCK_NATIVE_REPORT") {
            std::fs::write(path, serde_json::to_vec_pretty(&serde_json::json!({
                "rounds":proofs,"restoreReply":restored["ok"],"desktopRestored":desktop_restored,
                "result":outcome.as_ref().map(|_| "passed").map_err(String::as_str)
            })).unwrap()).unwrap();
        }
        assert!(outcome.is_ok(), "native preset failed: {outcome:?}");
        assert_eq!(restored["ok"].as_bool(), Some(true));
        assert!(desktop_restored, "system desktop did not restore");
    }
}
