//! The two reference catalogs keep independent slot numbers and profiles.
use serde::{Deserialize, Serialize};

pub const LUME_NAMES: [&str; 12] = [
    "福利叠字",
    "Mond",
    "Inside Dream",
    "Seven Segment（退役）",
    "Pixel（退役）",
    "简约秒钟",
    "大日期",
    "经典指针",
    "数字方卡",
    "极简指针",
    "方形指针",
    "城市方卡",
];
pub const LUME_KEYS: [&str; 12] = [
    "welfare",
    "mond",
    "insideDream",
    "sevenSegment",
    "pixel",
    "simple",
    "largeDate",
    "analogClassic",
    "digitalCard",
    "analogMinimal",
    "analogSquare",
    "cityCard",
];
pub const GLASS_NAMES: [&str; 13] = [
    "经典时间",
    "手写星期叠字",
    "极简大数字",
    "星期与日期",
    "分栏数字",
    "宽距星期",
    "日期海报",
    "纵向数字",
    "细线指针",
    "日程轨道",
    "衬线杂志",
    "等宽电子",
    "横向日历",
];
pub const SCALES: [u16; 26] = [
    50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160, 170, 180, 190, 200, 210, 220, 230, 240,
    250, 260, 270, 280, 290, 300,
];
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Family {
    Lume,
    GlassBoard,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub family: Family,
    pub slot: u8,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            family: Family::Lume,
            slot: 0,
        }
    }
}
impl Style {
    pub fn valid(self) -> bool {
        self.slot < if self.family == Family::Lume { 12 } else { 13 }
    }
    pub fn retired(self) -> bool {
        self.family == Family::Lume && matches!(self.slot, 3 | 4)
    }
    pub fn shown(self) -> Self {
        if self.retired() {
            Self { slot: 5, ..self }
        } else {
            self
        }
    }
    pub fn name(self) -> &'static str {
        match self.family {
            Family::Lume => LUME_NAMES.get(self.slot as usize),
            Family::GlassBoard => GLASS_NAMES.get(self.slot as usize),
        }
        .copied()
        .unwrap_or("未知样式")
    }
    pub fn card(self) -> bool {
        let s = self.shown();
        s.family == Family::Lume && s.slot >= 7
            || s.family == Family::GlassBoard && matches!(s.slot, 8 | 9)
    }
    pub fn seconds(self) -> bool {
        let s = self.shown();
        s.family == Family::GlassBoard || matches!(s.slot, 5 | 6 | 7 | 9 | 10)
    }
    pub fn from_lume_key(key: &str) -> Option<Self> {
        LUME_KEYS.iter().position(|&v| v == key).map(|v| Self {
            family: Family::Lume,
            slot: v as u8,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Material {
    None,
    Liquid,
    Frosted,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub position: Option<(i32, i32)>,
    pub scale: u16,
    pub color: u32,
    pub alpha: u8,
    pub custom_color: bool,
    pub locked: bool,
    pub material: Material,
    pub legacy_size: bool,
    pub show_date: bool,
    pub hour24: bool,
    pub text_shadow: bool,
    pub font: String,
    pub clock_size: u16,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            position: None,
            scale: 100,
            color: 0xffffff,
            alpha: 255,
            custom_color: false,
            locked: false,
            material: Material::Liquid,
            legacy_size: false,
            show_date: true,
            hour24: true,
            text_shadow: false,
            font: String::new(),
            clock_size: 48,
        }
    }
}
impl Profile {
    pub fn validate(&self) -> Result<(), String> {
        if !SCALES.contains(&self.scale)
            || self.color > 0xffffff
            || !(28..=100).contains(&self.clock_size)
            || self.font.chars().count() > 120
            || self.font.chars().any(char::is_control)
            || self.position.is_some_and(|(x, y)| {
                !(-32768..=32767).contains(&x) || !(-32768..=32767).contains(&y)
            })
        {
            Err("时钟外观配置超出范围".into())
        } else {
            Ok(())
        }
    }
    pub fn reset(&mut self) {
        let pos = self.position;
        let locked = self.locked;
        *self = Self::default();
        self.position = pos;
        self.locked = locked;
    }
    pub fn rgb(&self) -> u32 {
        if self.custom_color {
            self.color
        } else {
            0xffffff
        }
    }
    pub fn opacity(&self) -> u8 {
        if self.custom_color {
            self.alpha
        } else {
            255
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub version: u32,
    pub style: Style,
    pub lume: [Profile; 12],
    pub glass_board: [Profile; 13],
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            style: Style::default(),
            lume: std::array::from_fn(|_| Profile::default()),
            glass_board: std::array::from_fn(|_| Profile::default()),
        }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 || !self.style.valid() {
            return Err(format!("不支持的时钟外观版本或样式：{}", self.version));
        }
        for p in self.lume.iter().chain(self.glass_board.iter()) {
            p.validate()?;
        }
        Ok(())
    }
    pub fn active(&self) -> &Profile {
        match self.style.family {
            Family::Lume => &self.lume[self.style.slot as usize],
            Family::GlassBoard => &self.glass_board[self.style.slot as usize],
        }
    }
    pub fn active_mut(&mut self) -> &mut Profile {
        match self.style.family {
            Family::Lume => &mut self.lume[self.style.slot as usize],
            Family::GlassBoard => &mut self.glass_board[self.style.slot as usize],
        }
    }
    pub fn select(&mut self, style: Style) -> Result<(), String> {
        if !style.valid() || style.retired() {
            return Err("此样式已退役或不存在".into());
        }
        let pos = self.active().position;
        self.style = style;
        self.active_mut().position = pos;
        Ok(())
    }
    pub fn migrate(position: Option<(i32, i32)>, layout: Option<(bool, u16)>) -> Self {
        let mut v = Self::default();
        let p = v.active_mut();
        p.position = position;
        if let Some((locked, scale)) = layout {
            p.locked = locked;
            p.scale = ((scale + 5) / 10 * 10).clamp(50, 300);
        }
        v
    }
    /// Clock visual dimensions in logical units; the timer/editor below stays usable at 50%.
    pub fn clock_size(&self) -> [i32; 2] {
        let p = self.active();
        let base = if self.style.card() {
            if p.legacy_size {
                [152, 152]
            } else {
                [190, 190]
            }
        } else if p.legacy_size {
            [320, 152]
        } else {
            [400, 190]
        };
        [
            base[0] * p.scale as i32 / 100,
            base[1] * p.scale as i32 / 100,
        ]
    }
    pub fn client_size(&self, minimum: [i32; 2]) -> [i32; 2] {
        let c = self.clock_size();
        [minimum[0].max(c[0] + 48), minimum[1].max(c[1] + 380)]
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_twelve_slots_keep_names_and_retired_profiles() {
        let mut p = Preferences::default();
        for (i, key) in LUME_KEYS.iter().enumerate() {
            let s = Style::from_lume_key(key).unwrap();
            assert_eq!(s.slot, i as u8);
            assert_eq!(s.shown().slot, if i == 3 || i == 4 { 5 } else { i as u8 });
            p.lume[i].color = i as u32;
        }
        p.style = Style {
            family: Family::Lume,
            slot: 3,
        };
        let bytes = serde_json::to_vec(&p).unwrap();
        let q: Preferences = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(q, p);
        assert_eq!(q.style.slot, 3);
        assert!(p.select(p.style).is_err());
    }
    #[test]
    fn both_catalogs_have_distinct_selectable_profiles() {
        let mut p = Preferences::default();
        for f in [Family::Lume, Family::GlassBoard] {
            for slot in 0..if f == Family::Lume { 12 } else { 13 } {
                let s = Style { family: f, slot };
                if s.retired() {
                    continue;
                }
                p.select(s).unwrap();
                p.active_mut().scale = 200;
                p.validate().unwrap();
            }
        }
        assert!(p.lume[3].scale == 100 && p.lume[4].scale == 100);
    }
    #[test]
    fn all_twenty_six_scales_are_exact_and_invalid_values_rejected() {
        let mut p = Preferences::default();
        for n in 0..=350 {
            p.active_mut().scale = n;
            assert_eq!(p.validate().is_ok(), (50..=300).contains(&n) && n % 10 == 0);
        }
        for s in SCALES {
            p.active_mut().scale = s;
            assert_eq!(p.clock_size(), [4 * s as i32, 190 * s as i32 / 100]);
        }
    }
    #[test]
    fn switching_copies_only_position_and_reset_keeps_lock() {
        let mut p = Preferences::default();
        p.active_mut().position = Some((-320, 88));
        p.lume[7].scale = 270;
        p.select(Style {
            family: Family::Lume,
            slot: 7,
        })
        .unwrap();
        assert_eq!(p.active().position, Some((-320, 88)));
        assert_eq!(p.active().scale, 270);
        p.active_mut().locked = true;
        p.active_mut().reset();
        assert!(p.active().locked);
        assert_eq!(p.active().position, Some((-320, 88)));
        assert_eq!(p.active().scale, 100);
    }
    #[test]
    fn legacy_layout_is_read_as_nearest_ten_without_mutating_it() {
        assert_eq!(
            Preferences::migrate(None, Some((true, 75))).active().scale,
            80
        );
        assert_eq!(
            Preferences::migrate(None, Some((false, 125)))
                .active()
                .scale,
            130
        );
    }
    #[test]
    fn exact_legacy_dimensions_color_alpha_and_boundaries() {
        let mut p = Preferences::default();
        p.active_mut().legacy_size = true;
        assert_eq!(p.clock_size(), [320, 152]);
        let a = p.active_mut();
        a.custom_color = true;
        a.alpha = 0;
        a.color = 0x123456;
        assert_eq!(a.rgb(), 0x123456);
        assert_eq!(a.opacity(), 0);
        a.position = Some((-32768, 32767));
        a.validate().unwrap();
        a.position = Some((32768, 0));
        assert!(a.validate().is_err());
        p.style = Style {
            family: Family::Lume,
            slot: 7,
        };
        p.lume[7].legacy_size = true;
        assert_eq!(p.clock_size(), [152, 152]);
    }
}
