//! Bounded CPU optics over an explicit clean background image. No screen or
//! window capture is used. Liquid refraction and frost are different filters.
use crate::{Appearance, Material};
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}
impl Image {
    pub fn new(width: usize, height: usize, pixels: Vec<u32>) -> Result<Self, String> {
        if width == 0
            || height == 0
            || width > 2048
            || height > 2048
            || width.checked_mul(height) != Some(pixels.len())
        {
            return Err("材质背景尺寸无效".into());
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }
    pub fn sample(&self, x: f64, y: f64) -> u32 {
        let x = x.clamp(0., (self.width - 1) as f64);
        let y = y.clamp(0., (self.height - 1) as f64);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - x0 as f64, y - y0 as f64);
        let mut c = 0;
        for shift in [0, 8, 16] {
            let at =
                |x: usize, y: usize| ((self.pixels[y * self.width + x] >> shift) & 255u32) as f64;
            let top = at(x0, y0) * (1. - fx) + at(x1, y0) * fx;
            let bottom = at(x0, y1) * (1. - fx) + at(x1, y1) * fx;
            c |= ((top * (1. - fy) + bottom * fy).round().clamp(0., 255.) as u32) << shift;
        }
        c
    }
}
fn mix(a: u32, b: u32, t: f64) -> u32 {
    let mut c = 0;
    for s in [0, 8, 16] {
        let v = ((a >> s) & 255) as f64 * (1. - t) + ((b >> s) & 255) as f64 * t;
        c |= (v.round().clamp(0., 255.) as u32) << s;
    }
    c
}
fn blur(input: &Image, radius: usize) -> Image {
    let mut a = input.clone();
    let mut b = input.clone();
    // Sliding sums make both passes linear even on a large material crop.
    for axis in 0..2 {
        let (lines, len) = if axis == 0 {
            (input.height, input.width)
        } else {
            (input.width, input.height)
        };
        let at = |line: usize, i: usize| {
            if axis == 0 {
                line * input.width + i
            } else {
                i * input.width + line
            }
        };
        for line in 0..lines {
            let mut sum = [0i64; 3];
            for k in -(radius as isize)..=radius as isize {
                let p = a.pixels[at(line, k.clamp(0, len as isize - 1) as usize)];
                for (j, s) in [0, 8, 16].into_iter().enumerate() {
                    sum[j] += ((p >> s) & 255) as i64;
                }
            }
            for i in 0..len {
                let mut p = 0;
                for (j, s) in [0, 8, 16].into_iter().enumerate() {
                    p |= ((sum[j] / (2 * radius + 1) as i64) as u32) << s;
                }
                b.pixels[at(line, i)] = p;
                let left = i.saturating_sub(radius);
                let right = (i + radius + 1).min(len - 1);
                for (j, s) in [0, 8, 16].into_iter().enumerate() {
                    sum[j] += ((a.pixels[at(line, right)] >> s) & 255) as i64
                        - ((a.pixels[at(line, left)] >> s) & 255) as i64;
                }
            }
        }
        std::mem::swap(&mut a, &mut b);
    }
    a
}
pub fn render(background: &Image, a: Appearance) -> Image {
    if a.material == Material::Solid {
        return Image {
            pixels: vec![a.panel_color; background.pixels.len()],
            ..background.clone()
        };
    }
    if a.material == Material::None {
        return background.clone();
    }
    let mut out = if a.material == Material::FrostedGlass {
        blur(background, 8)
    } else {
        background.clone()
    };
    if a.material == Material::LiquidGlass {
        let (w, h) = (out.width as f64, out.height as f64);
        for y in 0..out.height {
            for x in 0..out.width {
                let (nx, ny) = (
                    (x as f64 + 0.5) / w * 2. - 1.,
                    (y as f64 + 0.5) / h * 2. - 1.,
                );
                let edge = (nx.abs().max(ny.abs())).powi(5);
                let bend = 0.035 * edge;
                let (sx, sy) = (x as f64 - nx * w * bend, y as f64 - ny * h * bend);
                let r = background.sample(sx + edge * 1.8, sy) & 0xff0000;
                let g = background.sample(sx, sy) & 0xff00;
                let b = background.sample(sx - edge * 1.8, sy) & 0xff;
                let p = mix(r | g | b, 0x171e2c, 0.2);
                out.pixels[y * out.width + x] = mix(p, 0xffffff, 0.08 * edge * (1. - ny) * 0.5);
            }
        }
    } else {
        for p in &mut out.pixels {
            *p = mix(*p, 0x202630, 0.32);
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    pub fn fixture() -> Image {
        Image::new(
            64,
            48,
            (0..64 * 48)
                .map(|i| {
                    let x = i % 64;
                    let y = i / 64;
                    if (x / 4 + y / 4) % 2 == 0 {
                        0xff8030
                    } else {
                        0x1030c0
                    }
                })
                .collect(),
        )
        .unwrap()
    }
    #[test]
    fn four_materials_produce_distinct_pixels_and_solid_exact_panel_color() {
        let bg = fixture();
        let outputs = Material::ALL.map(|m| {
            render(
                &bg,
                Appearance {
                    material: m,
                    panel_color: 0x123456,
                    ..Appearance::default()
                },
            )
        });
        for i in 0..4 {
            for j in i + 1..4 {
                assert_ne!(outputs[i].pixels, outputs[j].pixels);
            }
        }
        assert!(outputs[2].pixels.iter().all(|p| *p == 0x123456));
        assert_eq!(outputs[3], bg);
    }
    #[test]
    fn frost_reduces_neighbor_contrast_and_liquid_preserves_more_detail() {
        let bg = fixture();
        let frost = render(
            &bg,
            Appearance {
                material: Material::FrostedGlass,
                ..Appearance::default()
            },
        );
        let liquid = render(&bg, Appearance::default());
        let energy = |i: &Image| {
            i.pixels
                .windows(2)
                .map(|p| ((p[0] & 255) as i64 - (p[1] & 255) as i64).abs())
                .sum::<i64>()
        };
        assert!(energy(&frost) < energy(&bg) / 3);
        assert!(energy(&liquid) > energy(&frost) * 2);
    }
    #[test]
    fn bounds_sampling_and_one_pixel_filters_are_deterministic() {
        let one = Image::new(1, 1, vec![0x224466]).unwrap();
        assert_eq!(one.sample(-1., 100.), 0x224466);
        for m in Material::ALL {
            assert_eq!(
                render(
                    &one,
                    Appearance {
                        material: m,
                        ..Appearance::default()
                    }
                )
                .pixels
                .len(),
                1
            );
        }
        assert!(Image::new(usize::MAX, 1, vec![]).is_err());
    }
}
