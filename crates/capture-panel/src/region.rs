//! Pure region-capture coordinate mapping, selection state, dimmed preview
//! generation and lossless RGBA region extraction.
//!
//! All coordinates in `RegionSelection` are physical pixels on the target
//! `Display`, so negative monitor origins and mixed/high-DPI monitors map 1:1
//! without rounding drift.

use crate::{Display, ScreenRect};
use harbor_capture_editor::{Point, Rect, RgbaImage};

/// Pure physical-pixel state for a frozen-display region selection overlay.
#[derive(Debug)]
pub struct RegionSelection {
    display: Display,
    source: RgbaImage,
    anchor: Option<Point>,
    pointer: Option<Point>,
    dragging: bool,
}

impl RegionSelection {
    pub fn new(display: Display, source: RgbaImage) -> Result<Self, String> {
        let expected = display.bounds.dimensions()?;
        if source.dimensions() != expected {
            return Err("区域截图底图尺寸与所选显示器物理边界不符。".to_owned());
        }
        Ok(Self {
            display,
            source,
            anchor: None,
            pointer: None,
            dragging: false,
        })
    }

    pub fn display(&self) -> Display {
        self.display
    }

    pub fn source(&self) -> &RgbaImage {
        &self.source
    }

    pub fn dimensions(&self) -> (u32, u32) {
        self.source.dimensions()
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Clamp a local overlay point to `[0, width] x [0, height]` pixel edges.
    pub fn clamp_local(&self, p: Point) -> Point {
        let (w, h) = self.source.dimensions();
        Point::new(p.x.clamp(0, w as i32), p.y.clamp(0, h as i32))
    }

    /// Convert a virtual-desktop physical pixel coordinate (which may be
    /// negative on secondary monitors left/above primary) into clamped local
    /// overlay edge coordinates.
    pub fn physical_to_local(&self, physical: Point) -> Point {
        let lx = i64::from(physical.x) - i64::from(self.display.bounds.left);
        let ly = i64::from(physical.y) - i64::from(self.display.bounds.top);
        let (w, h) = self.source.dimensions();
        Point::new(
            lx.clamp(0, i64::from(w)) as i32,
            ly.clamp(0, i64::from(h)) as i32,
        )
    }

    /// Convert a local overlay edge coordinate back to virtual-desktop
    /// physical coordinates.
    pub fn local_to_physical(&self, local: Point) -> Point {
        let clamped = self.clamp_local(local);
        Point::new(
            self.display.bounds.left.saturating_add(clamped.x),
            self.display.bounds.top.saturating_add(clamped.y),
        )
    }

    pub fn begin(&mut self, local: Point) {
        let p = self.clamp_local(local);
        self.anchor = Some(p);
        self.pointer = Some(p);
        self.dragging = true;
    }

    pub fn motion(&mut self, local: Point) -> bool {
        if !self.dragging {
            return false;
        }
        let p = self.clamp_local(local);
        if self.pointer == Some(p) {
            return false;
        }
        self.pointer = Some(p);
        true
    }

    /// Finish a pointer drag and return the normalized non-empty local rect.
    /// Zero-area drags clear the tentative selection and return `None`.
    pub fn finish(&mut self, local: Point) -> Option<Rect> {
        if !self.dragging {
            return self.selection_local();
        }
        self.pointer = Some(self.clamp_local(local));
        self.dragging = false;
        let rect = self.selection_local();
        if rect.is_none() {
            self.anchor = None;
            self.pointer = None;
        }
        rect
    }

    /// Cancel an active drag or clear any pending selection.
    pub fn cancel_drag(&mut self) -> bool {
        let had = self.dragging || self.anchor.is_some() || self.pointer.is_some();
        self.dragging = false;
        self.anchor = None;
        self.pointer = None;
        had
    }

    /// Move (or expand when `expand` is true) the current selection by `(dx, dy)`
    /// physical pixels while keeping it strictly inside the display bounds.
    pub fn nudge(&mut self, dx: i32, dy: i32, expand: bool) -> bool {
        let Some(rect) = self.selection_local() else {
            return false;
        };
        let (w, h) = self.source.dimensions();
        let (w, h) = (w as i32, h as i32);
        let next = if expand {
            let right = (rect.right + dx).clamp(rect.left + 1, w);
            let bottom = (rect.bottom + dy).clamp(rect.top + 1, h);
            Rect::new(rect.left, rect.top, right, bottom)
        } else {
            let rw = rect.width() as i32;
            let rh = rect.height() as i32;
            let left = (rect.left + dx).clamp(0, (w - rw).max(0));
            let top = (rect.top + dy).clamp(0, (h - rh).max(0));
            Rect::new(left, top, left + rw, top + rh)
        };
        if next == rect {
            return false;
        }
        self.anchor = Some(Point::new(next.left, next.top));
        self.pointer = Some(Point::new(next.right, next.bottom));
        self.dragging = false;
        true
    }

    /// Current normalized non-empty local selection rectangle (supports reverse
    /// drags from bottom-right to top-left).
    pub fn selection_local(&self) -> Option<Rect> {
        let (a, b) = (self.anchor?, self.pointer?);
        let r = Rect::from_points(a, b);
        (r.width() > 0 && r.height() > 0).then_some(r)
    }

    /// Current normalized selection mapped to physical desktop coordinates.
    pub fn selection_physical(&self) -> Option<ScreenRect> {
        let r = self.selection_local()?;
        let tl = self.local_to_physical(Point::new(r.left, r.top));
        let br = self.local_to_physical(Point::new(r.right, r.bottom));
        Some(ScreenRect {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        })
    }

    /// Losslessly extract the selected region from `source`, or the full frozen
    /// display when `rect` is `None`.
    pub fn extract(&self, rect: Option<Rect>) -> Result<(RgbaImage, ScreenRect), String> {
        let (w, h) = self.source.dimensions();
        let local = rect.unwrap_or_else(|| Rect::new(0, 0, w as i32, h as i32));
        let image = extract_region(&self.source, local)?;
        let tl = self.local_to_physical(Point::new(local.left, local.top));
        let br = self.local_to_physical(Point::new(local.right, local.bottom));
        Ok((
            image,
            ScreenRect {
                left: tl.x,
                top: tl.y,
                right: br.x,
                bottom: br.y,
            },
        ))
    }

    pub fn hud_label(&self) -> String {
        if let (Some(local), Some(phys)) = (self.selection_local(), self.selection_physical()) {
            format!(
                "{} × {} px  ·  ({}, {})  ·  松开完成，Esc 取消",
                local.width(),
                local.height(),
                phys.left,
                phys.top
            )
        } else {
            let (w, h) = self.source.dimensions();
            format!("拖动框选区域（当前屏 {w} × {h} px） · Enter 捕获全屏 · Esc 取消")
        }
    }
}

/// Losslessly crop `rect` out of `source` (top-down straight-alpha RGBA8).
pub fn extract_region(source: &RgbaImage, rect: Rect) -> Result<RgbaImage, String> {
    let (sw, sh) = source.dimensions();
    if rect.left < 0
        || rect.top < 0
        || rect.right > sw as i32
        || rect.bottom > sh as i32
        || rect.width() == 0
        || rect.height() == 0
    {
        return Err("所选截图区域超出显示器边界或面积为空。".to_owned());
    }
    let rw = rect.width();
    let rh = rect.height();
    let total = (rw as usize)
        .checked_mul(rh as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "区域截图尺寸溢出。".to_owned())?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(total)
        .map_err(|_| "区域截图内存不足。".to_owned())?;
    let src = source.rgba();
    let src_stride = sw as usize * 4;
    let row_bytes = rw as usize * 4;
    let x_offset = rect.left as usize * 4;
    for y in rect.top as usize..rect.bottom as usize {
        let start = y * src_stride + x_offset;
        rgba.extend_from_slice(&src[start..start + row_bytes]);
    }
    RgbaImage::new(rw, rh, rgba).map_err(|e| e.to_string())
}

/// Dim a top-down BGRA backdrop to 145/255 brightness (matching Lume's
/// screenshot overlay dimming factor) so the live selected region stands out.
pub fn dimmed_bgra(bright_bgra: &[u8]) -> Result<Vec<u8>, String> {
    let mut dimmed = Vec::new();
    dimmed
        .try_reserve_exact(bright_bgra.len())
        .map_err(|_| "区域截图遮罩内存不足。".to_owned())?;
    for p in bright_bgra.chunks_exact(4) {
        dimmed.extend_from_slice(&[
            ((u32::from(p[0]) * 145) / 255) as u8,
            ((u32::from(p[1]) * 145) / 255) as u8,
            ((u32::from(p[2]) * 145) / 255) as u8,
            255,
        ]);
    }
    Ok(dimmed)
}
