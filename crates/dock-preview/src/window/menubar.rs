//! Native Direct2D + DirectWrite macOS-style top menu bar (`HarborDesk.MacMenuBar.v1`).
//! Hosted in-process inside `HarborDock.exe` as an optional desktop style alongside
//! the existing Harbor Fusion style (Dock + Activity Island).

mod reminder;

use super::{modern_menu, volume_flyout, wide};
use reminder::Banner;
use harbor_activity_island::activities::{Activity, Command, Focus, Frame, Session};
use harbor_activity_island::progress::Gauge;
use harbor_activity_island::stash;
use harbor_app_preferences::bar_layout::{BarAction, BarLayout};
use harbor_app_preferences::{runtime::preferences_changed_message, shell_state, tr, Language};
use harbor_performance_panel::{compact_system_sampler, shared_system_sampler, Metrics, SamplingSubscription, WindowsSampler};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::atomic::{AtomicIsize, Ordering},
    time::{Duration, Instant},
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
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::GetLocalTime,
        Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
    UI::{
        HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
        Shell::DragAcceptFiles,
        Input::KeyboardAndMouse::{
            GetCapture, GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_SHIFT,
        },
        WindowsAndMessaging::*,
    },
};

pub const WINDOW_CLASS: &str = "HarborDesk.MacMenuBar.v1";
pub const CMD_RELOAD_THEME: usize = 8101;
pub const CMD_SYNC_TOPMOST: usize = 8102;
pub const CMD_SYNC_AUTO_HIDE: usize = 8104;
pub const CMD_OPEN_VOLUME_FLYOUT: usize = 8105;
pub const CMD_SYNC_LAYOUT: usize = 8106;

static WHEEL_BAR_HWND: AtomicIsize = AtomicIsize::new(0);
static WHEEL_HOOK: AtomicIsize = AtomicIsize::new(0);

const BAR_H_DIP: f32 = 28.0;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_APPBAR_CALLBACK: u32 = WM_APP + 410;
const TIMER_POLL: usize = 8150;
const TIMER_FS: usize = 8151;
const TIMER_ANIM: usize = 8152;
const DOCK_CLASS: &str = "HarborDesk.IndependentDock.Interactive";
const MENU_APP_CENTER: u32 = 9101;
const MENU_APP_MAX_RESTORE: u32 = 9102;
const MENU_APP_MINIMIZE: u32 = 9103;
const MENU_APP_CLOSE: u32 = 9104;
const MENU_BRAND_ABOUT_PERF: u32 = 9110;
const MENU_BRAND_LOCK: u32 = 9111;
const MENU_BRAND_WALLPAPER: u32 = 9112;
const MENU_MEDIA_TOGGLE: u32 = 9130;
const MENU_MEDIA_PREV: u32 = 9131;
const MENU_MEDIA_NEXT: u32 = 9132;
const MENU_FOCUS: u32 = 9133;
const MENU_RESET_FOCUS: u32 = 9134;
const MENU_ACTIVITY: u32 = 9200;
const MENU_SOURCE: u32 = 9300;
const MENU_WIDGET_STUDIO: u32 = 9146;
const MENU_WIDGET_CLOSE_ALL: u32 = 9147;
const MENU_STASH: u32 = 9148;

const ABM_NEW: u32 = 0x0000_0000;
const ABM_REMOVE: u32 = 0x0000_0001;
const ABM_QUERYPOS: u32 = 0x0000_0002;
const ABM_SETPOS: u32 = 0x0000_0003;
const ABM_WINDOWPOSCHANGED: u32 = 0x0000_0009;
const ABE_TOP: u32 = 1;
const ABN_POSCHANGED: usize = 0x0000_0001;
const ABN_FULLSCREENAPP: usize = 0x0000_0002;

#[repr(C)]
struct AppBarData {
    cb_size: u32,
    hwnd: HWND,
    callback_message: u32,
    edge: u32,
    rc: RECT,
    lparam: LPARAM,
}

const _: () = assert!(size_of::<AppBarData>() == 48);

#[link(name = "shell32")]
extern "system" {
    fn SHAppBarMessage(dw_message: u32, p_data: *mut AppBarData) -> usize;
}

#[link(name = "user32")]
extern "system" {
    fn LockWorkStation() -> i32;
}

#[derive(Clone, Copy, Debug)]
struct DipRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl DipRect {
    fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }

    fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

#[derive(Clone, Debug)]
struct HitItem {
    action: BarAction,
    rect: DipRect,
    label: String,
    bold: bool,
}

fn hit_at(items: &[HitItem], scale: f32, point: LPARAM) -> Option<BarAction> {
    let left = (point & 0xFFFF) as i16 as f32 / scale;
    let top = ((point >> 16) & 0xFFFF) as i16 as f32 / scale;
    items.iter().find(|item| item.rect.contains(left, top)).map(|item| item.action)
}

fn media_track(item: &HitItem) -> DipRect {
    DipRect::new(item.rect.x + 7.0, BAR_H_DIP - 5.9, item.rect.w - 14.0, 1.7)
}

fn begin_seek(items: &[HitItem], media: &harbor_activity_island::SystemMediaInfo, scale: f32, point: LPARAM) -> Option<harbor_activity_island::SeekDrag> {
    let track = media_track(items.iter().find(|item| item.action == BarAction::NowPlaying)?);
    let pointer = point as i16 as f32;
    let height = (point >> 16) as i16 as f32 / scale;
    if !(track.y - 4.0..=track.y + 4.0).contains(&height) || !(track.x..=track.x + track.w).contains(&(pointer / scale)) { return None; }
    harbor_activity_island::SeekDrag::begin(media.target, media.seek?, track.x * scale, track.w * scale, pointer)
}

fn place_items(layout: &BarLayout, width: f32, mut measured: Vec<HitItem>) -> (Vec<HitItem>, Vec<BarAction>) {
    let arrangement = layout.arrange(width, |action| {
        measured.iter().find(|item| item.action == action).map(|item| item.rect.w)
    });
    let mut items = Vec::with_capacity(arrangement.slots.len());
    for slot in arrangement.slots {
        let rect = DipRect::new(slot.left, 0.0, slot.width, BAR_H_DIP);
        if slot.action == BarAction::More {
            items.push(HitItem { action: slot.action, rect, label: "•••".into(), bold: true });
        } else if let Some(index) = measured.iter().position(|item| item.action == slot.action) {
            let mut item = measured.swap_remove(index);
            item.rect = rect;
            items.push(item);
        }
    }
    (items, arrangement.overflow)
}

struct BarCanvas {
    _d2d: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    fmt_regular: IDWriteTextFormat,
    fmt_bold: IDWriteTextFormat,
    fmt_telemetry: IDWriteTextFormat,
    wp_bmp: Option<(u64, ID2D1Bitmap)>,
    cover: Option<(String, ID2D1Bitmap)>,
}

impl BarCanvas {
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
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

        let make_fmt = |size: f32, weight: i32, align: DWRITE_TEXT_ALIGNMENT| -> Result<IDWriteTextFormat> {
            let f = write.CreateTextFormat(
                w!("Microsoft YaHei UI"),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            f.SetTextAlignment(align)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            Ok(f)
        };

        let fmt_regular = make_fmt(12.2, 500, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let fmt_bold = make_fmt(12.5, 700, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let fmt_telemetry = make_fmt(11.3, 550, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        Ok(Self {
            _d2d: d2d,
            rt,
            brush,
            write,
            fmt_regular,
            fmt_bold,
            fmt_telemetry,
            wp_bmp: None,
            cover: None,
        })
    }

    unsafe fn sync_cover(&mut self, art: Option<&harbor_activity_island::AlbumArt>) {
        let Some(art) = art else { self.cover = None; return };
        if self.cover.as_ref().is_some_and(|(key, _)| key == &art.key) { return; }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0,
        };
        self.cover = self.rt.CreateBitmap(
            D2D_SIZE_U { width: art.width, height: art.height }, Some(art.bgra.as_ptr().cast()), art.width * 4, &props,
        ).ok().map(|bitmap| (art.key.clone(), bitmap));
    }

    unsafe fn ensure_wallpaper_strip(&mut self, mon: RECT, h_px: i32) {
        let Some(fp) = crate::wallpaper_blur::current_fingerprint() else {
            self.wp_bmp = None;
            return;
        };
        if self.wp_bmp.as_ref().is_some_and(|(cfp, _)| *cfp == fp) {
            return;
        }
        let strip_rc = RECT {
            left: mon.left,
            top: mon.top,
            right: mon.right,
            bottom: (mon.top + h_px).min(mon.bottom),
        };
        let Some((sfp, w, h, px)) = crate::wallpaper_blur::sample_region(mon, strip_rc, 256, 16) else {
            return;
        };
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        if let Ok(bmp) = self.rt.CreateBitmap(
            D2D_SIZE_U {
                width: w as u32,
                height: h as u32,
            },
            Some(px.as_ptr().cast()),
            (w * 4) as u32,
            &props,
        ) {
            self.wp_bmp = Some((sfp, bmp));
        }
    }

    unsafe fn draw_volume_glyph(&self, cx: f32, cy: f32, volume: u8, muted: bool, color: u32, alpha: f32) {
        self.brush.SetColor(&rgba(color, alpha));
        let sx = cx - 6.2;
        if let Ok(geo) = self._d2d.CreatePathGeometry() {
            if let Ok(sink) = geo.Open() {
                sink.BeginFigure(Vector2 { X: sx, Y: cy - 2.3 }, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(Vector2 { X: sx + 2.6, Y: cy - 2.3 });
                sink.AddLine(Vector2 { X: sx + 5.8, Y: cy - 5.2 });
                sink.AddLine(Vector2 { X: sx + 5.8, Y: cy + 5.2 });
                sink.AddLine(Vector2 { X: sx + 2.6, Y: cy + 2.3 });
                sink.AddLine(Vector2 { X: sx, Y: cy + 2.3 });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                self.rt.FillGeometry(&geo, &self.brush, None);
            }
        }
        if muted || volume == 0 {
            self.brush.SetColor(&rgba(color, alpha * 0.85));
            self.rt.DrawLine(
                Vector2 { X: cx + 1.5, Y: cy - 3.2 },
                Vector2 { X: cx + 6.5, Y: cy + 3.2 },
                &self.brush,
                1.35,
                None,
            );
            self.rt.DrawLine(
                Vector2 { X: cx + 6.5, Y: cy - 3.2 },
                Vector2 { X: cx + 1.5, Y: cy + 3.2 },
                &self.brush,
                1.35,
                None,
            );
        } else {
            let waves = if volume >= 66 {
                3
            } else if volume >= 30 {
                2
            } else {
                1
            };
            for idx in 0..waves {
                let r = 2.6 + idx as f32 * 2.1;
                let a = alpha * (0.95 - idx as f32 * 0.14);
                self.brush.SetColor(&rgba(color, a));
                if let Ok(arc) = self._d2d.CreatePathGeometry() {
                    if let Ok(sink) = arc.Open() {
                        let x0 = cx + 0.6 + r * 0.55;
                        let y0 = cy - r * 0.78;
                        let y1 = cy + r * 0.78;
                        sink.BeginFigure(Vector2 { X: x0, Y: y0 }, D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: Vector2 { X: x0 + r * 0.42, Y: cy - r * 0.35 },
                            point2: Vector2 { X: x0 + r * 0.42, Y: cy + r * 0.35 },
                            point3: Vector2 { X: x0, Y: y1 },
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = sink.Close();
                        self.rt.DrawGeometry(&arc, &self.brush, 1.2, None);
                    }
                }
            }
        }
    }

    unsafe fn measure_width(&self, text: &str, bold: bool, telemetry: bool) -> f32 {
        let fmt = if telemetry {
            &self.fmt_telemetry
        } else if bold {
            &self.fmt_bold
        } else {
            &self.fmt_regular
        };
        let wide_text = HSTRING::from(text);
        if let Ok(layout) = self
            .write
            .CreateTextLayout(&wide_text, fmt, 600.0, BAR_H_DIP)
        {
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_ok() {
                return m.widthIncludingTrailingWhitespace.ceil();
            }
        }
        (text.chars().count() as f32 * 8.0).max(20.0)
    }

    unsafe fn draw_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: DipRect,
        color_hex: u32,
        alpha: f32,
    ) {
        let wide_text = HSTRING::from(text);
        self.brush.SetColor(&rgba(color_hex, alpha));
        self.rt.DrawText(
            &wide_text,
            fmt,
            &rect.to_d2d(),
            &self.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }

    unsafe fn draw_brand_glyph(&self, cx: f32, cy: f32, color: u32, alpha: f32) {
        // Clean macOS-inspired geometric emblem (stylized harbor compass / double arc)
        self.brush.SetColor(&rgba(color, alpha));
        let outer = D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: 6.2,
            radiusY: 6.2,
        };
        self.rt.DrawEllipse(&outer, &self.brush, 1.45, None);
        let inner = D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: 2.3,
            radiusY: 2.3,
        };
        self.rt.FillEllipse(&inner, &self.brush);
        self.rt.DrawLine(
            Vector2 { X: cx, Y: cy - 6.2 },
            Vector2 { X: cx, Y: cy - 2.3 },
            &self.brush,
            1.3,
            None,
        );
    }

    unsafe fn draw_now_playing_bars(
        &self,
        x: f32,
        cy: f32,
        playing: bool,
        eq_phase: f32,
        dark: bool,
        accent_rgb: u32,
    ) {
        if playing {
            self.brush.SetColor(&rgba(accent_rgb, 0.96));
            let heights = eq_bar_heights(eq_phase);
            for (idx, h) in heights.into_iter().enumerate() {
                let bx = x + idx as f32 * 3.6;
                self.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: DipRect::new(bx, cy - h * 0.5, 2.2, h).to_d2d(),
                        radiusX: 1.1,
                        radiusY: 1.1,
                    },
                    &self.brush,
                );
            }
        } else {
            let col = if dark { 0x94A3B8 } else { 0x475569 };
            self.brush.SetColor(&rgba(col, 0.90));
            for idx in 0..2 {
                let bx = x + 1.5 + idx as f32 * 4.2;
                self.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: DipRect::new(bx, cy - 4.0, 2.2, 8.0).to_d2d(),
                        radiusX: 0.9,
                        radiusY: 0.9,
                    },
                    &self.brush,
                );
            }
        }
    }

    unsafe fn draw_control_center_glyph(&self, cx: f32, cy: f32, color: u32, alpha: f32) {
        // Classic macOS two stacked toggle pills
        let w = 13.0;
        let h = 5.4;
        let x = cx - w * 0.5;
        let top_y = cy - 6.2;
        let bot_y = cy + 0.8;
        self.brush.SetColor(&rgba(color, alpha * 0.88));
        self.rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: DipRect::new(x, top_y, w, h).to_d2d(),
                radiusX: h * 0.5,
                radiusY: h * 0.5,
            },
            &self.brush,
            1.15,
            None,
        );
        self.rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 {
                    X: x + w - 2.9,
                    Y: top_y + h * 0.5,
                },
                radiusX: 2.0,
                radiusY: 2.0,
            },
            &self.brush,
        );
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: DipRect::new(x, bot_y, w, h).to_d2d(),
                radiusX: h * 0.5,
                radiusY: h * 0.5,
            },
            &self.brush,
        );
        self.brush.SetColor(&rgba(0x0B0E14, 0.85));
        self.rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 {
                    X: x + 2.9,
                    Y: bot_y + h * 0.5,
                },
                radiusX: 1.8,
                radiusY: 1.8,
            },
            &self.brush,
        );
    }

    unsafe fn present(
        &self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        w_px: i32,
        h_px: i32,
        scale: f32,
        dark: bool,
        accent_rgb: u32,
        items: &[HitItem],
        hover: Option<BarAction>,
        hover_pill: Option<(f32, f32, f32)>,
        volume: u8,
        muted: bool,
        media_playing: Option<bool>,
        progress: Option<Gauge>,
        eq_phase: f32,
        opacity: f32,
    ) -> bool {
        let screen_dc = GetDC(0);
        if screen_dc == 0 {
            return false;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc == 0 {
            ReleaseDC(0, screen_dc);
            return false;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w_px,
                biHeight: -h_px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            },
            bmiColors: [zeroed(); 1],
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if dib == 0 {
            DeleteDC(mem_dc);
            ReleaseDC(0, screen_dc);
            return false;
        }
        let old_bmp = SelectObject(mem_dc, dib);
        let bind_rect = WinRect {
            left: 0,
            top: 0,
            right: w_px,
            bottom: h_px,
        };
        let drawn = if old_bmp != 0 && self.rt.BindDC(WinHdc(mem_dc as *mut _), &bind_rect).is_ok() {
            let w_dip = w_px as f32 / scale;
            let h_dip = h_px as f32 / scale;
            self.rt.BeginDraw();
            self.rt.SetTransform(&Matrix3x2::scale(scale, scale));
            self.rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let has_wp = self.wp_bmp.is_some();
            if let Some((_, ref bmp)) = self.wp_bmp {
                let full = DipRect::new(0.0, 0.0, w_dip, h_dip).to_d2d();
                self.rt.DrawBitmap(
                    bmp,
                    Some(&full),
                    0.88,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }

            // Frosted macOS translucent menu bar backdrop blended over wallpaper vibrancy
            let (top_col, top_a, bot_col, bot_a, hairline_col, hairline_a, text_col, hover_col, hover_a) =
                if dark {
                    (
                        0x141822u32,
                        if has_wp { 0.72f32 } else { 0.90f32 },
                        0x0D1017u32,
                        if has_wp { 0.68f32 } else { 0.86f32 },
                        0xFFFFFFu32,
                        0.16f32,
                        0xF8FAFCu32,
                        0xFFFFFFu32,
                        0.16f32,
                    )
                } else {
                    (
                        0xF6F8FCu32,
                        if has_wp { 0.74f32 } else { 0.92f32 },
                        0xECEFF5u32,
                        if has_wp { 0.70f32 } else { 0.88f32 },
                        0x0F172Au32,
                        0.14f32,
                        0x0F172Au32,
                        0x0F172Au32,
                        0.10f32,
                    )
                };
            if let Ok(stops) = self.rt.CreateGradientStopCollection(
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(top_col, top_a),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(bot_col, bot_a),
                    },
                ],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: 0.0, Y: 0.0 },
                    endPoint: Vector2 { X: 0.0, Y: h_dip },
                };
                if let Ok(bg_brush) = self.rt.CreateLinearGradientBrush(&props, None, &stops) {
                    self.rt.FillRectangle(
                        &DipRect::new(0.0, 0.0, w_dip, h_dip).to_d2d(),
                        &bg_brush,
                    );
                }
            }
            // Crisp bottom hairline border
            self.brush.SetColor(&rgba(hairline_col, hairline_a));
            self.rt.DrawLine(
                Vector2 { X: 0.0, Y: h_dip - 0.5 },
                Vector2 { X: w_dip, Y: h_dip - 0.5 },
                &self.brush,
                1.0,
                None,
            );

            if let Some((hx, hw, ha)) = hover_pill {
                if ha > 0.01 && hw > 4.0 {
                    let pill = DipRect::new(hx, 3.0, hw, h_dip - 6.0);
                    self.brush.SetColor(&rgba(hover_col, hover_a * ha.clamp(0.0, 1.0)));
                    self.rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: pill.to_d2d(),
                            radiusX: 5.5,
                            radiusY: 5.5,
                        },
                        &self.brush,
                    );
                }
            }

            for item in items {
                let is_hovered = hover == Some(item.action);
                let cx = item.rect.x + item.rect.w * 0.5;
                let cy = h_dip * 0.5;
                match item.action {
                    BarAction::Brand => {
                        self.draw_brand_glyph(cx, cy, text_col, 0.96);
                    }
                    BarAction::Volume => {
                        if item.label.is_empty() {
                            self.draw_volume_glyph(cx, cy, volume, muted, text_col, 0.94);
                        } else {
                            self.draw_volume_glyph(
                                item.rect.x + 14.0,
                                cy,
                                volume,
                                muted,
                                text_col,
                                0.94,
                            );
                            self.draw_text(
                                &item.label,
                                &self.fmt_telemetry,
                                DipRect::new(
                                    item.rect.x + 23.0,
                                    item.rect.y,
                                    (item.rect.w - 26.0).max(16.0),
                                    item.rect.h,
                                ),
                                text_col,
                                0.94,
                            );
                        }
                    }
                    BarAction::ControlCenter => {
                        self.draw_control_center_glyph(cx, cy, text_col, 0.94);
                    }
                    BarAction::NowPlaying => {
                        let pill = DipRect::new(item.rect.x, 3.5, item.rect.w, h_dip - 7.0);
                        let card = D2D1_ROUNDED_RECT { rect: pill.to_d2d(), radiusX: 6.0, radiusY: 6.0 };
                        if !is_hovered {
                            self.brush.SetColor(&rgba(
                                accent_rgb,
                                if media_playing == Some(true) {
                                    if dark { 0.16 } else { 0.12 }
                                } else if dark {
                                    0.06
                                } else {
                                    0.05
                                },
                            ));
                            self.rt.FillRoundedRectangle(&card, &self.brush);
                        }
                        if let Some(meter) = progress {
                            let track = media_track(item);
                            meter.paint(&self.rt, &self.brush, Some(&card), track.to_d2d(), 1.0);
                        }
                        let mut inset = 7.0;
                        if let Some(playing) = media_playing {
                            if let Some((_, cover)) = &self.cover {
                                let dest = DipRect::new(item.rect.x + inset, cy - 7.5, 15.0, 15.0).to_d2d();
                                self.rt.DrawBitmap(cover, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                                inset += 19.0;
                            }
                            self.draw_now_playing_bars(item.rect.x + inset + 1.0, cy, playing, eq_phase, dark,
                                progress.map_or(accent_rgb, Gauge::tip));
                            inset += 14.0;
                        }
                        let text_rect = DipRect::new(
                            item.rect.x + inset,
                            item.rect.y,
                            (item.rect.w - inset - 6.0).max(16.0),
                            item.rect.h,
                        );
                        self.draw_text(
                            &item.label,
                            &self.fmt_telemetry,
                            text_rect,
                            text_col,
                            0.94,
                        );
                    }
                    BarAction::Reminder | BarAction::Telemetry => {
                        let reminder = item.action == BarAction::Reminder;
                        let pill = DipRect::new(item.rect.x, 3.5, item.rect.w, h_dip - 7.0);
                        if !is_hovered {
                            self.brush.SetColor(&rgba(
                                if reminder { accent_rgb } else if dark { 0xFFFFFF } else { 0x0F172A },
                                if reminder { 0.22 } else if dark { 0.06 } else { 0.05 },
                            ));
                            self.rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: pill.to_d2d(),
                                    radiusX: 6.0,
                                    radiusY: 6.0,
                                },
                                &self.brush,
                            );
                        }
                        self.draw_text(
                            &item.label,
                            if reminder { &self.fmt_bold } else { &self.fmt_telemetry },
                            item.rect,
                            if dark { 0xE2E8F0 } else { 0x1E293B },
                            0.94,
                        );
                    }
                    _ => {
                        let fmt = if item.bold {
                            &self.fmt_bold
                        } else {
                            &self.fmt_regular
                        };
                        self.draw_text(
                            &item.label,
                            fmt,
                            item.rect,
                            text_col,
                            if item.bold { 0.98 } else { 0.90 },
                        );
                    }
                }
            }
            self.rt.EndDraw(None, None).is_ok()
        } else {
            false
        };

        let dst = POINT {
            x: screen_x,
            y: screen_y,
        };
        let src = POINT { x: 0, y: 0 };
        let sz = SIZE {
            cx: w_px,
            cy: h_px,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let presented = drawn && UpdateLayeredWindow(hwnd, screen_dc, &dst, &sz, mem_dc, &src, 0, &blend, ULW_ALPHA) != 0;
        SelectObject(mem_dc, old_bmp);
        DeleteObject(dib);
        DeleteDC(mem_dc);
        ReleaseDC(0, screen_dc);
        presented
    }
}

fn rgba(hex: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

fn parse_hex_rgb(hex: &str, fallback: u32) -> u32 {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        u32::from_str_radix(clean, 16).unwrap_or(fallback)
    } else {
        fallback
    }
}

fn load_theme_visual() -> (bool, u32) {
    let theme_id = harbor_studio::bridge::load_studio_theme_id();
    let meta = harbor_studio::bridge::find_studio_theme(&theme_id);
    let fallback = if meta.dark { 0x60A5FA } else { 0x0A84FF };
    (meta.dark, parse_hex_rgb(meta.accent, fallback))
}

fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

fn menubar_slide_y(mon_top: i32, h_px: i32, slide_t: f32) -> i32 {
    let eased = ease_out_cubic(slide_t);
    let hidden_offset = ((1.0 - eased) * h_px as f32).round() as i32;
    mon_top - hidden_offset
}

fn eq_bar_heights(phase: f32) -> [f32; 3] {
    let b0 = 4.2 + 5.8 * (0.5 + 0.5 * (phase * 1.9 + 0.2).sin() * (0.72 + 0.28 * (phase * 0.7).cos()));
    let b1 = 4.5 + 6.2 * (0.5 + 0.5 * (phase * 2.35 + 1.9).sin());
    let b2 = 4.0 + 5.6 * (0.5 + 0.5 * (phase * 1.65 + 3.4).sin() * (0.76 + 0.24 * (phase * 1.1).cos()));
    [b0.clamp(3.6, 10.6), b1.clamp(3.8, 11.0), b2.clamp(3.6, 10.4)]
}

struct BarState {
    canvas: Option<BarCanvas>,
    banner: Option<Banner>,
    sampler: SamplingSubscription<WindowsSampler>,
    compact_sampler: SamplingSubscription<WindowsSampler>,
    pause_effects: bool,
    reduced_motion: bool,
    metrics: Metrics,
    active_app: String,
    last_external_hwnd: HWND,
    clock_text: String,
    dark: bool,
    accent_rgb: u32,
    topmost: bool,
    auto_hide: bool,
    appbar_registered: bool,
    auto_hide_visible: bool,
    auto_hide_leave_since: Option<Instant>,
    hidden_for_fullscreen: bool,
    session_watch: harbor_performance_panel::SessionWatch,
    slide_t: f32,
    slide_target: f32,
    hover_pill_x: f32,
    hover_pill_w: f32,
    hover_pill_alpha: f32,
    eq_phase: f32,
    anim_running: bool,
    last_anim_tick: Instant,
    volume: u8,
    muted: bool,
    vol_badge_until: Option<Instant>,
    media_observer: Option<harbor_activity_island::SystemMediaObserver>,
    local_observer: Option<harbor_activity_island::LocalMediaObserver>,
    lyric_line: Option<String>,
    media: Option<harbor_activity_island::SystemMediaInfo>,
    session: Session,
    activities: Frame,
    focus_alert: Option<Instant>,
    hover: Option<BarAction>,
    open_menu: Option<BarAction>,
    tracking_leave: bool,
    items: Vec<HitItem>,
    layout: BarLayout,
    overflow: Vec<BarAction>,
    pressed: Option<BarAction>,
    seek: Option<harbor_activity_island::SeekDrag>,
    dpi: u32,
    interface_scale: u16,
    language: Language,
    mon_rect: RECT,
    display_mode: String,
}

impl BarState {
    fn sync_layout(&mut self, layout: BarLayout) {
        if self.layout == layout {
            return;
        }
        self.pressed = None;
        self.seek = None;
        self.hover = None;
        if !layout.contains(BarAction::Telemetry) { self.set_sampling(false); }
        if !layout.contains(BarAction::NowPlaying) {
            self.media_observer = None;
            self.local_observer = None;
            self.lyric_line = None;
            self.media = None;
        } else {
            if self.media_observer.is_none() { self.media_observer = harbor_activity_island::SystemMediaObserver::start(); }
            if self.local_observer.is_none() { self.local_observer = harbor_activity_island::LocalMediaObserver::start(); }
        }
        self.layout = layout;
    }

    fn primary(&self) -> Option<Activity> {
        self.activities.primary(self.media.as_ref().map(|media| media.playing))
    }

    fn poll_media(&mut self) {
        let system = self.media_observer.as_ref();
        let external = system.and_then(|observer| observer.latest());
        let local = self.local_observer.as_mut().and_then(|observer| observer.poll());
        self.media = if harbor_activity_island::prefer_local(
            local.as_ref().map(|track| track.playing), external.as_ref().map(|track| track.playing),
            system.is_some_and(|observer| observer.pinned()),
        ) { local } else { external };
        self.lyric_line = self.media.as_ref().filter(|track| track.playing && self.primary() == Some(Activity::Media))
            .and_then(|track| system?.lyric(track.target).map(|line| if track.estimated { format!("≈ {line}") } else { line }));
    }

    fn control(&self, target: u64, action: harbor_activity_island::MusicAction) {
        if !self.media.as_ref().is_some_and(|track| track.target == target && track.actions.contains(&Some(action))) { return; }
        if !self.local_observer.as_ref().is_some_and(|observer| observer.control(target, action)) {
            if let Some(observer) = &self.media_observer { observer.control(target, action); }
        }
    }

    fn showing_focus_alert(&self) -> bool {
        self.focus_alert.is_some_and(|until| Instant::now() < until)
    }

    fn seeking(&self) -> Option<(f32, String)> {
        let track = self.media.as_ref().filter(|_| self.primary() == Some(Activity::Media) && !self.showing_focus_alert())?;
        self.seek?.preview(track.target, track.seek)
    }

    fn activity_visual(&self) -> (Option<bool>, Option<Gauge>) {
        let Some(item) = self.primary().filter(|_| !self.showing_focus_alert()) else { return (None, None) };
        let track = self.media.as_ref().filter(|_| item == Activity::Media);
        let media = self.seeking().map(|preview| preview.0).or_else(|| track.and_then(|track| {
            let duration = track.duration_secs.filter(|value| *value > 0)?;
            Some(track.position_secs? as f32 / duration as f32)
        }));
        let gauge = self.activities.visible_progress(item, media)
            .map(|ratio| Gauge::activity(item, ratio, self.accent_rgb, self.dark));
        (track.map(|track| track.playing), gauge)
    }

    fn activity_label(&self) -> Option<String> {
        if self.showing_focus_alert() {
            return Some(Focus::complete_label(self.language).to_string());
        }
        if self.primary().is_none() && self.activities.focus_alert_pending() {
            return Some(tr(self.language, "专注 00:00", "專注 00:00", "Focus 00:00").to_string());
        }
        let item = self.primary()?;
        let label = self.activities.label(item, self.language)
            .or_else(|| self.lyric_line.as_ref().map(|line| format!("♪ {}", truncate_chars(line, 21))))
            .or_else(|| self.media.as_ref().map(format_now_playing_pill))?;
        let count = self.activities.items(self.media.is_some()).count();
        Some(if count > 1 { format!("{count} · {label}") } else { label })
    }

    fn set_sampling(&mut self, visible: bool) {
        let active = visible && !self.pause_effects && !self.has_reminder()
            && self.items.iter().any(|item| item.action == BarAction::Telemetry);
        let detailed = active && self.hover == Some(BarAction::Telemetry);
        self.sampler.set_active(detailed);
        self.compact_sampler.set_active(active && !detailed);
        if !active { self.metrics = Metrics::default(); }
    }

    fn animate_media(&self) -> bool {
        !self.pause_effects && !self.reduced_motion && !self.showing_focus_alert() && self.primary() == Some(Activity::Media)
            && self.media.as_ref().is_some_and(|media| media.playing)
            && self.items.iter().any(|item| item.action == BarAction::NowPlaying)
    }

    fn anchor_item(&self, action: BarAction) -> Option<&HitItem> {
        self.items.iter().find(|item| item.action == action)
            .or_else(|| self.items.iter().find(|item| item.action == BarAction::More))
    }

    fn has_reminder(&self) -> bool {
        self.banner.as_ref().and_then(Banner::title).is_some()
    }

    fn pin_above_apps(&self) -> bool {
        self.topmost || self.auto_hide || self.has_reminder()
    }

    fn set_fullscreen(&mut self, covered: bool) {
        if covered && !self.hidden_for_fullscreen {
            self.pressed = None;
            self.seek = None;
            self.set_sampling(false);
            if let Some(banner) = &mut self.banner {
                banner.clear();
            }
            if self.auto_hide {
                self.auto_hide_visible = false;
                self.auto_hide_leave_since = None;
                self.slide_t = 0.0;
                self.slide_target = 0.0;
            }
        }
        self.hidden_for_fullscreen = covered;
    }

    fn scale(&self) -> f32 {
        bar_scale(self.dpi, self.interface_scale)
    }
}

fn bar_scale(dpi: u32, percent: u16) -> f32 {
    let scale = harbor_app_preferences::runtime::effective_dpi_scale(dpi, percent);
    (BAR_H_DIP * scale).round().max(24.0) / BAR_H_DIP
}

thread_local! {
    static BAR: RefCell<Option<BarState>> = const { RefCell::new(None) };
}

fn with_bar<T>(f: impl FnOnce(&mut BarState) -> T) -> Option<T> {
    BAR.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

fn bar_language() -> Language {
    with_bar(|state| state.language).unwrap_or(Language::SimplifiedChinese)
}

fn bar_text(cn: &'static str, tw: &'static str, en: &'static str) -> &'static str {
    tr(bar_language(), cn, tw, en)
}

fn resolve_target_monitor(mode: &str) -> (RECT, u32) {
    unsafe {
        let m = mode.trim().to_ascii_lowercase();
        let mon: HMONITOR = if m == "cursor" {
            let mut pt: POINT = zeroed();
            if GetCursorPos(&mut pt) != 0 {
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            }
        } else if let Some(handle) = harbor_app_preferences::display::monitor_for_mode(&m) {
            handle
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut dx: u32 = 96;
        let mut dy: u32 = 96;
        let dpi = if mon != 0 && GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 && dx >= 48 {
            dx
        } else {
            96
        };
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if mon != 0 && GetMonitorInfoW(mon, &mut mi) != 0 {
            return (mi.rcMonitor, dpi);
        }
        (
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN).max(1280),
                bottom: GetSystemMetrics(SM_CYSCREEN).max(720),
            },
            dpi,
        )
    }
}

fn format_clock(language: Language) -> String {
    let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut st) };
    if language == Language::English {
        let weekday = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][st.wDayOfWeek as usize];
        return format!("{weekday} {}/{} {:02}:{:02}", st.wMonth, st.wDay, st.wHour, st.wMinute);
    }
    let prefix = tr(language, "周", "週", "");
    let weekday = ["日", "一", "二", "三", "四", "五", "六"][st.wDayOfWeek as usize];
    format!(
        "{}月{}日 {prefix}{weekday} {:02}:{:02}", st.wMonth, st.wDay, st.wHour, st.wMinute
    )
}

fn format_full_date_header() -> String {
    let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut st) };
    if bar_language() == Language::English {
        return format!("{}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay);
    }
    let weekday = match st.wDayOfWeek {
        0 => "星期日",
        1 => "星期一",
        2 => "星期二",
        3 => "星期三",
        4 => "星期四",
        5 => "星期五",
        6 => "星期六",
        _ => "",
    };
    format!("{}年{}月{}日 {}", st.wYear, st.wMonth, st.wDay, weekday)
}

fn friendly_app_name(exe_stem: &str) -> String {
    match exe_stem.to_ascii_lowercase().as_str() {
        "explorer" => "访达 · 资源管理器".to_string(),
        "chrome" => "Google Chrome".to_string(),
        "msedge" => "Microsoft Edge".to_string(),
        "firefox" => "Firefox".to_string(),
        "code" => "VS Code".to_string(),
        "wechat" | "weixin" => "微信".to_string(),
        "qq" => "QQ".to_string(),
        "windowsterminal" | "wt" => "终端".to_string(),
        "powershell" | "pwsh" => "PowerShell".to_string(),
        "cmd" => "命令提示符".to_string(),
        "notepad" => "记事本".to_string(),
        "spotify" => "Spotify".to_string(),
        "cloudmusic" => "网易云音乐".to_string(),
        "qqmusic" => "QQ 音乐".to_string(),
        "harbordock" => "HarborDock".to_string(),
        other if !other.is_empty() => {
            let mut chars = exe_stem.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "桌面".to_string(),
            }
        }
        _ => "桌面".to_string(),
    }
}

fn sample_foreground_app(prev: &str, prev_hwnd: HWND) -> (String, HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        if fg == 0 {
            return (prev.to_string(), prev_hwnd);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        if pid == 0 {
            return (prev.to_string(), prev_hwnd);
        }
        if pid == std::process::id() {
            // Keep HarborDock visible if Studio/Launcher is foreground, ignore non-activating overlays
            let mut cls = [0u16; 64];
            let n = GetClassNameW(fg, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
            let cname = String::from_utf16_lossy(&cls[..n]);
            if cname.contains("Studio") || cname.contains("Launcher") || cname.contains("Performance") {
                return ("HarborDock".to_string(), prev_hwnd);
            }
            return (prev.to_string(), prev_hwnd);
        }
        let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc == 0 {
            return (prev.to_string(), prev_hwnd);
        }
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(proc);
        if ok == 0 || len == 0 {
            return (prev.to_string(), prev_hwnd);
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let stem = std::path::Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        (friendly_app_name(stem), fg)
    }
}

fn format_telemetry_strip(m: &Metrics, language: Language) -> String {
    let mut parts = Vec::new();
    if let Some(cpu) = m.cpu_percent.filter(|v| v.is_finite()) {
        if let Some(mhz) = m.cpu_freq_mhz {
            let freq = if mhz >= 1000 {
                format!("{:.2}GHz", f64::from(mhz) / 1000.0)
            } else {
                format!("{mhz}MHz")
            };
            parts.push(format!("CPU {:.0}% {freq}", cpu.clamp(0.0, 100.0)));
        } else {
            parts.push(format!("CPU {:.0}%", cpu.clamp(0.0, 100.0)));
        }
    }
    if let Some(gpu_w) = m.gpu_power_watts {
        if let Some(temp) = m.gpu_temp_c {
            parts.push(format!("GPU {:.0}W {temp}°C", gpu_w));
        } else {
            parts.push(format!("GPU {:.0}W", gpu_w));
        }
    } else if let Some(gpu) = m.gpu_percent.filter(|v| v.is_finite()) {
        parts.push(format!("GPU {:.0}%", gpu.clamp(0.0, 100.0)));
    }
    if let Some(mem_pct) = m.memory_percent() {
        parts.push(format!("{} {:.0}%", tr(language, "内存", "記憶體", "RAM"), mem_pct.clamp(0.0, 100.0)));
    }
    if parts.is_empty() {
        tr(language, "性能采样中", "效能取樣中", "Sampling…").to_string()
    } else {
        parts.join("  ·  ")
    }
}

fn rebuild_layout(state: &mut BarState, w_dip: f32) {
    let Some(canvas) = &state.canvas else {
        return;
    };
    let mut items = Vec::with_capacity(BarAction::ITEMS.len());
    let clock_width = (unsafe { canvas.measure_width(&state.clock_text, false, false) } + 16.0).clamp(108.0, 190.0);
    let language = state.language;
    if let Some(title) = state.banner.as_ref().and_then(Banner::title) {
        state.overflow.clear();
        let mut start = 10.0;
        if state.layout.contains(BarAction::Brand) && w_dip >= 100.0 {
            items.push(HitItem {
                action: BarAction::Brand,
                rect: DipRect::new(start, 0.0, 28.0, BAR_H_DIP),
                label: String::new(),
                bold: true,
            });
            start += 30.0;
        }
        let mut right = w_dip - 10.0;
        if state.layout.contains(BarAction::Clock) && right - start > clock_width + 190.0 {
            right -= clock_width;
            items.push(HitItem {
                action: BarAction::Clock,
                rect: DipRect::new(right, 0.0, clock_width, BAR_H_DIP),
                label: state.clock_text.clone(),
                bold: false,
            });
            right -= 8.0;
        }
        let available = right - start;
        if available >= 48.0 {
            let prefix = if available > 156.0 { tr(language, "待办提醒 · ", "待辦提醒 · ", "Reminder · ") } else { "" };
            let budget = ((available - 24.0) / 14.0) as usize;
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            let label = format!("{prefix}{}", truncate_chars(&title, budget.saturating_sub(prefix.chars().count()).clamp(1, 40)));
            let width = (unsafe { canvas.measure_width(&label, true, false) } + 24.0).clamp(48.0, available);
            items.push(HitItem {
                action: BarAction::Reminder,
                rect: DipRect::new(((w_dip - width) * 0.5).clamp(start, (right - width).max(start)), 0.0, width, BAR_H_DIP),
                label,
                bold: true,
            });
        }
        state.items = items;
        return;
    }
    let app_name = match state.active_app.as_str() {
        "访达 · 资源管理器" => tr(language, "访达 · 资源管理器", "Finder · 檔案總管", "Finder · Explorer"),
        "桌面" => tr(language, "桌面", "桌面", "Desktop"),
        "终端" => tr(language, "终端", "終端機", "Terminal"),
        "命令提示符" => tr(language, "命令提示符", "命令提示字元", "Command Prompt"),
        "记事本" => tr(language, "记事本", "記事本", "Notepad"),
        name => name,
    };
    for action in BarAction::ITEMS.into_iter().filter(|item| state.layout.contains(*item)) {
        let bold = matches!(action, BarAction::Brand | BarAction::ActiveApp);
        let label = match action {
            BarAction::Brand | BarAction::ControlCenter => String::new(),
            BarAction::ActiveApp => app_name.into(),
            BarAction::Clock => state.clock_text.clone(),
            BarAction::Volume => {
                if state.hover == Some(action) || state.vol_badge_until.is_some_and(|until| Instant::now() < until) {
                    if state.muted { tr(language, "静音", "靜音", "Mute").into() } else { format!("{}%", state.volume) }
                } else {
                    String::new()
                }
            }
            BarAction::Telemetry if state.pause_effects => tr(language, "监控暂停", "監控暫停", "Monitor paused").into(),
            BarAction::Telemetry if !state.sampler.is_active() => state.metrics.compact_label(),
            BarAction::Telemetry => format_telemetry_strip(&state.metrics, language),
            BarAction::NowPlaying => {
                let Some(label) = state.activity_label() else { continue };
                label
            }
            _ => action.caption(language).into(),
        };
        let measure = |compact| unsafe { canvas.measure_width(&label, bold, compact) };
        let width = match action {
            BarAction::Brand => 28.0,
            BarAction::Volume if label.is_empty() => 28.0,
            BarAction::Volume => 58.0,
            BarAction::Clock => clock_width,
            BarAction::ControlCenter => 30.0,
            BarAction::Telemetry if !state.sampler.is_active() => 156.0,
            BarAction::Telemetry => (measure(true) + 18.0).clamp(156.0, 340.0),
            BarAction::NowPlaying => (measure(true) + if canvas.cover.is_some() { 49.0 } else { 30.0 }).clamp(76.0, 220.0),
            _ => (measure(false) + 16.0).clamp(36.0, 170.0),
        };
        items.push(HitItem { action, rect: DipRect::new(0.0, 0.0, width, BAR_H_DIP), label, bold });
    }
    (state.items, state.overflow) = place_items(&state.layout, w_dip, items);
}

fn render_bar(hwnd: HWND) {
    with_bar(|s| {
        let scale = s.scale();
        let w_px = (s.mon_rect.right - s.mon_rect.left).max(1);
        let h_px = (BAR_H_DIP * scale).round().max(24.0) as i32;
        let w_dip = w_px as f32 / scale;
        if s.canvas.is_none() {
            s.canvas = unsafe { BarCanvas::new().ok() };
        }
        let cover = s.media.as_ref().filter(|_| s.primary() == Some(Activity::Media) && !s.showing_focus_alert())
            .and_then(|track| track.artwork.as_deref());
        if let Some(canvas) = s.canvas.as_mut() {
            unsafe {
                canvas.ensure_wallpaper_strip(s.mon_rect, h_px);
                canvas.sync_cover(cover);
            }
        }
        if let Some((_, label)) = s.seeking() {
            if let Some(item) = s.items.iter_mut().find(|item| item.action == BarAction::NowPlaying) {
                item.label = label;
            }
        } else {
            rebuild_layout(s, w_dip);
        }
        let active_hover = s.open_menu.or(s.hover);
        if let Some(act) = active_hover {
            if let Some(item) = s.items.iter().find(|i| i.action == act) {
                if s.hover_pill_alpha <= 0.02 || s.hover_pill_w <= 1.0 {
                    s.hover_pill_x = item.rect.x;
                    s.hover_pill_w = item.rect.w;
                }
            }
        }
        let screen_y = if s.auto_hide {
            menubar_slide_y(s.mon_rect.top, h_px, s.slide_t)
        } else {
            s.mon_rect.top
        };
        let opacity = if s.auto_hide {
            0.18 + 0.82 * ease_out_cubic(s.slide_t)
        } else {
            1.0
        };
        let hover_pill = (s.hover_pill_alpha > 0.01)
            .then_some((s.hover_pill_x, s.hover_pill_w, s.hover_pill_alpha));
        if let Some(canvas) = &s.canvas {
            let (playing, progress) = s.activity_visual();
            unsafe {
                let presented = canvas.present(
                    hwnd,
                    s.mon_rect.left,
                    screen_y,
                    w_px,
                    h_px,
                    scale,
                    s.dark,
                    s.accent_rgb,
                    &s.items,
                    active_hover,
                    hover_pill,
                    s.volume,
                    s.muted,
                    playing,
                    progress,
                    s.eq_phase,
                    opacity,
                );
                if presented && !s.session_watch.paused() && !s.hidden_for_fullscreen
                    && screen_y == s.mon_rect.top && IsWindowVisible(hwnd) != 0
                    && s.items.iter().any(|item| item.action == BarAction::Reminder)
                {
                    if let Some(banner) = &mut s.banner {
                        banner.mark_presented();
                        banner.acknowledge_visible(Instant::now());
                    }
                }
            }
        }
    });
}

fn needs_anim(s: &BarState) -> bool {
    if s.hidden_for_fullscreen || s.session_watch.paused() {
        return false;
    }
    let slide_moving = s.auto_hide && (s.slide_t - s.slide_target).abs() > 0.004;
    let active_hover = s.open_menu.or(s.hover);
    let hover_moving = match active_hover
        .and_then(|act| s.items.iter().find(|i| i.action == act))
    {
        Some(item) => {
            (s.hover_pill_alpha - 1.0).abs() > 0.015
                || (s.hover_pill_x - item.rect.x).abs() > 0.4
                || (s.hover_pill_w - item.rect.w).abs() > 0.4
        }
        None => s.hover_pill_alpha > 0.015,
    };
    let visible = !s.auto_hide || s.auto_hide_visible || s.slide_t > 0.01;
    let eq_playing = visible && s.animate_media();
    slide_moving || (visible && hover_moving) || eq_playing
}

unsafe fn sync_anim_timer(hwnd: HWND) {
    let action = with_bar(|s| {
        let want = needs_anim(s);
        if want && !s.anim_running {
            s.anim_running = true;
            s.last_anim_tick = Instant::now();
            Some(true)
        } else if !want && s.anim_running {
            s.anim_running = false;
            Some(false)
        } else {
            None
        }
    })
    .flatten();
    match action {
        Some(true) => {
            SetTimer(hwnd, TIMER_ANIM, 16, None);
        }
        Some(false) => {
            KillTimer(hwnd, TIMER_ANIM);
        }
        None => {}
    }
}

fn bar_height_px(scale: f32) -> i32 {
    (BAR_H_DIP * scale).round() as i32
}

/// Reserve real desktop work-area space at the top of the primary monitor so
/// maximized windows (Codex, browsers, Explorer) dock neatly below the menu bar
/// and never have their caption buttons covered.
unsafe fn sync_appbar_registration(hwnd: HWND) {
    if harbor_app_preferences::trial::active() {
        return;
    }
    let Some((want_reserve, already_registered, mon_rect, scale, topmost)) = with_bar(|s| {
        (
            !s.auto_hide && s.display_mode != "cursor",
            s.appbar_registered,
            s.mon_rect,
            s.scale(),
            s.pin_above_apps(),
        )
    }) else {
        return;
    };
    if !want_reserve {
        if already_registered {
            unregister_appbar(hwnd);
        }
        let w = (mon_rect.right - mon_rect.left).max(1);
        let h = bar_height_px(scale);
        let insert = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        SetWindowPos(
            hwnd,
            insert,
            mon_rect.left,
            mon_rect.top,
            w,
            h,
            SWP_NOACTIVATE,
        );
        return;
    }
    let mut abd = AppBarData {
        cb_size: size_of::<AppBarData>() as u32,
        hwnd,
        callback_message: WM_APPBAR_CALLBACK,
        edge: ABE_TOP,
        rc: RECT {
            left: mon_rect.left,
            top: mon_rect.top,
            right: mon_rect.right,
            bottom: mon_rect.top + bar_height_px(scale),
        },
        lparam: 0,
    };
    if !already_registered {
        let ok = SHAppBarMessage(ABM_NEW, &mut abd);
        if ok != 0 {
            with_bar(|s| s.appbar_registered = true);
        } else {
            return;
        }
    }
    let h_px = bar_height_px(scale);
    abd.edge = ABE_TOP;
    abd.rc = RECT {
        left: mon_rect.left,
        top: mon_rect.top,
        right: mon_rect.right,
        bottom: mon_rect.top + h_px,
    };
    SHAppBarMessage(ABM_QUERYPOS, &mut abd);
    abd.rc.bottom = abd.rc.top + h_px;
    SHAppBarMessage(ABM_SETPOS, &mut abd);
    let w = (abd.rc.right - abd.rc.left).max(1);
    let h = (abd.rc.bottom - abd.rc.top).max(24);
    let insert = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    SetWindowPos(
        hwnd,
        insert,
        abd.rc.left,
        abd.rc.top,
        w,
        h,
        SWP_NOACTIVATE,
    );
}

unsafe fn unregister_appbar(hwnd: HWND) {
    let was = with_bar(|s| {
        let prev = s.appbar_registered;
        s.appbar_registered = false;
        prev
    })
    .unwrap_or(false);
    if !was {
        return;
    }
    let mut abd = AppBarData {
        cb_size: size_of::<AppBarData>() as u32,
        hwnd,
        callback_message: 0,
        edge: ABE_TOP,
        rc: zeroed(),
        lparam: 0,
    };
    SHAppBarMessage(ABM_REMOVE, &mut abd);
}

fn apply_z_order(hwnd: HWND, topmost: bool) {
    let insert = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        SetWindowPos(
            hwnd,
            insert,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn send_dock_cmd(cmd: usize) {
    unsafe {
        let dock = FindWindowW(wide(DOCK_CLASS).as_ptr(), null());
        if dock != 0 {
            let _ = PostMessageW(dock, WM_COMMAND, cmd, 0);
        }
    }
}

fn item_dropdown_anchor(action: BarAction) -> POINT {
    with_bar(|s| {
        let scale = s.scale();
        let y = s.mon_rect.top + (BAR_H_DIP * scale).round() as i32 + 2;
        let x = s.anchor_item(action)
            .map(|i| {
                let left = s.mon_rect.left + (i.rect.x * scale).round() as i32;
                if matches!(
                    action,
                    BarAction::Clock | BarAction::Telemetry | BarAction::Volume | BarAction::NowPlaying
                ) {
                    (left - (80.0 * scale).round() as i32).max(s.mon_rect.left + 8)
                } else {
                    left
                }
            })
            .unwrap_or(s.mon_rect.left + 12);
        POINT { x, y }
    })
    .unwrap_or(POINT { x: 12, y: 30 })
}

fn centered_window_rect(work: RECT, win_w: i32, win_h: i32) -> (i32, i32, i32, i32) {
    let aw = (work.right - work.left).max(320);
    let ah = (work.bottom - work.top).max(240);
    let w = win_w.clamp(360, (aw - 48).max(360));
    let h = win_h.clamp(260, (ah - 48).max(260));
    let x = work.left + (aw - w) / 2;
    let y = work.top + (ah - h) / 2;
    (x, y, w, h)
}

unsafe fn show_brand_dropdown(hwnd: HWND) {
    let (topmost, auto_hide) = with_bar(|s| (s.topmost, s.auto_hide)).unwrap_or((true, false));
    let pt = item_dropdown_anchor(BarAction::Brand);
    let entries = vec![
        modern_menu::Entry::Header(bar_text("HarborDock · macOS 状态栏", "HarborDock · macOS 狀態列", "HarborDock · macOS Menu Bar").into()),
        modern_menu::Entry::action(MENU_BRAND_ABOUT_PERF, bar_text("关于本机与硬件状态", "關於本機與硬體狀態", "About This PC"), modern_menu::Icon::Open),
        modern_menu::Entry::action(169, bar_text("系统偏好设置（Studio）", "系統偏好設定（Studio）", "Preferences (Studio)"), modern_menu::Icon::Settings),
        modern_menu::Entry::action(MENU_BRAND_WALLPAPER, bar_text("壁纸与预览", "桌布與預覽", "Wallpaper & Preview"), modern_menu::Icon::Spark),
        if harbor_app_preferences::trial::active() {
            modern_menu::Entry::Header(bar_text("共存试用 · 保留系统桌面", "共存試用 · 保留系統桌面", "Trial · Windows desktop preserved").into())
        } else {
            modern_menu::Entry::checked(195, bar_text("隐藏桌面图标", "隱藏桌面圖示", "Hide Desktop Icons"), modern_menu::Icon::Edge,
                harbor_studio::desktop_tools::read_desktop_icons_status().hidden)
        },
        modern_menu::Entry::Separator,
        modern_menu::Entry::action(187, bar_text("切换至「海港融合风格」（灵动岛）", "切換至海港融合（動態島）", "Use Harbor Fusion (Island)"), modern_menu::Icon::Spark),
        modern_menu::Entry::checked(190, bar_text("自动隐藏（鼠标移至顶边滑出）", "自動隱藏（移至頂端顯示）", "Auto-hide Menu Bar"), modern_menu::Icon::Edge, auto_hide),
        modern_menu::Entry::checked(189, bar_text("状态栏始终置顶", "狀態列永遠置頂", "Keep Menu Bar on Top"), modern_menu::Icon::Topmost, topmost),
        modern_menu::Entry::Separator,
        modern_menu::Entry::action(MENU_BRAND_LOCK, bar_text("锁定屏幕", "鎖定螢幕", "Lock Screen"), modern_menu::Icon::Pin),
        modern_menu::Entry::action(186, bar_text("关闭顶部状态栏", "關閉頂部狀態列", "Close Menu Bar"), modern_menu::Icon::Power),
    ];
    with_bar(|s| s.open_menu = Some(BarAction::Brand));
    render_bar(hwnd);
    let cmd = modern_menu::show(hwnd, pt, entries);
    with_bar(|s| s.open_menu = None);
    render_bar(hwnd);
    match cmd {
        0 => {}
        MENU_BRAND_ABOUT_PERF => {
            let _ = crate::actions::open_studio_page_in_process("performance");
        }
        MENU_BRAND_WALLPAPER => {
            let _ = crate::actions::open_studio_page_in_process("wallpapers");
        }
        MENU_BRAND_LOCK => {
            let _ = LockWorkStation();
        }
        other => send_dock_cmd(other as usize),
    }
}

unsafe fn show_active_app_dropdown(hwnd: HWND) {
    let (app_name, target) = with_bar(|state| {
        let title = state.items.iter().find(|item| item.action == BarAction::ActiveApp)
            .map(|item| item.label.clone()).unwrap_or_else(|| state.active_app.clone());
        (title, state.last_external_hwnd)
    })
        .unwrap_or_else(|| ("HarborDock".to_string(), 0));
    let valid_ext = target != 0 && IsWindow(target) != 0 && IsWindowVisible(target) != 0;
    let zoomed = valid_ext && IsZoomed(target) != 0;
    let pt = item_dropdown_anchor(BarAction::ActiveApp);
    let entries = if valid_ext {
        vec![
            modern_menu::Entry::Header(app_name),
            modern_menu::Entry::action(MENU_APP_CENTER, bar_text("居中摆放窗口", "視窗置中", "Center Window"), modern_menu::Icon::Edge),
            modern_menu::Entry::action(
                MENU_APP_MAX_RESTORE,
                if zoomed { bar_text("还原窗口大小", "還原視窗大小", "Restore") } else { bar_text("最大化窗口", "最大化視窗", "Maximize") },
                modern_menu::Icon::Open,
            ),
            modern_menu::Entry::action(MENU_APP_MINIMIZE, bar_text("最小化窗口", "最小化視窗", "Minimize"), modern_menu::Icon::Layers),
            modern_menu::Entry::Separator,
            modern_menu::Entry::danger(MENU_APP_CLOSE, bar_text("关闭当前窗口", "關閉目前視窗", "Close Window"), modern_menu::Icon::Danger),
        ]
    } else {
        vec![
            modern_menu::Entry::Header(app_name),
            modern_menu::Entry::action(180, bar_text("打开启动台", "開啟啟動台", "Launchpad"), modern_menu::Icon::Spark),
            modern_menu::Entry::action(harbor_studio::bridge::OPEN_SPOTLIGHT as u32, bar_text("聚焦搜索", "聚焦搜尋", "Spotlight"), modern_menu::Icon::Open),
            modern_menu::Entry::action(harbor_studio::bridge::OPEN_WINDOW_OVERVIEW as u32, bar_text("窗口总览", "視窗總覽", "Window overview"), modern_menu::Icon::Open),
            modern_menu::Entry::action(169, bar_text("打开 HarborDock Studio", "開啟 HarborDock Studio", "Open HarborDock Studio"), modern_menu::Icon::Settings),
            modern_menu::Entry::action(164, bar_text("打开性能监控", "開啟效能監視器", "Performance Monitor"), modern_menu::Icon::Open),
        ]
    };
    with_bar(|s| s.open_menu = Some(BarAction::ActiveApp));
    render_bar(hwnd);
    let cmd = modern_menu::show(hwnd, pt, entries);
    with_bar(|s| s.open_menu = None);
    render_bar(hwnd);
    match cmd {
        0 => {}
        MENU_APP_CENTER if valid_ext => {
            if IsZoomed(target) != 0 || IsIconic(target) != 0 {
                ShowWindow(target, SW_RESTORE);
            }
            let mut rc: RECT = zeroed();
            if GetWindowRect(target, &mut rc) != 0 {
                let mon = MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST);
                let mut mi: MONITORINFO = zeroed();
                mi.cbSize = size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(mon, &mut mi) != 0 {
                    let (x, y, w, h) =
                        centered_window_rect(mi.rcWork, rc.right - rc.left, rc.bottom - rc.top);
                    SetWindowPos(target, 0, x, y, w, h, SWP_NOZORDER);
                    SetForegroundWindow(target);
                }
            }
        }
        MENU_APP_MAX_RESTORE if valid_ext => {
            ShowWindow(target, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
            SetForegroundWindow(target);
        }
        MENU_APP_MINIMIZE if valid_ext => {
            ShowWindow(target, SW_MINIMIZE);
        }
        MENU_APP_CLOSE if valid_ext => {
            let _ = PostMessageW(target, WM_CLOSE, 0, 0);
        }
        other => send_dock_cmd(other as usize),
    }
}

fn focus_entry() -> modern_menu::Entry {
    let focus = with_bar(|state| state.activities.focus).unwrap_or_default();
    let verb = if focus.running() {
        bar_text("暂停", "暫停", "Pause")
    } else {
        bar_text("开始", "開始", "Start")
    };
    modern_menu::Entry::action(MENU_FOCUS, format!("{verb} · {}", focus.label(bar_language())), modern_menu::Icon::Spark)
}

fn activity_command(command: Command) {
    with_bar(|state| {
        state.activities = state.session.command(command);
        state.focus_alert = None;
    });
}

unsafe fn show_clock_dropdown(hwnd: HWND) {
    let pt = item_dropdown_anchor(BarAction::Clock);
    let entries = vec![
        modern_menu::Entry::Header(format_full_date_header()),
        focus_entry(),
        modern_menu::Entry::action(154, bar_text("打开桌面日历", "開啟桌面日曆", "Calendar"), modern_menu::Icon::Open),
        modern_menu::Entry::action(158, bar_text("打开今日待办", "開啟今日待辦", "Today’s Tasks"), modern_menu::Icon::Spark),
        modern_menu::Entry::action(157, bar_text("打开全部待办", "開啟全部待辦", "All Tasks"), modern_menu::Icon::Spark),
        modern_menu::Entry::action(156, bar_text("打开番茄专注钟", "開啟番茄專注鐘", "Pomodoro"), modern_menu::Icon::Layers),
        modern_menu::Entry::action(159, bar_text("打开传统黄历", "開啟傳統黃曆", "Almanac"), modern_menu::Icon::Folder),
        modern_menu::Entry::Separator,
        modern_menu::Entry::action(151, bar_text("打开天气与地点", "開啟天氣與地點", "Weather & Location"), modern_menu::Icon::Palette),
    ];
    with_bar(|s| s.open_menu = Some(BarAction::Clock));
    render_bar(hwnd);
    let cmd = modern_menu::show(hwnd, pt, entries);
    with_bar(|s| s.open_menu = None);
    if cmd == MENU_FOCUS {
        activity_command(Command::Toggle);
        render_bar(hwnd);
        return;
    }
    render_bar(hwnd);
    if cmd != 0 {
        send_dock_cmd(cmd as usize);
    }
}

unsafe fn show_volume_dropdown(hwnd: HWND) {
    let audio = harbor_studio::audio::read_master_audio();
    let (dark, accent_rgb) = with_bar(|s| {
        s.volume = audio.volume;
        s.muted = audio.muted;
        (s.dark, s.accent_rgb)
    })
    .unwrap_or((true, 0x60A5FA));
    let pt = item_dropdown_anchor(BarAction::Volume);
    volume_flyout::show(hwnd, pt, dark, accent_rgb, move |vol, muted| {
        with_bar(|s| {
            s.volume = vol;
            s.muted = muted;
            s.vol_badge_until = Some(Instant::now() + Duration::from_millis(1800));
        });
        render_bar(hwnd);
    });
}

unsafe extern "system" fn menubar_wheel_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && wp == WM_MOUSEWHEEL as usize && lp != 0 {
        let bar_hwnd = WHEEL_BAR_HWND.load(Ordering::Acquire);
        if bar_hwnd != 0 && IsWindowVisible(bar_hwnd) != 0 {
            let info = &*(lp as *const MSLLHOOKSTRUCT);
            let mut rc: RECT = zeroed();
            if GetWindowRect(bar_hwnd, &mut rc) != 0
                && info.pt.x >= rc.left
                && info.pt.x < rc.right
                && info.pt.y >= rc.top
                && info.pt.y < rc.bottom
            {
                let wparam = (info.mouseData as usize) & 0xFFFF_0000;
                let lparam = (((info.pt.y as i16 as u16) as isize) << 16)
                    | ((info.pt.x as i16 as u16) as isize);
                PostMessageW(bar_hwnd, WM_MOUSEWHEEL, wparam, lparam);
                return 1;
            }
        }
    }
    CallNextHookEx(0, code, wp, lp)
}

unsafe fn show_now_playing_dropdown(hwnd: HWND) {
    let Some((media, activities, primary)) = with_bar(|state| (state.media.clone(), state.activities.clone(), state.primary())) else {
        return;
    };
    let pt = item_dropdown_anchor(BarAction::NowPlaying);
    let items: Vec<_> = activities.items(media.is_some()).collect();
    let mut entries = vec![modern_menu::Entry::Header(bar_text("实时活动", "即時活動", "Live Activities").into())];
    for (index, &item) in items.iter().enumerate() {
        if let Some(label) = activities.label(item, bar_language()).or_else(|| media.as_ref().map(format_now_playing_pill)) {
            entries.push(modern_menu::Entry::checked(MENU_ACTIVITY + index as u32, label, modern_menu::Icon::Layers, Some(item) == primary));
        }
    }
    entries.push(focus_entry());
    entries.push(modern_menu::Entry::action(MENU_RESET_FOCUS, bar_text("重置专注", "重設專注", "Reset focus"), modern_menu::Icon::Open));
    let observer = with_bar(|state| state.media_observer.clone()).flatten();
    let players = observer.as_ref().map(|observer| observer.players()).unwrap_or_default();
    if let Some(observer) = observer.as_ref().filter(|_| !players.is_empty()) {
        let mut options = vec![modern_menu::Entry::checked(MENU_SOURCE,
            bar_text("自动跟随播放", "自動跟隨播放", "Follow playback"), modern_menu::Icon::Spark, !observer.pinned())];
        for (index, track) in players.iter().enumerate() {
            options.push(modern_menu::Entry::checked(MENU_SOURCE + 1 + index as u32,
                format!("{} · {}", track.platform, truncate_chars(&track.title, 20)), modern_menu::Icon::Layers,
                observer.pinned() && media.as_ref().is_some_and(|item| item.target == track.target)));
        }
        entries.push(modern_menu::Entry::submenu(bar_text("播放器", "播放器", "Player"), modern_menu::Icon::Layers, options));
    }
    if let Some(media) = &media {
        let header = if media.artist.is_empty() {
            format!("{} · {}", media.platform, truncate_chars(&media.title, 26))
        } else {
            format!(
                "{} · {} — {}",
                media.platform,
                truncate_chars(&media.title, 18),
                truncate_chars(&media.artist, 12)
            )
        };
        entries.extend([modern_menu::Entry::Separator, modern_menu::Entry::Header(header)]);
        use harbor_activity_island::MusicAction;
        if media.origin == harbor_activity_island::MediaOrigin::Audio && media.actions.iter().all(Option::is_none) {
            entries.push(modern_menu::Entry::Header(bar_text("在播放器中开启系统媒体控制", "在播放器中開啟系統媒體控制", "Enable system media controls in the player").into()));
        }
        let toggle = if media.playing { MusicAction::Pause } else { MusicAction::Resume };
        if media.actions.contains(&Some(toggle)) {
            entries.push(modern_menu::Entry::action(
                MENU_MEDIA_TOGGLE,
                if media.playing { bar_text("暂停播放", "暫停播放", "Pause") } else { bar_text("继续播放", "繼續播放", "Play") },
                modern_menu::Icon::Spark,
            ));
        }
        if media.actions.contains(&Some(MusicAction::Previous)) {
            entries.push(modern_menu::Entry::action(MENU_MEDIA_PREV, bar_text("上一曲", "上一首", "Previous"), modern_menu::Icon::Open));
        }
        if media.actions.contains(&Some(MusicAction::Next)) {
            entries.push(modern_menu::Entry::action(MENU_MEDIA_NEXT, bar_text("下一曲", "下一首", "Next"), modern_menu::Icon::Open));
        }
        entries.extend([
            modern_menu::Entry::Separator,
            modern_menu::Entry::action(162, bar_text("打开本地音乐播放器", "開啟本機音樂播放器", "Local Music Player"), modern_menu::Icon::Layers),
        ]);
    }
    with_bar(|s| s.open_menu = Some(BarAction::NowPlaying));
    render_bar(hwnd);
    let cmd = modern_menu::show(hwnd, pt, entries);
    with_bar(|s| s.open_menu = None);
    match cmd {
        MENU_FOCUS => activity_command(Command::Toggle),
        MENU_RESET_FOCUS => activity_command(Command::Reset),
        id if id >= MENU_SOURCE => {
            if let Some(observer) = observer {
                let track = (id - MENU_SOURCE).checked_sub(1).and_then(|index| players.get(index as usize));
                if observer.select(track.map(|track| track.target)) {
                    activity_command(if track.is_some_and(|track| !track.playing) { Command::PeekPaused } else { Command::Select(Some(Activity::Media)) });
                }
            }
        }
        id if id >= MENU_ACTIVITY => {
            if let Some(&item) = items.get((id - MENU_ACTIVITY) as usize) {
                activity_command(if item == Activity::Media && media.as_ref().is_some_and(|track| !track.playing) {
                    Command::PeekPaused
                } else { Command::Select(Some(item)) });
            }
        }
        MENU_MEDIA_TOGGLE | MENU_MEDIA_PREV | MENU_MEDIA_NEXT => {
            use harbor_activity_island::MusicAction;
            let Some(media) = media else { return };
            let action = match cmd {
                MENU_MEDIA_PREV => MusicAction::Previous,
                MENU_MEDIA_NEXT => MusicAction::Next,
                _ if media.playing => MusicAction::Pause,
                _ => MusicAction::Resume,
            };
            with_bar(|state| state.control(media.target, action));
        }
        0 => {}
        other => send_dock_cmd(other as usize),
    }
    render_bar(hwnd);
}

fn stash_page(files: &[String], page: usize) -> Vec<(u32, String)> {
    files.iter().enumerate().skip(page * 6).take(6)
        .map(|(index, path)| (9200 + index as u32, path.clone())).collect()
}

unsafe fn show_stash(hwnd: HWND) {
    use modern_menu::{Entry, Icon};
    const PREVIOUS: u32 = 1;
    const NEXT: u32 = 2;
    const CLEAR: u32 = 3;
    if modern_menu::is_open() { return; }
    let anchor = item_dropdown_anchor(BarAction::Widgets);
    let files = stash::files();
    let pages = files.len().div_ceil(6).max(1);
    let mut page = 0;
    with_bar(|state| state.open_menu = Some(BarAction::Widgets));
    render_bar(hwnd);
    while IsWindow(hwnd) != 0 {
        let items = stash_page(&files, page);
        let mut entries = vec![Entry::Header(if files.is_empty() {
            bar_text("拖入文件到顶栏即可暂存", "拖入檔案到頂欄即可暫存", "Drop files on the bar to stash").into()
        } else {
            format!("{} · {}/{}", bar_text("单击打开，拖出复制", "按一下開啟，拖出複製", "Open or drag to copy"), page + 1, pages)
        })];
        entries.extend(items.iter().map(|(id, path)| Entry::action(*id, stash::display_name(path, &files), Icon::Open)));
        if page > 0 { entries.push(Entry::action(PREVIOUS, bar_text("上一页", "上一頁", "Previous"), Icon::Layers)); }
        if page + 1 < pages { entries.push(Entry::action(NEXT, bar_text("下一页", "下一頁", "Next"), Icon::Layers)); }
        if !files.is_empty() {
            entries.push(Entry::Separator);
            entries.push(Entry::danger(CLEAR, bar_text("清空记录（保留原件）", "清空記錄（保留原檔）", "Clear list (keep files)"), Icon::Danger));
        }
        match modern_menu::show_stash_page(hwnd, anchor, entries, [PREVIOUS, NEXT], &items) {
            PREVIOUS if page > 0 => page -= 1,
            NEXT if page + 1 < pages => page += 1,
            CLEAR => { stash::clear(&files); break; }
            id => {
                if let Some((_, path)) = items.iter().find(|(command, _)| *command == id) { stash::open(path); }
                break;
            }
        }
    }
    with_bar(|state| state.open_menu = None);
    render_bar(hwnd);
    sync_anim_timer(hwnd);
}

unsafe fn show_widgets_dropdown(hwnd: HWND) {
    let pt = item_dropdown_anchor(BarAction::Widgets);
    let mut entries = vec![
        modern_menu::Entry::Header(bar_text("桌面玻璃小组件（点击开关）", "桌面玻璃小工具（點選切換）", "Toggle Glass Widgets").into()),
    ];
    entries.extend(modern_menu::widget_entries(bar_language()));
    entries.extend([
        modern_menu::Entry::Separator,
        modern_menu::Entry::action(
            MENU_STASH,
            bar_text("文件暂存", "檔案暫存", "File Stash"),
            modern_menu::Icon::Folder,
        ),
        modern_menu::Entry::action(
            MENU_WIDGET_STUDIO,
            bar_text("管理全部小组件（Studio）", "管理所有小工具（Studio）", "Manage Widgets (Studio)"),
            modern_menu::Icon::Settings,
        ),
        modern_menu::Entry::danger(
            MENU_WIDGET_CLOSE_ALL,
            bar_text("收起全部桌面小组件", "收起所有桌面小工具", "Close All Widgets"),
            modern_menu::Icon::Power,
        ),
    ]);
    with_bar(|s| s.open_menu = Some(BarAction::Widgets));
    render_bar(hwnd);
    let cmd = modern_menu::show(hwnd, pt, entries);
    with_bar(|s| s.open_menu = None);
    render_bar(hwnd);
    sync_anim_timer(hwnd);
    match cmd {
        MENU_STASH => show_stash(hwnd),
        MENU_WIDGET_STUDIO => {
            let _ = crate::actions::open_studio_page_in_process("widgets");
        }
        MENU_WIDGET_CLOSE_ALL => {
            harbor_studio::close_all_glass_widgets();
        }
        id => {
            if let Some(kind) = crate::actions::panel(id).and_then(crate::actions::widget_kind) {
                let _ = crate::actions::toggle_glass_widget_in_process(kind);
            }
        }
    }
}

fn execute_bar_action(hwnd: HWND, action: BarAction) {
    match action {
        BarAction::More => {
            let Some((actions, language)) = with_bar(|state| {
                state.open_menu = Some(BarAction::More);
                (state.overflow.clone(), state.language)
            }) else { return };
            let entries = actions.iter().enumerate().map(|(index, item)| {
                modern_menu::Entry::action(index as u32 + 1, item.caption(language), modern_menu::Icon::Open)
            }).collect();
            let command = unsafe { modern_menu::show(hwnd, item_dropdown_anchor(action), entries) };
            let selected = with_bar(|state| {
                state.open_menu = None;
                let item = *actions.get(command.checked_sub(1)? as usize)?;
                (!state.has_reminder() && state.layout.contains(item) && !state.hidden_for_fullscreen).then_some(item)
            }).flatten();
            render_bar(hwnd);
            if let Some(item) = selected {
                execute_bar_action(hwnd, item);
            }
        }
        BarAction::Brand => unsafe { show_brand_dropdown(hwnd) },
        BarAction::ActiveApp => unsafe { show_active_app_dropdown(hwnd) },
        BarAction::Launcher => send_dock_cmd(180),
        BarAction::Appearance => {
            let _ = crate::actions::open_studio_page_in_process("appearance");
        }
        BarAction::Widgets => {
            unsafe { show_widgets_dropdown(hwnd) };
        }
        BarAction::Performance | BarAction::Telemetry => {
            let _ = crate::actions::open_studio_page_in_process("performance");
        }
        BarAction::NowPlaying => unsafe { show_now_playing_dropdown(hwnd) },
        BarAction::Reminder => {
            if crate::actions::show_tasks_in_process().is_ok() {
                let pin = with_bar(|state| {
                    if let Some(banner) = &mut state.banner {
                        banner.clear();
                    }
                    state.pin_above_apps()
                });
                if let Some(pin) = pin {
                    apply_z_order(hwnd, pin);
                    render_bar(hwnd);
                }
            }
        }
        BarAction::Volume => unsafe { show_volume_dropdown(hwnd) },
        BarAction::ControlCenter => {
            let anchor = with_bar(|s| {
                let scale = s.scale();
                let h_px = (BAR_H_DIP * scale).round() as i32;
                let rect = s.anchor_item(action).map(|item| item.rect);
                let left = s.mon_rect.left + (rect.map_or(10.0, |rect| rect.x) * scale).round() as i32;
                harbor_control_center::Bounds {
                    left,
                    top: s.mon_rect.top,
                    right: left + (rect.map_or(30.0, |rect| rect.w) * scale).round() as i32,
                    bottom: s.mon_rect.top + h_px,
                }
            });
            let _ = crate::actions::open_quick_center_in_process(anchor);
        }
        BarAction::Clock => {
            unsafe { show_clock_dropdown(hwnd) };
        }
    }
}

fn show_context_menu(hwnd: HWND) {
    let (topmost, auto_hide) = with_bar(|s| (s.topmost, s.auto_hide)).unwrap_or((true, false));
    let mut pt: POINT = unsafe { zeroed() };
    unsafe { GetCursorPos(&mut pt) };
    let entries = vec![
        modern_menu::Entry::Header(bar_text("macOS 顶部状态栏", "macOS 頂部狀態列", "macOS Menu Bar").into()),
        modern_menu::Entry::action(187, bar_text("切换至「海港融合风格」（灵动岛）", "切換至海港融合（動態島）", "Use Harbor Fusion (Island)"), modern_menu::Icon::Spark),
        modern_menu::Entry::checked(190, bar_text("自动隐藏（鼠标移至顶边滑出）", "自動隱藏（移至頂端顯示）", "Auto-hide Menu Bar"), modern_menu::Icon::Edge, auto_hide),
        modern_menu::Entry::checked(189, bar_text("状态栏始终置顶", "狀態列永遠置頂", "Keep Menu Bar on Top"), modern_menu::Icon::Topmost, topmost),
        modern_menu::Entry::Separator,
        modern_menu::Entry::action(152, bar_text("打开控制中心", "開啟控制中心", "Control Center"), modern_menu::Icon::Layers),
        modern_menu::Entry::action(193, bar_text("后台运行程序（系统托盘）", "背景執行程式（系統匣）", "System Tray"), modern_menu::Icon::Open),
        modern_menu::Entry::action(164, bar_text("系统性能监控", "系統效能監視器", "Performance Monitor"), modern_menu::Icon::Open),
        modern_menu::Entry::action(169, bar_text("打开 HarborDock Studio", "開啟 HarborDock Studio", "Open HarborDock Studio"), modern_menu::Icon::Settings),
        modern_menu::Entry::Separator,
        modern_menu::Entry::action(186, bar_text("关闭顶部状态栏", "關閉頂部狀態列", "Close Menu Bar"), modern_menu::Icon::Power),
    ];
    let cmd = unsafe { modern_menu::show(hwnd, pt, entries) };
    if cmd != 0 {
        send_dock_cmd(cmd as usize);
    }
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        _ if harbor_performance_panel::session_message(msg, wp) => {
            if let Some(paused) = with_bar(|state| state.session_watch.update(msg, wp, lp)).flatten() {
                with_bar(|state| {
                    if paused {
                        state.set_sampling(false);
                        if let Some(banner) = &mut state.banner {
                            banner.clear();
                        }
                    }
                });
                if paused {
                    KillTimer(hwnd, TIMER_FS);
                    KillTimer(hwnd, TIMER_POLL);
                } else {
                    SetTimer(hwnd, TIMER_FS, 140, None);
                    SetTimer(hwnd, TIMER_POLL, 1000, None);
                    if let Some(pin) = with_bar(|state| state.pin_above_apps()) {
                        apply_z_order(hwnd, pin);
                        render_bar(hwnd);
                    }
                }
                sync_anim_timer(hwnd);
            }
            isize::from(msg == WM_POWERBROADCAST)
        }
        WM_APPBAR_CALLBACK => {
            match wp {
                ABN_POSCHANGED => {
                    with_bar(|s| {
                        let (mr, dpi) = resolve_target_monitor(&s.display_mode);
                        s.mon_rect = mr;
                        s.dpi = dpi.max(96);
                    });
                    sync_appbar_registration(hwnd);
                    render_bar(hwnd);
                }
                ABN_FULLSCREENAPP => {
                    let is_fs = lp != 0;
                    let state = with_bar(|s| {
                        s.set_fullscreen(is_fs);
                        (s.auto_hide, s.auto_hide_visible, s.pin_above_apps())
                    });
                    if let Some((auto_hide, ah_vis, topmost)) = state {
                        if is_fs {
                            ShowWindow(hwnd, SW_HIDE);
                        } else if !auto_hide || ah_vis {
                            render_bar(hwnd);
                            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                            apply_z_order(hwnd, topmost || auto_hide);
                        }
                        sync_anim_timer(hwnd);
                    }
                }
                _ => {}
            }
            0
        }
        WM_TIMER if wp == TIMER_FS => {
            let cursor_switched = with_bar(|s| {
                if s.display_mode == "cursor" && s.open_menu.is_none() {
                    let (mr, dpi) = resolve_target_monitor("cursor");
                    if mr.left != s.mon_rect.left
                        || mr.top != s.mon_rect.top
                        || mr.right != s.mon_rect.right
                        || mr.bottom != s.mon_rect.bottom
                    {
                        s.mon_rect = mr;
                        s.dpi = dpi.max(96);
                        return true;
                    }
                }
                false
            })
            .unwrap_or(false);
            if cursor_switched {
                sync_appbar_registration(hwnd);
                render_bar(hwnd);
            }
            let covered = super::fullscreen::covering(hwnd);
            let state_change = with_bar(|s| {
                let prev = s.hidden_for_fullscreen;
                s.set_fullscreen(covered);
                (
                    prev,
                    s.pin_above_apps(),
                    s.has_reminder(),
                    s.auto_hide,
                    s.auto_hide_visible,
                    s.auto_hide_leave_since,
                    s.open_menu.is_some() || s.seek.is_some(),
                    s.mon_rect,
                    s.scale(),
                    s.slide_target,
                )
            });
            if let Some((
                was_hidden,
                topmost,
                has_reminder,
                auto_hide,
                ah_vis,
                leave_since,
                menu_open,
                mon,
                scale,
                slide_target,
            )) = state_change
            {
                if covered && !was_hidden {
                    ShowWindow(hwnd, SW_HIDE);
                    sync_anim_timer(hwnd);
                } else if auto_hide {
                    if covered {
                        if ah_vis || slide_target > 0.5 {
                            with_bar(|s| {
                                s.auto_hide_visible = false;
                                s.auto_hide_leave_since = None;
                                s.slide_t = 0.0;
                                s.slide_target = 0.0;
                            });
                            ShowWindow(hwnd, SW_HIDE);
                            sync_anim_timer(hwnd);
                        }
                    } else {
                        let mut pt: POINT = zeroed();
                        if GetCursorPos(&mut pt) != 0 {
                            let h_px = bar_height_px(scale);
                            let at_top_edge = pt.y <= mon.top + 2
                                && pt.x >= mon.left
                                && pt.x <= mon.right;
                            let inside_bar = pt.y >= mon.top
                                && pt.y <= mon.top + h_px + 10
                                && pt.x >= mon.left
                                && pt.x <= mon.right;
                            if !ah_vis || slide_target < 0.5 || was_hidden {
                                if at_top_edge || has_reminder || (was_hidden && ah_vis) {
                                    with_bar(|s| {
                                        s.auto_hide_visible = true;
                                        s.auto_hide_leave_since = None;
                                        s.slide_target = 1.0;
                                    });
                                    render_bar(hwnd);
                                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                                    apply_z_order(hwnd, true);
                                    sync_anim_timer(hwnd);
                                }
                            } else if inside_bar || menu_open || has_reminder {
                                if leave_since.is_some() {
                                    with_bar(|s| s.auto_hide_leave_since = None);
                                }
                            } else {
                                match leave_since {
                                    None => {
                                        with_bar(|s| s.auto_hide_leave_since = Some(Instant::now()));
                                    }
                                    Some(since) if since.elapsed() >= Duration::from_millis(380) => {
                                        with_bar(|s| {
                                            s.auto_hide_leave_since = None;
                                            s.slide_target = 0.0;
                                        });
                                        sync_anim_timer(hwnd);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                } else if !covered && was_hidden {
                    render_bar(hwnd);
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    apply_z_order(hwnd, topmost);
                    sync_anim_timer(hwnd);
                } else if !covered && topmost && !menu_open {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                    if (ex & WS_EX_TOPMOST) == 0 {
                        apply_z_order(hwnd, true);
                    }
                }
            }
            0
        }
        WM_TIMER if wp == TIMER_ANIM => {
            let mut should_hide = false;
            let mut should_paint = false;
            with_bar(|s| {
                let now = Instant::now();
                let dt = now
                    .saturating_duration_since(s.last_anim_tick)
                    .as_secs_f32()
                    .clamp(0.004, 0.05);
                s.last_anim_tick = now;

                if s.auto_hide {
                    let speed = if s.slide_target > s.slide_t { 5.8 } else { 4.8 };
                    let diff = s.slide_target - s.slide_t;
                    if diff.abs() > 0.002 {
                        let step = (diff.signum() * speed * dt).clamp(-diff.abs(), diff.abs());
                        s.slide_t = (s.slide_t + step).clamp(0.0, 1.0);
                        should_paint = true;
                    } else {
                        s.slide_t = s.slide_target;
                    }
                    if s.slide_target <= 0.01 && s.slide_t <= 0.01 {
                        s.slide_t = 0.0;
                        s.auto_hide_visible = false;
                        should_hide = true;
                    }
                }

                let alpha_blend = 1.0 - (-18.0 * dt).exp();
                let pos_blend = 1.0 - (-22.0 * dt).exp();
                let active_hover = s.open_menu.or(s.hover);
                if let Some(target_item) = active_hover
                    .and_then(|act| s.items.iter().find(|i| i.action == act))
                    .cloned()
                {
                    if s.hover_pill_alpha <= 0.02 || s.hover_pill_w <= 1.0 {
                        s.hover_pill_x = target_item.rect.x;
                        s.hover_pill_w = target_item.rect.w;
                    } else {
                        s.hover_pill_x += (target_item.rect.x - s.hover_pill_x) * pos_blend;
                        s.hover_pill_w += (target_item.rect.w - s.hover_pill_w) * pos_blend;
                    }
                    let next_a = s.hover_pill_alpha + (1.0 - s.hover_pill_alpha) * alpha_blend;
                    if (next_a - s.hover_pill_alpha).abs() > 0.002
                        || (target_item.rect.x - s.hover_pill_x).abs() > 0.2
                        || (target_item.rect.w - s.hover_pill_w).abs() > 0.2
                    {
                        should_paint = true;
                    }
                    s.hover_pill_alpha = if next_a > 0.99 { 1.0 } else { next_a };
                } else if s.hover_pill_alpha > 0.005 {
                    s.hover_pill_alpha *= 1.0 - alpha_blend;
                    if s.hover_pill_alpha < 0.01 {
                        s.hover_pill_alpha = 0.0;
                    }
                    should_paint = true;
                }

                let visible = !s.auto_hide || s.auto_hide_visible || s.slide_t > 0.01;
                if visible && s.animate_media() {
                    s.eq_phase = (s.eq_phase + dt * 4.4) % std::f32::consts::TAU;
                    should_paint = true;
                }
            });
            if should_hide {
                ShowWindow(hwnd, SW_HIDE);
            } else if should_paint {
                render_bar(hwnd);
            }
            sync_anim_timer(hwnd);
            0
        }
        WM_TIMER if wp == TIMER_POLL => {
            let pin_change = with_bar(|state| {
                if state.session_watch.paused() || state.hidden_for_fullscreen {
                    return None;
                }
                let before = state.pin_above_apps();
                if let Some(banner) = &mut state.banner {
                    banner.poll(Instant::now());
                }
                let after = state.pin_above_apps();
                (before != after).then_some(after)
            });
            if let Some(Some(pin)) = pin_change {
                apply_z_order(hwnd, pin);
            }
            let hidden = with_bar(|s| {
                let hidden = s.session_watch.paused() || s.hidden_for_fullscreen || (s.auto_hide && !s.auto_hide_visible && s.slide_t <= 0.01);
                s.set_sampling(!hidden);
                hidden
            })
            .unwrap_or(false);
            if hidden {
                return 0;
            }
            let audio = harbor_studio::audio::read_master_audio();
            let (dark, accent_rgb) = load_theme_visual();
            with_bar(|s| {
                if let Some(m) = s.sampler.tick().or_else(|| s.compact_sampler.tick()) {
                    s.metrics = m;
                }
                let (next_app, next_hwnd) = sample_foreground_app(&s.active_app, s.last_external_hwnd);
                s.active_app = next_app;
                s.last_external_hwnd = next_hwnd;
                s.clock_text = format_clock(s.language);
                s.dark = dark;
                s.accent_rgb = accent_rgb;
                s.volume = audio.volume;
                s.muted = audio.muted;
                if s.layout.contains(BarAction::NowPlaying) || s.layout.contains(BarAction::Clock) {
                    let present = !s.has_reminder() && s.hover.is_none() && s.open_menu.is_none()
                        && s.items.iter().any(|item| item.action == BarAction::NowPlaying);
                    let (frame, finished) = s.session.poll(present);
                    s.activities = frame;
                    if finished { s.focus_alert = Some(Instant::now() + Duration::from_secs(3)); }
                }
                s.poll_media();
            });
            render_bar(hwnd);
            sync_anim_timer(hwnd);
            0
        }
        WM_MBUTTONUP => {
            let hit = with_bar(|state| hit_at(&state.items, state.scale(), lp)).flatten();
            if hit == Some(BarAction::NowPlaying) {
                with_bar(|state| {
                    if state.primary() != Some(Activity::Media) { return; }
                    use harbor_activity_island::MusicAction;
                    if let Some(media) = &state.media {
                        let action = if media.playing { MusicAction::Pause } else { MusicAction::Resume };
                        state.control(media.target, action);
                    }
                });
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) & 0xFFFF) as i16;
            let fine = GetKeyState(VK_SHIFT as i32) < 0;
            let step_pct: i32 = if fine {
                if delta > 0 { 1 } else { -1 }
            } else if delta > 0 {
                2
            } else {
                -2
            };
            let next_vol = with_bar(|s| {
                let next = (s.volume as i32 + step_pct).clamp(0, 100) as u8;
                s.volume = next;
                if next > 0 {
                    s.muted = false;
                }
                s.vol_badge_until = Some(Instant::now() + Duration::from_millis(1800));
                next
            });
            if let Some(pct) = next_vol {
                harbor_studio::audio::set_master_volume_scalar_async(pct as f32 / 100.0);
                render_bar(hwnd);
            }
            0
        }
        WM_MOUSEMOVE => {
            let changed = with_bar(|s| {
                if let Some(drag) = &mut s.seek {
                    drag.update(lp as i16 as f32);
                    return true;
                }
                if !s.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    s.tracking_leave = true;
                }
                let next = hit_at(&s.items, s.scale(), lp);
                if next != s.hover {
                    s.hover = next;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if changed {
                render_bar(hwnd);
                sync_anim_timer(hwnd);
            }
            0
        }
        WM_MOUSELEAVE => {
            let changed = with_bar(|s| {
                s.tracking_leave = false;
                s.pressed = None;
                s.hover.take().is_some()
            })
            .unwrap_or(false);
            if changed {
                render_bar(hwnd);
                sync_anim_timer(hwnd);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let seeking = with_bar(|state| {
                state.pressed = hit_at(&state.items, state.scale(), lp);
                if state.pressed != Some(BarAction::NowPlaying) || state.primary() != Some(Activity::Media) || state.showing_focus_alert() { return false; }
                state.seek = state.media.as_ref().and_then(|media| begin_seek(&state.items, media, state.scale(), lp));
                if state.seek.is_some() { state.pressed = None; }
                state.seek.is_some()
            });
            if seeking == Some(true) {
                SetCapture(hwnd);
                render_bar(hwnd);
            }
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if with_bar(|state| state.seek.take()).flatten().is_some() { render_bar(hwnd); }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_LBUTTONUP => {
            if let Some(mut drag) = with_bar(|state| state.seek.take()).flatten() {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                    drag.update(lp as i16 as f32);
                    with_bar(|state| {
                        state.poll_media();
                        if state.primary() != Some(Activity::Media) || state.showing_focus_alert() { return; }
                        if let (Some(media), Some(observer)) = (&state.media, &state.media_observer) {
                            if drag.preview(media.target, media.seek).is_some() && observer.seek(drag) {
                                state.media = observer.latest();
                            }
                        }
                    });
                }
                render_bar(hwnd);
                return 0;
            }
            let hit = with_bar(|state| {
                let pressed = state.pressed.take()?;
                hit_at(&state.items, state.scale(), lp).filter(|action| *action == pressed)
            }).flatten();
            if let Some(action) = hit {
                execute_bar_action(hwnd, action);
            }
            0
        }
        WM_RBUTTONUP => {
            show_context_menu(hwnd);
            0
        }
        WM_COMMAND => {
            let cmd = wp & 0xFFFF;
            if cmd == CMD_RELOAD_THEME {
                let (dark, accent_rgb) = load_theme_visual();
                with_bar(|s| {
                    s.dark = dark;
                    s.accent_rgb = accent_rgb;
                });
                render_bar(hwnd);
            } else if cmd == CMD_SYNC_LAYOUT {
                let layout = shell_state::load_from_env().menubar_layout;
                with_bar(|state| state.sync_layout(layout));
                render_bar(hwnd);
                sync_anim_timer(hwnd);
            } else if cmd == CMD_SYNC_TOPMOST {
                let next = harbor_app_preferences::shell_state::load_from_env().menubar_topmost;
                if let Some(pin) = with_bar(|state| {
                    state.topmost = next;
                    state.pin_above_apps()
                }) {
                    apply_z_order(hwnd, pin);
                }
            } else if cmd == CMD_SYNC_AUTO_HIDE {
                let auto_hide = harbor_app_preferences::shell_state::load_from_env().menubar_auto_hide;
                let (next_auto_hide, topmost, covered) = with_bar(|s| {
                    s.auto_hide = auto_hide;
                    s.auto_hide_visible = true;
                    s.auto_hide_leave_since = None;
                    s.slide_target = if s.auto_hide && !s.has_reminder() { 0.0 } else { 1.0 };
                    if !s.auto_hide {
                        s.slide_t = 1.0;
                    }
                    (s.auto_hide, s.pin_above_apps(), s.hidden_for_fullscreen)
                })
                .unwrap_or((false, true, false));
                if next_auto_hide {
                    unregister_appbar(hwnd);
                    sync_anim_timer(hwnd);
                } else {
                    sync_appbar_registration(hwnd);
                    if !covered {
                        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        apply_z_order(hwnd, topmost);
                        render_bar(hwnd);
                    }
                    sync_anim_timer(hwnd);
                }
            } else if cmd == CMD_OPEN_VOLUME_FLYOUT {
                show_volume_dropdown(hwnd);
            }
            0
        }
        WM_WINDOWPOSCHANGED => {
            let registered = with_bar(|s| s.appbar_registered).unwrap_or(false);
            if registered {
                let mut abd = AppBarData {
                    cb_size: size_of::<AppBarData>() as u32,
                    hwnd,
                    callback_message: 0,
                    edge: ABE_TOP,
                    rc: zeroed(),
                    lparam: 0,
                };
                SHAppBarMessage(ABM_WINDOWPOSCHANGED, &mut abd);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            harbor_app_preferences::display::invalidate();
            with_bar(|s| {
                let (mr, dpi) = resolve_target_monitor(&s.display_mode);
                s.mon_rect = mr;
                s.dpi = dpi.max(GetDpiForWindow(hwnd)).max(96);
            });
            sync_appbar_registration(hwnd);
            render_bar(hwnd);
            0
        }
        m if m != 0 && m == preferences_changed_message() => {
            let (dark, accent_rgb) = load_theme_visual();
            let saved = shell_state::load_from_env();
            let next_mode = saved.shell_display_mode;
            let prefs = harbor_app_preferences::load_from_env();
            let mode_changed = with_bar(|s| {
                s.dark = dark;
                s.accent_rgb = accent_rgb;
                s.language = prefs.language;
                s.pause_effects = harbor_app_preferences::runtime::current_runtime_policy(&prefs).pause_background_effects;
                s.reduced_motion = super::system_reduced();
                s.sync_layout(saved.menubar_layout);
                s.clock_text = format_clock(s.language);
                if s.display_mode != next_mode || s.interface_scale != prefs.interface_scale {
                    s.interface_scale = prefs.interface_scale;
                    s.display_mode = next_mode;
                    let (mr, dpi) = resolve_target_monitor(&s.display_mode);
                    s.mon_rect = mr;
                    s.dpi = dpi.max(96);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if mode_changed {
                sync_appbar_registration(hwnd);
            }
            render_bar(hwnd);
            0
        }
        WM_DROPFILES => {
            if stash::receive(wp as isize) { show_stash(hwnd); }
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            DragAcceptFiles(hwnd, 0);
            with_bar(|state| std::mem::take(&mut state.session_watch));
            KillTimer(hwnd, TIMER_POLL);
            KillTimer(hwnd, TIMER_FS);
            KillTimer(hwnd, TIMER_ANIM);
            WHEEL_BAR_HWND.store(0, Ordering::Release);
            let hook = WHEEL_HOOK.swap(0, Ordering::AcqRel);
            if hook != 0 {
                UnhookWindowsHookEx(hook);
            }
            unregister_appbar(hwnd);
            PostQuitMessage(0);
            0
        }
        WM_NCDESTROY => {
            BAR.with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    slot.take();
                }
            });
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn run() -> Result<()> {
    unsafe {
        let class_w = wide(WINDOW_CLASS);
        let existing = FindWindowW(class_w.as_ptr(), null());
        if existing != 0 {
            return Ok(());
        }
        let hinst = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(bar_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszMenuName: null(),
            lpszClassName: class_w.as_ptr(),
        };
        RegisterClassW(&wc);

        let saved = shell_state::migrate_display_modes();
        let prefs = harbor_app_preferences::load_from_env();
        let (dark, accent_rgb) = load_theme_visual();
        let (mon_rect, init_dpi) = resolve_target_monitor(&saved.shell_display_mode);
        let pause_effects = harbor_app_preferences::runtime::current_runtime_policy(&prefs).pause_background_effects;

        let (init_app, init_hwnd) = sample_foreground_app("HarborDock", 0);
        let init_audio = harbor_studio::audio::read_master_audio();
        let media_observer = saved.menubar_layout.contains(BarAction::NowPlaying)
            .then(harbor_activity_island::SystemMediaObserver::start).flatten();
        let init_media = media_observer.as_ref().and_then(|o| o.latest());
        BAR.with(|cell| {
            *cell.borrow_mut() = Some(BarState {
                canvas: None,
                banner: Banner::open().ok(),
                sampler: shared_system_sampler().subscribe(),
                compact_sampler: compact_system_sampler().subscribe(),
                metrics: Metrics::default(),
                pause_effects,
                reduced_motion: super::system_reduced(),
                active_app: init_app,
                last_external_hwnd: init_hwnd,
                clock_text: format_clock(prefs.language),
                dark,
                accent_rgb,
                topmost: saved.menubar_topmost,
                auto_hide: saved.menubar_auto_hide,
                appbar_registered: false,
                auto_hide_visible: !saved.menubar_auto_hide,
                auto_hide_leave_since: None,
                hidden_for_fullscreen: false,
                session_watch: Default::default(),
                slide_t: if saved.menubar_auto_hide { 0.0 } else { 1.0 },
                slide_target: if saved.menubar_auto_hide { 0.0 } else { 1.0 },
                hover_pill_x: 0.0,
                hover_pill_w: 0.0,
                hover_pill_alpha: 0.0,
                eq_phase: 0.0,
                anim_running: false,
                last_anim_tick: Instant::now(),
                volume: init_audio.volume,
                muted: init_audio.muted,
                vol_badge_until: None,
                media_observer,
                media: init_media,
                local_observer: saved.menubar_layout.contains(BarAction::NowPlaying)
                    .then(harbor_activity_island::LocalMediaObserver::start).flatten(),
                lyric_line: None,
                session: Session::default(),
                activities: Frame::default(),
                focus_alert: None,
                hover: None,
                open_menu: None,
                tracking_leave: false,
                items: Vec::new(),
                layout: saved.menubar_layout.clone(),
                overflow: Vec::new(),
                pressed: None,
                seek: None,
                dpi: init_dpi.max(96),
                interface_scale: prefs.interface_scale,
                language: prefs.language,
                mon_rect,
                display_mode: saved.shell_display_mode.clone(),
            });
        });

        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED
            | if saved.menubar_topmost { WS_EX_TOPMOST } else { 0 };
        let hwnd = CreateWindowExW(
            ex,
            class_w.as_ptr(),
            wide("HarborDock MenuBar").as_ptr(),
            WS_POPUP,
            mon_rect.left,
            mon_rect.top,
            (mon_rect.right - mon_rect.left).max(1),
            32,
            0,
            0,
            hinst,
            null(),
        );
        if hwnd != 0 && harbor_app_preferences::trial::mark_window(hwnd).is_err() {
            DestroyWindow(hwnd);
            return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "无法标记共存试用顶栏"));
        }
        if hwnd == 0 {
            BAR.with(|cell| {
                let _ = cell.try_borrow_mut().map(|mut s| s.take());
            });
            return Ok(());
        }
        with_bar(|s| {
            s.dpi = GetDpiForWindow(hwnd).max(96);
        });
        DragAcceptFiles(hwnd, 1);
        WHEEL_BAR_HWND.store(hwnd, Ordering::Release);
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(menubar_wheel_hook), hinst, 0);
        WHEEL_HOOK.store(hook, Ordering::Release);
        if !saved.menubar_auto_hide {
            sync_appbar_registration(hwnd);
            render_bar(hwnd);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            apply_z_order(hwnd, saved.menubar_topmost);
        } else {
            render_bar(hwnd);
            ShowWindow(hwnd, SW_HIDE);
        }
        let watch = harbor_performance_panel::SessionWatch::listen(hwnd);
        with_bar(|state| state.session_watch = watch);
        SetTimer(hwnd, TIMER_POLL, 1000, None);
        SetTimer(hwnd, TIMER_FS, 140, None);
        sync_anim_timer(hwnd);
        harbor_studio::notify_studio_state_changed();

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        harbor_studio::notify_studio_state_changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stash_pagination_keeps_same_named_files_bound_to_their_original_paths() {
        let files: Vec<_> = (0..13).map(|index| format!(r"C:\folder{index}\海港.txt")).collect();
        let rows: Vec<_> = (0..4).flat_map(|page| stash_page(&files, page)).collect();
        assert_eq!(rows.len(), files.len());
        for (index, (command, path)) in rows.iter().enumerate() {
            assert_eq!(*command as usize, 9200 + index);
            assert_eq!(path, &files[index]);
            assert_eq!(stash::display_name(path, &files), format!("海港.txt · folder{index}"));
        }
    }

    #[test]
    fn moved_actions_and_overflow_use_the_painted_bounds_at_each_scale() {
        let mut layout = BarLayout::default();
        layout.center.push(layout.right.pop().unwrap());
        layout.left.reverse();
        for dpi in [96, 120, 144] {
            let scale = bar_scale(dpi, 100);
            for pixels in [460, 800, 1920] {
                let measured = BarAction::ITEMS.iter().map(|action| HitItem {
                    action: *action,
                    rect: DipRect::new(0.0, 0.0, 92.0, BAR_H_DIP),
                    label: action.caption(Language::English).into(),
                    bold: false,
                }).collect();
                let (items, overflow) = place_items(&layout, pixels as f32 / scale, measured);
                assert_eq!(overflow.is_empty(), pixels == 1920);
                assert_eq!(items.iter().any(|item| item.action == BarAction::More), !overflow.is_empty());
                for item in &items {
                    let center = ((item.rect.x + item.rect.w * 0.5) * scale).round() as isize;
                    assert_eq!(hit_at(&items, scale, center | (12 << 16)), Some(item.action));
                    assert!(!overflow.contains(&item.action));
                    assert!(center < pixels);
                }
                assert_eq!(hit_at(&items, scale, -1), None);
            }
        }
    }

    #[test]
    fn scaled_bar_reserves_the_same_pixels_it_paints() {
        for (dpi, percent, height) in [(96, 75, 24), (96, 125, 35), (144, 125, 53), (192, 200, 112)] {
            let scale = bar_scale(dpi, percent);
            assert_eq!(bar_height_px(scale), height);
            assert!((height as f32 / scale - BAR_H_DIP).abs() < 0.01);
        }
    }

    #[test]
    fn friendly_app_names_map_known_windows_apps() {
        assert_eq!(friendly_app_name("explorer"), "访达 · 资源管理器");
        assert_eq!(friendly_app_name("chrome"), "Google Chrome");
        assert_eq!(friendly_app_name("Code"), "VS Code");
        assert_eq!(friendly_app_name("customapp"), "Customapp");
    }

    #[test]
    fn telemetry_strip_formats_available_hardware_concisely() {
        let mut m = Metrics::default();
        assert_eq!(format_telemetry_strip(&m, Language::SimplifiedChinese), "性能采样中");
        assert_eq!(format_telemetry_strip(&m, Language::English), "Sampling…");
        m.cpu_percent = Some(14.2);
        m.cpu_freq_mhz = Some(2970);
        m.gpu_power_watts = Some(24.1);
        m.gpu_temp_c = Some(23);
        m.memory = Some(harbor_performance_panel::MemoryReading {
            used_bytes: 16,
            total_bytes: 32,
        });
        let strip = format_telemetry_strip(&m, Language::SimplifiedChinese);
        assert!(strip.contains("CPU 14% 2.97GHz"));
        assert!(strip.contains("GPU 24W 23°C"));
        assert!(strip.contains("内存 50%"));
    }

    #[test]
    fn centered_window_rect_clamps_and_centers_in_work_area() {
        let work = RECT {
            left: 0,
            top: 28,
            right: 1920,
            bottom: 1040,
        };
        let (x, y, w, h) = centered_window_rect(work, 1000, 700);
        assert_eq!((w, h), (1000, 700));
        assert_eq!(x, 460);
        assert_eq!(y, 28 + (1012 - 700) / 2);
        let (_, _, big_w, big_h) = centered_window_rect(work, 3000, 2000);
        assert!(big_w <= 1920 - 48 && big_h <= 1012 - 48);
    }

    #[test]
    fn seek_stays_on_the_media_strip_and_leaves_menu_clicks_alone() {
        let mut track = harbor_activity_island::SystemMediaInfo { target: 34, ..Default::default() };
        let items = [HitItem { action: BarAction::NowPlaying, rect: DipRect::new(100.0, 0.0, 120.0, BAR_H_DIP), label: "Player".into(), bold: false }];
        for scale in [1.0, 1.25, 2.0] {
            let point = |height: f32| (160.0_f32 * scale) as isize | (((height * scale).round() as isize) << 16);
            let bottom = point(BAR_H_DIP - 5.0);
            track.seek = None;
            assert!(begin_seek(&items, &track, scale, bottom).is_none());
            track.seek = harbor_activity_island::SeekRange::from_ticks(0, 600_000_000, 0, 600_000_000);
            assert!(begin_seek(&items, &track, scale, point(7.0)).is_none());
            let drag = begin_seek(&items, &track, scale, bottom).unwrap();
            assert_eq!(drag.preview(track.target, track.seek).unwrap().0, 0.5);
            assert!(drag.preview(99, track.seek).is_none());
        }
    }

    #[test]
    fn now_playing_pill_formats_and_truncates_cleanly() {
        let short = harbor_activity_island::SystemMediaInfo {
            platform: "网易云音乐".into(),
            title: "晴天".into(),
            artist: "周杰伦".into(),
            playing: true,
            ..Default::default()
        };
        assert_eq!(format_now_playing_pill(&short), "晴天 · 周杰伦");
        let long = harbor_activity_island::SystemMediaInfo {
            platform: "Spotify".into(),
            title: "A Very Long Track Title That Should Truncate Cleanly".into(),
            artist: "Some Artist".into(),
            playing: false,
            ..Default::default()
        };
        let formatted = format_now_playing_pill(&long);
        assert!(formatted.ends_with('…'));
        assert!(formatted.chars().count() <= 23);
    }

    #[test]
    fn menubar_slide_easing_and_eq_bars_stay_in_bounds() {
        assert_eq!(menubar_slide_y(0, 28, 0.0), -28);
        assert_eq!(menubar_slide_y(0, 28, 1.0), 0);
        let mid = menubar_slide_y(0, 28, 0.5);
        assert!(mid > -14 && mid < 0, "ease-out cubic should be past midpoint at t=0.5, got {mid}");
        for step in 0..20 {
            let bars = eq_bar_heights(step as f32 * 0.35);
            assert!(bars.iter().all(|&h| (3.5..=11.0).contains(&h)));
        }
        assert_eq!(parse_hex_rgb("#0a84ff", 0), 0x0A84FF);
        assert_eq!(parse_hex_rgb("bad", 0x38BDF8), 0x38BDF8);
    }
}
fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

fn format_now_playing_pill(media: &harbor_activity_island::SystemMediaInfo) -> String {
    if media.artist.is_empty() {
        truncate_chars(&media.title, 20)
    } else {
        let combined = format!("{} · {}", media.title, media.artist);
        truncate_chars(&combined, 22)
    }
}
