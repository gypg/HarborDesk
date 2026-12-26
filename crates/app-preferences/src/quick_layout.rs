use crate::{tr, Language};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum QuickAction {
    Wifi,
    Bt,
    Icons,
    Taskbar,
    Launcher,
    Top,
    Spectrum,
    Tray,
    Snip,
    Wallpapers,
    Organizer,
    Widgets,
    #[serde(other)]
    Unknown,
}

impl QuickAction {
    pub const TILES: [Self; 4] = [Self::Wifi, Self::Bt, Self::Icons, Self::Taskbar];
    pub const SHORTCUTS: [Self; 8] = [
        Self::Launcher,
        Self::Top,
        Self::Spectrum,
        Self::Tray,
        Self::Snip,
        Self::Wallpapers,
        Self::Organizer,
        Self::Widgets,
    ];

    pub fn caption(self, language: Language, classic: bool) -> &'static str {
        match self {
            Self::Wifi => "Wi-Fi",
            Self::Bt => tr(language, "蓝牙", "藍牙", "Bluetooth"),
            Self::Icons => tr(language, "桌面图标", "桌面圖示", "Desktop icons"),
            Self::Taskbar => tr(language, "任务栏美化", "工作列美化", "Taskbar"),
            Self::Launcher => tr(language, "启动台", "啟動台", "Launchpad"),
            Self::Top if classic => tr(language, "顶部状态栏", "頂部狀態列", "Menu Bar"),
            Self::Top => tr(language, "灵动岛", "動態島", "Island"),
            Self::Spectrum => tr(language, "音频频谱", "音訊頻譜", "Audio spectrum"),
            Self::Tray => tr(language, "后台托盘", "背景系統匣", "System tray"),
            Self::Snip => tr(language, "区域截图", "區域截圖", "Screen snip"),
            Self::Wallpapers => tr(language, "壁纸中心", "桌布中心", "Wallpapers"),
            Self::Organizer => tr(language, "桌面收纳", "桌面收納", "Organizer"),
            Self::Widgets => tr(language, "桌面组件", "桌面小工具", "Widgets"),
            Self::Unknown => "",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuickLayout {
    pub tiles: Vec<QuickAction>,
    pub shortcuts: Vec<QuickAction>,
}

impl Default for QuickLayout {
    fn default() -> Self {
        Self {
            tiles: QuickAction::TILES.to_vec(),
            shortcuts: QuickAction::SHORTCUTS.to_vec(),
        }
    }
}

impl QuickLayout {
    pub fn normalize(&mut self) {
        for (items, allowed) in [
            (&mut self.tiles, QuickAction::TILES.as_slice()),
            (&mut self.shortcuts, QuickAction::SHORTCUTS.as_slice()),
        ] {
            let mut seen = Vec::new();
            items.retain(|action| {
                if seen.contains(action) || !allowed.contains(action) {
                    return false;
                }
                seen.push(*action);
                true
            });
        }
    }
}
