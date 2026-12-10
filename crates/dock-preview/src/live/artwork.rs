//! Same DIPs and premultiplied originals as the reference, sampled at subpixel positions by Direct2D.
use super::paint::{rect, Painter};
use crate::scene::Scene;
pub(super) unsafe fn dock(
    p: &Painter,
    s: &Scene,
    scale: f32,
    mirror: bool,
    selected: Option<usize>,
) {
    let sf = s.surface((scale * 96.).round() as u32);
    let [l, t, r, b] = sf.bounds.map(|x| x as f32 / scale);
    p.rounded(rect(l, t, r, b), sf.radius_dip, 0xffffff, 1. / 255.);
    for (n, i) in [1, 2, 3].into_iter().enumerate() {
        let r = s.slots[i];
        p.icon(n, rect(r.x, r.y, r.x + r.width, r.y + r.height), false);
        if mirror {
            p.icon(n, rect(r.x, 152., r.x + r.width, 152. + r.height), true);
        }
    }
    let d = s.slots[4];
    let x = d.x + 0.5;
    p.rounded(
        rect(x - 1., d.y, x + 1., d.y + d.height),
        1.,
        0xffffff,
        0.70,
    );
    let r = s.slots[0];
    let tile = r.width * 0.374;
    let gap = r.width * 0.035;
    let inset = (r.width - 2. * tile - gap) * 0.5;
    for (i, c) in [0x32b9f4, 0x169de8, 0x168ee0, 0x0878d5]
        .into_iter()
        .enumerate()
    {
        let x = r.x + inset + (i % 2) as f32 * (tile + gap);
        let y = r.y + inset + (i / 2) as f32 * (tile + gap);
        p.fill(rect(x, y, x + tile, y + tile), c, 1.);
    }
    let r = s.slots[5];
    let cell = r.width * 0.2;
    let gap = (r.width - cell * 3.) / 4.;
    for n in 0..9 {
        let x = r.x + gap + (n % 3) as f32 * (cell + gap);
        let y = r.y + gap + (n / 3) as f32 * (cell + gap);
        p.rounded(rect(x, y, x + cell, y + cell), cell * 0.3, 0xffffff, 0.92);
    }
    let r = s.slots[6];
    let w = r.width * 0.74;
    let h = r.width * 0.23;
    let x = r.x + (r.width - w) / 2.;
    let knob = h * 0.72;
    let pad = (h - knob) / 2.;
    for (y, k) in [
        (r.y + r.height * 0.2, x + pad),
        (r.y + r.height * 0.57, x + w - h + pad),
    ] {
        p.rounded(rect(x, y, x + w, y + h), h / 2., 0xffffff, 0.92);
        p.rounded(
            rect(k, y + pad, k + knob, y + pad + knob),
            knob / 2.,
            0x1b1c20,
            0.85,
        );
    }
    for i in 7..s.slots.len() {
        if let Some(art) = s.pin_art(i) {
            let r = s.slots[i];
            p.pin(
                art.generation(),
                rect(r.x, r.y, r.x + r.width, r.y + r.height),
                false,
            );
            if mirror {
                p.pin(
                    art.generation(),
                    rect(r.x, 152., r.x + r.width, 152. + r.height),
                    true,
                );
            }
        }
    }
    if let Some(x) = s.drag_marker {
        p.rounded(rect(x - 1.5, 74., x + 1.5, 151.), 1.5, 0x8de6ff, 0.96);
    }
    let Some(r) = selected.and_then(|i| s.slots.get(i)) else {
        return;
    };
    let x = r.x + r.width / 2.;
    p.rounded(rect(x - 2., 157., x + 2., 161.), 2., 0xffffff, 0.85);
}
