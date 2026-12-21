//! D03: the fixed seven-slot Dock foreground.
//!
//! Pixels are top-down premultiplied BGRA, matching the preview renderer. Image
//! scaling and reflection are cached so a motion frame only composites pixels.

use harbor_dock_core::{reflection, Rect};
use std::collections::{HashMap, VecDeque};

pub(crate) const LUME_BGRA: &[u8; 256 * 256 * 4] = include_bytes!("../assets/lume.bgra");
pub(crate) const EDGE_BGRA: &[u8; 128 * 128 * 4] = include_bytes!("../assets/edge.bgra");
pub(crate) const MUSIC_BGRA: &[u8; 256 * 256 * 4] = include_bytes!("../assets/music.bgra");
const BASELINE: f32 = 151.0;
const MIRROR_TOP: f32 = 152.0;
const MAX_SCALED_IMAGES: usize = 48;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum ImageKind {
    Lume,
    Edge,
    Music,
}
impl ImageKind {
    fn index(self) -> usize {
        match self {
            Self::Lume => 0,
            Self::Edge => 1,
            Self::Music => 2,
        }
    }
    fn source_size(self) -> usize {
        if self == Self::Edge {
            128
        } else {
            256
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct CacheKey {
    kind: ImageKind,
    width: usize,
    height: usize,
    reflected: bool,
}

pub struct Foreground {
    pub indicator: Option<usize>,
    assets: [Vec<u32>; 3],
    mirrors: [Vec<u32>; 3],
    scaled: HashMap<CacheKey, Vec<u32>>,
    scaled_order: VecDeque<CacheKey>,
    pins: VecDeque<((u64, usize, usize, bool), Vec<u32>)>,
}

impl Foreground {
    pub fn new() -> Result<Self, String> {
        let assets = [
            decode(LUME_BGRA, 256, "Lume")?,
            decode(EDGE_BGRA, 128, "Edge")?,
            decode(MUSIC_BGRA, 256, "音乐")?,
        ];
        // Match the upstream call order: Mirror(bitmap) operates on the
        // original bitmap; ImageBitmap then scales that full-size reflection.
        let mirrors = [
            mirror_asset(&assets[0], 256, "Lume")?,
            mirror_asset(&assets[1], 128, "Edge")?,
            mirror_asset(&assets[2], 256, "音乐")?,
        ];
        Ok(Self {
            indicator: Some(2), // reference export fixture
            assets,
            mirrors,
            scaled: HashMap::new(),
            scaled_order: VecDeque::new(),
            pins: VecDeque::new(),
        })
    }

    pub fn paint(
        &mut self,
        pixels: &mut [u32],
        wh: [usize; 2],
        dpi: u32,
        slots: &[Rect],
        reflection: bool,
    ) -> Result<(), String> {
        let [width, height] = wh;
        if width == 0 || height == 0 || pixels.len() != width.saturating_mul(height) {
            return Err("前景像素尺寸不符".into());
        }
        if dpi == 0 {
            return Err("前景 DPI 不能为零".into());
        }
        let scale = dpi as f32 / 96.0;

        self.image(pixels, wh, dpi, slots[1], ImageKind::Lume);
        self.image(pixels, wh, dpi, slots[2], ImageKind::Edge);
        self.image(pixels, wh, dpi, slots[3], ImageKind::Music);
        if reflection {
            self.draw_reflection(pixels, wh, dpi, slots[1], ImageKind::Lume);
            self.draw_reflection(pixels, wh, dpi, slots[2], ImageKind::Edge);
            self.draw_reflection(pixels, wh, dpi, slots[3], ImageKind::Music);
        }

        let separator = slots[4];
        let center = (separator.x + 0.5) * scale;
        raster(
            pixels,
            wh,
            [
                center - scale,
                separator.y * scale,
                center + scale,
                (separator.y + separator.height) * scale,
            ],
            [255, 255, 255],
            0.70,
            |x, y| {
                x >= center - scale
                    && x <= center + scale
                    && y >= separator.y * scale
                    && y <= (separator.y + separator.height) * scale
            },
        );
        draw_start(pixels, wh, slots[0], scale);
        draw_launchpad(pixels, wh, slots[5], scale);
        draw_control_center(pixels, wh, slots[6], scale);

        let Some(edge) = self.indicator.and_then(|i| slots.get(i)) else {
            return Ok(());
        };
        let dot = Rect {
            x: edge.x + edge.width * 0.5 - 2.0,
            y: BASELINE + 6.0,
            width: 4.0,
            height: 4.0,
        };
        let bounds = rect_px(dot, scale);
        raster(pixels, wh, bounds, [255, 255, 255], 0.85, |x, y| {
            rounded_contains(x, y, bounds, 2.0 * scale)
        });
        Ok(())
    }

    fn image(&mut self, pixels: &mut [u32], wh: [usize; 2], dpi: u32, rect: Rect, kind: ImageKind) {
        let Some((x, y, width, height)) = image_rect(rect, dpi, wh) else {
            return;
        };
        composite(
            pixels,
            wh,
            self.scaled(kind, width, height, false),
            width,
            height,
            x,
            y,
            1.0,
        );
    }
    fn draw_reflection(
        &mut self,
        pixels: &mut [u32],
        wh: [usize; 2],
        dpi: u32,
        rect: Rect,
        kind: ImageKind,
    ) {
        let Some((x, _, width, height)) = image_rect(rect, dpi, wh) else {
            return;
        };
        let y = (MIRROR_TOP * dpi as f32 / 96.0).round() as i32;
        composite(
            pixels,
            wh,
            self.scaled(kind, width, height, true),
            width,
            height,
            x,
            y,
            0.5,
        );
    }
    pub fn paint_pins(
        &mut self,
        pixels: &mut [u32],
        wh: [usize; 2],
        dpi: u32,
        scene: &crate::scene::Scene,
        mirror: bool,
    ) {
        for i in 7..scene.slots.len() {
            let Some(a) = scene.pin_art(i) else { continue };
            let Some((x, y, w, h)) = image_rect(scene.slots[i], dpi, wh) else {
                continue;
            };
            for refl in [false, true] {
                if refl && !mirror {
                    continue;
                }
                let key = (a.generation(), w, h, refl);
                let idx = if let Some(j) = self.pins.iter().position(|(k, _)| *k == key) {
                    j
                } else {
                    if self.pins.len() >= MAX_SCALED_IMAGES {
                        self.pins.pop_front();
                    }
                    self.pins.push_back((
                        key,
                        scale_image(
                            if refl { a.mirror() } else { a.pixels() },
                            crate::pin_art::SIDE,
                            w,
                            h,
                        ),
                    ));
                    self.pins.len() - 1
                };
                composite(
                    pixels,
                    wh,
                    &self.pins[idx].1,
                    w,
                    h,
                    x,
                    if refl {
                        (MIRROR_TOP * dpi as f32 / 96.).round() as i32
                    } else {
                        y
                    },
                    if refl { 0.5 } else { 1. },
                );
            }
        }
        if let Some(x) = scene.drag_marker {
            let sc = dpi as f32 / 96.;
            let cx = x * sc;
            let y0 = (72. * sc) as usize;
            let y1 = ((153. * sc) as usize).min(wh[1]);
            let span = (y1.saturating_sub(y0)).max(1) as f32;
            let half_w = (3.4 * sc).ceil() as i32;
            let center_i = cx.round() as i32;
            for yy in y0..y1 {
                let v = (yy - y0) as f32 / span;
                let v_fade = (v * 5.0).min(1.0) * ((1.0 - v) * 5.0).min(1.0);
                for xx in (center_i - half_w).max(0)..=(center_i + half_w).min(wh[0] as i32 - 1) {
                    let dist = (xx as f32 - cx).abs() / sc;
                    let core = (1.0 - (dist / 1.35)).clamp(0.0, 1.0);
                    let glow = (1.0 - (dist / 3.4)).clamp(0.0, 1.0).powi(2) * 0.45;
                    let a = ((core * 0.96 + glow) * v_fade).clamp(0.0, 1.0);
                    if a <= 0.01 {
                        continue;
                    }
                    let dst = pixels[yy * wh[0] + xx as usize];
                    let da = ((dst >> 24) & 0xff) as f32 / 255.0;
                    let dr = ((dst >> 16) & 0xff) as f32 / 255.0;
                    let dg = ((dst >> 8) & 0xff) as f32 / 255.0;
                    let db = (dst & 0xff) as f32 / 255.0;
                    // Bright sky-cyan luminous indicator blended in premultiplied BGRA
                    let sr = (0.56 + 0.40 * core) * a;
                    let sg = (0.86 + 0.14 * core) * a;
                    let sb = 1.0 * a;
                    let inv = 1.0 - a;
                    let oa = (a + da * inv).clamp(0.0, 1.0);
                    let or = (sr + dr * inv).clamp(0.0, 1.0);
                    let og = (sg + dg * inv).clamp(0.0, 1.0);
                    let ob = (sb + db * inv).clamp(0.0, 1.0);
                    pixels[yy * wh[0] + xx as usize] = ((oa * 255.0).round() as u32) << 24
                        | ((or * 255.0).round() as u32) << 16
                        | ((og * 255.0).round() as u32) << 8
                        | ((ob * 255.0).round() as u32);
                }
            }
        }
    }
    fn scaled(&mut self, kind: ImageKind, width: usize, height: usize, reflected: bool) -> &[u32] {
        let key = CacheKey {
            kind,
            width,
            height,
            reflected,
        };
        if self.scaled.contains_key(&key) {
            self.scaled_order.retain(|cached| *cached != key);
        } else {
            if self.scaled.len() == MAX_SCALED_IMAGES {
                if let Some(expired) = self.scaled_order.pop_front() {
                    self.scaled.remove(&expired);
                }
            }
            let source = if reflected {
                &self.mirrors[kind.index()]
            } else {
                &self.assets[kind.index()]
            };
            let scaled = scale_image(source, kind.source_size(), width, height);
            self.scaled.insert(key, scaled);
        }
        self.scaled_order.push_back(key);
        self.scaled.get(&key).expect("scaled image cache inserted")
    }
}

fn decode(data: &[u8], size: usize, name: &str) -> Result<Vec<u32>, String> {
    if data.len() != size.saturating_mul(size).saturating_mul(4) {
        return Err(format!("{name} 素材尺寸不符"));
    }
    Ok(data
        .chunks_exact(4)
        .map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
        .collect())
}
fn mirror_asset(source: &[u32], size: usize, name: &str) -> Result<Vec<u32>, String> {
    reflection::reflect(size, size, source, 50, reflection::Edge::Bottom)
        .ok_or_else(|| format!("{name} 原始尺寸倒影生成失败"))
}
fn image_rect(rect: Rect, dpi: u32, wh: [usize; 2]) -> Option<(i32, i32, usize, usize)> {
    if ![rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|v| v.is_finite())
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        return None;
    }
    let scale = dpi as f32 / 96.0;
    let width = (rect.width * scale).round();
    let height = (rect.height * scale).round();
    if width < 1.0 || height < 1.0 || width > wh[0] as f32 || height > wh[1] as f32 {
        return None;
    }
    Some((
        (rect.x * scale).round() as i32,
        (rect.y * scale).round() as i32,
        width as usize,
        height as usize,
    ))
}
fn rect_px(r: Rect, scale: f32) -> [f32; 4] {
    [
        r.x * scale,
        r.y * scale,
        (r.x + r.width) * scale,
        (r.y + r.height) * scale,
    ]
}
fn scale_image(source: &[u32], side: usize, width: usize, height: usize) -> Vec<u32> {
    let mut result = vec![0; width.saturating_mul(height)];
    if side == 0 || source.len() != side * side {
        return result;
    }
    for y in 0..height {
        let sy =
            (((y as f32 + 0.5) * side as f32 / height as f32) - 0.5).clamp(0.0, (side - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(side - 1);
        let fy = sy - y0 as f32;
        for x in 0..width {
            let sx = (((x as f32 + 0.5) * side as f32 / width as f32) - 0.5)
                .clamp(0.0, (side - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(side - 1);
            let fx = sx - x0 as f32;
            let a = source[y0 * side + x0].to_le_bytes();
            let b = source[y0 * side + x1].to_le_bytes();
            let c = source[y1 * side + x0].to_le_bytes();
            let d = source[y1 * side + x1].to_le_bytes();
            let mut out = [0; 4];
            for n in 0..4 {
                out[n] = ((a[n] as f32 * (1. - fx) + b[n] as f32 * fx) * (1. - fy)
                    + (c[n] as f32 * (1. - fx) + d[n] as f32 * fx) * fy)
                    .round() as u8;
            }
            result[y * width + x] = u32::from_le_bytes(out);
        }
    }
    result
}

fn composite(
    destination: &mut [u32],
    [destination_width, destination_height]: [usize; 2],
    source: &[u32],
    source_width: usize,
    source_height: usize,
    left: i32,
    top: i32,
    opacity: f32,
) {
    if source_width == 0 || source_height == 0 {
        return;
    }
    let x0 = left.max(0) as usize;
    let y0 = top.max(0) as usize;
    let x1 = (left as i64 + source_width as i64).clamp(0, destination_width as i64) as usize;
    let y1 = (top as i64 + source_height as i64).clamp(0, destination_height as i64) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for y in y0..y1 {
        for x in x0..x1 {
            let sx = (x as i64 - left as i64) as usize;
            let sy = (y as i64 - top as i64) as usize;
            blend_premultiplied(
                &mut destination[y * destination_width + x],
                source[sy * source_width + sx],
                opacity,
            );
        }
    }
}

fn blend_premultiplied(destination: &mut u32, source: u32, opacity: f32) {
    let source = source.to_le_bytes();
    let destination_channels = destination.to_le_bytes();
    let alpha = (source[3] as f32 * opacity).round().clamp(0.0, 255.0);
    let remaining = 1.0 - alpha / 255.0;
    *destination = u32::from_le_bytes([
        (source[0] as f32 * opacity + destination_channels[0] as f32 * remaining).round() as u8,
        (source[1] as f32 * opacity + destination_channels[1] as f32 * remaining).round() as u8,
        (source[2] as f32 * opacity + destination_channels[2] as f32 * remaining).round() as u8,
        255,
    ]);
}

fn raster<F: Fn(f32, f32) -> bool>(
    pixels: &mut [u32],
    [width, height]: [usize; 2],
    bounds: [f32; 4],
    color: [u8; 3],
    opacity: f32,
    contains: F,
) {
    if !bounds.iter().all(|v| v.is_finite()) || !opacity.is_finite() {
        return;
    }
    let x0 = bounds[0].floor().max(0.0).min(width as f32) as usize;
    let y0 = bounds[1].floor().max(0.0).min(height as f32) as usize;
    let x1 = bounds[2].ceil().max(0.0).min(width as f32) as usize;
    let y1 = bounds[3].ceil().max(0.0).min(height as f32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for y in y0..y1 {
        for x in x0..x1 {
            let mut covered = 0u8;
            for sy in 0..4 {
                for sx in 0..4 {
                    covered += contains(
                        x as f32 + (sx as f32 + 0.5) * 0.25,
                        y as f32 + (sy as f32 + 0.5) * 0.25,
                    ) as u8;
                }
            }
            if covered != 0 {
                blend_straight(
                    &mut pixels[y * width + x],
                    color,
                    opacity.clamp(0.0, 1.0) * covered as f32 / 16.0,
                );
            }
        }
    }
}

fn blend_straight(destination: &mut u32, color: [u8; 3], opacity: f32) {
    let opacity = opacity.clamp(0.0, 1.0);
    let remaining = 1.0 - opacity;
    let old = destination.to_le_bytes();
    *destination = u32::from_le_bytes([
        (color[2] as f32 * opacity + old[0] as f32 * remaining).round() as u8,
        (color[1] as f32 * opacity + old[1] as f32 * remaining).round() as u8,
        (color[0] as f32 * opacity + old[2] as f32 * remaining).round() as u8,
        255,
    ]);
}

fn rounded_contains(x: f32, y: f32, rect: [f32; 4], radius: f32) -> bool {
    let width = (rect[2] - rect[0]).max(0.0);
    let height = (rect[3] - rect[1]).max(0.0);
    let radius = radius.clamp(0.0, width.min(height) * 0.5);
    let qx = (x - (rect[0] + rect[2]) * 0.5).abs() - width * 0.5 + radius;
    let qy = (y - (rect[1] + rect[3]) * 0.5).abs() - height * 0.5 + radius;
    qx.max(qy).min(0.0) + qx.max(0.0).hypot(qy.max(0.0)) <= radius
}

fn ellipse_contains(x: f32, y: f32, rect: [f32; 4]) -> bool {
    let rx = (rect[2] - rect[0]) * 0.5;
    let ry = (rect[3] - rect[1]) * 0.5;
    if rx <= 0.0 || ry <= 0.0 {
        return false;
    }
    let dx = (x - (rect[0] + rect[2]) * 0.5) / rx;
    let dy = (y - (rect[1] + rect[3]) * 0.5) / ry;
    dx * dx + dy * dy <= 1.0
}

fn draw_start(pixels: &mut [u32], wh: [usize; 2], r: Rect, scale: f32) {
    const COLORS: [[u8; 3]; 4] = [
        [0x32, 0xb9, 0xf4],
        [0x16, 0x9d, 0xe8],
        [0x16, 0x8e, 0xe0],
        [0x08, 0x78, 0xd5],
    ];
    let tile = r.width * 0.374;
    let gap = r.width * 0.035;
    let inset = (r.width - 2.0 * tile - gap) * 0.5;
    for row in 0..2 {
        for column in 0..2 {
            let x = r.x + inset + column as f32 * (tile + gap);
            let y = r.y + inset + row as f32 * (tile + gap);
            let tile_rect = [x * scale, y * scale, (x + tile) * scale, (y + tile) * scale];
            raster(
                pixels,
                wh,
                tile_rect,
                COLORS[row * 2 + column],
                1.0,
                |sx, sy| {
                    sx >= tile_rect[0]
                        && sx <= tile_rect[2]
                        && sy >= tile_rect[1]
                        && sy <= tile_rect[3]
                },
            );
        }
    }
}

fn draw_launchpad(pixels: &mut [u32], wh: [usize; 2], r: Rect, scale: f32) {
    let cell = r.width * 0.2;
    let gap = (r.width - 3.0 * cell) / 4.0;
    for row in 0..3 {
        for column in 0..3 {
            let x = r.x + gap + column as f32 * (cell + gap);
            let y = r.y + gap + row as f32 * (cell + gap);
            let bounds = [x * scale, y * scale, (x + cell) * scale, (y + cell) * scale];
            raster(pixels, wh, bounds, [255; 3], 0.92, |sx, sy| {
                rounded_contains(sx, sy, bounds, cell * 0.3 * scale)
            });
        }
    }
}

fn draw_control_center(pixels: &mut [u32], wh: [usize; 2], r: Rect, scale: f32) {
    let track_width = r.width * 0.74;
    let track = r.width * 0.23;
    let x = r.x + (r.width - track_width) * 0.5;
    let knob = track * 0.72;
    let inset = (track - knob) * 0.5;
    for (top, knob_x) in [
        (r.y + r.height * 0.20, x + inset),
        (r.y + r.height * 0.57, x + track_width - track + inset),
    ] {
        let rail = [
            x * scale,
            top * scale,
            (x + track_width) * scale,
            (top + track) * scale,
        ];
        raster(pixels, wh, rail, [255; 3], 0.92, |sx, sy| {
            rounded_contains(sx, sy, rail, track * scale * 0.5)
        });
        let knob_bounds = [
            knob_x * scale,
            (top + inset) * scale,
            (knob_x + knob) * scale,
            (top + inset + knob) * scale,
        ];
        raster(
            pixels,
            wh,
            knob_bounds,
            [0x1b, 0x1c, 0x20],
            0.85,
            |sx, sy| ellipse_contains(sx, sy, knob_bounds),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots() -> [Rect; 7] {
        [
            Rect {
                x: 225.5,
                y: 93.0,
                width: 58.0,
                height: 58.0,
            },
            Rect {
                x: 293.5,
                y: 93.0,
                width: 58.0,
                height: 58.0,
            },
            Rect {
                x: 361.5,
                y: 93.0,
                width: 58.0,
                height: 58.0,
            },
            Rect {
                x: 429.5,
                y: 93.0,
                width: 58.0,
                height: 58.0,
            },
            Rect {
                x: 497.5,
                y: 84.0,
                width: 1.0,
                height: 76.0,
            },
            Rect {
                x: 507.5,
                y: 93.0,
                width: 58.0,
                height: 58.0,
            },
            Rect {
                x: 575.5,
                y: 93.0,
                width: 58.0,
                height: 58.0,
            },
        ]
    }

    fn paint(reflection: bool) -> Vec<u32> {
        let mut pixels = vec![0xff20_3040; 860 * 260];
        Foreground::new()
            .unwrap()
            .paint(&mut pixels, [860, 260], 96, &slots(), reflection)
            .unwrap();
        pixels
    }

    #[test]
    fn assets_are_valid_premultiplied_top_down_bgra_with_transparency() {
        let renderer = Foreground::new().unwrap();
        for (name, asset, size) in [
            ("Lume", &renderer.assets[0], 256),
            ("Edge", &renderer.assets[1], 128),
            ("Music", &renderer.assets[2], 256),
        ] {
            assert_eq!(asset.len(), size * size, "{name} dimensions");
            assert!(
                asset.iter().any(|pixel| pixel >> 24 == 0),
                "{name} transparency"
            );
            assert!(
                asset.iter().any(|pixel| pixel >> 24 == 255),
                "{name} opaque artwork"
            );
            assert!(
                asset.iter().all(|pixel| {
                    let [b, g, r, a] = pixel.to_le_bytes();
                    b <= a && g <= a && r <= a
                }),
                "{name} premultiplied channels"
            );
        }
    }

    #[test]
    fn paints_three_distinct_icons_and_edge_running_dot_over_opaque_body() {
        let pixels = paint(false);
        for icon in [1usize, 2, 3] {
            let r = slots()[icon];
            let left = r.x.floor() as usize;
            let top = r.y.floor() as usize;
            let right = (r.x + r.width).ceil() as usize;
            let bottom = (r.y + r.height).ceil() as usize;
            assert!(
                (top..bottom)
                    .any(|y| { (left..right).any(|x| pixels[y * 860 + x] != 0xff20_3040) }),
                "slot {icon} image"
            );
        }
        assert_ne!(pixels[158 * 860 + 391], 0xff20_3040, "running indicator");
        assert_eq!(
            pixels[151 * 860 + 390],
            0xff20_3040,
            "dot stays below icon baseline"
        );
        assert!(pixels.iter().all(|pixel| pixel >> 24 == 255));
    }

    #[test]
    fn vector_glyphs_match_their_seven_fixed_slots() {
        let pixels = paint(false);
        let r = slots()[0];
        let tile = r.width * 0.374;
        let inset = (r.width - 2.0 * tile - r.width * 0.035) * 0.5;
        let x = (r.x + inset + tile * 0.5).round() as usize;
        let y = (r.y + inset + tile * 0.5).round() as usize;
        let [b, g, red, a] = pixels[y * 860 + x].to_le_bytes();
        assert_eq!(a, 255);
        assert!(
            b > 150 && b > g && g > red,
            "four-colour Windows start glyph"
        );

        let launch = slots()[5];
        let cell = launch.width * 0.2;
        let gap = (launch.width - cell * 3.0) / 4.0;
        let x = (launch.x + gap + cell * 0.5).round() as usize;
        let y = (launch.y + gap + cell * 0.5).round() as usize;
        assert!(pixels[y * 860 + x] >> 24 == 255, "launchpad grid");

        let control = slots()[6];
        let track_width = control.width * 0.74;
        let x =
            (control.x + (control.width - track_width) * 0.5 + track_width * 0.5).round() as usize;
        let y = (control.y + control.height * 0.20 + control.width * 0.23 * 0.5).round() as usize;
        let [b, g, red, _] = pixels[y * 860 + x].to_le_bytes();
        assert!(
            red > 150 && g > 150 && b > 150,
            "control-centre slider rail"
        );
    }

    #[test]
    fn separator_is_a_two_dip_rounded_coverage_line_at_offset_half() {
        let pixels = paint(false);
        let r = slots()[4];
        let center = r.x + 0.5;
        assert_ne!(
            pixels[100 * 860 + (center - 1.0).floor() as usize],
            0xff20_3040
        );
        assert_ne!(pixels[100 * 860 + center.floor() as usize], 0xff20_3040);
        assert_eq!(
            pixels[100 * 860 + (center + 1.0).floor() as usize],
            0xff20_3040
        );
        assert_eq!(pixels[83 * 860 + center.floor() as usize], 0xff20_3040);
        assert_ne!(pixels[84 * 860 + center.floor() as usize], 0xff20_3040);
        assert_eq!(pixels[160 * 860 + center.floor() as usize], 0xff20_3040);
    }

    #[test]
    fn images_reflect_down_from_152_dips_and_caches_survive_frames() {
        let mut renderer = Foreground::new().unwrap();
        let mut frame = vec![0xff20_3040; 860 * 260];
        renderer
            .paint(&mut frame, [860, 260], 96, &slots(), true)
            .unwrap();
        let key = CacheKey {
            kind: ImageKind::Edge,
            width: 58,
            height: 58,
            reflected: true,
        };
        let expected = scale_image(&renderer.mirrors[ImageKind::Edge.index()], 128, 58, 58);
        assert!(renderer.scaled[&key].iter().all(|pixel| {
            let [b, g, r, a] = pixel.to_le_bytes();
            b <= a && g <= a && r <= a
        }));
        assert_eq!(
            renderer.scaled[&key], expected,
            "mirror the original BGRA before scaling"
        );
        assert_eq!(
            renderer.scaled[&key][57 * 58] >> 24,
            0,
            "reflection reverses the transparent source bottom"
        );
        assert!(
            renderer.scaled[&key].iter().any(|pixel| pixel >> 24 != 0),
            "Edge reflection preserves antialiased icon pixels"
        );
        assert_eq!(
            renderer.scaled[&key][29 * 58] >> 24,
            0,
            "reflection ends halfway down"
        );
        let resized_first = scale_image(&renderer.assets[ImageKind::Edge.index()], 128, 58, 58);
        let resized_first =
            reflection::reflect(58, 58, &resized_first, 50, reflection::Edge::Bottom).unwrap();
        assert_ne!(
            renderer.scaled[&key], resized_first,
            "D01 is applied before target-size interpolation"
        );
        assert_eq!(
            frame[152 * 860 + 391],
            0xff20_3040,
            "transparent icon bottom leaves the mirror's first row untouched"
        );
        assert!(
            (152..181).any(|y| (361..420).any(|x| frame[y * 860 + x] != 0xff20_3040)),
            "mirror paints the Edge reflection from 152 DIPs"
        );
        let scaled = renderer.scaled.len();
        renderer
            .paint(&mut frame, [860, 260], 96, &slots(), true)
            .unwrap();
        assert_eq!(renderer.scaled.len(), scaled);
        assert_eq!(renderer.scaled_order.len(), scaled);
        let without = paint(false);
        assert_eq!(
            without[152 * 860 + 391],
            0xff20_3040,
            "disabled reflection leaves the frame untouched"
        );
    }

    #[test]
    fn supports_dpi_scaling_and_rejects_invalid_surface_arguments() {
        let mut pixels = vec![0xff20_3040; 1290 * 390];
        Foreground::new()
            .unwrap()
            .paint(&mut pixels, [1290, 390], 144, &slots(), true)
            .unwrap();
        assert!(pixels.iter().all(|pixel| pixel >> 24 == 255));
        let mut renderer = Foreground::new().unwrap();
        assert!(renderer
            .paint(&mut pixels, [1290, 390], 0, &slots(), false)
            .is_err());
        assert!(renderer
            .paint(&mut pixels, [8, 8], 96, &slots(), false)
            .is_err());
        assert_eq!(scale_image(&[0xff12_3456], 1, 0, 3), Vec::<u32>::new());
    }

    #[test]
    fn scaled_image_cache_stays_bounded_and_evicts_least_recently_used_sizes() {
        let mut renderer = Foreground::new().unwrap();
        for side in 1..=MAX_SCALED_IMAGES {
            renderer.scaled(ImageKind::Lume, side, side, false);
            assert!(renderer.scaled.len() <= MAX_SCALED_IMAGES);
            assert_eq!(renderer.scaled.len(), renderer.scaled_order.len());
        }
        renderer.scaled(ImageKind::Lume, 1, 1, false);
        for side in MAX_SCALED_IMAGES + 1..=MAX_SCALED_IMAGES + 8 {
            renderer.scaled(ImageKind::Lume, side, side, false);
        }
        let oldest = CacheKey {
            kind: ImageKind::Lume,
            width: 2,
            height: 2,
            reflected: false,
        };
        let newest = CacheKey {
            kind: ImageKind::Lume,
            width: MAX_SCALED_IMAGES + 8,
            height: MAX_SCALED_IMAGES + 8,
            reflected: false,
        };
        assert!(
            renderer.scaled.contains_key(&CacheKey {
                width: 1,
                height: 1,
                ..oldest
            }),
            "a recently used size survives cache eviction"
        );
        assert!(
            !renderer.scaled.contains_key(&oldest),
            "least-recently-used sizes are evicted"
        );
        assert!(
            renderer.scaled.contains_key(&newest),
            "the current DPI size stays cached"
        );
        assert_eq!(renderer.scaled.len(), MAX_SCALED_IMAGES);
        assert_eq!(renderer.scaled_order.len(), MAX_SCALED_IMAGES);
        let count = renderer.scaled.len();
        renderer.scaled(
            ImageKind::Lume,
            MAX_SCALED_IMAGES + 8,
            MAX_SCALED_IMAGES + 8,
            false,
        );
        assert_eq!(
            renderer.scaled.len(),
            count,
            "cache hits refresh rather than duplicate entries"
        );
    }
}
