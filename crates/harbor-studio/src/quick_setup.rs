//! First-run choices and the four-feature desktop preset.
use harbor_app_preferences::shell_state::ShellState;

pub const ONBOARDING_VERSION: u16 = 1;

pub fn configure_minimal_shell(state: &mut ShellState) {
    state.minimal_beauty_enabled = true;
    state.desktop_style = "fusion".into();
    state.menubar_enabled = false;
    state.island_enabled = true;
    state.island_auto_hide = false;
    state.taskbar_enabled = true;
    state.taskbar_effect = "default".into();
    state.taskbar_auto_hide = true;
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
    let first = data.organizer_boxes.first().ok_or("无法创建桌面收纳分类")?;
    let key = format!("organizer:{}", first.id);
    data.auto_restore_widgets = true;
    if !data.open_widgets.contains(&key) {
        data.open_widgets.push(key.clone());
    }
    Ok(key)
}

pub fn open_organizer(key: &str) -> Result<(), String> {
    if crate::is_glass_widget_running(key) {
        return Ok(());
    }
    let kind = key.to_string();
    std::thread::Builder::new().name("harbor-minimal-organizer".into()).spawn(move || {
        if let Err(error) = crate::run_glass_widget(&kind) {
            harbor_app_preferences::runtime_log::error("organizer", &error);
            if !crate::is_any_organizer_running() {
                let _ = crate::desktop_tools::set_desktop_icons_hidden(false);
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
    fn minimal_preset_is_idempotent_and_preserves_wallpaper_and_personal_choices() {
        let mut state = ShellState { live_wallpaper_path: "D:/personal.mp4".into(),
            desktop_style: "macos".into(), menubar_enabled: true, ..ShellState::default() };
        let original = state.clone();
        configure_minimal_shell(&mut state);
        assert!(state.island_enabled && state.taskbar_fully_hidden && !state.menubar_enabled);
        assert!(!state.island_auto_hide);
        assert_eq!(state.live_wallpaper_path, original.live_wallpaper_path);
        assert_eq!(state.live_wallpaper_muted, original.live_wallpaper_muted);
        assert_eq!(state.global_hotkeys_enabled, original.global_hotkeys_enabled);
        let once = state.clone();
        configure_minimal_shell(&mut state);
        assert_eq!(state, once);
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
                    ("island.running", state["activityIsland"]["running"].as_bool(), true),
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
                if saved.island_auto_hide || saved.live_wallpaper_path != before.live_wallpaper_path {
                    return Err("常驻灵动岛或壁纸偏好不正确".into());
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
        let _ = crate::desktop_tools::apply_taskbar_policy(before_taskbar.enabled,
            &before_taskbar.effect, before_taskbar.system_auto_hide, before_taskbar.fully_hidden);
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
