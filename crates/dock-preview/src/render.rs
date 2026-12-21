use crate::{
    foreground::Foreground,
    scene::{Scene, HEIGHT, WIDTH},
};
use harbor_dock_optics::{Mode, Optics};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    Harbor,
    Grid,
}
const ART: &[u8; 1290 * 390 * 3] = include_bytes!("../assets/harbor.bgr");
pub fn wh(dpi: u32) -> [usize; 2] {
    [WIDTH, HEIGHT].map(|v| (v * dpi as usize + 48) / 96)
}
pub(crate) fn backdrop(dpi: u32, which: Backdrop) -> Vec<u32> {
    let [w, h] = wh(dpi);
    let mut v = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let color = match which {
                Backdrop::Harbor => {
                    let sx = ((x as f32 + 0.5) * 1290. / w as f32 - 0.5).clamp(0., 1289.);
                    let sy = ((y as f32 + 0.5) * 390. / h as f32 - 0.5).clamp(0., 389.);
                    let a = sx as usize;
                    let b = sy as usize;
                    let fx = sx - a as f32;
                    let fy = sy - b as f32;
                    let mut c = [255; 4];
                    for (i, ch) in c[..3].iter_mut().enumerate() {
                        let at = |x: usize, y: usize| ART[(y * 1290 + x) * 3 + i] as f32;
                        let u = a.saturating_add(1).min(1289);
                        let z = (b + 1).min(389);
                        let top = at(a, b) * (1. - fx) + at(u, b) * fx;
                        let bot = at(a, z) * (1. - fx) + at(u, z) * fx;
                        *ch = (top * (1. - fy) + bot * fy).round() as u8;
                    }
                    u32::from_le_bytes(c)
                }
                Backdrop::Grid => {
                    let x = x * 96 / dpi as usize;
                    let y = y * 96 / dpi as usize;
                    if x % 36 < 2 || y % 36 < 2 {
                        0xffe7cb91
                    } else if (x / 36 + y / 36) % 2 == 0 {
                        0xff477795
                    } else {
                        0xff253f58
                    }
                }
            };
            v.push(color);
        }
    }
    v
}
#[derive(Clone, Copy, PartialEq)]
struct Key {
    dpi: u32,
    back: Backdrop,
    bounds: [i32; 4],
    mode: Mode,
    palette: Option<harbor_dock_theme::Palette>,
}
pub struct Renderer {
    icons: Foreground,
    optics: Result<Optics, String>,
    bg: Option<(u32, Backdrop, Vec<u32>)>,
    key: Option<Key>,
    plate: Vec<u32>,
    palette: Option<harbor_dock_theme::Palette>,
}
impl Renderer {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            icons: Foreground::new()?,
            optics: Optics::new(),
            bg: None,
            key: None,
            plate: Vec::new(),
            palette: None,
        })
    }
    pub fn palette(&mut self, palette: Option<harbor_dock_theme::Palette>) {
        self.palette = palette;
    }
    pub fn selection(&mut self, selected: Option<usize>) {
        self.icons.indicator = selected;
    }
    pub fn frame(
        &mut self,
        s: &Scene,
        dpi: u32,
        mode: Mode,
        back: Backdrop,
        reflection: bool,
        icons: bool,
    ) -> Result<Vec<u32>, String> {
        if !(48..=384).contains(&dpi) {
            return Err("渲染 DPI 超出 48–384".into());
        }
        let surf = s.surface(dpi);
        let key = Key {
            dpi,
            back,
            bounds: surf.bounds,
            mode,
            palette: self.palette,
        };
        let size = wh(dpi);
        if self.key != Some(key) {
            if !matches!(&self.bg,Some((d,b,_)) if *d==dpi&&*b==back) {
                self.bg = Some((dpi, back, backdrop(dpi, back)));
            }
            let bg = &self.bg.as_ref().unwrap().2;
            self.plate = if mode == Mode::Transparent {
                bg.clone()
            } else {
                self.optics.as_mut().map_err(|e| e.clone())?.render(
                    bg,
                    size,
                    surf.bounds,
                    dpi,
                    mode,
                )?
            };
            if let Some(palette) = self.palette {
                palette.overlay_plate(
                    &mut self.plate,
                    size,
                    surf.bounds,
                    surf.radius_dip * dpi as f32 / 96.,
                    mode == Mode::Transparent,
                );
            }
            if self.plate.len() != size[0] * size[1] {
                return Err("材质返回的像素尺寸不符".into());
            }
            self.key = Some(key);
        }
        let mut out = self.plate.clone();
        if icons {
            body(
                &mut out,
                size,
                surf.bounds,
                surf.radius_dip * dpi as f32 / 96.,
            );
            self.icons
                .paint(&mut out, size, dpi, &s.slots, reflection)?;
            self.icons.paint_pins(&mut out, size, dpi, s, reflection);
        }
        Ok(out)
    }
}
// Lume's separate icon layer carries exactly 1/255 white inside its hit body.
fn body(p: &mut [u32], [w, h]: [usize; 2], [l, t, r, b]: [i32; 4], rad: f32) {
    let cx = (l + r) as f32 * 0.5;
    let cy = (t + b) as f32 * 0.5;
    let ax = (r - l) as f32 * 0.5 - rad;
    let ay = (b - t) as f32 * 0.5 - rad;
    for y in t.max(0)..b.min(h as i32) {
        for x in l.max(0)..r.min(w as i32) {
            let dx = ((x as f32 + 0.5 - cx).abs() - ax).max(0.);
            let dy = ((y as f32 + 0.5 - cy).abs() - ay).max(0.);
            if dx * dx + dy * dy > rad * rad {
                continue;
            }
            let pix = &mut p[y as usize * w + x as usize];
            *pix = u32::from_le_bytes(pix.to_le_bytes().map(|a| a + u8::from(a < 128)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparency_body_alters_at_most_one_level_and_only_inside() {
        let mut p = vec![0xff101010; 100 * 80];
        let orig = p.clone();
        body(&mut p, [100, 80], [10, 10, 90, 70], 12.);
        assert_eq!(p[10 * 100 + 10], orig[0]);
        assert_eq!(p[30 * 100 + 40], 0xff111111);
        assert_eq!(p[79 * 100 + 89], orig[0]);
    }
    #[test]
    fn two_synthetic_backdrops_have_distinct_texture_and_exact_dimensions() {
        let a = backdrop(96, Backdrop::Harbor);
        let b = backdrop(96, Backdrop::Grid);
        assert_eq!(a.len(), 860 * 260);
        assert_eq!(a.len(), b.len());
        assert_eq!(b[0], 0xffe7cb91);
        assert_ne!(a, b);
        assert!(a.iter().all(|x| x >> 24 == 255));
    }
}
