use crate::{Annotation, Color, Error, Point, Rect, RgbaImage, Stroke};

pub(crate) fn draw(
    output: &mut RgbaImage,
    source: &RgbaImage,
    crop: Rect,
    annotation: &Annotation,
) -> Result<(), Error> {
    match annotation {
        Annotation::Rectangle { rect, stroke } => rectangle(output, crop, *rect, *stroke),
        Annotation::Arrow { from, to, stroke } => arrow(output, crop, *from, *to, *stroke),
        Annotation::Pen { points, stroke } | Annotation::Highlighter { points, stroke } => {
            let mask = brush_mask(points, stroke.width, crop)?;
            let mut color = stroke.color;
            if matches!(annotation, Annotation::Highlighter { .. }) {
                color.alpha = color.alpha.min(85);
            }
            mask.visit(|x, y| paint(output, crop, x, y, color));
        }
        Annotation::Eraser { points, width } => {
            brush_mask(points, *width, crop)?.visit(|x, y| {
                let target = offset(output, crop, x, y);
                let original = (y as usize * source.width() as usize + x as usize) * 4;
                output.pixels[target..target + 4]
                    .copy_from_slice(&source.rgba()[original..original + 4]);
            });
        }
        Annotation::Mosaic {
            points,
            width,
            block_size,
        } => {
            mosaic(
                output,
                crop,
                &brush_mask(points, *width, crop)?,
                i32::from(*block_size),
            );
        }
        Annotation::Text {
            origin,
            stamp,
            color,
        } => {
            let (w, h) = stamp.dimensions();
            let right = (i64::from(origin.x) + i64::from(w)).min(i64::from(crop.right));
            let bottom = (i64::from(origin.y) + i64::from(h)).min(i64::from(crop.bottom));
            for y in origin.y.max(crop.top)..bottom.max(i64::from(crop.top)) as i32 {
                for x in origin.x.max(crop.left)..right.max(i64::from(crop.left)) as i32 {
                    let coverage = stamp.coverage()[(i64::from(y) - i64::from(origin.y)) as usize
                        * w as usize
                        + (i64::from(x) - i64::from(origin.x)) as usize];
                    let mut ink = *color;
                    ink.alpha = ((u32::from(ink.alpha) * u32::from(coverage) + 127) / 255) as u8;
                    paint(output, crop, x, y, ink);
                }
            }
        }
    }
    Ok(())
}

struct Mask {
    bounds: Rect,
    pixels: Vec<u8>,
}
impl Mask {
    fn visit(&self, mut f: impl FnMut(i32, i32)) {
        for y in self.bounds.top..self.bounds.bottom {
            for x in self.bounds.left..self.bounds.right {
                if self.covered(x, y) {
                    f(x, y);
                }
            }
        }
    }
    fn covered(&self, x: i32, y: i32) -> bool {
        x >= self.bounds.left
            && x < self.bounds.right
            && y >= self.bounds.top
            && y < self.bounds.bottom
            && self.pixels[(y - self.bounds.top) as usize * self.bounds.width() as usize
                + (x - self.bounds.left) as usize]
                != 0
    }
}

fn brush_mask(points: &[Point], width: u16, crop: Rect) -> Result<Mask, Error> {
    let margin = i64::from(width) / 2 + 1;
    let min_x = points.iter().map(|p| i64::from(p.x)).min().unwrap();
    let max_x = points.iter().map(|p| i64::from(p.x)).max().unwrap();
    let min_y = points.iter().map(|p| i64::from(p.y)).min().unwrap();
    let max_y = points.iter().map(|p| i64::from(p.y)).max().unwrap();
    let bounds = Rect::new(
        (min_x - margin)
            .max(i64::from(crop.left))
            .min(i64::from(crop.right)) as i32,
        (min_y - margin)
            .max(i64::from(crop.top))
            .min(i64::from(crop.bottom)) as i32,
        (max_x + margin + 1)
            .min(i64::from(crop.right))
            .max(i64::from(crop.left)) as i32,
        (max_y + margin + 1)
            .min(i64::from(crop.bottom))
            .max(i64::from(crop.top)) as i32,
    );
    let count = bounds.width() as usize * bounds.height() as usize;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(count)
        .map_err(|_| Error::AllocationFailed)?;
    pixels.resize(count, 0);
    let mut mask = Mask { bounds, pixels };
    if count == 0 {
        return Ok(mask);
    }
    // Union capsule spans, then blend once. Scanline work scales with path
    // length/brush width rather than bounding area times the number of points.
    let mut capsule = |a: Point, b: Point| {
        let radius = f64::from(width) / 2.;
        let dx = f64::from(b.x) - f64::from(a.x);
        let dy = f64::from(b.y) - f64::from(a.y);
        let len = dx.hypot(dy);
        let nx = if len > 0. { -dy / len * radius } else { 0. };
        let ny = if len > 0. { dx / len * radius } else { 0. };
        let xs = [
            f64::from(a.x) + nx,
            f64::from(b.x) + nx,
            f64::from(b.x) - nx,
            f64::from(a.x) - nx,
        ];
        let ys = [
            f64::from(a.y) + ny,
            f64::from(b.y) + ny,
            f64::from(b.y) - ny,
            f64::from(a.y) - ny,
        ];
        let top = (i64::from(a.y.min(b.y)) - margin).max(i64::from(bounds.top));
        let bottom = (i64::from(a.y.max(b.y)) + margin + 1).min(i64::from(bounds.bottom));
        for y in top..bottom {
            let mut left = f64::INFINITY;
            let mut right = f64::NEG_INFINITY;
            let mut include = |x: f64| {
                left = left.min(x);
                right = right.max(x);
            };
            for p in [a, b] {
                let delta = y as f64 - f64::from(p.y);
                if delta.abs() <= radius {
                    let half = (radius * radius - delta * delta).max(0.).sqrt();
                    include(f64::from(p.x) - half);
                    include(f64::from(p.x) + half);
                }
            }
            if len > 0. {
                for i in 0..4 {
                    let j = (i + 1) % 4;
                    if (y as f64) < ys[i].min(ys[j]) || (y as f64) > ys[i].max(ys[j]) {
                        continue;
                    }
                    if ys[i] == ys[j] {
                        include(xs[i]);
                        include(xs[j]);
                    } else {
                        include(xs[i] + (y as f64 - ys[i]) * (xs[j] - xs[i]) / (ys[j] - ys[i]));
                    }
                }
            }
            if left > right {
                continue;
            }
            let mut start = (left.floor() as i64 - 1).max(i64::from(bounds.left));
            let mut end = (right.ceil() as i64 + 2).min(i64::from(bounds.right));
            let covered = |x: i64| {
                in_segment(
                    Vertex::pixel(Point::new(x as i32, y as i32)),
                    Vertex::pixel(a),
                    Vertex::pixel(b),
                    i128::from(width),
                )
            };
            // Floating-point intersections only bound the span; exact integer
            // coverage decides its edges, including extreme i32 coordinates.
            while start < end && !covered(start) {
                start += 1;
            }
            while start < end && !covered(end - 1) {
                end -= 1;
            }
            if start < end {
                let row = (y - i64::from(bounds.top)) as usize * bounds.width() as usize;
                mask.pixels[row + (start - i64::from(bounds.left)) as usize
                    ..row + (end - i64::from(bounds.left)) as usize]
                    .fill(1);
            }
        }
    };
    if points.len() == 1 {
        capsule(points[0], points[0]);
    } else {
        for pair in points.windows(2) {
            capsule(pair[0], pair[1]);
        }
    }
    Ok(mask)
}

fn offset(image: &RgbaImage, crop: Rect, x: i32, y: i32) -> usize {
    ((y - crop.top) as usize * image.width() as usize + (x - crop.left) as usize) * 4
}

fn mosaic(image: &mut RgbaImage, crop: Rect, mask: &Mask, block: i32) {
    let bounds = mask.bounds;
    if bounds.width() == 0 || bounds.height() == 0 {
        return;
    }
    let mut y = bounds.top.div_euclid(block) * block;
    while y < bounds.bottom {
        let ey = (y + block).min(crop.bottom);
        let mut x = bounds.left.div_euclid(block) * block;
        while x < bounds.right {
            let ex = (x + block).min(crop.right);
            let needed = (y.max(bounds.top)..ey.min(bounds.bottom)).any(|py| {
                (x.max(bounds.left)..ex.min(bounds.right)).any(|px| mask.covered(px, py))
            });
            if needed {
                let mut sum = [0u64; 4];
                let count = ((ex - x) * (ey - y)) as u64;
                for py in y..ey {
                    for px in x..ex {
                        let i = offset(image, crop, px, py);
                        let p = &image.pixels[i..i + 4];
                        for c in 0..3 {
                            sum[c] += u64::from(p[c]) * u64::from(p[3]);
                        }
                        sum[3] += u64::from(p[3]);
                    }
                }
                let mut average = [0u8; 4];
                if sum[3] > 0 {
                    for c in 0..3 {
                        average[c] = ((sum[c] + sum[3] / 2) / sum[3]) as u8;
                    }
                }
                average[3] = ((sum[3] + count / 2) / count) as u8;
                for py in y.max(bounds.top)..ey.min(bounds.bottom) {
                    for px in x.max(bounds.left)..ex.min(bounds.right) {
                        if mask.covered(px, py) {
                            let i = offset(image, crop, px, py);
                            image.pixels[i..i + 4].copy_from_slice(&average);
                        }
                    }
                }
            }
            x += block;
        }
        y += block;
    }
}

fn rectangle(output: &mut RgbaImage, crop: Rect, rect: Rect, stroke: Stroke) {
    let Some(visible) = rect.intersect(crop) else {
        return;
    };
    let width = i64::from(stroke.width);
    for y in visible.top..visible.bottom {
        for x in visible.left..visible.right {
            // Use the original edges: clipping never invents an outline along
            // the crop boundary. A corner is blended once, not once per edge.
            if i64::from(x) - i64::from(rect.left) < width
                || i64::from(rect.right) - 1 - i64::from(x) < width
                || i64::from(y) - i64::from(rect.top) < width
                || i64::from(rect.bottom) - 1 - i64::from(y) < width
            {
                paint(output, crop, x, y, stroke.color);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    x: i128,
    y: i128,
}

impl Vertex {
    fn pixel(point: Point) -> Self {
        Self {
            x: i128::from(point.x) * 2 + 1,
            y: i128::from(point.y) * 2 + 1,
        }
    }
}

fn arrow(output: &mut RgbaImage, crop: Rect, from: Point, to: Point, stroke: Stroke) {
    let a = Vertex::pixel(from);
    let tip = Vertex::pixel(to);
    let dx = tip.x - a.x;
    let dy = tip.y - a.y;
    let length = integer_sqrt((dx * dx + dy * dy) as u128) as i128;
    let head = (i128::from(stroke.width) * 8).max(8).min(length);
    let base = Vertex {
        x: tip.x - rounded_div(dx * head, length),
        y: tip.y - rounded_div(dy * head, length),
    };
    let side_x = rounded_div(-dy * head, length * 2);
    let side_y = rounded_div(dx * head, length * 2);
    let left = Vertex {
        x: base.x + side_x,
        y: base.y + side_y,
    };
    let right = Vertex {
        x: base.x - side_x,
        y: base.y - side_y,
    };
    let radius = i128::from(stroke.width);
    let min_x = a.x.min(tip.x).min(left.x).min(right.x) - radius;
    let max_x = a.x.max(tip.x).max(left.x).max(right.x) + radius;
    let min_y = a.y.min(tip.y).min(left.y).min(right.y) - radius;
    let max_y = a.y.max(tip.y).max(left.y).max(right.y) + radius;
    let x0 = (min_x.div_euclid(2) - 1).max(i128::from(crop.left));
    let x1 = (max_x.div_euclid(2) + 2).min(i128::from(crop.right));
    let y0 = (min_y.div_euclid(2) - 1).max(i128::from(crop.top));
    let y1 = (max_y.div_euclid(2) + 2).min(i128::from(crop.bottom));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for y in y0 as i32..y1 as i32 {
        for x in x0 as i32..x1 as i32 {
            let p = Vertex::pixel(Point::new(x, y));
            if in_segment(p, a, tip, radius) || in_triangle(p, tip, left, right) {
                paint(output, crop, x, y, stroke.color);
            }
        }
    }
}

fn rounded_div(numerator: i128, denominator: i128) -> i128 {
    let magnitude = (numerator.abs() + denominator / 2) / denominator;
    if numerator < 0 {
        -magnitude
    } else {
        magnitude
    }
}

fn integer_sqrt(value: u128) -> u128 {
    if value < 2 {
        return value;
    }
    let mut x = value;
    let mut next = (x + 1) / 2;
    while next < x {
        x = next;
        next = (x + value / x) / 2;
    }
    x
}

fn in_segment(p: Vertex, a: Vertex, b: Vertex, radius: i128) -> bool {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let px = p.x - a.x;
    let py = p.y - a.y;
    let length_squared = dx * dx + dy * dy;
    let dot = px * dx + py * dy;
    let radius_squared = radius * radius;
    if dot <= 0 {
        return px * px + py * py <= radius_squared;
    }
    if dot >= length_squared {
        let ex = p.x - b.x;
        let ey = p.y - b.y;
        return ex * ex + ey * ey <= radius_squared;
    }
    let cross = px * dy - py * dx;
    // Arbitrary i32 coordinates can make cross^2 exceed i128. The bounded
    // width makes the RHS fit; overflow of the LHS therefore means outside.
    cross
        .checked_mul(cross)
        .is_some_and(|square| square <= radius_squared * length_squared)
}

fn cross(a: Vertex, b: Vertex, p: Vertex) -> i128 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

fn in_triangle(p: Vertex, a: Vertex, b: Vertex, d: Vertex) -> bool {
    if cross(a, b, d) == 0 {
        return false;
    }
    let edges = [cross(a, b, p), cross(b, d, p), cross(d, a, p)];
    edges.iter().all(|value| *value >= 0) || edges.iter().all(|value| *value <= 0)
}

fn paint(image: &mut RgbaImage, crop: Rect, x: i32, y: i32, color: Color) {
    if color.alpha == 0 {
        return;
    }
    let offset = ((y - crop.top) as usize * image.width() as usize + (x - crop.left) as usize) * 4;
    let target = &mut image.pixels[offset..offset + 4];
    if color.alpha == 255 {
        target.copy_from_slice(&color.channels());
        return;
    }
    let alpha = u32::from(color.alpha);
    let destination_alpha = u32::from(target[3]);
    let inverse = 255 - alpha;
    let denominator = alpha * 255 + destination_alpha * inverse;
    for (channel, source) in target[..3].iter_mut().zip(color.channels()) {
        let numerator =
            u32::from(source) * alpha * 255 + u32::from(*channel) * destination_alpha * inverse;
        *channel = ((numerator + denominator / 2) / denominator) as u8;
    }
    target[3] = ((denominator + 127) / 255) as u8;
}
