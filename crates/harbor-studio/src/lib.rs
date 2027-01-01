pub mod apps;
pub mod audio;
pub mod backup;
pub mod bridge;
mod build_info;
pub use build_info::build_info;
#[cfg(windows)]
pub use build_info::verify_running_copy;
pub mod desktop_tools;
pub mod diagnostics;
pub mod live_wallpaper;
mod music;
pub mod network_acceleration;
pub mod radio;
pub mod quick_setup;
mod spotlight;
mod static_wallpaper;
mod surface_editor;
pub mod tray_popup;
pub mod updater;
pub mod wallpaper_downloader;
pub mod wallpaper_online;
pub mod wallpaper_storage;
pub mod widget_store;
#[cfg(windows)]
mod host;

static APP_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Registers the host binary version (e.g. `0.7.1`) so Studio,
/// diagnostics and the GitHub auto-updater always report the real app version.
pub fn set_app_version(version: &str) {
    let clean = version.trim();
    if !clean.is_empty() {
        let _ = APP_VERSION.set(clean.to_string());
    }
}

pub fn app_version() -> &'static str {
    APP_VERSION
        .get()
        .map(String::as_str)
        .unwrap_or("unknown")
}

pub use live_wallpaper::{
    current_status as current_live_wallpaper_status, restore_saved_live_wallpaper_async,
    stop_live_wallpaper, stop_live_wallpaper_for_shutdown, toggle_live_wallpaper_paused,
};
pub use wallpaper_storage::scan_wallpaper_library_now;

#[cfg(windows)]
pub use host::{notify_studio_download_progress, notify_studio_state_changed};

#[cfg(not(windows))]
pub fn notify_studio_state_changed() {}

#[cfg(not(windows))]
pub fn notify_studio_download_progress() {}

#[cfg(windows)]
pub fn webview2_runtime_version() -> Option<String> {
    static CACHED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
            use webview2_com::Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString;
            use windows_core::{PCWSTR, PWSTR};

            unsafe {
                let mut version_ptr = PWSTR::null();
                if GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version_ptr)
                    .is_ok()
                    && !version_ptr.is_null()
                {
                    let text = version_ptr.to_string().ok();
                    windows::Win32::System::Com::CoTaskMemFree(Some(version_ptr.0 as _));
                    return text.filter(|s| !s.is_empty());
                }
            }
            None
        }
        )
        .clone()
}

#[cfg(not(windows))]
pub fn webview2_runtime_version() -> Option<String> {
    None
}

#[cfg(windows)]
pub fn run_activity_island() -> Result<(), String> {
    harbor_activity_island::run_notifying(notify_studio_state_changed)
}

pub fn run_studio(initial_page: Option<&str>) -> Result<(), String> {
    #[cfg(windows)]
    {
        let page = bridge::normalize_page(initial_page.unwrap_or("overview")).to_string();
        host::run_host(host::HostKind::Studio { initial_page: page })
    }
    #[cfg(not(windows))]
    {
        let _ = initial_page;
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_quick_center(anchor: Option<[i32; 4]>) -> Result<(), String> {
    #[cfg(windows)]
    {
        host::run_host(host::HostKind::QuickCenter { anchor })
    }
    #[cfg(not(windows))]
    {
        let _ = anchor;
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_launcher() -> Result<(), String> {
    #[cfg(windows)]
    {
        host::run_host(host::HostKind::Launcher)
    }
    #[cfg(not(windows))]
    {
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_spotlight() -> Result<(), String> {
    #[cfg(windows)]
    {
        host::run_host(host::HostKind::Spotlight)
    }
    #[cfg(not(windows))]
    {
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_glass_widget(kind: &str) -> Result<(), String> {
    open_glass_widget(kind, true)
}

pub fn show_glass_widget(kind: &str) -> Result<(), String> {
    open_glass_widget(kind, false)
}

fn open_glass_widget(kind: &str, toggle: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let clean = widget_store::canonical_widget_key(kind);
        host::run_host(host::HostKind::Widget { kind: clean, toggle })
    }
    #[cfg(not(windows))]
    {
        let _ = (kind, toggle);
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_tray_popup(anchor: Option<[i32; 4]>) -> Result<(), String> {
    #[cfg(windows)]
    {
        let shell = harbor_app_preferences::shell_state::load_from_env();
        if shell.dock_style() != harbor_app_preferences::shell_state::DockStyle::Smooth
            && !shell.taskbar_fully_hidden
            && tray_popup::open_native_tray_overflow(anchor) {
            return Ok(());
        }
        host::run_host(host::HostKind::TrayPopup { anchor, favorites: false })
    }
    #[cfg(not(windows))]
    {
        let _ = anchor;
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_tray_favorites(anchor: Option<[i32; 4]>) -> Result<(), String> {
    #[cfg(windows)]
    return host::run_host(host::HostKind::TrayPopup { anchor, favorites: true });
    #[cfg(not(windows))]
    run_tray_popup(anchor)
}

pub fn prewarm_launcher_catalog() {
    apps::prewarm_catalog();
}

pub fn is_organizer_box_running(box_id: &str) -> bool {
    is_glass_widget_running(&format!("organizer:{box_id}"))
}

pub fn is_any_organizer_running() -> bool {
    #[cfg(windows)]
    {
        host::is_any_organizer_running()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn close_all_organizer_widgets() -> Result<usize, String> {
    #[cfg(windows)]
    {
        host::close_all_organizer_widgets()
    }
    #[cfg(not(windows))]
    {
        Ok(0)
    }
}

pub fn is_glass_widget_running(kind: &str) -> bool {
    #[cfg(windows)]
    {
        host::is_glass_widget_running(kind)
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
        false
    }
}

pub fn close_glass_widget(kind: &str) -> bool {
    #[cfg(windows)]
    {
        host::close_glass_widget(kind)
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
        false
    }
}

pub fn close_all_glass_widgets() {
    #[cfg(windows)]
    host::close_all_glass_widgets();
}

pub fn close_all_glass_widgets_preserve_session() {
    #[cfg(windows)]
    host::close_all_glass_widgets_preserve_session();
}

pub fn restore_saved_glass_widgets() {
    #[cfg(windows)]
    {
        let data = widget_store::load();
        if !data.auto_restore_widgets || data.open_widgets.is_empty() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("harbor-widgets-restore".to_string())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(750));
                let current = widget_store::load();
                if !current.auto_restore_widgets {
                    return;
                }
                for kind in current.restore_keys() {
                    if desktop_tools::session::paused() {
                        break;
                    }
                    if widget_store::is_organizer_kind(&kind) {
                        let saved = widget_store::load();
                        if !saved.auto_restore_widgets || !saved.open_widgets.contains(&kind) {
                            continue;
                        }
                        if let Err(error) = quick_setup::open_organizer(&kind)
                            .and_then(|()| desktop_tools::icon_policy::reopen_organizer())
                        {
                            harbor_app_preferences::runtime_log::error("organizer", error);
                        }
                        continue;
                    }
                    if !is_glass_widget_running(&kind) {
                        let k = kind.clone();
                        let _ = std::thread::Builder::new()
                            .name(format!("harbor-widget-{k}"))
                            .spawn(move || {
                                let _ = run_glass_widget(&k);
                            });
                        std::thread::sleep(std::time::Duration::from_millis(140));
                    }
                }
            });
    }
}

pub fn broadcast_glass_widgets_refresh() {
    #[cfg(windows)]
    host::broadcast_glass_widgets_refresh();
}

fn check_widget_catalog(entries: &[serde_json::Value]) -> Result<usize, String> {
    let gallery = widget_store::all_widget_kinds();
    let mut missing: std::collections::BTreeSet<_> = gallery.iter().copied().collect();
    missing.extend(["activity-island", "organizer"]);
    for entry in entries {
        let key = entry["key"].as_str().ok_or("组件目录缺少标识")?;
        let flag = entry["flag"].as_str().ok_or("组件目录缺少启动参数")?;
        if !missing.remove(key) {
            return Err(format!("组件目录存在未知或重复项：{key}"));
        }
        let matched = match key {
            "activity-island" => flag == "--activity-island",
            "organizer" => flag == "--organizer",
            _ => widget_store::kind_for_flag(flag) == Some(key),
        };
        if !matched || !bridge::is_allowlisted_flag(flag) {
            return Err(format!("组件入口不匹配：{key} → {flag}"));
        }
    }
    if !missing.is_empty() {
        return Err(format!("组件目录缺少：{missing:?}"));
    }
    Ok(gallery.len())
}

pub fn self_check() -> Result<String, String> {
    #[cfg(all(windows, target_env = "msvc"))]
    updater::check_running_version()?;
    let mut bridge = bridge::StudioBridge::new("overview");
    let state = bridge.full_state_json();
    if state["app"]["version"] != app_version() || state["update"]["currentVersion"] != app_version() {
        return Err("主控台与更新器的程序版本不一致".into());
    }
    let entries = state["widgets"].as_array().ok_or("未读取到组件目录")?;
    let registered = entries.len();
    let widgets = check_widget_catalog(entries)?;
    let (_, rejected) = bridge.handle_message(r#"{"id":"chk","action":"launchPanel","payload":{"flag":"cmd.exe"}}"#);
    if rejected["ok"].as_bool() != Some(false) {
        return Err("白名单校验未生效".into());
    }
    let version = webview2_runtime_version().unwrap_or_else(|| "missing".into());
    let br_avail = state["brightness"]["available"].as_bool().unwrap_or(false);
    let br_pct = state["brightness"]["percent"].as_u64().unwrap_or(0);
    let br_label = state["brightness"]["label"].as_str().unwrap_or("");
    let is_laptop = state["hardwareEnv"]["isLaptop"].as_bool().unwrap_or(false);
    let dual_gpu = state["hardwareEnv"]["dualGpu"].as_bool().unwrap_or(false);
    let overlays = state["hardwareEnv"]["overlayToolsRunning"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0);
    let wifi_label = state["radio"]["wifi"]["stateLabel"].as_str().unwrap_or("");
    let bt_label = state["radio"]["bluetooth"]["stateLabel"].as_str().unwrap_or("");
    let mut br_write_note = String::new();
    if std::env::var("HARBORDOCK_TEST_BRIGHTNESS").as_deref() == Ok("1") && br_avail {
        let orig = br_pct.min(100) as u8;
        let probe = if orig > 5 { orig - 1 } else { orig + 1 };
        audio::set_display_brightness(probe)?;
        std::thread::sleep(std::time::Duration::from_millis(120));
        let mid = audio::read_display_brightness().percent;
        audio::set_display_brightness(orig)?;
        std::thread::sleep(std::time::Duration::from_millis(120));
        let restored = audio::read_display_brightness().percent;
        if mid != probe {
            return Err(format!(
                "亮度写入未生效：目标 {probe}%，实测回读 {mid}%（原值 {orig}%）"
            ));
        }
        br_write_note = format!(", brightnessWrite=OK({orig}->{mid}->{restored})");
    }
    Ok(format!(
        "harbor-studio self-check OK (widgets={widgets}, registered={registered}, webview2={version}, brightness={br_avail}:{br_pct}%[{br_label}]{br_write_note}, laptop={is_laptop}, dualGpu={dual_gpu}, overlays={overlays}, wifi=[{wifi_label}], bt=[{bt_label}])"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_webview2_runtime_safely() {
        let v = webview2_runtime_version();
        #[cfg(windows)]
        assert!(v.is_some(), "expected WebView2 runtime on this Windows machine");
    }

    #[test]
    fn studio_self_check_passes() {
        let summary = self_check().expect("self check should pass");
        assert!(summary.contains("harbor-studio self-check OK (widgets=12, registered=14,"));
    }

    #[test]
    fn home_wallpaper_picker_backfills_all_six_slots() {
        let html = include_str!("ui/studio.html");
        assert!(
            html.contains("function pickHomeWallpapers("),
            "studio.html should define pickHomeWallpapers"
        );
        assert!(
            html.contains("toggleHomeCarouselWallpaper") && html.contains("clearHomeCarouselWallpapers"),
            "studio.html should wire home carousel custom selection RPCs"
        );
        assert!(
            !html.contains("locals.filter(f => f.kind === 'video' || f.kind === 'gif').slice(0, 3)"),
            "studio.html must not hard-cap live home wallpapers to 3 when static slots are empty"
        );
    }

    #[test]
    fn update_channel_and_mirror_controls_are_wired_in_studio_ui() {
        let html = include_str!("ui/studio.html");
        for token in [
            "setUpdateChannelConfig",
            "addUpdateMirror",
            "removeUpdateMirror",
            "toggleUpdateMirror",
            "moveUpdateMirror",
            "resetUpdateMirrors",
            "probeUpdateChannels",
            "sortUpdateMirrorsBySpeed",
            "updMirrorLimitInput",
            "updChannelMeta",
        ] {
            assert!(
                html.contains(token),
                "studio.html should wire update channel control `{token}`"
            );
        }
    }

    #[test]
    fn all_embedded_ui_stylesheets_have_balanced_braces() {
        let surfaces = [
            ("studio.html", include_str!("ui/studio.html")),
            ("quick_center.html", include_str!("ui/quick_center.html")),
            ("launcher.html", include_str!("ui/launcher.html")),
            ("spotlight.html", include_str!("ui/spotlight.html")),
            ("tray_popup.html", include_str!("ui/tray_popup.html")),
            ("glass_widget.html", include_str!("ui/glass_widget.html")),
        ];
        for (name, html) in surfaces {
            let start = html.find("<style").unwrap_or_else(|| panic!("{name} missing <style>"));
            let tag_end = html[start..].find('>').unwrap() + start + 1;
            let end = html[tag_end..].find("</style>").unwrap() + tag_end;
            let css = &html[tag_end..end];
            let mut depth: i32 = 0;
            let mut in_comment = false;
            let bytes = css.as_bytes();
            let mut idx = 0;
            while idx < bytes.len() {
                if !in_comment && idx + 1 < bytes.len() && bytes[idx] == b'/' && bytes[idx + 1] == b'*' {
                    in_comment = true;
                    idx += 2;
                    continue;
                }
                if in_comment {
                    if idx + 1 < bytes.len() && bytes[idx] == b'*' && bytes[idx + 1] == b'/' {
                        in_comment = false;
                        idx += 2;
                    } else {
                        idx += 1;
                    }
                    continue;
                }
                if bytes[idx] == b'{' {
                    depth += 1;
                } else if bytes[idx] == b'}' {
                    depth -= 1;
                    assert!(depth >= 0, "{name} has unmatched closing brace in <style>");
                }
                idx += 1;
            }
            assert_eq!(depth, 0, "{name} has unclosed CSS brace (depth={depth})");
        }
    }
}
