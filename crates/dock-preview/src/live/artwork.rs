//! Same DIPs and premultiplied originals as the reference, sampled at subpixel positions by Direct2D.
use super::paint::{rect, Painter};
use crate::{chrome::View, scene::Scene};
pub(super) unsafe fn dock(
    p: &Painter,
    v: View,
    s: &Scene,
    scale: f32,
    mirror: bool,
    macos_style: bool,
    is_light: bool,
    selected: Option<usize>,
) {
    let map = |l: f32, t: f32, r: f32, b: f32| {
        let [dl, dt, dr, db] = v.dip_rect(l, t, r, b);
        rect(dl, dt, dr, db)
    };
    let sf = s.surface((scale * 96.).round() as u32);
    let reflection = s.reflection_start();
    let [l, t, r, b] = sf.bounds.map(|x| x as f32 / scale);
    p.rounded(map(l, t, r, b), sf.radius_dip, 0xffffff, 1. / 255.);
    for (n, i) in [1, 2, 3].into_iter().enumerate() {
        let r = s.slots[i];
        let dst = map(r.x, r.y, r.x + r.width, r.y + r.height);
        if macos_style && i == 1 {
            let pad = (dst.right - dst.left) * 0.04;
            p.settings_icon(rect(dst.left + pad, dst.top + pad, dst.right - pad, dst.bottom - pad));
        } else if macos_style && i == 3 {
            let pad = (dst.right - dst.left) * 0.04;
            p.music_icon(rect(dst.left + pad, dst.top + pad, dst.right - pad, dst.bottom - pad));
        } else {
            p.icon(n, dst, None);
            if mirror {
                p.icon(
                    n,
                    map(r.x, reflection, r.x + r.width, reflection + r.height),
                    Some(v.dock_edge),
                );
            }
        }
    }
    for &id in &s.order {
        if s.is_separator(id) {
            let d = s.slots[id];
            let x = d.x + 0.5;
            if macos_style {
                let (sep_c, sep_a) = if is_light {
                    (0x1e2430, 0.22)
                } else {
                    (0xffffff, 0.28)
                };
                p.rounded(
                    map(x - 0.5, d.y, x + 0.5, d.y + d.height),
                    0.5,
                    sep_c,
                    sep_a,
                );
            } else {
                p.rounded(
                    map(x - 1., d.y, x + 1., d.y + d.height),
                    1.,
                    0xffffff,
                    0.55,
                );
            }
        }
    }
    let r = s.slots[0];
    let [sl, st, sr, sb] = v.dip_rect(r.x, r.y, r.x + r.width, r.y + r.height);
    if macos_style {
        let pad = (sr - sl) * 0.05;
        p.finder_icon(rect(sl + pad, st + pad, sr - pad, sb - pad));
    } else {
        let side = sr - sl;
        let tile = side * 0.374;
        let gap = side * 0.035;
        let inset = (side - 2. * tile - gap) * 0.5;
        for (i, c) in [0x32b9f4, 0x169de8, 0x168ee0, 0x0878d5]
            .into_iter()
            .enumerate()
        {
            let x = sl + inset + (i % 2) as f32 * (tile + gap);
            let y = st + inset + (i / 2) as f32 * (tile + gap);
            p.fill(rect(x, y, x + tile, y + tile), c, 1.);
        }
    }
    if s.order.contains(&5) {
    let r = s.slots[5];
    let [ll, lt, lr, lb] = v.dip_rect(r.x, r.y, r.x + r.width, r.y + r.height);
    if macos_style {
        let outer_side = lr - ll;
        let pad = outer_side * 0.05;
        let box_r = rect(ll + pad, lt + pad, lr - pad, lb - pad);
        let side = box_r.right - box_r.left;
        let rad = side * 0.225;
        p.rounded(
            rect(box_r.left, box_r.top + side * 0.04, box_r.right, box_r.bottom + side * 0.04),
            rad,
            0x000000,
            0.28,
        );
        p.rounded(box_r, rad, 0x353b4a, 0.96);
        p.rounded(
            rect(box_r.left + 2.0, box_r.top + 1.5, box_r.right - 2.0, box_r.top + side * 0.46),
            rad * 0.85,
            0xffffff,
            0.13,
        );
        p.rounded_stroke(
            rect(box_r.left + 0.6, box_r.top + 0.6, box_r.right - 0.6, box_r.bottom - 0.6),
            rad,
            0xffffff,
            0.30,
            1.0,
        );
        let colors = [
            0xff6b6b, 0xffb347, 0xffd93d,
            0x51cf66, 0x339af0, 0x7950f2,
            0xf06595, 0x22b8cf, 0xa78bfa,
        ];
        let inner_pad = side * 0.15;
        let usable = side - inner_pad * 2.0;
        let gap = usable * 0.10;
        let cell = (usable - gap * 2.0) / 3.0;
        for (n, &tile_c) in colors.iter().enumerate() {
            let x = box_r.left + inner_pad + (n % 3) as f32 * (cell + gap);
            let y = box_r.top + inner_pad + (n / 3) as f32 * (cell + gap);
            p.rounded(rect(x, y, x + cell, y + cell), cell * 0.28, tile_c, 0.98);
        }
    } else {
        let side = lr - ll;
        let cell = side * 0.2;
        let gap = (side - cell * 3.) / 4.;
        for n in 0..9 {
            let x = ll + gap + (n % 3) as f32 * (cell + gap);
            let y = lt + gap + (n / 3) as f32 * (cell + gap);
            p.rounded(rect(x, y, x + cell, y + cell), cell * 0.3, 0xffffff, 0.92);
        }
    }
    }
    if s.order.contains(&6) {
    let r = s.slots[6];
    let [cl, ct, cr, cb] = v.dip_rect(r.x, r.y, r.x + r.width, r.y + r.height);
    if macos_style {
        let outer_side = cr - cl;
        let outer_pad = outer_side * 0.05;
        let box_r = rect(cl + outer_pad, ct + outer_pad, cr - outer_pad, cb - outer_pad);
        let side = box_r.right - box_r.left;
        let rad = side * 0.225;
        p.rounded(
            rect(box_r.left, box_r.top + side * 0.04, box_r.right, box_r.bottom + side * 0.04),
            rad,
            0x000000,
            0.28,
        );
        p.rounded(box_r, rad, 0x2c3240, 0.96);
        p.rounded(
            rect(box_r.left + 2.0, box_r.top + 1.5, box_r.right - 2.0, box_r.top + side * 0.46),
            rad * 0.85,
            0xffffff,
            0.14,
        );
        p.rounded_stroke(
            rect(box_r.left + 0.6, box_r.top + 0.6, box_r.right - 0.6, box_r.bottom - 0.6),
            rad,
            0xffffff,
            0.30,
            1.0,
        );
        let pill_w = side * 0.66;
        let pill_h = side * 0.23;
        let px = box_r.left + (side - pill_w) * 0.5;
        let knob = pill_h * 0.74;
        let kpad = (pill_h - knob) * 0.5;
        // Upper pill: frosted silver-white track with dark knob on left
        let y1 = box_r.top + side * 0.22;
        p.rounded(rect(px, y1, px + pill_w, y1 + pill_h), pill_h * 0.5, 0xf1f5f9, 0.94);
        p.rounded(
            rect(px + kpad, y1 + kpad, px + kpad + knob, y1 + kpad + knob),
            knob * 0.5,
            0x273042,
            0.94,
        );
        // Lower pill: macOS accent blue track with luminous white knob on right
        let y2 = box_r.top + side * 0.55;
        p.rounded(rect(px, y2, px + pill_w, y2 + pill_h), pill_h * 0.5, 0x0a84ff, 0.98);
        let kx2 = px + pill_w - kpad - knob;
        p.rounded(
            rect(kx2, y2 + kpad, kx2 + knob, y2 + kpad + knob),
            knob * 0.5,
            0xffffff,
            0.98,
        );
    } else {
        let cw = cr - cl;
        let ch = cb - ct;
        let w = cw * 0.74;
        let h = cw * 0.23;
        let x = cl + (cw - w) / 2.;
        let knob = h * 0.72;
        let pad = (h - knob) / 2.;
        for (y, k) in [
            (ct + ch * 0.2, x + pad),
            (ct + ch * 0.57, x + w - h + pad),
        ] {
            p.rounded(rect(x, y, x + w, y + h), h / 2., 0xffffff, 0.92);
            p.rounded(
                rect(k, y + pad, k + knob, y + pad + knob),
                knob / 2.,
                0x1b1c20,
                0.85,
            );
        }
    }
    }
    for i in 7..s.slots.len() {
        if !s.order.contains(&i) {
            continue;
        }
        if s.is_tray(i) {
            let r = s.slots[i];
            let dst = map(r.x, r.y, r.x + r.width, r.y + r.height);
            let side = (dst.right - dst.left).min(dst.bottom - dst.top);
            let pad = side * 0.06;
            let box_r = rect(dst.left + pad, dst.top + pad, dst.right - pad, dst.bottom - pad);
            let bw = box_r.right - box_r.left;
            let bh = box_r.bottom - box_r.top;
            let rad = bw * 0.24;
            let bg_rgb = if s.macos_style { 0x263142 } else { 0x1E293B };
            p.rounded(box_r, rad, bg_rgb, 0.94);
            p.rounded_stroke(box_r, rad, 0xFFFFFF, 0.24, 1.0);
            // Subtle upper highlight sheen
            p.rounded(
                rect(box_r.left + 1.5, box_r.top + 1.5, box_r.right - 1.5, box_r.top + bh * 0.44),
                rad * 0.85,
                0xFFFFFF,
                0.08,
            );
            // Crisp upward chevron (^ Windows hidden tray overflow symbol)
            let cx = (box_r.left + box_r.right) * 0.5;
            let cy = box_r.top + bh * 0.44;
            let dx = bw * 0.21;
            let dy = bh * 0.14;
            let stroke_w = (bw * 0.075).clamp(1.8, 3.0);
            p.line((cx - dx, cy + dy * 0.5), (cx, cy - dy * 0.65), stroke_w, 0xF8FAFC, 0.96);
            p.line((cx, cy - dy * 0.65), (cx + dx, cy + dy * 0.5), stroke_w, 0xF8FAFC, 0.96);
            // Three active background app indicator dots underneath
            let dot_y = box_r.top + bh * 0.72;
            let dot_r = (bw * 0.055).clamp(1.6, 2.8);
            let dot_gap = bw * 0.18;
            for (idx, col) in [(0, 0x38BDF8u32), (1, 0x34D399u32), (2, 0xFBBF24u32)] {
                let x = cx + (idx as f32 - 1.0) * dot_gap;
                p.rounded(
                    rect(x - dot_r, dot_y - dot_r, x + dot_r, dot_y + dot_r),
                    dot_r,
                    col,
                    0.95,
                );
            }
            continue;
        }
        if s.is_trash(i) {
            let r = s.slots[i];
            let dst = map(r.x, r.y, r.x + r.width, r.y + r.height);
            let pad = (dst.right - dst.left) * 0.03;
            p.trash_icon(
                rect(dst.left + pad, dst.top + pad, dst.right - pad, dst.bottom - pad),
                s.trash_count > 0,
            );
            continue;
        }
        if let Some(art) = s.pin_art(i) {
            let r = s.slots[i];
            p.pin(
                art.generation(),
                map(r.x, r.y, r.x + r.width, r.y + r.height),
                None,
            );
            if mirror {
                p.pin(
                    art.generation(),
                    map(r.x, reflection, r.x + r.width, reflection + r.height),
                    Some(v.dock_edge),
                );
            }
        }
    }
    if let Some(x) = s.drag_marker {
        p.rounded(map(x - 1.5, s.bar_top() + 2., x + 1.5, reflection - 1.), 1.5, 0x8de6ff, 0.96);
    }
    // Draw crisp running indicator dots beneath every running app icon (both pinned and live-running segments)
    let mut any_running_dot = false;
    let offset = s.indicator_offset();
    let indicator = |left, top: f32, right, bottom: f32| map(left, top + offset, right, bottom + offset);
    for &id in &s.order {
        let attention = s.needs_attention(id);
        if attention || s.launching(id) {
            let slot = s.slots[id];
            let center = slot.x + slot.width * 0.5;
            let depth = if macos_style { 166.6 } else { 159.2 };
            let half = if attention { 8.0 } else { 5.5 };
            let color = match (attention, is_light) {
                (true, true) => 0xd64509,
                (true, false) => 0xffb24a,
                (false, true) => 0x0062bc,
                (false, false) => 0x65d7ff,
            };
            p.rounded(indicator(center - half, depth - 2.3, center + half, depth + 2.3), 2.3, color, 1.0);
            any_running_dot = true;
        } else {
            let count = s.window_count(id).min(3);
            let slot = s.slots[id];
            let center = slot.x + slot.width * 0.5;
            for index in 0..count {
                let position = center + (index as f32 - (count as f32 - 1.0) * 0.5) * 6.5;
                if !macos_style {
                    p.rounded(indicator(position - 2.2, 157., position + 2.2, 161.4), 2.2, 0xffffff, 0.90);
                } else if is_light {
                    p.rounded(indicator(position - 2.4, 164.3, position + 2.4, 169.1), 2.4, 0xffffff, 0.45);
                    p.rounded(indicator(position - 1.9, 164.8, position + 1.9, 168.6), 1.9, 0x1e2430, 0.84);
                } else {
                    p.rounded(indicator(position - 2.5, 164.2, position + 2.5, 169.2), 2.5, 0x000000, 0.42);
                    p.rounded(indicator(position - 1.9, 164.8, position + 1.9, 168.6), 1.9, 0xf8fafc, 0.96);
                }
            }
            any_running_dot |= count != 0;
        }
    }
    if !any_running_dot {
        if let Some(r) = selected.and_then(|i| s.slots.get(i)) {
            let x = r.x + r.width / 2.;
            p.rounded(indicator(x - 2., 157., x + 2., 161.), 2., 0xffffff, 0.85);
        }
    }
    if v.edge && s.edit.is_some() {
        for (grip, area) in s.grips() {
            let right = area.x + area.width;
            let bottom = area.y + area.height;
            let bounds = map(area.x, area.y, right, bottom);
            let (pad_x, pad_y) = if grip.along() { (5., 7.) } else { (10., 6.) };
            p.rounded(bounds, 7., 0x102039, 0.98);
            p.rounded_stroke(bounds, 7., 0xffffff, 0.72, 1.);
            p.rounded(
                map(area.x + pad_x, area.y + pad_y, right - pad_x, bottom - pad_y),
                2.,
                if macos_style { 0xf7f8ff } else { 0x63dcff },
                1.,
            );
        }
    }
}
