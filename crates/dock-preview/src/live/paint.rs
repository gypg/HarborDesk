use super::{bitmap, Back};
use crate::{
    chrome::{Chrome, View, BUTTONS},
    foreground::{EDGE_BGRA, LUME_BGRA, MUSIC_BGRA},
    render::{wh, Backdrop},
};
use harbor_dock_core::reflection::{reflect, Edge};
use harbor_dock_optics::Mode;
use std::cell::RefCell;
use windows::{
    core::{w, Result},
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
};
use windows_numerics::{Matrix3x2, Vector2};
pub(super) fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}
fn color(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 255) as f32 / 255.,
        g: ((c >> 8) & 255) as f32 / 255.,
        b: (c & 255) as f32 / 255.,
        a,
    }
}
struct Label {
    kind: usize,
    size: [u32; 2],
    text: String,
    layout: IDWriteTextLayout,
}
pub(super) struct Painter {
    pub ctx: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    fonts: Vec<IDWriteTextFormat>,
    labels: RefCell<Vec<Label>>,
    images: Vec<(ID2D1Bitmap1, ID2D1Bitmap1)>,
    pins: RefCell<std::collections::HashMap<u64, (ID2D1Bitmap1, ID2D1Bitmap1)>>,
}
impl Painter {
    pub unsafe fn new(ctx: ID2D1DeviceContext) -> Result<Self> {
        let brush = ctx.CreateSolidColorBrush(&color(0xffffff, 1.), None)?;
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut fonts = Vec::new();
        for (size, weight, center) in [
            (11., 600, true),
            (12., 400, true),
            (17., 600, false),
            (12., 400, false),
            (14., 600, true),
            (14., 400, true),
        ] {
            let f = write.CreateTextFormat(
                w!("Microsoft YaHei UI"),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            f.SetTextAlignment(if center {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            })?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            fonts.push(f);
        }
        let mut images = Vec::new();
        for (data, side) in [
            (LUME_BGRA.as_slice(), 256),
            (EDGE_BGRA.as_slice(), 128),
            (MUSIC_BGRA.as_slice(), 256),
        ] {
            let pixels: Vec<_> = data
                .chunks_exact(4)
                .map(|v| u32::from_le_bytes(v.try_into().unwrap()))
                .collect();
            let mirror = reflect(side, side, &pixels, 50, Edge::Bottom).unwrap();
            images.push((
                bitmap(&ctx, &pixels, side, side)?,
                bitmap(&ctx, &mirror, side, side)?,
            ));
        }
        Ok(Self {
            ctx,
            brush,
            write,
            fonts,
            labels: Default::default(),
            images,
            pins: Default::default(),
        })
    }
    pub(super) unsafe fn fill(&self, r: D2D_RECT_F, c: u32, a: f32) {
        self.brush.SetColor(&color(c, a));
        self.ctx.FillRectangle(&r, &self.brush);
    }
    pub(super) unsafe fn rounded(&self, r: D2D_RECT_F, rad: f32, c: u32, a: f32) {
        self.brush.SetColor(&color(c, a));
        self.ctx.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: rad,
                radiusY: rad,
            },
            &self.brush,
        );
    }
    pub(super) unsafe fn img(&self, b: &ID2D1Bitmap1, r: D2D_RECT_F, opacity: f32) {
        self.ctx.DrawBitmap(
            b,
            Some(&r),
            opacity,
            D2D1_INTERPOLATION_MODE_LINEAR,
            None,
            None,
        );
    }
    pub(super) unsafe fn icon(&self, n: usize, r: D2D_RECT_F, mirror: bool) {
        let (a, b) = &self.images[n];
        self.img(if mirror { b } else { a }, r, if mirror { 0.5 } else { 1. });
    }
    unsafe fn prepare_pins(&self, s: &crate::scene::Scene) -> Result<()> {
        let mut cache = self.pins.borrow_mut();
        cache.retain(|key, _| {
            (7..s.slots.len()).any(|i| s.pin_art(i).is_some_and(|a| a.generation() == *key))
        });
        for i in 7..s.slots.len() {
            if let Some(a) = s.pin_art(i) {
                if let std::collections::hash_map::Entry::Vacant(e) = cache.entry(a.generation()) {
                    let side = crate::pin_art::SIDE;
                    e.insert((
                        bitmap(&self.ctx, a.pixels(), side, side)?,
                        bitmap(&self.ctx, a.mirror(), side, side)?,
                    ));
                }
            }
        }
        Ok(())
    }
    pub(super) unsafe fn pin(&self, generation: u64, r: D2D_RECT_F, reflection: bool) {
        if let Some((icon, mirror)) = self.pins.borrow().get(&generation) {
            self.img(
                if reflection { mirror } else { icon },
                r,
                if reflection { 0.5 } else { 1. },
            );
        }
    }
    unsafe fn label(&self, r: D2D_RECT_F, text: &str, kind: usize, c: u32) -> Result<()> {
        let width = r.right - r.left;
        let height = r.bottom - r.top;
        let size = [(width * 64.).round() as u32, (height * 64.).round() as u32];
        let mut cache = self.labels.borrow_mut();
        let i = if let Some(i) = cache
            .iter()
            .position(|l| l.kind == kind && l.size == size && l.text == text)
        {
            i
        } else {
            let utf: Vec<_> = text.encode_utf16().collect();
            let layout = self
                .write
                .CreateTextLayout(&utf, &self.fonts[kind], width, height)?;
            if cache.len() >= 48 {
                cache.remove(0);
            }
            cache.push(Label {
                kind,
                size,
                text: text.to_string(),
                layout,
            });
            cache.len() - 1
        };
        self.brush.SetColor(&color(c, 1.));
        self.ctx.DrawTextLayout(
            Vector2 {
                X: r.left,
                Y: r.top,
            },
            &cache[i].layout,
            &self.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        Ok(())
    }
    pub(super) unsafe fn draw(&self, v: View, c: Chrome<'_>, back: &Back) -> Result<()> {
        self.prepare_pins(c.scene)?;
        let scale = v.dpi as f32 / 96.;
        self.ctx.SetDpi(v.dpi as f32, v.dpi as f32);
        self.ctx.SetTransform(&Matrix3x2 {
            M11: 1.,
            M22: 1.,
            M31: v.ox as f32 / scale,
            M32: v.oy as f32 / scale,
            ..Default::default()
        });
        self.ctx.BeginDraw();
        self.ctx.Clear(Some(&color(0x132733, 1.)));
        let [w, h] = wh(v.dpi);
        let whole = rect(0., 0., w as f32 / scale, h as f32 / scale);
        self.img(&back.bg, whole, 1.);
        if c.mode != Mode::Transparent {
            self.img(&back.material, whole, 1.);
        }
        super::artwork::dock(self, c.scene, scale, c.reflection, c.selection);
        let result = self.chrome(c, v.edge);
        let end = self.ctx.EndDraw(None, None);
        result.and(end)
    }
    unsafe fn chrome(&self, c: Chrome<'_>, edge: bool) -> Result<()> {
        if !edge {
            let badge = rect(20., 16., 169., 41.);
            self.rounded(badge, 10., 0x274454, 1.);
            self.label(
                badge,
                if c.backdrop == Backdrop::Harbor {
                    "HARBOR  /  01     海湾"
                } else {
                    "HARBOR  /  02     折射网格"
                },
                0,
                0xe7f0ed,
            )?;
        }
        if let Some(i) = c.scene.hot {
            let r = c.scene.slots[i];
            let x = r.x + r.width / 2.;
            let y = (r.y - 32.).max(0.);
            let h = crate::chrome::label_half(c.scene, i);
            let tip = rect(x - h, y, x + h, y + 24.);
            self.rounded(tip, 8., 0x282c32, 1.);
            self.label(tip, c.scene.name(i), 1, 0xffffff)?;
        }
        if edge {
            return Ok(());
        }
        self.fill(rect(0., 260., 860., 261.), 0x49636c, 1.);
        self.label(rect(24., 268., 535., 298.), &c.title(), 2, 0xf3f3ec)?;
        self.label(rect(24., 296., 548., 321.), &c.hint(), 3, 0xb6cbcf)?;
        let id = match c.mode {
            Mode::Transparent => 101,
            Mode::Frosted => 102,
            Mode::Liquid => 103,
        };
        for (l, r, n, t) in BUTTONS {
            let active = id == n;
            let b = rect(l as f32, 277., r as f32, 313.);
            self.rounded(b, 10., if active { 0xc9e8dc } else { 0x29424d }, 1.);
            self.label(
                b,
                t,
                if active { 4 } else { 5 },
                if active { 0x153c3b } else { 0xe3edeb },
            )?;
        }
        Ok(())
    }
}
