use super::{lighten_rgb, Frame, Phase, HEIGHT, MINT, PAD_TOP, PAD_X, PULSE_SECONDS, RADIUS, WIDTH};
use std::{f32::consts::PI, sync::LazyLock};

const STRAIGHT: f32 = WIDTH - HEIGHT;
const ARC: f32 = PI * RADIUS;
const LENGTH: f32 = 2.0 * (STRAIGHT + ARC);
const TURN_SECONDS: f32 = 3.6;
const RESOLUTION: usize = 2048;
const STOPS: [(u32, f32); 16] = [
    (0x20DDFF, 0.62), (0x1FF8CC, 0.79), (0x54FF9C, 0.94), (0xDBFFF1, 1.0),
    (0x39FFBF, 0.76), (0x11B6B6, 0.19), (0x2986BD, 0.04), (0x4776FF, 0.35),
    (0x8F65FF, 0.72), (0xD494FF, 0.82), (0x799FFF, 0.88), (0x90F8FF, 0.98),
    (0x20D8FF, 0.73), (0x148CCC, 0.26), (0x109B95, 0.06), (0x21E6AD, 0.36),
];

type Pixel = [u8; 4];

fn mix(from: Pixel, to: Pixel, amount: f32) -> Pixel {
    std::array::from_fn(|channel| {
        let start = from[channel] as f32;
        (start + (to[channel] as f32 - start) * amount + 0.5) as u8
    })
}

#[derive(Clone, Copy)]
struct Light {
    color: Pixel,
    energy: f32,
}

impl Light {
    fn new((rgb, energy): (u32, f32)) -> Self {
        Self { color: (rgb | 0xFF000000).to_le_bytes(), energy }
    }

    fn toward(self, other: Self, amount: f32) -> Self {
        Self {
            color: mix(self.color, other.color, amount),
            energy: self.energy + (other.energy - self.energy) * amount,
        }
    }
}

static SPECTRUM: LazyLock<Vec<Light>> = LazyLock::new(|| {
    let lights = STOPS.map(Light::new);
    (0..RESOLUTION).map(|index| {
        let offset = index as f32 * lights.len() as f32 / RESOLUTION as f32;
        let left = offset as usize;
        let fraction = offset.fract();
        let eased = fraction * fraction * (3.0 - 2.0 * fraction);
        lights[left].toward(lights[(left + 1) % lights.len()], eased)
    }).collect()
});

fn distance_along(across: f32, down: f32) -> f32 {
    if across < 0.0 {
        2.0 * STRAIGHT + ARC + RADIUS * (-across).atan2(down)
    } else if across > STRAIGHT {
        STRAIGHT + RADIUS * (across - STRAIGHT).atan2(-down)
    } else if down > 0.0 {
        2.0 * STRAIGHT + ARC - across
    } else {
        across
    }
}

struct EdgePixel {
    index: usize,
    position: usize,
    original: Pixel,
    dim: f32,
    gain: f32,
}

#[derive(Default)]
pub(super) struct Ribbon {
    scale: f32,
    edge: Vec<EdgePixel>,
    offset: usize,
}

impl Ribbon {
    fn map_edge(&mut self, width: usize, height: usize, scale: f32) {
        self.scale = scale;
        self.edge.clear();
        for row in 0..height {
            let down = (row as f32 + 0.5) / scale - PAD_TOP - RADIUS;
            for column in 0..width {
                let across = (column as f32 + 0.5) / scale - PAD_X - RADIUS;
                let side = across - across.clamp(0.0, STRAIGHT);
                let distance = side.hypot(down) - RADIUS;
                if !(-11.0..6.0).contains(&distance) {
                    continue;
                }
                let position = distance_along(across, down) * RESOLUTION as f32 / LENGTH;
                let coverage = |radius: f32| ((radius - distance.abs()) * scale + 0.5).clamp(0.0, 1.0);
                let spread = if distance > 0.0 { 2.0 } else { 3.5 };
                let glow = (-0.5 * (distance / spread).powi(2)).exp();
                let dim = 0.74 * coverage(0.83) + 0.09 * glow;
                let core = coverage(1.35);
                let bright = core + (1.0 - core) * glow * 0.57;
                self.edge.push(EdgePixel {
                    index: row * width + column,
                    position: position.round() as usize,
                    original: [0; 4],
                    dim,
                    gain: bright - dim,
                });
            }
        }
    }

    pub(super) fn paint(&mut self, pixels: &mut [Pixel], width: usize, scale: f32, frame: &Frame<'_>, redraw: bool) {
        if self.scale != scale {
            self.map_edge(width, pixels.len() / width, scale);
        }
        let ready = frame.card.phase == Phase::Ready;
        if !ready {
            let elapsed = if frame.reduced { 0.0 } else { frame.seconds };
            self.offset = ((elapsed / TURN_SECONDS).fract() * RESOLUTION as f32).round() as usize;
        }
        let progress = if !ready { 0.0 } else if frame.reduced { 1.0 } else { (frame.seconds / PULSE_SECONDS).min(1.0) };
        let flash = (PI * progress.sqrt()).sin().max(0.0);
        let mint = Light::new((lighten_rgb(MINT, 0.85 * flash), 0.17 + 0.83 * flash));
        let settle = (4.0 * progress).min(1.0);
        let palette = &*SPECTRUM;
        for sample in &mut self.edge {
            let pixel = &mut pixels[sample.index];
            if redraw {
                sample.original = *pixel;
            }
            let tint = if settle >= 1.0 {
                mint
            } else {
                let light = palette[(sample.position + RESOLUTION - self.offset) % RESOLUTION];
                if ready { light.toward(mint, settle) } else { light }
            };
            *pixel = mix(sample.original, tint.color, sample.dim + sample.gain * tint.energy);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Card, Language, SURFACE_HEIGHT, SURFACE_WIDTH};

    #[test]
    fn both_curves_follow_the_straights_at_constant_arc_speed() {
        for step in 0..=200 {
            let portion = step as f32 / 200.0;
            let (sine, cosine) = (PI * portion).sin_cos();
            let across = RADIUS * sine.max(0.0);
            let down = RADIUS * cosine;
            let right = distance_along(STRAIGHT + across, -down);
            let left = distance_along(-across, down);
            assert!((right - STRAIGHT - ARC * portion).abs() < 0.001);
            let error = (left - 2.0 * STRAIGHT - ARC - ARC * portion).abs();
            assert!(error.min((error - LENGTH).abs()) < 0.001);
        }
        assert_eq!(distance_along(0.0, -RADIUS), 0.0);
    }

    #[test]
    fn ribbon_is_continuous_across_dpi_and_never_accumulates_glow() {
        let mut ribbon = Ribbon::default();
        let card = Card { version: "2.0".into(), phase: Phase::Verifying };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let width = (SURFACE_WIDTH * scale).ceil() as usize;
            let mut pixels = vec![[0; 4]; width * (SURFACE_HEIGHT * scale).ceil() as usize];
            let mut frame = Frame {
                card: &card, language: Language::SimplifiedChinese, seconds: 0.0,
                reduced: false, hover: None, pressed: None,
            };
            ribbon.paint(&mut pixels, width, scale, &frame, true);
            let original = pixels.clone();
            for row in [PAD_TOP, PAD_TOP + HEIGHT] {
                let start = (row * scale) as usize * width + ((PAD_X + RADIUS) * scale).ceil() as usize;
                let track = &pixels[start..start + (STRAIGHT * scale) as usize];
                assert!(track.iter().all(|pixel| pixel[3] >= 165));
                assert!(track.windows(2).all(|pair| pair[0].iter().zip(pair[1]).all(|(first, second)| first.abs_diff(second) < 12)));
            }
            assert!(pixels.iter().all(|pixel| pixel[..3].iter().all(|channel| *channel <= pixel[3])));
            frame.seconds = 0.4;
            ribbon.paint(&mut pixels, width, scale, &frame, false);
            assert!(pixels != original);
            frame.seconds = TURN_SECONDS;
            ribbon.paint(&mut pixels, width, scale, &frame, false);
            assert!(pixels == original);
            frame.reduced = true;
            frame.seconds = 13.8;
            ribbon.paint(&mut pixels, width, scale, &frame, false);
            assert!(pixels == original);
        }
    }
}
