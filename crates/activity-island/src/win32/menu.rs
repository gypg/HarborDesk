//! Direct2D + DirectWrite frosted-obsidian popup menu for the Dynamic Island,
//! matching HarborDock's Dock & Tray context menus. Supports cascading submenus,
//! soft ambient drop shadows, vector icons, and click-outside/Escape dismissal.

use crate::channel::wide;
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::null,
};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::RECT as WinRect,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::HDC as WinHdc,
        },
    },
};
use windows_numerics::{Matrix3x2, Vector2};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const MENU_CLASS: &str = "HarborDesk.IslandMenu.v1";
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 14.0;
const CARD_PAD_X: f32 = 6.0;
const CARD_PAD_Y: f32 = 6.0;
const ROW_H: f32 = 34.0;
const HEADER_H: f32 = 26.0;
const SEP_H: f32 = 9.0;
const CARD_RADIUS: f32 = 13.0;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_MENU_OUTSIDE: u32 = WM_APP + 0x512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Topmost,
    AutoHide,
    Scale,
    Studio,
    Center,
    Power,
}

#[derive(Clone, Debug)]
pub(super) enum Entry {
    Header(String),
    Separator,
    Action {
        id: u32,
        label: String,
        icon: Icon,
        checked: bool,
        danger: bool,
        enabled: bool,
    },
    Submenu {
        label: String,
        icon: Icon,
        children: Vec<Entry>,
    },
}

impl Entry {
    pub fn action(id: u32, label: impl Into<String>, icon: Icon) -> Self {
        Self::Action {
            id,
            label: label.into(),
            icon,
            checked: false,
            danger: false,
            enabled: true,
        }
    }

    pub fn checked(id: u32, label: impl Into<String>, icon: Icon, checked: bool) -> Self {
        Self::Action {
            id,
            label: label.into(),
            icon,
            checked,
            danger: false,
            enabled: true,
        }
    }

    pub fn danger(id: u32, label: impl Into<String>, icon: Icon) -> Self {
        Self::Action {
            id,
            label: label.into(),
            icon,
            checked: false,
            danger: true,
            enabled: true,
        }
    }

    pub fn submenu(label: impl Into<String>, icon: Icon, children: Vec<Entry>) -> Self {
        Self::Submenu {
            label: label.into(),
            icon,
            children,
        }
    }

    fn height(&self) -> f32 {
        match self {
            Self::Header(_) => HEADER_H,
            Self::Separator => SEP_H,
            Self::Action { .. } | Self::Submenu { .. } => ROW_H,
        }
    }

    fn interactive(&self) -> bool {
        match self {
            Self::Action { enabled, .. } => *enabled,
            Self::Submenu { children, .. } => !children.is_empty(),
            Self::Header(_) | Self::Separator => false,
        }
    }
}

fn estimate_width(entries: &[Entry], min_w: f32) -> f32 {
    let max_text = entries
        .iter()
        .map(|e| match e {
            Entry::Header(s) => s.as_str(),
            Entry::Action { label, .. } | Entry::Submenu { label, .. } => label.as_str(),
            Entry::Separator => "",
        })
        .map(|s| {
            s.chars()
                .map(|c| if c.is_ascii() { 7.4 } else { 13.5 })
                .sum::<f32>()
        })
        .fold(0.0f32, f32::max);
    (max_text + 76.0).clamp(min_w, 300.0)
}

fn card_size(entries: &[Entry], min_w: f32) -> (f32, f32) {
    let w = estimate_width(entries, min_w);
    let content_h: f32 = entries.iter().map(Entry::height).sum();
    (w, content_h + CARD_PAD_Y * 2.0)
}

fn row_bounds(entries: &[Entry], idx: usize, card_w: f32) -> (f32, f32, f32, f32) {
    let mut y = PAD_Y + CARD_PAD_Y;
    for e in entries.iter().take(idx) {
        y += e.height();
    }
    (
        PAD_X + CARD_PAD_X,
        y,
        card_w - CARD_PAD_X * 2.0,
        entries[idx].height(),
    )
}

struct MenuRenderer {
    _d2d: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    round_stroke: ID2D1StrokeStyle,
    write: IDWriteFactory,
    fmt_item: IDWriteTextFormat,
    fmt_header: IDWriteTextFormat,
}

impl MenuRenderer {
    unsafe fn new() -> Result<Self> {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = d2d.CreateDCRenderTarget(&props)?;
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = rt.CreateSolidColorBrush(&rgba(0xFFFFFF, 1.0), None)?;
        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
        };
        let round_stroke = d2d.CreateStrokeStyle(&stroke_props, None)?;
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

        let make_fmt = |size: f32, weight: i32| -> Result<IDWriteTextFormat> {
            let f = write.CreateTextFormat(
                w!("Microsoft YaHei UI"),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(ellipsis) = write.CreateEllipsisTrimmingSign(&f) {
                let _ = f.SetTrimming(&trim, &ellipsis);
            }
            Ok(f)
        };

        let fmt_item = make_fmt(13.0, 500)?;
        let fmt_header = make_fmt(11.0, 600)?;
        Ok(Self {
            _d2d: d2d,
            rt,
            brush,
            round_stroke,
            write,
            fmt_item,
            fmt_header,
        })
    }

    unsafe fn present(
        &self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        scale: f32,
        dark: bool,
        accent_rgb: u32,
        card_w: f32,
        card_h: f32,
        entries: &[Entry],
        hover: Option<usize>,
        open_sub: Option<usize>,
    ) {
        let total_w = ((card_w + PAD_X * 2.0) * scale).ceil().max(4.0) as i32;
        let total_h = ((card_h + PAD_Y * 2.0) * scale).ceil().max(4.0) as i32;
        let screen_dc = GetDC(0);
        let mem_dc = CreateCompatibleDC(screen_dc);
        ReleaseDC(0, screen_dc);
        if mem_dc == 0 {
            return;
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = total_w;
        bmi.bmiHeader.biHeight = -total_h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bmp == 0 || bits.is_null() {
            DeleteDC(mem_dc);
            return;
        }
        let old = SelectObject(mem_dc, bmp);
        let bind = WinRect {
            left: 0,
            top: 0,
            right: total_w,
            bottom: total_h,
        };
        if self.rt.BindDC(WinHdc(mem_dc as _), &bind).is_ok() {
            self.rt.BeginDraw();
            self.rt.SetTransform(&Matrix3x2::scale(scale, scale));
            self.rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            self.paint_card(dark, accent_rgb, card_w, card_h, entries, hover, open_sub);
            if self.rt.EndDraw(None, None).is_ok() {
                let shadow_mul = if dark { 1.0f32 } else { 0.56f32 };
                super::canvas::composite_smooth_shadow(
                    bits.cast::<u8>(),
                    total_w,
                    total_h,
                    scale,
                    PAD_X,
                    PAD_Y,
                    card_w,
                    card_h,
                    CARD_RADIUS,
                    shadow_mul,
                    0.5,
                    false,
                );
                let dst = POINT {
                    x: screen_x,
                    y: screen_y,
                };
                let sz = SIZE {
                    cx: total_w,
                    cy: total_h,
                };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(hwnd, 0, &dst, &sz, mem_dc, &src, 0, &blend, ULW_ALPHA);
            }
        }
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
    }

    unsafe fn paint_card(
        &self,
        dark: bool,
        accent_rgb: u32,
        card_w: f32,
        card_h: f32,
        entries: &[Entry],
        hover: Option<usize>,
        open_sub: Option<usize>,
    ) {
        let cx = PAD_X;
        let cy = PAD_Y;

        let card_rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(cx, cy, cx + card_w, cy + card_h),
            radiusX: CARD_RADIUS,
            radiusY: CARD_RADIUS,
        };
        let (body_hex, body_a) = if dark { (0x0E121Bu32, 0.96f32) } else { (0xF8FAFDu32, 0.97f32) };
        self.brush.SetColor(&rgba(body_hex, body_a));
        self.rt.FillRoundedRectangle(&card_rr, &self.brush);

        if let Ok(stops) = self.rt.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: if dark { rgba(0xE2EEFF, 0.07) } else { rgba(0xFFFFFF, 0.85) },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.38,
                    color: if dark { rgba(0xCBD5E1, 0.015) } else { rgba(0xF1F5F9, 0.15) },
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(body_hex, 0.0),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) {
            let lg = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: cx, Y: cy },
                endPoint: Vector2 {
                    X: cx,
                    Y: cy + card_h.min(96.0),
                },
            };
            if let Ok(grad) = self.rt.CreateLinearGradientBrush(&lg, None, &stops) {
                self.rt.FillRoundedRectangle(&card_rr, &grad);
            }
        }

        if let Ok(stops) = self.rt.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: if dark { rgba(0xFFFFFF, 0.18) } else { rgba(0x0F172A, 0.14) },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.55,
                    color: if dark { rgba(0xCBD5E1, 0.09) } else { rgba(0x0F172A, 0.10) },
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: if dark { rgba(0x94A3B8, 0.06) } else { rgba(0x0F172A, 0.12) },
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) {
            let lg = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: cx, Y: cy },
                endPoint: Vector2 {
                    X: cx,
                    Y: cy + card_h,
                },
            };
            if let Ok(grad) = self.rt.CreateLinearGradientBrush(&lg, None, &stops) {
                self.rt.DrawRoundedRectangle(&card_rr, &grad, 1.0, None);
            }
        }

        for (idx, entry) in entries.iter().enumerate() {
            let (rx, ry, rw, rh) = row_bounds(entries, idx, card_w);
            let is_hot = hover == Some(idx) || open_sub == Some(idx);
            match entry {
                Entry::Separator => {
                    let ly = ry + rh * 0.5;
                    self.brush.SetColor(&if dark {
                        rgba(0xFFFFFF, 0.085)
                    } else {
                        rgba(0x0F172A, 0.09)
                    });
                    self.rt.DrawLine(
                        Vector2 {
                            X: rx + 8.0,
                            Y: ly,
                        },
                        Vector2 {
                            X: rx + rw - 8.0,
                            Y: ly,
                        },
                        &self.brush,
                        1.0,
                        None,
                    );
                }
                Entry::Header(title) => {
                    self.draw_text(
                        title,
                        &self.fmt_header,
                        rx + 10.0,
                        ry,
                        rw - 20.0,
                        rh,
                        if dark { 0x7F8CA3 } else { 0x64748B },
                        0.95,
                    );
                }
                Entry::Action {
                    label,
                    icon,
                    checked,
                    danger,
                    enabled,
                    ..
                } => {
                    if is_hot && *enabled {
                        let fill = if *danger {
                            rgba(0xEF4444, if dark { 0.18 } else { 0.12 })
                        } else {
                            rgba(accent_rgb, if dark { 0.18 } else { 0.13 })
                        };
                        self.brush.SetColor(&fill);
                        self.rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: d2d_rect(rx, ry + 1.0, rx + rw, ry + rh - 1.0),
                                radiusX: 8.0,
                                radiusY: 8.0,
                            },
                            &self.brush,
                        );
                    }
                    let icon_cx = rx + 18.0;
                    let icon_cy = ry + rh * 0.5;
                    let icon_col = if !*enabled {
                        if dark { 0x5A6475 } else { 0x94A3B8 }
                    } else if *checked {
                        accent_rgb
                    } else if *danger {
                        if dark {
                            if is_hot { 0xFCA5A5 } else { 0xF87171 }
                        } else {
                            0xDC2626
                        }
                    } else if is_hot {
                        if dark { 0xF8FAFC } else { accent_rgb }
                    } else {
                        if dark { 0x94A3B8 } else { 0x475569 }
                    };
                    if *checked {
                        self.draw_check(icon_cx, icon_cy, accent_rgb);
                    } else {
                        self.draw_icon(*icon, icon_cx, icon_cy, icon_col);
                    }
                    let text_col = if !*enabled {
                        if dark { 0x5A6475 } else { 0x94A3B8 }
                    } else if *danger {
                        if dark {
                            if is_hot { 0xFECACA } else { 0xF87171 }
                        } else {
                            0xDC2626
                        }
                    } else if is_hot {
                        if dark { 0xFFFFFF } else { 0x0F172A }
                    } else {
                        if dark { 0xE2E8F0 } else { 0x1E293B }
                    };
                    self.draw_text(
                        label,
                        &self.fmt_item,
                        rx + 34.0,
                        ry,
                        rw - 46.0,
                        rh,
                        text_col,
                        0.98,
                    );
                }
                Entry::Submenu { label, icon, .. } => {
                    if is_hot {
                        self.brush
                            .SetColor(&rgba(accent_rgb, if dark { 0.18 } else { 0.13 }));
                        self.rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: d2d_rect(rx, ry + 1.0, rx + rw, ry + rh - 1.0),
                                radiusX: 8.0,
                                radiusY: 8.0,
                            },
                            &self.brush,
                        );
                    }
                    let icon_cx = rx + 18.0;
                    let icon_cy = ry + rh * 0.5;
                    self.draw_icon(
                        *icon,
                        icon_cx,
                        icon_cy,
                        if dark {
                            if is_hot { 0xF8FAFC } else { 0x94A3B8 }
                        } else if is_hot {
                            accent_rgb
                        } else {
                            0x475569
                        },
                    );
                    self.draw_text(
                        label,
                        &self.fmt_item,
                        rx + 34.0,
                        ry,
                        rw - 56.0,
                        rh,
                        if dark {
                            if is_hot { 0xFFFFFF } else { 0xE2E8F0 }
                        } else if is_hot {
                            0x0F172A
                        } else {
                            0x1E293B
                        },
                        0.98,
                    );
                    self.draw_chevron_right(
                        rx + rw - 14.0,
                        icon_cy,
                        if dark {
                            if is_hot { 0xFFFFFF } else { 0x7E8A9E }
                        } else if is_hot {
                            0x0F172A
                        } else {
                            0x64748B
                        },
                    );
                }
            }
        }
    }

    unsafe fn draw_check(&self, cx: f32, cy: f32, color: u32) {
        self.brush.SetColor(&rgba(color, 1.0));
        self.rt.DrawLine(
            Vector2 {
                X: cx - 4.2,
                Y: cy + 0.3,
            },
            Vector2 {
                X: cx - 1.2,
                Y: cy + 3.4,
            },
            &self.brush,
            1.8,
            &self.round_stroke,
        );
        self.rt.DrawLine(
            Vector2 {
                X: cx - 1.2,
                Y: cy + 3.4,
            },
            Vector2 {
                X: cx + 4.5,
                Y: cy - 3.2,
            },
            &self.brush,
            1.8,
            &self.round_stroke,
        );
    }

    unsafe fn draw_chevron_right(&self, cx: f32, cy: f32, color: u32) {
        self.brush.SetColor(&rgba(color, 0.95));
        self.rt.DrawLine(
            Vector2 {
                X: cx - 2.2,
                Y: cy - 3.8,
            },
            Vector2 { X: cx + 2.2, Y: cy },
            &self.brush,
            1.5,
            &self.round_stroke,
        );
        self.rt.DrawLine(
            Vector2 { X: cx + 2.2, Y: cy },
            Vector2 {
                X: cx - 2.2,
                Y: cy + 3.8,
            },
            &self.brush,
            1.5,
            &self.round_stroke,
        );
    }

    unsafe fn draw_icon(&self, icon: Icon, cx: f32, cy: f32, color: u32) {
        self.brush.SetColor(&rgba(color, 0.96));
        let st = 1.45;
        match icon {
            Icon::Topmost => {
                self.rt.DrawLine(
                    Vector2 {
                        X: cx - 4.8,
                        Y: cy - 4.4,
                    },
                    Vector2 {
                        X: cx + 4.8,
                        Y: cy - 4.4,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
                self.rt.DrawLine(
                    Vector2 {
                        X: cx,
                        Y: cy - 1.8,
                    },
                    Vector2 {
                        X: cx,
                        Y: cy + 5.0,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
                self.rt.DrawLine(
                    Vector2 {
                        X: cx - 3.0,
                        Y: cy + 1.2,
                    },
                    Vector2 {
                        X: cx,
                        Y: cy - 1.8,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
                self.rt.DrawLine(
                    Vector2 {
                        X: cx + 3.0,
                        Y: cy + 1.2,
                    },
                    Vector2 {
                        X: cx,
                        Y: cy - 1.8,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
            }
            Icon::AutoHide => {
                self.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(cx - 5.6, cy - 3.0, cx + 5.6, cy + 3.0),
                        radiusX: 3.0,
                        radiusY: 3.0,
                    },
                    &self.brush,
                    st,
                    None,
                );
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - 2.2, Y: cy },
                        radiusX: 1.3,
                        radiusY: 1.3,
                    },
                    &self.brush,
                );
            }
            Icon::Scale => {
                self.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(cx - 5.2, cy - 4.6, cx + 5.2, cy + 4.6),
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &self.brush,
                    st,
                    None,
                );
                self.rt.DrawLine(
                    Vector2 {
                        X: cx - 2.4,
                        Y: cy + 2.0,
                    },
                    Vector2 {
                        X: cx + 2.4,
                        Y: cy - 2.0,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
            }
            Icon::Studio => {
                self.rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 4.8,
                        radiusY: 4.8,
                    },
                    &self.brush,
                    st,
                    None,
                );
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 1.8,
                        radiusY: 1.8,
                    },
                    &self.brush,
                );
            }
            Icon::Center => {
                self.rt.DrawLine(
                    Vector2 {
                        X: cx,
                        Y: cy - 5.2,
                    },
                    Vector2 {
                        X: cx,
                        Y: cy + 5.2,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
                self.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(cx - 5.2, cy - 2.6, cx + 5.2, cy + 2.6),
                        radiusX: 2.6,
                        radiusY: 2.6,
                    },
                    &self.brush,
                    st,
                    None,
                );
            }
            Icon::Power => {
                self.rt.DrawLine(
                    Vector2 {
                        X: cx - 3.8,
                        Y: cy - 3.8,
                    },
                    Vector2 {
                        X: cx + 3.8,
                        Y: cy + 3.8,
                    },
                    &self.brush,
                    1.6,
                    &self.round_stroke,
                );
                self.rt.DrawLine(
                    Vector2 {
                        X: cx + 3.8,
                        Y: cy - 3.8,
                    },
                    Vector2 {
                        X: cx - 3.8,
                        Y: cy + 3.8,
                    },
                    &self.brush,
                    1.6,
                    &self.round_stroke,
                );
            }
        }
    }

    unsafe fn draw_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: u32,
        alpha: f32,
    ) {
        if text.is_empty() || w <= 1.0 || h <= 1.0 {
            return;
        }
        let wide_str = HSTRING::from(text);
        if let Ok(layout) = self.write.CreateTextLayout(&wide_str, fmt, w, h) {
            self.brush.SetColor(&rgba(color, alpha));
            self.rt.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

fn d2d_rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn rgba(rgb: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

fn load_island_menu_theme() -> (bool, u32) {
    let Some(base) = harbor_app_preferences::local_app_data_from_env() else {
        return (true, 0x0A84FF);
    };
    let path = base.join("HarborDesk").join("Studio").join("studio_theme.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return (true, 0x0A84FF);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (true, 0x0A84FF);
    };
    match val.get("theme").and_then(|v| v.as_str()).unwrap_or("obsidian") {
        "porcelain" => (false, 0x0A84FF),
        "warm-sand" => (false, 0xD97706),
        "nordic-slate" => (true, 0x38BDF8),
        "matcha-mist" => (true, 0x34D399),
        "amber-espresso" => (true, 0xF59E0B),
        "lume-violet" => (true, 0x8B7CF6),
        _ => (true, 0x0A84FF),
    }
}

struct Pane {
    hwnd: HWND,
    entries: Vec<Entry>,
    card_w: f32,
    card_h: f32,
    screen_x: i32,
    screen_y: i32,
    hover: Option<usize>,
}

impl Pane {
    fn hit(&self, client_x: i32, client_y: i32, scale: f32) -> Option<usize> {
        let dx = client_x as f32 / scale;
        let dy = client_y as f32 / scale;
        for (idx, entry) in self.entries.iter().enumerate() {
            if !entry.interactive() {
                continue;
            }
            let (rx, ry, rw, rh) = row_bounds(&self.entries, idx, self.card_w);
            if dx >= rx && dx <= rx + rw && dy >= ry && dy <= ry + rh {
                return Some(idx);
            }
        }
        None
    }

    fn card_screen_rect(&self, scale: f32) -> RECT {
        let px = (PAD_X * scale).round() as i32;
        let py = (PAD_Y * scale).round() as i32;
        let cw = (self.card_w * scale).round() as i32;
        let ch = (self.card_h * scale).round() as i32;
        RECT {
            left: self.screen_x + px,
            top: self.screen_y + py,
            right: self.screen_x + px + cw,
            bottom: self.screen_y + py + ch,
        }
    }
}

struct MenuSession {
    renderer: MenuRenderer,
    scale: f32,
    dark: bool,
    accent_rgb: u32,
    work: RECT,
    root: Pane,
    sub: Option<(usize, Pane)>,
    chosen: u32,
    done: bool,
}

thread_local! {
    static ACTIVE: RefCell<Option<*mut MenuSession>> = const { RefCell::new(None) };
}

unsafe extern "system" fn menu_outside_mouse_hook(
    code: i32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32
        && matches!(w as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
    {
        let pt = (*(l as *const MSLLHOOKSTRUCT)).pt;
        if let Some(s) = session_mut() {
            let in_rect = |r: RECT| {
                pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
            };
            let in_root = in_rect(s.root.card_screen_rect(s.scale));
            let in_sub = s
                .sub
                .as_ref()
                .is_some_and(|(_, p)| in_rect(p.card_screen_rect(s.scale)));
            if !in_root && !in_sub {
                s.done = true;
                PostMessageW(s.root.hwnd, WM_MENU_OUTSIDE, 0, 0);
            }
        }
    }
    CallNextHookEx(0, code, w, l)
}

unsafe fn session_mut<'a>() -> Option<&'a mut MenuSession> {
    ACTIVE.with(|c| c.borrow().and_then(|p| p.as_mut()))
}

unsafe fn paint_pane(s: &MenuSession, is_sub: bool) {
    if is_sub {
        if let Some((_, ref pane)) = s.sub {
            s.renderer.present(
                pane.hwnd,
                pane.screen_x,
                pane.screen_y,
                s.scale,
                s.dark,
                s.accent_rgb,
                pane.card_w,
                pane.card_h,
                &pane.entries,
                pane.hover,
                None,
            );
        }
    } else {
        let open_sub = s.sub.as_ref().map(|(i, _)| *i);
        s.renderer.present(
            s.root.hwnd,
            s.root.screen_x,
            s.root.screen_y,
            s.scale,
            s.dark,
            s.accent_rgb,
            s.root.card_w,
            s.root.card_h,
            &s.root.entries,
            s.root.hover,
            open_sub,
        );
    }
}

unsafe fn close_submenu(s: &mut MenuSession) {
    if let Some((_, pane)) = s.sub.take() {
        if IsWindow(pane.hwnd) != 0 {
            DestroyWindow(pane.hwnd);
        }
        paint_pane(s, false);
    }
}

unsafe fn open_submenu(s: &mut MenuSession, parent_idx: usize, module: HINSTANCE, owner: HWND) {
    if s.sub.as_ref().is_some_and(|(i, _)| *i == parent_idx) {
        return;
    }
    close_submenu(s);
    let Some(Entry::Submenu { children, .. }) = s.root.entries.get(parent_idx) else {
        return;
    };
    if children.is_empty() {
        return;
    }
    let entries = children.clone();
    let (cw, ch) = card_size(&entries, 148.0);
    let total_w = ((cw + PAD_X * 2.0) * s.scale).ceil() as i32;
    let total_h = ((ch + PAD_Y * 2.0) * s.scale).ceil() as i32;
    let parent_card = s.root.card_screen_rect(s.scale);
    let (_, ry, _, _) = row_bounds(&s.root.entries, parent_idx, s.root.card_w);
    let row_top_screen = s.root.screen_y + (ry * s.scale).round() as i32;
    let pad_x = (PAD_X * s.scale).round() as i32;
    let pad_y = (PAD_Y * s.scale).round() as i32;
    let overlap = (6.0 * s.scale).round() as i32;

    let right_x = parent_card.right - overlap - pad_x;
    let left_x = parent_card.left + overlap - total_w + pad_x;
    let sx = if right_x + total_w - pad_x <= s.work.right {
        right_x
    } else {
        left_x.max(s.work.left - pad_x)
    };
    let sy = (row_top_screen - (CARD_PAD_Y * s.scale).round() as i32 - pad_y).clamp(
        s.work.top - pad_y,
        (s.work.bottom - total_h + pad_y).max(s.work.top - pad_y),
    );

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
        wide(MENU_CLASS).as_ptr(),
        wide("").as_ptr(),
        WS_POPUP,
        sx,
        sy,
        total_w,
        total_h,
        owner,
        0,
        module,
        null(),
    );
    if hwnd == 0 {
        return;
    }
    s.sub = Some((
        parent_idx,
        Pane {
            hwnd,
            entries,
            card_w: cw,
            card_h: ch,
            screen_x: sx,
            screen_y: sy,
            hover: None,
        },
    ));
    paint_pane(s, false);
    paint_pane(s, true);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(s) = session_mut() else {
        return DefWindowProcW(hwnd, msg, w, l);
    };
    let is_sub = s.sub.as_ref().is_some_and(|(_, p)| p.hwnd == hwnd);
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_MENU_OUTSIDE => {
            s.done = true;
            0
        }
        WM_SETCURSOR => {
            let has_hover = if is_sub {
                s.sub.as_ref().and_then(|(_, p)| p.hover).is_some()
            } else {
                s.root.hover.is_some()
            };
            SetCursor(LoadCursorW(0, if has_hover { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_MOUSEMOVE => {
            let cx = l as i16 as i32;
            let cy = (l >> 16) as i16 as i32;
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut tme);
            let scale = s.scale;
            if is_sub {
                if let Some((_, ref mut pane)) = s.sub {
                    let next = pane.hit(cx, cy, scale);
                    if pane.hover != next {
                        pane.hover = next;
                        paint_pane(s, true);
                    }
                }
            } else {
                let next = s.root.hit(cx, cy, scale);
                if s.root.hover != next {
                    s.root.hover = next;
                    if let Some(idx) = next {
                        if matches!(s.root.entries.get(idx), Some(Entry::Submenu { .. })) {
                            let module = GetModuleHandleW(null());
                            let root_hwnd = s.root.hwnd;
                            open_submenu(s, idx, module, root_hwnd);
                        } else {
                            close_submenu(s);
                            paint_pane(s, false);
                        }
                    } else {
                        paint_pane(s, false);
                    }
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            if is_sub {
                if let Some((_, ref mut pane)) = s.sub {
                    if pane.hover.take().is_some() {
                        paint_pane(s, true);
                    }
                }
            } else if s.root.hover.take().is_some() {
                paint_pane(s, false);
            }
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let cx = l as i16 as i32;
            let cy = (l >> 16) as i16 as i32;
            let scale = s.scale;
            if is_sub {
                if let Some((_, ref pane)) = s.sub {
                    if let Some(idx) = pane.hit(cx, cy, scale) {
                        if let Some(Entry::Action { id, enabled: true, .. }) = pane.entries.get(idx) {
                            s.chosen = *id;
                            s.done = true;
                        }
                    }
                }
            } else if let Some(idx) = s.root.hit(cx, cy, scale) {
                match s.root.entries.get(idx) {
                    Some(Entry::Action { id, enabled: true, .. }) => {
                        s.chosen = *id;
                        s.done = true;
                    }
                    Some(Entry::Submenu { .. }) => {
                        let module = GetModuleHandleW(null());
                        let root_hwnd = s.root.hwnd;
                        open_submenu(s, idx, module, root_hwnd);
                    }
                    _ => {}
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn step_hover(entries: &[Entry], current: Option<usize>, delta: isize) -> Option<usize> {
    let valid: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e.interactive().then_some(i))
        .collect();
    if valid.is_empty() {
        return None;
    }
    match current.and_then(|cur| valid.iter().position(|&v| v == cur)) {
        Some(pos) => {
            let next = (pos as isize + delta).rem_euclid(valid.len() as isize) as usize;
            Some(valid[next])
        }
        None => Some(if delta >= 0 {
            valid[0]
        } else {
            *valid.last().unwrap()
        }),
    }
}

pub(super) unsafe fn show(owner: HWND, anchor: POINT, entries: Vec<Entry>) -> u32 {
    if entries.is_empty() {
        return 0;
    }
    let Ok(renderer) = MenuRenderer::new() else {
        return 0;
    };
    let module = GetModuleHandleW(null());
    let cls_name = wide(MENU_CLASS);
    let cls = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(menu_proc),
        hInstance: module,
        hCursor: LoadCursorW(0, IDC_ARROW),
        hbrBackground: 0,
        lpszClassName: cls_name.as_ptr(),
        ..zeroed()
    };
    let _ = RegisterClassW(&cls);

    let dpi = GetDpiForWindow(owner).max(96);
    let scale = dpi as f32 / 96.0;
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    let work = if GetMonitorInfoW(mon, &mut mi) != 0 {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }
    };

    let (cw, ch) = card_size(&entries, 224.0);
    let total_w = ((cw + PAD_X * 2.0) * scale).ceil() as i32;
    let total_h = ((ch + PAD_Y * 2.0) * scale).ceil() as i32;
    let pad_x = (PAD_X * scale).round() as i32;
    let pad_y = (PAD_Y * scale).round() as i32;
    let card_h_px = (ch * scale).round() as i32;
    let card_w_px = (cw * scale).round() as i32;

    let open_down = anchor.y + card_h_px + 10 <= work.bottom;
    let card_y = if open_down {
        (anchor.y + 6).max(work.top + 6)
    } else {
        (anchor.y - card_h_px - 6).max(work.top + 6)
    };
    let card_x = (anchor.x - card_w_px / 2).clamp(work.left + 8, work.right - card_w_px - 8);
    let sx = card_x - pad_x;
    let sy = card_y - pad_y;

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
        cls_name.as_ptr(),
        wide("").as_ptr(),
        WS_POPUP,
        sx,
        sy,
        total_w,
        total_h,
        owner,
        0,
        module,
        null(),
    );
    if hwnd == 0 {
        return 0;
    }

    let (dark, accent_rgb) = load_island_menu_theme();
    let mut session = MenuSession {
        renderer,
        scale,
        dark,
        accent_rgb,
        work,
        root: Pane {
            hwnd,
            entries,
            card_w: cw,
            card_h: ch,
            screen_x: sx,
            screen_y: sy,
            hover: None,
        },
        sub: None,
        chosen: 0,
        done: false,
    };

    ACTIVE.with(|c| *c.borrow_mut() = Some(&mut session as *mut MenuSession));
    paint_pane(&session, false);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);

    let outside_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(menu_outside_mouse_hook), module, 0);
    let initial_fg = GetForegroundWindow();
    let _ = GetAsyncKeyState(VK_LBUTTON as i32);
    let _ = GetAsyncKeyState(VK_RBUTTON as i32);
    let opened_at = std::time::Instant::now();
    let mut l_was = (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0;
    let mut r_was = (GetAsyncKeyState(VK_RBUTTON as i32) as u16 & 0x8000) != 0;

    let mut msg: MSG = zeroed();
    while !session.done && IsWindow(hwnd) != 0 {
        while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam as i32);
                session.done = true;
                break;
            }
            if msg.message == WM_KEYDOWN {
                match msg.wParam as u16 {
                    VK_ESCAPE => {
                        if session.sub.is_some() {
                            close_submenu(&mut session);
                        } else {
                            session.done = true;
                        }
                        continue;
                    }
                    VK_UP | VK_DOWN => {
                        let delta = if msg.wParam as u16 == VK_DOWN { 1 } else { -1 };
                        if let Some((_, ref mut pane)) = session.sub {
                            pane.hover = step_hover(&pane.entries, pane.hover, delta);
                            paint_pane(&session, true);
                        } else {
                            session.root.hover =
                                step_hover(&session.root.entries, session.root.hover, delta);
                            paint_pane(&session, false);
                        }
                        continue;
                    }
                    VK_RIGHT => {
                        if session.sub.is_none() {
                            if let Some(idx) = session.root.hover {
                                if matches!(session.root.entries.get(idx), Some(Entry::Submenu { .. })) {
                                    open_submenu(&mut session, idx, module, hwnd);
                                    if let Some((_, ref mut pane)) = session.sub {
                                        pane.hover = step_hover(&pane.entries, None, 1);
                                        paint_pane(&session, true);
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    VK_LEFT => {
                        if session.sub.is_some() {
                            close_submenu(&mut session);
                        }
                        continue;
                    }
                    VK_RETURN => {
                        if let Some((_, ref pane)) = session.sub {
                            if let Some(idx) = pane.hover {
                                if let Some(Entry::Action { id, enabled: true, .. }) =
                                    pane.entries.get(idx)
                                {
                                    session.chosen = *id;
                                    session.done = true;
                                }
                            }
                        } else if let Some(idx) = session.root.hover {
                            match session.root.entries.get(idx) {
                                Some(Entry::Action { id, enabled: true, .. }) => {
                                    session.chosen = *id;
                                    session.done = true;
                                }
                                Some(Entry::Submenu { .. }) => {
                                    open_submenu(&mut session, idx, module, hwnd);
                                }
                                _ => {}
                            }
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if session.done {
            break;
        }
        if (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0 {
            session.done = true;
            break;
        }
        let fg_now = GetForegroundWindow();
        if initial_fg != 0 && fg_now != 0 && fg_now != initial_fg && fg_now != hwnd {
            session.done = true;
            break;
        }
        let l_state = GetAsyncKeyState(VK_LBUTTON as i32) as u16;
        let r_state = GetAsyncKeyState(VK_RBUTTON as i32) as u16;
        let l_down = (l_state & 0x8000) != 0;
        let r_down = (r_state & 0x8000) != 0;
        let l_fresh = (l_down && !l_was) || (l_state & 0x0001) != 0;
        let r_fresh = (r_down && !r_was) || (r_state & 0x0001) != 0;
        l_was = l_down;
        r_was = r_down;
        if (l_fresh || r_fresh) && opened_at.elapsed() >= std::time::Duration::from_millis(120) {
            let mut pt: POINT = zeroed();
            if GetCursorPos(&mut pt) != 0 {
                let in_rect = |r: RECT| {
                    pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
                };
                let in_root = in_rect(session.root.card_screen_rect(session.scale));
                let in_sub = session
                    .sub
                    .as_ref()
                    .is_some_and(|(_, p)| in_rect(p.card_screen_rect(session.scale)));
                if !in_root && !in_sub {
                    session.done = true;
                    break;
                }
            }
        }
        MsgWaitForMultipleObjectsEx(0, null(), 16, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    }

    if outside_hook != 0 {
        UnhookWindowsHookEx(outside_hook);
    }
    close_submenu(&mut session);
    if IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
    ACTIVE.with(|c| *c.borrow_mut() = None);
    session.chosen
}
