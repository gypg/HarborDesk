use harbor_capture_editor::{Point, Rect};

/// A fitted crop preview. Mapping stays in original source pixels after a crop.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Viewport {
    pub destination: Rect,
    pub source: Rect,
}

impl Viewport {
    pub fn fit(width: i32, height: i32, margin: i32, source: Rect) -> Option<Self> {
        let w = i64::from(width - 2 * margin).max(0);
        let h = i64::from(height - 2 * margin).max(0);
        let sw = i64::from(source.width());
        let sh = i64::from(source.height());
        if w == 0 || h == 0 || sw == 0 || sh == 0 {
            return None;
        }
        let (dw, dh) = if w * sh <= h * sw {
            (w, (w * sh / sw).max(1))
        } else {
            ((h * sw / sh).max(1), h)
        };
        let x = (i64::from(width) - dw) / 2;
        let y = (i64::from(height) - dh) / 2;
        Some(Self {
            destination: Rect::new(x as i32, y as i32, (x + dw) as i32, (y + dh) as i32),
            source,
        })
    }

    pub fn contains(self, p: Point) -> bool {
        p.x >= self.destination.left
            && p.y >= self.destination.top
            && p.x < self.destination.right
            && p.y < self.destination.bottom
    }

    /// Pixel edges for crop/rectangle; outside drag endpoints clamp to edges.
    pub fn image_edge(self, p: Point) -> Point {
        let d = self.destination;
        let x = i64::from(p.x.clamp(d.left, d.right) - d.left);
        let y = i64::from(p.y.clamp(d.top, d.bottom) - d.top);
        Point::new(
            self.source.left + (x * i64::from(self.source.width()) / i64::from(d.width())) as i32,
            self.source.top + (y * i64::from(self.source.height()) / i64::from(d.height())) as i32,
        )
    }

    pub fn canvas_edge(self, p: Point) -> Point {
        let s = self.source;
        Point::new(
            self.destination.left
                + (i64::from(p.x.clamp(s.left, s.right) - s.left)
                    * i64::from(self.destination.width())
                    / i64::from(s.width())) as i32,
            self.destination.top
                + (i64::from(p.y.clamp(s.top, s.bottom) - s.top)
                    * i64::from(self.destination.height())
                    / i64::from(s.height())) as i32,
        )
    }
}

/// Layout is authored once in logical DIP; only placement scales it to pixels.
pub(crate) fn layout(width: i32, height: i32) -> Vec<(i32, Rect)> {
    use crate::controls::*;
    let right = width - 14;
    let rect = |x, y, w, h| Rect::new(x, y, x + w, y + h);
    vec![
        (CAPTURE, rect(14, 12, 134, 32)),
        (REGION_CAPTURE, rect(156, 12, 118, 32)),
        (DISPLAY, rect(282, 12, (right - 378).max(80), 32)),
        (CLOSE, rect(right - 88, 12, 88, 32)),
        (CROP, rect(14, 52, 68, 32)),
        (RECTANGLE, rect(90, 52, 68, 32)),
        (ARROW, rect(166, 52, 68, 32)),
        (PEN, rect(242, 52, 68, 32)),
        (HIGHLIGHTER, rect(318, 52, 80, 32)),
        (MOSAIC, rect(406, 52, 80, 32)),
        (TEXT, rect(494, 52, 68, 32)),
        (ERASER, rect(570, 52, 56, 32)),
        (COLOR, rect(14, 92, 94, 32)),
        (WIDTH, rect(116, 92, 104, 32)),
        (RESET_CROP, rect(228, 92, 132, 32)),
        (UNDO, rect(368, 92, 120, 32)),
        (REDO, rect(496, 92, 130, 32)),
        (TEXT_INPUT, rect(14, 132, (right - 260).max(100), 56)),
        (FONT_SIZE, rect(right - 238, 132, 92, 32)),
        (TEXT_APPLY, rect(right - 138, 132, 138, 32)),
        (COPY, rect(14, 196, 180, 32)),
        (SAVE, rect(right - 170, 196, 170, 32)),
        (
            CANVAS,
            rect(14, 238, (right - 14).max(1), (height - 346).max(1)),
        ),
        (STATUS, rect(14, height - 76, (right - 14).max(1), 44)),
        (HELP, rect(14, height - 28, (right - 14).max(1), 24)),
    ]
}

pub(crate) fn bgra(image: &harbor_capture_editor::RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(image.rgba().len())
        .map_err(|_| "预览内存不足。".to_owned())?;
    for p in image.rgba().chunks_exact(4) {
        // GDI BI_RGB ignores alpha. Composite synthetic translucent input on
        // white; native screen captures are opaque. Never premultiply twice.
        let a = u32::from(p[3]);
        let over_white = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
        bytes.extend_from_slice(&[over_white(p[2]), over_white(p[1]), over_white(p[0]), 255]);
    }
    Ok(bytes)
}
