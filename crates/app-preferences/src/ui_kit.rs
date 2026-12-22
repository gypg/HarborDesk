//! Shared Lume-inspired native Win32 visual system for HarborDock panels.
//!
//! Provides:
//! - Semantic light / dark / High Contrast design tokens (`UiTokens`)
//! - Pure-Rust 32-bit BGRA anti-aliased SDF renderer (`Canvas32`) backed by `CreateDIBSection`
//! - Dynamic DWM window chrome (`DWMWA_USE_IMMERSIVE_DARK_MODE`, rounded corners, seamless caption)
//! - Non-invasive native control subclassing for rounded buttons, pill toggle switches, and card frames
//!   without altering control IDs, `BM_GETCHECK`/`WM_COMMAND` semantics, keyboard focus, or UIA roles.

use crate::UiThemePalette;

/// Semantic color tokens (all Win32 COLORREF `0x00BBGGRR`) derived from `UiThemePalette`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiTokens {
    pub canvas: u32,
    pub card: u32,
    pub card_alt: u32,
    pub control: u32,
    pub control_hover: u32,
    pub control_pressed: u32,
    pub border: u32,
    pub border_strong: u32,
    pub foreground: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_pressed: u32,
    pub accent_soft: u32,
    pub accent_ink: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub track: u32,
    pub thumb: u32,
    pub dark: bool,
    pub high_contrast: bool,
}

/// Converts RGB `(r, g, b)` to Win32 COLORREF `0x00BBGGRR`.
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Unpacks Win32 COLORREF `0x00BBGGRR` into `(r, g, b)`.
pub const fn unpack_rgb(colorref: u32) -> (u8, u8, u8) {
    (
        (colorref & 0xFF) as u8,
        ((colorref >> 8) & 0xFF) as u8,
        ((colorref >> 16) & 0xFF) as u8,
    )
}

/// Blends two COLORREF values (`t = 0.0` -> `a`, `t = 1.0` -> `b`).
pub fn blend_color(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let (ar, ag, ab) = unpack_rgb(a);
    let (br, bg, bb) = unpack_rgb(b);
    let mix = |x: u8, y: u8| -> u8 { ((x as f32) * (1.0 - t) + (y as f32) * t).round() as u8 };
    rgb(mix(ar, br), mix(ag, bg), mix(ab, bb))
}

impl UiTokens {
    pub fn from_palette(p: UiThemePalette) -> Self {
        if p.high_contrast {
            return Self {
                canvas: p.background,
                card: p.background,
                card_alt: p.background,
                control: p.background,
                control_hover: p.accent,
                control_pressed: p.accent,
                border: p.foreground,
                border_strong: p.foreground,
                foreground: p.foreground,
                muted: p.foreground,
                accent: p.accent,
                accent_hover: p.accent,
                accent_pressed: p.accent,
                accent_soft: p.background,
                accent_ink: p.background,
                success: p.accent,
                warning: p.accent,
                danger: p.accent,
                track: p.background,
                thumb: p.foreground,
                dark: p.dark,
                high_contrast: true,
            };
        }
        if p.dark {
            Self {
                canvas: p.background,
                card: p.surface,
                card_alt: rgb(34, 38, 47),
                control: rgb(40, 45, 56),
                control_hover: rgb(52, 58, 72),
                control_pressed: rgb(33, 37, 46),
                border: rgb(49, 55, 68),
                border_strong: rgb(72, 80, 98),
                foreground: p.foreground,
                muted: p.muted,
                accent: p.accent,
                accent_hover: rgb(74, 160, 255),
                accent_pressed: rgb(25, 118, 224),
                accent_soft: rgb(28, 52, 82),
                accent_ink: rgb(255, 255, 255),
                success: rgb(48, 209, 88),
                warning: rgb(255, 179, 64),
                danger: rgb(255, 92, 92),
                track: rgb(56, 62, 76),
                thumb: rgb(248, 250, 252),
                dark: true,
                high_contrast: false,
            }
        } else {
            Self {
                canvas: p.background,
                card: p.surface,
                card_alt: rgb(247, 248, 251),
                control: rgb(236, 238, 243),
                control_hover: rgb(225, 229, 237),
                control_pressed: rgb(212, 217, 228),
                border: rgb(225, 227, 234),
                border_strong: rgb(198, 202, 214),
                foreground: p.foreground,
                muted: p.muted,
                accent: p.accent,
                accent_hover: rgb(0, 118, 240),
                accent_pressed: rgb(0, 98, 204),
                accent_soft: rgb(230, 242, 255),
                accent_ink: rgb(255, 255, 255),
                success: rgb(22, 163, 74),
                warning: rgb(217, 119, 6),
                danger: rgb(220, 38, 38),
                track: rgb(210, 214, 224),
                thumb: rgb(255, 255, 255),
                dark: false,
                high_contrast: false,
            }
        }
    }
}

/// Visual button variant assigned during window control skinning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Tonal,
    Danger,
}

/// Pure-Rust software anti-aliased 32-bit BGRA pixel buffer (platform-independent math).
pub struct PixelBuffer {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

impl PixelBuffer {
    pub fn new(width: i32, height: i32, bg_colorref: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let fill = colorref_to_bgra(bg_colorref);
        Self {
            width: w,
            height: h,
            pixels: vec![fill; (w as usize) * (h as usize)],
        }
    }

    pub fn fill_solid(&mut self, colorref: u32) {
        self.pixels.fill(colorref_to_bgra(colorref));
    }

    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, sr: u8, sg: u8, sb: u8, alpha: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height || alpha <= 0.001 {
            return;
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        if alpha >= 0.999 {
            self.pixels[idx] = 0xFF00_0000 | ((sr as u32) << 16) | ((sg as u32) << 8) | (sb as u32);
            return;
        }
        let dst = self.pixels[idx];
        let dr = ((dst >> 16) & 0xFF) as f32;
        let dg = ((dst >> 8) & 0xFF) as f32;
        let db = (dst & 0xFF) as f32;
        let inv = 1.0 - alpha;
        let r = (sr as f32 * alpha + dr * inv).round().clamp(0.0, 255.0) as u32;
        let g = (sg as f32 * alpha + dg * inv).round().clamp(0.0, 255.0) as u32;
        let b = (sb as f32 * alpha + db * inv).round().clamp(0.0, 255.0) as u32;
        self.pixels[idx] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
    }

    /// Draws an anti-aliased rounded rectangle with optional 1px+ border.
    pub fn round_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Option<(u32, f32)>,
        border: Option<(u32, f32, f32)>,
    ) {
        if w <= 0.5 || h <= 0.5 {
            return;
        }
        let hw = w * 0.5;
        let hh = h * 0.5;
        let cx = x + hw;
        let cy = y + hh;
        let r = radius.clamp(0.0, hw.min(hh));
        let x0 = ((x - 1.5).floor() as i32).max(0);
        let y0 = ((y - 1.5).floor() as i32).max(0);
        let x1 = ((x + w + 1.5).ceil() as i32).min(self.width);
        let y1 = ((y + h + 1.5).ceil() as i32).min(self.height);

        let fill_rgb = fill.map(|(c, a)| (unpack_rgb(c), a.clamp(0.0, 1.0)));
        let border_spec = border.map(|(c, a, th)| (unpack_rgb(c), a.clamp(0.0, 1.0), th.max(0.5)));

        for py in y0..y1 {
            let dy = (py as f32 + 0.5 - cy).abs() - (hh - r);
            let dy_pos = dy.max(0.0);
            for px in x0..x1 {
                let dx = (px as f32 + 0.5 - cx).abs() - (hw - r);
                let dx_pos = dx.max(0.0);
                let dist = (dx_pos * dx_pos + dy_pos * dy_pos).sqrt() + dx.max(dy).min(0.0) - r;
                let outer = (0.5 - dist).clamp(0.0, 1.0);
                if outer <= 0.001 {
                    continue;
                }
                if let Some(((br, bg, bb), ba, th)) = border_spec {
                    let inner = (0.5 - (dist + th)).clamp(0.0, 1.0);
                    if let Some(((fr, fg, fb), fa)) = fill_rgb {
                        if inner > 0.001 {
                            self.blend_pixel(px, py, fr, fg, fb, inner * fa);
                        }
                    }
                    let ring = (outer - inner).max(0.0);
                    if ring > 0.001 {
                        self.blend_pixel(px, py, br, bg, bb, ring * ba);
                    }
                } else if let Some(((fr, fg, fb), fa)) = fill_rgb {
                    self.blend_pixel(px, py, fr, fg, fb, outer * fa);
                }
            }
        }
    }

    /// Draws a soft outer drop shadow behind a rounded card.
    pub fn card_shadow(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, dark: bool) {
        let spread = if dark { 7.0 } else { 8.0 };
        let max_alpha = if dark { 0.34 } else { 0.09 };
        let sy = y + 2.0;
        let hw = w * 0.5;
        let hh = h * 0.5;
        let cx = x + hw;
        let cy = sy + hh;
        let r = radius.clamp(0.0, hw.min(hh));
        let x0 = ((x - spread).floor() as i32).max(0);
        let y0 = ((sy - spread).floor() as i32).max(0);
        let x1 = ((x + w + spread).ceil() as i32).min(self.width);
        let y1 = ((sy + h + spread).ceil() as i32).min(self.height);
        let inv_2s2 = 1.0 / (2.0 * (spread * 0.42) * (spread * 0.42));

        for py in y0..y1 {
            let dy = (py as f32 + 0.5 - cy).abs() - (hh - r);
            let dy_pos = dy.max(0.0);
            for px in x0..x1 {
                let dx = (px as f32 + 0.5 - cx).abs() - (hw - r);
                let dx_pos = dx.max(0.0);
                let dist = (dx_pos * dx_pos + dy_pos * dy_pos).sqrt() + dx.max(dy).min(0.0) - r;
                if dist <= -1.0 || dist >= spread {
                    continue;
                }
                let d = dist.max(0.0);
                let a = max_alpha * (-d * d * inv_2s2).exp();
                if a > 0.004 {
                    self.blend_pixel(px, py, 0, 0, 0, a);
                }
            }
        }
    }

    /// Draws a complete Lume-style elevated card (shadow + fill + 1px border).
    pub fn draw_card(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, tokens: &UiTokens) {
        if !tokens.high_contrast {
            self.card_shadow(x, y, w, h, radius, tokens.dark);
        }
        let border_w = if tokens.high_contrast { 2.0 } else { 1.0 };
        self.round_rect(
            x,
            y,
            w,
            h,
            radius,
            Some((tokens.card, 1.0)),
            Some((tokens.border, 1.0, border_w)),
        );
    }

    /// Draws an anti-aliased filled circle.
    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, colorref: u32, alpha: f32) {
        let (sr, sg, sb) = unpack_rgb(colorref);
        let x0 = ((cx - radius - 1.5).floor() as i32).max(0);
        let y0 = ((cy - radius - 1.5).floor() as i32).max(0);
        let x1 = ((cx + radius + 1.5).ceil() as i32).min(self.width);
        let y1 = ((cy + radius + 1.5).ceil() as i32).min(self.height);
        for py in y0..y1 {
            let dy = py as f32 + 0.5 - cy;
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                let dist = (dx * dx + dy * dy).sqrt() - radius;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.001 {
                    self.blend_pixel(px, py, sr, sg, sb, cov * alpha);
                }
            }
        }
    }

    /// Draws an anti-aliased line segment.
    pub fn line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        colorref: u32,
        alpha: f32,
    ) {
        let (sr, sg, sb) = unpack_rgb(colorref);
        let half = thickness * 0.5;
        let min_x = ((x0.min(x1) - half - 1.5).floor() as i32).max(0);
        let min_y = ((y0.min(y1) - half - 1.5).floor() as i32).max(0);
        let max_x = ((x0.max(x1) + half + 1.5).ceil() as i32).min(self.width);
        let max_y = ((y0.max(y1) + half + 1.5).ceil() as i32).min(self.height);
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = (vx * vx + vy * vy).max(1e-6);
        for py in min_y..max_y {
            let pfy = py as f32 + 0.5 - y0;
            for px in min_x..max_x {
                let pfx = px as f32 + 0.5 - x0;
                let t = ((pfx * vx + pfy * vy) / len2).clamp(0.0, 1.0);
                let dx = pfx - vx * t;
                let dy = pfy - vy * t;
                let dist = (dx * dx + dy * dy).sqrt() - half;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.001 {
                    self.blend_pixel(px, py, sr, sg, sb, cov * alpha);
                }
            }
        }
    }

    /// Draws a horizontal rounded progress bar (`fraction` in `0.0..=1.0`).
    pub fn progress_bar(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fraction: f32,
        accent: u32,
        tokens: &UiTokens,
    ) {
        let r = h * 0.5;
        let track = if tokens.high_contrast {
            tokens.canvas
        } else {
            tokens.track
        };
        let border = if tokens.high_contrast {
            Some((tokens.foreground, 1.0, 1.0))
        } else {
            None
        };
        self.round_rect(x, y, w, h, r, Some((track, 1.0)), border);
        let clamped = fraction.clamp(0.0, 1.0);
        let fill_w = (w * clamped).max(if clamped > 0.005 { h } else { 0.0 }).min(w);
        if fill_w > 0.5 {
            self.round_rect(x, y, fill_w, h, r, Some((accent, 1.0)), None);
        }
    }

    /// Draws a smooth sparkline chart with soft vertical gradient fill.
    /// `samples` are normalized in `0.0..=1.0`.
    pub fn sparkline(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        samples: &[f32],
        accent: u32,
        dark: bool,
    ) {
        if samples.len() < 2 || w < 8.0 || h < 8.0 {
            return;
        }
        let n = samples.len();
        let step = w / (n - 1) as f32;
        let (sr, sg, sb) = unpack_rgb(accent);
        let fill_peak = if dark { 0.24 } else { 0.18 };

        // Soft gradient area under curve
        let x_start = x.floor() as i32;
        let x_end = (x + w).ceil() as i32;
        let y_bottom = (y + h).ceil() as i32;
        for px in x_start.max(0)..x_end.min(self.width) {
            let rel = ((px as f32 + 0.5 - x) / step).clamp(0.0, (n - 1) as f32);
            let i0 = (rel.floor() as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            let frac = rel - i0 as f32;
            let v = (samples[i0] * (1.0 - frac) + samples[i1] * frac).clamp(0.0, 1.0);
            let curve_y = y + h - v * (h - 3.0) - 1.5;
            let py_start = (curve_y.ceil() as i32).max(y.floor() as i32).max(0);
            for py in py_start..y_bottom.min(self.height) {
                let depth = ((py as f32 - curve_y) / h.max(1.0)).clamp(0.0, 1.0);
                let a = fill_peak * (1.0 - depth * 0.92);
                if a > 0.005 {
                    self.blend_pixel(px, py, sr, sg, sb, a);
                }
            }
        }

        // Crisp anti-aliased polyline
        for i in 0..(n - 1) {
            let p0x = x + i as f32 * step;
            let p1x = x + (i + 1) as f32 * step;
            let p0y = y + h - samples[i].clamp(0.0, 1.0) * (h - 3.0) - 1.5;
            let p1y = y + h - samples[i + 1].clamp(0.0, 1.0) * (h - 3.0) - 1.5;
            self.line(p0x, p0y, p1x, p1y, 2.0, accent, 0.95);
        }
    }

    /// Draws a modern Lume pill toggle switch (`checked`, `hovered`, `disabled`).
    pub fn toggle_switch(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        checked: bool,
        hovered: bool,
        disabled: bool,
        tokens: &UiTokens,
    ) {
        let r = h * 0.5;
        let track = if disabled {
            blend_color(tokens.canvas, tokens.border, 0.5)
        } else if checked {
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent
            }
        } else if hovered {
            tokens.control_hover
        } else {
            tokens.track
        };
        let border = if tokens.high_contrast {
            Some((tokens.foreground, 1.0, 1.5))
        } else if !checked {
            Some((tokens.border_strong, 0.7, 1.0))
        } else {
            None
        };
        self.round_rect(x, y, w, h, r, Some((track, 1.0)), border);
        let pad = (h * 0.14).max(2.0);
        let thumb_r = (h * 0.5 - pad).max(2.5);
        let cx = if checked {
            x + w - pad - thumb_r
        } else {
            x + pad + thumb_r
        };
        let cy = y + h * 0.5;
        if !tokens.high_contrast {
            self.circle(cx, cy + 0.8, thumb_r, rgb(0, 0, 0), 0.16);
        }
        let thumb_col = if disabled {
            tokens.muted
        } else {
            tokens.thumb
        };
        self.circle(cx, cy, thumb_r, thumb_col, 1.0);
    }
}

fn colorref_to_bgra(colorref: u32) -> u32 {
    let (r, g, b) = unpack_rgb(colorref);
    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::{
        ffi::c_void,
        mem::{size_of, zeroed},
        ptr::{copy_nonoverlapping, null, null_mut},
        sync::OnceLock,
    };
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};

    const WM_DESTROY: u32 = 0x0002;
    const WM_NCDESTROY: u32 = 0x0082;
    const WM_PAINT: u32 = 0x000F;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_ENABLE: u32 = 0x000A;
    const WM_SETFOCUS: u32 = 0x0007;
    const WM_KILLFOCUS: u32 = 0x0008;
    const WM_SETTEXT: u32 = 0x000C;
    const WM_SETFONT: u32 = 0x0030;
    const WM_GETFONT: u32 = 0x0031;
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_CAPTURECHANGED: u32 = 0x0215;
    const WM_MOUSELEAVE: u32 = 0x02A3;
    const BM_GETCHECK: u32 = 0x00F0;
    const BM_SETCHECK: u32 = 0x00F1;
    const BM_SETSTATE: u32 = 0x00F3;
    const BST_CHECKED: usize = 1;

    const GWL_STYLE: i32 = -16;
    const GWL_EXSTYLE: i32 = -20;
    const GWLP_WNDPROC: i32 = -4;
    const WS_DISABLED: u32 = 0x0800_0000;
    const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
    const WS_BORDER: u32 = 0x0080_0000;
    const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
    const BS_TYPEMASK: u32 = 0x0000_000F;
    const BS_PUSHBUTTON: u32 = 0x0000_0000;
    const BS_DEFPUSHBUTTON: u32 = 0x0000_0001;
    const BS_CHECKBOX: u32 = 0x0000_0002;
    const BS_AUTOCHECKBOX: u32 = 0x0000_0003;
    const BS_RADIOBUTTON: u32 = 0x0000_0004;
    const BS_GROUPBOX: u32 = 0x0000_0007;
    const BS_AUTORADIOBUTTON: u32 = 0x0000_0009;
    const BS_OWNERDRAW: u32 = 0x0000_000B;
    const BS_PUSHLIKE: u32 = 0x0000_1000;

    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const HWND_BOTTOM: HWND = 1;

    const TME_LEAVE: u32 = 0x0000_0002;
    const TRANSPARENT: i32 = 1;
    const SRCCOPY: u32 = 0x00CC_0020;
    const DIB_RGB_COLORS: u32 = 0;
    const BI_RGB: u32 = 0;
    const DEFAULT_GUI_FONT: i32 = 17;

    const DT_LEFT: u32 = 0x0000_0000;
    const DT_CENTER: u32 = 0x0000_0001;
    const DT_VCENTER: u32 = 0x0000_0004;
    const DT_SINGLELINE: u32 = 0x0000_0020;
    const DT_NOPREFIX: u32 = 0x0000_0800;
    const DT_END_ELLIPSIS: u32 = 0x0000_8000;
    const DT_HIDEPREFIX: u32 = 0x0010_0000;

    const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;
    const DWMWCP_ROUND: u32 = 2;
    const DWMWA_COLOR_DEFAULT: u32 = 0xFFFF_FFFF;

    #[repr(C)]
    struct PAINTSTRUCT {
        hdc: isize,
        f_erase: i32,
        rc_paint: RECT,
        f_restore: i32,
        f_inc_update: i32,
        rgb_reserved: [u8; 32],
    }

    #[repr(C)]
    struct TRACKMOUSEEVENT {
        cb_size: u32,
        dw_flags: u32,
        hwnd_track: HWND,
        dw_hover_time: u32,
    }

    #[repr(C)]
    struct BITMAPINFOHEADER {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BITMAPINFO {
        bmi_header: BITMAPINFOHEADER,
        bmi_colors: [u32; 1],
    }

    #[link(name = "user32")]
    extern "system" {
        fn BeginPaint(hwnd: HWND, ps: *mut PAINTSTRUCT) -> isize;
        fn EndPaint(hwnd: HWND, ps: *const PAINTSTRUCT) -> i32;
        fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> i32;
        fn GetParent(hwnd: HWND) -> HWND;
        fn GetDlgCtrlID(hwnd: HWND) -> i32;
        fn GetClassNameW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
        fn GetWindowTextLengthW(hwnd: HWND) -> i32;
        fn GetWindowTextW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
        fn GetWindowLongW(hwnd: HWND, index: i32) -> i32;
        fn SetWindowLongW(hwnd: HWND, index: i32, val: i32) -> i32;
        fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: HWND, index: i32, val: isize) -> isize;
        fn CallWindowProcW(
            prev: isize,
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT;
        fn SetPropW(hwnd: HWND, name: *const u16, data: isize) -> i32;
        fn GetPropW(hwnd: HWND, name: *const u16) -> isize;
        fn RemovePropW(hwnd: HWND, name: *const u16) -> isize;
        fn EnumChildWindows(
            parent: HWND,
            cb: unsafe extern "system" fn(HWND, LPARAM) -> i32,
            lparam: LPARAM,
        ) -> i32;
        fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: i32) -> i32;
        fn SetWindowPos(
            hwnd: HWND,
            insert_after: HWND,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn SendMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
        fn GetFocus() -> HWND;
        fn TrackMouseEvent(tme: *mut TRACKMOUSEEVENT) -> i32;
        fn DrawTextW(
            hdc: isize,
            text: *const u16,
            count: i32,
            rect: *mut RECT,
            format: u32,
        ) -> i32;
        fn GetDpiForWindow(hwnd: HWND) -> u32;
        fn RedrawWindow(hwnd: HWND, rect: *const RECT, rgn: isize, flags: u32) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateDIBSection(
            hdc: isize,
            pbmi: *const BITMAPINFO,
            usage: u32,
            ppv_bits: *mut *mut c_void,
            hsection: isize,
            offset: u32,
        ) -> isize;
        fn SelectObject(hdc: isize, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
        fn BitBlt(
            hdc_dest: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdc_src: isize,
            x1: i32,
            y1: i32,
            rop: u32,
        ) -> i32;
        fn SetBkMode(hdc: isize, mode: i32) -> i32;
        fn SetTextColor(hdc: isize, color: u32) -> u32;
        fn GetStockObject(index: i32) -> isize;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> isize;
        fn GetProcAddress(module: isize, proc_name: *const u8) -> *const c_void;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn skin_prop_wide() -> &'static [u16] {
        static PROP: OnceLock<Vec<u16>> = OnceLock::new();
        PROP.get_or_init(|| wide("HarborDesk.UiSkin.v1"))
    }

    type DwmSetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32;
    type SetWindowThemeFn = unsafe extern "system" fn(HWND, *const u16, *const u16) -> i32;

    fn dwm_set_attr_fn() -> Option<DwmSetWindowAttributeFn> {
        static FN: OnceLock<Option<DwmSetWindowAttributeFn>> = OnceLock::new();
        *FN.get_or_init(|| unsafe {
            let m = LoadLibraryW(wide("dwmapi.dll").as_ptr());
            if m == 0 {
                return None;
            }
            let p = GetProcAddress(m, b"DwmSetWindowAttribute\0".as_ptr());
            if p.is_null() {
                None
            } else {
                Some(std::mem::transmute::<*const c_void, DwmSetWindowAttributeFn>(p))
            }
        })
    }

    fn set_window_theme_fn() -> Option<SetWindowThemeFn> {
        static FN: OnceLock<Option<SetWindowThemeFn>> = OnceLock::new();
        *FN.get_or_init(|| unsafe {
            let m = LoadLibraryW(wide("uxtheme.dll").as_ptr());
            if m == 0 {
                return None;
            }
            let p = GetProcAddress(m, b"SetWindowTheme\0".as_ptr());
            if p.is_null() {
                None
            } else {
                Some(std::mem::transmute::<*const c_void, SetWindowThemeFn>(p))
            }
        })
    }

    /// Blits a `PixelBuffer` onto `hdc` at `(x, y)` and optionally executes a GDI text callback
    /// on the memory DC prior to blitting for zero-flicker ClearType text rendering.
    pub fn present_buffer(
        hdc: isize,
        x: i32,
        y: i32,
        buf: &PixelBuffer,
        draw_text: impl FnOnce(isize),
    ) {
        if hdc == 0 || buf.width <= 0 || buf.height <= 0 {
            return;
        }
        unsafe {
            let mem = CreateCompatibleDC(hdc);
            if mem == 0 {
                return;
            }
            let bmi = BITMAPINFO {
                bmi_header: BITMAPINFOHEADER {
                    bi_size: size_of::<BITMAPINFOHEADER>() as u32,
                    bi_width: buf.width,
                    bi_height: -buf.height,
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: BI_RGB,
                    bi_size_image: 0,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                bmi_colors: [0],
            };
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
            if bmp != 0 && !bits.is_null() {
                copy_nonoverlapping(buf.pixels.as_ptr(), bits as *mut u32, buf.pixels.len());
                let old = SelectObject(mem, bmp);
                SetBkMode(mem, TRANSPARENT);
                draw_text(mem);
                BitBlt(hdc, x, y, buf.width, buf.height, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old);
                DeleteObject(bmp);
            }
            DeleteDC(mem);
        }
    }

    /// Applies Windows 11 rounded corners, immersive dark titlebar, and seamless caption color.
    pub fn apply_window_chrome(hwnd: HWND, palette: UiThemePalette) {
        if hwnd == 0 {
            return;
        }
        let tokens = UiTokens::from_palette(palette);
        if let Some(dwm) = dwm_set_attr_fn() {
            unsafe {
                let dark: u32 = if palette.dark { 1 } else { 0 };
                let _ = dwm(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&dark as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                let _ = dwm(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
                    (&dark as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                let corner: u32 = DWMWCP_ROUND;
                let _ = dwm(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&corner as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                let (caption, text, border) = if palette.high_contrast {
                    (DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT)
                } else {
                    (tokens.canvas, tokens.foreground, tokens.border)
                };
                let _ = dwm(
                    hwnd,
                    DWMWA_CAPTION_COLOR,
                    (&caption as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                let _ = dwm(
                    hwnd,
                    DWMWA_TEXT_COLOR,
                    (&text as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                let _ = dwm(
                    hwnd,
                    DWMWA_BORDER_COLOR,
                    (&border as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
            }
        }
    }

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

    fn set_window_composition_attribute_fn() -> Option<SetWindowCompositionAttributeFn> {
        static FN: OnceLock<Option<SetWindowCompositionAttributeFn>> = OnceLock::new();
        *FN.get_or_init(|| unsafe {
            let m = LoadLibraryW(wide("user32.dll").as_ptr());
            if m == 0 {
                return None;
            }
            let p = GetProcAddress(m, b"SetWindowCompositionAttribute\0".as_ptr());
            if p.is_null() {
                None
            } else {
                Some(std::mem::transmute::<*const c_void, SetWindowCompositionAttributeFn>(p))
            }
        })
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum BackdropResult {
        Win11System,
        Win10Blur,
        Disabled,
    }

    /// Applies system backdrop explicitly with clear Win11 vs Win10 feedback so callers
    /// can apply a matching rounded window region on Win10 blur while keeping DWM
    /// per-pixel alpha corners completely transparent when blur is disabled.
    pub fn apply_backdrop_mode(hwnd: HWND, enabled: bool, dark: bool, alpha: u8) -> BackdropResult {
        if hwnd == 0 {
            return BackdropResult::Disabled;
        }
        const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
        const DWMSBT_NONE: u32 = 1;
        const DWMSBT_TRANSIENTWINDOW: u32 = 3;
        let mut win11_backdrop_ok = false;
        if let Some(dwm) = dwm_set_attr_fn() {
            unsafe {
                let dark_val: u32 = if dark { 1 } else { 0 };
                let _ = dwm(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&dark_val as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                let corner: u32 = if enabled { DWMWCP_ROUND } else { 1 /* DWMWCP_DONOTROUND */ };
                let _ = dwm(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&corner as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                let backdrop: u32 = if enabled { DWMSBT_TRANSIENTWINDOW } else { DWMSBT_NONE };
                let hr = dwm(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&backdrop as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                win11_backdrop_ok = hr == 0;
            }
        }
        if win11_backdrop_ok {
            if let Some(set_wca) = set_window_composition_attribute_fn() {
                let mut policy = AccentPolicy {
                    accent_state: 0,
                    accent_flags: 0,
                    gradient_color: 0,
                    animation_id: 0,
                };
                let mut data = WindowCompositionAttribData {
                    attrib: 19,
                    pv_data: (&mut policy as *mut AccentPolicy).cast(),
                    cb_data: size_of::<AccentPolicy>(),
                };
                unsafe {
                    let _ = set_wca(hwnd, &mut data);
                }
            }
            return if enabled {
                BackdropResult::Win11System
            } else {
                BackdropResult::Disabled
            };
        }
        let Some(set_wca) = set_window_composition_attribute_fn() else {
            return BackdropResult::Disabled;
        };
        let (r, g, b) = if dark { (20u32, 20u32, 23u32) } else { (246u32, 247u32, 249u32) };
        let abgr = ((alpha as u32) << 24) | (b << 16) | (g << 8) | r;
        let mut policy = if enabled {
            AccentPolicy {
                accent_state: 3, // ACCENT_ENABLE_BLURBEHIND (zero drag-lag on Win10)
                accent_flags: 0,
                gradient_color: abgr,
                animation_id: 0,
            }
        } else {
            AccentPolicy {
                accent_state: 0, // ACCENT_DISABLED
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            }
        };
        let mut data = WindowCompositionAttribData {
            attrib: 19, // WCA_ACCENT_POLICY
            pv_data: (&mut policy as *mut AccentPolicy).cast(),
            cb_data: size_of::<AccentPolicy>(),
        };
        let ok = unsafe { set_wca(hwnd, &mut data) != 0 };
        if enabled && ok {
            BackdropResult::Win10Blur
        } else {
            BackdropResult::Disabled
        }
    }

    pub fn apply_acrylic_backdrop(hwnd: HWND, enabled: bool, dark: bool, alpha: u8) -> bool {
        apply_backdrop_mode(hwnd, enabled, dark, alpha) != BackdropResult::Disabled
    }

    /// Applies Windows DarkMode_Explorer or Explorer theme to native scrollbars/lists/combos.
    pub fn apply_explorer_theme(hwnd: HWND, palette: UiThemePalette) {
        if hwnd == 0 {
            return;
        }
        if let Some(set_theme) = set_window_theme_fn() {
            let name = if palette.high_contrast {
                wide("")
            } else if palette.dark {
                wide("DarkMode_Explorer")
            } else {
                wide("Explorer")
            };
            unsafe {
                let _ = set_theme(hwnd, name.as_ptr(), null());
            }
        }
    }

    /// Removes legacy 1995 3D sunken `WS_EX_CLIENTEDGE` border and replaces it with a crisp flat 1px border.
    pub fn flatten_control_border(hwnd: HWND) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if ex & WS_EX_CLIENTEDGE != 0 {
                SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_CLIENTEDGE) as i32);
                let st = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                SetWindowLongW(hwnd, GWL_STYLE, (st | WS_BORDER) as i32);
                SetWindowPos(
                    hwnd,
                    0,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ControlKind {
        Button(ButtonVariant),
        PushRadio,
        Checkbox,
        GroupBox,
    }

    struct ControlSkin {
        orig_proc: isize,
        kind: ControlKind,
        tokens: UiTokens,
        parent_surface: u32,
        hovered: bool,
        pressed: bool,
    }

    fn window_text(hwnd: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..(got.max(0) as usize)])
        }
    }

    fn strip_mnemonic(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '&' {
                if chars.peek() == Some(&'&') {
                    chars.next();
                    out.push('&');
                }
                continue;
            }
            out.push(ch);
        }
        out
    }

    fn control_scale(hwnd: HWND) -> f32 {
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        (dpi.max(96) as f32) / 96.0
    }

    unsafe fn paint_button(hwnd: HWND, hdc: isize, skin: &ControlSkin) {
        let mut r: RECT = zeroed();
        GetClientRect(hwnd, &mut r);
        let w = (r.right - r.left).max(1);
        let h = (r.bottom - r.top).max(1);
        let scale = control_scale(hwnd);
        let disabled = (GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_DISABLED) != 0;
        let focused = GetFocus() == hwnd;
        let raw_text = window_text(hwnd);
        let display_text = strip_mnemonic(&raw_text);
        let tokens = &skin.tokens;

        let is_on_toggle = display_text.ends_with("：开")
            || display_text.ends_with("：開")
            || display_text.ends_with(": On");
        let is_off_toggle = display_text.ends_with("：关")
            || display_text.ends_with("：關")
            || display_text.ends_with(": Off");
        let has_toggle_dot = is_on_toggle || is_off_toggle;

        let variant = match skin.kind {
            ControlKind::Button(v) => v,
            ControlKind::PushRadio => {
                let checked = SendMessageW(hwnd, BM_GETCHECK, 0, 0) as usize == BST_CHECKED;
                if checked {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                }
            }
            _ => ButtonVariant::Secondary,
        };

        let mut buf = PixelBuffer::new(w, h, skin.parent_surface);
        let radius = (8.5 * scale).min(h as f32 * 0.48);
        let pad = (1.5 * scale).max(1.0);
        let bx = pad;
        let by = pad;
        let bw = (w as f32 - pad * 2.0).max(2.0);
        let bh = (h as f32 - pad * 2.0).max(2.0);

        let (fill, border_col, text_col) = if disabled {
            (
                blend_color(skin.parent_surface, tokens.control, 0.55),
                tokens.border,
                tokens.muted,
            )
        } else {
            match variant {
                ButtonVariant::Primary => {
                    let fill = if skin.pressed {
                        tokens.accent_pressed
                    } else if skin.hovered {
                        tokens.accent_hover
                    } else {
                        tokens.accent
                    };
                    (fill, fill, tokens.accent_ink)
                }
                ButtonVariant::Tonal => {
                    let fill = if skin.pressed {
                        blend_color(tokens.accent_soft, tokens.accent, 0.25)
                    } else if skin.hovered {
                        blend_color(tokens.accent_soft, tokens.accent, 0.14)
                    } else {
                        tokens.accent_soft
                    };
                    let border = blend_color(tokens.accent, tokens.border, 0.45);
                    let ink = if tokens.dark {
                        tokens.foreground
                    } else {
                        tokens.accent_pressed
                    };
                    (fill, border, ink)
                }
                ButtonVariant::Danger => {
                    let fill = if skin.pressed {
                        blend_color(tokens.danger, rgb(0, 0, 0), 0.2)
                    } else if skin.hovered {
                        blend_color(tokens.danger, rgb(255, 255, 255), 0.1)
                    } else {
                        tokens.danger
                    };
                    (fill, fill, tokens.accent_ink)
                }
                ButtonVariant::Secondary => {
                    let fill = if skin.pressed {
                        tokens.control_pressed
                    } else if skin.hovered {
                        tokens.control_hover
                    } else {
                        tokens.control
                    };
                    let border = if skin.hovered {
                        tokens.border_strong
                    } else {
                        tokens.border
                    };
                    (fill, border, tokens.foreground)
                }
            }
        };

        let border_w = if focused {
            (2.0 * scale).max(2.0)
        } else if tokens.high_contrast {
            2.0
        } else {
            1.0
        };
        let final_border = if focused { tokens.accent } else { border_col };
        buf.round_rect(
            bx,
            by,
            bw,
            bh,
            radius,
            Some((fill, 1.0)),
            Some((final_border, 1.0, border_w)),
        );

        // Optional status dot on tonal toggle buttons (e.g. 音乐门控：开/关)
        let mut text_left_pad = (10.0 * scale).round() as i32;
        if matches!(variant, ButtonVariant::Tonal) && has_toggle_dot && !disabled {
            let dot_r = (3.4 * scale).max(2.5);
            let dot_x = bx + (13.0 * scale);
            let dot_y = by + bh * 0.5;
            let dot_col = if is_on_toggle {
                tokens.success
            } else {
                tokens.muted
            };
            buf.circle(dot_x, dot_y, dot_r, dot_col, 1.0);
            text_left_pad = (22.0 * scale).round() as i32;
        }

        present_buffer(hdc, 0, 0, &buf, |mem| {
            let font = SendMessageW(hwnd, WM_GETFONT, 0, 0);
            let use_font = if font != 0 {
                font
            } else {
                GetStockObject(DEFAULT_GUI_FONT)
            };
            let old = SelectObject(mem, use_font);
            SetTextColor(mem, text_col);
            let mut tr = RECT {
                left: text_left_pad,
                top: 0,
                right: (w - (8.0 * scale).round() as i32).max(text_left_pad + 4),
                bottom: h,
            };
            let wtext = wide(&display_text);
            let align = if matches!(variant, ButtonVariant::Tonal) {
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_HIDEPREFIX
            } else {
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_HIDEPREFIX
            };
            DrawTextW(mem, wtext.as_ptr(), -1, &mut tr, align);
            SelectObject(mem, old);
        });
    }

    unsafe fn paint_checkbox(hwnd: HWND, hdc: isize, skin: &ControlSkin) {
        let mut r: RECT = zeroed();
        GetClientRect(hwnd, &mut r);
        let w = (r.right - r.left).max(1);
        let h = (r.bottom - r.top).max(1);
        let scale = control_scale(hwnd);
        let disabled = (GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_DISABLED) != 0;
        let checked = SendMessageW(hwnd, BM_GETCHECK, 0, 0) as usize == BST_CHECKED;
        let focused = GetFocus() == hwnd;
        let display_text = strip_mnemonic(&window_text(hwnd));
        let tokens = &skin.tokens;

        let mut buf = PixelBuffer::new(w, h, skin.parent_surface);
        let sw_w = (36.0 * scale).min(w as f32 * 0.4);
        let sw_h = (20.0 * scale).min((h as f32 - 4.0).max(12.0));
        let sw_x = (2.0 * scale).max(1.0);
        let sw_y = (h as f32 - sw_h) * 0.5;

        if focused {
            buf.round_rect(
                0.5,
                0.5,
                w as f32 - 1.0,
                h as f32 - 1.0,
                6.0 * scale,
                None,
                Some((tokens.accent, 0.85, 1.5)),
            );
        }
        buf.toggle_switch(
            sw_x,
            sw_y,
            sw_w,
            sw_h,
            checked,
            skin.hovered,
            disabled,
            tokens,
        );

        present_buffer(hdc, 0, 0, &buf, |mem| {
            let font = SendMessageW(hwnd, WM_GETFONT, 0, 0);
            let use_font = if font != 0 {
                font
            } else {
                GetStockObject(DEFAULT_GUI_FONT)
            };
            let old = SelectObject(mem, use_font);
            SetTextColor(
                mem,
                if disabled {
                    tokens.muted
                } else {
                    tokens.foreground
                },
            );
            let text_x = (sw_x + sw_w + 10.0 * scale).round() as i32;
            let mut tr = RECT {
                left: text_x,
                top: 0,
                right: (w - 2).max(text_x + 4),
                bottom: h,
            };
            let wtext = wide(&display_text);
            DrawTextW(
                mem,
                wtext.as_ptr(),
                -1,
                &mut tr,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(mem, old);
        });
    }

    unsafe fn paint_groupbox(hwnd: HWND, hdc: isize, skin: &ControlSkin) {
        let mut r: RECT = zeroed();
        GetClientRect(hwnd, &mut r);
        let w = (r.right - r.left).max(1);
        let h = (r.bottom - r.top).max(1);
        let scale = control_scale(hwnd);
        let display_text = strip_mnemonic(&window_text(hwnd));
        let tokens = &skin.tokens;

        let mut buf = PixelBuffer::new(w, h, tokens.canvas);
        let inset = (2.0 * scale).max(1.0);
        let radius = 12.0 * scale;
        buf.draw_card(
            inset,
            inset,
            (w as f32 - inset * 2.0).max(4.0),
            (h as f32 - inset * 2.0).max(4.0),
            radius,
            tokens,
        );
        // Subtle accent pill bar beside the section heading
        let pill_x = inset + 14.0 * scale;
        let pill_y = inset + 12.0 * scale;
        buf.round_rect(
            pill_x,
            pill_y,
            3.5 * scale,
            14.0 * scale,
            2.0 * scale,
            Some((tokens.accent, 1.0)),
            None,
        );

        present_buffer(hdc, 0, 0, &buf, |mem| {
            let font = SendMessageW(hwnd, WM_GETFONT, 0, 0);
            let use_font = if font != 0 {
                font
            } else {
                GetStockObject(DEFAULT_GUI_FONT)
            };
            let old = SelectObject(mem, use_font);
            SetTextColor(mem, tokens.foreground);
            let mut tr = RECT {
                left: (pill_x + 10.0 * scale).round() as i32,
                top: (inset + 8.0 * scale).round() as i32,
                right: (w - (14.0 * scale).round() as i32).max(40),
                bottom: (inset + 30.0 * scale).round() as i32,
            };
            let wtext = wide(&display_text);
            DrawTextW(
                mem,
                wtext.as_ptr(),
                -1,
                &mut tr,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(mem, old);
        });
    }

    unsafe extern "system" fn control_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetPropW(hwnd, skin_prop_wide().as_ptr()) as *mut ControlSkin;
        if ptr.is_null() {
            return 0;
        }
        let orig = (*ptr).orig_proc;
        match msg {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                if hdc != 0 {
                    match (*ptr).kind {
                        ControlKind::Button(_) | ControlKind::PushRadio => {
                            paint_button(hwnd, hdc, &*ptr)
                        }
                        ControlKind::Checkbox => paint_checkbox(hwnd, hdc, &*ptr),
                        ControlKind::GroupBox => paint_groupbox(hwnd, hdc, &*ptr),
                    }
                }
                EndPaint(hwnd, &ps);
                return 0;
            }
            WM_MOUSEMOVE => {
                if !(*ptr).hovered && !matches!((*ptr).kind, ControlKind::GroupBox) {
                    (*ptr).hovered = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cb_size: size_of::<TRACKMOUSEEVENT>() as u32,
                        dw_flags: TME_LEAVE,
                        hwnd_track: hwnd,
                        dw_hover_time: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            WM_MOUSELEAVE => {
                if (*ptr).hovered {
                    (*ptr).hovered = false;
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            WM_LBUTTONDOWN => {
                if !matches!((*ptr).kind, ControlKind::GroupBox) {
                    (*ptr).pressed = true;
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                if (*ptr).pressed {
                    (*ptr).pressed = false;
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | WM_SETTEXT | WM_SETFONT | BM_SETCHECK
            | BM_SETSTATE => {
                let res = CallWindowProcW(orig, hwnd, msg, wparam, lparam);
                InvalidateRect(hwnd, null(), 0);
                return res;
            }
            WM_NCDESTROY | WM_DESTROY => {
                if msg == WM_NCDESTROY {
                    RemovePropW(hwnd, skin_prop_wide().as_ptr());
                    SetWindowLongPtrW(hwnd, GWLP_WNDPROC, orig);
                    let _ = Box::from_raw(ptr);
                    return CallWindowProcW(orig, hwnd, msg, wparam, lparam);
                }
            }
            _ => {}
        }
        CallWindowProcW(orig, hwnd, msg, wparam, lparam)
    }

    /// Configuration for `skin_window_controls`.
    pub struct SkinOptions<'a> {
        pub primary_ids: &'a [i32],
        pub tonal_ids: &'a [i32],
        pub danger_ids: &'a [i32],
        /// Surface COLORREF painted behind buttons/checkboxes (defaults to `tokens.canvas` when `None`).
        pub control_bg: Option<u32>,
        /// Optional specific control IDs sitting inside a card surface (uses `tokens.card` behind them).
        pub card_child_ids: &'a [i32],
    }

    impl Default for SkinOptions<'_> {
        fn default() -> Self {
            Self {
                primary_ids: &[],
                tonal_ids: &[],
                danger_ids: &[],
                control_bg: None,
                card_child_ids: &[],
            }
        }
    }

    struct EnumCtx<'a> {
        parent: HWND,
        palette: UiThemePalette,
        tokens: UiTokens,
        opts: &'a SkinOptions<'a>,
    }

    unsafe extern "system" fn enum_skin_child(child: HWND, lparam: LPARAM) -> i32 {
        let ctx = &*(lparam as *const EnumCtx);
        if GetParent(child) != ctx.parent {
            return 1;
        }
        let mut cls_buf = [0u16; 64];
        let len = GetClassNameW(child, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
        let cls = String::from_utf16_lossy(&cls_buf[..(len.max(0) as usize)]);
        let id = GetDlgCtrlID(child);

        if cls.eq_ignore_ascii_case("BUTTON") {
            let style = GetWindowLongW(child, GWL_STYLE) as u32;
            let kind_bits = style & BS_TYPEMASK;
            if kind_bits == BS_OWNERDRAW {
                return 1;
            }
            let kind = match kind_bits {
                BS_GROUPBOX => {
                    let next_style = style | WS_CLIPSIBLINGS;
                    if next_style != style {
                        SetWindowLongW(child, GWL_STYLE, next_style as i32);
                    }
                    SetWindowPos(
                        child,
                        HWND_BOTTOM,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    ControlKind::GroupBox
                }
                BS_CHECKBOX | BS_AUTOCHECKBOX => ControlKind::Checkbox,
                BS_RADIOBUTTON | BS_AUTORADIOBUTTON if (style & BS_PUSHLIKE) != 0 => {
                    ControlKind::PushRadio
                }
                BS_PUSHBUTTON | BS_DEFPUSHBUTTON => {
                    let variant = if ctx.opts.primary_ids.contains(&id)
                        || kind_bits == BS_DEFPUSHBUTTON
                    {
                        ButtonVariant::Primary
                    } else if ctx.opts.danger_ids.contains(&id) {
                        ButtonVariant::Danger
                    } else if ctx.opts.tonal_ids.contains(&id) {
                        ButtonVariant::Tonal
                    } else {
                        ButtonVariant::Secondary
                    };
                    ControlKind::Button(variant)
                }
                _ => return 1,
            };

            let parent_surface = if ctx.opts.card_child_ids.contains(&id) {
                ctx.tokens.card
            } else {
                ctx.opts.control_bg.unwrap_or(ctx.tokens.canvas)
            };

            let existing = GetPropW(child, skin_prop_wide().as_ptr()) as *mut ControlSkin;
            if !existing.is_null() {
                (*existing).kind = kind;
                (*existing).tokens = ctx.tokens;
                (*existing).parent_surface = parent_surface;
                InvalidateRect(child, null(), 0);
                return 1;
            }

            let proc_addr = control_subclass_proc as *const () as isize;
            let orig = GetWindowLongPtrW(child, GWLP_WNDPROC);
            if orig == 0 || orig == proc_addr {
                return 1;
            }
            let boxed = Box::new(ControlSkin {
                orig_proc: orig,
                kind,
                tokens: ctx.tokens,
                parent_surface,
                hovered: false,
                pressed: false,
            });
            let raw = Box::into_raw(boxed);
            if SetPropW(child, skin_prop_wide().as_ptr(), raw as isize) != 0 {
                SetWindowLongPtrW(child, GWLP_WNDPROC, proc_addr);
                InvalidateRect(child, null(), 0);
            } else {
                let _ = Box::from_raw(raw);
            }
        } else if cls.eq_ignore_ascii_case("EDIT")
            || cls.eq_ignore_ascii_case("LISTBOX")
            || cls.eq_ignore_ascii_case("COMBOBOX")
            || cls.eq_ignore_ascii_case("SysListView32")
        {
            apply_explorer_theme(child, ctx.palette);
            flatten_control_border(child);
        }
        1
    }

    /// Skins the top-level window chrome and all standard child controls (`BUTTON`, `CHECKBOX`,
    /// `GROUPBOX`, `EDIT`, `LISTBOX`, `COMBOBOX`) with the Lume-inspired native visual theme.
    /// Safe to call repeatedly when preferences/theme change live.
    pub fn skin_window(hwnd: HWND, palette: UiThemePalette, opts: &SkinOptions) {
        if hwnd == 0 {
            return;
        }
        apply_window_chrome(hwnd, palette);
        apply_explorer_theme(hwnd, palette);
        let ctx = EnumCtx {
            parent: hwnd,
            palette,
            tokens: UiTokens::from_palette(palette),
            opts,
        };
        unsafe {
            EnumChildWindows(hwnd, enum_skin_child, (&ctx as *const EnumCtx) as LPARAM);
            RedrawWindow(hwnd, null(), 0, 0x0001 | 0x0004 | 0x0080);
        }
    }
}

#[cfg(windows)]
pub use win::{
    apply_acrylic_backdrop, apply_backdrop_mode, apply_explorer_theme, apply_window_chrome,
    flatten_control_border, present_buffer, skin_window, BackdropResult, SkinOptions,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Theme;

    #[test]
    fn tokens_derive_distinct_dark_light_and_high_contrast_palettes() {
        let dark = UiTokens::from_palette(UiThemePalette::from_inputs(
            Theme::Dark,
            false,
            0x00FF_FFFF,
            0x0000_0000,
            rgb(10, 132, 255),
            false,
        ));
        let light = UiTokens::from_palette(UiThemePalette::from_inputs(
            Theme::Light,
            false,
            0x0000_0000,
            0x00FF_FFFF,
            rgb(10, 132, 255),
            true,
        ));
        let hc = UiTokens::from_palette(UiThemePalette::from_inputs(
            Theme::Light,
            true,
            rgb(0, 0, 0),
            rgb(255, 255, 0),
            rgb(0, 255, 255),
            false,
        ));
        assert!(dark.dark && !dark.high_contrast && dark.canvas != dark.card);
        assert!(!light.dark && !light.high_contrast && light.canvas != light.card);
        assert!(hc.high_contrast && hc.canvas == rgb(0, 0, 0) && hc.foreground == rgb(255, 255, 0));
    }

    #[test]
    fn pixel_buffer_draws_card_progress_and_sparkline_without_panicking() {
        let tokens = UiTokens::from_palette(UiThemePalette::from_inputs(
            Theme::Dark,
            false,
            0,
            0x00FF_FFFF,
            rgb(10, 132, 255),
            true,
        ));
        let mut buf = PixelBuffer::new(240, 120, tokens.canvas);
        let before = buf.pixels.clone();
        buf.draw_card(10.0, 10.0, 220.0, 100.0, 12.0, &tokens);
        buf.progress_bar(24.0, 44.0, 180.0, 8.0, 0.65, tokens.accent, &tokens);
        buf.sparkline(
            24.0,
            62.0,
            180.0,
            34.0,
            &[0.1, 0.35, 0.25, 0.7, 0.55, 0.85, 0.6],
            tokens.success,
            true,
        );
        buf.toggle_switch(180.0, 16.0, 36.0, 20.0, true, false, false, &tokens);
        assert_ne!(buf.pixels, before);
    }
}
