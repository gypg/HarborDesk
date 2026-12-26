//! Native Direct2D + DirectWrite macOS-style continuous 256-level Volume Slider Flyout
//! for the top menu bar. Zero WebView2 overhead, supports smooth drag, mouse wheel
//! fine steps (1/128 or 1/256 with Shift), mute toggle, and WASAPI output switching.

use super::wide;
use harbor_studio::audio::{
    list_audio_output_devices, read_master_volume_scalar, set_default_audio_output,
    set_master_volume_scalar_async, toggle_master_mute, AudioOutputDevice,
};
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
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
            VK_ESCAPE, VK_SHIFT,
        },
        WindowsAndMessaging::*,
    },
};

const FLYOUT_CLASS: &str = "HarborDesk.MacVolumeFlyout.v1";
const WM_MOUSELEAVE: u32 = 0x02A3;
const SHADOW_PAD: f32 = 12.0;
const CARD_W: f32 = 288.0;
const CARD_RAD: f32 = 14.0;
const ROW_H: f32 = 30.0;

struct FlyoutCanvas {
    _d2d: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    _write: IDWriteFactory,
    fmt_title: IDWriteTextFormat,
    fmt_value: IDWriteTextFormat,
    fmt_item: IDWriteTextFormat,
    fmt_small: IDWriteTextFormat,
}

impl FlyoutCanvas {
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
        let mk = |size: f32, weight: DWRITE_FONT_WEIGHT, align: DWRITE_TEXT_ALIGNMENT| -> Result<IDWriteTextFormat> {
            let f = write.CreateTextFormat(
                w!("Microsoft YaHei UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f.SetTextAlignment(align)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            if let Ok(trim) = write.CreateEllipsisTrimmingSign(&f) {
                let opt = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = f.SetTrimming(&opt, &trim);
            }
            Ok(f)
        };
        let fmt_title = mk(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_value = mk(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING)?;
        let fmt_item = mk(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_small = mk(10.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        Ok(Self {
            _d2d: d2d,
            rt,
            brush,
            _write: write,
            fmt_title,
            fmt_value,
            fmt_item,
            fmt_small,
        })
    }

    unsafe fn fill_round(&self, r: D2D_RECT_F, rad: f32, rgb: u32, a: f32) {
        self.brush.SetColor(&rgba(rgb, a));
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: rad,
                radiusY: rad,
            },
            &self.brush,
        );
    }

    unsafe fn stroke_round(&self, r: D2D_RECT_F, rad: f32, rgb: u32, a: f32, width: f32) {
        self.brush.SetColor(&rgba(rgb, a));
        self.rt.DrawRoundedRectangle(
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

    unsafe fn text(&self, text: &str, r: D2D_RECT_F, fmt: &IDWriteTextFormat, rgb: u32, a: f32) {
        self.brush.SetColor(&rgba(rgb, a));
        let w = HSTRING::from(text);
        self.rt
            .DrawText(&w, fmt, &r, &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }

    unsafe fn draw_speaker(&self, cx: f32, cy: f32, scalar: f32, muted: bool, rgb: u32, a: f32) {
        self.brush.SetColor(&rgba(rgb, a));
        let sx = cx - 6.0;
        if let Ok(geo) = self._d2d.CreatePathGeometry() {
            if let Ok(sink) = geo.Open() {
                sink.BeginFigure(Vector2 { X: sx, Y: cy - 2.6 }, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(Vector2 { X: sx + 3.0, Y: cy - 2.6 });
                sink.AddLine(Vector2 { X: sx + 6.6, Y: cy - 5.6 });
                sink.AddLine(Vector2 { X: sx + 6.6, Y: cy + 5.6 });
                sink.AddLine(Vector2 { X: sx + 3.0, Y: cy + 2.6 });
                sink.AddLine(Vector2 { X: sx, Y: cy + 2.6 });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                self.rt.FillGeometry(&geo, &self.brush, None);
            }
        }
        if muted || scalar <= 0.002 {
            self.rt.DrawLine(
                Vector2 { X: cx + 2.0, Y: cy - 3.2 },
                Vector2 { X: cx + 7.4, Y: cy + 3.2 },
                &self.brush,
                1.6,
                None,
            );
            self.rt.DrawLine(
                Vector2 { X: cx + 7.4, Y: cy - 3.2 },
                Vector2 { X: cx + 2.0, Y: cy + 3.2 },
                &self.brush,
                1.6,
                None,
            );
        } else {
            let waves = if scalar >= 0.66 {
                3
            } else if scalar >= 0.30 {
                2
            } else {
                1
            };
            for idx in 0..waves {
                let rx = cx + 2.6 + idx as f32 * 2.5;
                let dy = 2.5 + idx as f32 * 1.5;
                self.rt.DrawLine(
                    Vector2 { X: rx, Y: cy - dy },
                    Vector2 { X: rx, Y: cy + dy },
                    &self.brush,
                    1.45,
                    None,
                );
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverTarget {
    Mute,
    Slider,
    Device(usize),
    Settings,
}

struct FlyoutState {
    canvas: Option<FlyoutCanvas>,
    scalar: f32,
    muted: bool,
    dark: bool,
    accent_rgb: u32,
    scale: f32,
    language: harbor_app_preferences::Language,
    origin_x: i32,
    origin_y: i32,
    card_h: f32,
    outputs: Vec<AudioOutputDevice>,
    dragging: bool,
    hover: Option<HoverTarget>,
    tracking_leave: bool,
    on_change: Option<Box<dyn Fn(u8, bool)>>,
}

thread_local! {
    static STATE: RefCell<Option<FlyoutState>> = const { RefCell::new(None) };
}

fn rgba(rgb: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a,
    }
}

fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

fn card_origin() -> (f32, f32) {
    (SHADOW_PAD, SHADOW_PAD)
}

fn slider_rect() -> D2D_RECT_F {
    let (ox, oy) = card_origin();
    rect(ox + 48.0, oy + 48.0, ox + CARD_W - 16.0, oy + 76.0)
}

fn mute_rect() -> D2D_RECT_F {
    let (ox, oy) = card_origin();
    rect(ox + 14.0, oy + 48.0, ox + 42.0, oy + 76.0)
}

fn device_rect(idx: usize) -> D2D_RECT_F {
    let (ox, oy) = card_origin();
    let y = oy + 114.0 + idx as f32 * ROW_H;
    rect(ox + 10.0, y, ox + CARD_W - 10.0, y + ROW_H - 2.0)
}

fn settings_rect(device_count: usize) -> D2D_RECT_F {
    let (ox, oy) = card_origin();
    let extra = if device_count > 0 {
        28.0 + device_count as f32 * ROW_H + 8.0
    } else {
        12.0
    };
    let y = oy + 86.0 + extra;
    rect(ox + 10.0, y, ox + CARD_W - 10.0, y + ROW_H)
}

fn compute_card_height(device_count: usize) -> f32 {
    let extra = if device_count > 0 {
        28.0 + device_count as f32 * ROW_H + 8.0
    } else {
        12.0
    };
    86.0 + extra + ROW_H + 10.0
}

fn hit_test(dx: f32, dy: f32, device_count: usize) -> Option<HoverTarget> {
    let mr = mute_rect();
    if dx >= mr.left && dx <= mr.right && dy >= mr.top && dy <= mr.bottom {
        return Some(HoverTarget::Mute);
    }
    let sr = slider_rect();
    if dx >= sr.left - 4.0 && dx <= sr.right + 4.0 && dy >= sr.top - 4.0 && dy <= sr.bottom + 4.0 {
        return Some(HoverTarget::Slider);
    }
    for i in 0..device_count {
        let dr = device_rect(i);
        if dx >= dr.left && dx <= dr.right && dy >= dr.top && dy <= dr.bottom {
            return Some(HoverTarget::Device(i));
        }
    }
    let setr = settings_rect(device_count);
    if dx >= setr.left && dx <= setr.right && dy >= setr.top && dy <= setr.bottom {
        return Some(HoverTarget::Settings);
    }
    None
}

unsafe fn render(hwnd: HWND) {
    STATE.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else {
            return;
        };
        let Some(s) = slot.as_mut() else {
            return;
        };
        if s.canvas.is_none() {
            s.canvas = FlyoutCanvas::new().ok();
        }
        let Some(canvas) = s.canvas.as_ref() else {
            return;
        };
        let scale = s.scale;
        let w_dip = CARD_W + SHADOW_PAD * 2.0;
        let h_dip = s.card_h + SHADOW_PAD * 2.0;
        let w_px = (w_dip * scale).ceil().max(1.0) as i32;
        let h_px = (h_dip * scale).ceil().max(1.0) as i32;

        let screen_dc = GetDC(0);
        if screen_dc == 0 {
            return;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc == 0 {
            ReleaseDC(0, screen_dc);
            return;
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w_px;
        bmi.bmiHeader.biHeight = -h_px;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if dib == 0 {
            DeleteDC(mem_dc);
            ReleaseDC(0, screen_dc);
            return;
        }
        let prev = SelectObject(mem_dc, dib);
        let bind_rc = WinRect {
            left: 0,
            top: 0,
            right: w_px,
            bottom: h_px,
        };
        if canvas.rt.BindDC(WinHdc(mem_dc as *mut _), &bind_rc).is_ok() {
            canvas.rt.BeginDraw();
            canvas.rt.SetTransform(&Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: 0.0,
                M32: 0.0,
            });
            canvas.rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let (ox, oy) = card_origin();
            let card = rect(ox, oy, ox + CARD_W, oy + s.card_h);
            let (bg, border, text_c, muted_c, track_bg, hover_bg) = if s.dark {
                (0x161922, 0xFFFFFF, 0xF5F7FA, 0x94A3B8, 0xFFFFFF, 0xFFFFFF)
            } else {
                (0xF8FAFD, 0x0F172A, 0x0F172A, 0x475569, 0x0F172A, 0x0F172A)
            };
            // Soft drop shadow
            for (spread, dy, a) in [(6.0, 4.0, 0.14), (3.0, 2.0, 0.18), (1.0, 1.0, 0.20)] {
                canvas.fill_round(
                    rect(card.left - spread, card.top - spread * 0.4 + dy, card.right + spread, card.bottom + spread + dy),
                    CARD_RAD + spread * 0.5,
                    0x000000,
                    if s.dark { a } else { a * 0.55 },
                );
            }
            canvas.fill_round(card, CARD_RAD, bg, if s.dark { 0.95 } else { 0.97 });
            canvas.stroke_round(
                rect(card.left + 0.5, card.top + 0.5, card.right - 0.5, card.bottom - 0.5),
                CARD_RAD,
                border,
                if s.dark { 0.18 } else { 0.14 },
                1.0,
            );

            // Header row: "声音" + live % & 256-level readout
            let pct = (s.scalar * 100.0).round().clamp(0.0, 100.0) as u8;
            canvas.text(
                harbor_app_preferences::tr(s.language, "系统声音", "系統音效", "Sound"),
                rect(ox + 16.0, oy + 14.0, ox + 120.0, oy + 38.0),
                &canvas.fmt_title,
                text_c,
                0.95,
            );
            let readout = if s.muted {
                format!("{} · {pct}%", harbor_app_preferences::tr(s.language, "已静音", "已靜音", "Muted"))
            } else {
                format!("{pct}%")
            };
            canvas.text(
                &readout,
                rect(ox + 110.0, oy + 14.0, ox + CARD_W - 16.0, oy + 38.0),
                &canvas.fmt_value,
                if s.muted { muted_c } else { s.accent_rgb },
                0.96,
            );

            // Mute pill button
            let mr = mute_rect();
            let mute_hot = s.hover == Some(HoverTarget::Mute);
            canvas.fill_round(
                mr,
                8.0,
                if s.muted { s.accent_rgb } else { hover_bg },
                if s.muted {
                    0.22
                } else if mute_hot {
                    0.12
                } else {
                    0.06
                },
            );
            canvas.draw_speaker(
                (mr.left + mr.right) * 0.5,
                (mr.top + mr.bottom) * 0.5,
                s.scalar,
                s.muted,
                if s.muted { s.accent_rgb } else { text_c },
                0.94,
            );

            // Continuous 256-level macOS capsule slider
            let sr = slider_rect();
            let track_h = 20.0;
            let ty = (sr.top + sr.bottom - track_h) * 0.5;
            let track = rect(sr.left, ty, sr.right, ty + track_h);
            let rad = track_h * 0.5;
            canvas.fill_round(track, rad, track_bg, if s.dark { 0.13 } else { 0.10 });
            canvas.stroke_round(
                rect(track.left + 0.5, track.top + 0.5, track.right - 0.5, track.bottom - 0.5),
                rad,
                border,
                if s.dark { 0.16 } else { 0.12 },
                0.9,
            );
            let eff = if s.muted { 0.0 } else { s.scalar.clamp(0.0, 1.0) };
            let knob_d = track_h - 4.0;
            let usable = (track.right - track.left - knob_d - 4.0).max(1.0);
            let knob_x = track.left + 2.0 + eff * usable;
            let fill_r = rect(track.left, track.top, (knob_x + knob_d + 2.0).min(track.right), track.bottom);
            if eff > 0.002 {
                canvas.fill_round(fill_r, rad, s.accent_rgb, 0.92);
            }
            // Crisp circular white thumb
            canvas.fill_round(
                rect(knob_x, track.top + 2.0, knob_x + knob_d, track.top + 2.0 + knob_d),
                knob_d * 0.5,
                0xFFFFFF,
                0.98,
            );

            // Output device list
            let dev_count = s.outputs.len().min(4);
            if dev_count > 0 {
                canvas.fill_round(
                    rect(ox + 14.0, oy + 88.0, ox + CARD_W - 14.0, oy + 89.0),
                    0.5,
                    border,
                    if s.dark { 0.12 } else { 0.10 },
                );
                canvas.text(
                    harbor_app_preferences::tr(s.language, "音频输出设备", "音訊輸出裝置", "Audio Output"),
                    rect(ox + 16.0, oy + 93.0, ox + CARD_W - 16.0, oy + 111.0),
                    &canvas.fmt_small,
                    muted_c,
                    0.85,
                );
                for (idx, dev) in s.outputs.iter().take(4).enumerate() {
                    let dr = device_rect(idx);
                    let is_hot = s.hover == Some(HoverTarget::Device(idx));
                    if is_hot {
                        canvas.fill_round(dr, 8.0, hover_bg, if s.dark { 0.10 } else { 0.07 });
                    } else if dev.is_default {
                        canvas.fill_round(dr, 8.0, s.accent_rgb, 0.15);
                    }
                    let prefix = if dev.is_default { "✓  " } else { "    " };
                    let label = format!("{prefix}{}", dev.name);
                    canvas.text(
                        &label,
                        rect(dr.left + 8.0, dr.top, dr.right - 8.0, dr.bottom),
                        &canvas.fmt_item,
                        if dev.is_default { s.accent_rgb } else { text_c },
                        0.94,
                    );
                }
            }

            // Footer separator + system sound settings button
            let setr = settings_rect(dev_count);
            canvas.fill_round(
                rect(ox + 14.0, setr.top - 5.0, ox + CARD_W - 14.0, setr.top - 4.0),
                0.5,
                border,
                if s.dark { 0.12 } else { 0.10 },
            );
            if s.hover == Some(HoverTarget::Settings) {
                canvas.fill_round(setr, 8.0, hover_bg, if s.dark { 0.10 } else { 0.07 });
            }
            canvas.text(
                harbor_app_preferences::tr(s.language, "打开系统声音设置…", "開啟系統音效設定…", "Sound Settings…"),
                rect(setr.left + 8.0, setr.top, setr.right - 8.0, setr.bottom),
                &canvas.fmt_item,
                muted_c,
                0.92,
            );

            let _ = canvas.rt.EndDraw(None, None);
        }

        let dst_pt = POINT {
            x: s.origin_x,
            y: s.origin_y,
        };
        let size = SIZE {
            cx: w_px,
            cy: h_px,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            screen_dc,
            &dst_pt,
            &size,
            mem_dc,
            &src_pt,
            0,
            &blend,
            ULW_ALPHA,
        );
        SelectObject(mem_dc, prev);
        DeleteObject(dib);
        DeleteDC(mem_dc);
        ReleaseDC(0, screen_dc);
    });
}

fn apply_scalar_from_x(hwnd: HWND, px: f32) {
    let updated = STATE.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(s) = slot.as_mut() else {
            return false;
        };
        let dx = px / s.scale;
        let sr = slider_rect();
        let raw = ((dx - (sr.left + 8.0)) / ((sr.right - sr.left - 16.0).max(1.0))).clamp(0.0, 1.0);
        // Smooth 100-level (1% step) quantization with non-blocking coalesced audio write
        let prev_pct = (s.scalar * 100.0).round().clamp(0.0, 100.0) as u8;
        let next_pct = (raw * 100.0).round().clamp(0.0, 100.0) as u8;
        let next_muted = if next_pct > 0 { false } else { s.muted };
        let quantized = next_pct as f32 / 100.0;
        if next_pct == prev_pct && next_muted == s.muted {
            return false;
        }
        s.scalar = quantized;
        s.muted = next_muted;
        set_master_volume_scalar_async(quantized);
        if let Some(cb) = s.on_change.as_ref() {
            cb(next_pct, next_muted);
        }
        true
    });
    if updated {
        unsafe {
            render(hwnd);
        }
    }
}

unsafe extern "system" fn flyout_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let px = (lp & 0xFFFF) as i16 as f32;
            let py = ((lp >> 16) & 0xFFFF) as i16 as f32;
            let (dragging, hover_changed) = STATE.with(|cell| {
                let Ok(mut slot) = cell.try_borrow_mut() else {
                    return (false, false);
                };
                let Some(s) = slot.as_mut() else {
                    return (false, false);
                };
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
                if s.dragging {
                    return (true, false);
                }
                let scale = s.scale;
                let next = hit_test(px / scale, py / scale, s.outputs.len().min(4));
                if next != s.hover {
                    s.hover = next;
                    return (false, true);
                }
                (false, false)
            });
            if dragging {
                apply_scalar_from_x(hwnd, px);
            } else if hover_changed {
                render(hwnd);
            }
            0
        }
        WM_MOUSELEAVE => {
            STATE.with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    if let Some(s) = slot.as_mut() {
                        s.tracking_leave = false;
                        if !s.dragging {
                            s.hover = None;
                        }
                    }
                }
            });
            render(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let px = (lp & 0xFFFF) as i16 as f32;
            let py = ((lp >> 16) & 0xFFFF) as i16 as f32;
            let action = STATE.with(|cell| {
                let Ok(mut slot) = cell.try_borrow_mut() else {
                    return None;
                };
                let s = slot.as_mut()?;
                let scale = s.scale;
                let hit = hit_test(px / scale, py / scale, s.outputs.len().min(4));
                if hit == Some(HoverTarget::Slider) {
                    s.dragging = true;
                }
                hit
            });
            match action {
                Some(HoverTarget::Slider) => {
                    SetCapture(hwnd);
                    apply_scalar_from_x(hwnd, px);
                }
                Some(HoverTarget::Mute) => {
                    if let Ok(next) = toggle_master_mute() {
                        STATE.with(|cell| {
                            if let Ok(mut slot) = cell.try_borrow_mut() {
                                if let Some(s) = slot.as_mut() {
                                    let (sc, muted, _) = read_master_volume_scalar();
                                    s.scalar = sc;
                                    s.muted = muted;
                                    if let Some(cb) = s.on_change.as_ref() {
                                        cb(next.volume, next.muted);
                                    }
                                }
                            }
                        });
                        render(hwnd);
                    }
                }
                Some(HoverTarget::Device(idx)) => {
                    let dev_id = STATE.with(|cell| {
                        cell.try_borrow()
                            .ok()
                            .and_then(|s| s.as_ref().and_then(|st| st.outputs.get(idx).map(|d| d.id.clone())))
                    });
                    if let Some(id) = dev_id {
                        if let Ok(updated) = set_default_audio_output(&id) {
                            let (sc, muted, _) = read_master_volume_scalar();
                            STATE.with(|cell| {
                                if let Ok(mut slot) = cell.try_borrow_mut() {
                                    if let Some(s) = slot.as_mut() {
                                        s.outputs = updated;
                                        s.scalar = sc;
                                        s.muted = muted;
                                        if let Some(cb) = s.on_change.as_ref() {
                                            cb((sc * 100.0).round().clamp(0.0, 100.0) as u8, muted);
                                        }
                                    }
                                }
                            });
                            render(hwnd);
                        }
                    }
                }
                Some(HoverTarget::Settings) => {
                    let _ = std::process::Command::new("cmd")
                        .args(["/C", "start", "", "ms-settings:sound"])
                        .spawn();
                    DestroyWindow(hwnd);
                }
                None => {}
            }
            0
        }
        WM_LBUTTONUP => {
            let was_drag = STATE.with(|cell| {
                cell.try_borrow_mut()
                    .ok()
                    .and_then(|mut s| {
                        let st = s.as_mut()?;
                        let d = st.dragging;
                        st.dragging = false;
                        Some(d)
                    })
                    .unwrap_or(false)
            });
            if was_drag {
                ReleaseCapture();
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) & 0xFFFF) as i16;
            let shift_down = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            let step: i32 = if shift_down { 1 } else { 2 };
            let signed = if delta > 0 { step } else { -step };
            let updated = STATE.with(|cell| {
                let Ok(mut slot) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some(s) = slot.as_mut() else {
                    return false;
                };
                let cur_pct = (s.scalar * 100.0).round().clamp(0.0, 100.0) as i32;
                let next_pct = (cur_pct + signed).clamp(0, 100) as u8;
                let next_muted = if next_pct > 0 { false } else { s.muted };
                let target = next_pct as f32 / 100.0;
                if next_pct == cur_pct as u8 && next_muted == s.muted {
                    return false;
                }
                s.scalar = target;
                s.muted = next_muted;
                set_master_volume_scalar_async(target);
                if let Some(cb) = s.on_change.as_ref() {
                    cb(next_pct, next_muted);
                }
                true
            });
            if updated {
                render(hwnd);
            }
            0
        }
        WM_KEYDOWN => {
            if wp as u16 == VK_ESCAPE {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xFFFF) == WA_INACTIVE as usize {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            STATE.with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    slot.take();
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Displays the native Direct2D 256-level Volume Slider Flyout anchored below `anchor` (screen px).
pub(crate) unsafe fn show(
    owner: HWND,
    anchor: POINT,
    dark: bool,
    accent_rgb: u32,
    on_change: impl Fn(u8, bool) + 'static,
) {
    let class_w = wide(FLYOUT_CLASS);
    let existing = FindWindowW(class_w.as_ptr(), null());
    if existing != 0 {
        DestroyWindow(existing);
        return;
    }
    let hinst = GetModuleHandleW(null());
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(flyout_proc),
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

    let dpi = GetDpiForWindow(owner).max(96);
    let prefs = harbor_app_preferences::load_from_env();
    let scale = harbor_app_preferences::runtime::effective_dpi_scale(dpi, prefs.interface_scale);
    let (scalar, muted, _) = read_master_volume_scalar();
    let outputs = list_audio_output_devices();
    let dev_count = outputs.len().min(4);
    let card_h = compute_card_height(dev_count);

    let mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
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
    let scale = scale
        .min((work.right - work.left - 8).max(1) as f32 / (CARD_W + SHADOW_PAD * 2.0))
        .min((work.bottom - work.top - 8).max(1) as f32 / (card_h + SHADOW_PAD * 2.0));
    let w_px = ((CARD_W + SHADOW_PAD * 2.0) * scale).ceil() as i32;
    let h_px = ((card_h + SHADOW_PAD * 2.0) * scale).ceil() as i32;
    let x = (anchor.x - w_px / 2).clamp(work.left + 4, (work.right - w_px - 4).max(work.left + 4));
    let y = (anchor.y - (SHADOW_PAD * scale).round() as i32 + 4)
        .clamp(work.top, (work.bottom - h_px - 4).max(work.top));

    STATE.with(|cell| {
        *cell.borrow_mut() = Some(FlyoutState {
            canvas: None,
            scalar,
            muted,
            dark,
            accent_rgb,
            scale,
            language: prefs.language,
            origin_x: x,
            origin_y: y,
            card_h,
            outputs,
            dragging: false,
            hover: None,
            tracking_leave: false,
            on_change: Some(Box::new(on_change)),
        });
    });

    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        class_w.as_ptr(),
        wide("HarborDock Volume").as_ptr(),
        WS_POPUP,
        x,
        y,
        w_px,
        h_px,
        owner,
        0,
        hinst,
        null(),
    );
    if hwnd == 0 {
        STATE.with(|cell| {
            let _ = cell.try_borrow_mut().map(|mut s| s.take());
        });
        return;
    }
    render(hwnd);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
}
