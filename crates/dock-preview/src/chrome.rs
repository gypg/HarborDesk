//! Window chrome and blitting. Rendering and hit tests share this mapping.
use crate::{
    render::{wh, Backdrop},
    scene::{Scene, HEIGHT, WIDTH},
};
use harbor_dock_core::{reflection::Edge, Rect};
use harbor_dock_optics::Mode;
use std::mem::zeroed;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*};
pub const CLIENT_H: i32 = 330;
// The cropped viewport ends at the bar's lower edge. Its spare height is
// reserved for magnification and labels; it is not a rectangular hit area.
pub const EDGE_H: i32 = 144;
pub const BUTTONS: [(i32, i32, u32, &str); 4] = [
    (552, 616, 101, "透明"),
    (622, 686, 102, "磨砂"),
    (692, 756, 103, "液态"),
    (762, 826, 104, "实心"),
];
#[derive(Clone, Copy)]
pub struct View {
    pub w: i32,
    pub h: i32,
    pub dpi: u32,
    pub ox: i32,
    pub oy: i32,
    pub edge: bool,
    pub dock_edge: Edge,
}
impl View {
    pub fn new(w: i32, h: i32) -> Self {
        Self::make(w, h, false, Edge::Bottom)
    }
    #[cfg(test)]
    pub fn strip(w: i32, h: i32) -> Self {
        Self::make(w, h, true, Edge::Bottom)
    }
    #[cfg(test)]
    pub fn strip_on(w: i32, h: i32, dock_edge: Edge) -> Self {
        Self::make_with_width(w, h, true, dock_edge, WIDTH as f32)
    }
    pub fn strip_on_width(w: i32, h: i32, dock_edge: Edge, canvas_width: f32) -> Self {
        Self::make_with_width(w, h, true, dock_edge, canvas_width)
    }
    fn make(w: i32, h: i32, edge: bool, dock_edge: Edge) -> Self {
        Self::make_with_width(w, h, edge, dock_edge, WIDTH as f32)
    }
    fn make_with_width(w: i32, h: i32, edge: bool, dock_edge: Edge, canvas_width: f32) -> Self {
        let vertical = edge && matches!(dock_edge, Edge::Left | Edge::Right);
        let logical_h = if edge { EDGE_H } else { CLIENT_H };
        let (along_px, depth_px) = if vertical { (h, w) } else { (w, h) };
        let dpi = ((96.0 * along_px as f64 / canvas_width.max(1.) as f64)
            .min(96.0 * depth_px as f64 / logical_h as f64)
            .round() as u32)
            .clamp(48, 384);
        let sw = if edge {
            (canvas_width.max(1.) * dpi as f32 / 96.0).round() as usize
        } else {
            wh(dpi)[0]
        };
        let strip_depth_px = ((harbor_dock_core::surface::HEADROOM
            + harbor_dock_core::BAR_HEIGHT)
            * dpi as f32
            / 96.)
            .round() as i32;
        let (ox, oy) = if !edge {
            ((w - sw as i32) / 2, (h - (CLIENT_H * dpi as i32 + 48) / 96) / 2)
        } else {
            match dock_edge {
                Edge::Bottom => ((w - sw as i32) / 2, h - strip_depth_px),
                Edge::Top => ((w - sw as i32) / 2, strip_depth_px),
                Edge::Left => (strip_depth_px, (h - sw as i32) / 2),
                Edge::Right => (w - strip_depth_px, (h - sw as i32) / 2),
            }
        };
        Self {
            w,
            h,
            dpi,
            ox,
            oy,
            edge,
            dock_edge: if edge { dock_edge } else { Edge::Bottom },
        }
    }
    pub fn px(self, d: f32) -> i32 {
        (d * self.dpi as f32 / 96.).round() as i32
    }
    pub fn pos(self, x: i32, y: i32) -> (f32, f32) {
        let inv = 96. / self.dpi as f32;
        if !self.edge {
            return ((x - self.ox) as f32 * inv, (y - self.oy) as f32 * inv);
        }
        match self.dock_edge {
            Edge::Bottom => ((x - self.ox) as f32 * inv, (y - self.oy) as f32 * inv),
            Edge::Top => ((x - self.ox) as f32 * inv, (self.oy - y) as f32 * inv),
            Edge::Left => ((y - self.oy) as f32 * inv, (self.ox - x) as f32 * inv),
            Edge::Right => ((y - self.oy) as f32 * inv, (x - self.ox) as f32 * inv),
        }
    }
    pub fn rect(self, l: f32, t: f32, r: f32, b: f32) -> RECT {
        if !self.edge {
            return RECT {
                left: self.ox + self.px(l),
                top: self.oy + self.px(t),
                right: self.ox + self.px(r),
                bottom: self.oy + self.px(b),
            };
        }
        match self.dock_edge {
            Edge::Bottom => RECT {
                left: self.ox + self.px(l),
                top: self.oy + self.px(t),
                right: self.ox + self.px(r),
                bottom: self.oy + self.px(b),
            },
            Edge::Top => RECT {
                left: self.ox + self.px(l),
                top: self.oy - self.px(b),
                right: self.ox + self.px(r),
                bottom: self.oy - self.px(t),
            },
            Edge::Left => RECT {
                left: self.ox - self.px(b),
                top: self.oy + self.px(l),
                right: self.ox - self.px(t),
                bottom: self.oy + self.px(r),
            },
            Edge::Right => RECT {
                left: self.ox + self.px(t),
                top: self.oy + self.px(l),
                right: self.ox + self.px(b),
                bottom: self.oy + self.px(r),
            },
        }
    }
    pub fn dip_rect(self, l: f32, t: f32, r: f32, b: f32) -> [f32; 4] {
        let scale = self.dpi as f32 / 96.;
        let ox = self.ox as f32 / scale;
        let oy = self.oy as f32 / scale;
        if !self.edge {
            return [ox + l, oy + t, ox + r, oy + b];
        }
        match self.dock_edge {
            Edge::Bottom => [ox + l, oy + t, ox + r, oy + b],
            Edge::Top => [ox + l, oy - b, ox + r, oy - t],
            Edge::Left => [ox - b, oy + l, ox - t, oy + r],
            Edge::Right => [ox + t, oy + l, ox + b, oy + r],
        }
    }
    pub fn backdrop_matrix(self) -> [f32; 6] {
        let scale = self.dpi as f32 / 96.;
        let ox = self.ox as f32 / scale;
        let oy = self.oy as f32 / scale;
        if !self.edge {
            return [1., 0., 0., 1., ox, oy];
        }
        match self.dock_edge {
            Edge::Bottom => [1., 0., 0., 1., ox, oy],
            Edge::Top => [1., 0., 0., -1., ox, oy],
            Edge::Left => [0., 1., -1., 0., ox, oy],
            Edge::Right => [0., 1., 1., 0., ox, oy],
        }
    }
    pub fn tooltip_dip_rect(self, slot: Rect, half: f32) -> [f32; 4] {
        if !self.edge || self.dock_edge == Edge::Bottom {
            let x = slot.x + slot.width / 2.;
            let y = (slot.y - 32.).max(0.);
            return self.dip_rect(x - half, y, x + half, y + 24.);
        }
        let scale = self.dpi as f32 / 96.;
        let win_w = self.w as f32 / scale;
        let win_h = self.h as f32 / scale;
        let [il, it, ir, ib] = self.dip_rect(slot.x, slot.y, slot.x + slot.width, slot.y + slot.height);
        match self.dock_edge {
            Edge::Bottom => unreachable!(),
            Edge::Top => {
                let w = (2. * half).min((win_w - 4.).max(32.));
                let left = ((il + ir) * 0.5 - w * 0.5).clamp(2., (win_w - w - 2.).max(2.));
                let top = (ib + 8.).clamp(2., (win_h - 26.).max(2.));
                [left, top, left + w, top + 24.]
            }
            Edge::Left => {
                let avail = (win_w - ir - 10.).max(44.);
                let w = (2. * half).min(avail);
                let left = (ir + 8.).clamp(2., (win_w - w - 2.).max(2.));
                let top = ((it + ib) * 0.5 - 12.).clamp(2., (win_h - 26.).max(2.));
                [left, top, left + w, top + 24.]
            }
            Edge::Right => {
                let avail = (il - 10.).max(44.);
                let w = (2. * half).min(avail);
                let right = (il - 8.).clamp(w + 2., (win_w - 2.).max(w + 2.));
                let left = (right - w).max(2.);
                let top = ((it + ib) * 0.5 - 12.).clamp(2., (win_h - 26.).max(2.));
                [left, top, left + w, top + 24.]
            }
        }
    }
    pub fn tooltip_rect(self, slot: Rect, half: f32) -> RECT {
        if !self.edge || self.dock_edge == Edge::Bottom {
            let x = slot.x + slot.width / 2.;
            let y = (slot.y - 32.).max(0.);
            return self.rect(x - half, y, x + half, y + 24.);
        }
        let [l, t, r, b] = self.tooltip_dip_rect(slot, half);
        RECT {
            left: self.px(l),
            top: self.px(t),
            right: self.px(r),
            bottom: self.px(b),
        }
    }
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn rgb(c: u32) -> u32 {
    (c >> 16) | ((c & 255) << 16) | (c & 0xff00)
}
unsafe fn fill(dc: HDC, r: RECT, c: u32) {
    let b = CreateSolidBrush(rgb(c));
    FillRect(dc, &r, b);
    DeleteObject(b);
}
unsafe fn rounded(dc: HDC, r: RECT, radius: i32, c: u32) {
    let b = CreateSolidBrush(rgb(c));
    let old = SelectObject(dc, b);
    let p = SelectObject(dc, GetStockObject(NULL_PEN));
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
    SelectObject(dc, p);
    SelectObject(dc, old);
    DeleteObject(b);
}
unsafe fn text(dc: HDC, v: View, r: RECT, s: &str, style: (i32, i32, u32), align: u32) {
    let (h, weight, col) = style;
    let font = CreateFontW(
        -v.px(h as f32),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        wide("Microsoft YaHei UI").as_ptr(),
    );
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, rgb(col));
    let mut box_ = r;
    let s = wide(s);
    DrawTextW(
        dc,
        s.as_ptr(),
        (s.len() - 1) as i32,
        &mut box_,
        align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(dc, old);
    DeleteObject(font);
}
pub unsafe fn dib(w: usize, h: usize) -> BITMAPINFO {
    let mut i: BITMAPINFO = zeroed();
    i.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    i.bmiHeader.biWidth = w as i32;
    i.bmiHeader.biHeight = -(h as i32);
    i.bmiHeader.biPlanes = 1;
    i.bmiHeader.biBitCount = 32;
    i.bmiHeader.biCompression = BI_RGB;
    i
}
pub struct Chrome<'a> {
    pub scene: &'a Scene,
    pub mode: Mode,
    pub backdrop: Backdrop,
    pub reflection: bool,
    pub macos_style: bool,
    pub selection: Option<usize>,
    pub warning: Option<&'a str>,
    pub palette: Option<harbor_dock_theme::Palette>,
}
pub fn tip_half(i: usize) -> f32 {
    match i {
        1 => 48.,
        3 | 6 => 37.,
        _ => 27.,
    }
}
pub fn label_half(scene: &Scene, i: usize) -> f32 {
    if i < 7 {
        tip_half(i)
    } else {
        (scene.name(i).chars().count() as f32 * 6.5 + 10.).clamp(35., 105.)
    }
}
impl Chrome<'_> {
    pub fn title(&self) -> String {
        self.selection
            .map(|i| format!("当前图标：{}", self.scene.name(i)))
            .unwrap_or_else(|| "HarborDesk · 交互 Dock".into())
    }
    pub fn hint(&self) -> String {
        self.warning.map(str::to_owned).unwrap_or_else(|| {
            format!(
                "单击打开   ·   右键更多操作   ·   R 倒影{}   ·   A 切动效",
                if self.reflection { "开" } else { "关" }
            )
        })
    }
}
pub unsafe fn paint(dc: HDC, v: View, frame: &[u32], c: Chrome<'_>) -> bool {
    let themed =
        |fallback, field: fn(harbor_dock_theme::Palette) -> u32| c.palette.map_or(fallback, field);
    let [w, h] = wh(v.dpi);
    fill(
        dc,
        RECT {
            left: 0,
            top: 0,
            right: v.w,
            bottom: v.h,
        },
        themed(0x132733, |p| p.background),
    );
    let copied_lines = SetDIBitsToDevice(
        dc,
        v.ox,
        v.oy,
        w as u32,
        h as u32,
        0,
        0,
        0,
        h as u32,
        frame.as_ptr().cast(),
        &dib(w, h),
        DIB_RGB_COLORS,
    );
    let content_ready = copied_lines > 0 && copied_lines as u32 == h as u32;
    if !v.edge {
        let hdr = if c.backdrop == Backdrop::Harbor {
            "HARBOR  /  01     海湾"
        } else {
            "HARBOR  /  02     折射网格"
        };
        let badge = v.rect(20., 16., 169., 41.);
        rounded(dc, badge, v.px(10.), themed(0x274454, |p| p.button));
        text(
            dc,
            v,
            badge,
            hdr,
            (11, 600, themed(0xe7f0ed, |p| p.text)),
            DT_CENTER,
        );
    }
    if let Some(i) = c.scene.hot {
        let r = c.scene.slots[i];
        let half = label_half(c.scene, i);
        let tip = v.tooltip_rect(r, half);
        rounded(dc, tip, v.px(8.), themed(0x282c32, |p| p.background));
        text(
            dc,
            v,
            tip,
            c.scene.name(i),
            (12, 400, themed(0xffffff, |p| p.text)),
            DT_CENTER,
        );
    }
    if v.edge {
        return content_ready;
    }
    fill(
        dc,
        v.rect(0., HEIGHT as f32, 860., 261.),
        themed(0x49636c, |p| p.line),
    );
    let title = c.title();
    text(
        dc,
        v,
        v.rect(24., 268., 535., 298.),
        &title,
        (17, 600, themed(0xf3f3ec, |p| p.text)),
        DT_LEFT,
    );
    let hint = c.hint();
    text(
        dc,
        v,
        v.rect(24., 296., 548., 321.),
        &hint,
        (12, 400, themed(0xb6cbcf, |p| p.muted)),
        DT_LEFT,
    );
    for (l, r, id, name) in BUTTONS {
        let active = match c.mode {
            Mode::Transparent => 101,
            Mode::Frosted => 102,
            Mode::Liquid => 103,
            Mode::Solid => 104,
        } == id;
        let b = v.rect(l as f32, 277., r as f32, 313.);
        rounded(
            dc,
            b,
            v.px(10.),
            if active {
                themed(0xc9e8dc, |p| p.active)
            } else {
                themed(0x29424d, |p| p.button)
            },
        );
        text(
            dc,
            v,
            b,
            name,
            (
                14,
                if active { 600 } else { 400 },
                if active {
                    themed(0x153c3b, |p| p.active_text)
                } else {
                    themed(0xe3edeb, |p| p.text)
                },
            ),
            DT_CENTER,
        );
    }
    content_ready
}
/// Isolated memory target: self-check and PNG/BMP export use the same window paint code.
pub unsafe fn offline<F>(w: i32, h: i32, draw: F) -> Result<Vec<u32>, String>
where
    F: FnOnce(HDC) -> Result<(), String>,
{
    let dc = CreateCompatibleDC(0);
    if dc == 0 {
        return Err("CreateCompatibleDC failed".into());
    }
    let mut ptr = std::ptr::null_mut();
    let bitmap = CreateDIBSection(
        dc,
        &dib(w as usize, h as usize),
        DIB_RGB_COLORS,
        &mut ptr,
        0,
        0,
    );
    if bitmap == 0 || ptr.is_null() {
        DeleteDC(dc);
        return Err("CreateDIBSection failed".into());
    }
    let old = SelectObject(dc, bitmap);
    let result = draw(dc);
    GdiFlush();
    let pix = if result.is_ok() {
        std::slice::from_raw_parts(ptr as *const u32, (w * h) as usize)
            .iter()
            .map(|c| c | 0xff000000)
            .collect()
    } else {
        Vec::new()
    };
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    result.map(|_| pix)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hit_mapping_and_render_mapping_use_identical_pixels() {
        for dpi in [96_u32, 120, 144] {
            let v = View::new(860 * dpi as i32 / 96, 330 * dpi as i32 / 96);
            assert_eq!(v.dpi, dpi);
            for (x, y) in [(390.5_f32, 120_f32), (689., 295.), (350., 72.)] {
                let (px, py) = v.pos(v.ox + v.px(x), v.oy + v.px(y));
                assert!((px - x).abs() <= 0.5 && (py - y).abs() <= 0.5);
            }
        }
    }
}
