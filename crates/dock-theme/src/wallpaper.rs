use crate::Palette;

fn mix(base: u32, tint: u32, percent: u32) -> u32 {
    let channel = |shift: u32| {
        let first = (base >> shift) & 255;
        let second = (tint >> shift) & 255;
        ((first * (100 - percent) + second * percent + 50) / 100) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn luminance(rgb: u32) -> f32 {
    let linear = |shift: u32| {
        let value = ((rgb >> shift) & 255) as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    linear(16) * 0.2126 + linear(8) * 0.7152 + linear(0) * 0.0722
}

fn contrast(first: u32, second: u32) -> f32 {
    let first = luminance(first);
    let second = luminance(second);
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

impl Palette {
    pub fn dark_background(self) -> bool {
        luminance(self.background) < luminance(self.text)
    }

    pub fn from_wallpaper(argb: &[u32]) -> Option<Self> {
        let mut bands = [[0u64; 4]; 8];
        let mut brightness = 0u64;
        let mut count = 0u64;
        for &pixel in argb {
            if pixel >> 24 < 128 {
                continue;
            }
            let red = (pixel >> 16) & 255;
            let green = (pixel >> 8) & 255;
            let blue = pixel & 255;
            brightness += u64::from(54 * red + 183 * green + 19 * blue);
            count += 1;
            let high = red.max(green).max(blue);
            let low = red.min(green).min(blue);
            let weight = u64::from(high - low);
            if weight < 20 {
                continue;
            }
            let middle = (high + low) / 2;
            let band = usize::from(red > middle) * 4
                + usize::from(green > middle) * 2
                + usize::from(blue > middle);
            let totals = &mut bands[band];
            totals[0] += weight;
            totals[1] += u64::from(red) * weight;
            totals[2] += u64::from(green) * weight;
            totals[3] += u64::from(blue) * weight;
        }
        if count == 0 {
            return None;
        }
        let [weight, red, green, blue] = bands.into_iter().max_by_key(|band| band[0])?;
        let tint = if weight < 4 * count {
            0x80858e
        } else {
            ((red / weight) << 16 | (green / weight) << 8 | blue / weight) as u32
        };
        let (base, text) = if brightness < 142 * 256 * count {
            (0x0e1521, 0xf8fbff)
        } else {
            (0xf9fbff, 0x111725)
        };
        let plate = mix(base, tint, 33);
        let background = mix(base, tint, 10);
        let button = mix(base, tint, 17);
        let active = (0..=10)
            .map(|step| mix(tint, text, step * 10))
            .find(|&color| {
                [base, button, background]
                    .into_iter()
                    .all(|ground| contrast(color, ground) >= 4.5)
            })
            .unwrap_or(text);
        Some(Self {
            plate,
            alpha: 202,
            background,
            text,
            muted: mix(text, background, 20),
            line: mix(active, background, 25),
            button,
            active,
            active_text: base,
            high_contrast: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_tint_keeps_text_and_actions_readable_across_rgb_cube() {
        for red in (0..=255).step_by(17) {
            for green in (0..=255).step_by(17) {
                for blue in (0..=255).step_by(17) {
                    let pixel = 0xff000000 | red << 16 | green << 8 | blue;
                    let colors = Palette::from_wallpaper(&[pixel]).unwrap();
                    for ground in [colors.background, colors.button] {
                        for ink in [colors.text, colors.muted, colors.active] {
                            assert!(contrast(ground, ink) >= 4.5, "{pixel:x}: {colors:x?}");
                        }
                    }
                    assert!(contrast(colors.plate, colors.text) >= 4.5);
                    assert!(contrast(colors.active, colors.active_text) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn wallpaper_tint_ignores_transparent_art_and_handles_gray_and_complementary_colors() {
        assert_eq!(Palette::from_wallpaper(&[0x00ffffff, 0x55ff0000]), None);
        let dark = Palette::from_wallpaper(&[0xff232323]).unwrap();
        let light = Palette::from_wallpaper(&[0xffefefef, 0x00000000]).unwrap();
        assert!(dark.dark_background());
        assert!(!light.dark_background());
        let warm = Palette::from_wallpaper(&[0xffed3103, 0xffed3103, 0xff00cbff]).unwrap();
        assert!(warm.plate >> 16 > warm.plate & 255);
        assert_ne!(warm, dark);
    }
}
