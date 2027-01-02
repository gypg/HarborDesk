const RGB_MASK: u32 = 0x00ff_ffff;
const WHITE: u32 = RGB_MASK;
const SHIFTS: [u32; 3] = [16, 8, 0];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Text,
    HighContrastText,
    KeyIcon,
}

impl Role {
    pub const fn minimum_ratio(self) -> f64 {
        match self {
            Self::Text => 4.5,
            Self::HighContrastText => 7.0,
            Self::KeyIcon => 3.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layer {
    pub rgb: u32,
    pub alpha: u8,
}

impl Layer {
    pub fn from_opacity(rgb: u32, opacity: f32) -> Self {
        let alpha = if opacity.is_nan() {
            255
        } else {
            (f64::from(opacity.clamp(0.0, 1.0)) * 255.0).ceil() as u8
        };
        Self {
            rgb: rgb & RGB_MASK,
            alpha,
        }
    }

    pub fn opacity(self) -> f32 {
        f32::from(self.alpha) / 255.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackgroundBounds {
    channel_min: u32,
    channel_max: u32,
}

impl BackgroundBounds {
    pub const UNKNOWN: Self = Self {
        channel_min: 0,
        channel_max: WHITE,
    };

    #[cfg(test)]
    pub const fn solid(rgb: u32) -> Self {
        Self {
            channel_min: rgb & RGB_MASK,
            channel_max: rgb & RGB_MASK,
        }
    }

    pub fn from_channel_extrema(first: u32, second: u32) -> Self {
        let mut channel_min = 0;
        let mut channel_max = 0;
        for shift in SHIFTS {
            let first_channel = (first >> shift) & 255;
            let second_channel = (second >> shift) & 255;
            channel_min |= first_channel.min(second_channel) << shift;
            channel_max |= first_channel.max(second_channel) << shift;
        }
        Self {
            channel_min,
            channel_max,
        }
    }

    #[cfg(test)]
    pub fn extrema(self) -> [u32; 2] {
        [self.channel_min, self.channel_max]
    }

    pub fn over(self, layer: Layer) -> Self {
        let alpha = u32::from(layer.alpha);
        let mut channel_min = 0;
        let mut channel_max = 0;
        for shift in SHIFTS {
            let tint = (layer.rgb >> shift) & 255;
            let lower = (self.channel_min >> shift) & 255;
            let upper = (self.channel_max >> shift) & 255;
            channel_min |= ((lower * (255 - alpha) + tint * alpha) / 255) << shift;
            channel_max |= ((upper * (255 - alpha) + tint * alpha + 254) / 255) << shift;
        }
        Self {
            channel_min,
            channel_max,
        }
    }

    pub fn over_opacity(self, rgb: u32, opacity: f32) -> Self {
        let upper = Layer::from_opacity(rgb, opacity);
        let lower = Layer {
            alpha: if opacity.is_nan() {
                255
            } else {
                (f64::from(opacity.clamp(0.0, 1.0)) * 255.0).floor() as u8
            },
            ..upper
        };
        self.over(lower).union(self.over(upper))
    }

    pub fn union(self, other: Self) -> Self {
        let lower = Self::from_channel_extrema(self.channel_min, other.channel_min).channel_min;
        let upper = Self::from_channel_extrema(self.channel_max, other.channel_max).channel_max;
        Self {
            channel_min: lower,
            channel_max: upper,
        }
    }

    pub fn luminance_range(self) -> [f64; 2] {
        [luminance(self.channel_min), luminance(self.channel_max)]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Foreground {
    pub preferred: u32,
    pub alternative: u32,
    pub role: Role,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolution<const COUNT: usize> {
    pub plate: Layer,
    pub foregrounds: [u32; COUNT],
    pub minimum_ratios: [f64; COUNT],
    pub background: BackgroundBounds,
    pub neutral_fallback: bool,
}

pub fn minimum_contrast(foreground: u32, background: BackgroundBounds) -> f64 {
    contrast_over_range(luminance(foreground), background.luminance_range())
}

pub(crate) fn indicator_colors(light: bool, system_text: Option<u32>) -> [(u32, u32); 3] {
    if let Some(text) = system_text {
        let rim = if luminance(text) > 0.18 { 0 } else { WHITE };
        return [(text, rim); 3];
    }
    if light {
        [(0x1e2430, WHITE), (0x0062bc, WHITE), (0xd64509, WHITE)]
    } else {
        [(0xf8fafc, 0x121520), (0x65d7ff, 0x121520), (0xffb24a, 0x121520)]
    }
}

pub fn resolve<const COUNT: usize>(
    background: BackgroundBounds,
    plate: Layer,
    foregrounds: [Foreground; COUNT],
) -> Resolution<COUNT> {
    let plate = Layer {
        rgb: plate.rgb & RGB_MASK,
        ..plate
    };
    let prepared = foregrounds.map(PreparedForeground::new);
    if let Some(resolved) = search(background, plate, &prepared) {
        return resolved;
    }
    let mut resolved = [0, WHITE]
        .map(|rgb| search(background, Layer { rgb, ..plate }, &prepared))
        .into_iter()
        .flatten()
        .min_by_key(|candidate| {
            (
                candidate.plate.alpha,
                color_distance(candidate.plate.rgb, plate.rgb),
            )
        })
        .expect("opaque neutral plates support every role");
    resolved.neutral_fallback = true;
    resolved
}

struct PreparedForeground {
    colors: [u32; 4],
    luminances: [f64; 4],
    minimum: f64,
}

impl PreparedForeground {
    fn new(foreground: Foreground) -> Self {
        let colors = [
            foreground.preferred & RGB_MASK,
            foreground.alternative & RGB_MASK,
            0,
            WHITE,
        ];
        Self {
            colors,
            luminances: colors.map(luminance),
            minimum: foreground.role.minimum_ratio(),
        }
    }

    fn choose(&self, range: [f64; 2]) -> Option<(u32, f64)> {
        self.colors
            .iter()
            .zip(self.luminances)
            .find_map(|(&color, foreground_luminance)| {
                let ratio = contrast_over_range(foreground_luminance, range);
                (ratio >= self.minimum).then_some((color, ratio))
            })
    }
}

fn search<const COUNT: usize>(
    background: BackgroundBounds,
    plate: Layer,
    foregrounds: &[PreparedForeground; COUNT],
) -> Option<Resolution<COUNT>> {
    for alpha in u16::from(plate.alpha)..=255 {
        let candidate = Layer {
            alpha: alpha as u8,
            ..plate
        };
        let composed = background.over(candidate);
        let range = composed.luminance_range();
        if foregrounds.iter().all(|foreground| foreground.choose(range).is_some()) {
            let chosen = foregrounds.each_ref().map(|foreground| {
                foreground.choose(range).expect("every foreground passed")
            });
            return Some(Resolution {
                plate: candidate,
                foregrounds: chosen.map(|(color, _)| color),
                minimum_ratios: chosen.map(|(_, ratio)| ratio),
                background: composed,
                neutral_fallback: false,
            });
        }
    }
    None
}

fn luminance(rgb: u32) -> f64 {
    let linear = |shift: u32| {
        let value = f64::from((rgb >> shift) & 255) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    linear(16) * 0.2126 + linear(8) * 0.7152 + linear(0) * 0.0722
}

fn contrast_over_range(foreground: f64, [lower, upper]: [f64; 2]) -> f64 {
    if foreground < lower {
        (lower + 0.05) / (foreground + 0.05)
    } else if foreground > upper {
        (foreground + 0.05) / (upper + 0.05)
    } else {
        1.0
    }
}

fn color_distance(first: u32, second: u32) -> u32 {
    SHIFTS
        .into_iter()
        .map(|shift| {
            let distance = ((first >> shift) & 255).abs_diff((second >> shift) & 255);
            distance * distance
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_launch_and_attention_marks_keep_a_visible_edge() {
        for light in [false, true] {
            for system_text in [None, Some(0), Some(WHITE), Some(0x757575), Some(0x00ffff)] {
                let colors = indicator_colors(light, system_text);
                for (text, rim) in colors {
                    assert_eq!(text, system_text.unwrap_or(text));
                    assert!(minimum_contrast(text, BackgroundBounds::solid(rim)) >= Role::KeyIcon.minimum_ratio());
                }
                if system_text.is_none() {
                    assert_ne!(colors[0], colors[1]);
                    assert_ne!(colors[1], colors[2]);
                }
            }
        }
    }

    fn request(preferred: u32, role: Role) -> Foreground {
        Foreground {
            preferred,
            alternative: preferred,
            role,
        }
    }

    fn assert_passes<const COUNT: usize>(
        resolved: Resolution<COUNT>,
        requests: [Foreground; COUNT],
    ) {
        for (index, foreground) in requests.into_iter().enumerate() {
            assert!(resolved.minimum_ratios[index] >= foreground.role.minimum_ratio());
            assert_eq!(
                resolved.minimum_ratios[index],
                minimum_contrast(resolved.foregrounds[index], resolved.background)
            );
        }
    }

    #[test]
    fn black_white_and_srgb_knee_match_reference_values() {
        assert_eq!(minimum_contrast(WHITE, BackgroundBounds::solid(0)), 21.0);
        assert_eq!(minimum_contrast(0xabcdef, BackgroundBounds::solid(0xabcdef)), 1.0);
        assert!((luminance(0x0a0a0a) - 0.003035269835488375).abs() < 1e-15);
        assert!((luminance(0x0b0b0b) - 0.003346535763899161).abs() < 1e-15);
    }

    #[test]
    fn checking_only_two_endpoint_ratios_misses_an_interior_collision() {
        assert!(minimum_contrast(0x757575, BackgroundBounds::solid(0)) >= 4.5);
        assert!(minimum_contrast(0x757575, BackgroundBounds::solid(WHITE)) >= 4.5);
        assert_eq!(minimum_contrast(0x757575, BackgroundBounds::UNKNOWN), 1.0);
    }

    #[test]
    fn channel_extrema_are_sorted_and_argb_is_ignored() {
        let bounds = BackgroundBounds::from_channel_extrema(0xff10f080, 0xffd02040);
        assert_eq!(bounds.extrema(), [0x102040, 0xd0f080]);
        assert_eq!(BackgroundBounds::solid(0xff123456).extrema(), [0x123456; 2]);
    }

    #[test]
    fn blending_rounds_bounds_outward_and_preserves_alpha_endpoints() {
        let bounds = BackgroundBounds::UNKNOWN;
        assert_eq!(bounds.over(Layer { rgb: 0x123456, alpha: 0 }), bounds);
        assert_eq!(
            bounds.over(Layer { rgb: 0xff123456, alpha: 255 }),
            BackgroundBounds::solid(0x123456)
        );
        assert_eq!(
            bounds.over(Layer { rgb: 0x808080, alpha: 128 }).extrema(),
            [0x404040, 0xc0c0c0]
        );
    }

    #[test]
    fn optional_sheen_union_covers_both_covered_and_uncovered_pixels() {
        let background = BackgroundBounds::solid(0x202020);
        let sheen = background.over(Layer { rgb: WHITE, alpha: 128 });
        assert_eq!(background.union(sheen).extrema(), [0x202020, 0x909090]);
        assert_eq!(background.union(BackgroundBounds::UNKNOWN), BackgroundBounds::UNKNOWN);
    }

    #[test]
    fn existing_float_opacity_is_enclosed_without_changing_the_rendered_value() {
        for background in [0, 0xf00080, WHITE] {
            for rgb in [0x1080f0, 0xf09010] {
                for opacity in [0.0_f32, 0.08, 0.12, 0.52, 0.9, 1.0] {
                    let [lower, upper] = BackgroundBounds::solid(background)
                        .over_opacity(rgb, opacity)
                        .extrema();
                    for shift in SHIFTS {
                        let alpha = f64::from(opacity);
                        let actual = f64::from((background >> shift) & 255) * (1.0 - alpha)
                            + f64::from((rgb >> shift) & 255) * alpha;
                        assert!(actual >= f64::from((lower >> shift) & 255));
                        assert!(actual <= f64::from((upper >> shift) & 255));
                    }
                }
            }
        }
    }

    #[test]
    fn opacity_conversion_never_lowers_the_requested_value() {
        assert_eq!(Layer::from_opacity(0xff123456, 0.52).alpha, 133);
        assert_eq!(Layer::from_opacity(0, 0.79).alpha, 202);
        assert_eq!(Layer::from_opacity(0, 0.91).alpha, 233);
        assert_eq!(Layer::from_opacity(0, f32::NAN).alpha, 255);
        assert_eq!(Layer::from_opacity(0, f32::NEG_INFINITY).alpha, 0);
        assert_eq!(Layer::from_opacity(0, f32::INFINITY).alpha, 255);
        assert_eq!(Layer::from_opacity(0, 1.0).opacity(), 1.0);
    }

    #[test]
    fn readable_brand_colors_and_zero_opacity_remain_unchanged() {
        let foregrounds = [request(0x8fe5ce, Role::KeyIcon)];
        let plate = Layer { rgb: 0x121520, alpha: 0 };
        let resolved = resolve(BackgroundBounds::solid(0), plate, foregrounds);
        assert_eq!(resolved.plate, plate);
        assert_eq!(resolved.foregrounds, [0x8fe5ce]);
        assert!(!resolved.neutral_fallback);
        assert_passes(resolved, foregrounds);
    }

    #[test]
    fn role_thresholds_choose_an_alternative_before_adding_opacity() {
        let background = BackgroundBounds::solid(0);
        let plate = Layer { rgb: 0, alpha: 0 };
        let icon = resolve(background, plate, [request(0x666666, Role::KeyIcon)]);
        let text = resolve(background, plate, [request(0x666666, Role::Text)]);
        assert_eq!(icon.foregrounds, [0x666666]);
        assert_eq!(text.foregrounds, [WHITE]);
        assert_eq!(text.plate.alpha, 0);
    }

    #[test]
    fn smooth_light_transparent_text_requires_compensation() {
        let background = BackgroundBounds::UNKNOWN.over_opacity(0x05091b, 0.12);
        let plate = Layer::from_opacity(0xe0f2ff, 0.52);
        let foregrounds = [request(0x17354b, Role::Text), request(0x235b83, Role::KeyIcon)];
        assert!(minimum_contrast(0x17354b, background.over(plate)) < 4.5);
        let resolved = resolve(background, plate, foregrounds);
        assert!(resolved.plate.alpha >= plate.alpha);
        assert_eq!(resolved.plate.rgb, plate.rgb);
        assert_passes(resolved, foregrounds);
    }

    #[test]
    fn final_guard_covers_the_nested_activity_wash() {
        let background = BackgroundBounds::UNKNOWN
            .over_opacity(0x05091b, 0.12)
            .over_opacity(0xe0f2ff, 0.52)
            .over_opacity(0x0f172a, 0.08);
        let foregrounds = [request(0x17354b, Role::Text), request(0x235b83, Role::KeyIcon)];
        let resolved = resolve(background, Layer { rgb: 0xe0f2ff, alpha: 0 }, foregrounds);
        assert_eq!(resolved.plate.rgb, 0xe0f2ff);
        assert_passes(resolved, foregrounds);
    }

    #[test]
    fn first_passing_alpha_is_minimal_even_for_non_nested_color_bounds() {
        for background in [
            BackgroundBounds::UNKNOWN,
            BackgroundBounds::from_channel_extrema(0x30b0a0, 0xc060e0),
        ] {
            for rgb in [0x121520, 0xe0f2ff] {
                let foregrounds = [
                    request(0xf6f8ff, Role::Text),
                    request(0x8fe5ce, Role::KeyIcon),
                    request(0x17354b, Role::HighContrastText),
                ];
                let plate = Layer { rgb, alpha: 56 };
                let resolved = resolve(background, plate, foregrounds);
                assert!(!resolved.neutral_fallback);
                assert_passes(resolved, foregrounds);
                for alpha in plate.alpha..resolved.plate.alpha {
                    let composed = background.over(Layer { rgb, alpha });
                    assert!(foregrounds.iter().any(|foreground| {
                        [foreground.preferred, foreground.alternative, 0, WHITE]
                            .into_iter()
                            .all(|color| minimum_contrast(color, composed) < foreground.role.minimum_ratio())
                    }));
                }
            }
        }
    }

    #[test]
    fn high_contrast_midtone_plate_needs_a_neutral_fallback() {
        let foregrounds = [request(WHITE, Role::HighContrastText)];
        let plate = Layer { rgb: 0x777777, alpha: 255 };
        assert!(minimum_contrast(0, BackgroundBounds::solid(plate.rgb)) < 7.0);
        assert!(minimum_contrast(WHITE, BackgroundBounds::solid(plate.rgb)) < 7.0);
        let resolved = resolve(BackgroundBounds::UNKNOWN, plate, foregrounds);
        assert!(resolved.neutral_fallback);
        assert_eq!(resolved.plate, Layer { rgb: 0, alpha: 255 });
        assert_eq!(resolved.foregrounds, [WHITE]);
        assert_passes(resolved, foregrounds);
    }

    #[test]
    fn custom_high_contrast_colors_are_preserved_when_readable() {
        let foregrounds = [request(0xffff00, Role::HighContrastText)];
        let plate = Layer { rgb: 0x000080, alpha: 255 };
        let resolved = resolve(BackgroundBounds::UNKNOWN, plate, foregrounds);
        assert_eq!(resolved.plate, plate);
        assert_eq!(resolved.foregrounds, [0xffff00]);
        assert!(!resolved.neutral_fallback);
        assert_passes(resolved, foregrounds);
    }

    #[test]
    fn empty_requests_leave_the_plate_unchanged() {
        let plate = Layer { rgb: 0x123456, alpha: 0 };
        let resolved = resolve(BackgroundBounds::UNKNOWN, plate, []);
        assert_eq!(resolved.plate, plate);
        assert!(!resolved.neutral_fallback);
    }
}
