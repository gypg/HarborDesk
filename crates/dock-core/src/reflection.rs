//! Lume 1.1.6 `MakeDockReflection` on premultiplied BGRA pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

pub fn reflect(w: usize, h: usize, pixels: &[u32], ratio: i32, edge: Edge) -> Option<Vec<u32>> {
    if ratio <= 0 || w == 0 || h == 0 || w.checked_mul(h)? != pixels.len() {
        return None;
    }
    let across = matches!(edge, Edge::Left | Edge::Right);
    let reverse = matches!(edge, Edge::Top | Edge::Left);
    let (extent, span) = if across { (w, h) } else { (h, w) };
    let rows = ((extent as f64 * (ratio.min(100) as f64 / 100.)).round() as usize).clamp(1, extent);
    let mut out = vec![0; pixels.len()];
    let index = |d: usize, pos: usize| if across { pos * w + d } else { d * w + pos };
    for y in 0..rows {
        let t = y as f32 / (rows - 1).max(1) as f32;
        let opacity = 1. - t * t * (3. - 2. * t);
        let (src, dst) = if reverse {
            (y, extent - 1 - y)
        } else {
            (extent - 1 - y, y)
        };
        for pos in 0..span {
            out[index(dst, pos)] = u32::from_le_bytes(
                pixels[index(src, pos)]
                    .to_le_bytes()
                    .map(|c| (c as f32 * opacity).round() as u8),
            );
        }
    }
    Some(out)
}
