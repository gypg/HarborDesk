use crate::apps::AppCatalog;
use harbor_app_preferences::{
    local_app_data_from_env, resolve_data_root_from_env, resolve_wallpaper_root_from_env,
    runtime::{broadcast_preferences_changed, resolve_theme_palette},
    Language, Preferences, Store as PrefStore, Theme,
};
use harbor_dock_appearance::{
    Preferences as DockAppearancePrefs, Preset as DockPreset, Store as DockAppearanceStore,
};
use harbor_dock_startup::{Mode as StartupMode, Store as StartupStore};
use harbor_dock_theme::{
    Preferences as DockThemePrefs, Preset as DockThemePreset, Store as DockThemeStore,
};
use harbor_performance_panel::{shared_system_sampler, Metrics, SamplingSubscription, WindowsSampler};
use harbor_wallpaper_core::{builtin_dynamic_catalog, LibraryStore as WallpaperLibraryStore};
use harbor_weather_panel::Store as WeatherStore;
use harbor_widget_style::{Kind as WidgetKind, Material as WidgetMaterial, Store as WidgetStyleStore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryPayload {
    pub cpu_percent: Option<f64>,
    pub cpu_active_cores: Option<f64>,
    pub cpu_logical_cores: u32,
    pub cpu_freq_mhz: Option<u32>,
    pub cpu_base_freq_mhz: Option<u32>,
    pub cpu_power_watts: Option<f64>,
    pub cpu_temp_c: Option<u32>,
    pub memory_percent: Option<f64>,
    pub memory_used_gb: Option<f64>,
    pub memory_total_gb: Option<f64>,
    pub gpu_percent: Option<f64>,
    pub gpu_vram_percent: Option<f64>,
    pub gpu_vram_used_gb: Option<f64>,
    pub gpu_vram_total_gb: Option<f64>,
    pub gpu_freq_mhz: Option<u32>,
    pub gpu_max_freq_mhz: Option<u32>,
    pub gpu_power_watts: Option<f64>,
    pub gpu_power_limit_watts: Option<f64>,
    pub gpu_temp_c: Option<u32>,
    pub gpu_fan_percent: Option<u32>,
    pub system_power_watts: Option<f64>,
    pub net_down_kbs: Option<f64>,
    pub net_up_kbs: Option<f64>,
    pub cpu_ready: bool,
    pub gpu_ready: bool,
}

#[derive(Default)]
struct StateCache {
    brightness: Option<(Instant, crate::audio::BrightnessState)>,
    audio_outputs: Option<(Instant, Vec<crate::audio::AudioOutputDevice>)>,
    audio_sessions: Option<(Instant, Vec<crate::audio::AppAudioSession>)>,
    desktop_revision: u64,
    organizer_revision: u64,
    organizer_paths: BTreeMap<String, Vec<String>>,
    widget_box: crate::desktop_tools::organizer::BoxSnapshot,
    hardware_env: Option<(Instant, Value)>,
    radio: Option<(Instant, Value)>,
    telemetry_at: Option<Instant>,
}

impl StateCache {
    fn invalidate_volatile(&mut self) {
        self.audio_outputs = None;
        self.audio_sessions = None;
    }

    fn update_organizer_paths(&mut self, boxes: Vec<crate::widget_store::OrganizerBox>) {
        let paths = boxes.into_iter().map(|entry| (entry.id, entry.paths)).collect();
        if self.organizer_paths != paths {
            self.organizer_paths = paths;
            self.organizer_revision += 1;
        }
    }

    fn invalidate_for_action(&mut self, action: &str) {
        match action {
            "refresh" => {
                self.brightness = None;
                self.audio_outputs = None;
                self.audio_sessions = None;
                self.hardware_env = None;
                self.radio = None;
            }
            "setSystemBrightness" => {
                self.brightness = None;
            }
            "setRadioState" | "connectWifi" | "disconnectWifi" | "refreshRadio" => {
                self.radio = None;
            }
            "setGpuPreference" => {
                self.hardware_env = None;
            }
            "setAudioOutput"
            | "setSystemVolume"
            | "toggleSystemMute"
            | "setAppAudioVolume"
            | "setAppAudioMute" => {
                self.audio_outputs = None;
                self.audio_sessions = None;
            }
            "refreshDesktopItems"
            | "autoOrganizeDesktop"
            | "setOrganizerAutoNew"
            | "collectDesktopGames" => {
                self.desktop_revision += 1;
            }
            _ => {}
        }
    }
}

pub struct StudioBridge {
    music: crate::music::Session,
    sampler: SamplingSubscription<WindowsSampler>,
    last_telemetry: TelemetryPayload,
    dock_edge: String,
    dock_reflection: bool,
    initial_page: String,
    widget_kind: Option<String>,
    studio_theme: String,
    apps: AppCatalog,
    tray: crate::tray_popup::TrayCatalog,
    organizer_undo: Option<crate::widget_store::OrganizerMove>,
    spotlight: crate::spotlight::Catalog,
    spotlight_files: crate::spotlight::files::Search,
    cache: StateCache,
}

#[derive(Clone, Copy, Debug)]
pub struct StudioThemeMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub dark: bool,
    pub bg: &'static str,
    pub surface: &'static str,
    pub accent: &'static str,
    pub dock_preset: &'static str,
}

pub const STUDIO_THEMES: &[StudioThemeMeta] = &[
    StudioThemeMeta {
        id: "obsidian",
        name: "曜石哑光",
        subtitle: "Lume 哑光黑 · 蔚蓝点缀（默认）",
        dark: true,
        bg: "#121214",
        surface: "#1c1c20",
        accent: "#0a84ff",
        dock_preset: "original",
    },
    StudioThemeMeta {
        id: "porcelain",
        name: "晴空浅白",
        subtitle: "Lume 浅蓝晨光 · 洁净通透",
        dark: false,
        bg: "#f5f5f7",
        surface: "#ffffff",
        accent: "#0a84ff",
        dock_preset: "light_blue",
    },
    StudioThemeMeta {
        id: "nordic-slate",
        name: "冰川灰蓝",
        subtitle: "冷调石墨 · 冰青高对比",
        dark: true,
        bg: "#131820",
        surface: "#1b222d",
        accent: "#38bdf8",
        dock_preset: "original",
    },
    StudioThemeMeta {
        id: "matcha-mist",
        name: "森系青苔",
        subtitle: "松墨深绿 · 翡翠自然质感",
        dark: true,
        bg: "#101715",
        surface: "#17221e",
        accent: "#34d399",
        dock_preset: "original",
    },
    StudioThemeMeta {
        id: "warm-sand",
        name: "暖瓷米白",
        subtitle: "素纸暖白 · 陶土琥珀强调",
        dark: false,
        bg: "#f6f3ed",
        surface: "#fffdf9",
        accent: "#d97706",
        dock_preset: "light_blue",
    },
    StudioThemeMeta {
        id: "amber-espresso",
        name: "琥珀暗木",
        subtitle: "暖炭桌面 · 琥珀金质感",
        dark: true,
        bg: "#161311",
        surface: "#211c19",
        accent: "#f59e0b",
        dock_preset: "original",
    },
    StudioThemeMeta {
        id: "lume-violet",
        name: "极夜星紫",
        subtitle: "Lume 经典深紫夜色主题",
        dark: true,
        bg: "#13121b",
        surface: "#1d1b29",
        accent: "#8b7cf6",
        dock_preset: "dark_violet",
    },
];

pub fn find_studio_theme(id: &str) -> &'static StudioThemeMeta {
    STUDIO_THEMES
        .iter()
        .find(|t| t.id == id)
        .unwrap_or(&STUDIO_THEMES[0])
}

fn studio_theme_path() -> Option<PathBuf> {
    let base = local_app_data_from_env()?;
    Some(base.join("HarborDesk").join("Studio").join("studio_theme.json"))
}

pub fn load_studio_theme_id() -> String {
    let Some(path) = studio_theme_path() else {
        return STUDIO_THEMES[0].id.to_string();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return STUDIO_THEMES[0].id.to_string();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return STUDIO_THEMES[0].id.to_string();
    };
    val.get("theme")
        .and_then(Value::as_str)
        .map(|s| find_studio_theme(s).id.to_string())
        .unwrap_or_else(|| STUDIO_THEMES[0].id.to_string())
}

fn save_studio_theme_id(id: &str) -> Result<(), String> {
    let path = studio_theme_path().ok_or_else(|| "未找到 LOCALAPPDATA 目录".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建主题目录失败：{e}"))?;
    }
    let payload = json!({ "theme": id }).to_string();
    std::fs::write(&path, payload).map_err(|e| format!("保存主题失败：{e}"))
}

impl StudioBridge {
    pub(crate) fn prefer_tray_favorites(&mut self) {
        self.tray.smooth = true;
        self.tray.start_favorites = true;
    }

    pub fn new(initial_page: &str) -> Self {
        Self::with_telemetry(initial_page, true)
    }

    pub(crate) fn with_telemetry(initial_page: &str, enabled: bool) -> Self {
        let mut sampler = shared_system_sampler().subscribe();
        sampler.set_active(enabled);
        let last_telemetry = metrics_to_payload(&Metrics::default());
        let studio_theme = load_studio_theme_id();
        let shell_state = harbor_app_preferences::shell_state::load_from_env();
        let smooth = shell_state.dock_style() == harbor_app_preferences::shell_state::DockStyle::Smooth;
        Self {
            music: crate::music::Session::default(),
            sampler,
            last_telemetry,
            dock_edge: shell_state.dock_edge,
            dock_reflection: shell_state.dock_reflection,
            initial_page: normalize_page(initial_page).to_string(),
            widget_kind: None,
            studio_theme,
            apps: AppCatalog::new(),
            tray: crate::tray_popup::TrayCatalog::new(smooth),
            organizer_undo: None,
            spotlight: crate::spotlight::Catalog::default(),
            spotlight_files: crate::spotlight::files::Search::default(),
            cache: StateCache::default(),
        }
    }

    pub fn new_widget(kind: &str) -> Self {
        let key = crate::widget_store::canonical_widget_key(kind);
        let mut bridge = Self::with_telemetry("widgets", key == "performance");
        bridge.widget_kind = Some(key);
        bridge
    }

    pub(crate) fn set_telemetry_active(&mut self, active: bool) {
        if self.sampler.set_active(active) {
            self.cache.telemetry_at = None;
            self.last_telemetry = metrics_to_payload(&Metrics::default());
        }
    }

    fn current_widget_material(&self, kind: &str) -> String {
        for &(key, wk, _, _, _) in ALL_WIDGET_KINDS {
            if key == kind {
                if let Ok(store) = WidgetStyleStore::open_default(wk) {
                    let p = store.preferences();
                    if let Some(a) = p.appearances.get(p.theme).or_else(|| p.appearances.first()) {
                        return widget_material_code(a.material).to_string();
                    }
                }
            }
        }
        WidgetStyleStore::open_default(WidgetKind::Clock)
            .ok()
            .and_then(|s| {
                let p = s.preferences();
                p.appearances
                    .get(p.theme)
                    .or_else(|| p.appearances.first())
                    .map(|a| widget_material_code(a.material).to_string())
            })
            .unwrap_or_else(|| "liquid-glass".to_string())
    }

    pub fn effective_widget_material(&self, kind: &str) -> String {
        self.current_widget_material(kind)
    }

    pub fn widget_init_json(&mut self) -> Value {
        self.widget_payload(true, None)
    }

    pub fn widget_refresh_json(&mut self) -> Value {
        self.widget_payload(false, None)
    }

    pub(crate) fn organizer_target(&self) -> Option<&str> {
        let home = crate::widget_store::organizer_box_id(self.widget_kind.as_deref()?)?;
        let active = &self.cache.widget_box.id;
        Some(if active.is_empty() { home } else { active })
    }

    #[cfg(windows)]
    pub(crate) fn organizer_snapshot(&self) -> Option<&crate::desktop_tools::organizer::BoxSnapshot> {
        self.organizer_target()?;
        Some(&self.cache.widget_box)
    }

    #[cfg(windows)]
    pub(crate) fn select_organizer_box(&mut self, id: &str) -> Option<Value> {
        self.organizer_target()?;
        if id.is_empty() {
            return None;
        }
        Some(self.widget_payload(false, Some(id)))
    }

    fn attach_organizer_boxes(
        &mut self,
        payload: &mut Value,
        boxes: &[crate::widget_store::OrganizerBox],
        selected: Option<&str>,
        initial: bool,
    ) {
        let Some(home) = self.widget_kind.as_deref().and_then(crate::widget_store::organizer_box_id) else {
            return;
        };
        let target = selected.or_else(|| self.organizer_target()).unwrap_or(home);
        let Some(active) = boxes.iter().find(|entry| entry.id == target)
            .or_else(|| boxes.iter().find(|entry| entry.id == home))
            .or_else(|| boxes.first())
        else {
            return;
        };
        let snapshot = &mut self.cache.widget_box;
        let items = snapshot.refresh(active, initial || selected.is_some());
        payload["organizerBox"] = json!({"id": active.id, "revision": snapshot.revision});
        if let Some(items) = items {
            payload["organizerBox"]["items"] = json!(items);
        }
        payload["allOrganizerBoxes"] = Value::Array(boxes.iter().map(|entry| {
            json!({
                "id": entry.id,
                "title": entry.title,
                "accent": entry.accent,
                "viewMode": entry.view_mode,
                "collapsed": entry.collapsed,
                "canUndoOrder": self.organizer_undo.as_ref().is_some_and(|undo| undo.can_undo(entry)),
            })
        }).collect());
    }

    fn widget_payload(&mut self, initial: bool, selected: Option<&str>) -> Value {
        let kind = self.widget_kind.clone().unwrap_or_else(|| "clock".to_string());
        let theme = load_studio_theme_id();
        let snapshot = crate::widget_store::load_status();
        let mut store = snapshot.data;
        let placement = store
            .placements
            .get(&kind)
            .cloned()
            .unwrap_or_default();
        let scale_percent = if placement.scale_percent == 0 {
            100
        } else {
            crate::widget_store::clamp_widget_scale(placement.scale_percent)
        };
        let mat = placement
            .material_override
            .clone()
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| self.current_widget_material(&kind));
        let mut payload = json!({
            "type": if initial { "widgetInit" } else { "widgetRefresh" },
            "language": language_code(harbor_app_preferences::load_from_env().language),
            "kind": kind,
            "studioTheme": theme,
            "material": mat,
            "materialOverride": placement.material_override.unwrap_or_default(),
            "topmost": placement.topmost,
            "locked": placement.locked,
            "scalePercent": scale_percent,
            "organizerAutoNew": store.organizer_auto_new.is_some(),
        });
        if self.organizer_target().is_some() {
            if store.organizer_boxes.is_empty() {
                store.organizer_boxes = crate::desktop_tools::build_auto_organizer_boxes();
            }
            self.attach_organizer_boxes(&mut payload, &store.organizer_boxes, selected, initial);
        } else if initial {
            store.organizer_boxes.clear();
            store.organizer_auto_new = None;
            store.clear_reference_undo(None);
            payload["widgetData"] = json!(store);
        }
        if initial {
            payload["storeWarning"] = json!(snapshot.warning);
            payload["canRestoreBackup"] = json!(snapshot.can_restore);
            if kind == "performance" {
                payload["telemetry"] = json!(self.poll_telemetry());
            }
        }
        payload
    }

    pub fn spotlight_init_json(&self) -> Value {
        let shell = harbor_app_preferences::shell_state::load_from_env();
        json!({
            "type": "spotlightInit",
            "language": language_code(harbor_app_preferences::load_from_env().language),
            "desktopStyle": shell.desktop_style,
            "dark": find_studio_theme(&load_studio_theme_id()).dark,
        })
    }

    pub fn launcher_init_json(&mut self) -> Value {
        let theme = load_studio_theme_id();
        let apps = self.apps.to_json();
        json!({
            "type": "launcherInit",
            "language": language_code(harbor_app_preferences::load_from_env().language),
            "studioTheme": theme,
            "apps": apps,
        })
    }

    pub fn poll_telemetry(&mut self) -> TelemetryPayload {
        if let Some(m) = self.sampler.tick() {
            self.last_telemetry = metrics_to_payload(&m);
            self.cache.telemetry_at = Some(Instant::now());
        }
        self.last_telemetry.clone()
    }

    pub fn invalidate_volatile_caches(&mut self, desktop_changed: bool) {
        self.cache.invalidate_volatile();
        if desktop_changed {
            self.cache.desktop_revision += 1;
        }
    }

    fn collect_organizer_status(&mut self) -> OrganizerStatus {
        let desktop_icons = crate::desktop_tools::read_desktop_icons_status();
        let widget_store_data = crate::widget_store::load();
        let reference_undo = widget_store_data.reference_undo_summary();
        let boxes = widget_store_data.organizer_boxes;
        let games_target = crate::widget_store::games_target_title(&boxes).map(str::to_owned);
        let organizer_boxes: Vec<Value> = boxes
            .iter()
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "title": entry.title,
                    "category": entry.category,
                    "accent": entry.accent,
                    "count": entry.paths.len(),
                    "viewMode": entry.view_mode,
                    "collapsed": entry.collapsed,
                    "running": crate::is_organizer_box_running(&entry.id),
                })
            })
            .collect();
        self.cache.update_organizer_paths(boxes);
        OrganizerStatus {
            desktop_icons,
            organizer_revision: self.cache.organizer_revision,
            organizer_boxes,
            single_window: widget_store_data.organizer_single_window,
            auto_new: widget_store_data.organizer_auto_new.is_some(),
            games_target,
            reference_undo,
            auto_restore_widgets: widget_store_data.auto_restore_widgets,
            saved_open_count: widget_store_data.open_widgets.len(),
        }
    }

    pub fn full_state_json(&mut self) -> Value {
        let telemetry = match self.cache.telemetry_at {
            Some(ts) if ts.elapsed() < Duration::from_millis(900) => self.last_telemetry.clone(),
            _ => self.poll_telemetry(),
        };
        let prefs = harbor_app_preferences::load_from_env();
        let palette = resolve_theme_palette(prefs.ui_theme);
        self.studio_theme = load_studio_theme_id();
        let active_theme = find_studio_theme(&self.studio_theme);
        let themes_json: Vec<Value> = STUDIO_THEMES
            .iter()
            .map(|t| {
                json!({
                    "id": t.id,
                    "name": t.name,
                    "subtitle": t.subtitle,
                    "dark": t.dark,
                    "bg": t.bg,
                    "surface": t.surface,
                    "accent": t.accent,
                })
            })
            .collect();
        let build = crate::build_info();
        let wallpaper_dir = resolve_wallpaper_root_from_env()
            .map(|p| p.display().to_string())
            .unwrap_or_default();

        let shell_state = harbor_app_preferences::shell_state::load_from_env();
        let profile = shell_state.dock_profile();
        let saved_material = DockAppearanceStore::open_profile(profile)
            .ok()
            .and_then(|store| store.prefs())
            .map(|p| dock_preset_key(p.0))
            .unwrap_or("liquid");

        let saved_dock_theme = DockThemeStore::open_profile(profile)
            .ok()
            .and_then(|store| store.prefs())
            .map(|p| match p.0 {
                DockThemePreset::DarkViolet => "dark_violet",
                DockThemePreset::LightBlue => "light_blue",
            })
            .unwrap_or("original");

        let startup_mode = dock_startup_store()
            .and_then(|s| s.read().ok())
            .map(|m| match m {
                StartupMode::Edge => "edge",
                StartupMode::Window => "window",
            })
            .unwrap_or("edge");

        let widgets = collect_widgets();
        let now_inst = Instant::now();
        let wallpapers = collect_wallpapers(&wallpaper_dir);
        let weather = collect_weather();
        let account = collect_account();
        let dock_running = is_dock_running();
        let dock_visible = is_dock_visible();
        let pin_count = harbor_dock_pins::store::directory()
            .and_then(|dir| harbor_dock_pins::store::load(&dir))
            .ok()
            .map(|layout| layout.pin_count());
        let island_running = is_activity_island_running();
        self.dock_edge = shell_state.dock_edge.clone();
        self.dock_reflection = shell_state.dock_reflection;
        let audio = crate::audio::read_master_audio();
        let audio_outputs = match &self.cache.audio_outputs {
            Some((ts, val)) if ts.elapsed() < Duration::from_secs(6) => val.clone(),
            _ => {
                let fresh = crate::audio::list_audio_output_devices();
                self.cache.audio_outputs = Some((now_inst, fresh.clone()));
                fresh
            }
        };
        let audio_device_name = audio_outputs
            .iter()
            .find(|d| d.is_default)
            .or_else(|| audio_outputs.first())
            .map(|d| d.name.clone())
            .unwrap_or_default();
        let audio_sessions = match &self.cache.audio_sessions {
            Some((ts, val)) if ts.elapsed() < Duration::from_secs(4) => val.clone(),
            _ => {
                let fresh = crate::audio::list_app_audio_sessions();
                self.cache.audio_sessions = Some((now_inst, fresh.clone()));
                fresh
            }
        };
        let brightness = match &self.cache.brightness {
            Some((ts, val)) if ts.elapsed() < Duration::from_secs(12) => val.clone(),
            _ => {
                let fresh = crate::audio::read_display_brightness();
                self.cache.brightness = Some((now_inst, fresh.clone()));
                fresh
            }
        };
        let taskbar = crate::desktop_tools::read_taskbar_status();
        let organizer = self.collect_organizer_status();
        let hardware_env = match &self.cache.hardware_env {
            Some((ts, val)) if ts.elapsed() < Duration::from_secs(30) => val.clone(),
            _ => {
                let fresh = crate::diagnostics::query_hardware_environment();
                self.cache.hardware_env = Some((now_inst, fresh.clone()));
                fresh
            }
        };
        let radio = match &self.cache.radio {
            Some((ts, val)) if ts.elapsed() < Duration::from_secs(15) => val.clone(),
            _ => {
                let fresh = serde_json::to_value(crate::radio::read_radio_summary(false))
                    .unwrap_or(Value::Null);
                self.cache.radio = Some((now_inst, fresh.clone()));
                fresh
            }
        };

        let startup = read_autostart_status();

        json!({
            "type": "state",
            "initialPage": self.initial_page,
            "app": {
                "coexist": build.coexist,
                "onboardingVersion": shell_state.onboarding_version,
                "onboardingStatus": shell_state.onboarding_status,
                "minimalBeautyEnabled": shell_state.minimal_beauty_enabled,
                "version": build.version,
                "releaseChannel": build.release_channel,
                "buildNumber": build.build_number,
                "executablePath": build.executable_path,
                "executableSha256": build.executable_sha256,
                "webview2Version": crate::webview2_runtime_version().unwrap_or_default(),
                "language": language_code(prefs.language),
                "uiTheme": theme_code(prefs.ui_theme),
                "studioTheme": active_theme.id,
                "studioThemeName": active_theme.name,
                "resolvedDark": active_theme.dark,
                "prefDark": palette.dark,
                "highContrast": palette.high_contrast,
                "interfaceScale": prefs.interface_scale,
                "autostart": startup.registered && !startup.disabled,
                "autostartRequested": prefs.autostart,
                "autostartKnown": startup.known,
                "autostartRegistered": startup.registered,
                "autostartDisabledByWindows": startup.disabled,
                "autostartCommandMismatch": startup.mismatch,
                "autostartLegacy": startup.legacy,
                "startupEntry": std::env::args_os().nth(1).is_some_and(|flag| flag == "--startup"),
                "balancedMode": prefs.balanced_mode,
                "desktopScene": shell_state.desktop_scene,
                "gameMode": prefs.game_mode,
                "autoGameMode": prefs.auto_game_mode,
                "gamePrograms": prefs.game_programs,
                "updateReminders": prefs.update_reminders,
                "dataDirectory": build.data_directory,
                "wallpaperDirectory": wallpaper_dir,
            },
            "dock": {
                "material": saved_material,
                "edge": shell_state.dock_edge,
                "reflection": shell_state.dock_reflection,
                "motion": shell_state.dock_motion(),
                "size": shell_state.dock_size(),
                "minimumLength": dock_minimum_length(),
                "theme": saved_dock_theme,
                "wallpaperTint": shell_state.dock_wallpaper_tint(),
                "startupMode": startup_mode,
                "running": dock_running,
                "visible": dock_visible,
                "topmost": shell_state.dock_topmost,
                "mode": shell_state.dock_mode,
                "pinCount": pin_count,
                "pinLimit": shell_state.dock_pin_limit,
                "smoothLayout": harbor_app_preferences::smooth_layout::load_from_env(),
                "smoothJoined": shell_state.smooth_joined,
                "maxPins": harbor_dock_pins::MAX_PINS,
                "recentApps": shell_state.dock_recent_apps,
                "recycleBin": shell_state.dock_recycle_bin(),
            },
            "desktopStyle": shell_state.desktop_style,
            "desktopLayout": crate::quick_setup::layout_options(&shell_state),
            "hotCorners": shell_state.hot_corners(),
            "cornerDelays": harbor_app_preferences::shell_state::HotCorners::DELAYS,
            "shellDisplayMode": shell_state.shell_display_mode,
            "hardwareEnv": hardware_env,
            "quickCenter": crate::surface_editor::quick_center(&shell_state, prefs.language),
            "menuBar": {
                "editor": crate::surface_editor::menu_bar(&shell_state, prefs.language),
                "running": is_menubar_running(),
                "enabled": shell_state.menubar_enabled,
                "topmost": shell_state.menubar_topmost,
                "autoHide": shell_state.menubar_auto_hide,
            },
            "activityIsland": {
                "running": island_running,
                "topmost": is_activity_island_topmost(),
                "autoHide": shell_state.island_auto_hide,
                "shape": shell_state.island_shape,
                "material": shell_state.island_material,
                "hideFullscreen": shell_state.island_hide_fullscreen,
                "hoverExpand": shell_state.island_hover_expand,
                "showBattery": shell_state.island_show_battery,
                "scalePercent": shell_state.island_scale_percent,
                "offsetX": shell_state.island_offset_x,
                "topY": shell_state.island_top_y,
                "centered": shell_state.island_offset_x == 0 && shell_state.island_top_y.is_none(),
            },
            "audio": {
                "available": audio.available,
                "volume": audio.volume,
                "muted": audio.muted,
                "deviceName": audio_device_name,
                "outputs": audio_outputs,
                "sessions": audio_sessions,
            },
            "brightness": brightness,
            "radio": radio,
            "taskbar": taskbar,
            "desktopIcons": organizer.desktop_icons,
            "desktopRevision": self.cache.desktop_revision,
            "organizerRevision": organizer.organizer_revision,
            "organizerBoxes": organizer.organizer_boxes,
            "organizerSingleWindow": organizer.single_window,
            "organizerAutoNew": organizer.auto_new,
            "organizerGamesTarget": organizer.games_target,
            "organizerReferenceUndo": organizer.reference_undo,
            "hotkeys": read_hotkeys_snapshot(shell_state.global_hotkeys_enabled && !build.coexist),
            "widgetPrefs": {
                "autoRestore": organizer.auto_restore_widgets,
                "savedOpenCount": organizer.saved_open_count,
            },
            "widgets": widgets,
            "wallpapers": wallpapers,
            "weather": weather,
            "account": account,
            "themes": themes_json,
            "telemetry": telemetry,
            "update": crate::updater::state_json(),
            "networkAcceleration": crate::network_acceleration::state_json(),
        })
    }

    pub fn handle_message(&mut self, raw: &str) -> (Option<WindowCommand>, Value) {
        let req: BridgeRequest = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(e) => {
                harbor_app_preferences::runtime_log::error(
                    "studio-rpc",
                    format!("收到非法 JSON 请求：{e}"),
                );
                return (
                    None,
                    json!({ "type": "result", "ok": false, "error": format!("无效请求：{e}") }),
                );
            }
        };
        let action_name = req.action.clone();
        let (cmd, resp) = self.handle_message_inner(req);
        if resp.get("ok").and_then(Value::as_bool) == Some(false) {
            let err_msg = resp
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("未知错误");
            let comp = crate::diagnostics::component_for_rpc_action(&action_name);
            harbor_app_preferences::runtime_log::error(
                comp,
                format!("RPC `{action_name}` 失败：{err_msg}"),
            );
        }
        (cmd, resp)
    }

    fn handle_message_inner(&mut self, req: BridgeRequest) -> (Option<WindowCommand>, Value) {
        let id = req.id.clone();
        if harbor_app_preferences::trial::active() && req.changes_windows_desktop() {
            return (None, json!({"type":"result", "replyTo":id, "ok":false,
                "error":harbor_app_preferences::trial::READ_ONLY}));
        }
        self.cache.invalidate_for_action(&req.action);
        match req.action.as_str() {
            "getNetworkAcceleration" => (None, json!({"type":"result", "replyTo":id, "ok":true,
                "networkAcceleration":crate::network_acceleration::state_json()})),
            "scanNetworkAcceleration" => {
                match crate::network_acceleration::start_scan() {
                    Ok(()) => (None, json!({"type":"result", "replyTo":id, "ok":true,
                        "networkAcceleration":crate::network_acceleration::state_json()})),
                    Err(e) => (None, json!({"type":"result", "replyTo":id, "ok":false,"error":e})),
                }
            }
            "disableNetworkAcceleration" => {
                match harbor_app_preferences::shell_state::update_in_env(|s| {
                    s.network_mode = "auto".to_string();
                    s.cloudflare_acceleration_enabled = false;
                }) {
                    Ok(_) => (None, json!({"type":"result", "replyTo":id, "ok":true,
                        "networkAcceleration":crate::network_acceleration::state_json(),"toast":"已恢复智能自动与系统默认线路"})),
                    Err(e) => (None, json!({"type":"result", "replyTo":id, "ok":false,"error":e})),
                }
            }
            "setNetworkConfig" => {
                let mode = req
                    .payload
                    .get("networkMode")
                    .and_then(Value::as_str)
                    .unwrap_or("auto");
                let custom_proxy = req.payload.get("customProxyUrl").and_then(Value::as_str);
                match crate::network_acceleration::set_network_config(mode, custom_proxy) {
                    Ok(net) => {
                        let toast = match net["networkMode"].as_str().unwrap_or("auto") {
                            "cloudflare-direct" => "已切换为直连优选模式（不走系统代理）",
                            "custom-proxy" => "已启用自定义代理线路",
                            _ => "已切换为智能自动网络模式",
                        };
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "networkAcceleration": net,
                                "toast": toast
                            }),
                        )
                    }
                    Err(err) => (
                        None,
                        json!({"type": "result", "replyTo": id, "ok": false, "error": err}),
                    ),
                }
            }
            "finishOnboarding" => {
                let skipped = req.payload.get("skipped").and_then(Value::as_bool).unwrap_or(false);
                match harbor_app_preferences::shell_state::update_in_env(|s| {
                    s.onboarding_version = crate::quick_setup::ONBOARDING_VERSION;
                    s.onboarding_status = if skipped { "skipped" } else { "completed" }.into();
                }) {
                    Ok(_) => (None, json!({"type":"result", "replyTo":id, "ok":true, "state":self.full_state_json()})),
                    Err(e) => (None, json!({"type":"result", "replyTo":id, "ok":false, "error":e})),
                }
            }
            "applyMinimalBeauty" => {
                match apply_minimal_beauty() {
                    Ok(()) => (None, json!({"type":"result", "replyTo":id, "ok":true,
                        "toast": if is_menubar_running() { "macOS 经典已就绪：顶栏、Dock、任务栏隐藏与桌面收纳" } else { "海港融合已就绪：灵动岛、Dock、任务栏隐藏与桌面收纳" }, "state":self.full_state_json()})),
                    Err(e) => (None, json!({"type":"result", "replyTo":id, "ok":false, "error":e, "state":self.full_state_json()})),
                }
            }
            "restoreSystemDesktop" => {
                let show = req.payload["showSystemItems"].as_bool() == Some(true);
                let preferences = harbor_app_preferences::shell_state::update_in_env(|state| {
                    state.minimal_beauty_enabled = false;
                    state.desktop_icons_auto_hide = false;
                    state.desktop_icons_double_click = false;
                    state.desktop_icons_manual_hidden = false;
                    state.organizer_hide_icons_on_restore = false;
                    state.static_wallpaper_path.clear();
                    state.live_wallpaper_path.clear();
                });
                let widgets = crate::close_all_organizer_widgets();
                crate::stop_live_wallpaper_for_shutdown();
                let taskbar = crate::desktop_tools::reset_taskbar(show);
                let wallpaper = crate::static_wallpaper::restore_session();
                let icons = if show {
                    crate::desktop_tools::set_desktop_icons_hidden(false).map(|_| ())
                } else {
                    crate::desktop_tools::reset_desktop_icons()
                };
                let mut errors = [icons, taskbar.map(|_| ()), wallpaper, preferences.map(|_| ()), widgets.map(|_| ())]
                    .into_iter().filter_map(Result::err).collect::<Vec<_>>();
                let state = self.full_state_json();
                let taskbar_ready = state["taskbar"]["systemAutoHide"].is_boolean();
                let still_hidden = state["taskbar"]["systemAutoHide"] == true
                    || (taskbar_ready && state["taskbar"]["systemVisible"] == false)
                    || state["desktopIcons"]["hidden"] == true || state["desktopIcons"]["systemHidden"] == true;
                if errors.is_empty() && state["desktopIcons"]["shellReady"] != true {
                    errors.push("桌面尚未就绪，请在资源管理器启动后重试".into());
                }
                if show && still_hidden && errors.is_empty() {
                    errors.push("Windows 仍有隐藏设置，请等桌面就绪后重试".into());
                }
                if errors.is_empty() {
                    let toast = if still_hidden {
                        "已关闭美化，Windows 仍有隐藏设置"
                    } else if !taskbar_ready {
                        "已关闭美化并恢复桌面图标。暂时读不到任务栏状态，请在资源管理器就绪后复查。"
                    } else {
                        "已恢复系统任务栏、桌面图标和壁纸，并关闭对应的启动设置"
                    };
                    (None, json!({"type":"result", "replyTo":id, "ok":true,
                        "offerVisible":!show && still_hidden, "taskbarConfirmed":taskbar_ready,
                        "toast":toast, "state":state}))
                } else {
                    (None, json!({"type":"result", "replyTo":id, "ok":false, "offerVisible":!show && still_hidden,
                        "error":errors.join("；"), "state":state}))
                }
            }
            "getState" | "refreshDesktopItems" => {
                let mut payload = self.full_state_json();
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("replyTo".into(), json!(id));
                }
                (None, payload)
            }
            "getOrganizerPaths" => (None, json!({
                "type": "result", "replyTo": id, "ok": true,
                "organizerRevision": self.cache.organizer_revision,
                "paths": self.cache.organizer_paths,
            })),
            "getTaskbarStatus" => (None, json!({
                "type": "result",
                "replyTo": id,
                "ok": true,
                "taskbar": crate::desktop_tools::read_taskbar_status(),
            })),
            "getOrganizerStatus" => {
                let organizer = self.collect_organizer_status();
                (None, json!({
                    "type": "result",
                    "replyTo": id,
                    "ok": true,
                    "desktopIcons": organizer.desktop_icons,
                    "organizerRevision": organizer.organizer_revision,
                    "organizerBoxes": organizer.organizer_boxes,
                    "organizerSingleWindow": organizer.single_window,
                    "organizerAutoNew": organizer.auto_new,
                    "organizerGamesTarget": organizer.games_target,
                    "organizerReferenceUndo": organizer.reference_undo,
                }))
            }
            "getAccountStatus" => (None, json!({"type":"result", "replyTo":id, "ok":true, "account":collect_account()})),
            "getTelemetry" => {
                let t = self.poll_telemetry();
                (None, json!({ "type": "telemetry", "replyTo": id, "telemetry": t }))
            }
            "windowCommand" => {
                let cmd = req.payload.get("cmd").and_then(Value::as_str).unwrap_or("");
                let parsed = match cmd {
                    "minimize" => Some(WindowCommand::Minimize),
                    "maximize" => Some(WindowCommand::MaximizeToggle),
                    "close" => Some(WindowCommand::Close),
                    "startDrag" => Some(WindowCommand::StartDrag),
                    "startResize" => {
                        let edge = req.payload.get("edge").and_then(Value::as_str).unwrap_or("bottomRight");
                        let hit = match edge {
                            "left" => 10usize,        // HTLEFT
                            "right" => 11usize,       // HTRIGHT
                            "top" => 12usize,         // HTTOP
                            "topLeft" => 13usize,     // HTTOPLEFT
                            "topRight" => 14usize,    // HTTOPRIGHT
                            "bottom" => 15usize,      // HTBOTTOM
                            "bottomLeft" => 16usize,  // HTBOTTOMLEFT
                            _ => 17usize,             // HTBOTTOMRIGHT
                        };
                        Some(WindowCommand::StartResize { hit })
                    }
                    _ => None,
                };
                (
                    parsed,
                    json!({ "type": "result", "replyTo": id, "ok": parsed.is_some() }),
                )
            }
            "setDockMaterial" => {
                let material = req
                    .payload
                    .get("material")
                    .and_then(Value::as_str)
                    .unwrap_or("liquid");
                let persist = req
                    .payload
                    .get("persist")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                match parse_dock_preset(material) {
                    Some((preset, cmd_id)) => {
                        let mut err_msg = None;
                        if persist {
                            let profile = harbor_app_preferences::shell_state::load_from_env().dock_profile();
                            match DockAppearanceStore::open_profile(profile)
                                .and_then(|mut s| s.save(DockAppearancePrefs(preset)))
                            {
                                Ok(()) => {
                                    send_dock_command(SYNC_DOCK_MATERIAL);
                                }
                                Err(e) => err_msg = Some(e.to_string()),
                            }
                        } else {
                            send_dock_command(cmd_id);
                        }
                        if let Some(err) = err_msg {
                            (
                                None,
                                json!({ "type": "result", "replyTo": id, "ok": false, "error": err }),
                            )
                        } else {
                            let state = self.full_state_json();
                            (
                                None,
                                json!({ "type": "result", "replyTo": id, "ok": true, "toast": format!("Dock 材质已切换为{}", dock_preset_label(preset)), "state": state }),
                            )
                        }
                    }
                    None => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": "未知的 Dock 材质" }),
                    ),
                }
            }
            "setHotCorner" => {
                let style = req.payload["style"].as_str().unwrap_or_default();
                let Some(edit) = CornerEdit::parse(&req.payload) else {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"请选择有效的触发角操作或停留时间"}));
                };
                let saved = harbor_app_preferences::shell_state::update_in_env(|shell| {
                    if shell.desktop_style == style {
                        edit.apply(shell.update_hot_corners());
                    }
                });
                match saved {
                    Err(error) => (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                    Ok(shell) if shell.desktop_style != style => {
                        (None, json!({"type":"result","replyTo":id,"ok":false,"error":"桌面风格已切换，请重新选择","state":self.full_state_json()}))
                    }
                    Ok(_) => {
                        send_dock_command(SYNC_DOCK_BEHAVIOR);
                        (None, json!({"type":"result","replyTo":id,"ok":true,"state":self.full_state_json()}))
                    }
                }
            }
            "previewDockSize" | "setDockSize" => {
                use harbor_app_preferences::shell_state::{save_dock_size, DockSize, DockStyle};
                let preview = req.action == "previewDockSize";
                if preview && req.payload["cancel"] == true {
                    post_dock_command(PREVIEW_DOCK_SIZE, 0);
                    return (None, json!({"type":"result","replyTo":id,"ok":true}));
                }
                let Some(style) = req.payload["style"].as_str().and_then(DockStyle::parse) else {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"未知的桌面风格"}));
                };
                let Some(size) = serde_json::from_value::<DockSize>(req.payload["size"].clone()).ok()
                    .filter(|value| *value == value.constrained(style == DockStyle::Classic)) else {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"Dock 尺寸无效"}));
                };
                if preview {
                    post_dock_command(PREVIEW_DOCK_SIZE, size.preview_code(style) as isize);
                    return (None, json!({"type":"result","replyTo":id,"ok":true}));
                }
                let saved = save_dock_size(style, size);
                send_dock_command(SYNC_DOCK_SIZE);
                match saved {
                    Ok(()) => (None, json!({"type":"result","replyTo":id,"ok":true,"state":self.full_state_json()})),
                    Err(error) => (None, json!({"type":"result","replyTo":id,"ok":false,"error":error,"state":self.full_state_json()})),
                }
            }
            "editDockSize" => {
                let command = if req.payload["plate"] == true { EDIT_DOCK_PLATE } else { EDIT_DOCK_SCALE };
                if dock_minimum_length() == 0 || !is_dock_visible() || !post_dock_command(command, 0) {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"请先显示贴边 Dock"}));
                }
                (None, json!({"type":"result","replyTo":id,"ok":true}))
            }
            "setDockMotion" => {
                let (Some(kind), Some(enabled), Some(style)) = (
                    req.payload["kind"].as_str(), req.payload["enabled"].as_bool(), req.payload["style"].as_str()
                ) else {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"请指定风格、动效及开关状态"}));
                };
                if !matches!(kind, "launch" | "attention" | "edge" | "reduced") || !matches!(style, "fusion" | "macos" | "smooth") {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"未知的风格或动效"}));
                }
                let saved = harbor_app_preferences::shell_state::update_in_env(|shell| {
                    if shell.desktop_style != style {
                        return;
                    }
                    let motion = shell.update_dock_motion();
                    match kind {
                        "launch" => motion.launch = enabled,
                        "attention" => motion.attention = enabled,
                        "edge" => motion.edge = enabled,
                        _ => motion.reduced = enabled,
                    }
                });
                match saved {
                    Err(error) => return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                    Ok(shell) if shell.desktop_style != style => {
                        return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"桌面风格已切换，请重新选择","state":self.full_state_json()}));
                    }
                    _ => send_dock_command(SYNC_DOCK_BEHAVIOR),
                }
                (None, json!({"type":"result","replyTo":id,"ok":true,"state":self.full_state_json()}))
            }
            "saveSmoothLayout" => {
                let Ok(layout) = serde_json::from_value::<SmoothLayoutEdit>(req.payload) else {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":"请选择有效的 Smooth 分区和模块"}));
                };
                if let Err(error) = harbor_app_preferences::smooth_layout::save_from_env(
                    &layout.revision, layout.order, layout.hidden, layout.items,
                ) {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error,
                        "state":self.full_state_json()}));
                }
                send_dock_command(SYNC_SMOOTH_LAYOUT);
                (None, json!({"type":"result", "replyTo":id, "ok":true, "state":self.full_state_json()}))
            }
            "setDockPinLimit" => {
                let Some(limit) = req.payload.get("limit")
                    .and_then(Value::as_u64)
                    .and_then(|value| usize::try_from(value).ok())
                    .filter(|limit| (1..=harbor_dock_pins::MAX_PINS).contains(limit))
                else {
                    let error = format!("请选择 1 到 {} 之间的整数。", harbor_dock_pins::MAX_PINS);
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error}));
                };
                if let Err(error) = harbor_app_preferences::shell_state::update_in_env(|shell| {
                    shell.dock_pin_limit = limit;
                }) {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error}));
                }
                send_dock_command(SYNC_DOCK_BEHAVIOR);
                (None, json!({"type":"result", "replyTo":id, "ok":true, "state":self.full_state_json()}))
            }
            "setDockRecentApps" => {
                let Some(enabled) = req.payload.get("enabled").and_then(Value::as_bool) else {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":"请选择是否显示最近应用"}));
                };
                if let Err(error) = harbor_app_preferences::shell_state::update_in_env(|shell| {
                    shell.dock_recent_apps = enabled;
                }) {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error}));
                }
                send_dock_command(SYNC_DOCK_BEHAVIOR);
                (None, json!({"type":"result", "replyTo":id, "ok":true, "state":self.full_state_json()}))
            }
            "setDockMode" => {
                use harbor_app_preferences::shell_state::DockMode;
                let mode = match req.payload.get("mode").and_then(Value::as_str) {
                    Some("desktop") => DockMode::Desktop,
                    Some("smart") => DockMode::Smart,
                    Some("auto") => DockMode::Auto,
                    _ => return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":"不支持的 Dock 显示方式"})),
                };
                if let Err(error) = harbor_app_preferences::shell_state::update_in_env(|shell| {
                    shell.dock_mode = mode;
                    shell.dock_topmost = false;
                }) {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error}));
                }
                send_dock_command(SYNC_DOCK_BEHAVIOR);
                (None, json!({"type":"result", "replyTo":id, "ok":true, "state":self.full_state_json()}))
            }
            "setDockEdge" => {
                let edge = req
                    .payload
                    .get("edge")
                    .and_then(Value::as_str)
                    .unwrap_or("bottom");
                let cmd = match edge {
                    "bottom" => Some(121),
                    "top" => Some(122),
                    "left" => Some(123),
                    "right" => Some(124),
                    _ => None,
                };
                if let Some(cmd_id) = cmd {
                    self.dock_edge = edge.to_string();
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.dock_edge = edge.to_string();
                    });
                    send_dock_command(cmd_id);
                    let mut state = self.full_state_json();
                    if let Some(obj) = state.get_mut("dock").and_then(Value::as_object_mut) {
                        obj.insert("edge".into(), json!(edge));
                    }
                    (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "toast": "Dock 停靠边缘已更新", "state": state }),
                    )
                } else {
                    (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": "不支持的停靠边" }),
                    )
                }
            }
            "toggleDockReflection" => {
                let shell = harbor_app_preferences::shell_state::load_from_env();
                if shell.desktop_style != "fusion" {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":"当前风格不使用图标倒影"}));
                }
                let next = !shell.dock_reflection;
                if let Err(error) = harbor_app_preferences::shell_state::update_in_env(|state| {
                    state.dock_reflection = next;
                }) {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error}));
                }
                send_dock_command(SYNC_DOCK_BEHAVIOR);
                let state = self.full_state_json();
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "toast": if next { "已开启 Dock 倒影" } else { "已关闭 Dock 倒影" }, "state": state }),
                )
            }
            "setDockWallpaperTint" | "setDockRecycleBin" | "setSmoothJoined" => {
                let recycle_bin = req.action == "setDockRecycleBin";
                let smooth_joined = req.action == "setSmoothJoined";
                let (Some(style @ ("fusion" | "macos" | "smooth")), Some(enabled)) = (
                    req.payload["style"].as_str(), req.payload["enabled"].as_bool()
                ) else {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"请选择桌面风格和开关状态"}));
                };
                if smooth_joined && style != "smooth" {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"连体玻璃带仅用于 Smooth 风格"}));
                }
                let saved = harbor_app_preferences::shell_state::update_in_env(|shell| {
                    if smooth_joined {
                        shell.set_smooth_joined(enabled);
                    } else if recycle_bin {
                        shell.set_dock_recycle_bin(style, enabled);
                    } else {
                        shell.set_dock_wallpaper_tint(style, enabled);
                    }
                });
                match saved {
                    Err(error) => return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                    Ok(shell) if shell.desktop_style != style => {
                        return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"桌面风格已切换，请重新选择","state":self.full_state_json()}));
                    }
                    _ => send_dock_command(if recycle_bin || smooth_joined { SYNC_DOCK_BEHAVIOR } else { SYNC_DOCK_THEME }),
                }
                (None, json!({"type":"result","replyTo":id,"ok":true,"state":self.full_state_json()}))
            }
            "setDockTheme" => {
                let preset_name = req
                    .payload
                    .get("preset")
                    .and_then(Value::as_str)
                    .unwrap_or("original");
                match save_dock_theme(preset_name) {
                    Ok(()) => {
                        let state = self.full_state_json();
                        (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": true, "toast": "Dock 主题配色已应用", "state": state }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e.to_string() }),
                    ),
                }
            }
            "setStartupMode" => {
                let mode_str = req
                    .payload
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("edge");
                let mode = match mode_str {
                    "edge" => StartupMode::Edge,
                    "window" => StartupMode::Window,
                    _ => {
                        return (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": false, "error": "不支持的启动模式" }),
                        );
                    }
                };
                match dock_startup_store()
                    .ok_or_else(|| "找不到配置目录".to_string())
                    .and_then(|s| s.set(mode).map_err(|e| e.to_string()))
                {
                    Ok(()) => {
                        let state = self.full_state_json();
                        (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": true, "toast": "默认启动模式已保存", "state": state }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "setAppAudioVolume" => {
                let pid = req.payload.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
                let proc_name = req.payload.get("processName").and_then(Value::as_str);
                let vol = req
                    .payload
                    .get("volume")
                    .and_then(Value::as_u64)
                    .unwrap_or(50)
                    .min(100) as u8;
                match crate::audio::set_app_audio_volume(pid, proc_name, vol) {
                    Ok(sessions) => {
                        let a = crate::audio::read_master_audio();
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "audio": {
                                    "available": a.available,
                                    "volume": a.volume,
                                    "muted": a.muted,
                                    "sessions": sessions
                                }
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "setAppAudioMute" => {
                let pid = req.payload.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
                let proc_name = req.payload.get("processName").and_then(Value::as_str);
                let muted = req
                    .payload
                    .get("muted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match crate::audio::set_app_audio_mute(pid, proc_name, muted) {
                    Ok(sessions) => {
                        let a = crate::audio::read_master_audio();
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "audio": {
                                    "available": a.available,
                                    "volume": a.volume,
                                    "muted": a.muted,
                                    "sessions": sessions
                                }
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "pauseWallpaperDownload" => {
                let task_id = req.payload.get("taskId").and_then(Value::as_str).unwrap_or("");
                match crate::wallpaper_online::pause_online_download(task_id) {
                    Ok(_) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": "已暂停下载，可随时从断点继续",
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "resumeWallpaperDownload" => {
                let task_id = req.payload.get("taskId").and_then(Value::as_str).unwrap_or("");
                match crate::wallpaper_online::resume_online_download(task_id) {
                    Ok(dl) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": format!("继续下载《{}》", dl.title),
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "cancelWallpaperDownload" => {
                let task_id = req.payload.get("taskId").and_then(Value::as_str).unwrap_or("");
                match crate::wallpaper_online::cancel_online_download(task_id) {
                    Ok(_) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": "已取消下载并清理临时分片",
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "removeWallpaperDownload" => {
                let task_id = req.payload.get("taskId").and_then(Value::as_str).unwrap_or("");
                match crate::wallpaper_downloader::remove_task_record(task_id) {
                    Ok(_) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": "已移除该下载记录",
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "clearFinishedWallpaperDownloads" => {
                match crate::wallpaper_downloader::clear_finished_tasks() {
                    Ok(_) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": "已清空已结束的下载记录",
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "toggleOnlineWallpaperFavorite" => {
                let item_id = req.payload.get("id").and_then(Value::as_str).unwrap_or("");
                match crate::wallpaper_online::toggle_online_favorite(item_id) {
                    Ok(fav) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "favorite": fav,
                            "message": if fav { "已加入在线壁纸收藏" } else { "已取消收藏" },
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "setStudioTheme" => {
                let requested = req
                    .payload
                    .get("theme")
                    .and_then(Value::as_str)
                    .unwrap_or("obsidian");
                let Some(meta) = STUDIO_THEMES.iter().find(|t| t.id == requested) else {
                    return (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": "未知的主题预设" }),
                    );
                };
                if let Err(e) = save_studio_theme_id(meta.id) {
                    return (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    );
                }
                self.studio_theme = meta.id.to_string();
                let pref_theme = if meta.dark { "dark" } else { "light" };
                let _ = apply_preferences_patch(&json!({ "uiTheme": pref_theme }));
                let _ = save_dock_theme(meta.dock_preset);
                send_menubar_command(8101);
                crate::broadcast_glass_widgets_refresh();
                let state = self.full_state_json();
                (
                    Some(WindowCommand::SyncTheme { dark: meta.dark }),
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": format!("已切换主题：{}", meta.name),
                        "state": state
                    }),
                )
            }
            "setDesktopLayout" => {
                let key = req.payload.get("preset").and_then(Value::as_str).unwrap_or("");
                match crate::quick_setup::choose_layout(key) {
                    Ok(mut toast) => {
                        if key != "keep" {
                            if is_dock_running() {
                                send_dock_command(crate::quick_setup::APPLY_SAVED_LAYOUT);
                            } else {
                                toast.push_str("，启动 Dock 时生效");
                            }
                        }
                        (None, json!({"type":"result", "replyTo":id, "ok":true, "toast":toast,
                            "state":self.full_state_json()}))
                    }
                    Err(error) => (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error})),
                }
            }
            "setDesktopStyle" => {
                use harbor_app_preferences::shell_state::DockStyle;
                let Some(style) = req.payload["style"].as_str().and_then(DockStyle::parse) else {
                    return (None, json!({ "type":"result", "replyTo":id, "ok":false, "error":"不支持的桌面风格" }));
                };
                let toast = match style {
                    DockStyle::Classic => "已切换为 macOS 经典风格（顶部状态栏 + Dock）",
                    DockStyle::Fusion => "已切换为海港融合风格（灵动岛 + Dock）",
                    DockStyle::Smooth => "已切换为 Smooth 分区，点击活动胶囊查看详情",
                };
                if let Err(error) = harbor_app_preferences::shell_state::update_in_env(|state| {
                    state.set_dock_style(style);
                }) {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error}));
                }
                let toast = if post_dock_command(crate::quick_setup::APPLY_SAVED_STYLE, 0) {
                    toast
                } else {
                    "桌面风格已保存，启动 Dock 后生效"
                };
                let state = self.full_state_json();
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "toast": toast, "state": state }),
                )
            }
            "editSurface" => {
                let result = crate::surface_editor::parse(&req.payload)
                    .map_err(str::to_string)
                    .and_then(harbor_app_preferences::shell_state::update_in_env);
                if let Err(error) = result {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error}));
                }
                if req.payload["surface"] == "menuBar" {
                    send_menubar_command(8106);
                }
                #[cfg(windows)]
                crate::host::notify_studio_state_changed();
                (None, json!({"type":"result","replyTo":id,"ok":true,"state":self.full_state_json()}))
            }
            action @ ("toggleMenuBar" | "toggleMenuBarTopmost" | "toggleMenuBarAutoHide") => {
                let saved = match harbor_app_preferences::shell_state::update_in_env(|state| match action {
                    "toggleMenuBar" => state.menubar_enabled = !state.menubar_enabled,
                    "toggleMenuBarTopmost" => state.menubar_topmost = !state.menubar_topmost,
                    _ => state.menubar_auto_hide = !state.menubar_auto_hide,
                }) {
                    Ok(saved) => saved,
                    Err(error) => return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error})),
                };
                let toast = match action {
                    "toggleMenuBar" if !is_dock_running() => "顶栏设置已保存，启动 Dock 后生效",
                    "toggleMenuBar" => {
                        send_dock_command(crate::quick_setup::APPLY_SAVED_MENUBAR);
                        if saved.menubar_enabled { "正在开启 macOS 顶部状态栏" } else { "正在关闭 macOS 顶部状态栏" }
                    }
                    "toggleMenuBarTopmost" => {
                        send_menubar_command(8102);
                        if saved.menubar_topmost { "顶部状态栏已设为始终置顶" } else { "顶部状态栏已恢复桌面层模式" }
                    }
                    _ => {
                        send_menubar_command(8104);
                        if saved.menubar_auto_hide { "顶栏自动隐藏，移至顶边滑出" } else { "顶栏已恢复系统工作区占位" }
                    }
                };
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "toast": toast, "state": self.full_state_json() }),
                )
            }
            "getSpotlightIndex" => {
                let response = match self.spotlight.poll(&mut self.apps) {
                    Ok(data) => json!({"type":"spotlightIndex", "replyTo":id, "ok":true, "data":data}),
                    Err(error) => json!({"type":"spotlightIndex", "replyTo":id, "ok":false, "error":error}),
                };
                (None, response)
            }
            "getSpotlightFiles" => {
                let serial = req.payload["serial"].as_u64().unwrap_or_default();
                let query = req.payload["query"].as_str().unwrap_or_default();
                let response = match self.spotlight_files.poll(serial, query) {
                    Ok(data) => json!({"type":"spotlightFiles","serial":serial,"replyTo":id,"ok":true,"data":data}),
                    Err(error) => json!({"type":"spotlightFiles","serial":serial,"replyTo":id,"ok":false,"error":error}),
                };
                (None, response)
            }
            "openSpotlightTarget" => {
                let page = req.payload["page"].as_str().unwrap_or("");
                let outcome = match req.payload["kind"].as_str() {
                    Some("file") => self.spotlight_files.open(&req.payload),
                    Some("folder") => self.spotlight.folder(req.payload["id"].as_u64())
                        .and_then(|path| open_shell_target(&path.to_string_lossy())),
                    Some("windows") => open_windows_settings(page),
                    Some("settings") if normalize_page(page) == page && page != "overview" => {
                        if is_dock_running() {
                            send_dock_command(200 + studio_page_to_code(page));
                            Ok(())
                        } else {
                            launch_allowlisted_panel("--studio", Some(page))
                        }
                    }
                    _ => Err("未找到该设置页".into()),
                };
                match outcome {
                    Ok(()) => (Some(WindowCommand::Close), json!({"type":"result", "replyTo":id, "ok":true})),
                    Err(error) => (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error})),
                }
            }
            "getApps" => {
                let items = self.apps.to_json();
                (
                    None,
                    json!({ "type": "apps", "replyTo": id, "ok": true, "apps": items }),
                )
            }
            "refreshApps" => {
                self.apps.refresh();
                let items = self.apps.to_json();
                (
                    None,
                    json!({ "type": "apps", "replyTo": id, "ok": true, "apps": items }),
                )
            }
            "launchApp" => {
                let Some(app_id) = req.payload.get("id").and_then(Value::as_u64) else {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":"请重新选择应用。"}));
                };
                match self.apps.launch(app_id as usize) {
                    Ok(name) => (
                        Some(WindowCommand::Close),
                        json!({ "type": "result", "replyTo": id, "ok": true, "toast": format!("正在打开 {name}") }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "togglePinApp" => {
                let app_id = req.payload.get("id").and_then(Value::as_u64).unwrap_or(0) as usize;
                match self.apps.toggle_pin(app_id) {
                    Ok((pinned, name)) => {
                        send_dock_command(185);
                        let items = self.apps.to_json();
                        let msg = if pinned {
                            format!("已固定到 Dock：{name}")
                        } else {
                            format!("已从 Dock 移除：{name}")
                        };
                        (
                            None,
                            json!({ "type": "apps", "replyTo": id, "ok": true, "toast": msg, "apps": items }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "toggleFavoriteApp" => {
                let app_id = req.payload.get("id").and_then(Value::as_u64).unwrap_or(0) as usize;
                match self.apps.toggle_favorite(app_id) {
                    Ok((fav, name)) => {
                        let items = self.apps.to_json();
                        let msg = if fav {
                            format!("已加入收藏：{name}")
                        } else {
                            format!("已取消收藏：{name}")
                        };
                        (
                            None,
                            json!({ "type": "apps", "replyTo": id, "ok": true, "toast": msg, "apps": items }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "openAppLocation" => {
                let app_id = req.payload.get("id").and_then(Value::as_u64).unwrap_or(0) as usize;
                match self.apps.open_location(app_id) {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "toast": "已在资源管理器中定位" }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "openAppsFolder" => match open_shell_target("shell:AppsFolder") {
                Ok(()) => (
                    Some(WindowCommand::Close),
                    json!({ "type": "result", "replyTo": id, "ok": true }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "pickGameProgram" => (None, pick_game_program(json!(id))),
            "savePreferences" => match apply_preferences_patch(&req.payload) {
                Ok(theme_changed_dark) => {
                    if let Some(ui) = req.payload.get("uiTheme").and_then(Value::as_str) {
                        let cur = find_studio_theme(&self.studio_theme);
                        if ui == "light" && cur.dark {
                            let _ = save_studio_theme_id("porcelain");
                            self.studio_theme = "porcelain".to_string();
                        } else if ui == "dark" && !cur.dark {
                            let _ = save_studio_theme_id("obsidian");
                            self.studio_theme = "obsidian".to_string();
                        }
                    }
                    let state = self.full_state_json();
                    let wcmd = Some(WindowCommand::SyncTheme {
                        dark: theme_changed_dark,
                    });
                    (
                        wcmd,
                        json!({ "type": "result", "replyTo": id, "ok": true, "toast": "全局偏好已保存并实时同步", "state": state }),
                    )
                }
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "setWidgetMaterial" => {
                let target = req
                    .payload
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("all");
                let mat_str = req
                    .payload
                    .get("material")
                    .and_then(Value::as_str)
                    .unwrap_or("liquid-glass");
                match apply_widget_material(target, mat_str) {
                    Ok(count) => {
                        broadcast_preferences_changed();
                        crate::broadcast_glass_widgets_refresh();
                        let state = self.full_state_json();
                        (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": true, "toast": format!("已同步 {count} 项桌面组件玻璃材质"), "state": state }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "launchPanel" => {
                let flag = req
                    .payload
                    .get("flag")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let extra = req.payload.get("arg").and_then(Value::as_str);
                let studio_redirect: Option<&str> = match flag {
                    "--studio" => Some(normalize_page(extra.unwrap_or("overview"))),
                    "--taskbar" => Some("taskbar"),
                    "--desktop-icons" => Some("desktop-icons"),
                    "--organizer" => Some("organizer"),
                    "--wallpaper" => Some("wallpapers"),
                    "--updates" | "--control-center" | "--settings" => Some("settings"),
                    "--music" => Some("music"),
                    _ => None,
                };
                if let Some(target_page) = studio_redirect {
                    let page = target_page.to_string();
                    let _ = std::thread::Builder::new()
                        .name("harbor-studio".to_string())
                        .spawn(move || {
                            let _ = crate::run_studio(Some(&page));
                        });
                    return (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "toast": "已打开 HarborDock 主控台" }),
                    );
                }
                if let Some(wkind) = crate::widget_store::kind_for_flag(flag) {
                    let was_open = crate::is_glass_widget_running(wkind);
                    let toggle = self.widget_kind.is_none();
                    if let Err(error) = std::thread::Builder::new()
                        .name(format!("harbor-widget-{wkind}"))
                        .spawn(move || {
                            let _ = crate::open_glass_widget(wkind, toggle);
                        })
                    {
                        return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error.to_string()}));
                    }
                    let label = match (was_open, toggle) {
                        (true, true) => "已关闭桌面玻璃组件",
                        (true, false) => "已切换到目标组件",
                        (false, _) => "已开启桌面玻璃组件",
                    };
                    return (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "toast": label,
                        }),
                    );
                }
                if is_dock_running() {
                    let in_proc_cmd = match flag {
                        "--launcher" => Some(180usize),
                        "--activity-island" => Some(181usize),
                        _ => None,
                    };
                    if let Some(cmd_id) = in_proc_cmd {
                        send_dock_command(cmd_id);
                        return (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": true, "toast": "已启动模块" }),
                        );
                    }
                }
                match launch_allowlisted_panel(flag, extra) {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "toast": "已启动模块" }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "toggleActivityIsland" => {
                match toggle_activity_island(true, || launch_allowlisted_panel("--activity-island", None)) {
                    Ok(opening) => (None, json!({
                        "type":"result", "replyTo":id, "ok":true,
                        "toast": if opening { "正在开启灵动岛" } else { "正在关闭灵动岛" }
                    })),
                    Err(error) => (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error})),
                }
            }
            "toggleDock" => {
                if is_dock_running() {
                    let was_visible = is_dock_visible();
                    send_dock_command(182);
                    let mut state = self.full_state_json();
                    if let Some(obj) = state.get_mut("dock").and_then(Value::as_object_mut) {
                        obj.insert("visible".into(), json!(!was_visible));
                    }
                    (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "toast": if was_visible { "已隐藏 Dock 栏" } else { "已显示 Dock 栏" },
                            "state": state
                        }),
                    )
                } else {
                    let _ = launch_allowlisted_panel("--edge-dock", None);
                    let state = self.full_state_json();
                    (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "toast": "已启动贴边 Dock 栏", "state": state }),
                    )
                }
            }
            "toggleDockTopmost" => {
                let was_top = is_dock_topmost();
                if is_dock_running() {
                    send_dock_command(183);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.dock_topmost = !was_top;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("dock").and_then(Value::as_object_mut) {
                    obj.insert("topmost".into(), json!(!was_top));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": if was_top { "Dock 已恢复所选显示方式" } else { "Dock 已切换为始终置顶" },
                        "state": state
                    }),
                )
            }
            "toggleIslandTopmost" => {
                let was_top = is_activity_island_topmost();
                if is_activity_island_running() {
                    send_island_command(7450);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_topmost = !was_top;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("topmost".into(), json!(!was_top));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": if was_top { "灵动岛已切回桌面层（不遮挡窗口，悬停顶边浮起）" } else { "灵动岛已切换为始终置顶" },
                        "state": state
                    }),
                )
            }
            "toggleIslandAutoHide" => {
                let prev = harbor_app_preferences::shell_state::load_from_env().island_auto_hide;
                let next = !prev;
                if is_activity_island_running() {
                    send_island_command(7451);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_auto_hide = next;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("autoHide".into(), json!(next));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": if next { "已开启灵动岛空闲自动贴顶隐去" } else { "已关闭灵动岛自动隐去（常驻显示）" },
                        "state": state
                    }),
                )
            }
            "setIslandShape" => {
                let raw = req.payload.get("shape").and_then(Value::as_str).unwrap_or("capsule");
                let (shape, cmd, label) = if raw.eq_ignore_ascii_case("notch") {
                    ("notch", 7471usize, "贴顶刘海形态")
                } else {
                    ("capsule", 7470usize, "悬浮胶囊形态")
                };
                if is_activity_island_running() {
                    send_island_command(cmd);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_shape = shape.to_string();
                        s.island_top_y = None;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("shape".into(), json!(shape));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": format!("灵动岛已切换为{label}"),
                        "state": state
                    }),
                )
            }
            "setIslandMaterial" => {
                let raw = req.payload.get("material").and_then(Value::as_str).unwrap_or("obsidian");
                let (mat, cmd, label) = match raw.to_ascii_lowercase().as_str() {
                    "liquid" => ("liquid", 7473usize, "液态玻璃"),
                    "frosted" => ("frosted", 7474usize, "磨砂玻璃"),
                    "acrylic" => ("acrylic", 7475usize, "深色亚克力"),
                    _ => ("obsidian", 7472usize, "经典纯黑"),
                };
                if is_activity_island_running() {
                    send_island_command(cmd);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_material = mat.to_string();
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("material".into(), json!(mat));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": format!("灵动岛材质已切换为{label}"),
                        "state": state
                    }),
                )
            }
            "toggleIslandFullscreenHide" => {
                let prev = harbor_app_preferences::shell_state::load_from_env().island_hide_fullscreen;
                let next = !prev;
                if is_activity_island_running() {
                    send_island_command(7476);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_hide_fullscreen = next;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("hideFullscreen".into(), json!(next));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": if next { "已开启全屏游戏/视频自动避让" } else { "已关闭全屏自动避让" },
                        "state": state
                    }),
                )
            }
            "toggleIslandHoverExpand" => {
                let prev = harbor_app_preferences::shell_state::load_from_env().island_hover_expand;
                let next = !prev;
                if is_activity_island_running() {
                    send_island_command(7477);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_hover_expand = next;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("hoverExpand".into(), json!(next));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": if next { "已开启鼠标悬停自动展开" } else { "已关闭悬停自动展开" },
                        "state": state
                    }),
                )
            }
            "toggleIslandShowBattery" => {
                let prev = harbor_app_preferences::shell_state::load_from_env().island_show_battery;
                let next = !prev;
                if is_activity_island_running() {
                    send_island_command(7478);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_show_battery = next;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("showBattery".into(), json!(next));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": if next { "已开启灵动岛缩略电量胶囊" } else { "已关闭缩略电量胶囊" },
                        "state": state
                    }),
                )
            }
            "setIslandScale" => {
                let percent = req
                    .payload
                    .get("percent")
                    .and_then(Value::as_u64)
                    .unwrap_or(100) as u16;
                let allowed: [u16; 5] = [75, 100, 125, 150, 200];
                let Some(idx) = allowed.iter().position(|&v| v == percent) else {
                    return (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": "仅支持 75% / 100% / 125% / 150% / 200% 缩放" }),
                    );
                };
                if is_activity_island_running() {
                    send_island_command(7440 + idx as usize);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_scale_percent = percent;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("scalePercent".into(), json!(percent));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": format!("灵动岛缩放已调整为 {percent}%"),
                        "state": state
                    }),
                )
            }
            "resetIslandPosition" => {
                if is_activity_island_running() {
                    send_island_command(7454);
                } else {
                    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                        s.island_offset_x = 0;
                        s.island_top_y = None;
                    });
                }
                let mut state = self.full_state_json();
                if let Some(obj) = state.get_mut("activityIsland").and_then(Value::as_object_mut) {
                    obj.insert("offsetX".into(), json!(0));
                    obj.insert("topY".into(), Value::Null);
                    obj.insert("centered".into(), json!(true));
                }
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": "灵动岛已重置到顶部居中",
                        "state": state
                    }),
                )
            }
            "setSystemVolume" => {
                let vol = req
                    .payload
                    .get("volume")
                    .and_then(Value::as_u64)
                    .unwrap_or(50)
                    .min(100) as u8;
                match crate::audio::set_master_volume(vol) {
                    Ok(a) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "audio": { "available": a.available, "volume": a.volume, "muted": a.muted }
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "toggleSystemMute" => match crate::audio::toggle_master_mute() {
                Ok(a) => (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "audio": { "available": a.available, "volume": a.volume, "muted": a.muted }
                    }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "setAudioOutput" => {
                let dev_id = req
                    .payload
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match crate::audio::set_default_audio_output(dev_id) {
                    Ok(outputs) => {
                        let a = crate::audio::read_master_audio();
                        let dev_name = outputs
                            .iter()
                            .find(|d| d.is_default)
                            .map(|d| d.name.clone())
                            .unwrap_or_default();
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "audio": {
                                    "available": a.available,
                                    "volume": a.volume,
                                    "muted": a.muted,
                                    "deviceName": dev_name,
                                    "outputs": outputs
                                }
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "setSystemBrightness" => {
                let pct = req
                    .payload
                    .get("percent")
                    .and_then(Value::as_u64)
                    .unwrap_or(75)
                    .min(100) as u8;
                match crate::audio::set_display_brightness(pct) {
                    Ok(br) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "brightness": br
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "openSystemSettings" => {
                let page = req
                    .payload
                    .get("page")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match open_windows_settings(page) {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "openFolder" => {
                let target = req
                    .payload
                    .get("target")
                    .and_then(Value::as_str)
                    .unwrap_or("data");
                match open_known_folder(target) {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "setTaskbarPolicy" => {
                use crate::desktop_tools::TaskbarMode;
                let cur = crate::desktop_tools::read_taskbar_status();
                let enabled = req
                    .payload
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(cur.enabled);
                let effect = req
                    .payload
                    .get("effect")
                    .and_then(Value::as_str)
                    .unwrap_or(&cur.effect);
                let mode = requested_taskbar_mode(cur.mode(), &req.payload);
                match crate::desktop_tools::apply_taskbar_mode(enabled, effect, mode) {
                    Ok(_) => {
                        let msg = if !enabled {
                            "已关闭任务栏美化，恢复系统默认外观"
                        } else if mode == TaskbarMode::HiddenExpanded {
                            "已完全隐藏任务栏并开启系统自动隐藏。已有窗口可还原后重新最大化"
                        } else if mode == TaskbarMode::Hidden {
                            "已完全隐藏系统任务栏"
                        } else if mode == TaskbarMode::AutoHide {
                            "已应用任务栏美化并开启自动隐藏"
                        } else {
                            match effect {
                                "blur" => "已应用任务栏磨砂毛玻璃效果",
                                "acrylic" => "已应用任务栏亚克力质感",
                                "default" => "已切换为系统默认任务栏材质",
                                _ => "已应用透明任务栏效果",
                            }
                        };
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "message": msg,
                                "state": self.full_state_json(),
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "toggleTaskbarQuick" => {
                let cur = crate::desktop_tools::read_taskbar_status();
                let next_enabled = !cur.enabled;
                match crate::desktop_tools::apply_taskbar_mode(next_enabled, &cur.effect, cur.mode()) {
                    Ok(_) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": if next_enabled { "已启用保存的任务栏设置" } else { "已恢复原任务栏设置" },
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "resetTaskbar" => match crate::desktop_tools::reset_taskbar(true).and_then(|status| {
                if status.system_auto_hide == Some(false) && status.system_visible {
                    Ok(())
                } else {
                    Err("无法确认任务栏常显，请在 Windows 资源管理器就绪后重试".into())
                }
            }) {
                Ok(_) => (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": "已恢复 Windows 系统默认任务栏",
                        "state": self.full_state_json(),
                    }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "toggleDesktopIcons" => match crate::desktop_tools::toggle_desktop_icons() {
                Ok(st) => (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": if st.hidden { "已隐藏桌面图标，畅享纯净壁纸" } else { "已恢复显示桌面图标" },
                        "state": self.full_state_json(),
                    }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "setDesktopIconsHidden" => {
                let hide = req
                    .payload
                    .get("hidden")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match crate::desktop_tools::set_desktop_icons_hidden(hide) {
                    Ok(st) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": if st.hidden { "已隐藏桌面图标" } else { "已恢复显示桌面图标" },
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "saveDesktopIconsPrefs" => {
                let dbl = req.payload.get("doubleClickHide").and_then(Value::as_bool);
                let idle = req.payload.get("autoHideIdle").and_then(Value::as_bool);
                let secs = req
                    .payload
                    .get("idleSeconds")
                    .and_then(Value::as_u64)
                    .map(|v| v as u16);
                match crate::desktop_tools::save_desktop_icons_prefs(dbl, idle, secs) {
                    Ok(_) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": "图标显隐已更新，Dock 运行时关闭主控台仍然生效",
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "openDesktopItem" => {
                let path = req
                    .payload
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match crate::desktop_tools::open_shell_uri_or_path(path) {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "message": "已打开桌面项目" }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "revealDesktopItem" => {
                let path = req
                    .payload
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match crate::desktop_tools::reveal_in_explorer(path) {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "openDesktopFolder" => {
                let result = crate::desktop_tools::organizer::desktop_folder()
                    .ok_or_else(|| "无法定位桌面目录".to_owned())
                    .and_then(|target| crate::desktop_tools::open_shell_uri_or_path(&target.to_string_lossy()));
                match result {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "previewWallpaperFile" | "cancelWallpaperPreview" => {
                let result = if req.action == "cancelWallpaperPreview" {
                    crate::static_wallpaper::end_preview().map(|preserved| {
                        if preserved > 0 { "已还原预览，保留了在其他程序中更换的壁纸".to_owned() }
                        else { "已结束壁纸预览".to_owned() }
                    })
                } else {
                    let selection = match req.payload["path"].as_str().filter(|path| !path.is_empty()) {
                        Some(path) => Ok(Some(path.to_owned())),
                        None => crate::desktop_tools::pick_wallpaper_file_dialog(),
                    };
                    selection.and_then(|selected| match selected {
                        Some(path) => crate::static_wallpaper::preview(&path),
                        None => Ok("已取消选择".into()),
                    })
                };
                let state = self.full_state_json();
                match result {
                    Ok(message) => (None, json!({"type":"result","replyTo":id,"ok":true,"message":message,"state":state})),
                    Err(error) => (None, json!({"type":"result","replyTo":id,"ok":false,"error":error,"state":state})),
                }
            }
            "applyWallpaperFile" => {
                let path = req
                    .payload
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if crate::live_wallpaper::is_live_wallpaper_path(path) {
                    let muted = req
                        .payload
                        .get("muted")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    match crate::live_wallpaper::start_live_wallpaper(path, muted) {
                        Ok(status) => {
                            crate::wallpaper_storage::remember_downloaded_wallpaper(&status.path);
                            (
                                None,
                                json!({
                                    "type": "result",
                                    "replyTo": id,
                                    "ok": true,
                                    "message": format!("已启用桌面动态壁纸：{}", status.file_name),
                                    "state": self.full_state_json(),
                                }),
                            )
                        }
                        Err(e) => (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                        ),
                    }
                } else {
                    match crate::static_wallpaper::set_system(path) {
                        Ok(applied) => {
                            crate::wallpaper_storage::remember_downloaded_wallpaper(&applied);
                            (
                                None,
                                json!({
                                    "type": "result",
                                    "replyTo": id,
                                    "ok": true,
                                    "message": format!("已设为系统桌面壁纸：{applied}"),
                                    "state": self.full_state_json(),
                                }),
                            )
                        }
                        Err(e) => (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                        ),
                    }
                }
            }
            "pickWallpaperFile" => match crate::desktop_tools::pick_wallpaper_file_dialog() {
                Ok(Some(chosen)) => {
                    crate::wallpaper_storage::remember_downloaded_wallpaper(&chosen);
                    if crate::live_wallpaper::is_live_wallpaper_path(&chosen) {
                        match crate::live_wallpaper::start_live_wallpaper(&chosen, true) {
                            Ok(status) => (
                                None,
                                json!({
                                    "type": "result",
                                    "replyTo": id,
                                    "ok": true,
                                    "message": format!("已导入并启用动态壁纸：{}", status.file_name),
                                    "state": self.full_state_json(),
                                }),
                            ),
                            Err(e) => (
                                None,
                                json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                            ),
                        }
                    } else {
                        match crate::static_wallpaper::set_system(&chosen) {
                            Ok(_) => (
                                None,
                                json!({
                                    "type": "result",
                                    "replyTo": id,
                                    "ok": true,
                                    "message": "已设为桌面壁纸，退出还原，下次启动重新应用",
                                    "state": self.full_state_json(),
                                }),
                            ),
                            Err(e) => (
                                None,
                                json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                            ),
                        }
                    }
                }
                Ok(None) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "stopLiveWallpaper" => {
                let stopped = crate::live_wallpaper::stop_live_wallpaper();
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": if stopped { "已停止动态壁纸并还原系统静态壁纸" } else { "当前未运行动态壁纸" },
                        "state": self.full_state_json(),
                    }),
                )
            }
            "toggleLiveWallpaperMute" => {
                let cur = crate::live_wallpaper::current_status();
                let next_muted = req
                    .payload
                    .get("muted")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cur.muted);
                match crate::live_wallpaper::set_live_wallpaper_muted(next_muted) {
                    Ok(st) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": if st.muted { "动态壁纸已静音" } else { "动态壁纸已开启声音" },
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "toggleLiveWallpaperPause" => {
                let res = if let Some(p) = req.payload.get("paused").and_then(Value::as_bool) {
                    crate::live_wallpaper::set_live_wallpaper_manual_paused(p)
                } else {
                    crate::live_wallpaper::toggle_live_wallpaper_paused()
                };
                match res {
                    Ok(st) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": if !st.active {
                                "当前未运行动态壁纸".to_string()
                            } else if st.manual_paused {
                                "已手动暂停动态壁纸".to_string()
                            } else {
                                format!("动态壁纸状态：{}", st.pause_label)
                            },
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "setLiveWallpaperPausePolicy" => {
                let cur = crate::live_wallpaper::current_status();
                let pf = req
                    .payload
                    .get("pauseFullscreen")
                    .and_then(Value::as_bool)
                    .unwrap_or(cur.pause_fullscreen);
                let pm = req
                    .payload
                    .get("pauseMaximized")
                    .and_then(Value::as_bool)
                    .unwrap_or(cur.pause_maximized);
                let pb = req
                    .payload
                    .get("pauseBattery")
                    .and_then(Value::as_bool)
                    .unwrap_or(cur.pause_battery);
                let _ = crate::live_wallpaper::set_live_wallpaper_pause_policy(pf, pm, pb);
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": "动态壁纸智能暂停策略已更新",
                        "state": self.full_state_json(),
                    }),
                )
            }
            "setLiveWallpaperDisplayMode" => {
                let mode = req
                    .payload
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("primary");
                let st = match crate::live_wallpaper::set_live_wallpaper_display_mode(mode) {
                    Ok(status) => status,
                    Err(error) => return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error})),
                };
                let msg = match st.display_mode.as_str() {
                    "span" => "动态壁纸已切换为跨屏全景铺满",
                    m if m.starts_with("monitor:") || m.starts_with("display:") => "已切换动态壁纸目标显示器",
                    _ => "动态壁纸已切换为仅主显示器",
                };
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": msg,
                        "state": self.full_state_json(),
                    }),
                )
            }
            "setShellDisplayMode" => {
                let raw_mode = req
                    .payload
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("primary");
                let mode = harbor_app_preferences::display::normalize_mode(raw_mode, "cursor");
                let mode = harbor_app_preferences::display::upgrade_mode(&mode, &harbor_app_preferences::display::connected());
                let saved = match harbor_app_preferences::shell_state::update_in_env(|s| s.shell_display_mode = mode) {
                    Ok(saved) => saved,
                    Err(error) => return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error})),
                };
                broadcast_preferences_changed();
                let msg = match saved.shell_display_mode.as_str() {
                    "cursor" => "顶栏与灵动岛已设为跟随鼠标所在屏幕",
                    m if m.starts_with("monitor:") || m.starts_with("display:") => "顶栏与灵动岛已切换至指定显示器",
                    _ => "顶栏与灵动岛已切换为仅主显示器",
                };
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": msg,
                        "state": self.full_state_json(),
                    }),
                )
            }
            "setGpuPreference" => {
                let mode = req
                    .payload
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("system_default");
                match crate::diagnostics::set_current_exe_gpu_preference(mode) {
                    Ok(msg) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": msg,
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "refreshRadio" => {
                let scan = req
                    .payload
                    .get("scanWifi")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let radio = crate::radio::read_radio_summary(scan);
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "radio": radio,
                    }),
                )
            }
            "setRadioPower" => {
                let kind = req
                    .payload
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let enabled = req
                    .payload
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                match crate::radio::set_radio_power(kind, enabled) {
                    Ok(msg) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": msg,
                            "radio": crate::radio::read_radio_summary(false),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": false,
                            "error": e,
                            "radio": crate::radio::read_radio_summary(false),
                        }),
                    ),
                }
            }
            "connectWifi" => {
                let profile = req
                    .payload
                    .get("profileName")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let ssid = req
                    .payload
                    .get("ssid")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match crate::radio::connect_wifi(profile, ssid) {
                    Ok(msg) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": msg,
                            "radio": crate::radio::read_radio_summary(false),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": false,
                            "error": e,
                            "radio": crate::radio::read_radio_summary(false),
                        }),
                    ),
                }
            }
            "disconnectWifi" => match crate::radio::disconnect_wifi() {
                Ok(msg) => (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": msg,
                        "radio": crate::radio::read_radio_summary(false),
                    }),
                ),
                Err(e) => (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": false,
                        "error": e,
                        "radio": crate::radio::read_radio_summary(false),
                    }),
                ),
            },
            "setGlobalHotkeysEnabled" => {
                let enabled = req
                    .payload
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
                    s.global_hotkeys_enabled = enabled;
                });
                send_dock_command(197);
                std::thread::sleep(std::time::Duration::from_millis(80));
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": if enabled { "已开启全局系统快捷键" } else { "已关闭全局系统快捷键" },
                        "state": self.full_state_json(),
                    }),
                )
            }
            "setLiveWallpaperEngine" => {
                let engine = req
                    .payload
                    .get("engine")
                    .and_then(Value::as_str)
                    .unwrap_or("auto");
                match crate::wallpaper_storage::set_playback_engine(engine) {
                    Ok(info) => {
                        let cur = crate::live_wallpaper::current_status();
                        let mut msg = match info.playback_engine.as_str() {
                            "webview2" => "已切换至 WebView2 兼容模式（不触发游戏监控）".to_string(),
                            "mpv" if info.mpv_available => "已切换至 mpv 硬解模式（已就绪，全格式通用）".to_string(),
                            "mpv" => "已设为 mpv 硬解，本机尚未安装硬解组件，暂由 WebView2 兜底；可点击「一键安装硬解组件」自动配置".to_string(),
                            _ if info.mpv_available => "已切换至自动模式（优先使用 mpv 硬解）".to_string(),
                            _ => "已切换至自动模式（未检测到 mpv.exe，当前由 WebView2 播放）".to_string(),
                        };
                        if cur.active && !cur.path.is_empty() {
                            let _ = crate::live_wallpaper::stop_live_wallpaper();
                            match crate::live_wallpaper::start_live_wallpaper(&cur.path, cur.muted) {
                                Ok(restarted) => {
                                    msg = format!("{msg}，已用 {} 引擎无缝续播当前壁纸", restarted.engine);
                                }
                                Err(e) => {
                                    return (
                                        None,
                                        json!({
                                            "type": "result",
                                            "replyTo": id,
                                            "ok": false,
                                            "error": e,
                                            "state": self.full_state_json(),
                                        }),
                                    );
                                }
                            }
                        }
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "message": msg,
                                "state": self.full_state_json(),
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "applyWallpaperScene" => {
                let scene_id = req
                    .payload
                    .get("sceneId")
                    .and_then(Value::as_str)
                    .unwrap_or("scene");
                let idx = req
                    .payload
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let palettes: [[[u8; 3]; 3]; 6] = [
                    [[22, 34, 62], [46, 86, 148], [108, 178, 245]],
                    [[16, 48, 56], [28, 108, 114], [96, 214, 198]],
                    [[38, 28, 56], [106, 62, 134], [228, 142, 168]],
                    [[20, 26, 36], [58, 74, 98], [148, 174, 212]],
                    [[44, 34, 24], [122, 86, 54], [228, 174, 116]],
                    [[18, 42, 34], [42, 104, 78], [134, 210, 164]],
                ];
                let wp_dir = resolve_wallpaper_root_from_env()
                    .unwrap_or_else(|| std::env::temp_dir().join("HarborDeskWallpapers"));
                match crate::desktop_tools::apply_builtin_scene_wallpaper(
                    &wp_dir,
                    scene_id,
                    palettes[idx % palettes.len()],
                ) {
                    Ok(_) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": "已应用精选氛围场景壁纸，Dock 毛玻璃将自动同步",
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "pickWallpaperStorageDir" => match crate::wallpaper_storage::pick_storage_folder_dialog() {
                Ok(Some(chosen)) => match crate::wallpaper_storage::set_storage_dir(&chosen) {
                    Ok(info) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": format!("已切换壁纸存放目录至：{}", info.path),
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                },
                Ok(None) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "rescanWallpaperLibrary" | "cleanupStaleWallpaperParts" => {
                let mut reply = wallpaper_maintenance_reply(json!(id), req.action == "cleanupStaleWallpaperParts");
                reply["state"] = self.full_state_json();
                (None, reply)
            }
            "toggleHomeCarouselWallpaper" => {
                let path = req
                    .payload
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match crate::wallpaper_storage::toggle_home_carousel_wallpaper(path) {
                    Ok((added, list)) => {
                        let count = list.len();
                        let max_count = crate::wallpaper_storage::HOME_CAROUSEL_MAX_COUNT;
                        let default_count = crate::wallpaper_storage::HOME_CAROUSEL_DEFAULT_COUNT;
                        let msg = if added {
                            if count < default_count {
                                format!(
                                    "已加入首页轮播（已自选 {count}/{max_count} 张，不足 {default_count} 张将自动随机补齐）"
                                )
                            } else {
                                format!("已加入首页轮播（已自选 {count}/{max_count} 张）")
                            }
                        } else if count == 0 {
                            format!("已移出首页轮播，恢复默认每次随机 {default_count} 张")
                        } else if count < default_count {
                            format!(
                                "已移出首页轮播（已自选 {count}/{max_count} 张，不足 {default_count} 张将自动随机补齐）"
                            )
                        } else {
                            format!("已移出首页轮播（剩余 {count}/{max_count} 张）")
                        };
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "selected": added,
                                "homeCarouselPaths": list,
                                "message": msg,
                                "state": self.full_state_json(),
                            }),
                        )
                    }
                    Err(err) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": false,
                            "error": err,
                        }),
                    ),
                }
            }
            "clearHomeCarouselWallpapers" => {
                match crate::wallpaper_storage::clear_home_carousel_wallpapers() {
                    Ok(list) => {
                        let default_count = crate::wallpaper_storage::HOME_CAROUSEL_DEFAULT_COUNT;
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "homeCarouselPaths": list,
                                "message": format!("已恢复默认随机轮播（每次随机 {default_count} 张）"),
                                "state": self.full_state_json(),
                            }),
                        )
                    }
                    Err(err) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": false,
                            "error": err,
                        }),
                    ),
                }
            }
            "moveHomeCarouselWallpaper" => {
                let path = req
                    .payload
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let delta = req
                    .payload
                    .get("delta")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .clamp(-8, 8) as i32;
                match crate::wallpaper_storage::move_home_carousel_wallpaper(path, delta) {
                    Ok(list) => {
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "homeCarouselPaths": list,
                                "message": if delta < 0 { "已前移首页轮播顺序" } else { "已后移首页轮播顺序" },
                                "state": self.full_state_json(),
                            }),
                        )
                    }
                    Err(err) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": false,
                            "error": err,
                        }),
                    ),
                }
            }
            "pickMpvExe" => match crate::wallpaper_storage::pick_mpv_exe_dialog() {
                Ok(Some(chosen)) => match crate::wallpaper_storage::set_mpv_path(&chosen) {
                    Ok(info) => {
                        let cur = crate::live_wallpaper::current_status();
                        if cur.active && !cur.path.is_empty() && info.playback_engine != "webview2" {
                            let _ = crate::live_wallpaper::stop_live_wallpaper();
                            let _ = crate::live_wallpaper::start_live_wallpaper(&cur.path, cur.muted);
                        }
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "message": format!("已指定 mpv 解码器：{}", info.mpv_path),
                                "state": self.full_state_json(),
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                },
                Ok(None) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "installMpvRuntime" => match crate::wallpaper_storage::start_mpv_runtime_install() {
                Ok(st) => (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": st.message,
                        "state": self.full_state_json(),
                    }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "cancelMpvRuntimeInstall" => {
                let st = crate::wallpaper_storage::cancel_mpv_runtime_install();
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": st.message,
                        "state": self.full_state_json(),
                    }),
                )
            }
            "clearCustomMpvPath" => match crate::wallpaper_storage::clear_custom_mpv_path() {
                Ok(_) => (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "message": "已恢复自动检测硬解组件",
                        "state": self.full_state_json(),
                    }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "exportProfile" | "restoreProfileCopy" => {
                let response = match crate::backup::from_studio(req.action == "restoreProfileCopy") {
                    Ok(path) => json!({"type":"result", "replyTo":id, "ok":true, "path":path}),
                    Err(error) => json!({"type":"result", "replyTo":id, "ok":false, "error":error}),
                };
                (None, response)
            }
            "exportDiagnosticReport" => {
                let full_state = self.full_state_json();
                match crate::diagnostics::export_diagnostic_report(&full_state) {
                    Ok(rep) => {
                        let _ = crate::desktop_tools::reveal_in_explorer(&rep.path);
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "message": rep.summary,
                                "reportPath": rep.path,
                                "issueCount": rep.issue_count,
                                "overview": rep.overview,
                                "state": full_state,
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "getDiagnosticSummary" => {
                let full_state = self.full_state_json();
                let overview = crate::diagnostics::collect_diagnostic_overview(&full_state);
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "overview": overview,
                    }),
                )
            }
            "refreshCloudWallpapers" => {
                let url = req
                    .payload
                    .get("manifestUrl")
                    .and_then(Value::as_str)
                    .map(str::trim);
                match crate::wallpaper_storage::refresh_cloud_manifest(url) {
                    Ok(snap) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": format!("已同步云端壁纸清单（共 {} 项）", snap.items.len()),
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "downloadCloudWallpaper" => {
                let item_id = req
                    .payload
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let auto_apply = req
                    .payload
                    .get("autoApply")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                match crate::wallpaper_storage::start_cloud_download(item_id, auto_apply) {
                    Ok(dl) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": if dl.status == "done" {
                                crate::static_wallpaper::download_message(&dl.title, auto_apply, &dl.error)
                            } else {
                                format!("开始下载《{}》至本地壁纸库", dl.title)
                            },
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "browseOnlineWallpapers" => {
                let source = req
                    .payload
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or("all");
                let query = req
                    .payload
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let category = req
                    .payload
                    .get("category")
                    .and_then(Value::as_str)
                    .unwrap_or("all");
                let resolution = req
                    .payload
                    .get("resolution")
                    .and_then(Value::as_str)
                    .unwrap_or("2k");
                let sort = req
                    .payload
                    .get("sort")
                    .and_then(Value::as_str)
                    .unwrap_or("popular");
                let page = req
                    .payload
                    .get("page")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32;
                let force = req
                    .payload
                    .get("force")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let media_type = req.payload.get("mediaType").and_then(Value::as_str).unwrap_or("all");
                let _ = crate::wallpaper_online::browse_online_wallpapers(
                    source, media_type, query, category, resolution, sort, page, force,
                );
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "state": self.full_state_json(),
                    }),
                )
            }
            "downloadOnlineWallpaper" => {
                let item_id = req
                    .payload
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let auto_apply = req
                    .payload
                    .get("autoApply")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let name = req.payload.get("name").and_then(Value::as_str).unwrap_or("");
                match crate::wallpaper_online::start_online_download(item_id, auto_apply, name) {
                    Ok(dl) => (
                        None,
                        json!({
                            "type": "result",
                            "replyTo": id,
                            "ok": true,
                            "message": if dl.status == "done" {
                                crate::static_wallpaper::download_message(&dl.title, auto_apply, &dl.error)
                            } else {
                                format!("开始从 {} 下载《{}》至本地壁纸库", dl.source_label, dl.title)
                            },
                            "state": self.full_state_json(),
                        }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "openExternalUrl" => {
                let raw_url = req
                    .payload
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if !raw_url.starts_with("https://") && !raw_url.starts_with("http://") {
                    (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": "仅允许打开 http:// 或 https:// 网址" }),
                    )
                } else {
                    match open_shell_target(raw_url) {
                        Ok(()) => (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "message": "已在默认浏览器中打开原网页",
                            }),
                        ),
                        Err(e) => (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                        ),
                    }
                }
            }
            "getMusicSession" | "controlMusicSession" | "selectMusicSession" | "releaseMusicSession" => {
                let result = self.music.request(&req.action, &req.payload);
                (None, crate::music::reply(&id, result))
            }
            "getMusicLibrary" | "importMusic" | "playMusicTrack" => {
                let result = crate::music::library_request(&req.action, &req.payload, 0);
                (None, crate::music::reply(&id, result))
            }
            "mediaControl" => {
                let action = req
                    .payload
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("playpause");
                match crate::desktop_tools::send_media_key(action) {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "message": "已发送媒体控制指令" }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "setSpectrumGate" => {
                let enabled = req
                    .payload
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                (
                    Some(WindowCommand::SetSpectrumGate { enabled }),
                    json!({ "type": "result", "replyTo": id, "ok": true, "gate": enabled }),
                )
            }
            "triggerSnip" => match crate::desktop_tools::trigger_system_snip() {
                Ok(()) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "message": "已唤起系统区域截图" }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "getWidgetInit" => (None, self.widget_init_json()),
            "widgetTimer" | "getWidgetDates" | "getWidgetWeather" | "selectWidgetWeather" | "shareWidgetWeather" => {
                let result = match req.action.as_str() {
                    "widgetTimer" => crate::widget_store::timers::run(self.widget_kind.as_deref().unwrap_or_default(), &req.payload),
                    "getWidgetDates" => crate::widget_store::almanac::dates(&req.payload),
                    action => crate::widget_store::weather::run(action, &req.payload),
                };
                match result {
                    Ok(data) => (None, json!({"type":"result","replyTo":id,"ok":true,"data":data})),
                    Err(error) => (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                }
            }
            "getWidgetTodos" | "editWidgetTodo" => {
                let editing = req.action == "editWidgetTodo";
                let result = if editing {
                    crate::widget_store::todos::edit(&req.payload)
                } else {
                    crate::widget_store::todos::list(&req.payload)
                };
                match result {
                    Ok(data) => {
                        if editing && req.payload["operation"] != "children" {
                            crate::broadcast_glass_widgets_refresh();
                        }
                        (None, json!({"type":"result","replyTo":id,"ok":true,"data":data}))
                    }
                    Err(error) => (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                }
            }
            "saveWidgetData" | "restoreWidgetBackup" => {
                let result = if req.action == "restoreWidgetBackup" {
                    crate::widget_store::restore_backup()
                } else {
                    crate::widget_store::save_patch(&req.payload["patch"], &req.payload["base"])
                };
                match result {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "widgetLayoutHistory" => {
                let (undo, redo) = crate::widget_store::load().layout_steps();
                (None, json!({"type":"result","replyTo":id,"ok":true,"undo":undo,"redo":redo}))
            }
            "undoWidgetLayout" | "redoWidgetLayout" => {
                match crate::widget_store::replay_placement(req.action == "redoWidgetLayout") {
                    Ok(key) => {
                        #[cfg(windows)]
                        crate::host::refresh_widget(&key, true);
                        (None, json!({"type":"result","replyTo":id,"ok":true,"kind":key}))
                    }
                    Err(error) => (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                }
            }
            "toggleWidgetTopmost" => {
                let kind = req
                    .payload
                    .get("kind")
                    .and_then(Value::as_str)
                    .or(self.widget_kind.as_deref())
                    .unwrap_or("clock")
                    .to_string();
                let key = crate::widget_store::canonical_widget_key(&kind);
                let saved = crate::widget_store::edit_placement(&key, None, |entry| {
                    entry.topmost = !entry.topmost;
                });
                let next = match saved {
                    Ok(entry) => entry.topmost,
                    Err(error) => return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                };
                (
                    Some(WindowCommand::ToggleTopmost { topmost: next }),
                    json!({ "type": "result", "replyTo": id, "ok": true, "topmost": next }),
                )
            }
            "setWidgetScale" | "resetWidgetSize" => {
                let kind = req
                    .payload
                    .get("kind")
                    .and_then(Value::as_str)
                    .or(self.widget_kind.as_deref())
                    .unwrap_or("clock")
                    .to_string();
                let raw_scale = req
                    .payload
                    .get("scalePercent")
                    .and_then(Value::as_u64)
                    .unwrap_or(100) as u16;
                let reset = req.action == "resetWidgetSize";
                let scale = if reset { 100 } else { crate::widget_store::clamp_widget_scale(raw_scale) };
                let key = crate::widget_store::canonical_widget_key(&kind);
                let (width, height) = crate::widget_store::widget_scaled_size(&key, scale);
                let (min_width, min_height) = crate::widget_store::widget_min_size(&key);
                let (width, height) = (width.max(min_width), height.max(min_height));
                #[cfg(windows)]
                let origin = crate::host::widget_bounds(&key);
                #[cfg(not(windows))]
                let origin = None;
                if let Err(error) = crate::widget_store::edit_placement(&key, origin, |entry| {
                    entry.width = Some(width);
                    entry.height = Some(height);
                    entry.scale_percent = scale;
                }) {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error}));
                }
                (
                    Some(WindowCommand::ResizeWidget { width, height }),
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "scalePercent": scale,
                        "toast": reset.then_some("已恢复组件默认尺寸"),
                    }),
                )
            }
            "toggleWidgetLocked" => {
                let kind = req
                    .payload
                    .get("kind")
                    .and_then(Value::as_str)
                    .or(self.widget_kind.as_deref())
                    .unwrap_or("clock")
                    .to_string();
                let key = crate::widget_store::canonical_widget_key(&kind);
                let saved = crate::widget_store::edit_placement(&key, None, |entry| {
                    entry.locked = !entry.locked;
                });
                let next = match saved {
                    Ok(entry) => entry.locked,
                    Err(error) => return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                };
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "locked": next }),
                )
            }
            "setSingleWidgetMaterial" => {
                let kind = req
                    .payload
                    .get("kind")
                    .and_then(Value::as_str)
                    .or(self.widget_kind.as_deref())
                    .unwrap_or("clock")
                    .to_string();
                let mat = req
                    .payload
                    .get("material")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let clean = match mat.as_str() {
                    "liquid-glass" | "frosted-glass" | "solid" | "none" => Some(mat),
                    _ => None,
                };
                let key = crate::widget_store::canonical_widget_key(&kind);
                if let Err(error) = crate::widget_store::edit_placement(&key, None, |entry| {
                    entry.material_override = clean.clone();
                }) {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error}));
                }
                let effective = clean
                    .clone()
                    .unwrap_or_else(|| self.current_widget_material(&key));
                let use_blur = matches!(effective.as_str(), "frosted-glass" | "acrylic");
                (
                    Some(WindowCommand::SyncMaterial { blur: use_blur }),
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "material": effective,
                        "materialOverride": clean.unwrap_or_default(),
                    }),
                )
            }
            "toggleAutoRestoreWidgets" => {
                match crate::widget_store::update(|d| {
                    d.auto_restore_widgets = !d.auto_restore_widgets;
                }) {
                    Ok(saved) => {
                        let msg = if saved.auto_restore_widgets {
                            "已开启：下次启动 HarborDock 时自动恢复桌面玻璃小组件"
                        } else {
                            "已关闭启动时自动恢复桌面小组件"
                        };
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "toast": msg,
                                "state": self.full_state_json(),
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "selectMoment" | "pauseMoment" if self.widget_kind.as_deref() == Some("moments") => {
                let ticket = req.payload["ticket"].as_u64().unwrap_or_default();
                let command = if req.action == "pauseMoment" {
                    WindowCommand::PauseMoment { ticket, paused: req.payload["paused"] == true }
                } else {
                    let index = req.payload["index"].as_u64().and_then(|value| usize::try_from(value).ok());
                    let dimension = |key: &str| req.payload[key].as_u64().unwrap_or(320).clamp(80, 768) as u32;
                    WindowCommand::SelectMoment { index, ticket, size: [dimension("width"), dimension("height")] }
                };
                (Some(command), json!({"type":"result","replyTo":id,"ok":true}))
            }
            "pickMomentPhoto" => match crate::desktop_tools::pick_wallpaper_file_dialog() {
                Ok(Some(chosen)) if harbor_moments_library::MediaKind::from_path(std::path::Path::new(&chosen)).is_none() => (
                    None, json!({"type":"result","replyTo":id,"ok":false,"error":"请选择支持的本地照片或视频"}),
                ),
                Ok(Some(chosen)) => match crate::widget_store::update(|d| {
                    if !d.moment_photos.iter().any(|p| p.eq_ignore_ascii_case(&chosen)) {
                        d.moment_photos.push(chosen);
                    }
                }) {
                    Ok(saved) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "widgetData": saved }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                },
                Ok(None) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                ),
            },
            "loadImageDataUrl" => {
                let path = req
                    .payload
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match load_local_image_data_url(path) {
                    Ok(data_url) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "dataUrl": data_url }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "getWallpaperPage" | "loadWallpaperThumb" => {
                (None, wallpaper_reply(json!(id), req.action == "getWallpaperPage", req.payload))
            }
            "closeAllWidgets" => {
                crate::close_all_glass_widgets();
                let state = self.full_state_json();
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": "已关闭全部桌面玻璃浮窗",
                        "state": state,
                    }),
                )
            }
            "getTrayItems" => {
                let items = match self.tray.refresh() {
                    Ok(Some(items)) => items,
                    Ok(None) => return (None, json!({"type":"result","replyTo":id,"ok":true,"loading":true})),
                    Err(error) => return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                };
                let active = find_studio_theme(&load_studio_theme_id());
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "items": items,
                        "supportsFavorites": self.tray.smooth,
                        "startFavorites": self.tray.start_favorites,
                        "favorites": self.tray.pins.saved,
                        "favoriteError": self.tray.pins.error,
                        "unavailable": self.tray.unavailable,
                        "theme": {
                            "id": active.id,
                            "dark": active.dark,
                            "accent": active.accent,
                        },
                    }),
                )
            }
            "setTrayFavorite" => {
                let result = self.tray.set_favorite(&req.payload);
                (None, json!({"type":"result","replyTo":id,"ok":result.is_ok(),"loading":result.is_ok(),"error":result.err()}))
            }
            "pollTrayFavorite" => match self.tray.pins.finish() {
                Ok(done) => (None, json!({"type":"result","replyTo":id,"ok":true,"loading":!done,"favorites":self.tray.pins.saved})),
                Err(error) => (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
            },
            "invokeTrayItem" => {
                let Some(key) = req.payload.get("id").and_then(Value::as_u64) else {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":"请重新选择后台图标。"}));
                };
                let right_click = req.payload.get("rightClick").and_then(Value::as_bool).unwrap_or(false);
                let result = self.tray.invoke(key as usize, right_click);
                (None, json!({"type":"result","replyTo":id,"ok":result.is_ok(),"loading":result.is_ok(),"error":result.err()}))
            }
            "showTrayOverflow" => {
                let result = self.tray.show_overflow();
                (None, json!({"type":"result","replyTo":id,"ok":result.is_ok(),"loading":result.is_ok(),"error":result.err()}))
            }
            "pollTrayAction" => match self.tray.poll_action() {
                Ok(done) => (done.then_some(WindowCommand::Close), json!({"type":"result","replyTo":id,"ok":true,"loading":!done})),
                Err(error) => (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
            },
            "openTrayPopup" => {
                let cursor_anchor = crate::tray_popup::current_cursor_pos()
                    .map(|(x, y)| [x - 16, y - 16, x + 16, y + 16]);
                let _ = std::thread::Builder::new()
                    .name("harbor-tray-popup".to_string())
                    .spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(45));
                        let _ = crate::run_tray_popup(cursor_anchor);
                    });
                (
                    Some(WindowCommand::Close),
                    json!({ "type": "result", "replyTo": id, "ok": true, "toast": "已展开系统后台托盘" }),
                )
            }
            "searchWeatherCity" => {
                let query = req
                    .payload
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let hits: Vec<Value> = if query.is_empty() {
                    Vec::new()
                } else {
                    harbor_places::search(query, 12)
                        .into_iter()
                        .map(|p| {
                            let full_name = if p.city.is_empty() || p.city == p.name {
                                if p.province.is_empty() || p.province == p.name {
                                    p.name.to_string()
                                } else {
                                    format!("{} · {}", p.province, p.name)
                                }
                            } else {
                                format!("{} · {}", p.city, p.name)
                            };
                            json!({
                                "name": p.name,
                                "label": full_name,
                                "province": p.province,
                                "city": p.city,
                                "lat": p.latitude,
                                "lon": p.longitude,
                            })
                        })
                        .collect()
                };
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "places": hits }),
                )
            }
            "setOrganizerIconPreference" => {
                let result = req.payload["hideDesktopIcons"].as_bool()
                    .ok_or_else(|| "请选择收纳时是否隐藏原桌面图标".to_string())
                    .and_then(|hide| crate::desktop_tools::set_organizer_icon_preference(hide, crate::is_any_organizer_running()));
                (None, json!({"type":"result", "replyTo":id, "ok":result.is_ok(),
                    "error":result.err(), "state":self.full_state_json()}))
            }
            "closeDesktopOrganizer" | "toggleDesktopOrganizer"
                if req.action == "closeDesktopOrganizer" || crate::is_any_organizer_running() => {
                let show = req.action == "closeDesktopOrganizer" && !harbor_app_preferences::trial::active();
                let result = crate::close_all_organizer_widgets().and_then(|_| {
                    if show {
                        let icons = crate::desktop_tools::set_desktop_icons_hidden(false)?;
                        if !icons.shell_ready || icons.hidden || icons.system_hidden == Some(true) {
                            return Err("已关闭收纳盒，Windows 尚未确认图标可见，请稍后重试显示".into());
                        }
                        Ok(())
                    } else {
                        crate::desktop_tools::restore_organizer_icons()
                    }
                });
                if let Err(error) = result {
                    return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error,"state":self.full_state_json()}));
                }
                (None, json!({
                    "type": "result", "replyTo": id, "ok": true, "running": false,
                    "toast": if show { "已关闭收纳盒，桌面图标已显示" } else { "已关闭收纳盒" }, "state": self.full_state_json(),
                }))
            }
            "toggleDesktopOrganizer" | "autoOrganizeDesktop" => {
                let organize = req.action == "autoOrganizeDesktop";
                let hide_desktop = req.payload["hideDesktopIcons"].as_bool().unwrap_or_else(|| {
                    harbor_app_preferences::shell_state::load_from_env().organizer_hide_icons_on_open
                })
                    && !harbor_app_preferences::trial::active();
                let current = crate::widget_store::load();
                let saved = if organize || current.organizer_boxes.is_empty() {
                    let boxes = crate::desktop_tools::build_auto_organizer_boxes();
                    crate::widget_store::update(|data| {
                        if organize || data.organizer_boxes.is_empty() {
                            data.track_additions("补充未分类", |targets| crate::widget_store::merge_auto_organizer_boxes(targets, boxes));
                        }
                    })
                } else {
                    Ok(current)
                };
                let result = saved.and_then(|saved| {
                    if crate::is_any_organizer_running() {
                        crate::broadcast_glass_widgets_refresh();
                        return Ok(());
                    } else {
                        let first = saved.organizer_boxes.first().ok_or("无法创建桌面收纳分类")?;
                        crate::quick_setup::open_organizer(&format!("organizer:{}", first.id))?;
                    }
                    if !harbor_app_preferences::trial::active() {
                        crate::desktop_tools::set_organizer_icon_preference(hide_desktop, true)?;
                    }
                    Ok(())
                });
                match result {
                    Ok(_) => {
                        let toast = if organize { "已补充未归类的桌面项目，保留已有收纳盒" } else { "已开启桌面收纳盒" };
                        let state = self.full_state_json();
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "running": true,
                                "toast": toast,
                                "state": state,
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "state":self.full_state_json() }),
                    ),
                }
            }
            "setOrganizerWindowMode" => {
                let Some(single) = req.payload["single"].as_bool() else {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":"请选择收纳窗口模式"}));
                };
                let mut opened = Vec::new();
                let result = crate::widget_store::update(|data| {
                    data.organizer_single_window = single;
                    if single {
                        opened = data.organizer_boxes.iter().map(|entry| format!("organizer:{}", entry.id))
                            .filter(|key| crate::is_glass_widget_running(key)).collect();
                        data.retain_organizer_host(opened.first().map(String::as_str));
                    }
                });
                if let Err(error) = result {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error}));
                }
                for key in opened.iter().skip(1) {
                    crate::close_glass_widget(key);
                }
                (None, json!({"type":"result", "replyTo":id, "ok":true,
                    "toast":if single { "收纳盒将在同一个窗口切换标签" } else { "可以独立打开和摆放各个收纳盒" },
                    "state":self.full_state_json()}))
            }
            "setOrganizerAutoNew" | "collectDesktopGames" => {
                let result = if req.action == "setOrganizerAutoNew" {
                    let enabled = req.payload["enabled"].as_bool().unwrap_or(false);
                    crate::desktop_tools::organizer::set_auto_new(enabled).map(|_| {
                        if enabled { "收纳盒打开时，将自动整理新增桌面项目" } else { "已停止自动收纳新项目" }.to_string()
                    })
                } else {
                    crate::desktop_tools::organizer::collect_desktop_games()
                };
                match result {
                    Ok(toast) => {
                        crate::broadcast_glass_widgets_refresh();
                        (None, json!({"type":"result", "replyTo":id, "ok":true,
                            "toast":toast, "state":self.full_state_json()}))
                    }
                    Err(error) => (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error})),
                }
            }
            "createOrganizerBox" => {
                let title = req.payload["title"].as_str().unwrap_or("");
                let accent = req
                    .payload
                    .get("accent")
                    .and_then(Value::as_str)
                    .unwrap_or("#38bdf8")
                    .to_string();
                match crate::widget_store::try_update(|data| data.create_box(title, accent)) {
                    Ok(saved) => {
                        let Some(created) = saved.organizer_boxes.last() else {
                            return (None, json!({"type":"result", "replyTo":id, "ok":false,"error":"未能创建收纳盒"}));
                        };
                        let bid = &created.id;
                        crate::broadcast_glass_widgets_refresh();
                        let key = format!("organizer:{bid}");
                        let shown = crate::quick_setup::open_organizer(&key);
                        let state = self.full_state_json();
                        (
                            None,
                            json!({
                                "type": "result",
                                "replyTo": id,
                                "ok": true,
                                "toast": match shown {
                                    Ok(()) => format!("已创建收纳盒「{}」", created.title),
                                    Err(error) => format!("已创建收纳盒「{}」，{error}", created.title),
                                },
                                "state": state,
                            }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "toggleOrganizerBox" => {
                let bid = req.payload.get("id").and_then(Value::as_str).unwrap_or("");
                let key = format!("organizer:{bid}");
                let data = crate::widget_store::load();
                if !data.organizer_boxes.iter().any(|entry| entry.id == bid) {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":"收纳盒已不存在"}));
                }
                let was_open = !data.organizer_single_window && crate::is_glass_widget_running(&key);
                if was_open {
                    crate::close_glass_widget(&key);
                    let still_other = data.organizer_boxes
                        .iter()
                        .any(|b| b.id != bid && crate::is_organizer_box_running(&b.id));
                    if !still_other {
                        let _ = crate::desktop_tools::restore_organizer_icons();
                    }
                } else if let Err(error) = crate::quick_setup::open_organizer(&key) {
                    return (None, json!({"type":"result", "replyTo":id, "ok":false, "error":error}));
                }
                let state = self.full_state_json();
                (
                    None,
                    json!({
                        "type": "result",
                        "replyTo": id,
                        "ok": true,
                        "toast": if was_open { "已收起该桌面收纳盒" } else if data.organizer_single_window { "已打开收纳标签" } else { "已在桌面展开收纳盒" },
                        "state": state,
                    }),
                )
            }
            "deleteOrganizerBox" => {
                let bid = req.payload.get("id").and_then(Value::as_str).unwrap_or("");
                let key = format!("organizer:{bid}");
                let was_open = crate::is_glass_widget_running(&key);
                match crate::widget_store::update(|d| {
                    d.organizer_boxes.retain(|b| b.id != bid);
                    d.clear_reference_undo(Some(bid));
                    d.open_widgets.retain(|k| k != &key);
                    d.forget_layout(&key);
                }) {
                    Ok(saved) => {
                        if was_open {
                            if let Some(next) = saved.organizer_boxes.first().filter(|_| saved.organizer_single_window) {
                                if let Err(error) = crate::quick_setup::open_organizer(&format!("organizer:{}", next.id)) {
                                    harbor_app_preferences::runtime_log::error("organizer", error);
                                }
                            }
                            crate::close_glass_widget(&key);
                        }
                        crate::broadcast_glass_widgets_refresh();
                        (None, json!({
                            "type": "result", "replyTo": id, "ok": true,
                            "toast": "已删除该收纳盒（原桌面文件保持不变）",
                            "state": self.full_state_json(),
                        }))
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "updateOrganizerBox" => {
                let bid = req.payload.get("id").and_then(Value::as_str).unwrap_or("");
                let new_title = req.payload.get("title").and_then(Value::as_str);
                let new_view = req.payload.get("viewMode").and_then(Value::as_str).map(String::from);
                let new_collapsed = req.payload.get("collapsed").and_then(Value::as_bool);
                let mut resize_cmd: Option<WindowCommand> = None;
                let key = self
                    .widget_kind
                    .clone()
                    .unwrap_or_else(|| format!("organizer:{bid}"));
                match crate::widget_store::try_update(|data| {
                    let prev_h = data
                        .placements
                        .get(&key)
                        .and_then(|p| p.height)
                        .unwrap_or(372);
                    let prev_w = data
                        .placements
                        .get(&key)
                        .and_then(|p| p.width)
                        .unwrap_or(520);
                    let target = data.edit_box(bid, new_title)?;
                    if let Some(view) = new_view.filter(|mode| mode == "icons" || mode == "list") {
                        target.view_mode = view;
                    }
                    if let Some(collapsed) = new_collapsed {
                        if collapsed && !target.collapsed && prev_h >= 160 {
                            target.expanded_height = Some(prev_h);
                        }
                        target.collapsed = collapsed;
                        let target_h = if collapsed {
                            50
                        } else {
                            target.expanded_height
                                .filter(|&height| height >= 180)
                                .unwrap_or(if prev_h >= 180 { prev_h } else { 372 })
                        };
                        let entry = data.placements.entry(key.clone()).or_default();
                        entry.width = Some(prev_w.max(260));
                        entry.height = Some(target_h);
                        resize_cmd = Some(WindowCommand::ResizeWidget {
                            width: prev_w.max(260),
                            height: target_h,
                        });
                    }
                    Ok(())
                }) {
                    Ok(_) => {
                        #[cfg(windows)]
                        crate::host::publish_organizer_change(false);
                        (
                            resize_cmd,
                            json!({ "type": "result", "replyTo": id, "ok": true }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "assignDesktopItemToBox" => {
                let bid = req.payload.get("boxId").and_then(Value::as_str).unwrap_or("");
                let paths = if let Some(paths) = req.payload.get("paths") {
                    serde_json::from_value::<Vec<String>>(paths.clone())
                        .map_err(|_| "请选择要加入的桌面项目".to_string())
                } else {
                    Ok(vec![req.payload["path"].as_str().unwrap_or("").to_owned()])
                };
                (None, organizer_drop_result(id.into(), bid, paths.and_then(crate::desktop_tools::organizer_selection)))
            }
            "moveOrganizerItem" | "undoOrganizerMove" => {
                let request = if req.action == "undoOrganizerMove" {
                    let box_id = req.payload.get("boxId").and_then(Value::as_str).unwrap_or("");
                    self.organizer_undo.take_if(|undo| undo.box_id == box_id)
                        .ok_or_else(|| "当前收纳盒没有可撤销的排序".to_owned())
                } else {
                    serde_json::from_value::<crate::widget_store::OrganizerMove>(req.payload)
                        .map_err(|_| "收纳盒排序参数无效".to_owned())
                };
                match request.and_then(crate::widget_store::OrganizerMove::save) {
                    Ok(Some(undo)) => self.organizer_undo = Some(undo),
                    Ok(None) => {}
                    Err(error) => return (None, json!({"type":"result","replyTo":id,"ok":false,"error":error})),
                }
                #[cfg(windows)]
                crate::host::publish_organizer_change(false);
                (None, json!({"type":"result","replyTo":id,"ok":true}))
            }
            "removeItemFromBox" | "undoOrganizerReferences" => {
                let bid = req.payload.get("boxId").and_then(Value::as_str).unwrap_or("");
                let mut toast = String::new();
                match crate::widget_store::try_update(|data| {
                    if req.action == "undoOrganizerReferences" {
                        data.undo_references(req.payload["token"].as_str().unwrap_or(""))?;
                        toast = "已撤销上次收纳操作，原文件保留".into();
                    } else {
                        let paths = match req.payload.get("paths") {
                            Some(value) => serde_json::from_value::<Vec<String>>(value.clone()).map_err(|_| "请选择要移出的项目")?,
                            None => vec![req.payload["path"].as_str().ok_or("请选择要移出的项目")?.to_owned()],
                        };
                        let count = data.remove_references(bid, &paths)?;
                        toast = format!("已从收纳盒移出 {count} 项，原文件保留");
                    }
                    Ok(())
                }) {
                    Ok(_) => {
                        #[cfg(windows)]
                        crate::host::publish_organizer_change(false);
                        (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": true, "toast": toast }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "checkAppUpdate" => {
                let manual = req
                    .payload
                    .get("manual")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let upd = crate::updater::start_check(manual);
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "update": upd }),
                )
            }
            "getAppUpdateState" => {
                let upd = crate::updater::state_json();
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "update": upd }),
                )
            }
            "selectAppRollback" | "downloadAppRollback" | "downloadAppUpdate" => {
                let version = req.payload["version"].as_str().unwrap_or_default();
                let result = match req.action.as_str() {
                    "selectAppRollback" => crate::updater::select_rollback(version),
                    "downloadAppRollback" => crate::updater::download_rollback(version),
                    _ => crate::updater::start_download(),
                };
                match result {
                Ok(upd) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "update": upd }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                ),
                }
            }
            "cancelAppUpdateDownload" => {
                let upd = crate::updater::cancel_download();
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "update": upd, "toast": "已取消下载更新" }),
                )
            }
            "installAppUpdate" => match crate::updater::install_staged_update(
                req.payload["version"].as_str().unwrap_or_default(),
                req.payload["target"].as_str().unwrap_or_default(),
                req.payload["rollback"].as_bool().unwrap_or(false),
            ) {
                Ok(msg) => (
                    Some(WindowCommand::Close),
                    json!({ "type": "result", "replyTo": id, "ok": true, "toast": msg, "update": crate::updater::state_json() }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                ),
            },
            "skipAppUpdateVersion" => {
                let ver = req
                    .payload
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                crate::updater::skip_version(ver);
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "toast": format!("已跳过 v{ver} 的自动提醒"), "update": crate::updater::state_json() }),
                )
            }
            "markUpdatePrompted" => {
                crate::updater::mark_prompted_today();
                (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true }),
                )
            }
            "openReleasePage" => {
                let url = req
                    .payload
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|s| s.starts_with("https://github.com/"))
                    .unwrap_or(crate::updater::GITHUB_RELEASES_PAGE);
                match open_shell_target(url) {
                    Ok(()) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "toast": "已在浏览器打开 GitHub 发布页" }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e }),
                    ),
                }
            }
            "setUpdateChannelConfig" => {
                let channel_mode = req.payload.get("channelMode").and_then(Value::as_str);
                let mirrors_enabled = req.payload.get("mirrorsEnabled").and_then(Value::as_bool);
                let mirror_limit = req
                    .payload
                    .get("mirrorLimit")
                    .and_then(Value::as_u64)
                    .map(|val| val.min(u64::from(u8::MAX)) as u8);
                let proxy_url = req.payload.get("proxyUrl").and_then(Value::as_str);
                let preferred_ip = req.payload.get("preferredIp").and_then(Value::as_str);
                let remember_last = req
                    .payload
                    .get("rememberLastChannel")
                    .and_then(Value::as_bool);
                let include_pre = req
                    .payload
                    .get("includePrerelease")
                    .and_then(Value::as_bool);
                match crate::updater::set_channel_config(
                    channel_mode,
                    mirrors_enabled,
                    mirror_limit,
                    proxy_url,
                    preferred_ip,
                    remember_last,
                    include_pre,
                ) {
                    Ok(upd) => {
                        let toast = req
                            .payload
                            .get("toast")
                            .and_then(Value::as_str)
                            .unwrap_or("已更新下载通道配置");
                        (
                            None,
                            json!({ "type": "result", "replyTo": id, "ok": true, "update": upd, "toast": toast }),
                        )
                    }
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                    ),
                }
            }
            "addUpdateMirror" => {
                let url = req.payload.get("url").and_then(Value::as_str).unwrap_or("");
                let prepend = req
                    .payload
                    .get("prepend")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match crate::updater::add_mirror(url, prepend) {
                    Ok(upd) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "update": upd, "toast": "已添加自定义 GitHub 镜像" }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                    ),
                }
            }
            "removeUpdateMirror" => {
                let url = req.payload.get("url").and_then(Value::as_str).unwrap_or("");
                match crate::updater::remove_mirror(url) {
                    Ok(upd) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "update": upd, "toast": "已移除该 GitHub 镜像" }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                    ),
                }
            }
            "toggleUpdateMirror" => {
                let url = req.payload.get("url").and_then(Value::as_str).unwrap_or("");
                let enabled = req
                    .payload
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                match crate::updater::toggle_mirror(url, enabled) {
                    Ok(upd) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "update": upd }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                    ),
                }
            }
            "moveUpdateMirror" => {
                let index = req
                    .payload
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(|val| val as usize)
                    .unwrap_or(usize::MAX);
                let direction = req
                    .payload
                    .get("direction")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match crate::updater::move_mirror(index, direction) {
                    Ok(upd) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "update": upd }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                    ),
                }
            }
            "resetUpdateMirrors" => match crate::updater::reset_mirrors() {
                Ok(upd) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "update": upd, "toast": "已恢复默认 GitHub 镜像列表与数量设置" }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                ),
            },
            "probeUpdateChannels" => {
                let apply_best_ip = req
                    .payload
                    .get("applyBestIp")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match crate::updater::start_channel_probe(apply_best_ip) {
                    Ok(upd) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": true, "update": upd }),
                    ),
                    Err(e) => (
                        None,
                        json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                    ),
                }
            }
            "sortUpdateMirrorsBySpeed" => match crate::updater::sort_mirrors_by_speed() {
                Ok(upd) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": true, "update": upd, "toast": "已按实测下载速度重排镜像" }),
                ),
                Err(e) => (
                    None,
                    json!({ "type": "result", "replyTo": id, "ok": false, "error": e, "update": crate::updater::state_json() }),
                ),
            },
            other => (
                None,
                json!({ "type": "result", "replyTo": id, "ok": false, "error": format!("未注册操作：{other}") }),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowCommand {
    Minimize,
    MaximizeToggle,
    Close,
    StartDrag,
    StartResize { hit: usize },
    SyncTheme { dark: bool },
    ToggleTopmost { topmost: bool },
    ResizeWidget { width: i32, height: i32 },
    SetSpectrumGate { enabled: bool },
    SelectMoment { index: Option<usize>, ticket: u64, size: [u32; 2] },
    PauseMoment { ticket: u64, paused: bool },
    SyncMaterial { blur: bool },
}

fn apply_minimal_beauty() -> Result<(), String> {
    let previous = harbor_app_preferences::shell_state::load_from_env();
    let previous_icons = crate::desktop_tools::read_desktop_icons_status().hidden;
    let previous_taskbar = crate::desktop_tools::read_taskbar_status();
    let had_organizer = crate::is_any_organizer_running();
    let previous_widgets = crate::widget_store::load();
    let startup = dock_startup_store().ok_or("找不到 Dock 启动配置目录")?;
    let previous_mode = startup.read().map_err(|e| e.to_string())?;
    let result = (|| {
        let mut data = previous_widgets.clone();
        let key = crate::quick_setup::prepare_organizer(
            &mut data, crate::desktop_tools::build_auto_organizer_boxes(),
        )?;
        crate::widget_store::update(|d| {
            d.organizer_boxes = data.organizer_boxes;
            d.auto_restore_widgets = true;
            d.open_widgets = data.open_widgets;
        })?;
        startup.set(StartupMode::Edge).map_err(|e| e.to_string())?;
        harbor_app_preferences::shell_state::update_in_env(crate::quick_setup::configure_minimal_shell)?;
        if !is_dock_running() {
            launch_allowlisted_panel("--edge-dock", None)?;
            for _ in 0..150 {
                if is_dock_running() { break; }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        if !is_dock_running() { return Err("Dock 启动尚未完成，请稍后重试".into()); }
        send_dock_command(192); // Show and ensure edge mode; repeated requests are safe.
        let macos = previous.desktop_style == "macos";
        send_dock_command(crate::quick_setup::APPLY_SAVED_LAYOUT);
        let top_ready = || match previous.desktop_style.as_str() {
            "smooth" => !previous.island_enabled || is_activity_island_running(),
            "macos" => is_menubar_running(),
            _ => is_activity_island_running(),
        };
        for _ in 0..150 {
            if top_ready() && is_dock_visible() { break; }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !top_ready() || !is_dock_visible() {
            let label = if !is_dock_visible() { "Dock" } else if macos { "macOS 顶栏" } else { "灵动岛" };
            return Err(format!("{label}尚未就绪，已保留系统桌面入口，请重试"));
        }
        if previous.desktop_style == "fusion" {
            send_island_command(7456);
        }
        crate::quick_setup::open_organizer(&key)?;
        crate::desktop_tools::hide_organizer_icons()?;
        let hiding = crate::desktop_tools::TaskbarMode::new(false, true, previous_taskbar.release_space);
        crate::desktop_tools::apply_taskbar_mode(true, "default", hiding)?;
        Ok(())
    })();
    if result.is_err() {
        if !had_organizer { let _ = crate::close_all_organizer_widgets(); }
        let _ = crate::widget_store::update(|d| {
            d.organizer_boxes = previous_widgets.organizer_boxes;
            d.auto_restore_widgets = previous_widgets.auto_restore_widgets;
            d.open_widgets = previous_widgets.open_widgets;
        });
        let _ = crate::desktop_tools::set_desktop_icons_hidden(previous_icons);
        let _ = crate::desktop_tools::apply_taskbar_mode(
            previous_taskbar.enabled, &previous_taskbar.effect, previous_taskbar.mode(),
        );
        let _ = startup.set(previous_mode);
        let _ = harbor_app_preferences::shell_state::update_in_env(|s| *s = previous);
        if is_dock_running() { send_dock_command(crate::quick_setup::APPLY_SAVED_LAYOUT); }
    }
    result
}

fn requested_taskbar_mode(current: crate::desktop_tools::TaskbarMode, payload: &Value) -> crate::desktop_tools::TaskbarMode {
    use crate::desktop_tools::TaskbarMode;
    let hidden = matches!(current, TaskbarMode::Hidden | TaskbarMode::HiddenExpanded);
    let requested_auto = payload["autoHide"].as_bool();
    let fully_hidden = payload["fullyHidden"].as_bool().unwrap_or(hidden && requested_auto != Some(true));
    let auto_hide = requested_auto.unwrap_or(current == TaskbarMode::AutoHide);
    let release_space = payload["releaseSpace"].as_bool().unwrap_or(current == TaskbarMode::HiddenExpanded);
    TaskbarMode::new(auto_hide, fully_hidden, release_space)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SmoothLayoutEdit {
    revision: String,
    order: harbor_app_preferences::smooth_layout::Order,
    hidden: Vec<harbor_app_preferences::smooth_layout::Module>,
    items: Vec<harbor_app_preferences::smooth_layout::Item>,
}

#[derive(Deserialize)]
struct BridgeRequest {
    #[serde(default)]
    id: String,
    action: String,
    #[serde(default)]
    payload: Value,
}

impl BridgeRequest {
    fn changes_windows_desktop(&self) -> bool {
        match self.action.as_str() {
            "savePreferences" => self.payload.get("autostart").is_some(),
            "downloadCloudWallpaper" | "downloadOnlineWallpaper" => self.payload["autoApply"] != false,
            "applyMinimalBeauty" | "restoreSystemDesktop" | "setHotCorner" | "setGlobalHotkeysEnabled"
            | "setTaskbarPolicy" | "toggleTaskbarQuick" | "resetTaskbar" | "toggleDesktopIcons"
            | "setDesktopIconsHidden" | "setOrganizerIconPreference" | "saveDesktopIconsPrefs" | "applyWallpaperFile"
            | "previewWallpaperFile" | "cancelWallpaperPreview" | "pickWallpaperFile"
            | "applyWallpaperScene" | "pickWallpaperStorageDir" => true,
            _ => false,
        }
    }
}

pub(crate) fn organizer_drop_result(id: Value, box_id: &str, paths: Result<Vec<String>, String>) -> Value {
    match paths.and_then(|items| crate::widget_store::add_organizer_paths(box_id, items)) {
        Ok(added) => {
            #[cfg(windows)]
            if added > 0 {
                crate::host::publish_organizer_change(false);
            }
            let toast = if added == 0 { "项目已在收纳盒中".into() } else { format!("已加入 {added} 项") };
            json!({"type":"result", "replyTo":id, "ok":true, "toast":toast, "added":added})
        }
        Err(error) => json!({"type":"result", "replyTo":id, "ok":false, "error":error}),
    }
}

pub fn normalize_page(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "beauty" | "beautify" => "beauty",
        "appearance" | "dock" | "theme" | "material" => "appearance",
        "dock-behavior" => "dock-behavior",
        "smooth-layout" => "smooth-layout",
        "quick-center" => "quick-center",
        "island" | "activity-island" | "dynamic-island" => "island",
        "widgets" | "widget" => "widgets",
        "wallpapers" | "wallpaper" => "wallpapers",
        "music" => "music",
        "performance" | "perf" => "performance",
        "updates" => "updates",
        "about" => "about",
        "settings" | "general" | "account" => "settings",
        "taskbar" => "taskbar",
        "desktop-icons" | "icons" => "desktop-icons",
        "organizer" => "organizer",
        "desktop" => "desktop",
        _ => "overview",
    }
}

pub fn studio_page_to_code(page: &str) -> usize {
    match normalize_page(page) {
        "appearance" => 1,
        "island" => 2,
        "widgets" => 3,
        "wallpapers" => 4,
        "music" => 5,
        "performance" => 6,
        "settings" => 7,
        "taskbar" => 8,
        "desktop-icons" => 9,
        "organizer" => 10,
        "desktop" => 11,
        "beauty" => 12,
        "about" => 13,
        "quick-center" => 14,
        "updates" => 15,
        "dock-behavior" => 16,
        "smooth-layout" => 17,
        _ => 0,
    }
}

pub fn studio_code_to_page(code: usize) -> &'static str {
    match code {
        1 => "appearance",
        2 => "island",
        3 => "widgets",
        4 => "wallpapers",
        5 => "music",
        6 => "performance",
        7 => "settings",
        8 => "taskbar",
        9 => "desktop-icons",
        10 => "organizer",
        11 => "desktop",
        12 => "beauty",
        13 => "about",
        14 => "quick-center",
        15 => "updates",
        16 => "dock-behavior",
        17 => "smooth-layout",
        _ => "overview",
    }
}

fn metrics_to_payload(m: &Metrics) -> TelemetryPayload {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let memory = m.memory.filter(|reading| reading.total_bytes > 0 && reading.used_bytes <= reading.total_bytes);
    let (vram_used_gb, vram_total_gb, vram_pct) = match m.gpu_vram {
        Some(vram) if vram.total_bytes > 0 && vram.used_bytes <= vram.total_bytes => {
            let used = vram.used_bytes as f64 / GIB;
            let total = vram.total_bytes as f64 / GIB;
            let pct = (vram.used_bytes as f64 / vram.total_bytes as f64) * 100.0;
            (
                Some((used * 100.0).round() / 100.0),
                Some((total * 100.0).round() / 100.0),
                Some((pct.clamp(0.0, 100.0) * 10.0).round() / 10.0),
            )
        }
        _ => (None, None, None),
    };
    let round1 = |value: f64| (value * 10.0).round() / 10.0;
    let rate = |bytes: f64| (bytes.is_finite() && bytes >= 0.0).then(|| round1(bytes / 1024.0));
    let cpu_percent = m.cpu_percent.filter(|value| (0.0..=100.0).contains(value));
    let gpu_percent = m.gpu_percent.filter(|value| (0.0..=100.0).contains(value));
    TelemetryPayload {
        cpu_percent,
        cpu_active_cores: cpu_percent.and_then(|_| m.cpu_active_cores()).map(round1),
        cpu_logical_cores: m.cpu_logical_cores,
        cpu_freq_mhz: m.cpu_freq_mhz,
        cpu_base_freq_mhz: m.cpu_base_freq_mhz,
        cpu_power_watts: m.cpu_power_watts.map(round1),
        cpu_temp_c: m.cpu_temp_c,
        memory_percent: m.memory_percent(),
        memory_used_gb: memory.map(|reading| round1(reading.used_bytes as f64 / GIB)),
        memory_total_gb: memory.map(|reading| round1(reading.total_bytes as f64 / GIB)),
        gpu_percent,
        gpu_vram_percent: vram_pct,
        gpu_vram_used_gb: vram_used_gb,
        gpu_vram_total_gb: vram_total_gb,
        gpu_freq_mhz: m.gpu_freq_mhz,
        gpu_max_freq_mhz: m.gpu_max_freq_mhz,
        gpu_power_watts: m.gpu_power_watts.map(round1),
        gpu_power_limit_watts: m.gpu_power_limit_watts.map(round1),
        gpu_temp_c: m.gpu_temp_c,
        gpu_fan_percent: m.gpu_fan_percent,
        system_power_watts: m.system_power_watts.map(round1),
        net_down_kbs: m.network.and_then(|network| rate(network.download_bytes_per_sec)),
        net_up_kbs: m.network.and_then(|network| rate(network.upload_bytes_per_sec)),
        cpu_ready: cpu_percent.is_some(),
        gpu_ready: gpu_percent.is_some(),
    }
}

fn save_dock_theme(name: &str) -> Result<(), String> {
    let profile = harbor_app_preferences::shell_state::load_from_env().dock_profile();
    let mut store = DockThemeStore::open_profile(profile).map_err(|error| error.to_string())?;
    match name {
        "dark_violet" => store.save(DockThemePrefs(DockThemePreset::DarkViolet)),
        "light_blue" => store.save(DockThemePrefs(DockThemePreset::LightBlue)),
        "original" => store.clear(),
        _ => return Err("不支持的 Dock 配色".into()),
    }.map_err(|error| error.to_string())?;
    send_dock_command(SYNC_DOCK_THEME);
    Ok(())
}

fn dock_preset_key(p: DockPreset) -> &'static str {
    match p {
        DockPreset::Transparent => "transparent",
        DockPreset::Frosted => "frosted",
        DockPreset::Liquid => "liquid",
        DockPreset::Solid => "solid",
    }
}

fn dock_preset_label(p: DockPreset) -> &'static str {
    match p {
        DockPreset::Transparent => "透明",
        DockPreset::Frosted => "磨砂",
        DockPreset::Liquid => "液态玻璃",
        DockPreset::Solid => "实心",
    }
}

fn parse_dock_preset(s: &str) -> Option<(DockPreset, usize)> {
    match s {
        "transparent" => Some((DockPreset::Transparent, 101)),
        "frosted" => Some((DockPreset::Frosted, 102)),
        "liquid" => Some((DockPreset::Liquid, 103)),
        "solid" => Some((DockPreset::Solid, 104)),
        _ => None,
    }
}

fn language_code(l: Language) -> &'static str {
    match l {
        Language::SimplifiedChinese => "zh-CN",
        Language::TraditionalChinese => "zh-TW",
        Language::English => "en",
    }
}

fn theme_code(t: Theme) -> &'static str {
    match t {
        Theme::System => "system",
        Theme::Light => "light",
        Theme::Dark => "dark",
    }
}

fn dock_startup_store() -> Option<StartupStore> {
    let dir = resolve_data_root_from_env()
        .or_else(|| local_app_data_from_env().map(|p| p.join("HarborDesk")))?;
    StartupStore::open_in(dir.join("Dock")).ok()
}

#[derive(Default)]
struct StartupStatus {
    known: bool,
    registered: bool,
    disabled: bool,
    mismatch: bool,
    legacy: bool,
}

fn startup_status(exe: &std::path::Path, backend: &dyn harbor_app_preferences::startup::StartupBackend) -> StartupStatus {
    use harbor_app_preferences::startup::{command, legacy_command, same_command};
    let (Ok(expected), Ok(observed)) = (command(exe), backend.read()) else {
        return StartupStatus::default();
    };
    let registered = observed.registered(&expected);
    StartupStatus {
        known: true,
        registered,
        disabled: observed.disabled_by_windows,
        mismatch: observed.entry.bytes.is_some() && !registered,
        legacy: registered && legacy_command(exe).is_ok_and(|legacy| same_command(&observed.entry, &legacy)),
    }
}

fn read_autostart_status() -> StartupStatus {
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        return startup_status(&exe, &harbor_app_preferences::registry::WindowsStartup::production());
    }
    StartupStatus::default()
}

pub(crate) fn pick_game_program(id: Value) -> Value {
    match crate::wallpaper_storage::pick_exe_dialog("选择要自动启用游戏模式的程序") {
        Ok(path) => json!({"type":"result", "replyTo":id, "ok":true, "path":path}),
        Err(error) => json!({"type":"result", "replyTo":id, "ok":false, "error":error}),
    }
}

fn apply_patch_fields(next: &mut Preferences, payload: &Value) -> Result<(), String> {
    if let Some(lang) = payload.get("language").and_then(Value::as_str) {
        next.language = match lang {
            "zh-CN" => Language::SimplifiedChinese,
            "zh-TW" => Language::TraditionalChinese,
            "en" => Language::English,
            _ => return Err("不支持的语言代码".into()),
        };
    }
    if let Some(theme) = payload.get("uiTheme").and_then(Value::as_str) {
        next.ui_theme = match theme {
            "system" => Theme::System,
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            _ => return Err("不支持的主题值".into()),
        };
    }
    if let Some(scale) = payload.get("interfaceScale").and_then(Value::as_u64) {
        let scale_val = u16::try_from(scale).map_err(|_| "不支持的界面缩放挡位".to_owned())?;
        if harbor_app_preferences::INTERFACE_SCALES.contains(&scale_val) {
            next.interface_scale = scale_val;
        } else {
            return Err("不支持的界面缩放挡位".into());
        }
    }
    if let Some(val) = payload.get("autostart").and_then(Value::as_bool) {
        next.autostart = val;
    }
    if let Some(val) = payload.get("balancedMode").and_then(Value::as_bool) {
        next.balanced_mode = val;
    }
    if let Some(val) = payload.get("gameMode").and_then(Value::as_bool) {
        next.game_mode = val;
    }
    if let Some(val) = payload.get("autoGameMode").and_then(Value::as_bool) {
        next.auto_game_mode = val;
    }
    if let Some(path) = payload["addGameProgram"].as_str() {
        if next.game_programs.len() >= 16 {
            return Err("游戏名单最多可添加 16 个程序".into());
        }
        if next.game_programs.iter().any(|game| game.replace('/', "\\").eq_ignore_ascii_case(&path.replace('/', "\\"))) {
            return Err("该程序已在游戏名单中".into());
        }
        next.game_programs.push(path.to_owned());
        next.validate().map_err(|_| "请选择本机的 .exe 程序")?;
    }
    if let Some(path) = payload["removeGameProgram"].as_str() {
        next.game_programs.retain(|game| game != path);
    }
    if let Some(val) = payload.get("updateReminders").and_then(Value::as_bool) {
        next.update_reminders = val;
    }
    Ok(())
}

fn apply_preferences_patch_with_backend(
    local: &std::path::Path,
    executable: &std::path::Path,
    payload: &Value,
    backend_factory: impl FnOnce() -> Box<dyn harbor_app_preferences::startup::StartupBackend>,
) -> Result<bool, String> {
    let touches_autostart = payload.get("autostart").and_then(Value::as_bool).is_some();
    let next = if touches_autostart {
        let mut session = harbor_app_preferences::Session::open(local, executable, backend_factory())
            .map_err(|err| format!("初始化开机自启会话失败：{err}"))?;
        let mut draft = session
            .saved
            .clone()
            .ok_or_else(|| format!("偏好文件当前只读：{}", session.notice))?;
        apply_patch_fields(&mut draft, payload)?;
        session.edit(draft.clone())?;
        session
            .save_explicit()
            .map_err(|err| format!("保存开机自启设置失败：{err}"))?;
        draft
    } else {
        let store = PrefStore::open_in(local)?;
        let mut draft = store.preferences().clone();
        apply_patch_fields(&mut draft, payload)?;
        let prepared = store.prepare(&draft)?;
        prepared.commit()?;
        draft
    };

    let palette = resolve_theme_palette(next.ui_theme);
    Ok(palette.dark)
}

fn apply_preferences_patch(payload: &Value) -> Result<bool, String> {
    let local = local_app_data_from_env().ok_or_else(|| "未找到 LOCALAPPDATA 目录".to_string())?;
    if let Some(value) = payload.get("desktopScene") {
        let scene = serde_json::from_value(value.clone()).map_err(|_| "无法识别桌面场景")?;
        harbor_app_preferences::shell_state::update_in(&local, |state| state.desktop_scene = scene)?;
        broadcast_preferences_changed();
        return Ok(resolve_theme_palette(harbor_app_preferences::load_from_env().ui_theme).dark);
    }
    let dark = {
        #[cfg(windows)]
        {
            let executable = std::env::current_exe()
                .map_err(|err| format!("无法获取当前程序路径：{err}"))?;
            apply_preferences_patch_with_backend(&local, &executable, payload, || {
                Box::new(harbor_app_preferences::registry::WindowsStartup::production())
            })?
        }
        #[cfg(not(windows))]
        {
            let store = PrefStore::open_in(&local)?;
            let mut draft = store.preferences().clone();
            apply_patch_fields(&mut draft, payload)?;
            let prepared = store.prepare(&draft)?;
            prepared.commit()?;
            resolve_theme_palette(draft.ui_theme).dark
        }
    };
    broadcast_preferences_changed();
    Ok(dark)
}

fn widget_material_code(m: WidgetMaterial) -> &'static str {
    match m {
        WidgetMaterial::LiquidGlass => "liquid-glass",
        WidgetMaterial::FrostedGlass => "frosted-glass",
        WidgetMaterial::Solid => "solid",
        WidgetMaterial::None => "none",
    }
}

fn parse_widget_material(s: &str) -> Option<WidgetMaterial> {
    match s {
        "liquid-glass" => Some(WidgetMaterial::LiquidGlass),
        "frosted-glass" => Some(WidgetMaterial::FrostedGlass),
        "solid" => Some(WidgetMaterial::Solid),
        "none" => Some(WidgetMaterial::None),
        _ => None,
    }
}

const ALL_WIDGET_KINDS: &[(&str, WidgetKind, &str, &str, &str)] = &[
    ("clock", WidgetKind::Clock, "时钟与倒计时", "模拟/数字时钟与倒计时浮窗", "--clock"),
    ("calendar", WidgetKind::Calendar, "桌面日历", "月视图与日程联动卡片", "--calendar"),
    ("todo", WidgetKind::TodoToday, "今日待办", "今天的任务、子任务与提醒", "--todo-today"),
    ("todo-all", WidgetKind::TodoAll, "全部待办", "管理全部日期和未排期的任务", "--todo"),
    ("pomodoro", WidgetKind::Pomodoro, "番茄钟", "专注计时与休息节奏", "--pomodoro"),
    ("almanac", WidgetKind::Almanac, "传统黄历", "农历节气与每日宜忌", "--almanac"),
    ("countdown", WidgetKind::CountdownDays, "倒数日", "重要日期进度与天数组件", "--countdown-days"),
    ("recurring", WidgetKind::TaskSeries, "重复日程与习惯", "设置重复待办，按日期打卡", "--recurring"),
    ("moments", WidgetKind::Moments, "时光相册", "本地照片与视频轮播画框", "--moments"),
];

fn apply_widget_material(target: &str, mat_str: &str) -> Result<usize, String> {
    let mat = parse_widget_material(mat_str).ok_or_else(|| "不支持的组件材质".to_string())?;
    let mut updated = 0usize;
    for &(key, kind, _, _, _) in ALL_WIDGET_KINDS {
        if target != "all" && target != key {
            continue;
        }
        let mut store = WidgetStyleStore::open_default(kind)?;
        let mut prefs = store.preferences().clone();
        for appearance in &mut prefs.appearances {
            appearance.material = mat;
        }
        store.save(&prefs)?;
        updated += 1;
    }
    if updated == 0 {
        return Err("未找到匹配的桌面组件".into());
    }
    Ok(updated)
}

fn collect_widgets() -> Vec<Value> {
    let mut list = Vec::new();
    for &(key, kind, title, desc, flag) in ALL_WIDGET_KINDS {
        let (material, locked, scale) = WidgetStyleStore::open_default(kind)
            .ok()
            .map(|s| {
                let p = s.preferences();
                let mat = p
                    .appearances
                    .get(p.theme)
                    .or_else(|| p.appearances.first())
                    .map(|a| widget_material_code(a.material))
                    .unwrap_or("liquid-glass");
                (mat, p.locked, p.scale)
            })
            .unwrap_or(("liquid-glass", false, 100));
        list.push(json!({
            "key": key,
            "title": title,
            "description": desc,
            "flag": flag,
            "material": material,
            "locked": locked,
            "scale": scale,
            "running": crate::is_glass_widget_running(key),
            "category": "widget",
        }));
    }
    list.push(json!({
        "key": "weather",
        "title": "天气与地点",
        "description": "实时城市天气与温湿风压玻璃卡片",
        "flag": "--weather",
        "material": "liquid-glass",
        "locked": false,
        "scale": 100,
        "running": crate::is_glass_widget_running("weather"),
        "category": "widget",
    }));
    list.push(json!({
        "key": "performance",
        "title": "硬件性能浮窗",
        "description": "CPU / 内存 / GPU 占用、频率与功耗实时监控卡",
        "flag": "--performance",
        "material": "liquid-glass",
        "locked": false,
        "scale": 100,
        "running": crate::is_glass_widget_running("performance"),
        "category": "overlay",
    }));
    list.push(json!({
        "key": "activity-island",
        "title": "灵动岛",
        "description": "顶栏动态胶囊 · 性能/天气/音乐/提醒",
        "flag": "--activity-island",
        "material": "liquid-glass",
        "locked": false,
        "scale": 100,
        "running": is_activity_island_running(),
        "category": "overlay",
    }));
    list.push(json!({
        "key": "spectrum",
        "title": "音频频谱",
        "description": "实时音频波形 · 脉冲/方块/波浪与音乐门控",
        "flag": "--spectrum",
        "material": "liquid-glass",
        "locked": false,
        "scale": 100,
        "running": crate::is_glass_widget_running("spectrum"),
        "category": "overlay",
    }));
    list.push(json!({
        "key": "organizer",
        "title": "桌面整理收纳",
        "description": "开启自动分类收纳盒并隐藏原桌面图标，关闭自动恢复",
        "flag": "--organizer",
        "material": "frosted-glass",
        "locked": false,
        "scale": 100,
        "running": crate::is_any_organizer_running(),
        "category": "overlay",
    }));
    list
}

pub(crate) fn load_local_image_data_url(path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    let meta = std::fs::metadata(p).map_err(|_| "图片文件不存在".to_string())?;
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return Err("图片超过 8 MB 限制".to_string());
    }
    let bytes = std::fs::read(p).map_err(|e| format!("读取图片失败：{e}"))?;
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/png",
    };
    Ok(format!(
        "data:{mime};base64,{}",
        crate::apps::base64_encode(&bytes)
    ))
}

pub(crate) fn wallpaper_maintenance_reply(id: Value, cleanup: bool) -> Value {
    static MAINTENANCE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = MAINTENANCE.try_lock() else {
        return json!({"type":"result","replyTo":id,"ok":false,"error":"壁纸库正在处理其他操作，请稍后重试"});
    };
    if cleanup {
        let (removed, reclaimed, scan) = match crate::wallpaper_storage::cleanup_stale_part_files() {
            Ok(result) => result,
            Err(error) => return json!({"type":"result","replyTo":id,"ok":false,"error":error}),
        };
        let mut message = if removed == 0 && reclaimed == 0 {
            "没有可清理的残留分片".to_string()
        } else {
            format!("已清理 {removed} 个残留分片，释放 {:.1} MiB", reclaimed as f64 / 1048576.0)
        };
        if scan.stale_part_files > 0 {
            message.push_str(&format!("，保留 {} 个分片", scan.stale_part_files));
        }
        return json!({
            "type":"result","replyTo":id,"ok":true,"message":message,"scan":scan,
            "removedCount":removed,"reclaimedBytes":reclaimed,
        });
    }
    let scan = crate::wallpaper_storage::scan_wallpaper_library_now();
    let mut message = format!(
        "已扫描壁纸目录：共发现 {} 张壁纸（动态 {} · 静态 {}）",
        scan.total_count, scan.live_count, scan.static_count
    );
    if scan.stale_part_files > 0 {
        message.push_str(&format!("，另有 {} 个未完成下载分片", scan.stale_part_files));
    }
    json!({"type":"result","replyTo":id,"ok":true,"message":message,"scan":scan})
}

pub(crate) fn wallpaper_reply(id: Value, page: bool, payload: Value) -> Value {
    if page {
        return crate::wallpaper_storage::wallpaper_page(id, payload);
    }
    let thumb = match payload["onlineId"].as_str() {
        #[cfg(windows)]
        Some(item_id) => crate::wallpaper_online::load_online_cover(item_id),
        _ => crate::wallpaper_storage::load_wallpaper_thumb_cached(payload["path"].as_str().unwrap_or_default()),
    };
    match thumb {
        Ok(data) => json!({"type":"result", "replyTo":id, "ok":true, "dataUrl":data}),
        Err(error) => json!({"type":"result", "replyTo":id, "ok":false, "error":error}),
    }
}

fn discover_wallpaper_library_dir() -> Option<std::path::PathBuf> {
    let dir = crate::wallpaper_storage::resolve_storage_dir();
    if dir.is_dir() {
        Some(dir)
    } else {
        None
    }
}

fn collect_wallpapers(wallpaper_dir: &str) -> Value {
    let (favorites_count, history_count, active_count) = resolve_data_root_from_env()
        .and_then(|root| WallpaperLibraryStore::open_in(root.join("Wallpaper")).ok())
        .map(|s| (s.favorites().len(), s.history().len(), s.active_dynamic().len()))
        .unwrap_or((0, 0, 0));
    let scenes: Vec<Value> = builtin_dynamic_catalog()
        .into_iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "name": entry.name,
                "category": entry.category,
                "source": entry.source,
            })
        })
        .collect();

    let rev = crate::wallpaper_storage::wallpaper_library_revision();
    let live = crate::live_wallpaper::current_status();
    let live_active = live.active;
    let storage = crate::wallpaper_storage::storage_info();
    let cloud = crate::wallpaper_storage::load_cloud_snapshot();
    let online = crate::wallpaper_online::current_snapshot();
    let downloads = crate::wallpaper_downloader::download_center_snapshot();
    crate::wallpaper_online::reset_download_progress_baseline();
    let scan = crate::wallpaper_storage::current_scan_status();
    let home_carousel_paths = crate::wallpaper_storage::load_home_carousel_paths();

    json!({
        "directory": wallpaper_dir,
        "libraryDirectory": storage.path,
        "storage": storage,
        "cloud": cloud,
        "online": online,
        "downloads": downloads,
        "scan": scan,
        "homeCarouselPaths": home_carousel_paths,
        "homeCarouselMax": crate::wallpaper_storage::HOME_CAROUSEL_MAX_COUNT,
        "currentPath": crate::desktop_tools::current_system_wallpaper(),
        "staticPreview": crate::static_wallpaper::status(),
        "liveWallpaper": live,
        "revision": rev,
        "scenes": scenes,
        "localCount": scan.total_count,
        "favoritesCount": favorites_count,
        "historyCount": history_count,
        "activeDynamicCount": active_count + usize::from(live_active),
    })
}

fn collect_weather() -> Value {
    WeatherStore::from_env().ok().and_then(|store| store.load().place)
        .map(|place| json!({"configured":true,"name":place.name,"latitude":place.latitude,"longitude":place.longitude}))
        .unwrap_or_else(|| json!({"configured":false}))
}

fn collect_account() -> Value {
    let status = resolve_data_root_from_env().map_or("unverified", |root| {
        harbor_account_core::storage::login_status(&root.join("Account"), harbor_account_core::now())
    });
    json!({"status":status})
}

struct OrganizerStatus {
    desktop_icons: crate::desktop_tools::DesktopIconsStatus,
    organizer_revision: u64,
    organizer_boxes: Vec<Value>,
    single_window: bool,
    auto_new: bool,
    games_target: Option<String>,
    reference_undo: Option<Value>,
    auto_restore_widgets: bool,
    saved_open_count: usize,
}

enum CornerEdit {
    Action(usize, harbor_app_preferences::shell_state::CornerAction),
    Delay(u16),
}

impl CornerEdit {
    fn parse(payload: &Value) -> Option<Self> {
        if !matches!(payload["style"].as_str(), Some("fusion" | "macos" | "smooth")) {
            return None;
        }
        match (payload.get("corner"), payload.get("action"), payload.get("dwellMs")) {
            (Some(corner), Some(action), None) => {
                let index = corner.as_u64().filter(|index| *index < 4)? as usize;
                Some(Self::Action(index, serde_json::from_value(action.clone()).ok()?))
            }
            (None, None, Some(delay)) => {
                let delay = u16::try_from(delay.as_u64()?).ok()?;
                harbor_app_preferences::shell_state::HotCorners::DELAYS.contains(&delay).then_some(Self::Delay(delay))
            }
            _ => None,
        }
    }

    fn apply(self, config: &mut harbor_app_preferences::shell_state::HotCorners) {
        match self {
            Self::Action(index, action) => config.actions[index] = action,
            Self::Delay(delay) => config.dwell_ms = delay,
        }
    }
}

pub fn is_allowlisted_flag(flag: &str) -> bool {
    crate::widget_store::kind_for_flag(flag).is_some() || matches!(
        flag,
        "--edge-dock"
            | "--windowed"
            | "--launcher"
            | "--spotlight"
            | "--window-overview"
            | "--activity-island"
            | "--organizer"
            | "--capture"
            | "--wallpaper"
            | "--music"
            | "--desktop-icons"
            | "--taskbar"
            | "--updates"
            | "--account"
            | "--settings"
            | "--control-center"
            | "--studio"
            | "--quick-center"
    )
}

fn launch_allowlisted_panel(flag: &str, extra: Option<&str>) -> Result<(), String> {
    if !is_allowlisted_flag(flag) {
        return Err(format!("不允许启动未知参数：{flag}"));
    }
    if is_dock_running() {
        let routed_cmd = match (flag, extra) {
            ("--activity-island", _) => Some(174),
            ("--quick-center", _) => Some(152),
            ("--launcher", _) => Some(180),
            ("--spotlight", _) => Some(OPEN_SPOTLIGHT),
            ("--window-overview", _) => Some(OPEN_WINDOW_OVERVIEW),
            ("--studio", None) => Some(169),
            _ => None,
        };
        if let Some(cmd_id) = routed_cmd {
            #[cfg(windows)]
            crate::verify_running_copy(dock_window())?;
            return post_dock_command(cmd_id, 0).then_some(()).ok_or_else(|| "Dock 未能接收打开请求，请重试".into());
        }
    }
    let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径：{e}"))?;
    let mut cmd = Command::new(exe);
    harbor_app_preferences::trial::inherit(&mut cmd);
    cmd.arg(flag);
    if flag == "--studio" {
        if let Some(page) = extra {
            cmd.arg(normalize_page(page));
        }
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("启动 {flag} 失败：{e}"))
}

#[cfg(windows)]
fn dock_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    unsafe { FindWindowW(windows_sys::core::w!("HarborDesk.IndependentDock.Interactive"), std::ptr::null()) }
}

#[cfg(windows)]
pub const REANCHOR_DOCK: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 351;

#[cfg(windows)]
pub(crate) fn reanchor_dock() {
    let dock = dock_window();
    if dock != 0 {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(dock, REANCHOR_DOCK, 0, 0); }
    }
}

#[cfg(windows)]
pub(crate) fn is_dock_running() -> bool {
    dock_window() != 0
}

#[cfg(not(windows))]
fn is_dock_running() -> bool {
    false
}

pub const SYNC_DOCK_BEHAVIOR: usize = 199;
pub const SYNC_DOCK_MATERIAL: usize = 8190;
pub const SYNC_DOCK_THEME: usize = 8191;
pub const OPEN_SPOTLIGHT: usize = 8192;
pub const OPEN_WINDOW_OVERVIEW: usize = 8193;
pub const PREVIEW_DOCK_SIZE: usize = 8194;
pub const SYNC_DOCK_SIZE: usize = 8195;
pub const EDIT_DOCK_SCALE: usize = 8196;
pub const EDIT_DOCK_PLATE: usize = 8197;
pub const SYNC_SMOOTH_LAYOUT: usize = 8203;
#[cfg(windows)]
pub const DOCK_MIN_LENGTH: *const u16 = windows_sys::core::w!("HarborDock.MinimumLengthPercent.v1");
#[cfg(windows)]
pub const DOCK_TEMPORARILY_HIDDEN: *const u16 = windows_sys::core::w!("HarborDock.TemporarilyHidden.v1");

fn dock_minimum_length() -> u8 {
    #[cfg(windows)]
    unsafe {
        let dock = dock_window();
        if dock != 0 {
            return windows_sys::Win32::UI::WindowsAndMessaging::GetPropW(dock, DOCK_MIN_LENGTH).clamp(0, 100) as u8;
        }
    }
    0
}

#[cfg(windows)]
fn is_dock_visible() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetPropW, IsWindowVisible};
    unsafe {
        let hwnd = dock_window();
        hwnd != 0 && (IsWindowVisible(hwnd) != 0 || GetPropW(hwnd, DOCK_TEMPORARILY_HIDDEN) != 0)
    }
}

#[cfg(not(windows))]
fn is_dock_visible() -> bool {
    false
}

fn is_dock_topmost() -> bool {
    harbor_app_preferences::shell_state::load_from_env().dock_topmost
}

fn read_hotkeys_snapshot(enabled: bool) -> Value {
    let default_items = || {
        vec![
            json!({ "id": "launcher", "combo": "Alt + Space", "label": "呼出应用启动台", "registered": false }),
            json!({ "id": "spotlight", "combo": "Alt + Shift + S", "label": "聚焦搜索", "registered": false }),
            json!({ "id": "windowOverview", "combo": "Alt + Shift + W", "label": "窗口总览", "registered": false }),
            json!({ "id": "quickCenter", "combo": "Alt + Shift + C", "label": "呼出快捷控制中心", "registered": false }),
            json!({ "id": "capture", "combo": "Alt + Shift + A", "label": "区域截图与标注", "registered": false }),
            json!({ "id": "desktopIcons", "combo": "Alt + Shift + D", "label": "隐藏 / 恢复系统桌面图标", "registered": false }),
            json!({ "id": "liveWallpaperPause", "combo": "Alt + Shift + P", "label": "暂停 / 恢复动态壁纸", "registered": false }),
            json!({ "id": "island", "combo": "Alt + Shift + I", "label": "打开 / 切换灵动岛", "registered": false }),
        ]
    };
    let path = harbor_app_preferences::local_app_data_from_env()
        .map(|d| d.join("HarborDesk").join("hotkeys-status.json"));
    if let Some(p) = path {
        if let Ok(raw) = std::fs::read_to_string(p) {
            if let Ok(mut parsed) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = parsed.as_object_mut() {
                    obj.insert("enabled".to_string(), Value::Bool(enabled));
                }
                return parsed;
            }
        }
    }
    json!({
        "enabled": enabled,
        "items": default_items(),
    })
}

fn is_activity_island_topmost() -> bool {
    harbor_app_preferences::shell_state::load_from_env().island_topmost
}

#[cfg(windows)]
fn send_island_command(cmd_id: usize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_COMMAND};
    let cls: Vec<u16> = "HarborDesk.ActivityIsland.v1"
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        let hwnd = FindWindowW(cls.as_ptr(), std::ptr::null());
        if hwnd != 0 {
            let _ = PostMessageW(hwnd, WM_COMMAND, cmd_id, 0);
        }
    }
}

#[cfg(not(windows))]
fn send_island_command(_cmd_id: usize) {}

#[cfg(windows)]
fn is_menubar_running() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let cls: Vec<u16> = "HarborDesk.MacMenuBar.v1"
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) != 0 }
}

#[cfg(not(windows))]
fn is_menubar_running() -> bool {
    false
}

#[cfg(windows)]
fn send_menubar_command(cmd_id: usize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_COMMAND};
    let cls: Vec<u16> = "HarborDesk.MacMenuBar.v1"
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        let hwnd = FindWindowW(cls.as_ptr(), std::ptr::null());
        if hwnd != 0 {
            let _ = PostMessageW(hwnd, WM_COMMAND, cmd_id, 0);
        }
    }
}

#[cfg(not(windows))]
fn send_menubar_command(_cmd_id: usize) {}

#[cfg(windows)]
fn activity_island_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    unsafe { FindWindowW(windows_sys::core::w!("HarborDesk.ActivityIsland.v1"), std::ptr::null()) }
}

#[cfg(windows)]
fn is_activity_island_running() -> bool {
    activity_island_window() != 0
}

#[cfg(not(windows))]
fn is_activity_island_running() -> bool {
    false
}

#[cfg(windows)]
pub fn toggle_activity_island(persist: bool, open: impl FnOnce() -> Result<(), String>) -> Result<bool, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let island = activity_island_window();
    let opening = island == 0;
    if !opening {
        crate::verify_running_copy(island)?;
    }
    let dispatch = || {
        if opening {
            return open();
        }
        if unsafe { PostMessageW(island, WM_CLOSE, 0, 0) } == 0 {
            return Err("无法关闭灵动岛，请重试".into());
        }
        Ok(())
    };
    if persist {
        harbor_activity_island::apply_enabled_change(opening, dispatch)?;
    } else {
        dispatch()?;
    }
    Ok(opening)
}

#[cfg(not(windows))]
fn toggle_activity_island(_persist: bool, _open: impl FnOnce() -> Result<(), String>) -> Result<bool, String> {
    Err("灵动岛需要 Windows".into())
}

fn send_dock_command(cmd_id: usize) {
    post_dock_command(cmd_id, 0);
}

#[cfg(windows)]
fn post_dock_command(cmd_id: usize, payload: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_COMMAND};
    unsafe {
        let hwnd = dock_window();
        hwnd != 0 && PostMessageW(hwnd, WM_COMMAND, cmd_id, payload) != 0
    }
}

#[cfg(not(windows))]
fn post_dock_command(_cmd_id: usize, _payload: isize) -> bool {
    false
}

#[cfg(windows)]
fn open_windows_settings(page: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let uri = match page {
        "wifi" => "ms-settings:network-wifi",
        "bluetooth" => "ms-settings:bluetooth",
        "sound" => "ms-settings:sound",
        "display" => "ms-settings:display",
        "personalization" => "ms-settings:personalization",
        _ => return Err("不支持的系统设置页".into()),
    };
    let open: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    let target: Vec<u16> = uri.encode_utf16().chain([0]).collect();
    let rc = unsafe {
        ShellExecuteW(
            0,
            open.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("未能打开 Windows 设置（{rc}）"))
    }
}

#[cfg(not(windows))]
fn open_windows_settings(_page: &str) -> Result<(), String> {
    Err("仅支持 Windows".into())
}

#[cfg(windows)]
fn open_known_folder(target: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let path = match target {
        "program" => std::env::current_exe().ok().and_then(|path| path.parent().map(std::path::Path::to_owned)),
        "data" => resolve_data_root_from_env(),
        "wallpaper" => resolve_wallpaper_root_from_env(),
        "wallpaperLibrary" => discover_wallpaper_library_dir().or_else(resolve_wallpaper_root_from_env),
        _ => None,
    }
    .ok_or_else(|| "无法解析目标目录".to_string())?;
    let _ = std::fs::create_dir_all(&path);
    let open: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    let dir: Vec<u16> = path
        .display()
        .to_string()
        .encode_utf16()
        .chain([0])
        .collect();
    let rc = unsafe {
        ShellExecuteW(
            0,
            open.as_ptr(),
            dir.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("未能打开目录（{rc}）"))
    }
}

#[cfg(not(windows))]
fn open_known_folder(_target: &str) -> Result<(), String> {
    Err("仅支持 Windows".into())
}

#[cfg(windows)]
pub(crate) fn open_shell_target(target: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let open: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    let dst: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let rc = unsafe {
        ShellExecuteW(
            0,
            open.as_ptr(),
            dst.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("未能打开系统视图（{rc}）"))
    }
}

#[cfg(not(windows))]
pub(crate) fn open_shell_target(_target: &str) -> Result<(), String> {
    Err("仅支持 Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taskbar_mode_applies_the_first_choice_and_preserves_it_across_appearance_changes() {
        use crate::desktop_tools::TaskbarMode::*;
        for current in [System, AutoHide, Hidden, HiddenExpanded] {
            for (expected, auto, hidden, expand) in [
                (HiddenExpanded, false, true, true), (Hidden, false, true, false),
                (AutoHide, true, false, false), (System, false, false, false),
            ] {
                let payload = json!({"enabled":true, "autoHide":auto, "fullyHidden":hidden, "releaseSpace":expand});
                assert_eq!(requested_taskbar_mode(current, &payload), expected, "from {current:?}");
            }
            for payload in [json!({"effect":"blur"}), json!({"enabled":false}), json!({"enabled":true})] {
                assert_eq!(requested_taskbar_mode(current, &payload), current);
            }
        }
        assert_eq!(requested_taskbar_mode(System, &json!({"fullyHidden":true})), Hidden);
        assert_eq!(requested_taskbar_mode(HiddenExpanded, &json!({"autoHide":true})), AutoHide);
        assert_eq!(requested_taskbar_mode(System, &json!({"releaseSpace":true})), System);
    }

    #[test]
    fn telemetry_does_not_replace_missing_samples_with_zero() {
        let missing = json!(metrics_to_payload(&Metrics::default()));
        for key in ["cpuPercent", "cpuActiveCores", "gpuPercent", "memoryPercent", "memoryTotalGb", "netDownKbs", "netUpKbs"] {
            assert!(missing[key].is_null(), "{key}");
        }
        let idle = metrics_to_payload(&Metrics {
            cpu_percent: Some(0.0), cpu_logical_cores: 8, gpu_percent: Some(0.0),
            memory: Some(harbor_performance_panel::MemoryReading { used_bytes: 0, total_bytes: 1 << 30 }),
            network: Some(harbor_performance_panel::NetworkRates {
                download_bytes_per_sec: 0.0, upload_bytes_per_sec: -1.0, compared_interfaces: 1,
            }),
            ..Metrics::default()
        });
        assert!(idle.cpu_ready && idle.gpu_ready);
        assert_eq!(idle.cpu_active_cores, Some(0.0));
        assert_eq!(idle.memory_percent, Some(0.0));
        assert_eq!(idle.net_down_kbs, Some(0.0));
        assert_eq!(idle.net_up_kbs, None);
    }

    #[test]
    fn telemetry_subscriptions_are_limited_to_consumers_and_pause_cleanly() {
        let mut clock = StudioBridge::new_widget("clock");
        let mut performance = StudioBridge::new_widget("performance");
        assert!(!clock.sampler.is_active());
        assert!(clock.poll_telemetry().memory_total_gb.is_none());
        assert!(performance.sampler.is_active());
        performance.set_telemetry_active(false);
        assert!(performance.poll_telemetry().memory_total_gb.is_none());
        performance.set_telemetry_active(true);
        assert!(performance.sampler.is_active());
    }

    #[test]
    fn game_list_edits_preserve_manual_mode_and_only_match_full_paths() {
        let mut prefs = Preferences::default();
        let game = r"C:\Games\Sample.exe";
        apply_patch_fields(&mut prefs, &json!({"addGameProgram":game,"autoGameMode":true})).unwrap();
        assert!(prefs.runtime_policy(&["c:/games/SAMPLE.exe"]).game_mode);
        assert!(!prefs.runtime_policy(&[r"D:\Other\Sample.exe"]).game_mode);
        assert!(apply_patch_fields(&mut prefs, &json!({"addGameProgram":"c:/games/sample.exe"})).is_err());
        assert!(apply_patch_fields(&mut prefs.clone(), &json!({"addGameProgram":"sample.txt"})).is_err());
        apply_patch_fields(&mut prefs, &json!({"removeGameProgram":game})).unwrap();
        assert!(!prefs.runtime_policy(&[game]).game_mode);
        assert!(prefs.auto_game_mode);
        apply_patch_fields(&mut prefs, &json!({"gameMode":true})).unwrap();
        assert!(prefs.runtime_policy(&[]).game_mode);
    }

    #[test]
    fn normalizes_studio_pages_safely() {
        assert_eq!(studio_code_to_page(studio_page_to_code("quick-center")), "quick-center");
        assert_eq!(normalize_page("appearance"), "appearance");
        assert_eq!(normalize_page("DOCK"), "appearance");
        assert_eq!(normalize_page("island"), "island");
        assert_eq!(normalize_page("activity-island"), "island");
        assert_eq!(normalize_page("widgets"), "widgets");
        assert_eq!(normalize_page("wallpaper"), "wallpapers");
        assert_eq!(normalize_page("music"), "music");
        assert_eq!(normalize_page("perf"), "performance");
        assert_eq!(normalize_page("general"), "settings");
        assert_eq!(normalize_page("../../../evil"), "overview");
    }

    #[test]
    #[ignore = "Requires isolated USERPROFILE/Desktop/HarborSearchProbe.exe and LOCALAPPDATA under HARBORDOCK_SEARCH_FIXTURE"]
    fn spotlight_opens_the_indexed_test_application() {
        let base = std::path::PathBuf::from(std::env::var_os("HARBORDOCK_SEARCH_FIXTURE").unwrap());
        assert!(base.is_absolute());
        assert_eq!(std::env::var_os("USERPROFILE").unwrap(), base.as_os_str());
        assert_eq!(std::env::var_os("LOCALAPPDATA").unwrap(), base.join("Local").as_os_str());
        let probe = base.join("Desktop/HarborSearchProbe.exe");
        let receipt = probe.with_extension("exe.log");
        assert!(probe.is_file() && !receipt.exists());
        let mut bridge = StudioBridge::with_telemetry("overview", false);
        let started = std::time::Instant::now();
        let index = loop {
            let (_, reply) = bridge.handle_message(r#"{"action":"getSpotlightIndex"}"#);
            assert_eq!(reply["ok"], true);
            if reply["data"]["loading"] != true { break reply; }
            assert!(started.elapsed().as_secs() < 20);
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let entry = index["data"]["apps"].as_array().unwrap().iter().find(|app| {
            app["source"].as_str().is_some_and(|source| std::path::Path::new(source) == probe)
        }).unwrap();
        let request = json!({"action":"launchApp","payload":{"id":entry["id"]}});
        let (command, reply) = bridge.handle_message(&request.to_string());
        assert_eq!(reply["ok"], true);
        assert!(matches!(command, Some(WindowCommand::Close)));
        while !receipt.is_file() {
            assert!(started.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[test]
    fn hot_corner_edits_are_scoped_and_allow_only_known_actions_and_delays() {
        let mut state = harbor_app_preferences::shell_state::HotCorners::default();
        for (index, name) in ["spotlight", "windowOverview", "launcher", "quickCenter"].iter().enumerate() {
            CornerEdit::parse(&json!({"style":"fusion","corner":index,"action":name})).unwrap().apply(&mut state);
        }
        CornerEdit::parse(&json!({"style":"fusion","dwellMs":300})).unwrap().apply(&mut state);
        assert_eq!(serde_json::to_value(state).unwrap(), json!({"actions":["spotlight","windowOverview","launcher","quickCenter"],"dwellMs":300}));
        for invalid in [
            json!({"style":"other","corner":0,"action":"spotlight"}),
            json!({"style":"fusion","corner":4,"action":"launcher"}),
            json!({"style":"macos","corner":2,"action":"unknown"}),
            json!({"style":"macos","dwellMs":0}),
            json!({"style":"fusion","dwellMs":300,"corner":1,"action":"off"}),
        ] {
            assert!(CornerEdit::parse(&invalid).is_none());
        }
    }

    #[test]
    fn spotlight_targets_only_existing_folders_and_named_pages() {
        assert!(is_allowlisted_flag("--spotlight"));
        assert!(is_allowlisted_flag("--window-overview"));
        let mut bridge = StudioBridge::with_telemetry("overview", false);
        for target in [
            json!({"kind":"folder", "id":0,"path":"C:\\Windows"}),
            json!({"kind":"file", "id":0,"serial":1,"path":"C:\\Windows\\notepad.exe"}),
            json!({"kind":"windows", "page":"unsupported"}),
            json!({"kind":"settings", "page":"not-a-page"}),
            json!({"kind":"settings", "page":""}),
        ] {
            let message = json!({"action":"openSpotlightTarget", "payload":target});
            let (command, response) = bridge.handle_message(&message.to_string());
            assert!(command.is_none());
            assert_eq!(response["ok"], false);
        }
        for page in ["appearance", "dock-behavior", "smooth-layout", "quick-center", "settings", "widgets", "wallpapers", "taskbar", "desktop-icons", "organizer", "music", "island", "performance", "about", "updates"] {
            assert_eq!(studio_code_to_page(studio_page_to_code(page)), page);
        }
    }

    #[test]
    fn rejects_unknown_panel_flags() {
        assert!(is_allowlisted_flag("--clock"));
        assert!(is_allowlisted_flag("--studio"));
        assert!(!is_allowlisted_flag("--todo-all"));
        assert!(!is_allowlisted_flag("todo"));
        assert!(!is_allowlisted_flag(" --clock"));
        assert!(!is_allowlisted_flag("--evil-exec"));
        assert!(!is_allowlisted_flag("cmd.exe"));
    }

    #[test]
    fn catalog_rejects_missing_duplicate_and_misrouted_tasks() {
        let mut entries = collect_widgets();
        assert!(crate::check_widget_catalog(&entries[1..]).is_err());
        entries.push(entries[0].clone());
        assert!(crate::check_widget_catalog(&entries).is_err());
        entries.pop();
        let today = entries.iter_mut().find(|item| item["key"] == "todo").unwrap();
        today["flag"] = json!("--todo");
        assert!(crate::check_widget_catalog(&entries).is_err());
    }

    #[test]
    fn widget_only_sends_active_items_on_change_and_resync() {
        let mut bridge = StudioBridge::new_widget("organizer:box-apps");
        let path = std::env::temp_dir().join(format!("box-{}.txt", harbor_update_installer::nonce()));
        std::fs::write(&path, "first").unwrap();
        let mut boxes = vec![
            crate::widget_store::OrganizerBox::default(),
            crate::widget_store::OrganizerBox {
                id: "box-docs".into(),
                title: "文档".into(),
                paths: vec![path.display().to_string()],
                ..Default::default()
            },
        ];
        let mut update = |boxes: &[_], selected: Option<&str>, initial| {
            let mut payload = json!({});
            bridge.attach_organizer_boxes(&mut payload, boxes, selected, initial);
            assert_eq!(bridge.organizer_target(), payload["organizerBox"]["id"].as_str());
            assert!(payload["allOrganizerBoxes"].as_array().unwrap().iter()
                .all(|entry| entry.get("items").is_none() && entry.get("paths").is_none()));
            payload["organizerBox"].take()
        };
        let first = update(&boxes, None, true);
        assert_eq!(first["items"], json!([]));
        let docs = update(&boxes, Some("box-docs"), false);
        assert_eq!(docs["items"][0]["sizeBytes"], 5);
        assert!(docs["items"][0].get("icon").is_none());
        boxes[1].title = "资料".into();
        let renamed = update(&boxes, None, false);
        assert_eq!(renamed["id"], "box-docs");
        assert_eq!(renamed["revision"], docs["revision"]);
        assert!(renamed.get("items").is_none());
        assert_eq!(update(&boxes, Some("box-docs"), false)["items"], docs["items"]);
        boxes[1].collapsed = true;
        assert!(update(&boxes, None, false).get("items").is_none());
        boxes[1].collapsed = false;
        assert_eq!(update(&boxes, None, false)["items"], docs["items"]);
        std::fs::write(&path, "updated").unwrap();
        assert_eq!(update(&boxes, None, false)["items"][0]["sizeBytes"], 7);
        std::fs::remove_file(path).unwrap();
        assert_eq!(update(&boxes, None, false)["items"], json!([]));
        assert_eq!(update(&boxes[..1], None, false)["id"], "box-apps");
    }

    #[test]
    fn organizer_memberships_and_desktop_list_change_independently() {
        let mut cache = StateCache::default();
        let mut entry = crate::widget_store::OrganizerBox {
            paths: vec!["first".into(), "second".into()],
            ..Default::default()
        };
        cache.update_organizer_paths(vec![entry.clone()]);
        for action in ["getState", "refresh", "updateOrganizerBox", "toggleOrganizerBox"] {
            cache.invalidate_for_action(action);
        }
        entry.title = "新标题".into();
        cache.update_organizer_paths(vec![entry.clone()]);
        assert_eq!(cache.organizer_revision, 1);
        entry.paths.reverse();
        cache.update_organizer_paths(vec![entry.clone()]);
        assert_eq!(cache.organizer_revision, 2);
        assert_eq!(cache.organizer_paths[&entry.id], entry.paths);
        assert_eq!(cache.desktop_revision, 0);
        cache.invalidate_for_action("collectDesktopGames");
        assert_eq!(cache.desktop_revision, 1);
    }

    #[test]
    fn smooth_layout_requires_a_revision_three_sections_and_known_modules() {
        for invalid in [
            json!({"order":["apps","tools","status"],"hidden":[]}),
            json!({"revision":"old","order":["apps","tools"],"hidden":[]}),
            json!({"revision":"old","order":["apps","tools","other"],"hidden":[]}),
            json!({"revision":"old","order":["apps","tools","status"],"hidden":[],"path":"other"}),
            json!({"revision":"old","order":["apps","tools","status"],"hidden":["unknown"]}),
            json!({"revision":"old","order":["apps","tools","status"]}),
        ] {
            assert!(serde_json::from_value::<SmoothLayoutEdit>(invalid).is_err());
        }
        let valid = json!({
            "revision":"current","order":["apps","tools","status"],"hidden":["builtin.search"],
            "items":[{"module":"builtin.search","section":"status","width":50,"compact":true}]
        });
        for (field, replacement) in [
            ("order", json!(["tools","apps","other"])),
            ("hidden", json!(["unknown"])),
            ("items", json!([{"module":"builtin.search","section":"tools","width":0}])),
            ("items", json!([{"module":"unknown","section":"tools","width":0,"compact":false}])),
            ("path", json!("other")),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = replacement;
            assert!(serde_json::from_value::<SmoothLayoutEdit>(invalid).is_err());
        }
        assert!(serde_json::from_value::<SmoothLayoutEdit>(valid).is_ok());
    }

    #[test]
    fn dock_pin_limit_rejects_invalid_settings() {
        let mut bridge = StudioBridge::new("dock-behavior");
        for limit in [json!(0), json!(-1), json!(1.5), json!("5"), json!(harbor_dock_pins::MAX_PINS + 1)] {
            let request = json!({"id":"pins","action":"setDockPinLimit","payload":{"limit":limit}});
            let (_, response) = bridge.handle_message(&request.to_string());
            assert_eq!(response["ok"], false);
            assert!(response["error"].as_str().unwrap().contains("整数"));
        }
    }

    #[test]
    fn bridge_returns_full_state_and_rejects_bad_action() {
        let mut bridge = StudioBridge::new("appearance");
        let (cmd, resp) = bridge.handle_message(r#"{"id":"1","action":"getState"}"#);
        assert!(cmd.is_none());
        assert_eq!(resp["type"], "state");
        assert_eq!(resp["initialPage"], "appearance");
        assert!(resp.get("desktopItems").is_none());
        assert!(resp["organizerBoxes"].as_array().unwrap().iter().all(|entry|
            entry.get("previewIcons").is_none() && entry.get("paths").is_none()));
        let (_, paths) = bridge.handle_message(r#"{"id":"paths","action":"getOrganizerPaths"}"#);
        assert_eq!(paths["organizerRevision"], resp["organizerRevision"]);
        assert!(paths["paths"].is_object());
        bridge.invalidate_volatile_caches(false);
        assert_eq!(bridge.cache.desktop_revision, 0);
        bridge.invalidate_volatile_caches(true);
        assert_eq!(bridge.cache.desktop_revision, 1);
        let (_, refreshed) = bridge.handle_message(r#"{"id":"desktop","action":"refreshDesktopItems"}"#);
        assert_eq!(refreshed["type"], "state");
        assert_eq!(refreshed["replyTo"], "desktop");
        assert_eq!(refreshed["desktopRevision"], 2);
        assert!(refreshed.get("desktopItems").is_none());
        let identity = serde_json::to_value(crate::build_info()).unwrap();
        for (key, value) in identity.as_object().unwrap() {
            assert_eq!(resp["app"][key], *value, "{key}");
        }
        assert_eq!(resp["app"]["version"], resp["update"]["currentVersion"]);
        let registered = resp["widgets"].as_array().unwrap();
        assert_eq!(registered.len(), 14);
        assert_eq!(crate::check_widget_catalog(registered).unwrap(), 12);

        let (cmd2, resp2) = bridge.handle_message(
            r#"{"id":"2","action":"launchPanel","payload":{"flag":"calc.exe"}}"#,
        );
        assert!(cmd2.is_none());
        assert_eq!(resp2["ok"], false);
        let (command, result) = bridge.handle_message(
            r#"{"id":"3","action":"installAppUpdate","payload":{"target":"another copy"}}"#,
        );
        assert!(command.is_none());
        assert_eq!(result["ok"], false);
        assert!(result["error"].as_str().unwrap().contains("目标"));
    }

    #[test]
    fn studio_themes_catalog_is_rich_and_default_is_non_violet() {
        assert!(STUDIO_THEMES.len() >= 7);
        assert_eq!(STUDIO_THEMES[0].id, "obsidian");
        assert_eq!(STUDIO_THEMES[0].dock_preset, "original");
        assert!(STUDIO_THEMES.iter().any(|t| !t.dark));
        assert!(STUDIO_THEMES.iter().any(|t| t.id == "lume-violet"));
        let mut bridge = StudioBridge::new("overview");
        let state = bridge.full_state_json();
        assert_eq!(state["themes"].as_array().map(|a| a.len()), Some(STUDIO_THEMES.len()));
        let (_, bad_theme) = bridge.handle_message(
            r#"{"id":"t1","action":"setStudioTheme","payload":{"theme":"nonexistent"}}"#,
        );
        assert_eq!(bad_theme["ok"], false);

        assert!(state["activityIsland"]["scalePercent"].is_u64());
        assert!(state["activityIsland"]["autoHide"].is_boolean());
        assert!(state["activityIsland"]["centered"].is_boolean());
        assert!(state["audio"]["volume"].is_u64());
        assert!(state["audio"]["muted"].is_boolean());
        assert!(state["dock"]["edge"].is_string());
        assert!(state["dock"]["reflection"].is_boolean());
        assert!(state["telemetry"]["cpuLogicalCores"].is_u64());
        assert!(state["telemetry"]["memoryUsedGb"].is_f64());
        assert!(state["telemetry"]["memoryTotalGb"].is_f64());
        assert!(state["desktopStyle"].is_string());
        assert!(state["menuBar"]["running"].is_boolean());
        let (_, bad_style) = bridge.handle_message(
            r#"{"id":"ds1","action":"setDesktopStyle","payload":{"style":"unknown"}}"#,
        );
        assert_eq!(bad_style["ok"], false);
        let (_, bad_scale) = bridge.handle_message(
            r#"{"id":"s1","action":"setIslandScale","payload":{"percent":999}}"#,
        );
        assert_eq!(bad_scale["ok"], false);
    }

    #[cfg(windows)]
    #[test]
    fn autostart_patch_commits_and_removes_registry_entry() {
        use harbor_app_preferences::{registry::TemporaryKey, startup::command};
        let root = std::env::temp_dir().join(format!(
            "harbor-bridge-autostart-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let qa_key = TemporaryKey::new().unwrap();
        let exe = std::env::current_exe().unwrap();
        let expected_cmd = command(&exe).unwrap();

        apply_preferences_patch_with_backend(
            &root,
            &exe,
            &json!({"autostart": true}),
            || Box::new(qa_key.backend()),
        )
        .unwrap();
        assert_eq!(qa_key.owned().unwrap(), expected_cmd);
        assert!(PrefStore::open_in(&root).unwrap().preferences().autostart);
        let status = startup_status(&exe, &qa_key.backend());
        assert!(status.registered && status.known && !status.legacy);
        assert!(startup_status(&exe.with_file_name("Other.exe"), &qa_key.backend()).mismatch);
        use harbor_app_preferences::startup::prepare_legacy_startup;
        assert!(!prepare_legacy_startup(&exe.with_file_name("Other.exe"), &mut qa_key.backend()).unwrap());
        assert!(prepare_legacy_startup(&exe, &mut qa_key.backend()).unwrap());
        assert!(startup_status(&exe, &qa_key.backend()).legacy);
        assert!(!prepare_legacy_startup(&exe, &mut qa_key.backend()).unwrap());
        apply_preferences_patch_with_backend(&root, &exe, &json!({"autostart":true}), || Box::new(qa_key.backend())).unwrap();
        assert_eq!(qa_key.owned().unwrap(), expected_cmd);

        apply_preferences_patch_with_backend(
            &root,
            &exe,
            &json!({"autostart": false}),
            || Box::new(qa_key.backend()),
        )
        .unwrap();
        assert!(qa_key.owned().unwrap().bytes.is_none());
        assert!(!PrefStore::open_in(&root).unwrap().preferences().autostart);

        qa_key.close().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn get_state_reuses_warm_caches_while_refresh_clears_them() {
        let mut bridge = StudioBridge::new("overview");
        let _ = bridge.handle_message(r#"{"id":"warm-1","action":"getState"}"#);
        let warm_brightness_at = bridge.cache.brightness.as_ref().unwrap().0;
        let warm_outputs_at = bridge.cache.audio_outputs.as_ref().unwrap().0;
        let warm_sessions_at = bridge.cache.audio_sessions.as_ref().unwrap().0;
        let warm_hw_at = bridge.cache.hardware_env.as_ref().unwrap().0;
        let warm_radio_at = bridge.cache.radio.as_ref().unwrap().0;

        let (_, state) = bridge.handle_message(r#"{"id":"warm-2","action":"getState"}"#);
        assert_eq!(state["type"], "state");
        assert_eq!(bridge.cache.brightness.as_ref().unwrap().0, warm_brightness_at);
        assert_eq!(bridge.cache.audio_outputs.as_ref().unwrap().0, warm_outputs_at);
        assert_eq!(bridge.cache.audio_sessions.as_ref().unwrap().0, warm_sessions_at);
        assert_eq!(bridge.cache.hardware_env.as_ref().unwrap().0, warm_hw_at);
        assert_eq!(bridge.cache.radio.as_ref().unwrap().0, warm_radio_at);

        bridge.cache.invalidate_for_action("refresh");
        assert!(bridge.cache.brightness.is_none());
        assert!(bridge.cache.audio_outputs.is_none());
        assert!(bridge.cache.audio_sessions.is_none());
        assert!(bridge.cache.hardware_env.is_none());
        assert!(bridge.cache.radio.is_none());
    }

    #[test]
    fn get_organizer_status_skips_hardware_caches() {
        let mut bridge = StudioBridge::new("overview");
        assert!(bridge.cache.brightness.is_none());
        assert!(bridge.cache.audio_outputs.is_none());
        assert!(bridge.cache.audio_sessions.is_none());
        assert!(bridge.cache.hardware_env.is_none());
        assert!(bridge.cache.radio.is_none());

        let (cmd, resp) = bridge.handle_message(r#"{"id":"org-1","action":"getOrganizerStatus"}"#);
        assert!(cmd.is_none());
        assert_eq!(resp["type"], "result");
        assert_eq!(resp["replyTo"], "org-1");
        assert_eq!(resp["ok"], true);
        assert!(resp["organizerBoxes"].is_array());
        assert!(resp["organizerRevision"].is_u64());
        assert!(resp["desktopIcons"].is_object());
        assert!(resp.get("organizerGamesTarget").is_some());
        assert!(resp.get("organizerReferenceUndo").is_some());
        assert!(bridge.cache.brightness.is_none());
        assert!(bridge.cache.audio_outputs.is_none());
        assert!(bridge.cache.audio_sessions.is_none());
        assert!(bridge.cache.hardware_env.is_none());
        assert!(bridge.cache.radio.is_none());
    }
}
