use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Material {
    LiquidGlass,
    FrostedGlass,
    Solid,
    None,
}
impl Material {
    pub const ALL: [Self; 4] = [
        Self::LiquidGlass,
        Self::FrostedGlass,
        Self::Solid,
        Self::None,
    ];
    pub const fn label(self) -> &'static str {
        match self {
            Self::LiquidGlass => "液态玻璃",
            Self::FrostedGlass => "磨砂玻璃",
            Self::Solid => "实心",
            Self::None => "透明（无材质）",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Appearance {
    pub material: Material,
    pub text_color: u32,
    pub highlight_color: u32,
    pub panel_color: u32,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            material: Material::LiquidGlass,
            text_color: 0xffffff,
            highlight_color: 0x0a84ff,
            panel_color: 0x2c2c2e,
        }
    }
}
impl Appearance {
    pub fn validate(self) -> Result<(), String> {
        if [self.text_color, self.highlight_color, self.panel_color]
            .iter()
            .any(|&v| v > 0xffffff)
        {
            return Err("样式颜色超出 RGB 范围".into());
        }
        Ok(())
    }
    pub fn with_panel(self, rgb: u32) -> Self {
        Self {
            material: Material::Solid,
            panel_color: rgb,
            ..self
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Calendar,
    CountdownDays,
    Clock,
    Almanac,
    Pomodoro,
    Subtasks,
    TaskSeries,
    Moments,
    TodoAll,
    TodoToday,
    TodoDate,
}
impl Kind {
    pub const fn profiles(self) -> usize {
        match self {
            Self::Calendar => 8,
            Self::CountdownDays => 1,
            _ => 3,
        }
    }
    pub const fn directory(self) -> &'static str {
        match self {
            Self::Calendar => "Calendar",
            Self::CountdownDays => "CountdownDays",
            Self::Clock => "Clock",
            Self::Almanac => "Almanac",
            Self::Pomodoro => "Pomodoro",
            Self::Subtasks => "Subtasks",
            Self::TaskSeries => "TaskSeries",
            Self::Moments => "Moments",
            Self::TodoAll => "TodoAll",
            Self::TodoToday => "TodoToday",
            Self::TodoDate => "TodoDate",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
}
impl Default for Bounds {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 400,
            height: 190,
            dpi: 96,
        }
    }
}
impl Bounds {
    pub fn validate(self) -> Result<(), String> {
        if !(-100_000..=100_000).contains(&self.x)
            || !(-100_000..=100_000).contains(&self.y)
            || !(1..=16384).contains(&self.width)
            || !(1..=16384).contains(&self.height)
            || !(48..=768).contains(&self.dpi)
        {
            return Err("样式窗口位置、尺寸或 DPI 越界".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub version: u32,
    pub kind: Kind,
    pub enabled: bool,
    pub placed: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "default_scale")]
    pub scale: u16,
    #[serde(default)]
    pub theme: usize,
    pub bounds: Bounds,
    pub appearances: Vec<Appearance>,
}
fn default_scale() -> u16 {
    100
}

impl Preferences {
    pub fn defaults(kind: Kind) -> Self {
        let mut appearances = vec![Appearance::default(); kind.profiles()];
        if kind == Kind::Calendar {
            for index in [2, 4, 5, 6, 7] {
                appearances[index].highlight_color = 0xff453a;
            }
            appearances[2].panel_color = 0;
        }
        Self {
            version: 1,
            kind,
            enabled: false,
            placed: false,
            locked: false,
            scale: 100,
            theme: 0,
            bounds: Bounds::default(),
            appearances,
        }
    }
    pub fn validate(&self, kind: Kind) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("样式配置版本 {} 保持只读", self.version));
        }
        if self.kind != kind || self.appearances.len() != kind.profiles() {
            return Err("样式组件或主题槽数不一致".into());
        }
        if !crate::runtime::valid_scale(self.scale)
            || kind == Kind::Clock && self.scale % 10 != 0
            || self.theme >= kind.profiles()
        {
            return Err("统一样式缩放或主题槽越界".into());
        }
        self.bounds.validate()?;
        for a in &self.appearances {
            a.validate()?;
        }
        Ok(())
    }
    pub fn restore_plan(&self) -> RestorePlan {
        if !self.enabled {
            RestorePlan::Disabled
        } else if self.placed {
            RestorePlan::Placed(self.bounds)
        } else {
            RestorePlan::FirstPlacement
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RestorePlan {
    Disabled,
    FirstPlacement,
    Placed(Bounds),
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enabled_placed_matrix_preserves_disabled_placement() {
        let mut p = Preferences::defaults(Kind::Calendar);
        for enabled in [false, true] {
            for placed in [false, true] {
                p.enabled = enabled;
                p.placed = placed;
                assert_eq!(
                    p.restore_plan(),
                    match (enabled, placed) {
                        (false, _) => RestorePlan::Disabled,
                        (true, false) => RestorePlan::FirstPlacement,
                        (true, true) => RestorePlan::Placed(p.bounds),
                    }
                );
                p.validate(Kind::Calendar).unwrap();
            }
        }
    }
    #[test]
    fn defaults_match_lume_material_colors_and_eight_theme_slots() {
        let p = Preferences::defaults(Kind::Calendar);
        assert_eq!(p.appearances.len(), 8);
        assert!(p
            .appearances
            .iter()
            .all(|a| a.material == Material::LiquidGlass));
        assert_eq!(p.appearances[2].panel_color, 0);
        assert_eq!(p.appearances[4].highlight_color, 0xff453a);
        assert_eq!(
            Appearance::default().with_panel(0x123456).material,
            Material::Solid
        );
        assert_eq!(Material::ALL.len(), 4);
    }
    #[test]
    fn rejects_out_of_range_bounds_colors_and_profiles() {
        let mut p = Preferences::defaults(Kind::CountdownDays);
        p.bounds.width = 0;
        assert!(p.validate(p.kind).is_err());
        p.bounds.width = 400;
        p.appearances[0].text_color = 0x1000000;
        assert!(p.validate(p.kind).is_err());
        p.appearances[0] = Appearance::default();
        p.appearances.push(Appearance::default());
        assert!(p.validate(p.kind).is_err());
    }
}
