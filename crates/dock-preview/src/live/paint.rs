mod contrast;
mod smooth;
pub(super) use contrast::indicator_colors;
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
    size: [u32; 3],
    text: String,
    layout: IDWriteTextLayout,
}
struct IconSet {
    normal: ID2D1Bitmap1,
    mirrors: [ID2D1Bitmap1; 4],
}
pub(super) struct Painter {
    pub ctx: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    fonts: Vec<IDWriteTextFormat>,
    labels: RefCell<Vec<Label>>,
    images: Vec<IconSet>,
    pins: RefCell<std::collections::HashMap<u64, IconSet>>,
    favorites: RefCell<std::collections::HashMap<u64, ID2D1Bitmap1>>,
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
            let mirrors = [
                bitmap(&ctx, &reflect(side, side, &pixels, 50, Edge::Bottom).unwrap(), side, side)?,
                bitmap(&ctx, &reflect(side, side, &pixels, 50, Edge::Top).unwrap(), side, side)?,
                bitmap(&ctx, &reflect(side, side, &pixels, 50, Edge::Left).unwrap(), side, side)?,
                bitmap(&ctx, &reflect(side, side, &pixels, 50, Edge::Right).unwrap(), side, side)?,
            ];
            images.push(IconSet {
                normal: bitmap(&ctx, &pixels, side, side)?,
                mirrors,
            });
        }
        Ok(Self {
            ctx,
            brush,
            write,
            fonts,
            labels: Default::default(),
            images,
            pins: Default::default(),
            favorites: Default::default(),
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
    pub(super) unsafe fn rounded_stroke(&self, r: D2D_RECT_F, rad: f32, c: u32, a: f32, width: f32) {
        self.brush.SetColor(&color(c, a));
        self.ctx.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: rad,
                radiusY: rad,
            },
            &self.brush,
            width,
            None,
        );
    }
    pub(super) unsafe fn line(&self, p0: (f32, f32), p1: (f32, f32), width: f32, c: u32, a: f32) {
        self.brush.SetColor(&color(c, a));
        self.ctx.DrawLine(
            Vector2 { X: p0.0, Y: p0.1 },
            Vector2 { X: p1.0, Y: p1.1 },
            &self.brush,
            width,
            None,
        );
    }
    pub(super) unsafe fn finder_icon(&self, r: D2D_RECT_F) {
        let side = (r.right - r.left).min(r.bottom - r.top);
        if side <= 2.0 {
            return;
        }
        let rad = side * 0.225;
        // Soft macOS squircle drop shadow
        self.rounded(
            rect(r.left, r.top + side * 0.04, r.right, r.bottom + side * 0.04),
            rad,
            0x000000,
            0.28,
        );
        // Left-side Finder vibrant sky blue base
        self.rounded(r, rad, 0x1e8cff, 1.0);
        // Upper atmospheric blue glow
        self.rounded(
            rect(
                r.left + side * 0.03,
                r.top + side * 0.03,
                r.right - side * 0.03,
                r.top + side * 0.48,
            ),
            rad * 0.88,
            0x5ec6ff,
            0.42,
        );
        // Right-side silver-white Finder face clipped cleanly inside the squircle
        if let Ok(factory) = self.ctx.GetFactory() {
            let rr_desc = D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: rad,
                radiusY: rad,
            };
            if let Ok(clip_geo) = factory.CreateRoundedRectangleGeometry(&rr_desc) {
                let layer_params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: r,
                    geometricMask: std::mem::ManuallyDrop::new(Some(clip_geo.into())),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                self.ctx.PushLayer(&layer_params, None);
                let _ = std::mem::ManuallyDrop::into_inner(layer_params.geometricMask);
                let _ = std::mem::ManuallyDrop::into_inner(layer_params.opacityBrush);

                if let Ok(face) = factory.CreatePathGeometry() {
                    if let Ok(sink) = face.Open() {
                        let x_top = r.left + side * 0.56;
                        let x_nose_out = r.left + side * 0.455;
                        let x_nose_in = r.left + side * 0.535;
                        let x_bot = r.left + side * 0.515;
                        sink.BeginFigure(
                            Vector2 { X: x_top, Y: r.top },
                            D2D1_FIGURE_BEGIN_FILLED,
                        );
                        sink.AddLine(Vector2 { X: r.right, Y: r.top });
                        sink.AddLine(Vector2 { X: r.right, Y: r.bottom });
                        sink.AddLine(Vector2 { X: x_bot, Y: r.bottom });
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: Vector2 { X: r.left + side * 0.52, Y: r.top + side * 0.78 },
                            point2: Vector2 { X: r.left + side * 0.54, Y: r.top + side * 0.65 },
                            point3: Vector2 { X: x_nose_in, Y: r.top + side * 0.585 },
                        });
                        sink.AddLine(Vector2 { X: x_nose_out, Y: r.top + side * 0.585 });
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: Vector2 { X: r.left + side * 0.465, Y: r.top + side * 0.40 },
                            point2: Vector2 { X: r.left + side * 0.505, Y: r.top + side * 0.20 },
                            point3: Vector2 { X: x_top, Y: r.top },
                        });
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        let _ = sink.Close();
                        self.brush.SetColor(&color(0xf1f6fd, 1.0));
                        self.ctx.FillGeometry(&face, &self.brush, None);
                        // Soft cool shadow along the right edge for subtle 3D depth
                        self.fill(
                            rect(r.left + side * 0.50, r.top + side * 0.64, r.right, r.bottom),
                            0xdbe7f8,
                            0.35,
                        );
                    }
                }
                // Subtle nose contour line
                if let Ok(seam) = factory.CreatePathGeometry() {
                    if let Ok(sink) = seam.Open() {
                        sink.BeginFigure(
                            Vector2 { X: r.left + side * 0.555, Y: r.top + side * 0.04 },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: Vector2 { X: r.left + side * 0.505, Y: r.top + side * 0.22 },
                            point2: Vector2 { X: r.left + side * 0.465, Y: r.top + side * 0.40 },
                            point3: Vector2 { X: r.left + side * 0.455, Y: r.top + side * 0.585 },
                        });
                        sink.AddLine(Vector2 { X: r.left + side * 0.538, Y: r.top + side * 0.585 });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = sink.Close();
                        self.brush.SetColor(&color(0x163d6e, 0.28));
                        self.ctx
                            .DrawGeometry(&seam, &self.brush, (side * 0.028).max(1.2), None);
                    }
                }
                // Classic Finder eyes (vertical rounded ovals)
                let eye_w = side * 0.068;
                let eye_h = side * 0.145;
                let eye_y = r.top + side * 0.30;
                for eye_x in [r.left + side * 0.285, r.left + side * 0.675] {
                    self.rounded(
                        rect(eye_x, eye_y, eye_x + eye_w, eye_y + eye_h),
                        eye_w * 0.5,
                        0x17253a,
                        0.92,
                    );
                }
                // Classic Finder smiling arc
                if let Ok(smile) = factory.CreatePathGeometry() {
                    if let Ok(sink) = smile.Open() {
                        sink.BeginFigure(
                            Vector2 { X: r.left + side * 0.245, Y: r.top + side * 0.69 },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: Vector2 { X: r.left + side * 0.36, Y: r.top + side * 0.845 },
                            point2: Vector2 { X: r.left + side * 0.64, Y: r.top + side * 0.845 },
                            point3: Vector2 { X: r.left + side * 0.755, Y: r.top + side * 0.69 },
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = sink.Close();
                        self.brush.SetColor(&color(0x17253a, 0.90));
                        self.ctx
                            .DrawGeometry(&smile, &self.brush, (side * 0.048).max(2.0), None);
                    }
                }
                self.ctx.PopLayer();
            }
        }
        // Crisp glass rim on squircle
        self.rounded_stroke(
            rect(r.left + 0.6, r.top + 0.6, r.right - 0.6, r.bottom - 0.6),
            rad,
            0xffffff,
            0.34,
            1.0,
        );
    }
    pub(super) unsafe fn settings_icon(&self, r: D2D_RECT_F) {
        let side = (r.right - r.left).min(r.bottom - r.top);
        if side <= 2.0 {
            return;
        }
        let rad = side * 0.225;
        // Soft squircle drop shadow
        self.rounded(
            rect(r.left, r.top + side * 0.04, r.right, r.bottom + side * 0.04),
            rad,
            0x000000,
            0.28,
        );
        // Brushed macOS silver-graphite metal base
        self.rounded(r, rad, 0xbec5d1, 1.0);
        self.rounded(
            rect(r.left + 1.0, r.top + side * 0.45, r.right - 1.0, r.bottom - 1.0),
            rad * 0.88,
            0x8c95a6,
            0.78,
        );
        self.rounded(
            rect(r.left + 1.5, r.top + 1.2, r.right - 1.5, r.top + side * 0.46),
            rad * 0.88,
            0xf5f8ff,
            0.55,
        );
        // Precision dark metallic gear
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        let tooth_dist = side * 0.30;
        let tooth_w = side * 0.11;
        let tooth_h = side * 0.12;
        for step in 0..8 {
            let angle = (step as f32) * std::f32::consts::FRAC_PI_4;
            let tx = cx + angle.cos() * tooth_dist;
            let ty = cy + angle.sin() * tooth_dist;
            self.rounded(
                rect(tx - tooth_w * 0.5, ty - tooth_h * 0.5, tx + tooth_w * 0.5, ty + tooth_h * 0.5),
                tooth_w * 0.35,
                0x3b4252,
                0.95,
            );
        }
        // Outer dark steel ring
        let outer_r = side * 0.295;
        self.brush.SetColor(&color(0x3a4150, 0.96));
        self.ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: outer_r,
                radiusY: outer_r,
            },
            &self.brush,
        );
        // Inner machined silver ring
        let mid_r = side * 0.195;
        self.brush.SetColor(&color(0xd8dfe9, 0.96));
        self.ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: mid_r,
                radiusY: mid_r,
            },
            &self.brush,
        );
        // Center bore hole
        let bore_r = side * 0.095;
        self.brush.SetColor(&color(0x525b6e, 0.95));
        self.ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: bore_r,
                radiusY: bore_r,
            },
            &self.brush,
        );
        // Subtle rim specular highlight
        self.rounded_stroke(
            rect(r.left + 0.6, r.top + 0.6, r.right - 0.6, r.bottom - 0.6),
            rad,
            0xffffff,
            0.55,
            1.0,
        );
    }
    pub(super) unsafe fn music_icon(&self, r: D2D_RECT_F) {
        let side = (r.right - r.left).min(r.bottom - r.top);
        if side <= 2.0 {
            return;
        }
        let rad = side * 0.225;
        self.rounded(
            rect(r.left, r.top + side * 0.04, r.right, r.bottom + side * 0.04),
            rad,
            0x000000,
            0.28,
        );
        // Classic Apple Music coral-rose gradient approximation
        self.rounded(r, rad, 0xfb233b, 1.0);
        self.rounded(
            rect(r.left + 1.0, r.top + 1.0, r.right - 1.0, r.top + side * 0.56),
            rad * 0.88,
            0xff6a7b,
            0.62,
        );
        self.rounded(
            rect(r.left + 1.0, r.top + side * 0.52, r.right - 1.0, r.bottom - 1.0),
            rad * 0.88,
            0xd6154e,
            0.46,
        );
        // Crisp white beamed eighth notes
        let stem_w = (side * 0.088).max(2.6);
        let left_x = r.left + side * 0.36;
        let right_x = r.left + side * 0.68;
        let top_left_y = r.top + side * 0.255;
        let top_right_y = r.top + side * 0.195;
        let head_rx = side * 0.112;
        let head_ry = side * 0.086;
        let left_head_y = r.top + side * 0.725;
        let right_head_y = r.top + side * 0.665;
        // Slanted top beam
        if let Ok(factory) = self.ctx.GetFactory() {
            if let Ok(beam) = factory.CreatePathGeometry() {
                if let Ok(sink) = beam.Open() {
                    let beam_h = side * 0.125;
                    sink.BeginFigure(
                        Vector2 { X: left_x, Y: top_left_y },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLine(Vector2 { X: right_x + stem_w, Y: top_right_y });
                    sink.AddLine(Vector2 { X: right_x + stem_w, Y: top_right_y + beam_h });
                    sink.AddLine(Vector2 { X: left_x, Y: top_left_y + beam_h });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.brush.SetColor(&color(0xffffff, 0.98));
                    self.ctx.FillGeometry(&beam, &self.brush, None);
                }
            }
        }
        // Vertical stems
        self.rounded(
            rect(left_x, top_left_y, left_x + stem_w, left_head_y),
            stem_w * 0.4,
            0xffffff,
            0.98,
        );
        self.rounded(
            rect(right_x, top_right_y, right_x + stem_w, right_head_y),
            stem_w * 0.4,
            0xffffff,
            0.98,
        );
        // Oval note heads
        self.brush.SetColor(&color(0xffffff, 0.98));
        self.ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: left_x + stem_w - head_rx * 0.75, Y: left_head_y },
                radiusX: head_rx,
                radiusY: head_ry,
            },
            &self.brush,
        );
        self.ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: right_x + stem_w - head_rx * 0.75, Y: right_head_y },
                radiusX: head_rx,
                radiusY: head_ry,
            },
            &self.brush,
        );
        self.rounded_stroke(
            rect(r.left + 0.6, r.top + 0.6, r.right - 0.6, r.bottom - 0.6),
            rad,
            0xffffff,
            0.34,
            1.0,
        );
    }
    unsafe fn tooltip_pointer(&self, cx: f32, y_top: f32, fill_c: u32, alpha: f32, border_c: u32, border_a: f32) {
        let half_w = 5.5f32;
        let tip_h = 5.5f32;
        if let Ok(factory) = self.ctx.GetFactory() {
            if let Ok(tri) = factory.CreatePathGeometry() {
                if let Ok(sink) = tri.Open() {
                    sink.BeginFigure(
                        Vector2 { X: cx - half_w, Y: y_top - 0.8 },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLine(Vector2 { X: cx + half_w, Y: y_top - 0.8 });
                    sink.AddLine(Vector2 { X: cx, Y: y_top + tip_h });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.brush.SetColor(&color(fill_c, alpha));
                    self.ctx.FillGeometry(&tri, &self.brush, None);
                }
            }
            if let Ok(edge) = factory.CreatePathGeometry() {
                if let Ok(sink) = edge.Open() {
                    sink.BeginFigure(
                        Vector2 { X: cx - half_w, Y: y_top },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddLine(Vector2 { X: cx, Y: y_top + tip_h });
                    sink.AddLine(Vector2 { X: cx + half_w, Y: y_top });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sink.Close();
                    self.brush.SetColor(&color(border_c, border_a));
                    self.ctx.DrawGeometry(&edge, &self.brush, 0.9, None);
                }
            }
        }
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
    pub(super) unsafe fn icon(&self, n: usize, r: D2D_RECT_F, mirror: Option<Edge>) {
        let set = &self.images[n];
        let bmp = match mirror {
            Some(edge) => &set.mirrors[crate::pin_art::edge_index(edge)],
            None => &set.normal,
        };
        self.img(bmp, r, if mirror.is_some() { 0.5 } else { 1. });
    }
    unsafe fn prepare_pins(&self, s: &crate::scene::Scene) -> Result<()> {
        self.favorites.borrow_mut().retain(|generation, _| {
            s.smooth_pins.iter().take(crate::scene::smooth::VISIBLE)
                .any(|pin| pin.artwork.as_ref().is_some_and(|(_, art)| art.generation() == *generation))
        });
        let mut cache = self.pins.borrow_mut();
        cache.retain(|key, _| {
            (7..s.slots.len()).any(|i| s.pin_art(i).is_some_and(|a| a.generation() == *key))
        });
        for i in 7..s.slots.len() {
            if let Some(a) = s.pin_art(i) {
                if let std::collections::hash_map::Entry::Vacant(e) = cache.entry(a.generation()) {
                    let side = crate::pin_art::SIDE;
                    let mirrors = [
                        bitmap(&self.ctx, a.mirror_for(Edge::Bottom), side, side)?,
                        bitmap(&self.ctx, a.mirror_for(Edge::Top), side, side)?,
                        bitmap(&self.ctx, a.mirror_for(Edge::Left), side, side)?,
                        bitmap(&self.ctx, a.mirror_for(Edge::Right), side, side)?,
                    ];
                    e.insert(IconSet {
                        normal: bitmap(&self.ctx, a.pixels(), side, side)?,
                        mirrors,
                    });
                }
            }
        }
        Ok(())
    }
    pub(super) unsafe fn pin(&self, generation: u64, r: D2D_RECT_F, reflection: Option<Edge>) {
        if let Some(set) = self.pins.borrow().get(&generation) {
            let bmp = match reflection {
                Some(edge) => &set.mirrors[crate::pin_art::edge_index(edge)],
                None => &set.normal,
            };
            self.img(bmp, r, if reflection.is_some() { 0.5 } else { 1. });
        }
    }
    unsafe fn label(&self, r: D2D_RECT_F, text: &str, kind: usize, c: u32) -> Result<()> {
        self.label_at(r, text, kind, c, 0)
    }
    unsafe fn label_at(&self, r: D2D_RECT_F, text: &str, kind: usize, ink: u32, em: u32) -> Result<()> {
        let width = r.right - r.left;
        let height = r.bottom - r.top;
        let size = [(width * 64.).round() as u32, (height * 64.).round() as u32, em];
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
            if em != 0 && !utf.is_empty() {
                layout.SetFontSize(em as f32, DWRITE_TEXT_RANGE { startPosition: 0, length: utf.len() as u32 })?;
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                let ellipsis = self.write.CreateEllipsisTrimmingSign(&self.fonts[kind])?;
                layout.SetTrimming(&trimming, &ellipsis)?;
            }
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
        self.brush.SetColor(&color(ink, 1.));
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
    pub(super) unsafe fn draw(
        &self,
        v: View,
        c: Chrome<'_>,
        back: Option<&Back>,
        wallpaper: Option<&super::Wallpaper>,
    ) -> Result<()> {
        self.prepare_pins(c.scene)?;
        let edge_wp = wallpaper.map(|image| &image.bitmap);
        let themed = |fallback, field: fn(harbor_dock_theme::Palette) -> u32| {
            c.palette.map_or(fallback, field)
        };
        let scale = v.dpi as f32 / 96.;
        self.ctx.SetDpi(v.dpi as f32, v.dpi as f32);
        self.ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let [m11, m12, m21, m22, m31, m32] = v.backdrop_matrix();
        self.ctx.SetTransform(&Matrix3x2 {
            M11: m11,
            M12: m12,
            M21: m21,
            M22: m22,
            M31: m31,
            M32: m32,
        });
        self.ctx.BeginDraw();
        let is_light = c.palette.is_some_and(|p| {
            let pr = (p.plate >> 16) & 0xff;
            let pg = (p.plate >> 8) & 0xff;
            let pb = p.plate & 0xff;
            (pr + pg + pb) / 3 > 160
        });
        if c.scene.smooth.is_some() {
            self.ctx.Clear(Some(&color(0x152134, if v.edge { 0. } else { 1. })));
            self.ctx.SetTransform(&Matrix3x2::identity());
            self.smooth_plates(v, &c, is_light, wallpaper);
        } else if v.edge {
            // True per-pixel alpha transparent canvas: GPU anti-aliased glass pill, zero jagged edges
            self.ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let sf = c.scene.surface(v.dpi);
            let [l, t, r, b] = sf.bounds.map(|x| x as f32 / scale);
            let pad = if v.edge { 1.0 } else { 2.0 };
            let pill = if c.macos_style {
                rect(l + 1.5, t + 1.0, r - 1.5, b - 1.5)
            } else {
                rect(l + pad, t + pad, r - pad, b - pad)
            };
            let rad = if c.macos_style {
                17.5f32.min(((pill.bottom - pill.top) * 0.30).max(14.0))
            } else {
                (sf.radius_dip - pad).max(8.0)
            };
            // Soft anti-aliased ambient halo around pill
            if c.macos_style {
                let s1 = if is_light { 0.08 } else { 0.14 };
                let s2 = if is_light { 0.11 } else { 0.18 };
                let s3 = if is_light { 0.13 } else { 0.24 };
                self.rounded(
                    rect(pill.left - 3.0, pill.top + 2.0, pill.right + 3.0, pill.bottom + 4.0),
                    rad + 3.0,
                    0x000000,
                    s1,
                );
                self.rounded(
                    rect(pill.left - 1.5, pill.top + 1.5, pill.right + 1.5, pill.bottom + 2.5),
                    rad + 2.0,
                    0x000000,
                    s2,
                );
                self.rounded(
                    rect(pill.left - 0.5, pill.top + 1.0, pill.right + 0.5, pill.bottom + 1.5),
                    rad + 1.0,
                    0x000000,
                    s3,
                );
            } else {
                self.rounded(rect(l, t + 1.0, r, b), sf.radius_dip, 0x000000, 0.16);
                self.rounded(rect(l + 1.0, t + 1.5, r - 1.0, b - 0.5), sf.radius_dip - 1.0, 0x000000, 0.14);
            }
            let apply_tint = |factor: f32| {
                if let Some(palette) = c
                    .palette
                    .filter(|p| c.mode != Mode::Transparent || p.high_contrast)
                {
                    let tint_alpha = if palette.high_contrast {
                        0.92
                    } else {
                        (palette.alpha as f32 / 255.0) * factor
                    };
                    self.rounded(pill, rad, palette.plate, tint_alpha);
                }
            };
            match c.mode {
                Mode::Liquid => {
                    if let Some(wp) = edge_wp {
                        if let Ok(factory) = self.ctx.GetFactory() {
                            let rr = D2D1_ROUNDED_RECT {
                                rect: pill,
                                radiusX: rad,
                                radiusY: rad,
                            };
                            if let Ok(clip) = factory.CreateRoundedRectangleGeometry(&rr) {
                                let lp = D2D1_LAYER_PARAMETERS1 {
                                    contentBounds: pill,
                                    geometricMask: std::mem::ManuallyDrop::new(Some(clip.into())),
                                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                    maskTransform: Matrix3x2::identity(),
                                    opacity: 1.0,
                                    opacityBrush: std::mem::ManuallyDrop::new(None),
                                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                                };
                                self.ctx.PushLayer(&lp, None);
                                let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
                                let _ = std::mem::ManuallyDrop::into_inner(lp.opacityBrush);
                                self.img(wp, pill, if c.macos_style { 0.86 } else { 0.70 });
                                self.ctx.PopLayer();
                            }
                        }
                    }
                    let base = if is_light {
                        if c.macos_style { 0xf4f6fc } else { 0xf4f6fa }
                    } else if c.macos_style {
                        0x2a2f3d
                    } else {
                        0x15171c
                    };
                    let alpha = if edge_wp.is_some() {
                        if is_light {
                            if c.macos_style { 0.56 } else { 0.58 }
                        } else if c.macos_style {
                            0.58
                        } else {
                            0.54
                        }
                    } else if is_light {
                        if c.macos_style { 0.74 } else { 0.68 }
                    } else if c.macos_style {
                        0.72
                    } else {
                        0.62
                    };
                    self.rounded(pill, rad, base, alpha);
                    apply_tint(if c.macos_style { 0.24 } else { 0.45 });
                    // Subtle upper-half liquid glass highlight sheen
                    let top_band = rect(
                        pill.left + 6.0,
                        pill.top + 1.2,
                        pill.right - 6.0,
                        pill.top + (pill.bottom - pill.top) * if c.macos_style { 0.36 } else { 0.42 },
                    );
                    self.rounded(
                        top_band,
                        (rad - 2.0).max(6.0),
                        0xffffff,
                        if is_light {
                            if c.macos_style { 0.30 } else { 0.24 }
                        } else if c.macos_style {
                            0.14
                        } else {
                            0.07
                        },
                    );
                    if c.macos_style {
                        // Soft inner bottom reflection glow typical of macOS glass dock
                        let bot_band = rect(
                            pill.left + 10.0,
                            pill.bottom - 5.0,
                            pill.right - 10.0,
                            pill.bottom - 1.2,
                        );
                        self.rounded(
                            bot_band,
                            2.0,
                            0xffffff,
                            if is_light { 0.34 } else { 0.08 },
                        );
                        // macOS classic double-rim bevel: crisp outer dark edge + luminous inner glass hairline
                        self.rounded_stroke(
                            rect(pill.left - 0.4, pill.top - 0.4, pill.right + 0.4, pill.bottom + 0.4),
                            rad + 0.4,
                            0x000000,
                            if is_light { 0.18 } else { 0.52 },
                            1.0,
                        );
                    }
                    self.rounded_stroke(
                        rect(pill.left + 0.6, pill.top + 0.6, pill.right - 0.6, pill.bottom - 0.6),
                        rad,
                        0xffffff,
                        if is_light {
                            if c.macos_style { 0.86 } else { 0.68 }
                        } else if c.macos_style {
                            0.36
                        } else {
                            0.24
                        },
                        1.15,
                    );
                }
                Mode::Frosted => {
                    if let Some(wp) = edge_wp {
                        if let Ok(factory) = self.ctx.GetFactory() {
                            let rr = D2D1_ROUNDED_RECT {
                                rect: pill,
                                radiusX: rad,
                                radiusY: rad,
                            };
                            if let Ok(clip) = factory.CreateRoundedRectangleGeometry(&rr) {
                                let lp = D2D1_LAYER_PARAMETERS1 {
                                    contentBounds: pill,
                                    geometricMask: std::mem::ManuallyDrop::new(Some(clip.into())),
                                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                    maskTransform: Matrix3x2::identity(),
                                    opacity: 1.0,
                                    opacityBrush: std::mem::ManuallyDrop::new(None),
                                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                                };
                                self.ctx.PushLayer(&lp, None);
                                let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
                                let _ = std::mem::ManuallyDrop::into_inner(lp.opacityBrush);
                                self.img(wp, pill, 0.78);
                                self.ctx.PopLayer();
                            }
                        }
                    }
                    let base = if is_light {
                        0xf2f4fa
                    } else if c.macos_style {
                        0x262b38
                    } else {
                        0x1b1d23
                    };
                    let alpha = if edge_wp.is_some() {
                        if is_light { 0.68 } else { 0.66 }
                    } else if is_light {
                        0.82
                    } else if c.macos_style {
                        0.80
                    } else {
                        0.78
                    };
                    self.rounded(pill, rad, base, alpha);
                    apply_tint(if c.macos_style { 0.24 } else { 0.45 });
                    if c.macos_style {
                        self.rounded_stroke(
                            rect(pill.left - 0.4, pill.top - 0.4, pill.right + 0.4, pill.bottom + 0.4),
                            rad + 0.4,
                            0x000000,
                            if is_light { 0.16 } else { 0.48 },
                            1.0,
                        );
                    }
                    self.rounded_stroke(
                        rect(pill.left + 0.6, pill.top + 0.6, pill.right - 0.6, pill.bottom - 0.6),
                        rad,
                        0xffffff,
                        if is_light {
                            if c.macos_style { 0.82 } else { 0.55 }
                        } else if c.macos_style {
                            0.32
                        } else {
                            0.18
                        },
                        1.1,
                    );
                }
                Mode::Transparent => {
                    let base = if is_light { 0xffffff } else if c.macos_style { 0x222733 } else { 0x14161a };
                    self.rounded(pill, rad, base, if c.macos_style { 0.30 } else { 0.22 });
                    apply_tint(0.20);
                    self.rounded_stroke(
                        rect(pill.left + 0.6, pill.top + 0.6, pill.right - 0.6, pill.bottom - 0.6),
                        rad,
                        0xffffff,
                        if is_light { 0.52 } else if c.macos_style { 0.34 } else { 0.28 },
                        1.0,
                    );
                }
                Mode::Solid => {
                    let base = if is_light { 0xf5f5f7 } else if c.macos_style { 0x222630 } else { 0x1a1b1f };
                    self.rounded(pill, rad, base, 0.96);
                    apply_tint(if c.macos_style { 0.24 } else { 0.45 });
                    self.rounded_stroke(
                        rect(pill.left + 0.6, pill.top + 0.6, pill.right - 0.6, pill.bottom - 0.6),
                        rad,
                        if is_light { 0x1d1d1f } else { 0xffffff },
                        if is_light { 0.14 } else if c.macos_style { 0.24 } else { 0.14 },
                        1.1,
                    );
                }
            }
        } else {
            self.ctx.Clear(Some(&color(themed(0x132733, |p| p.background), 1.)));
            if let Some(back) = back {
                let [w, h] = wh(v.dpi);
                let whole = rect(0., 0., w as f32 / scale, h as f32 / scale);
                self.img(&back.bg, whole, 1.);
                if matches!(c.mode, Mode::Frosted | Mode::Liquid) {
                    self.img(&back.material, whole, 1.);
                } else if c.mode == Mode::Solid {
                    let sf = c.scene.surface(v.dpi);
                    let [l, t, r, b] = sf.bounds.map(|x| x as f32 / scale);
                    self.rounded(rect(l, t + 4., r, b + 4.), sf.radius_dip, 0x0b1018, 0.24);
                    self.rounded(rect(l, t, r, b), sf.radius_dip, 0x242a36, 0.94);
                    self.rounded_stroke(rect(l + 0.5, t + 0.5, r - 0.5, b - 0.5), sf.radius_dip, 0xffffff, 0.18, 1.15);
                }
            }
            if let Some(palette) = c
                .palette
                .filter(|p| c.mode != Mode::Transparent || p.high_contrast)
            {
                let sf = c.scene.surface(v.dpi);
                let [l, t, r, b] = sf.bounds.map(|x| x as f32 / scale);
                self.rounded(
                    rect(l, t, r, b),
                    sf.radius_dip,
                    palette.plate,
                    palette.alpha as f32 / 255.,
                );
            }
        }
        // Reset to identity DIP coordinates so icons, reflections, and tooltips stay upright on all 4 edges.
        self.ctx.SetTransform(&Matrix3x2 {
            M11: 1.,
            M22: 1.,
            ..Default::default()
        });
        super::artwork::dock(
            self,
            v,
            c.scene,
            scale,
            c.reflection && !c.macos_style,
            c.macos_style,
            is_light,
            c.palette.filter(|palette| palette.high_contrast).map(|palette| palette.text),
            c.selection,
        );
        let result = self.chrome(v, c);
        let end = self.ctx.EndDraw(None, None);
        result.and(end)
    }
    unsafe fn chrome(&self, v: View, c: Chrome<'_>) -> Result<()> {
        let themed = |fallback, field: fn(harbor_dock_theme::Palette) -> u32| {
            c.palette.map_or(fallback, field)
        };
        let to_rect = |r: [f32; 4]| rect(r[0], r[1], r[2], r[3]);
        if c.scene.smooth.is_some() {
            self.smooth_controls(v, &c)?;
        }
        if !v.edge {
            let badge = to_rect(v.dip_rect(20., 16., 169., 41.));
            self.rounded(badge, 10., themed(0x274454, |p| p.button), 1.);
            self.label(
                badge,
                if c.backdrop == Backdrop::Harbor {
                    "HARBOR  /  01     海湾"
                } else {
                    "HARBOR  /  02     折射网格"
                },
                0,
                themed(0xe7f0ed, |p| p.text),
            )?;
        }
        if !v.edge {
        if let Some(i) = c.scene.hot {
            let r = c.scene.slots[i];
            let h = crate::chrome::label_half(c.scene, i);
            let mut tip = to_rect(v.tooltip_dip_rect(r, h));
            if c.macos_style && (!v.edge || v.dock_edge == Edge::Bottom) {
                // Give 4 DIP extra room for the downward macOS pointer triangle
                tip.top = (tip.top - 4.0).max(1.0);
                tip.bottom -= 4.0;
            }
            let tip_rad = if c.macos_style { 7.5 } else { 8. };
            self.rounded(
                rect(tip.left - 1., tip.top + 1., tip.right + 1., tip.bottom + 2.),
                tip_rad + 1.,
                0x000000,
                0.22,
            );
            let (tip_bg, tip_border, tip_text) = if c.macos_style {
                let is_light = c.palette.is_some_and(|p| {
                    let pr = (p.plate >> 16) & 0xff;
                    let pg = (p.plate >> 8) & 0xff;
                    let pb = p.plate & 0xff;
                    (pr + pg + pb) / 3 > 160
                });
                if is_light {
                    (0xf5f7fc, 0x000000, 0x161b26)
                } else {
                    (0x282d3b, 0xffffff, 0xf8fafc)
                }
            } else {
                (
                    themed(0x1c1d22, |p| p.background),
                    0xffffff,
                    themed(0xffffff, |p| p.text),
                )
            };
            let tip_alpha = if c.macos_style { 0.92 } else { 0.92 };
            let border_alpha = if c.macos_style { 0.24 } else { 0.16 };
            self.rounded(tip, tip_rad, tip_bg, tip_alpha);
            self.rounded_stroke(
                rect(tip.left + 0.5, tip.top + 0.5, tip.right - 0.5, tip.bottom - 0.5),
                tip_rad,
                tip_border,
                border_alpha,
                1.0,
            );
            if c.macos_style && (!v.edge || v.dock_edge == Edge::Bottom) {
                let cx = (tip.left + tip.right) * 0.5;
                self.tooltip_pointer(cx, tip.bottom, tip_bg, tip_alpha, tip_border, border_alpha);
            }
            self.label(tip, c.scene.name(i), 1, tip_text)?;
        }
        }
        if v.edge {
            return Ok(());
        }
        self.fill(
            to_rect(v.dip_rect(0., 260., 860., 261.)),
            themed(0x49636c, |p| p.line),
            1.,
        );
        self.label(
            to_rect(v.dip_rect(24., 268., 535., 298.)),
            &c.title(),
            2,
            themed(0xf3f3ec, |p| p.text),
        )?;
        self.label(
            to_rect(v.dip_rect(24., 296., 548., 321.)),
            &c.hint(),
            3,
            themed(0xb6cbcf, |p| p.muted),
        )?;
        let id = match c.mode {
            Mode::Transparent => 101,
            Mode::Frosted => 102,
            Mode::Liquid => 103,
            Mode::Solid => 104,
        };
        for (l, r, n, t) in BUTTONS {
            let active = id == n;
            let b = to_rect(v.dip_rect(l as f32, 277., r as f32, 313.));
            self.rounded(
                b,
                10.,
                if active {
                    themed(0xc9e8dc, |p| p.active)
                } else {
                    themed(0x29424d, |p| p.button)
                },
                1.,
            );
            self.label(
                b,
                t,
                if active { 4 } else { 5 },
                if active {
                    themed(0x153c3b, |p| p.active_text)
                } else {
                    themed(0xe3edeb, |p| p.text)
                },
            )?;
        }
        Ok(())
    }
    pub(super) unsafe fn trash_icon(&self, r: D2D_RECT_F, has_items: bool) {
        let side = (r.right - r.left).min(r.bottom - r.top);
        if side <= 4.0 {
            return;
        }
        let cx = (r.left + r.right) * 0.5;
        let top_y = r.top + side * 0.16;
        let bot_y = r.bottom - side * 0.08;
        let top_rx = side * 0.34;
        let bot_rx = side * 0.255;
        let rim_ry = side * 0.085;
        let bot_ry = side * 0.068;

        // Ground contact shadow
        self.brush.SetColor(&color(0x000000, 0.30));
        self.ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: bot_y + side * 0.03 },
                radiusX: bot_rx * 1.12,
                radiusY: bot_ry * 1.18,
            },
            &self.brush,
        );

        // Translucent frosted metallic tapered cylinder body
        if let Ok(factory) = self.ctx.GetFactory() {
            if let Ok(body) = factory.CreatePathGeometry() {
                if let Ok(sink) = body.Open() {
                    sink.BeginFigure(
                        Vector2 { X: cx - top_rx, Y: top_y },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLine(Vector2 { X: cx + top_rx, Y: top_y });
                    sink.AddLine(Vector2 { X: cx + bot_rx, Y: bot_y });
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: Vector2 { X: cx + bot_rx * 0.55, Y: bot_y + bot_ry * 1.25 },
                        point2: Vector2 { X: cx - bot_rx * 0.55, Y: bot_y + bot_ry * 1.25 },
                        point3: Vector2 { X: cx - bot_rx, Y: bot_y },
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();

                    self.brush.SetColor(&color(0xb6c0cf, 0.72));
                    self.ctx.FillGeometry(&body, &self.brush, None);

                    // Clip mesh ribs and paper inside the bin silhouette
                    let layer_params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: r,
                        geometricMask: std::mem::ManuallyDrop::new(Some(body.clone().into())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    self.ctx.PushLayer(&layer_params, None);
                    let _ = std::mem::ManuallyDrop::into_inner(layer_params.geometricMask);
                    let _ = std::mem::ManuallyDrop::into_inner(layer_params.opacityBrush);

                    // Left highlight & right shading for brushed cylinder depth
                    self.fill(
                        rect(cx - top_rx, top_y, cx - top_rx * 0.15, bot_y + bot_ry),
                        0xf8fafc,
                        0.28,
                    );
                    self.fill(
                        rect(cx + top_rx * 0.25, top_y, cx + top_rx, bot_y + bot_ry),
                        0x1e2532,
                        0.26,
                    );

                    // Horizontal mesh rings
                    self.brush.SetColor(&color(0xffffff, 0.28));
                    for row in 1..=5 {
                        let t = row as f32 / 6.0;
                        let y = top_y + (bot_y - top_y) * t;
                        let rx = top_rx + (bot_rx - top_rx) * t;
                        self.ctx.DrawLine(
                            Vector2 { X: cx - rx, Y: y },
                            Vector2 { X: cx + rx, Y: y },
                            &self.brush,
                            0.85,
                            None,
                        );
                    }
                    // Vertical converging wire mesh ribs
                    self.brush.SetColor(&color(0x2d3646, 0.32));
                    for col in -3..=3 {
                        let f = col as f32 / 3.4;
                        self.ctx.DrawLine(
                            Vector2 { X: cx + top_rx * f, Y: top_y },
                            Vector2 { X: cx + bot_rx * f, Y: bot_y + bot_ry },
                            &self.brush,
                            0.9,
                            None,
                        );
                    }
                    self.ctx.PopLayer();

                    // Crisp metallic outer edge
                    self.brush.SetColor(&color(0xe2e8f0, 0.72));
                    self.ctx.DrawGeometry(&body, &self.brush, 1.0, None);
                }
            }
        }

        // Dark recessed interior well at the top opening
        self.brush.SetColor(&color(0x3a4354, 0.85));
        self.ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: top_y },
                radiusX: top_rx,
                radiusY: rim_ry,
            },
            &self.brush,
        );

        // Crumpled white paper sheets peeking out when Recycle Bin has items
        if has_items {
            for (ox, oy, rx, ry, col) in [
                (-0.14, -0.02, 0.14, 0.11, 0xe2e8f0),
                (0.11, -0.04, 0.15, 0.12, 0xf1f5f9),
                (-0.02, -0.06, 0.16, 0.11, 0xffffff),
            ] {
                self.brush.SetColor(&color(col, 0.96));
                self.ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx + side * ox,
                            Y: top_y + side * oy,
                        },
                        radiusX: side * rx,
                        radiusY: side * ry,
                    },
                    &self.brush,
                );
                self.brush.SetColor(&color(0x94a3b8, 0.45));
                self.ctx.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx + side * ox,
                            Y: top_y + side * oy,
                        },
                        radiusX: side * rx,
                        radiusY: side * ry,
                    },
                    &self.brush,
                    0.8,
                    None,
                );
            }
        }

        // Polished top metallic rim ring
        self.brush.SetColor(&color(0xf8fafc, 0.90));
        self.ctx.DrawEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: top_y },
                radiusX: top_rx,
                radiusY: rim_ry,
            },
            &self.brush,
            1.45,
            None,
        );
    }
}
