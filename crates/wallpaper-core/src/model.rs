use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_MONITORS: usize = 64;
const MAX_MONITOR_ID_SCALARS: usize = 2048;
const MAX_WALLPAPER_PATH_SCALARS: usize = 32767;

/// A monitor's device identity and currently assigned wallpaper path.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorWallpaper {
    pub monitor_id: String,
    pub path: Option<String>,
}

impl MonitorWallpaper {
    pub fn new(monitor_id: impl Into<String>, path: Option<String>) -> Self {
        Self {
            monitor_id: monitor_id.into(),
            path,
        }
    }
}

/// The complete static wallpaper state captured for one desktop session.
///
/// `placement` is the raw Windows `DESKTOP_WALLPAPER_POSITION` numeric value
/// (0=center, 1=tile, 2=stretch, 3=fit, 4=fill, 5=span), preserving unknown
/// values for lossless restoration by a backend that can represent them.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopState {
    pub placement: u32,
    pub monitors: Vec<MonitorWallpaper>,
}

impl DesktopState {
    pub fn new(placement: u32, monitors: Vec<MonitorWallpaper>) -> Result<Self, String> {
        let mut state = Self {
            placement,
            monitors,
        };
        state.validate()?;
        state.normalize();
        Ok(state)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.monitors.is_empty() || self.monitors.len() > MAX_MONITORS {
            return Err("monitor_count_out_of_range".into());
        }
        let mut ids = HashSet::with_capacity(self.monitors.len());
        for monitor in &self.monitors {
            validate_monitor_id(&monitor.monitor_id)?;
            if !ids.insert(monitor.monitor_id.as_str()) {
                return Err("duplicate_monitor_id".into());
            }
            if let Some(path) = &monitor.path {
                validate_local_windows_path(path)?;
            }
        }
        Ok(())
    }

    pub(crate) fn validate_candidate(&self) -> Result<(), String> {
        self.validate()?;
        if self.monitors.iter().any(|monitor| monitor.path.is_none()) {
            return Err("candidate_missing_wallpaper_path".into());
        }
        Ok(())
    }

    pub(crate) fn normalize(&mut self) {
        self.monitors
            .sort_by(|a, b| a.monitor_id.cmp(&b.monitor_id));
    }

    pub(crate) fn same_topology(&self, other: &Self) -> bool {
        self.monitors.len() == other.monitors.len()
            && self
                .monitors
                .iter()
                .zip(&other.monitors)
                .all(|(left, right)| left.monitor_id == right.monitor_id)
    }

    pub(crate) fn monitor(&self, monitor_id: &str) -> Option<&MonitorWallpaper> {
        self.monitors
            .binary_search_by(|monitor| monitor.monitor_id.as_str().cmp(monitor_id))
            .ok()
            .map(|index| &self.monitors[index])
    }
}

fn validate_monitor_id(monitor_id: &str) -> Result<(), String> {
    if monitor_id.is_empty()
        || monitor_id.chars().count() > MAX_MONITOR_ID_SCALARS
        || monitor_id.chars().any(char::is_control)
    {
        return Err("invalid_monitor_id".into());
    }
    Ok(())
}

/// Validate a local, absolute Windows drive path without normalizing its
/// Unicode spelling. Network, device, ADS, traversal and invalid-name paths
/// are rejected before a backend can query or apply them.
pub fn validate_local_windows_path(path: &str) -> Result<(), String> {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() < 3 || chars.len() > MAX_WALLPAPER_PATH_SCALARS {
        return Err("windows_path_length_out_of_range".into());
    }
    if !chars[0].is_ascii_alphabetic() || chars[1] != ':' || !matches!(chars[2], '\\' | '/') {
        return Err("windows_path_must_be_absolute_local_drive_path".into());
    }
    if chars.iter().any(|character| {
        character.is_control() || matches!(character, '<' | '>' | '"' | '|' | '?' | '*')
    }) {
        return Err("invalid_windows_path_character".into());
    }

    let tail: String = chars[3..].iter().collect();
    for component in tail.split(['\\', '/']).filter(|part| !part.is_empty()) {
        if component == "." || component == ".." {
            return Err("windows_path_traversal_not_allowed".into());
        }
        if component.contains(':') {
            return Err("windows_path_ads_not_allowed".into());
        }
        if component.ends_with(['.', ' ']) {
            return Err("windows_path_trailing_dot_or_space".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_absolute_windows_paths_preserve_unicode() {
        for path in [r"C:\wallpaper\春日 🌿.png", r"D:/桌面/静かな朝.jpg", r"C:\"] {
            assert!(validate_local_windows_path(path).is_ok(), "{path}");
        }
    }

    #[test]
    fn non_local_or_ambiguous_windows_paths_are_rejected() {
        for path in [
            r"relative\wallpaper.png",
            r"\\server\share\wallpaper.jpg",
            r"\??\C:\wallpaper.png",
            r"\\?\C:\wallpaper.png",
            r"C:\wallpaper\..\other.png",
            r"C:\wallpaper\image.png:stream",
            r"C:\bad?.png",
            "C:\\bad\0name.png",
        ] {
            assert!(validate_local_windows_path(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn state_rejects_duplicate_or_empty_monitor_inventory() {
        assert!(DesktopState::new(4, Vec::new()).is_err());
        assert!(DesktopState::new(
            4,
            vec![
                MonitorWallpaper::new("MONITOR-A", Some(r"C:\a.png".into())),
                MonitorWallpaper::new("MONITOR-A", Some(r"C:\b.png".into())),
            ]
        )
        .is_err());
    }
}
