//! Lightweight, schema-tolerant persisted shell state for Dock and Activity Island
//! (`%LOCALAPPDATA%\HarborDesk\shell-state.json`).
//! Kept separate from `Preferences` (`deny_unknown_fields`) to preserve full
//! backward compatibility with existing preferences files and tests.

use crate::{runtime::local_app_data_from_env, store, INTERFACE_SCALES};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const SHELL_STATE_FILE: &str = "shell-state.json";
pub const DEFAULT_DOCK_PIN_LIMIT: usize = 12;
pub const MAX_DOCK_PINS: usize = 32;
const MAX_SHELL_STATE_BYTES: usize = 32768;

fn optional_setting<'de, Deserializer, Setting>(source: Deserializer) -> Result<Setting, Deserializer::Error>
where
    Deserializer: serde::Deserializer<'de>,
    Setting: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(source)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}
pub const MAX_UPDATE_MIRRORS: usize = 20;
pub const DEFAULT_UPDATE_MIRROR_LIMIT: u8 = 4;
pub const DEFAULT_UPDATE_MIRRORS: &[&str] = &[
    "https://gh-proxy.com/",
    "https://edgeone.gh-proxy.com/",
    "https://ghfast.top/",
    "https://ghproxy.net/",
];
static STATE_IO_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DockMode {
    Smart,
    Auto,
    #[default]
    #[serde(other)]
    Desktop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopScene {
    #[default]
    Custom,
    Work,
    Game,
    Media,
}

impl DesktopScene {
    pub fn apply(self, preferences: &mut crate::Preferences) {
        if self != Self::Custom {
            preferences.game_mode = self == Self::Game;
            preferences.balanced_mode = self != Self::Media;
            preferences.auto_game_mode = false;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdateMirrorEntry {
    pub url: String,
    pub enabled: bool,
    pub builtin: bool,
}

impl Default for UpdateMirrorEntry {
    fn default() -> Self {
        Self {
            url: String::new(),
            enabled: true,
            builtin: false,
        }
    }
}

pub fn default_update_mirrors() -> Vec<UpdateMirrorEntry> {
    DEFAULT_UPDATE_MIRRORS
        .iter()
        .map(|url| UpdateMirrorEntry {
            url: (*url).to_string(),
            enabled: true,
            builtin: true,
        })
        .collect()
}

fn default_update_mirrors_enabled() -> bool {
    true
}

fn default_update_mirror_limit() -> u8 {
    DEFAULT_UPDATE_MIRROR_LIMIT
}

fn default_update_remember_last_channel() -> bool {
    true
}

pub fn normalize_update_channel_mode(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mirror" => "mirror",
        "preferred-ip" => "preferred-ip",
        "proxy" => "proxy",
        "direct" => "direct",
        _ => "auto",
    }
}

pub fn is_safe_public_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        || octets[0] == 0
        || octets[0] >= 240)
}

pub fn normalize_update_preferred_ip(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let ip = trimmed
        .parse::<Ipv4Addr>()
        .map_err(|_| "优选 IP 必须是合法的 IPv4 地址（例如 1.1.1.1）".to_string())?;
    if !is_safe_public_ipv4(ip) {
        return Err("优选 IP 必须是公网 IPv4 地址，不支持内网或回环地址".into());
    }
    Ok(ip.to_string())
}

pub fn normalize_update_mirror_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("镜像地址不能为空".into());
    }
    if trimmed.len() > 200
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || !ch.is_ascii())
    {
        return Err("镜像地址包含无效字符或长度超限".into());
    }
    let with_scheme = if trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with("http://") {
        return Err("为保证传输安全，GitHub 镜像仅支持 https:// 地址".into());
    } else if trimmed.contains("://") {
        return Err("仅支持 https:// 开头的 GitHub 镜像地址".into());
    } else {
        format!("https://{trimmed}")
    };
    let rest = with_scheme
        .strip_prefix("https://")
        .ok_or_else(|| "仅支持 https:// 开头的 GitHub 镜像地址".to_string())?;
    if rest.contains('?') || rest.contains('#') || rest.contains('@') || rest.contains('\\') {
        return Err("镜像前缀不能包含查询参数、锚点或认证信息".into());
    }
    let (authority, path_raw) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err("镜像地址缺少域名".into());
    }
    let (host, port_suffix) = match authority.rsplit_once(':') {
        Some((host_part, port_part)) => {
            let port = port_part
                .parse::<u16>()
                .ok()
                .filter(|&val| val > 0)
                .ok_or_else(|| "镜像端口号无效".to_string())?;
            if port == 443 {
                (host_part, String::new())
            } else {
                (host_part, format!(":{port}"))
            }
        }
        None => (authority, String::new()),
    };
    let host_low = host.to_ascii_lowercase();
    if host_low.is_empty()
        || host_low == "localhost"
        || host_low.ends_with(".localhost")
        || host_low.ends_with(".local")
        || !host_low.contains('.')
        || host_low.starts_with('.')
        || host_low.ends_with('.')
        || host_low.contains("..")
        || !host_low
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-'))
    {
        return Err("镜像域名格式无效，请填写公网 HTTPS 域名（如 https://ghfast.top/）".into());
    }
    if let Ok(ip) = host_low.parse::<Ipv4Addr>() {
        if !is_safe_public_ipv4(ip) {
            return Err("镜像地址不能指向内网或本机 IP".into());
        }
    }
    let clean_path = path_raw.trim_end_matches('/');
    if clean_path.contains("..") {
        return Err("镜像路径不能包含 ..".into());
    }
    if clean_path.is_empty() {
        Ok(format!("https://{host_low}{port_suffix}/"))
    } else {
        Ok(format!("https://{host_low}{port_suffix}{clean_path}/"))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum DockStyle {
    #[default]
    Fusion,
    Classic,
    Smooth,
}

impl DockStyle {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "fusion" => Some(Self::Fusion),
            "macos" => Some(Self::Classic),
            "smooth" => Some(Self::Smooth),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Fusion => "fusion",
            Self::Classic => "macos",
            Self::Smooth => "smooth",
        }
    }
}

impl From<bool> for DockStyle {
    fn from(classic: bool) -> Self {
        if classic { Self::Classic } else { Self::Fusion }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockProfile {
    Original,
    Alternate,
    Smooth,
}

impl DockProfile {
    pub fn directory(self, root: PathBuf) -> PathBuf {
        match self {
            Self::Original => root,
            Self::Alternate => root.join("Alternate"),
            Self::Smooth => root.join("Smooth"),
        }
    }
}

impl From<bool> for DockProfile {
    fn from(alternate: bool) -> Self {
        if alternate { Self::Alternate } else { Self::Original }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockSize {
    pub scale: u8,
    pub length: u8,
    pub thickness: u8,
}

impl Default for DockSize {
    fn default() -> Self {
        Self {
            scale: 100,
            length: 0,
            thickness: 100,
        }
    }
}

impl DockSize {
    pub fn constrained(self, classic: bool) -> Self {
        Self {
            scale: self.scale.clamp(50, 140),
            length: self.length.min(100),
            thickness: if classic {
                self.thickness.clamp(91, 200)
            } else {
                self.thickness.clamp(70, 150)
            },
        }
    }

    pub fn preview_code(self, style: impl Into<DockStyle>) -> usize {
        u32::from_le_bytes([self.scale, self.length, self.thickness, style.into() as u8]) as usize
    }

    pub fn from_preview(code: usize, expected: impl Into<DockStyle>) -> Option<Self> {
        let expected = expected.into();
        let [scale, length, thickness, style] = u32::try_from(code).ok()?.to_le_bytes();
        let size = Self { scale, length, thickness };
        (style == expected as u8 && size == size.constrained(expected == DockStyle::Classic)).then_some(size)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DockMotion {
    pub launch: bool,
    pub attention: bool,
    pub edge: bool,
    pub reduced: bool,
}

impl Default for DockMotion {
    fn default() -> Self {
        Self {
            launch: true,
            attention: true,
            edge: true,
            reduced: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopLayout {
    pub style: String,
    pub edge: String,
    pub menubar: bool,
    pub island: bool,
}

impl DesktopLayout {
    pub fn with_style(self, style: DockStyle) -> Self {
        Self {
            style: style.name().into(),
            edge: self.edge,
            menubar: style == DockStyle::Classic,
            island: match style {
                DockStyle::Fusion => true,
                DockStyle::Classic => false,
                DockStyle::Smooth => self.style != "macos" && self.island,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CornerAction {
    #[default]
    Off,
    Spotlight,
    WindowOverview,
    Launcher,
    QuickCenter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HotCorners {
    pub actions: [CornerAction; 4],
    pub dwell_ms: u16,
}

impl Default for HotCorners {
    fn default() -> Self {
        Self { actions: [CornerAction::Off; 4], dwell_ms: 550 }
    }
}

impl HotCorners {
    pub const DELAYS: [u16; 4] = [300, 550, 900, 1300];

    fn normalize(&mut self) {
        if !Self::DELAYS.contains(&self.dwell_ms) {
            self.dwell_ms = Self::default().dwell_ms;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IconHideSource {
    #[default]
    Manual,
    Organizer,
    Idle { list: u64, input: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskbarVisibility {
    #[default]
    System,
    Auto,
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarPreference {
    pub mode: TaskbarVisibility,
    pub expand: Option<bool>,
}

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
    pub update_channel_mode: String,
    #[serde(default = "default_update_mirrors_enabled")]
    pub update_mirrors_enabled: bool,
    #[serde(default = "default_update_mirror_limit")]
    pub update_mirror_limit: u8,
    #[serde(default = "default_update_mirrors")]
    pub update_mirrors: Vec<UpdateMirrorEntry>,
    pub update_proxy_url: String,
    pub update_preferred_ip: String,
    #[serde(default = "default_update_remember_last_channel")]
    pub update_remember_last_channel: bool,
    pub update_include_prerelease: bool,
    pub desktop_style: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_before_presets: Option<DesktopLayout>,
    pub menubar_enabled: bool,
    pub menubar_topmost: bool,
    pub menubar_auto_hide: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub menubar_layout: crate::bar_layout::BarLayout,
    #[serde(deserialize_with = "optional_setting", skip_serializing_if = "Option::is_none")]
    pub menubar_before_edit: Option<crate::bar_layout::BarLayout>,
    #[serde(deserialize_with = "optional_setting")]
    pub quick_center_layout: crate::quick_layout::QuickLayout,
    #[serde(deserialize_with = "optional_setting", skip_serializing_if = "Option::is_none")]
    pub quick_center_before_edit: Option<crate::quick_layout::QuickLayout>,
    pub dock_topmost: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub desktop_scene: DesktopScene,
    pub dock_mode: DockMode,
    pub dock_recent_apps: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub dock_pin_limit: usize,
    #[serde(deserialize_with = "optional_setting")]
    pub fusion_recycle_bin: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub classic_recycle_bin: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub smooth_recycle_bin: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub fusion_corners: HotCorners,
    #[serde(deserialize_with = "optional_setting")]
    pub classic_corners: HotCorners,
    #[serde(deserialize_with = "optional_setting")]
    pub smooth_corners: HotCorners,
    pub dock_edge: String,
    pub dock_reflection: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub dock_original_macos: Option<bool>,
    #[serde(deserialize_with = "optional_setting")]
    pub fusion_wallpaper_tint: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub classic_wallpaper_tint: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub smooth_wallpaper_tint: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub smooth_joined: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub fusion_dock_size: DockSize,
    #[serde(deserialize_with = "optional_setting")]
    pub classic_dock_size: DockSize,
    #[serde(deserialize_with = "optional_setting")]
    pub smooth_dock_size: DockSize,
    #[serde(deserialize_with = "optional_setting")]
    pub fusion_motion: DockMotion,
    #[serde(deserialize_with = "optional_setting")]
    pub classic_motion: DockMotion,
    #[serde(deserialize_with = "optional_setting")]
    pub smooth_motion: DockMotion,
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
    pub island_compact_monitor: bool,
    pub island_care_water_mins: u16,
    pub island_care_stand_mins: u16,
    pub taskbar_enabled: bool,
    pub taskbar_effect: String,
    pub taskbar_auto_hide: bool,
    pub taskbar_fully_hidden: bool,
    pub taskbar_release_space: bool,
    #[serde(deserialize_with = "optional_setting")]
    pub taskbar_preference: TaskbarPreference,
    pub owned_taskbar_original_auto_hide: Option<bool>,
    pub desktop_icons_double_click: bool,
    pub desktop_icons_auto_hide: bool,
    pub desktop_icons_idle_seconds: u16,
    pub owned_desktop_icons_original_hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owned_desktop_icons_system_hidden: Option<bool>,
    pub desktop_icons_hide_source: IconHideSource,
    pub desktop_icons_manual_hidden: bool,
    pub organizer_hide_icons_on_open: bool,
    pub organizer_hide_icons_on_restore: bool,
    pub static_wallpaper_path: String,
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
            update_channel_mode: "auto".to_string(),
            update_mirrors_enabled: true,
            update_mirror_limit: DEFAULT_UPDATE_MIRROR_LIMIT,
            update_mirrors: default_update_mirrors(),
            update_proxy_url: String::new(),
            update_preferred_ip: String::new(),
            update_remember_last_channel: true,
            update_include_prerelease: false,
            desktop_style: "fusion".to_string(),
            layout_before_presets: None,
            menubar_enabled: false,
            menubar_topmost: true,
            menubar_auto_hide: false,
            menubar_layout: Default::default(),
            menubar_before_edit: None,
            quick_center_layout: Default::default(),
            quick_center_before_edit: None,
            dock_topmost: false,
            desktop_scene: DesktopScene::Custom,
            dock_mode: DockMode::Desktop,
            dock_recent_apps: true,
            dock_pin_limit: DEFAULT_DOCK_PIN_LIMIT,
            fusion_recycle_bin: false,
            classic_recycle_bin: true,
            smooth_recycle_bin: false,
            fusion_corners: HotCorners::default(),
            classic_corners: HotCorners::default(),
            smooth_corners: HotCorners::default(),
            dock_edge: "bottom".to_string(),
            dock_reflection: true,
            dock_original_macos: None,
            fusion_wallpaper_tint: false,
            classic_wallpaper_tint: false,
            smooth_wallpaper_tint: false,
            smooth_joined: false,
            fusion_dock_size: DockSize::default(),
            classic_dock_size: DockSize::default(),
            smooth_dock_size: DockSize::default(),
            fusion_motion: DockMotion::default(),
            classic_motion: DockMotion::default(),
            smooth_motion: DockMotion::default(),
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
            island_compact_monitor: false,
            island_care_water_mins: 0,
            island_care_stand_mins: 0,
            taskbar_enabled: false,
            taskbar_effect: "transparent".to_string(),
            taskbar_auto_hide: false,
            taskbar_fully_hidden: false,
            taskbar_release_space: false,
            taskbar_preference: TaskbarPreference::default(),
            owned_taskbar_original_auto_hide: None,
            desktop_icons_double_click: false,
            desktop_icons_auto_hide: false,
            desktop_icons_idle_seconds: 15,
            owned_desktop_icons_original_hidden: None,
            owned_desktop_icons_system_hidden: None,
            desktop_icons_hide_source: IconHideSource::Manual,
            desktop_icons_manual_hidden: false,
            organizer_hide_icons_on_open: true,
            organizer_hide_icons_on_restore: true,
            static_wallpaper_path: String::new(),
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
    pub fn alternate_dock_profile(&self) -> bool {
        self.dock_original_macos
            .is_some_and(|original| original != (self.desktop_style == "macos"))
    }

    pub fn dock_style(&self) -> DockStyle {
        DockStyle::parse(&self.desktop_style).unwrap_or_default()
    }

    pub fn dock_profile(&self) -> DockProfile {
        if self.dock_style() == DockStyle::Smooth {
            DockProfile::Smooth
        } else {
            self.alternate_dock_profile().into()
        }
    }

    pub fn dock_recycle_bin(&self) -> bool {
        match self.dock_style() {
            DockStyle::Classic => self.classic_recycle_bin,
            DockStyle::Smooth => self.smooth_recycle_bin,
            DockStyle::Fusion => self.fusion_recycle_bin,
        }
    }

    pub fn set_dock_recycle_bin(&mut self, style: &str, enabled: bool) {
        if self.desktop_style == style {
            match style {
                "fusion" => self.fusion_recycle_bin = enabled,
                "macos" => self.classic_recycle_bin = enabled,
                "smooth" => self.smooth_recycle_bin = enabled,
                _ => {}
            }
        }
    }

    pub fn dock_wallpaper_tint(&self) -> bool {
        match self.dock_style() {
            DockStyle::Classic => self.classic_wallpaper_tint,
            DockStyle::Smooth => self.smooth_wallpaper_tint,
            DockStyle::Fusion => self.fusion_wallpaper_tint,
        }
    }

    pub fn set_dock_wallpaper_tint(&mut self, style: &str, enabled: bool) {
        if self.desktop_style == style {
            match style {
                "macos" => self.classic_wallpaper_tint = enabled,
                "fusion" => self.fusion_wallpaper_tint = enabled,
                "smooth" => self.smooth_wallpaper_tint = enabled,
                _ => {}
            }
        }
    }

    pub fn set_smooth_joined(&mut self, enabled: bool) {
        if self.dock_style() == DockStyle::Smooth {
            self.smooth_joined = enabled;
        }
    }

    pub fn dock_size(&self) -> DockSize {
        match self.dock_style() {
            DockStyle::Classic => self.classic_dock_size,
            DockStyle::Smooth => self.smooth_dock_size,
            DockStyle::Fusion => self.fusion_dock_size,
        }
    }

    pub fn dock_motion(&self) -> DockMotion {
        match self.dock_style() {
            DockStyle::Classic => self.classic_motion,
            DockStyle::Smooth => self.smooth_motion,
            DockStyle::Fusion => self.fusion_motion,
        }
    }

    pub fn hot_corners(&self) -> HotCorners {
        match self.dock_style() {
            DockStyle::Classic => self.classic_corners,
            DockStyle::Smooth => self.smooth_corners,
            DockStyle::Fusion => self.fusion_corners,
        }
    }

    pub fn update_hot_corners(&mut self) -> &mut HotCorners {
        match self.dock_style() {
            DockStyle::Classic => &mut self.classic_corners,
            DockStyle::Smooth => &mut self.smooth_corners,
            DockStyle::Fusion => &mut self.fusion_corners,
        }
    }

    pub fn update_dock_motion(&mut self) -> &mut DockMotion {
        match self.dock_style() {
            DockStyle::Classic => &mut self.classic_motion,
            DockStyle::Smooth => &mut self.smooth_motion,
            DockStyle::Fusion => &mut self.fusion_motion,
        }
    }

    pub fn set_desktop_style(&mut self, macos: bool) {
        self.set_dock_style(macos.into());
    }

    pub fn set_dock_style(&mut self, style: DockStyle) {
        self.set_desktop_layout(self.desktop_layout().with_style(style));
    }

    pub fn desktop_layout(&self) -> DesktopLayout {
        DesktopLayout {
            style: self.desktop_style.clone(),
            edge: self.dock_edge.clone(),
            menubar: self.menubar_enabled,
            island: self.island_enabled,
        }
    }

    pub fn set_desktop_layout(&mut self, layout: DesktopLayout) {
        self.dock_original_macos.get_or_insert(self.desktop_style == "macos");
        self.desktop_style = layout.style;
        self.dock_edge = layout.edge;
        self.menubar_enabled = layout.menubar;
        self.island_enabled = layout.island;
    }

    pub fn sanitized(mut self) -> Self {
        if !(1..=MAX_DOCK_PINS).contains(&self.dock_pin_limit) {
            self.dock_pin_limit = DEFAULT_DOCK_PIN_LIMIT;
        }
        self.fusion_corners.normalize();
        self.classic_corners.normalize();
        self.smooth_corners.normalize();
        self.menubar_layout.normalize();
        if let Some(layout) = &mut self.menubar_before_edit {
            layout.normalize();
        }
        self.quick_center_layout.normalize();
        if let Some(layout) = &mut self.quick_center_before_edit {
            layout.normalize();
        }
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
        self.update_channel_mode = normalize_update_channel_mode(&self.update_channel_mode).to_string();
        self.update_mirror_limit = self.update_mirror_limit.clamp(1, MAX_UPDATE_MIRRORS as u8);
        self.update_proxy_url = self.update_proxy_url.trim().to_string();
        if self.update_proxy_url.len() > 256
            || self
                .update_proxy_url
                .chars()
                .any(|ch| ch.is_control() || ch.is_whitespace())
        {
            self.update_proxy_url.clear();
        }
        self.update_preferred_ip =
            normalize_update_preferred_ip(&self.update_preferred_ip).unwrap_or_default();
        let mut seen_mirrors = std::collections::HashSet::new();
        let mut clean_mirrors = Vec::with_capacity(self.update_mirrors.len().min(MAX_UPDATE_MIRRORS));
        for entry in self.update_mirrors.drain(..) {
            let Ok(url) = normalize_update_mirror_url(&entry.url) else {
                continue;
            };
            if seen_mirrors.insert(url.clone()) {
                let builtin = entry.builtin || DEFAULT_UPDATE_MIRRORS.contains(&url.as_str());
                clean_mirrors.push(UpdateMirrorEntry {
                    url,
                    enabled: entry.enabled,
                    builtin,
                });
                if clean_mirrors.len() >= MAX_UPDATE_MIRRORS {
                    break;
                }
            }
        }
        self.update_mirrors = clean_mirrors;
        let normalized_style = DockStyle::parse(&self.desktop_style.trim().to_ascii_lowercase())
            .unwrap_or_default().name();
        self.desktop_style = normalized_style.to_string();
        self.fusion_dock_size = self.fusion_dock_size.constrained(false);
        self.classic_dock_size = self.classic_dock_size.constrained(true);
        self.smooth_dock_size = self.smooth_dock_size.constrained(false);
        self.dock_original_macos.get_or_insert(normalized_style == "macos");
        let normalized_edge = match self.dock_edge.trim().to_ascii_lowercase().as_str() {
            "top" => "top",
            "left" => "left",
            "right" => "right",
            _ => "bottom",
        };
        self.dock_edge = normalized_edge.to_string();
        self.layout_before_presets = self.layout_before_presets.filter(|layout| {
            DockStyle::parse(&layout.style).is_some()
                && matches!(layout.edge.as_str(), "bottom" | "top" | "left" | "right")
        });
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
        self.taskbar_fully_hidden &= self.taskbar_enabled;
        self.taskbar_auto_hide &= self.taskbar_enabled && !self.taskbar_fully_hidden;
        self.taskbar_release_space &= self.taskbar_fully_hidden;
        if self.taskbar_enabled {
            self.taskbar_preference.mode = if self.taskbar_fully_hidden {
                self.taskbar_preference.expand = Some(self.taskbar_release_space);
                TaskbarVisibility::Hidden
            } else if self.taskbar_auto_hide {
                TaskbarVisibility::Auto
            } else {
                TaskbarVisibility::System
            };
        }
        self.desktop_icons_idle_seconds = self.desktop_icons_idle_seconds.clamp(3, 60);
        if self.owned_desktop_icons_original_hidden != Some(false) {
            self.desktop_icons_hide_source = IconHideSource::Manual;
            self.owned_desktop_icons_system_hidden = None;
        }
        self.static_wallpaper_path = self.static_wallpaper_path.trim().to_string();
        if self.static_wallpaper_path.len() > 4096 {
            self.static_wallpaper_path.clear();
        }
        self.live_wallpaper_path = self.live_wallpaper_path.trim().to_string();
        if self.live_wallpaper_path.len() > 1024 {
            self.live_wallpaper_path.clear();
        }
        self.live_wallpaper_display_mode = crate::display::normalize_mode(&self.live_wallpaper_display_mode, "span");
        self.shell_display_mode = crate::display::normalize_mode(&self.shell_display_mode, "cursor");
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
    if payload.len() > MAX_SHELL_STATE_BYTES {
        return Err("设置超过可读取的大小，已保留上一次配置".to_string());
    }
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

pub fn migrate_display_modes() -> ShellState {
    let saved = load_from_env();
    if !saved.shell_display_mode.starts_with("monitor:") && !saved.live_wallpaper_display_mode.starts_with("monitor:") {
        return saved;
    }
    let targets = crate::display::connected();
    let shell = crate::display::upgrade_mode(&saved.shell_display_mode, &targets);
    let wallpaper = crate::display::upgrade_mode(&saved.live_wallpaper_display_mode, &targets);
    if shell == saved.shell_display_mode && wallpaper == saved.live_wallpaper_display_mode {
        return saved;
    }
    update_in_env(|current| {
        if current.shell_display_mode == saved.shell_display_mode {
            current.shell_display_mode = shell;
        }
        if current.live_wallpaper_display_mode == saved.live_wallpaper_display_mode {
            current.live_wallpaper_display_mode = wallpaper;
        }
    }).unwrap_or(saved)
}

pub fn update_in_env(mutate: impl FnOnce(&mut ShellState)) -> Result<ShellState, String> {
    let root = local_app_data_from_env().ok_or("LOCALAPPDATA 未设置")?;
    update_in(&root, mutate)
}

pub fn save_dock_size(style: DockStyle, size: DockSize) -> Result<(), String> {
    if size != size.constrained(style == DockStyle::Classic) {
        return Err("Dock 尺寸超出可调范围".into());
    }
    let root = local_app_data_from_env().ok_or("LOCALAPPDATA 未设置")?;
    let _guard = STATE_IO_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut current = load_in(&root);
    if current.dock_style() != style {
        return Err("桌面风格已切换，请重新调整尺寸".into());
    }
    if current.dock_size() == size {
        return Ok(());
    }
    match style {
        DockStyle::Classic => current.classic_dock_size = size,
        DockStyle::Smooth => current.smooth_dock_size = size,
        DockStyle::Fusion => current.fusion_dock_size = size,
    }
    save_in_locked(&root, &current)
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

    #[test]
    fn smooth_joined_defaults_off_without_discarding_legacy_fields() {
        let legacy = serde_json::json!({
            "desktopStyle":"smooth", "dockEdge":"right", "dockRecentApps":false,
            "smoothDockSize":{"scale":90,"length":30,"thickness":80},
            "smoothWallpaperTint":true, "fusionRecycleBin":true, "classicRecycleBin":false
        });
        let state = serde_json::from_value::<ShellState>(legacy.clone()).unwrap().sanitized();
        assert!(!state.smooth_joined);
        let saved = serde_json::to_value(state).unwrap();
        for (field, expected) in legacy.as_object().unwrap() {
            assert_eq!(&saved[field], expected, "{field}");
        }
        assert_eq!(saved["smoothJoined"], false);
    }

    #[test]
    fn smooth_joined_bad_optional_values_preserve_sibling_settings() {
        for invalid in [serde_json::json!(null), serde_json::json!("true"), serde_json::json!(1),
            serde_json::json!([]), serde_json::json!({})]
        {
            let state = serde_json::from_value::<ShellState>(serde_json::json!({
                "desktopStyle":"smooth", "dockEdge":"top", "smoothJoined":invalid
            })).unwrap().sanitized();
            assert!(!state.smooth_joined);
            assert_eq!(state.dock_edge, "top");
            assert_eq!(state.dock_style(), DockStyle::Smooth);
        }
    }

    #[test]
    fn smooth_joined_round_trip_only_changes_its_own_field() {
        let mut state = ShellState::default().sanitized();
        state.set_dock_style(DockStyle::Smooth);
        let mut expected = serde_json::to_value(&state).unwrap();
        for enabled in [true, false] {
            state.set_smooth_joined(enabled);
            state = serde_json::from_slice::<ShellState>(&serde_json::to_vec(&state).unwrap()).unwrap().sanitized();
            expected["smoothJoined"] = enabled.into();
            assert_eq!(serde_json::to_value(&state).unwrap(), expected);
        }
    }

    #[test]
    fn smooth_joined_survives_style_changes_and_ignores_inactive_edits() {
        let mut state = ShellState::default();
        state.set_dock_style(DockStyle::Smooth);
        state.set_smooth_joined(true);
        for style in [DockStyle::Fusion, DockStyle::Classic] {
            state.set_dock_style(style);
            let before = state.clone();
            state.set_smooth_joined(false);
            assert_eq!(state, before);
            state = serde_json::from_slice::<ShellState>(&serde_json::to_vec(&state).unwrap()).unwrap().sanitized();
            assert!(state.smooth_joined);
        }
        state.set_dock_style(DockStyle::Smooth);
        assert!(state.smooth_joined);
        state.set_smooth_joined(false);
        assert!(!state.smooth_joined);
    }

    #[test]
    fn smooth_keeps_the_island_preference_when_switching_and_reopening() {
        for enabled in [true, false] {
            let mut state = ShellState { island_enabled: enabled, ..Default::default() };
            state.set_dock_style(DockStyle::Smooth);
            let mut reopened = serde_json::from_slice::<ShellState>(&serde_json::to_vec(&state).unwrap()).unwrap().sanitized();
            reopened.set_dock_style(DockStyle::Smooth);
            assert_eq!(reopened.island_enabled, enabled);
            assert!(!reopened.menubar_enabled);
        }
    }

    #[test]
    fn every_dock_accepts_half_scale_but_not_smaller_previews() {
        for style in [DockStyle::Fusion, DockStyle::Classic, DockStyle::Smooth] {
            let smallest = DockSize { scale: 50, ..DockSize::default() };
            let below = DockSize { scale: 49, ..smallest };
            assert_eq!(below.constrained(style == DockStyle::Classic), smallest);
            assert_eq!(DockSize::from_preview(below.preview_code(style), style), None);
            assert_eq!(DockSize::from_preview(smallest.preview_code(style), style), Some(smallest));
        }
    }

    #[test]
    fn smooth_is_independent_from_both_existing_profiles_and_preview_messages() {
        let mut state: ShellState = serde_json::from_str(r#"{"desktopStyle":"macos"}"#).unwrap();
        state.set_dock_style(DockStyle::Smooth);
        assert!(!state.menubar_enabled && !state.island_enabled);
        state.smooth_dock_size.scale = 90;
        state.set_dock_wallpaper_tint("smooth", true);
        state.set_dock_recycle_bin("smooth", true);
        state.update_dock_motion().reduced = true;
        let mut saved = serde_json::from_str::<ShellState>(&serde_json::to_string(&state).unwrap()).unwrap().sanitized();
        assert_eq!(saved.dock_profile(), DockProfile::Smooth);
        assert!(saved.dock_wallpaper_tint() && saved.dock_recycle_bin() && saved.dock_motion().reduced);
        assert_eq!(saved.dock_size().scale, 90);
        let preview = saved.dock_size().preview_code(saved.dock_style());
        assert_eq!(DockSize::from_preview(preview, DockStyle::Smooth), Some(saved.dock_size()));
        for (style, profile) in [(DockStyle::Classic, DockProfile::Original), (DockStyle::Fusion, DockProfile::Alternate)] {
            saved.set_dock_style(style);
            assert_eq!(saved.dock_profile(), profile);
            assert!(!saved.dock_wallpaper_tint());
            assert_eq!(saved.dock_size(), DockSize::default());
            assert_eq!(DockSize::from_preview(preview, style), None);
        }
    }

    #[test]
    fn dock_size_preserves_old_profiles_and_validates_style_and_ranges() {
        let mut state: ShellState = serde_json::from_value(serde_json::json!({
            "classicDockSize":{"scale":220,"length":120,"thickness":12},
            "fusionDockSize":{"scale":"large"}, "dockEdge":"top"
        })).unwrap();
        state = state.sanitized();
        assert_eq!(state.dock_edge, "top");
        assert_eq!(state.dock_size(), DockSize::default());
        state.set_desktop_style(true);
        let size = state.dock_size();
        assert_eq!(size, DockSize { scale: 140, length: 100, thickness: 91 });
        assert_eq!(DockSize::from_preview(size.preview_code(true), true), Some(size));
        assert_eq!(DockSize::from_preview(size.preview_code(true), false), None);
        assert_eq!(DockSize::from_preview(usize::MAX, true), None);
        assert_eq!(DockSize::from_preview(0, false), None);
        let legacy: ShellState = serde_json::from_str("{\"desktopStyle\":\"macos\"}").unwrap();
        assert_eq!(legacy.dock_size(), DockSize::default());
    }

    #[test]
    fn dock_size_round_trips_independently_across_styles() {
        let root = temp_root("style-size");
        let original = serde_json::json!({
            "fusionDockSize":{"scale":50,"length":88,"thickness":80},
            "classicDockSize":{"scale":85,"length":0,"thickness":125},
            "dockEdge":"right", "dockReflection":false
        });
        let mut state: ShellState = serde_json::from_value(original.clone()).unwrap();
        state.set_desktop_style(true);
        save_in(&root, &state).unwrap();
        let reopened = update_in(&root, |shell| shell.set_desktop_style(false)).unwrap();
        let saved = serde_json::to_value(load_in(&root)).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(reopened.dock_edge, "right");
        assert!(!reopened.dock_reflection);
        assert_eq!(saved["fusionDockSize"], original["fusionDockSize"]);
        assert_eq!(saved["classicDockSize"], original["classicDockSize"]);
    }

    #[test]
    fn dock_pin_limit_is_shared_and_bad_values_preserve_other_settings() {
        for raw in ["{}", r#"{"dockPinLimit":0}"#, r#"{"dockPinLimit":33}"#, r#"{"dockPinLimit":"bad"}"#] {
            let mut value: serde_json::Value = serde_json::from_str(raw).unwrap();
            value["dockRecentApps"] = false.into();
            let state = serde_json::from_value::<ShellState>(value).unwrap().sanitized();
            assert_eq!(state.dock_pin_limit, DEFAULT_DOCK_PIN_LIMIT);
            assert!(!state.dock_recent_apps);
        }
        for limit in [1, 5, MAX_DOCK_PINS] {
            let mut state = ShellState { dock_pin_limit: limit, ..ShellState::default() };
            state.set_desktop_style(true);
            let saved = serde_json::to_value(state.sanitized()).unwrap();
            assert_eq!(saved["dockPinLimit"], limit);
            assert_eq!(serde_json::from_value::<ShellState>(saved).unwrap().dock_pin_limit, limit);
        }
    }

    #[test]
    fn recycle_bin_keeps_legacy_layout_and_saves_each_style_independently() {
        let root = temp_root("style-recycle");
        let mut state: ShellState = serde_json::from_str(r#"{"desktopStyle":"fusion"}"#).unwrap();
        assert!(!state.dock_recycle_bin());
        state.set_dock_recycle_bin("fusion", true);
        state.set_desktop_style(true);
        assert!(state.dock_recycle_bin());
        state.set_dock_recycle_bin("fusion", false);
        state.set_dock_recycle_bin("macos", false);
        save_in(&root, &state).unwrap();
        let mut reopened = load_in(&root);
        fs::remove_dir_all(&root).unwrap();
        assert!(!reopened.dock_recycle_bin());
        reopened.set_desktop_style(false);
        assert!(reopened.dock_recycle_bin());
    }

    #[test]
    fn wallpaper_tint_is_opt_in_and_round_trips_per_style() {
        let root = temp_root("style-tint");
        let mut state: ShellState = serde_json::from_value(serde_json::json!({
            "desktopStyle":"macos", "dockReflection":false,
            "fusionWallpaperTint":true, "classicWallpaperTint":"bad"
        })).unwrap();
        state.set_desktop_style(false);
        save_in(&root, &state).unwrap();
        let reopened = load_in(&root);
        let _ = fs::remove_dir_all(&root);
        let saved = serde_json::to_value(&reopened).unwrap();
        assert_eq!(saved["fusionWallpaperTint"], true);
        assert_eq!(saved["classicWallpaperTint"], false);
        assert!(!reopened.dock_reflection);
        assert!(!ShellState::default().dock_wallpaper_tint());
        assert!(reopened.dock_wallpaper_tint());
        state.set_desktop_style(true);
        assert!(!state.dock_wallpaper_tint());
        state.set_dock_wallpaper_tint("fusion", false);
        assert!(state.fusion_wallpaper_tint);
        state.set_dock_wallpaper_tint("macos", true);
        state.set_desktop_style(false);
        state.set_dock_wallpaper_tint("fusion", false);
        assert!(!state.dock_wallpaper_tint());
        assert!(state.classic_wallpaper_tint);
    }

    #[test]
    fn dock_motion_keeps_both_profiles_across_style_changes() {
        let root = temp_root("style-motion");
        let mut state: ShellState = serde_json::from_value(serde_json::json!({
            "desktopStyle":"macos", "dockReflection":false,
            "fusionMotion":{"launch":false,"attention":true,"edge":true,"reduced":false},
            "classicMotion":{"launch":true,"attention":false,"edge":false,"reduced":true}
        })).unwrap();
        state = state.sanitized();
        assert!(!state.alternate_dock_profile());
        state.set_desktop_style(false);
        save_in(&root, &state).unwrap();
        let mut reopened = load_in(&root);
        let _ = fs::remove_dir_all(&root);
        assert!(reopened.alternate_dock_profile());
        assert!(!reopened.dock_motion().launch && reopened.dock_motion().attention);
        reopened.update_dock_motion().attention = false;
        reopened.set_desktop_style(true);
        assert!(!reopened.alternate_dock_profile());
        assert!(!reopened.dock_motion().edge && reopened.dock_motion().reduced);
        assert!(reopened.dock_motion().launch);
        reopened.update_dock_motion().attention = true;
        assert!(!reopened.fusion_motion.attention);
        assert!(!reopened.dock_reflection);
    }

    #[test]
    fn quick_center_invalid_fields_do_not_reset_other_settings() {
        let state: ShellState = serde_json::from_value(serde_json::json!({
            "menubarLayout": null, "quickCenterBeforeEdit": 12, "dockRecentApps": false,
            "quickCenterLayout": {"tiles":["wifi","unknown","wifi","tray"],"shortcuts":["top","icons"]}
        })).unwrap();
        let clean = state.sanitized();
        assert!(!clean.dock_recent_apps);
        assert_eq!(clean.menubar_layout, Default::default());
        assert!(clean.quick_center_before_edit.is_none());
        assert_eq!(serde_json::to_value(clean.quick_center_layout).unwrap(),
            serde_json::json!({"tiles":["wifi"],"shortcuts":["top"]}));
    }

    #[test]
    fn quick_center_sections_survive_style_switch_and_restart() {
        let root = temp_root("quick-sections");
        let layout = serde_json::json!({"tiles":["taskbar","wifi"],"shortcuts":[]});
        let state = serde_json::from_value(serde_json::json!({"quickCenterLayout":layout})).unwrap();
        save_in(&root, &state).unwrap();
        update_in(&root, |state| state.set_desktop_style(true)).unwrap();
        update_in(&root, |state| state.set_desktop_style(false)).unwrap();
        let reopened = serde_json::to_value(load_in(&root)).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(reopened["quickCenterLayout"], layout);
    }

    #[test]
    fn menubar_sections_survive_style_switch_and_restart() {
        let root = temp_root("bar-zones");
        let layout = serde_json::json!({"left":["volume"],"center":["clock"],"right":[]});
        let state = serde_json::from_value(serde_json::json!({"menubarLayout":layout})).unwrap();
        save_in(&root, &state).unwrap();
        update_in(&root, |state| state.set_desktop_style(true)).unwrap();
        update_in(&root, |state| state.set_desktop_style(false)).unwrap();
        let reopened = serde_json::to_value(load_in(&root)).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(reopened["menubarLayout"], layout);
    }

    #[test]
    fn hot_corners_default_off_and_roundtrip_independently_across_styles() {
        let mut state: ShellState = serde_json::from_str(r#"{"dockRecentApps":false}"#).unwrap();
        assert_eq!(state.hot_corners(), HotCorners::default());
        state.update_hot_corners().actions[2] = CornerAction::WindowOverview;
        state.update_hot_corners().dwell_ms = 900;
        state.set_desktop_style(true);
        assert_eq!(state.hot_corners(), HotCorners::default());
        state.update_hot_corners().actions[0] = CornerAction::Spotlight;
        let mut data = serde_json::to_value(&state).unwrap();
        assert_eq!(data["fusionCorners"]["actions"][2], "windowOverview");
        let mut reopened: ShellState = serde_json::from_value(data.clone()).unwrap();
        assert_eq!(reopened.hot_corners().actions[0], CornerAction::Spotlight);
        reopened.set_desktop_style(false);
        assert_eq!(reopened.hot_corners().actions[2], CornerAction::WindowOverview);
        assert_eq!(reopened.hot_corners().dwell_ms, 900);
        data["classicCorners"]["actions"][0] = serde_json::json!("bad");
        data["fusionCorners"]["dwellMs"] = serde_json::json!(0);
        let recovered = serde_json::from_value::<ShellState>(data).unwrap().sanitized();
        assert_eq!(recovered.classic_corners, HotCorners::default());
        assert_eq!(recovered.fusion_corners.dwell_ms, 550);
        assert_eq!(recovered.fusion_corners.actions[2], CornerAction::WindowOverview);
        assert!(!recovered.dock_recent_apps);
    }

    #[test]
    fn dock_recent_apps_switch_survives_style_changes() {
        let mut shell: ShellState = serde_json::from_str(r#"{"dockRecentApps":false}"#).unwrap();
        for classic in [true, false] {
            shell.set_desktop_style(classic);
            assert_eq!(serde_json::to_value(&shell).unwrap()["dockRecentApps"], false);
        }
        let previous: ShellState = serde_json::from_str("{}").unwrap();
        assert_eq!(serde_json::to_value(previous).unwrap()["dockRecentApps"], true);
    }

    #[test]
    fn dock_modes_roundtrip_without_changing_taskbar_or_desktop_style() {
        for data in [serde_json::json!({}), serde_json::json!({"dockMode":"unknown"})] {
            let state = serde_json::from_value::<ShellState>(data).unwrap();
            assert_eq!(state.dock_mode, DockMode::Desktop);
        }
        for mode in ["smart", "auto", "desktop"] {
            let data = serde_json::json!({"dockMode": mode, "desktopStyle": "macos", "taskbarEnabled": true, "taskbarFullyHidden": true});
            let state = serde_json::from_value::<ShellState>(data).unwrap().sanitized();
            assert_eq!(serde_json::to_value(&state).unwrap()["dockMode"], mode);
            assert!(state.taskbar_fully_hidden && !state.taskbar_auto_hide);
            assert_eq!(state.desktop_style, "macos");
        }
    }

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
    fn style_switch_preserves_individual_surface_settings() {
        let mut state = ShellState {
            menubar_topmost: false,
            menubar_auto_hide: true,
            dock_reflection: true,
            dock_edge: "right".into(),
            island_auto_hide: true,
            ..ShellState::default()
        };
        for macos in [true, false, true] {
            state.set_desktop_style(macos);
            assert_eq!(state.desktop_style, if macos { "macos" } else { "fusion" });
            assert_eq!((state.menubar_enabled, state.island_enabled), (macos, !macos));
            assert!(!state.menubar_topmost);
            assert!(state.menubar_auto_hide && state.island_auto_hide);
            assert!(state.dock_reflection);
            assert_eq!(state.dock_edge, "right");
        }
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
    fn taskbar_hiding_modes_migrate_legacy_double_selection() {
        let root = temp_root("taskbar");
        let path = path_in(&root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"taskbarEnabled":true,"taskbarAutoHide":true,"taskbarFullyHidden":true,"ownedTaskbarOriginalAutoHide":false}"#).unwrap();
        let full = load_in(&root);
        assert!(full.taskbar_fully_hidden && !full.taskbar_auto_hide);
        assert!(!full.taskbar_release_space);
        assert_eq!(full.owned_taskbar_original_auto_hide, Some(false));
        let expanded = update_in(&root, |state| state.taskbar_release_space = true).unwrap();
        assert!(expanded.taskbar_release_space && !expanded.taskbar_auto_hide);
        assert_eq!(load_in(&root), expanded);
        assert!(!ShellState { taskbar_enabled: false, ..expanded }.sanitized().taskbar_release_space);
        let auto = update_in(&root, |state| {
            state.taskbar_auto_hide = true;
            state.taskbar_fully_hidden = false;
        }).unwrap();
        assert!(auto.taskbar_auto_hide && !auto.taskbar_fully_hidden && !auto.taskbar_release_space);
        let off = update_in(&root, |state| state.taskbar_enabled = false).unwrap();
        assert!(!off.taskbar_fully_hidden && !off.taskbar_auto_hide);
        assert_eq!(load_in(&root), off);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn taskbar_preferences_survive_disabling_and_reopening_without_taking_ownership() {
        let root = temp_root("taskbar-reopen");
        let path = path_in(&root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for (mode, hidden, expand) in [
            ("hidden", true, Some(false)),
            ("hidden", true, Some(true)),
            ("auto", false, None),
            ("system", false, None),
        ] {
            let mut legacy = serde_json::json!({
                "taskbarEnabled": true, "taskbarAutoHide": mode == "auto",
                "taskbarFullyHidden": hidden, "taskbarEffect": "blur"
            });
            if expand == Some(true) {
                legacy["taskbarReleaseSpace"] = true.into();
            }
            fs::write(&path, legacy.to_string()).unwrap();
            update_in(&root, |state| state.taskbar_enabled = false).unwrap();
            let reopened = load_in(&root);
            assert!(!reopened.taskbar_enabled && !reopened.taskbar_auto_hide);
            assert!(!reopened.taskbar_fully_hidden && !reopened.taskbar_release_space);
            assert_eq!(reopened.owned_taskbar_original_auto_hide, None);
            assert_eq!(reopened.taskbar_effect, "blur");
            assert_eq!(serde_json::to_value(reopened.taskbar_preference.mode).unwrap(), mode);
            assert_eq!(reopened.taskbar_preference.expand, expand);
            let switched = update_in(&root, |state| {
                state.taskbar_enabled = true;
                state.taskbar_auto_hide = true;
            }).unwrap();
            assert_eq!(switched.taskbar_preference.mode, TaskbarVisibility::Auto);
            assert_eq!(switched.taskbar_preference.expand, expand);
        }
        let _ = fs::remove_dir_all(root);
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

    #[test]
    fn update_mirror_and_channel_sanitization_validates_and_deduplicates() {
        assert_eq!(
            normalize_update_mirror_url("ghfast.top").unwrap(),
            "https://ghfast.top/"
        );
        assert_eq!(
            normalize_update_mirror_url("https://GH-PROXY.COM:443/prefix///").unwrap(),
            "https://gh-proxy.com/prefix/"
        );
        assert!(normalize_update_mirror_url("http://ghfast.top/").is_err());
        assert!(normalize_update_mirror_url("https://127.0.0.1/").is_err());
        assert!(normalize_update_mirror_url("https://localhost/").is_err());
        assert!(normalize_update_mirror_url("https://ghfast.top/?a=1").is_err());

        assert_eq!(
            normalize_update_preferred_ip("1.1.1.1").unwrap(),
            "1.1.1.1"
        );
        assert!(normalize_update_preferred_ip("127.0.0.1").is_err());
        assert!(normalize_update_preferred_ip("192.168.1.10").is_err());

        let mut state = ShellState::default();
        state.update_channel_mode = "MIRROR".into();
        state.update_mirror_limit = 99;
        state.update_preferred_ip = "10.0.0.1".into();
        state.update_mirrors = vec![
            UpdateMirrorEntry {
                url: "ghfast.top".into(),
                enabled: true,
                builtin: false,
            },
            UpdateMirrorEntry {
                url: "https://ghfast.top/".into(),
                enabled: false,
                builtin: true,
            },
            UpdateMirrorEntry {
                url: "http://insecure.example/".into(),
                enabled: true,
                builtin: false,
            },
            UpdateMirrorEntry {
                url: "https://custom.mirror.example/gh".into(),
                enabled: true,
                builtin: false,
            },
        ];
        let clean = state.sanitized();
        assert_eq!(clean.update_channel_mode, "mirror");
        assert_eq!(clean.update_mirror_limit, MAX_UPDATE_MIRRORS as u8);
        assert_eq!(clean.update_preferred_ip, "");
        assert_eq!(clean.update_mirrors.len(), 2);
        assert_eq!(clean.update_mirrors[0].url, "https://ghfast.top/");
        assert!(clean.update_mirrors[0].builtin);
        assert_eq!(clean.update_mirrors[1].url, "https://custom.mirror.example/gh/");
        assert!(!clean.update_mirrors[1].builtin);
    }

    #[test]
    fn legacy_reset_does_not_disable_explicit_organizer_open() {
        let legacy = r#"{"organizerHideIconsOnRestore":false,"desktopIconsManualHidden":false}"#;
        let mut state: ShellState = serde_json::from_str(legacy).unwrap();
        assert!(state.organizer_hide_icons_on_open);
        assert!(!state.organizer_hide_icons_on_restore);
        state.organizer_hide_icons_on_open = false;
        let saved: ShellState = serde_json::from_value(serde_json::to_value(state).unwrap()).unwrap();
        assert!(!saved.organizer_hide_icons_on_open);
        assert!(!saved.organizer_hide_icons_on_restore);
    }

    #[test]
    fn release_channel_defaults_to_stable_and_preserves_saved_choices() {
        assert!(!ShellState::default().update_include_prerelease);
        for enabled in [true, false] {
            let config = serde_json::json!({ "updateIncludePrerelease": enabled });
            let state: ShellState = serde_json::from_value(config).unwrap();
            assert_eq!(state.update_include_prerelease, enabled);
            let saved = serde_json::to_value(state.sanitized()).unwrap();
            assert_eq!(saved["updateIncludePrerelease"], enabled);
        }
    }

    #[test]
    fn legacy_shell_state_gets_update_channel_defaults() {
        let root = temp_root("legacy-update-channel");
        let path = path_in(&root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"dockEdge":"left"}"#).unwrap();

        let state = load_in(&root);
        assert_eq!(state.dock_edge, "left");
        assert_eq!(state.update_channel_mode, "auto");
        assert!(state.update_mirrors_enabled);
        assert_eq!(state.update_mirror_limit, DEFAULT_UPDATE_MIRROR_LIMIT);
        assert_eq!(state.update_mirrors, default_update_mirrors());
        assert!(state.update_remember_last_channel);
        assert!(!state.update_include_prerelease);

        let _ = fs::remove_dir_all(&root);
    }
}
