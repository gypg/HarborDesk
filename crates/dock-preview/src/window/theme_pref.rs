//! Palette persistence is independent of material, window position and layout.
use harbor_dock_theme::{Error, Palette, Preferences, Preset, Store, SystemColors};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

pub(super) const DARK: u32 = 170;
pub(super) const LIGHT: u32 = 171;
pub(super) const ORIGINAL: u32 = 172;
pub(super) const LABELS: [(u32, &str); 3] = [
    (DARK, "深紫夜色（保存配色）"),
    (LIGHT, "浅蓝晨光（保存配色）"),
    (ORIGINAL, "恢复原版（清除配色）"),
];

pub(super) struct State {
    store: Option<Store>,
    saved: Option<Preferences>,
    error: Option<String>,
    enabled: bool,
    wallpaper_tint: bool,
    conflict: bool,
}

impl State {
    pub(super) fn disabled() -> Self {
        Self {
            store: None,
            saved: None,
            error: None,
            enabled: false,
            wallpaper_tint: false,
            conflict: false,
        }
    }
    fn from_store(result: Result<Store, Error>) -> Self {
        match result {
            Ok(store) => Self {
                saved: store.prefs(),
                store: Some(store),
                error: None,
                enabled: true,
                wallpaper_tint: false,
                conflict: false,
            },
            Err(error) => Self {
                enabled: true,
                error: Some(error.to_string()),
                ..Self::disabled()
            },
        }
    }
    pub(super) fn isolated(directory: &std::path::Path) -> Self {
        Self::from_store(Store::open_in(directory))
    }
    pub(super) fn open(shell: &harbor_app_preferences::ShellState) -> Self {
        let mut state = Self::from_store(Store::open_profile(shell.alternate_dock_profile()));
        state.wallpaper_tint = shell.dock_wallpaper_tint();
        state
    }
    pub(super) fn notice(&self) -> Option<String> {
        self.error
            .as_ref()
            .map(|error| format!("配色配置只读：{error}；本次使用原版"))
    }
    pub(super) fn follows_wallpaper(&self) -> bool {
        self.enabled && self.wallpaper_tint && self.saved.is_none() && self.error.is_none()
    }
    fn resolve(
        &self,
        system: Option<SystemColors>,
        wallpaper: impl FnOnce() -> Option<Palette>,
    ) -> Option<Palette> {
        harbor_dock_theme::palette(self.saved, system)
            .or_else(|| self.follows_wallpaper().then(wallpaper).flatten())
    }
    pub(super) fn palette(&self, system: Option<SystemColors>) -> Option<Palette> {
        self.resolve(system, crate::wallpaper_blur::current_palette)
    }
    pub(super) fn items(&self) -> [(u32, String, u32); 3] {
        LABELS.map(|(id, label)| {
            let flags = if !self.enabled || self.error.is_some() {
                MF_GRAYED
            } else {
                0
            };
            let selected = match id {
                DARK => self.saved == Some(Preferences(Preset::DarkViolet)),
                LIGHT => self.saved == Some(Preferences(Preset::LightBlue)),
                _ => self.saved.is_none(),
            };
            let label = if id == ORIGINAL && self.wallpaper_tint {
                "跟随壁纸（清除手动配色）"
            } else {
                label
            };
            let label = if let Some(error) = self.error.as_ref() {
                format!(
                    "{label}（只读：{}）",
                    error.replace(['\r', '\n', '\0'], " ").replace('&', "&&")
                )
            } else if self.conflict && id == ORIGINAL {
                format!("{label}（上次并发冲突，已刷新；请再次选择）")
            } else {
                label.into()
            };
            (id, label, flags | if selected { MF_CHECKED } else { 0 })
        })
    }
    pub(super) fn command(&mut self, id: u32) -> String {
        if !self.enabled {
            return "当前自检不保存配色".into();
        }
        if self.error.is_some() {
            return self.notice().unwrap();
        }
        let Some(store) = self.store.as_mut() else {
            return "配色存储不可用".into();
        };
        let result = match id {
            DARK => store.save(Preferences(Preset::DarkViolet)),
            LIGHT => store.save(Preferences(Preset::LightBlue)),
            ORIGINAL => store.clear(),
            _ => return "未识别的配色命令".into(),
        };
        match result {
            Ok(()) => {
                self.saved = store.prefs();
                self.conflict = false;
                match id {
                    DARK => "深紫夜色已应用并保存；材质保持不变",
                    LIGHT => "浅蓝晨光已应用并保存；材质保持不变",
                    ORIGINAL if self.wallpaper_tint => "已清除手动配色，恢复壁纸跟色",
                    _ => "已恢复原版配色；材质保持不变",
                }
                .into()
            }
            Err(error) => {
                match store.read() {
                    Ok(saved) => {
                        self.saved = saved;
                        self.error = None;
                    }
                    Err(failure) => {
                        self.saved = None;
                        self.error = Some(failure.to_string());
                    }
                }
                self.conflict = error == Error::Conflict;
                if self.conflict {
                    "配色发生并发冲突；已刷新，本次未写入，请再次选择".into()
                } else {
                    format!("配色未保存：{error}")
                }
            }
        }
    }
}

/// Called outside any Ui borrow. No system mutation and no registry access.
pub(super) unsafe fn system_colors() -> Option<SystemColors> {
    let mut hc: HIGHCONTRASTW = std::mem::zeroed();
    hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
    if SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        hc.cbSize,
        (&mut hc as *mut HIGHCONTRASTW).cast(),
        0,
    ) == 0
        || hc.dwFlags & HCF_HIGHCONTRASTON == 0
    {
        return None;
    }
    let rgb = |index| {
        let color = GetSysColor(index);
        ((color & 255) << 16) | (color & 0xff00) | ((color >> 16) & 255)
    };
    Some(SystemColors {
        window: rgb(COLOR_WINDOW),
        text: rgb(COLOR_WINDOWTEXT),
        highlight: rgb(COLOR_HIGHLIGHT),
        highlight_text: rgb(COLOR_HIGHLIGHTTEXT),
    })
}

pub(crate) fn cli(value: Option<&str>) -> Result<(), String> {
    let alternate = harbor_app_preferences::shell_state::load_from_env().alternate_dock_profile();
    let mut store = Store::open_profile(alternate).map_err(|e| e.to_string())?;
    match value {
        None => {}
        Some("dark-violet") => store
            .save(Preferences(Preset::DarkViolet))
            .map_err(|e| e.to_string())?,
        Some("light-blue") => store
            .save(Preferences(Preset::LightBlue))
            .map_err(|e| e.to_string())?,
        Some("original") => store.clear().map_err(|e| e.to_string())?,
        _ => return Err("配色须为 dark-violet / light-blue / original".into()),
    }
    crate::write_stdout_line(match store.prefs() {
        None => "original",
        Some(Preferences(Preset::DarkViolet)) => "dark-violet",
        Some(Preferences(Preset::LightBlue)) => "light-blue",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wallpaper_tint_yields_to_explicit_color_and_system_contrast() {
        let mut state = State {
            enabled: true,
            ..State::disabled()
        };
        let skip = || panic!("unexpected wallpaper read");
        assert_eq!(state.resolve(None, skip), None);
        state.wallpaper_tint = true;
        let wallpaper = Palette::from_wallpaper(&[0xff1f526a]);
        assert_eq!(state.resolve(None, || wallpaper), wallpaper);
        let system = Some(SystemColors {
            window: 0,
            text: 0xffffff,
            highlight: 0xffff00,
            highlight_text: 0,
        });
        for saved in [
            None,
            Some(Preferences(Preset::LightBlue)),
            Some(Preferences(Preset::DarkViolet)),
        ] {
            state.saved = saved;
            assert_eq!(
                state.resolve(system, skip),
                harbor_dock_theme::palette(None, system)
            );
            if saved.is_some() {
                assert_eq!(
                    state.resolve(None, skip),
                    harbor_dock_theme::palette(saved, None)
                );
            }
        }
        state.saved = None;
        state.error = Some("unreadable".into());
        assert_eq!(state.resolve(None, skip), None);
    }

    #[test]
    fn inert_state_and_menu_mappings_do_not_touch_profile() {
        let mut state = State::disabled();
        for (id, _, flags) in state.items() {
            assert_ne!(flags & MF_GRAYED, 0);
            assert!(state.command(id).contains("自检"));
        }
        assert_eq!(state.palette(None), None);
        assert_eq!(LABELS.map(|(id, _)| id), [170, 171, 172]);
    }
    #[test]
    fn failed_write_refreshes_stale_state_without_retry() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("harbor-theme-state-{}", std::process::id()));
        assert!(!root.exists());
        let mut state = State::from_store(Store::open_in(&root));
        let mut writer = Store::open_in(&root).unwrap();
        writer.save(Preferences(Preset::LightBlue)).unwrap();
        let before = std::fs::read(root.join(harbor_dock_theme::FILE_NAME)).unwrap();
        assert!(state.command(DARK).contains("并发冲突"));
        assert_eq!(state.saved, Some(Preferences(Preset::LightBlue)));
        assert_eq!(
            std::fs::read(root.join(harbor_dock_theme::FILE_NAME)).unwrap(),
            before
        );
        assert!(state.command(DARK).contains("已应用"));
        std::fs::write(root.join(harbor_dock_theme::FILE_NAME), b"{broken").unwrap();
        assert!(state.command(ORIGINAL).contains("未保存"));
        assert!(state
            .items()
            .iter()
            .all(|(_, _, flags)| flags & MF_GRAYED != 0));
        assert_eq!(
            std::fs::read(root.join(harbor_dock_theme::FILE_NAME)).unwrap(),
            b"{broken"
        );
        assert!(
            root.is_absolute()
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("harbor-theme-state-")
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
