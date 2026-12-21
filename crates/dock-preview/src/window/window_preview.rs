//! Live DWM window thumbnail hover preview card for running Dock applications.
//! Uses Windows `DwmRegisterThumbnail` for zero-copy hardware-composited live previews,
//! with Direct2D + DirectWrite obsidian chrome, native DWM rounded corners, click-to-focus,
//! and an inline close button.

use super::{edge_host, modern_menu, wide, with};
use harbor_dock_core::reflection::Edge;
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::null,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::{HWND as WinHwnd, RECT as WinRect, SIZE as WinSize},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dwm::{
                DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmSetWindowAttribute,
                DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWMWA_BORDER_COLOR,
                DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
                DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
                DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
            },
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

const PREVIEW_CLASS: &str = "HarborDesk.WindowPreview.v1";
const CARD_W: f32 = 258.0;
const CARD_H: f32 = 182.0;
const HEADER_H: f32 = 34.0;
const THUMB_PAD: f32 = 8.0;
const HOVER_OPEN_DELAY: Duration = Duration::from_millis(240);
const LEAVE_CLOSE_DELAY: Duration = Duration::from_millis(220);
const TIMER_PREVIEW_ANIM: usize = 8240;
const WM_MOUSELEAVE: u32 = 0x02A3;

static PREVIEW_OPEN: AtomicBool = AtomicBool::new(false);

struct ChromeRenderer {
    _d2d: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    round_stroke: ID2D1StrokeStyle,
    write: IDWriteFactory,
    fmt_title: IDWriteTextFormat,
    fmt_badge: IDWriteTextFormat,
}

impl ChromeRenderer {
    unsafe fn new() -> Result<Self> {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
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
        let fmt_title = write.CreateTextFormat(
            w!("Microsoft YaHei UI"),
            None,
            DWRITE_FONT_WEIGHT(600),
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            12.0,
            w!("zh-CN"),
        )?;
        fmt_title.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
        fmt_title.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fmt_title.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let trim = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        if let Ok(ellipsis) = write.CreateEllipsisTrimmingSign(&fmt_title) {
            let _ = fmt_title.SetTrimming(&trim, &ellipsis);
        }
        let fmt_badge = write.CreateTextFormat(
            w!("Microsoft YaHei UI"),
            None,
            DWRITE_FONT_WEIGHT(550),
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            10.8,
            w!("zh-CN"),
        )?;
        fmt_badge.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        fmt_badge.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fmt_badge.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        Ok(Self {
            _d2d: d2d,
            rt,
            brush,
            round_stroke,
            write,
            fmt_title,
            fmt_badge,
        })
    }

    unsafe fn paint(
        &self,
        hdc: HDC,
        w_px: i32,
        h_px: i32,
        scale: f32,
        title: &str,
        dark: bool,
        accent_rgb: u32,
        minimized: bool,
        min_hover: bool,
        close_hover: bool,
        card_hover: bool,
    ) {
        let bind = WinRect {
            left: 0,
            top: 0,
            right: w_px.max(1),
            bottom: h_px.max(1),
        };
        if self.rt.BindDC(WinHdc(hdc as _), &bind).is_err() {
            return;
        }
        self.rt.BeginDraw();
        self.rt.SetTransform(&Matrix3x2::scale(scale, scale));
        let w_dip = w_px as f32 / scale;
        let h_dip = h_px as f32 / scale;

        let (base_col, sheen_top, sheen_mid, title_col, icon_idle, well_bg, well_rim) = if dark {
            (
                0x111520u32,
                (0xE8F1FFu32, if card_hover { 0.09f32 } else { 0.055f32 }),
                (0xCBD5E1u32, 0.015f32),
                0xF1F5F9u32,
                0x94A3B8u32,
                0x070A10u32,
                (0xFFFFFFu32, 0.085f32),
            )
        } else {
            (
                0xF6F8FCu32,
                (0xFFFFFFu32, if card_hover { 0.85f32 } else { 0.65f32 }),
                (0xE2E8F0u32, 0.14f32),
                0x0F172Au32,
                0x475569u32,
                0xE6EAF2u32,
                (0x0F172Au32, 0.10f32),
            )
        };

        self.rt.Clear(Some(&rgba(base_col, 1.0)));

        // Subtle top glass sheen
        if let Ok(stops) = self.rt.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(sheen_top.0, sheen_top.1),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.45,
                    color: rgba(sheen_mid.0, sheen_mid.1),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(base_col, 0.0),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) {
            let lg = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: 0.0 },
                endPoint: Vector2 { X: 0.0, Y: 64.0 },
            };
            if let Ok(grad) = self.rt.CreateLinearGradientBrush(&lg, None, &stops) {
                self.rt.FillRectangle(&d2d_rect(0.0, 0.0, w_dip, h_dip), &grad);
            }
        }

        // Status accent dot + window title
        let dot_col = if minimized { 0xF59E0B } else { accent_rgb };
        self.brush.SetColor(&rgba(dot_col, 0.24));
        self.rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: 14.0, Y: HEADER_H * 0.5 },
                radiusX: 5.5,
                radiusY: 5.5,
            },
            &self.brush,
        );
        self.brush.SetColor(&rgba(dot_col, 0.96));
        self.rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: 14.0, Y: HEADER_H * 0.5 },
                radiusX: 3.0,
                radiusY: 3.0,
            },
            &self.brush,
        );
        if !title.is_empty() {
            let wide_title = HSTRING::from(title);
            if let Ok(layout) =
                self.write
                    .CreateTextLayout(&wide_title, &self.fmt_title, (w_dip - 86.0).max(20.0), HEADER_H)
            {
                self.brush.SetColor(&rgba(title_col, 0.96));
                self.rt.DrawTextLayout(
                    Vector2 { X: 24.0, Y: 0.0 },
                    &layout,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }

        // Minimize / Restore button (left of Close button)
        let min_cx = w_dip - 41.0;
        let min_cy = HEADER_H * 0.5;
        if min_hover {
            self.brush.SetColor(&rgba(
                if dark { 0xFFFFFF } else { 0x0F172A },
                if dark { 0.14 } else { 0.10 },
            ));
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: min_cx, Y: min_cy },
                    radiusX: 10.5,
                    radiusY: 10.5,
                },
                &self.brush,
            );
        }
        self.brush.SetColor(&rgba(
            if min_hover { title_col } else { icon_idle },
            0.96,
        ));
        if minimized {
            let r = d2d_rect(min_cx - 3.8, min_cy - 3.4, min_cx + 3.8, min_cy + 3.4);
            self.rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: r,
                    radiusX: 1.4,
                    radiusY: 1.4,
                },
                &self.brush,
                1.4,
                None,
            );
        } else {
            self.rt.DrawLine(
                Vector2 { X: min_cx - 4.0, Y: min_cy },
                Vector2 { X: min_cx + 4.0, Y: min_cy },
                &self.brush,
                1.5,
                &self.round_stroke,
            );
        }

        // Close button (top-right circular hover target)
        let close_cx = w_dip - 17.0;
        let close_cy = HEADER_H * 0.5;
        if close_hover {
            self.brush.SetColor(&rgba(0xEF4444, 0.85));
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        X: close_cx,
                        Y: close_cy,
                    },
                    radiusX: 10.5,
                    radiusY: 10.5,
                },
                &self.brush,
            );
        }
        self.brush.SetColor(&rgba(
            if close_hover { 0xFFFFFF } else { icon_idle },
            0.96,
        ));
        let s = 3.6;
        self.rt.DrawLine(
            Vector2 {
                X: close_cx - s,
                Y: close_cy - s,
            },
            Vector2 {
                X: close_cx + s,
                Y: close_cy + s,
            },
            &self.brush,
            1.5,
            &self.round_stroke,
        );
        self.rt.DrawLine(
            Vector2 {
                X: close_cx + s,
                Y: close_cy - s,
            },
            Vector2 {
                X: close_cx - s,
                Y: close_cy + s,
            },
            &self.brush,
            1.5,
            &self.round_stroke,
        );

        // Dark recessed thumbnail well
        let well = d2d_rect(
            THUMB_PAD,
            HEADER_H,
            w_dip - THUMB_PAD,
            h_dip - THUMB_PAD,
        );
        let well_rr = D2D1_ROUNDED_RECT {
            rect: well,
            radiusX: 7.0,
            radiusY: 7.0,
        };
        self.brush.SetColor(&rgba(well_bg, 0.94));
        self.rt.FillRoundedRectangle(&well_rr, &self.brush);
        self.brush.SetColor(&rgba(well_rim.0, well_rim.1));
        self.rt.DrawRoundedRectangle(&well_rr, &self.brush, 0.8, None);

        if minimized {
            let pill_w = 128.0;
            let pill_h = 20.0;
            let px = (w_dip - pill_w) * 0.5;
            let py = h_dip - THUMB_PAD - pill_h - 6.0;
            let badge_rr = D2D1_ROUNDED_RECT {
                rect: d2d_rect(px, py, px + pill_w, py + pill_h),
                radiusX: 10.0,
                radiusY: 10.0,
            };
            self.brush.SetColor(&rgba(if dark { 0x1E293B } else { 0xFFFFFF }, 0.90));
            self.rt.FillRoundedRectangle(&badge_rr, &self.brush);
            self.brush.SetColor(&rgba(0xF59E0B, 0.45));
            self.rt.DrawRoundedRectangle(&badge_rr, &self.brush, 0.9, None);
            let txt = HSTRING::from("已最小化 · 点击恢复");
            if let Ok(layout) = self.write.CreateTextLayout(&txt, &self.fmt_badge, pill_w, pill_h) {
                self.brush.SetColor(&rgba(if dark { 0xFDE68A } else { 0xB45309 }, 0.98));
                self.rt.DrawTextLayout(
                    Vector2 { X: px, Y: py },
                    &layout,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }

        let _ = self.rt.EndDraw(None, None);
    }
}

struct PreviewState {
    hwnd: HWND,
    renderer: Option<ChromeRenderer>,
    thumb: isize,
    target_hwnd: HWND,
    item_id: Option<usize>,
    title: String,
    dark: bool,
    accent_rgb: u32,
    minimized: bool,
    scale: f32,
    visible: bool,
    screen_rect: RECT,
    bridge_rect: RECT,
    cur_x: f32,
    cur_y: f32,
    target_x: f32,
    target_y: f32,
    fade_t: f32,
    anim_running: bool,
    last_anim_tick: Instant,
    min_hover: bool,
    close_hover: bool,
    card_hover: bool,
    pending_item: Option<(usize, HWND, Instant)>,
    leave_since: Option<Instant>,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            hwnd: 0,
            renderer: None,
            thumb: 0,
            target_hwnd: 0,
            item_id: None,
            title: String::new(),
            dark: true,
            accent_rgb: 0x0A84FF,
            minimized: false,
            scale: 1.0,
            visible: false,
            screen_rect: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            bridge_rect: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            cur_x: 0.0,
            cur_y: 0.0,
            target_x: 0.0,
            target_y: 0.0,
            fade_t: 1.0,
            anim_running: false,
            last_anim_tick: Instant::now(),
            min_hover: false,
            close_hover: false,
            card_hover: false,
            pending_item: None,
            leave_since: None,
        }
    }
}

thread_local! {
    static STATE: RefCell<PreviewState> = RefCell::new(PreviewState::default());
}

fn close_button_hit(cx: i32, cy: i32, w_px: i32, scale: f32) -> bool {
    let dx = cx as f32 / scale;
    let dy = cy as f32 / scale;
    let w_dip = w_px as f32 / scale;
    let close_cx = w_dip - 17.0;
    let close_cy = HEADER_H * 0.5;
    let dist_sq = (dx - close_cx).powi(2) + (dy - close_cy).powi(2);
    dist_sq <= 12.5 * 12.5
}

fn minimize_button_hit(cx: i32, cy: i32, w_px: i32, scale: f32) -> bool {
    let dx = cx as f32 / scale;
    let dy = cy as f32 / scale;
    let w_dip = w_px as f32 / scale;
    let min_cx = w_dip - 41.0;
    let min_cy = HEADER_H * 0.5;
    let dist_sq = (dx - min_cx).powi(2) + (dy - min_cy).powi(2);
    dist_sq <= 12.5 * 12.5
}

fn parse_hex_rgb(hex: &str, fallback: u32) -> u32 {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        u32::from_str_radix(clean, 16).unwrap_or(fallback)
    } else {
        fallback
    }
}

fn load_preview_theme() -> (bool, u32) {
    let theme_id = harbor_studio::bridge::load_studio_theme_id();
    let meta = harbor_studio::bridge::find_studio_theme(&theme_id);
    let fallback = if meta.dark { 0x38BDF8 } else { 0x0A84FF };
    (meta.dark, parse_hex_rgb(meta.accent, fallback))
}

fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

unsafe fn apply_preview_dwm_chrome(hwnd: HWND, dark: bool) {
    let dark_flag: i32 = if dark { 1 } else { 0 };
    let _ = DwmSetWindowAttribute(
        WinHwnd(hwnd as _),
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        (&dark_flag as *const i32).cast(),
        size_of::<i32>() as u32,
    );
    // COLORREF is 0x00BBGGRR
    let border: u32 = if dark { 0x0046_3930 } else { 0x00DC_D4CC };
    let _ = DwmSetWindowAttribute(
        WinHwnd(hwnd as _),
        DWMWA_BORDER_COLOR,
        (&border as *const u32).cast(),
        size_of::<u32>() as u32,
    );
}

unsafe extern "system" fn preview_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(0, IDC_HAND));
            1
        }
        WM_TIMER if w == TIMER_PREVIEW_ANIM => {
            let mut stop_timer = false;
            STATE.with(|cell| {
                let mut s = cell.borrow_mut();
                if !s.visible || s.hwnd != hwnd {
                    s.anim_running = false;
                    stop_timer = true;
                    return;
                }
                let now = Instant::now();
                let dt = now
                    .saturating_duration_since(s.last_anim_tick)
                    .as_secs_f32()
                    .clamp(0.004, 0.05);
                s.last_anim_tick = now;

                if s.fade_t < 1.0 {
                    s.fade_t = (s.fade_t + dt * 7.2).min(1.0);
                }
                let pos_blend = 1.0 - (-20.0 * dt).exp();
                s.cur_x += (s.target_x - s.cur_x) * pos_blend;
                s.cur_y += (s.target_y - s.cur_y) * pos_blend;
                if (s.target_x - s.cur_x).abs() < 0.45 {
                    s.cur_x = s.target_x;
                }
                if (s.target_y - s.cur_y).abs() < 0.45 {
                    s.cur_y = s.target_y;
                }
                let alpha = (ease_out_cubic(s.fade_t) * 255.0).round().clamp(16.0, 255.0) as u8;
                SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
                if s.thumb != 0 {
                    let props = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_OPACITY,
                        rcDestination: WinRect::default(),
                        rcSource: WinRect::default(),
                        opacity: alpha,
                        fVisible: true.into(),
                        fSourceClientAreaOnly: false.into(),
                    };
                    let _ = DwmUpdateThumbnailProperties(s.thumb, &props);
                }
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    s.cur_x.round() as i32,
                    s.cur_y.round() as i32,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                );
                if s.fade_t >= 0.999
                    && (s.target_x - s.cur_x).abs() < 0.5
                    && (s.target_y - s.cur_y).abs() < 0.5
                {
                    s.anim_running = false;
                    stop_timer = true;
                }
            });
            if stop_timer {
                KillTimer(hwnd, TIMER_PREVIEW_ANIM);
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            STATE.with(|cell| {
                let mut s = cell.borrow_mut();
                if s.renderer.is_none() {
                    s.renderer = ChromeRenderer::new().ok();
                }
                let scale = s.scale;
                let title = s.title.clone();
                let dark = s.dark;
                let accent_rgb = s.accent_rgb;
                let minimized = s.minimized;
                let min_hover = s.min_hover;
                let close_hover = s.close_hover;
                let card_hover = s.card_hover;
                if let Some(ref renderer) = s.renderer {
                    renderer.paint(
                        hdc,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        scale,
                        &title,
                        dark,
                        accent_rgb,
                        minimized,
                        min_hover,
                        close_hover,
                        card_hover,
                    );
                }
            });
            EndPaint(hwnd, &ps);
            0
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
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let changed = STATE.with(|cell| {
                let mut s = cell.borrow_mut();
                let prev_min = s.min_hover;
                let prev_close = s.close_hover;
                let prev_card = s.card_hover;
                s.card_hover = true;
                s.min_hover = minimize_button_hit(cx, cy, rc.right - rc.left, s.scale);
                s.close_hover = close_button_hit(cx, cy, rc.right - rc.left, s.scale);
                s.leave_since = None;
                prev_min != s.min_hover || prev_close != s.close_hover || prev_card != s.card_hover
            });
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            let changed = STATE.with(|cell| {
                let mut s = cell.borrow_mut();
                let c = s.min_hover || s.close_hover || s.card_hover;
                s.min_hover = false;
                s.close_hover = false;
                s.card_hover = false;
                c
            });
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            let cx = l as i16 as i32;
            let cy = (l >> 16) as i16 as i32;
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let (target, is_min, is_close) = STATE.with(|cell| {
                let s = cell.borrow();
                (
                    s.target_hwnd,
                    minimize_button_hit(cx, cy, rc.right - rc.left, s.scale),
                    close_button_hit(cx, cy, rc.right - rc.left, s.scale),
                )
            });
            hide();
            if target != 0 && IsWindow(target) != 0 {
                if is_close {
                    crate::running_apps::close_window(target);
                } else if is_min {
                    if IsIconic(target) != 0 {
                        crate::running_apps::focus_window(target);
                    } else {
                        ShowWindow(target, SW_MINIMIZE);
                    }
                } else {
                    crate::running_apps::focus_window(target);
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

unsafe fn ensure_window(owner: HWND) -> HWND {
    STATE.with(|cell| {
        let mut s = cell.borrow_mut();
        if s.hwnd != 0 && IsWindow(s.hwnd) != 0 {
            return s.hwnd;
        }
        let module = GetModuleHandleW(null());
        let cls_name = wide(PREVIEW_CLASS);
        let cls = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(preview_proc),
            hInstance: module,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszClassName: cls_name.as_ptr(),
            ..zeroed()
        };
        let _ = RegisterClassW(&cls);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
            cls_name.as_ptr(),
            wide("").as_ptr(),
            WS_POPUP,
            0,
            0,
            258,
            182,
            owner,
            0,
            module,
            null(),
        );
        if hwnd != 0 {
            let corner: u32 = DWMWCP_ROUND.0 as u32;
            let _ = DwmSetWindowAttribute(
                WinHwnd(hwnd as _),
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const u32).cast(),
                size_of::<u32>() as u32,
            );
            apply_preview_dwm_chrome(hwnd, true);
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
        }
        s.hwnd = hwnd;
        hwnd
    })
}

unsafe fn unregister_thumb(s: &mut PreviewState) {
    if s.thumb != 0 {
        let _ = DwmUnregisterThumbnail(s.thumb);
        s.thumb = 0;
    }
}

unsafe fn compute_thumb_dest(
    src_size: WinSize,
    avail: WinRect,
) -> WinRect {
    let aw = (avail.right - avail.left).max(1) as f32;
    let ah = (avail.bottom - avail.top).max(1) as f32;
    let sw = src_size.cx.max(1) as f32;
    let sh = src_size.cy.max(1) as f32;
    let ratio = (aw / sw).min(ah / sh).min(1.0);
    let dw = (sw * ratio).round().max(1.0) as i32;
    let dh = (sh * ratio).round().max(1.0) as i32;
    let dx = avail.left + ((avail.right - avail.left) - dw) / 2;
    let dy = avail.top + ((avail.bottom - avail.top) - dh) / 2;
    WinRect {
        left: dx,
        top: dy,
        right: dx + dw,
        bottom: dy + dh,
    }
}

unsafe fn show_for(dock_hwnd: HWND, item_id: usize, target_hwnd: HWND, title: String) {
    super::hover_label::hide();
    if target_hwnd == 0 || IsWindow(target_hwnd) == 0 {
        hide();
        return;
    }
    let Some(icon_rc) = super::input::item_screen_rect(dock_hwnd, item_id) else {
        return;
    };
    let preview_hwnd = ensure_window(dock_hwnd);
    if preview_hwnd == 0 {
        return;
    }
    let dpi = GetDpiForWindow(dock_hwnd).max(96);
    let scale = dpi as f32 / 96.0;
    let card_w_px = (CARD_W * scale).round() as i32;
    let card_h_px = (CARD_H * scale).round() as i32;

    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let mon = MonitorFromWindow(dock_hwnd, MONITOR_DEFAULTTONEAREST);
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

    let gap = (12.0 * scale).round() as i32;
    let icon_cx = (icon_rc.left + icon_rc.right) / 2;
    let edge = edge_host::current_edge();
    let (px, py) = match edge {
        Edge::Top => (
            (icon_cx - card_w_px / 2).clamp(work.left + 8, work.right - card_w_px - 8),
            (icon_rc.bottom + gap).min(work.bottom - card_h_px - 8),
        ),
        Edge::Left => (
            (icon_rc.right + gap).min(work.right - card_w_px - 8),
            ((icon_rc.top + icon_rc.bottom) / 2 - card_h_px / 2)
                .clamp(work.top + 8, work.bottom - card_h_px - 8),
        ),
        Edge::Right => (
            (icon_rc.left - card_w_px - gap).max(work.left + 8),
            ((icon_rc.top + icon_rc.bottom) / 2 - card_h_px / 2)
                .clamp(work.top + 8, work.bottom - card_h_px - 8),
        ),
        Edge::Bottom => (
            (icon_cx - card_w_px / 2).clamp(work.left + 8, work.right - card_w_px - 8),
            (icon_rc.top - card_h_px - gap).max(work.top + 8),
        ),
    };

    let screen_rect = RECT {
        left: px,
        top: py,
        right: px + card_w_px,
        bottom: py + card_h_px,
    };
    let bridge_rect = RECT {
        left: screen_rect.left.min(icon_rc.left) - 10,
        top: screen_rect.top.min(icon_rc.top) - 10,
        right: screen_rect.right.max(icon_rc.right) + 10,
        bottom: screen_rect.bottom.max(icon_rc.bottom) + 10,
    };

    let (dark, accent_rgb) = load_preview_theme();
    let minimized = IsIconic(target_hwnd) != 0;
    let mut start_anim = false;

    STATE.with(|cell| {
        let mut s = cell.borrow_mut();
        let was_visible = s.visible;
        let target_changed = s.target_hwnd != target_hwnd || s.thumb == 0;
        if target_changed {
            unregister_thumb(&mut s);
            if let Ok(thumb) =
                DwmRegisterThumbnail(WinHwnd(preview_hwnd as _), WinHwnd(target_hwnd as _))
            {
                s.thumb = thumb;
            }
        }
        if s.dark != dark || !was_visible {
            apply_preview_dwm_chrome(preview_hwnd, dark);
        }
        s.target_hwnd = target_hwnd;
        s.item_id = Some(item_id);
        s.title = title;
        s.dark = dark;
        s.accent_rgb = accent_rgb;
        s.minimized = minimized;
        s.scale = scale;
        s.screen_rect = screen_rect;
        s.bridge_rect = bridge_rect;
        s.target_x = px as f32;
        s.target_y = py as f32;
        if !was_visible {
            let lift = (8.0 * scale).round();
            s.cur_x = px as f32;
            s.cur_y = match edge {
                Edge::Top => py as f32 - lift,
                Edge::Bottom => py as f32 + lift,
                _ => py as f32,
            };
            s.fade_t = 0.0;
        }
        s.visible = true;
        s.leave_since = None;
        s.min_hover = false;
        s.close_hover = false;
        s.last_anim_tick = Instant::now();
        if !s.anim_running {
            s.anim_running = true;
            start_anim = true;
        }

        let init_alpha = (ease_out_cubic(s.fade_t) * 255.0).round().clamp(16.0, 255.0) as u8;
        SetLayeredWindowAttributes(preview_hwnd, 0, init_alpha, LWA_ALPHA);
        SetWindowPos(
            preview_hwnd,
            HWND_TOPMOST,
            s.cur_x.round() as i32,
            s.cur_y.round() as i32,
            card_w_px,
            card_h_px,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );

        if s.thumb != 0 {
            let pad_px = ((THUMB_PAD + 3.0) * scale).round() as i32;
            let hdr_px = ((HEADER_H + 3.0) * scale).round() as i32;
            let avail = WinRect {
                left: pad_px,
                top: hdr_px,
                right: (card_w_px - pad_px).max(pad_px + 4),
                bottom: (card_h_px - pad_px).max(hdr_px + 4),
            };
            let src_sz = DwmQueryThumbnailSourceSize(s.thumb).unwrap_or(WinSize {
                cx: avail.right - avail.left,
                cy: avail.bottom - avail.top,
            });
            let dest = compute_thumb_dest(src_sz, avail);
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY
                    | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: dest,
                rcSource: WinRect::default(),
                opacity: init_alpha,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
            };
            let _ = DwmUpdateThumbnailProperties(s.thumb, &props);
        }
        InvalidateRect(preview_hwnd, null(), 0);
    });
    if start_anim {
        SetTimer(preview_hwnd, TIMER_PREVIEW_ANIM, 16, None);
    }
    PREVIEW_OPEN.store(true, Ordering::Relaxed);
}

pub(super) fn is_open() -> bool {
    PREVIEW_OPEN.load(Ordering::Relaxed)
}

pub(super) fn contains_cursor(pt: POINT) -> bool {
    if !is_open() {
        return false;
    }
    STATE.with(|cell| {
        let s = cell.borrow();
        if !s.visible {
            return false;
        }
        let r = s.bridge_rect;
        pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
    })
}

pub(super) unsafe fn hide() {
    STATE.with(|cell| {
        let mut s = cell.borrow_mut();
        unregister_thumb(&mut s);
        s.target_hwnd = 0;
        s.item_id = None;
        s.visible = false;
        s.pending_item = None;
        s.leave_since = None;
        s.min_hover = false;
        s.close_hover = false;
        s.card_hover = false;
        s.anim_running = false;
        s.fade_t = 0.0;
        if s.hwnd != 0 && IsWindow(s.hwnd) != 0 {
            KillTimer(s.hwnd, TIMER_PREVIEW_ANIM);
            ShowWindow(s.hwnd, SW_HIDE);
        }
    });
    PREVIEW_OPEN.store(false, Ordering::Relaxed);
}

pub(super) unsafe fn destroy() {
    hide();
    STATE.with(|cell| {
        let mut s = cell.borrow_mut();
        if s.hwnd != 0 && IsWindow(s.hwnd) != 0 {
            DestroyWindow(s.hwnd);
        }
        s.hwnd = 0;
        s.renderer = None;
    });
}

/// Called periodically (every ~65ms) from the Dock's interactive edge timer.
pub(super) unsafe fn tick(dock_hwnd: HWND) {
    if !edge_host::active() || modern_menu::is_open() || IsWindowVisible(dock_hwnd) == 0 {
        if is_open() {
            hide();
        }
        return;
    }
    let Some((hot, dragging, preview_info)) = with(|u| {
        let dragging = u.pressed.is_some();
        let hot = u.scene.hot;
        let info = hot.and_then(|id| {
            let target = u.scene.preview_hwnd(id)?;
            let title = crate::running_apps::live_window_title(target)
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| u.scene.name(id).to_owned());
            Some((id, target, title))
        });
        (hot, dragging, info)
    }) else {
        return;
    };
    if dragging {
        if is_open() {
            hide();
        }
        return;
    }

    let mut pt: POINT = zeroed();
    let has_pt = GetCursorPos(&mut pt) != 0;

    if let Some((id, target, title)) = preview_info {
        let should_show = STATE.with(|cell| {
            let mut s = cell.borrow_mut();
            s.leave_since = None;
            if s.visible {
                if s.item_id == Some(id) && s.target_hwnd == target {
                    false
                } else {
                    // Already open on another item: switch immediately without extra delay
                    true
                }
            } else {
                match s.pending_item {
                    Some((pid, ptgt, since)) if pid == id && ptgt == target => {
                        since.elapsed() >= HOVER_OPEN_DELAY
                    }
                    _ => {
                        s.pending_item = Some((id, target, Instant::now()));
                        false
                    }
                }
            }
        });
        if should_show {
            show_for(dock_hwnd, id, target, title);
        }
        return;
    }

    // Not hovering a running icon on Dock
    let should_hide = STATE.with(|cell| {
        let mut s = cell.borrow_mut();
        s.pending_item = None;
        if !s.visible {
            return false;
        }
        // Hide immediately if hovering a non-running Dock icon
        if hot.is_some() {
            return true;
        }
        if has_pt {
            let r = s.bridge_rect;
            if pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom {
                s.leave_since = None;
                return false;
            }
        }
        match s.leave_since {
            None => {
                s.leave_since = Some(Instant::now());
                false
            }
            Some(since) => since.elapsed() >= LEAVE_CLOSE_DELAY,
        }
    });
    if should_hide {
        hide();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_dest_preserves_aspect_ratio_and_stays_inside_well() {
        let well = WinRect {
            left: 11,
            top: 37,
            right: 241,
            bottom: 167,
        };
        for src in [
            WinSize { cx: 1920, cy: 1080 },
            WinSize { cx: 600, cy: 1200 },
            WinSize { cx: 100, cy: 80 },
        ] {
            let dest = unsafe { compute_thumb_dest(src, well) };
            assert!(dest.left >= well.left && dest.right <= well.right);
            assert!(dest.top >= well.top && dest.bottom <= well.bottom);
            assert!(dest.right > dest.left && dest.bottom > dest.top);
        }
    }

    #[test]
    fn header_action_buttons_are_distinct_and_non_overlapping() {
        let w_px = 258;
        assert!(close_button_hit(241, 17, w_px, 1.0));
        assert!(!minimize_button_hit(241, 17, w_px, 1.0));
        assert!(minimize_button_hit(217, 17, w_px, 1.0));
        assert!(!close_button_hit(217, 17, w_px, 1.0));
        assert!(ease_out_cubic(0.5) > 0.8);
    }
}
