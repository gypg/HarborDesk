//! Direct2D + DirectWrite frosted-obsidian hover tooltip pill for Dock icons.
//! Appears cleanly outside the hovered Dock icon (matching Lume's DrawLabel aesthetic)
//! with per-pixel alpha anti-aliasing and ambient shadow, and automatically yields
//! whenever the live DWM window preview card, context menu, or drag gesture is active.

use super::{edge_host, modern_menu, wide, with};
use harbor_dock_core::reflection::Edge;
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::null,
    time::Instant,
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
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const LABEL_CLASS: &str = "HarborDesk.DockHoverLabel.v1";
const SHADOW_PAD: f32 = 10.0;
const PILL_H: f32 = 28.0;
const PILL_PAD_X: f32 = 13.0;
const MIN_PILL_W: f32 = 44.0;
const MAX_PILL_W: f32 = 228.0;
const EDGE_GAP: f32 = 10.0;
const TIMER_FADE_ID: usize = 701;
const FADE_DURATION_SECS: f32 = 0.115;
const FADE_SLIDE_DIP: f32 = 4.5;

struct LabelRenderer {
    _d2d: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    fmt: IDWriteTextFormat,
}

impl LabelRenderer {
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
        let fmt = write.CreateTextFormat(
            w!("Microsoft YaHei UI"),
            None,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            12.5,
            w!("zh-CN"),
        )?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        if let Ok(trim) = write.CreateEllipsisTrimmingSign(&fmt) {
            let opt = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt.SetTrimming(&opt, &trim);
        }
        Ok(Self {
            _d2d: d2d,
            rt,
            brush,
            write,
            fmt,
        })
    }

    unsafe fn measure_pill_width(&self, text: &str) -> f32 {
        let wide_text = HSTRING::from(text);
        let max_text_w = MAX_PILL_W - PILL_PAD_X * 2.0;
        if let Ok(layout) = self
            .write
            .CreateTextLayout(&wide_text, &self.fmt, max_text_w, PILL_H)
        {
            let mut metrics: DWRITE_TEXT_METRICS = zeroed();
            if layout.GetMetrics(&mut metrics).is_ok() {
                return (metrics.widthIncludingTrailingWhitespace.ceil() + PILL_PAD_X * 2.0)
                    .clamp(MIN_PILL_W, MAX_PILL_W);
            }
        }
        (text.chars().count() as f32 * 11.0 + PILL_PAD_X * 2.0).clamp(MIN_PILL_W, MAX_PILL_W)
    }

    unsafe fn present(
        &self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        pill_w_dip: f32,
        scale: f32,
        dark: bool,
        accent_rgb: u32,
        text: &str,
        running: bool,
        alpha: u8,
    ) {
        let total_w_dip = pill_w_dip + SHADOW_PAD * 2.0;
        let total_h_dip = PILL_H + SHADOW_PAD * 2.0;
        let total_w = (total_w_dip * scale).ceil().max(4.0) as i32;
        let total_h = (total_h_dip * scale).ceil().max(4.0) as i32;

        let mem_dc = CreateCompatibleDC(0);
        if mem_dc == 0 {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: total_w,
                biHeight: -total_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            },
            bmiColors: [zeroed()],
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bmp == 0 {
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
            self.rt.Clear(Some(&rgba(0x000000, 0.0)));
            self.draw_pill(pill_w_dip, dark, accent_rgb, text, running);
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
                    SourceConstantAlpha: alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(hwnd, 0, &dst, &sz, mem_dc, &src, 0, &blend, ULW_ALPHA);
            }
        }
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
    }

    unsafe fn draw_pill(&self, pill_w: f32, dark: bool, accent_rgb: u32, text: &str, running: bool) {
        let x = SHADOW_PAD;
        let y = SHADOW_PAD;
        let radius = PILL_H * 0.5;

        let shadow_mul = if dark { 1.0f32 } else { 0.55f32 };
        for (spread, dy, alpha) in [(6.5, 4.0, 0.055), (3.5, 2.2, 0.11), (1.4, 1.0, 0.17)] {
            self.brush.SetColor(&rgba(0x000000, alpha * shadow_mul));
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(
                        x - spread,
                        y + dy - spread * 0.35,
                        x + pill_w + spread,
                        y + PILL_H + dy + spread * 0.55,
                    ),
                    radiusX: radius + spread * 0.45,
                    radiusY: radius + spread * 0.45,
                },
                &self.brush,
            );
        }

        let rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(x, y, x + pill_w, y + PILL_H),
            radiusX: radius,
            radiusY: radius,
        };
        let (body_hex, body_a) = if dark { (0x0E121Bu32, 0.92f32) } else { (0xF8FAFDu32, 0.96f32) };
        self.brush.SetColor(&rgba(body_hex, body_a));
        self.rt.FillRoundedRectangle(&rr, &self.brush);

        if let Ok(stops) = self.rt.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: if dark { rgba(0xE8F1FF, 0.10) } else { rgba(0xFFFFFF, 0.85) },
                },
                D2D1_GRADIENT_STOP {
                    position: 0.52,
                    color: if dark { rgba(0xCBD5E1, 0.02) } else { rgba(0xE2E8F0, 0.16) },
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
                startPoint: Vector2 { X: x, Y: y },
                endPoint: Vector2 {
                    X: x,
                    Y: y + PILL_H,
                },
            };
            if let Ok(grad) = self.rt.CreateLinearGradientBrush(&lg, None, &stops) {
                self.rt.FillRoundedRectangle(&rr, &grad);
            }
        }

        let border_rgb = if running {
            accent_rgb
        } else if dark {
            0xFFFFFF
        } else {
            0x0F172A
        };
        let border_alpha = if running {
            if dark { 0.34 } else { 0.30 }
        } else if dark {
            0.15
        } else {
            0.14
        };
        self.brush.SetColor(&rgba(border_rgb, border_alpha));
        self.rt.DrawRoundedRectangle(&rr, &self.brush, 0.9, None);

        let text_left = if running { x + 16.0 } else { x + PILL_PAD_X * 0.7 };
        let text_w = (pill_w - (text_left - x) - PILL_PAD_X * 0.7).max(16.0);
        if running {
            self.brush.SetColor(&rgba(accent_rgb, 0.96));
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        X: x + 10.5,
                        Y: y + PILL_H * 0.5,
                    },
                    radiusX: 2.5,
                    radiusY: 2.5,
                },
                &self.brush,
            );
        }

        let wide_text = HSTRING::from(text);
        if let Ok(layout) = self
            .write
            .CreateTextLayout(&wide_text, &self.fmt, text_w, PILL_H)
        {
            self.brush.SetColor(&rgba(if dark { 0xF8FAFC } else { 0x0F172A }, 0.96));
            self.rt.DrawTextLayout(
                Vector2 {
                    X: text_left,
                    Y: y - 0.5,
                },
                &layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

#[derive(Clone)]
struct FadeFrame {
    sx: i32,
    sy: i32,
    total_w: i32,
    total_h: i32,
    pill_w: f32,
    scale: f32,
    dark: bool,
    accent_rgb: u32,
    name: String,
    running: bool,
    edge: Edge,
}

#[derive(Default)]
struct LabelState {
    hwnd: HWND,
    renderer: Option<LabelRenderer>,
    visible: bool,
    last_key: Option<(Option<usize>, String, bool, i32, i32, u32, bool, u32)>,
    fade_started: Option<Instant>,
    fade_frame: Option<FadeFrame>,
}

fn fade_progress_and_offset(t: f32, edge: Edge, scale: f32) -> (u8, i32, i32) {
    let clamped = t.clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - clamped).powi(3);
    let alpha = (38.0 + 217.0 * eased).round().clamp(0.0, 255.0) as u8;
    let slide = ((1.0 - eased) * FADE_SLIDE_DIP * scale).round() as i32;
    let (dx, dy) = match edge {
        Edge::Bottom => (0, slide),
        Edge::Top => (0, -slide),
        Edge::Left => (-slide, 0),
        Edge::Right => (slide, 0),
    };
    (alpha, dx, dy)
}

thread_local! {
    static STATE: RefCell<LabelState> = RefCell::new(LabelState::default());
}

unsafe extern "system" fn label_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_ERASEBKGND => 1,
        WM_TIMER if w == TIMER_FADE_ID => {
            STATE.with(|cell| {
                let mut s = cell.borrow_mut();
                if !s.visible {
                    KillTimer(hwnd, TIMER_FADE_ID);
                    s.fade_started = None;
                    return;
                }
                let Some(started) = s.fade_started else {
                    KillTimer(hwnd, TIMER_FADE_ID);
                    return;
                };
                let Some(frame) = s.fade_frame.clone() else {
                    KillTimer(hwnd, TIMER_FADE_ID);
                    s.fade_started = None;
                    return;
                };
                let t = (started.elapsed().as_secs_f32() / FADE_DURATION_SECS).clamp(0.0, 1.0);
                let (alpha, dx, dy) = fade_progress_and_offset(t, frame.edge, frame.scale);
                if let Some(ref renderer) = s.renderer {
                    renderer.present(
                        hwnd,
                        frame.sx + dx,
                        frame.sy + dy,
                        frame.pill_w,
                        frame.scale,
                        frame.dark,
                        frame.accent_rgb,
                        &frame.name,
                        frame.running,
                        alpha,
                    );
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        frame.sx + dx,
                        frame.sy + dy,
                        frame.total_w,
                        frame.total_h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                if t >= 1.0 {
                    KillTimer(hwnd, TIMER_FADE_ID);
                    s.fade_started = None;
                }
            });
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
        let cls_name = wide(LABEL_CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(label_proc),
            hInstance: module,
            lpszClassName: cls_name.as_ptr(),
            ..zeroed()
        };
        let _ = RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            cls_name.as_ptr(),
            wide("").as_ptr(),
            WS_POPUP,
            0,
            0,
            64,
            40,
            owner,
            0,
            module,
            null(),
        );
        s.hwnd = hwnd;
        hwnd
    })
}

fn compute_anchor(
    edge: Edge,
    icon_rc: RECT,
    work: RECT,
    total_w: i32,
    total_h: i32,
    pad_px: i32,
    gap_px: i32,
) -> (i32, i32) {
    let icon_cx = (icon_rc.left + icon_rc.right) / 2;
    let icon_cy = (icon_rc.top + icon_rc.bottom) / 2;
    let min_x = work.left - pad_px + 6;
    let max_x = (work.right - total_w + pad_px - 6).max(min_x);
    let min_y = work.top - pad_px + 6;
    let max_y = (work.bottom - total_h + pad_px - 6).max(min_y);
    match edge {
        Edge::Top => (
            (icon_cx - total_w / 2).clamp(min_x, max_x),
            (icon_rc.bottom + gap_px - pad_px).clamp(min_y, max_y),
        ),
        Edge::Left => (
            (icon_rc.right + gap_px - pad_px).clamp(min_x, max_x),
            (icon_cy - total_h / 2).clamp(min_y, max_y),
        ),
        Edge::Right => (
            (icon_rc.left - total_w + pad_px - gap_px).clamp(min_x, max_x),
            (icon_cy - total_h / 2).clamp(min_y, max_y),
        ),
        Edge::Bottom => (
            (icon_cx - total_w / 2).clamp(min_x, max_x),
            (icon_rc.top - total_h + pad_px - gap_px).clamp(min_y, max_y),
        ),
    }
}

pub(super) unsafe fn sync(dock_hwnd: HWND) {
    let drop_hint = with(|ui| ui.drop_hint.clone()).flatten();
    if (!edge_host::active() && drop_hint.is_none())
        || modern_menu::is_open()
        || super::window_preview::is_open()
        || IsWindowVisible(dock_hwnd) == 0
    {
        hide();
        return;
    }
    let tray_hint = with(|ui| super::smooth::pins::hint(ui)).flatten();
    let Some(info) = with(|u| {
        if let Some(hint) = &drop_hint {
            return Some((hint.item, hint.title.clone(), true));
        }
        if let Some(hint) = super::sizing::hint(u) {
            return Some((None, hint, false));
        }
        if u.pressed.is_some() {
            return None;
        }
        if let Some((_, text)) = &tray_hint {
            return Some((None, text.clone(), false));
        }
        let id = u.scene.hot?;
        if u.scene.is_separator(id) {
            return None;
        }
        let name = u.scene.name(id).trim();
        if name.is_empty() {
            return None;
        }
        let count = u.scene.window_count(id);
        let text = if count > 1 {
            let unit = super::tr(u.prefs.language, "个窗口", "個視窗", "windows");
            format!("{name} · {count} {unit}")
        } else if u.scene.is_recent(id) {
            let recent = super::tr(u.prefs.language, "最近使用", "最近使用", "Recent");
            format!("{recent} · {name}")
        } else {
            name.to_owned()
        };
        Some((Some(id), text, count != 0))
    })
    .flatten() else {
        hide();
        return;
    };

    let (id, name, running) = info;
    let anchor = if let Some(id) = id {
        super::input::item_screen_rect(dock_hwnd, id)
    } else if let Some(hint) = &drop_hint {
        Some(hint.anchor)
    } else if let Some((area, _)) = tray_hint {
        super::input::screen_rect(dock_hwnd, area)
    } else {
        let viewport = super::view(dock_hwnd);
        let mut origin: POINT = zeroed();
        ClientToScreen(dock_hwnd, &mut origin);
        with(|ui| ui.scene.grips().next()).flatten().map(|(_, grip)| {
            let mut bounds = viewport.rect(grip.x, grip.y, grip.x + grip.width, grip.y + grip.height);
            OffsetRect(&mut bounds, origin.x, origin.y);
            bounds
        })
    };
    let Some(icon_rc) = anchor else {
        hide();
        return;
    };
    let hwnd = ensure_window(dock_hwnd);
    if hwnd == 0 {
        return;
    }

    let dpi = GetDpiForWindow(dock_hwnd).max(96);
    let scale = dpi as f32 / 96.0;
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

    let edge = edge_host::current_edge();
    STATE.with(|cell| {
        let mut s = cell.borrow_mut();
        if s.renderer.is_none() {
            s.renderer = LabelRenderer::new().ok();
        }
        let Some(ref renderer) = s.renderer else {
            return;
        };
        let extra = if running { 10.0 } else { 0.0 };
        let pill_w = (renderer.measure_pill_width(&name) + extra).clamp(MIN_PILL_W, MAX_PILL_W);
        let total_w = ((pill_w + SHADOW_PAD * 2.0) * scale).ceil().max(4.0) as i32;
        let total_h = ((PILL_H + SHADOW_PAD * 2.0) * scale).ceil().max(4.0) as i32;
        let pad_px = (SHADOW_PAD * scale).round() as i32;
        let gap_px = (EDGE_GAP * scale).round() as i32;
        let (sx, sy) = compute_anchor(edge, icon_rc, work, total_w, total_h, pad_px, gap_px);
        let theme_id = harbor_studio::bridge::load_studio_theme_id();
        let theme_meta = harbor_studio::bridge::find_studio_theme(&theme_id);
        let clean_hex = theme_meta.accent.trim().trim_start_matches('#');
        let accent_rgb = if let Some(hint) = &drop_hint {
            hint.color
        } else if clean_hex.len() == 6 {
            u32::from_str_radix(clean_hex, 16).unwrap_or(0x0A84FF)
        } else {
            0x0A84FF
        };
        let dark = theme_meta.dark;

        let key = (id, name.clone(), running, sx, sy, dpi, dark, accent_rgb);
        if s.visible && s.last_key.as_ref() == Some(&key) {
            return;
        }
        let frame = FadeFrame {
            sx,
            sy,
            total_w,
            total_h,
            pill_w,
            scale,
            dark,
            accent_rgb,
            name: name.clone(),
            running,
            edge,
        };
        let was_visible = s.visible || drop_hint.is_some();
        let (init_alpha, dx, dy) = if !was_visible {
            fade_progress_and_offset(0.0, edge, scale)
        } else {
            (255, 0, 0)
        };
        renderer.present(
            hwnd,
            sx + dx,
            sy + dy,
            pill_w,
            scale,
            dark,
            accent_rgb,
            &name,
            running,
            init_alpha,
        );
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            sx + dx,
            sy + dy,
            total_w,
            total_h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if !was_visible {
            s.fade_started = Some(Instant::now());
            s.fade_frame = Some(frame);
            SetTimer(hwnd, TIMER_FADE_ID, 16, None);
        } else {
            KillTimer(hwnd, TIMER_FADE_ID);
            s.fade_started = None;
            s.fade_frame = Some(frame);
        }
        s.visible = true;
        s.last_key = Some(key);
    });
}

pub(super) unsafe fn hide() {
    STATE.with(|cell| {
        let mut s = cell.borrow_mut();
        if !s.visible {
            return;
        }
        s.visible = false;
        s.last_key = None;
        s.fade_started = None;
        s.fade_frame = None;
        if s.hwnd != 0 && IsWindow(s.hwnd) != 0 {
            KillTimer(s.hwnd, TIMER_FADE_ID);
            ShowWindow(s.hwnd, SW_HIDE);
        }
    });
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
    fn anchor_clamps_inside_work_area_on_all_edges() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let left_icon = RECT {
            left: 4,
            top: 970,
            right: 60,
            bottom: 1026,
        };
        let (x, y) = compute_anchor(Edge::Bottom, left_icon, work, 140, 48, 10, 10);
        assert!(x >= work.left - 10 + 6);
        assert!(y + 48 - 10 <= left_icon.top);

        let top_icon = RECT {
            left: 900,
            top: 8,
            right: 956,
            bottom: 64,
        };
        let (_, ty) = compute_anchor(Edge::Top, top_icon, work, 140, 48, 10, 10);
        assert!(ty + 10 >= top_icon.bottom);
    }

    #[test]
    fn hover_label_fade_ramps_alpha_and_settles_to_zero_offset() {
        let (a0, dx0, dy0) = fade_progress_and_offset(0.0, Edge::Bottom, 1.0);
        let (a_mid, _, dy_mid) = fade_progress_and_offset(0.5, Edge::Bottom, 1.0);
        let (a1, dx1, dy1) = fade_progress_and_offset(1.0, Edge::Bottom, 1.0);
        assert!(a0 < a_mid && a_mid < a1);
        assert_eq!(a1, 255);
        assert!(dy0 > 0 && dy_mid >= 0 && dy_mid <= dy0);
        assert_eq!((dx0, dx1, dy1), (0, 0, 0));
    }
}
