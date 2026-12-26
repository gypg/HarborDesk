//! Custom Direct2D + DirectWrite frosted-obsidian popup menu with cascading submenus,
//! inspired by Lume's `LumeWidgetMenu`. Returns the selected command ID (`0` if cancelled).

use super::wide;
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::null,
    sync::atomic::{AtomicBool, Ordering},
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

const MENU_CLASS: &str = "HarborDesk.ModernMenu.v1";
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 14.0;
const CARD_PAD_X: f32 = 6.0;
const CARD_PAD_Y: f32 = 6.0;
const ROW_H: f32 = 34.0;
const HEADER_H: f32 = 26.0;
const SEP_H: f32 = 9.0;
const CARD_RADIUS: f32 = 13.0;
const WM_MOUSELEAVE: u32 = 0x02A3;

static MENU_OPEN: AtomicBool = AtomicBool::new(false);

pub(super) fn is_open() -> bool {
    MENU_OPEN.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Open,
    Pin,
    Folder,
    Layers,
    Edge,
    Palette,
    Settings,
    Topmost,
    Power,
    Danger,
    Spark,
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

pub(super) fn widget_entries(language: harbor_app_preferences::Language) -> Vec<Entry> {
    use crate::actions::{widget_kind, PANELS};
    PANELS.iter().filter_map(|&(id, label, action)| {
        let kind = widget_kind(action)?;
        let (traditional, english, icon) = match kind {
            "clock" => ("時鐘與倒數計時", "Clock & Timer", Icon::Open),
            "weather" => ("天氣與地點", "Weather", Icon::Palette),
            "calendar" => ("日曆", "Calendar", Icon::Layers),
            "countdown" => ("倒數日", "Countdown Days", Icon::Layers),
            "todo" => ("今日待辦", "Today’s Tasks", Icon::Spark),
            "todo-all" => ("全部待辦", "All Tasks", Icon::Spark),
            "recurring" => ("重複日程與習慣", "Recurring Tasks & Habits", Icon::Spark),
            "pomodoro" => ("番茄鐘", "Pomodoro", Icon::Layers),
            "almanac" => ("黃曆", "Almanac", Icon::Layers),
            "moments" => ("時光相簿", "Moments", Icon::Palette),
            "spectrum" => ("音訊頻譜", "Audio Spectrum", Icon::Spark),
            "performance" => ("系統效能", "Performance", Icon::Edge),
            _ => (label, label, Icon::Layers),
        };
        Some(Entry::checked(
            id,
            harbor_app_preferences::tr(language, label, traditional, english),
            icon,
            harbor_studio::is_glass_widget_running(kind),
        ))
    }).collect()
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
            Entry::Header(s) => s,
            Entry::Action { label, .. } | Entry::Submenu { label, .. } => label,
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

        // 1. Soft multi-layer ambient drop shadow
        let shadow_mul = if dark { 1.0f32 } else { 0.58f32 };
        for (spread, dy, alpha) in [
            (10.0, 6.0, 0.055),
            (6.5, 4.0, 0.10),
            (3.2, 2.0, 0.15),
            (1.0, 1.0, 0.18),
        ] {
            let rr = D2D1_ROUNDED_RECT {
                rect: d2d_rect(
                    cx - spread,
                    cy + dy - spread * 0.5,
                    cx + card_w + spread,
                    cy + card_h + dy + spread * 0.7,
                ),
                radiusX: CARD_RADIUS + spread * 0.45,
                radiusY: CARD_RADIUS + spread * 0.45,
            };
            self.brush.SetColor(&rgba(0x000000, alpha * shadow_mul));
            self.rt.FillRoundedRectangle(&rr, &self.brush);
        }

        // 2. Theme-aware frosted glass card body + top sheen + hairline rim
        let card_rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(cx, cy, cx + card_w, cy + card_h),
            radiusX: CARD_RADIUS,
            radiusY: CARD_RADIUS,
        };
        let (body_hex, body_a) = if dark { (0x11151Eu32, 0.96f32) } else { (0xF8FAFDu32, 0.97f32) };
        self.brush.SetColor(&rgba(body_hex, body_a));
        self.rt.FillRoundedRectangle(&card_rr, &self.brush);

        if let Ok(stops) = self.rt.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: if dark { rgba(0xE2EEFF, 0.07) } else { rgba(0xFFFFFF, 0.85) },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.35,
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

        // 3. Draw entries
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
                    // Right submenu chevron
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
            Vector2 {
                X: cx + 2.2,
                Y: cy,
            },
            &self.brush,
            1.5,
            &self.round_stroke,
        );
        self.rt.DrawLine(
            Vector2 {
                X: cx + 2.2,
                Y: cy,
            },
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
            Icon::Open => {
                self.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(cx - 5.2, cy - 4.8, cx + 4.8, cy + 5.2),
                        radiusX: 2.2,
                        radiusY: 2.2,
                    },
                    &self.brush,
                    st,
                    None,
                );
                self.rt.DrawLine(
                    Vector2 {
                        X: cx - 0.5,
                        Y: cy + 0.5,
                    },
                    Vector2 {
                        X: cx + 4.5,
                        Y: cy - 4.5,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
            }
            Icon::Pin => {
                self.rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx,
                            Y: cy - 2.2,
                        },
                        radiusX: 3.3,
                        radiusY: 3.3,
                    },
                    &self.brush,
                    st,
                    None,
                );
                self.rt.DrawLine(
                    Vector2 {
                        X: cx,
                        Y: cy + 1.2,
                    },
                    Vector2 {
                        X: cx,
                        Y: cy + 5.8,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
            }
            Icon::Folder => {
                self.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(cx - 5.5, cy - 3.6, cx + 5.5, cy + 4.6),
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &self.brush,
                    st,
                    None,
                );
                self.rt.DrawLine(
                    Vector2 {
                        X: cx - 4.5,
                        Y: cy - 5.2,
                    },
                    Vector2 {
                        X: cx - 0.5,
                        Y: cy - 5.2,
                    },
                    &self.brush,
                    st,
                    &self.round_stroke,
                );
            }
            Icon::Layers => {
                for dy in [-3.2f32, 0.2, 3.6] {
                    self.rt.DrawLine(
                        Vector2 {
                            X: cx - 5.2,
                            Y: cy + dy,
                        },
                        Vector2 {
                            X: cx + 5.2,
                            Y: cy + dy,
                        },
                        &self.brush,
                        st,
                        &self.round_stroke,
                    );
                }
            }
            Icon::Edge => {
                self.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(cx - 5.6, cy - 4.6, cx + 5.6, cy + 4.6),
                        radiusX: 2.2,
                        radiusY: 2.2,
                    },
                    &self.brush,
                    st,
                    None,
                );
                self.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(cx - 3.6, cy + 1.5, cx + 3.6, cy + 3.2),
                        radiusX: 0.8,
                        radiusY: 0.8,
                    },
                    &self.brush,
                );
            }
            Icon::Palette | Icon::Spark => {
                self.rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 5.0,
                        radiusY: 5.0,
                    },
                    &self.brush,
                    st,
                    None,
                );
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx - 1.6,
                            Y: cy - 1.2,
                        },
                        radiusX: 1.2,
                        radiusY: 1.2,
                    },
                    &self.brush,
                );
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx + 1.8,
                            Y: cy - 0.8,
                        },
                        radiusX: 1.2,
                        radiusY: 1.2,
                    },
                    &self.brush,
                );
            }
            Icon::Settings => {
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
            Icon::Power | Icon::Danger => {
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
    let (cw, ch) = card_size(&entries, 176.0);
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
    let max_bottom = s.work.bottom.min(parent_card.bottom);
    let sy = (row_top_screen - (CARD_PAD_Y * s.scale).round() as i32 - pad_y)
        .clamp(s.work.top - pad_y, (max_bottom - total_h + pad_y).max(s.work.top - pad_y));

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
    show_with_pages(owner, anchor, entries, None)
}

pub(super) unsafe fn show_with_pages(
    owner: HWND, anchor: POINT, entries: Vec<Entry>, page_commands: Option<[u32; 2]>,
) -> u32 {
    show_inner(owner, anchor, entries, page_commands, &[])
}

pub(super) unsafe fn show_stash_page(
    owner: HWND, anchor: POINT, entries: Vec<Entry>, page_commands: [u32; 2], files: &[(u32, String)],
) -> u32 {
    show_inner(owner, anchor, entries, Some(page_commands), files)
}

unsafe fn show_inner(
    owner: HWND, anchor: POINT, entries: Vec<Entry>, page_commands: Option<[u32; 2]>, files: &[(u32, String)],
) -> u32 {
    use harbor_activity_island::stash;
    if entries.is_empty() || is_open() {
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
    let prefs = harbor_app_preferences::load_from_env();
    let scale = harbor_app_preferences::runtime::effective_dpi_scale(dpi, prefs.interface_scale);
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

    let (cw, ch) = card_size(&entries, 212.0);
    let scale = scale
        .min((work.right - work.left).max(1) as f32 / (cw + PAD_X * 2.0))
        .min((work.bottom - work.top).max(1) as f32 / (ch + PAD_Y * 2.0));
    let total_w = ((cw + PAD_X * 2.0) * scale).ceil() as i32;
    let total_h = ((ch + PAD_Y * 2.0) * scale).ceil() as i32;
    let pad_x = (PAD_X * scale).round() as i32;
    let pad_y = (PAD_Y * scale).round() as i32;

    // Prefer opening upward above bottom Dock; flip downward if near top edge
    let card_h_px = (ch * scale).round() as i32;
    let card_w_px = (cw * scale).round() as i32;
    let prefer_up = anchor.y + card_h_px + 12 > work.bottom || anchor.y > (work.top + work.bottom) / 2;
    let card_y = if prefer_up {
        (anchor.y - card_h_px - 8).max(work.top + 6)
    } else {
        (anchor.y + 8).min(work.bottom - card_h_px - 6)
    };
    let card_x = (anchor.x - card_w_px / 2).clamp(work.left + 8, (work.right - card_w_px - 8).max(work.left + 8));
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

    let theme_id = harbor_studio::bridge::load_studio_theme_id();
    let theme_meta = harbor_studio::bridge::find_studio_theme(&theme_id);
    let clean_hex = theme_meta.accent.trim().trim_start_matches('#');
    let accent_rgb = if clean_hex.len() == 6 {
        u32::from_str_radix(clean_hex, 16).unwrap_or(0x0A84FF)
    } else {
        0x0A84FF
    };

    let mut session = MenuSession {
        renderer,
        scale,
        dark: theme_meta.dark,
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

    MENU_OPEN.store(true, Ordering::Relaxed);
    ACTIVE.with(|c| *c.borrow_mut() = Some(&mut session as *mut MenuSession));

    paint_pane(&session, false);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    // Drain click bits from the right-click that opened the menu
    let _ = GetAsyncKeyState(VK_LBUTTON as i32);
    let _ = GetAsyncKeyState(VK_RBUTTON as i32);
    let opened_at = std::time::Instant::now();
    let mut l_was = (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0;
    let mut r_was = (GetAsyncKeyState(VK_RBUTTON as i32) as u16 & 0x8000) != 0;

    let mut msg: MSG = zeroed();
    let owner_visible = IsWindowVisible(owner) != 0;
    let mut pressed_row = None;
    let mut file_press: Option<stash::Press> = None;
    let mut drag_out = None;
    let mut wheel = 0;
    while !session.done && IsWindow(hwnd) != 0 && (!owner_visible || IsWindowVisible(owner) != 0) {
        while !session.done && PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam as i32);
                session.done = true;
                break;
            }
            if let Some(press) = &file_press {
                if GetCapture() != hwnd || matches!(msg.message, WM_CANCELMODE | WM_CAPTURECHANGED | WM_RBUTTONDOWN)
                    || (msg.message == WM_KEYDOWN && msg.wParam as u16 == VK_ESCAPE)
                {
                    session.done = true;
                    continue;
                }
                if matches!(msg.message, WM_KEYDOWN | WM_MOUSEWHEEL) { continue; }
                if msg.hwnd == hwnd && matches!(msg.message, WM_MOUSEMOVE | WM_LBUTTONUP) {
                    let moved = press.moved(msg.lParam as i16 as i32, (msg.lParam >> 16) as i16 as i32);
                    if moved {
                        if msg.message == WM_MOUSEMOVE && msg.wParam & 1 != 0 {
                            drag_out = file_press.take();
                        }
                        session.done = true;
                        continue;
                    }
                    if msg.message == WM_LBUTTONUP {
                        file_press = None;
                        ReleaseCapture();
                    }
                }
            }
            if let Some([previous, next]) = page_commands {
                let page = match msg.message {
                    WM_KEYDOWN if msg.wParam as u16 == VK_PRIOR => Some(previous),
                    WM_KEYDOWN if msg.wParam as u16 == VK_NEXT => Some(next),
                    WM_MOUSEWHEEL if msg.hwnd == hwnd => {
                        wheel += (msg.wParam >> 16) as i16 as i32;
                        if wheel.abs() < WHEEL_DELTA as i32 { continue; }
                        let command = if wheel > 0 { previous } else { next };
                        wheel = 0;
                        Some(command)
                    }
                    WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP if msg.hwnd == hwnd => {
                        let row = session.root.hit(msg.lParam as i16 as i32, (msg.lParam >> 16) as i16 as i32, scale);
                        if msg.message == WM_LBUTTONDOWN {
                            pressed_row = row;
                            if let Some(Entry::Action { id, .. }) = row.and_then(|idx| session.root.entries.get(idx)) {
                                if let Some((_, path)) = files.iter().find(|(command, _)| command == id) {
                                    file_press = Some(stash::Press::new(path.clone(), msg.lParam as i16 as i32, (msg.lParam >> 16) as i16 as i32));
                                    SetCapture(hwnd);
                                }
                            }
                        } else if msg.message != WM_LBUTTONUP || pressed_row.take() != row {
                            continue;
                        }
                        None
                    }
                    _ => None,
                };
                if let Some(command) = page {
                    if session.root.entries.iter().any(|entry| matches!(entry, Entry::Action { id, enabled: true, .. } if *id == command)) {
                        session.chosen = command;
                        session.done = true;
                    }
                    continue;
                }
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
        // Detect Escape or click outside BOTH root & submenu cards
        if (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0 || file_press.is_some() && GetCapture() != hwnd {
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

    if GetCapture() == hwnd { ReleaseCapture(); }
    close_submenu(&mut session);
    if IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
    ACTIVE.with(|c| *c.borrow_mut() = None);
    MENU_OPEN.store(false, Ordering::Relaxed);
    if let Some(press) = drag_out {
        if IsWindow(owner) != 0 && stash::files().contains(&press.path)
            && GetAsyncKeyState(VK_LBUTTON as i32) < 0 && GetAsyncKeyState(VK_ESCAPE as i32) >= 0
        {
            stash::drag_copy(owner, press);
        }
        return 0;
    }
    session.chosen
}
