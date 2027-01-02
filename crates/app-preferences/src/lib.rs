//! Shared, versioned preferences. Reading never writes files or startup entries.
//! Hosts opt into consumption through `Consumer`; persistence alone is not application.
pub mod bar_layout;
pub mod quick_layout;
pub mod display;
pub mod migration;
#[cfg(windows)]
pub mod registry;
pub mod runtime;
pub mod runtime_log;
pub mod shell_state;
pub mod smooth_layout;
pub mod startup;
pub mod trial;
mod store;
mod transaction;
pub mod ui_kit;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};
pub use shell_state::ShellState;
pub use migration::{
    data_root_pointer_path, default_data_root, migrate_data_directory, resolve_data_root,
    resolve_wallpaper_root, DataRootRecord, MigrationReceipt, DATA_ROOT_FILE, DATA_ROOT_SCHEMA,
};
pub use runtime::{
    effective_dpi_scale, load_for_consumer, load_from_env, local_app_data_from_env,
    resolve_data_root_from_env, resolve_wallpaper_root_from_env, scale_dip, tr, UiThemePalette,
    PREFERENCES_CHANGED_MESSAGE,
};
pub use store::{write_atomic, PreparedSave, Store, FILE_NAME, MAX_BYTES};
pub use transaction::{SaveReceipt, Session};

pub const VERSION: u32 = 2;
pub const INTERFACE_SCALES: &[u16] = &[75, 100, 125, 150, 200];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "zh-CN")]
    SimplifiedChinese,
    #[serde(rename = "zh-TW")]
    TraditionalChinese,
    #[serde(rename = "en")]
    English,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    pub language: Language,
    pub ui_theme: Theme,
    pub interface_scale: u16,
    pub autostart: bool,
    pub balanced_mode: bool,
    pub game_mode: bool,
    pub auto_game_mode: bool,
    pub game_programs: Vec<String>,
    pub data_directory: String,
    pub wallpaper_directory: String,
    pub update_reminders: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: Language::SimplifiedChinese,
            ui_theme: Theme::System,
            interface_scale: 100,
            autostart: false,
            balanced_mode: true,
            game_mode: false,
            auto_game_mode: false,
            game_programs: vec![],
            data_directory: String::new(),
            wallpaper_directory: String::new(),
            update_reminders: true,
        }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<(), String> {
        if !INTERFACE_SCALES.contains(&self.interface_scale) {
            return Err("interfaceScale: expected 75/100/125/150/200".into());
        }
        for (name, directory) in [
            ("dataDirectory", &self.data_directory),
            ("wallpaperDirectory", &self.wallpaper_directory),
        ] {
            if !directory.is_empty() {
                validate_local_path(Path::new(directory)).map_err(|e| format!("{name}: {e}"))?;
            }
        }
        if self.game_programs.len() > 16 {
            return Err("gamePrograms: maximum 16 executable paths".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for game in &self.game_programs {
            validate_local_path(Path::new(game))?;
            if !game.to_ascii_lowercase().ends_with(".exe")
                || !seen.insert(game.replace('/', "\\").to_lowercase())
            {
                return Err("gamePrograms: unique absolute .exe paths required".into());
            }
        }
        Ok(())
    }
    /// The caller supplies observed foreground/process information. This crate
    /// never enumerates applications, changes power plans, or installs hooks.
    pub fn runtime_policy(&self, running_executables: &[&str]) -> RuntimePolicy {
        let detected = self.auto_game_mode
            && self.game_programs.iter().any(|game| {
                running_executables.iter().any(|p| {
                    game.replace('/', "\\").to_lowercase() == p.replace('/', "\\").to_lowercase()
                })
            });
        let game_mode = self.game_mode || detected;
        RuntimePolicy {
            balanced: self.balanced_mode,
            game_mode,
            pause_background_effects: game_mode,
            recommended_sample_ms: if game_mode {
                2000
            } else if self.balanced_mode {
                1000
            } else {
                500
            },
        }
    }
    /// Resolves intent without creating directories or moving existing data.
    pub fn directories(&self, current_data: &Path, current_wallpaper: &Path) -> Directories {
        Directories {
            requested_data: if self.data_directory.is_empty() {
                current_data.to_owned()
            } else {
                self.data_directory.clone().into()
            },
            requested_wallpaper: if self.wallpaper_directory.is_empty() {
                current_wallpaper.to_owned()
            } else {
                self.wallpaper_directory.clone().into()
            },
            data_migration_required: !self.data_directory.is_empty()
                && Path::new(&self.data_directory) != current_data,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePolicy {
    pub balanced: bool,
    pub game_mode: bool,
    pub pause_background_effects: bool,
    pub recommended_sample_ms: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Directories {
    pub requested_data: std::path::PathBuf,
    pub requested_wallpaper: std::path::PathBuf,
    pub data_migration_required: bool,
}
/// Consumers return only the fields they actually applied. The settings panel
/// consumes language/theme/scale; other modules must register their own consumer.
pub trait Consumer {
    fn apply(&mut self, preferences: &Preferences) -> Result<Vec<&'static str>, String>;
}

pub fn validate_local_path(path: &Path) -> Result<(), String> {
    let s = path.to_str().ok_or("path must be Unicode")?;
    if !path.is_absolute()
        || s.encode_utf16().count() > 2048
        || s.chars()
            .any(|c| c < ' ' || ['"', '<', '>', '|', '?', '*'].contains(&c))
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err("absolute local path without parent components required".into());
    }
    #[cfg(windows)]
    {
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
        {
            return Err("local drive path required".into());
        }
        if s[2..].contains(':') {
            return Err("alternate data streams are not paths".into());
        }
        for part in path.components() {
            if let Component::Normal(v) = part {
                let v = v.to_string_lossy();
                let stem = v.split('.').next().unwrap_or("").to_ascii_uppercase();
                if v.ends_with([' ', '.'])
                    || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
                    || (stem.len() == 4
                        && (stem.starts_with("COM") || stem.starts_with("LPT"))
                        && matches!(stem.as_bytes()[3], b'1'..=b'9'))
                {
                    return Err("reserved Windows path component".into());
                }
            }
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    preferences: Preferences,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Legacy {
    version: u32,
    language: Language,
    autostart: bool,
    balanced_mode: bool,
}
pub fn decode(bytes: &[u8]) -> Result<(Preferences, bool), String> {
    if bytes.len() > MAX_BYTES {
        return Err("preferences exceed 64 KiB".into());
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| format!("invalid preferences: {e}"))?;
    match value.get("version").and_then(|v| v.as_u64()) {
        Some(1) => {
            let old: Legacy = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            if old.version != 1 {
                return Err("invalid legacy version".into());
            }
            let p = Preferences {
                language: old.language,
                autostart: old.autostart,
                balanced_mode: old.balanced_mode,
                ..Preferences::default()
            };
            p.validate()?;
            Ok((p, true))
        }
        Some(2) => {
            let doc: Document = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            doc.preferences.validate()?;
            Ok((doc.preferences, false))
        }
        _ => Err("unsupported preferences version; original bytes preserved".into()),
    }
}
pub fn encode(preferences: &Preferences) -> Result<Vec<u8>, String> {
    preferences.validate()?;
    let mut bytes = serde_json::to_vec_pretty(&Document {
        version: VERSION,
        preferences: preferences.clone(),
    })
    .map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if bytes.len() > MAX_BYTES {
        return Err("preferences exceed 64 KiB".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
