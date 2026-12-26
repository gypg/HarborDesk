use crate::{tr, Language};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BarAction {
    Brand,
    ActiveApp,
    Launcher,
    Appearance,
    Widgets,
    Performance,
    NowPlaying,
    Telemetry,
    Volume,
    ControlCenter,
    Clock,
    Reminder,
    #[serde(other)]
    More,
}

impl BarAction {
    pub const ITEMS: [Self; 11] = [
        Self::Brand,
        Self::ActiveApp,
        Self::Launcher,
        Self::Appearance,
        Self::Widgets,
        Self::Performance,
        Self::NowPlaying,
        Self::Telemetry,
        Self::Volume,
        Self::ControlCenter,
        Self::Clock,
    ];

    pub fn caption(self, language: Language) -> &'static str {
        match self {
            Self::Brand => "HarborDock",
            Self::ActiveApp => tr(language, "当前应用", "目前應用程式", "Active app"),
            Self::Launcher => tr(language, "启动台", "啟動台", "Launchpad"),
            Self::Appearance => tr(language, "外观", "外觀", "Appearance"),
            Self::Widgets => tr(language, "组件", "小工具", "Widgets"),
            Self::Performance => tr(language, "性能", "效能", "Performance"),
            Self::NowPlaying => tr(language, "正在播放", "播放中", "Now playing"),
            Self::Telemetry => tr(language, "性能读数", "效能讀數", "System stats"),
            Self::Volume => tr(language, "音量", "音量", "Volume"),
            Self::ControlCenter => tr(language, "控制中心", "控制中心", "Control Center"),
            Self::Clock => tr(language, "日期与时间", "日期與時間", "Date & time"),
            Self::Reminder => tr(language, "提醒", "提醒", "Reminder"),
            Self::More => tr(language, "更多", "更多", "More"),
        }
    }

    fn priority(self) -> u8 {
        match self {
            Self::ControlCenter => 8,
            Self::Clock => 7,
            Self::Brand => 6,
            Self::Volume => 5,
            Self::ActiveApp => 4,
            Self::Launcher => 3,
            Self::NowPlaying => 2,
            Self::Telemetry => 0,
            _ => 1,
        }
    }

    fn sample_width(self) -> f32 {
        match self {
            Self::Brand | Self::Volume => 28.0,
            Self::ControlCenter => 30.0,
            Self::ActiveApp => 128.0,
            Self::Telemetry => 242.0,
            Self::NowPlaying => 164.0,
            Self::Clock => 142.0,
            Self::Launcher => 74.0,
            _ => 58.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarLayout {
    pub left: Vec<BarAction>,
    pub center: Vec<BarAction>,
    pub right: Vec<BarAction>,
}

impl Default for BarLayout {
    fn default() -> Self {
        use BarAction::*;
        Self {
            left: vec![Brand, ActiveApp, Launcher, Appearance, Widgets, Performance],
            center: vec![NowPlaying],
            right: vec![Telemetry, Volume, ControlCenter, Clock],
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Slot {
    pub action: BarAction,
    pub left: f32,
    pub width: f32,
}

#[derive(Debug, Serialize)]
pub struct Arrangement {
    pub width: f32,
    pub slots: Vec<Slot>,
    pub overflow: Vec<BarAction>,
}

impl BarLayout {
    pub fn contains(&self, action: BarAction) -> bool {
        self.left.contains(&action) || self.center.contains(&action) || self.right.contains(&action)
    }

    pub fn normalize(&mut self) {
        let mut seen = Vec::new();
        for zone in [&mut self.left, &mut self.center, &mut self.right] {
            zone.retain(|action| {
                if !BarAction::ITEMS.contains(action) || seen.contains(action) {
                    return false;
                }
                seen.push(*action);
                true
            });
        }
    }

    pub fn sample(&self, width: f32) -> Arrangement {
        self.arrange(width, |item| Some(item.sample_width()))
    }

    pub fn arrange(&self, width: f32, measure: impl Fn(BarAction) -> Option<f32>) -> Arrangement {
        const GAP: f32 = 3.0;
        let width = width.max(0.0);
        let edge = 10.0_f32.min(width * 0.1);
        let available = width - edge * 2.0;
        let mut entries = Vec::with_capacity(BarAction::ITEMS.len() + 1);
        let mut sizes = [0.0; 3];
        for (zone, actions) in [&self.left, &self.center, &self.right].iter().enumerate() {
            for &action in actions.iter() {
                if let Some(size) = measure(action).filter(|size| size.is_finite() && *size > 0.0) {
                    entries.push((zone, action, size, true));
                    sizes[zone] += size + GAP;
                }
            }
        }
        if sizes.iter().sum::<f32>() > available + GAP {
            let more = 30.0_f32.min(available);
            sizes[2] += more + GAP;
            while sizes.iter().sum::<f32>() > available + GAP {
                let Some((zone, _, size, visible)) = entries
                    .iter_mut()
                    .rev()
                    .filter(|entry| entry.3)
                    .min_by_key(|entry| entry.1.priority())
                else {
                    break;
                };
                *visible = false;
                sizes[*zone] -= *size + GAP;
            }
            entries.push((2, BarAction::More, more, true));
        }
        let right = width - edge - (sizes[2] - GAP).max(0.0);
        let left_limit = edge + sizes[0];
        let right_limit = (right - sizes[1]).max(left_limit);
        let center = ((width - sizes[1] + GAP) * 0.5).clamp(left_limit, right_limit);
        let mut cursors = [edge, center, right];
        let mut slots = Vec::with_capacity(entries.len());
        let mut overflow = Vec::new();
        for (zone, action, size, visible) in entries {
            if visible {
                slots.push(Slot {
                    action,
                    left: cursors[zone],
                    width: size,
                });
                cursors[zone] += size + GAP;
            } else {
                overflow.push(action);
            }
        }
        Arrangement {
            width,
            slots,
            overflow,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::BarAction::*;
    use super::*;

    #[test]
    fn unknown_duplicate_and_transient_actions_stay_out_of_zones() {
        let mut layout: BarLayout = serde_json::from_str(
            r#"{"left":["clock","unknown"],"center":["reminder","clock"],"right":["volume","volume"]}"#,
        )
        .unwrap();
        layout.normalize();
        assert_eq!(layout.left, [Clock]);
        assert!(layout.center.is_empty());
        assert_eq!(layout.right, [Volume]);
    }

    #[test]
    fn center_tracks_screen_and_respects_both_neighbors() {
        let layout = BarLayout::default();
        for width in [16.0, 64.0, 320.0, 640.0, 800.0, 1024.0, 1280.0, 1920.0] {
            for scale in [1.0, 1.25, 1.5] {
                let result = layout.sample(width / scale);
                let mut end = 0.0;
                let mut seen = result.overflow.clone();
                for slot in result.slots {
                    assert!(slot.left >= end);
                    end = slot.left + slot.width;
                    assert!(end <= result.width);
                    if slot.action == NowPlaying && width >= 1920.0 {
                        assert_eq!(slot.left + slot.width / 2.0, result.width / 2.0);
                    }
                    assert!(!seen.contains(&slot.action));
                    seen.push(slot.action);
                }
                assert_eq!(seen.contains(&More), !result.overflow.is_empty());
                assert!(BarAction::ITEMS.iter().all(|action| seen.contains(action)));
            }
        }
        assert!(layout
            .arrange(1600.0, |item| (item != NowPlaying).then_some(48.0))
            .slots
            .iter()
            .all(|slot| slot.action != NowPlaying));
    }
}
