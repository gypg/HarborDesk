use crate::{Preferences, Preset};

/// 系统高对比度所用的 RGB；由窗口只读查询，不读取或修改系统主题。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemColors {
    pub window: u32,
    pub text: u32,
    pub highlight: u32,
    pub highlight_text: u32,
}

/// RGB 均为 0xRRGGBB。只作用于底板与界面底色，不改变图标或布局。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Palette {
    pub plate: u32,
    pub alpha: u8,
    pub background: u32,
    pub text: u32,
    pub muted: u32,
    pub line: u32,
    pub button: u32,
    pub active: u32,
    pub active_text: u32,
    pub high_contrast: bool,
}

/// 无偏好且非高对比度时返回 None，调用方完整沿用原版绘制。
pub fn palette(preferences: Option<Preferences>, system: Option<SystemColors>) -> Option<Palette> {
    if let Some(system) = system {
        return Some(Palette {
            plate: system.window,
            alpha: 255,
            background: system.window,
            text: system.text,
            muted: system.text,
            line: system.text,
            button: system.window,
            active: system.highlight,
            active_text: system.highlight_text,
            high_contrast: true,
        });
    }
    Some(match preferences?.0 {
        Preset::DarkViolet => Palette {
            plate: 0x281b49,
            alpha: 155,
            background: 0x211b32,
            text: 0xf6f0ff,
            muted: 0xd2c5e8,
            line: 0x9380ba,
            button: 0x3a2c53,
            active: 0xe0ccff,
            active_text: 0x281b49,
            high_contrast: false,
        },
        Preset::LightBlue => Palette {
            plate: 0xe0f2ff,
            alpha: 166,
            background: 0xe9f4fc,
            text: 0x17354b,
            muted: 0x38596d,
            line: 0x618ba8,
            button: 0xc9dfef,
            active: 0x235b83,
            active_text: 0xffffff,
            high_contrast: false,
        },
    })
}

impl Palette {
    /// CPU 兼容绘制和测试使用的圆角底板叠色。必须在图标之前调用。
    /// 普通透明材质不添加底板；高对比度使用系统实色。
    pub fn overlay_plate(
        self,
        pixels: &mut [u32],
        size: [usize; 2],
        bounds: [i32; 4],
        radius: f32,
        transparent: bool,
    ) {
        let [width, height] = size;
        if pixels.len() != width.saturating_mul(height) || (transparent && !self.high_contrast) {
            return;
        }
        let [l, t, r, b] = bounds;
        let radius = radius.max(0.).min(((r - l).min(b - t).max(0)) as f32 / 2.);
        let (cx, cy) = ((l + r) as f32 * 0.5, (t + b) as f32 * 0.5);
        let (ax, ay) = ((r - l) as f32 * 0.5 - radius, (b - t) as f32 * 0.5 - radius);
        for y in t.max(0)..b.min(height as i32) {
            for x in l.max(0)..r.min(width as i32) {
                let dx = ((x as f32 + 0.5 - cx).abs() - ax).max(0.);
                let dy = ((y as f32 + 0.5 - cy).abs() - ay).max(0.);
                if dx * dx + dy * dy > radius * radius {
                    continue;
                }
                let pixel = &mut pixels[y as usize * width + x as usize];
                let alpha = u32::from(self.alpha);
                let mut rgb = 0;
                for shift in [0, 8, 16] {
                    let base = (*pixel >> shift) & 255;
                    let tint = (self.plate >> shift) & 255;
                    rgb |= ((base * (255 - alpha) + tint * alpha + 127) / 255) << shift;
                }
                *pixel = (*pixel & 0xff000000) | rgb;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_preferences_keeps_original_and_two_palettes_are_distinct() {
        assert_eq!(palette(None, None), None);
        let a = palette(Some(Preferences(Preset::DarkViolet)), None).unwrap();
        let b = palette(Some(Preferences(Preset::LightBlue)), None).unwrap();
        let mut x = vec![0xff567899; 80 * 60];
        let mut y = x.clone();
        a.overlay_plate(&mut x, [80, 60], [10, 10, 70, 50], 12., false);
        b.overlay_plate(&mut y, [80, 60], [10, 10, 70, 50], 12., false);
        assert_ne!(x[30 * 80 + 40], y[30 * 80 + 40]);
        assert_eq!(x[0], 0xff567899);
        assert_eq!(x[10 * 80 + 10], 0xff567899);
        assert!(x.iter().all(|value| value >> 24 == 255));
        let before = x.clone();
        a.overlay_plate(&mut x, [80, 60], [10, 10, 70, 50], 12., true);
        assert_eq!(x, before);
    }

    #[test]
    fn high_contrast_overrides_all_palettes_and_transparent_material() {
        let system = SystemColors {
            window: 0,
            text: 0xffffff,
            highlight: 0xffff00,
            highlight_text: 0,
        };
        let expected = palette(None, Some(system));
        for preset in [Preset::DarkViolet, Preset::LightBlue] {
            assert_eq!(palette(Some(Preferences(preset)), Some(system)), expected);
        }
        let p = expected.unwrap();
        let mut pixels = vec![0xffabcdef; 400];
        p.overlay_plate(&mut pixels, [20, 20], [-5, -5, 25, 25], 0., true);
        assert!(pixels.iter().all(|&value| value == 0xff000000));
        assert_eq!((p.text, p.active, p.active_text), (0xffffff, 0xffff00, 0));
    }
}
