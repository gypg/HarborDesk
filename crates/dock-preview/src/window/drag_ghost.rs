//! Floating Direct2D + DirectWrite translucent glass preview badge that tracks the cursor
//! while reordering pinned items or dragging a middle-segment running app to pin onto Dock.

use super::wide;
use crate::pin_art::{PinArt, SIDE};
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
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const GHOST_CLASS: &str = "HarborDesk.DragGhost.v1";
const PAD: f32 = 12.0;
const CARD_W: f32 = 178.0;
const CARD_H: f32 = 58.0;
const CARD_R: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GhostState {
    PinReady,
    PinHint,
    PinFull,
    ReorderReady,
    MovePinned,
    RemoveHint,
    RemoveReady,
    Cancel,
}

impl GhostState {
    fn badge(self) -> (&'static str, u32, u32) {
        match self {
            Self::PinReady => ("+ 固定到 Dock", 0x10B981, 0x6EE7B7),
            Self::PinHint => ("拖到左侧固定", 0x64748B, 0xCBD5E1),
            Self::PinFull => ("已满 · 右键设置", 0xB45309, 0xFCD34D),
            Self::ReorderReady => ("松开放到此处", 0x0EA5E9, 0x7DD3FC),
            Self::MovePinned => ("换位 · 保持固定", 0x0EA5E9, 0x7DD3FC),
            Self::RemoveHint => ("继续拖出可取消固定", 0x64748B, 0xCBD5E1),
            Self::RemoveReady => ("× 松开取消固定", 0xEF4444, 0xFCA5A5),
            Self::Cancel => ("松开取消操作", 0x64748B, 0xCBD5E1),
        }
    }
}

struct GhostRenderer {
    _d2d: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    fmt_title: IDWriteTextFormat,
    fmt_badge: IDWriteTextFormat,
}

impl GhostRenderer {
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

        let fmt_title = make_fmt(12.5, 600)?;
        let fmt_badge = make_fmt(10.5, 600)?;
        Ok(Self {
            _d2d: d2d,
            rt,
            brush,
            write,
            fmt_title,
            fmt_badge,
        })
    }

    unsafe fn paint(
        &self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        scale: f32,
        dark: bool,
        title: &str,
        art: Option<&PinArt>,
        state: GhostState,
    ) {
        let total_w = ((CARD_W + PAD * 2.0) * scale).ceil().max(4.0) as i32;
        let total_h = ((CARD_H + PAD * 2.0) * scale).ceil().max(4.0) as i32;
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
            self.draw_card(dark, title, art, state);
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
                    SourceConstantAlpha: 242,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(hwnd, 0, &dst, &sz, mem_dc, &src, 0, &blend, ULW_ALPHA);
            }
        }
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
    }

    unsafe fn draw_card(&self, dark: bool, title: &str, art: Option<&PinArt>, state: GhostState) {
        let x = PAD;
        let y = PAD;
        let (badge_text, badge_bg, badge_fg) = state.badge();

        // Soft multi-layer shadow
        let shadow_col = if state == GhostState::RemoveReady { 0x7F1D1D } else { 0x000000 };
        for (spread, dy, alpha) in [(8.0, 5.0, 0.06), (4.5, 3.0, 0.11), (1.8, 1.5, 0.16)] {
            self.brush.SetColor(&rgba(shadow_col, if dark { alpha } else { alpha * 0.72 }));
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(
                        x - spread,
                        y + dy - spread * 0.4,
                        x + CARD_W + spread,
                        y + CARD_H + dy + spread * 0.6,
                    ),
                    radiusX: CARD_R + spread * 0.4,
                    radiusY: CARD_R + spread * 0.4,
                },
                &self.brush,
            );
        }

        // Frosted glass body + top highlight + accent-tinted hairline border
        let card_rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(x, y, x + CARD_W, y + CARD_H),
            radiusX: CARD_R,
            radiusY: CARD_R,
        };
        let (body_col, body_a, top_hi_col, top_hi_a, tile_bg, tile_a, title_col, badge_text_col) =
            if dark {
                (0x0F131Cu32, 0.94f32, 0xE8F1FFu32, 0.085f32, 0xFFFFFFu32, 0.07f32, 0xF8FAFCu32, badge_fg)
            } else {
                (0xF8FAFCu32, 0.95f32, 0xFFFFFFu32, 0.75f32, 0x0F172Au32, 0.055f32, 0x0F172Au32, badge_bg)
            };
        self.brush.SetColor(&rgba(body_col, body_a));
        self.rt.FillRoundedRectangle(&card_rr, &self.brush);

        if let Ok(stops) = self.rt.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(top_hi_col, top_hi_a),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.5,
                    color: rgba(0xCBD5E1, 0.02),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(body_col, 0.0),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) {
            let lg = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: x, Y: y },
                endPoint: Vector2 {
                    X: x,
                    Y: y + CARD_H,
                },
            };
            if let Ok(grad) = self.rt.CreateLinearGradientBrush(&lg, None, &stops) {
                self.rt.FillRoundedRectangle(&card_rr, &grad);
            }
        }

        self.brush.SetColor(&rgba(
            badge_bg,
            if state == GhostState::RemoveReady { 0.72 } else { 0.52 },
        ));
        self.rt.DrawRoundedRectangle(&card_rr, &self.brush, 1.15, None);

        // Icon tile on left (38x38 DIP)
        let ix = x + 10.0;
        let iy = y + 10.0;
        let isz = 38.0;
        self.brush.SetColor(&rgba(tile_bg, tile_a));
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: d2d_rect(ix, iy, ix + isz, iy + isz),
                radiusX: 10.0,
                radiusY: 10.0,
            },
            &self.brush,
        );
        let mut drew_bitmap = false;
        if let Some(pin) = art {
            let pixels = pin.pixels();
            if pixels.len() >= SIDE * SIDE {
                let props = D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                };
                let size = D2D_SIZE_U {
                    width: SIDE as u32,
                    height: SIDE as u32,
                };
                if let Ok(bmp) = self.rt.CreateBitmap(
                    size,
                    Some(pixels.as_ptr().cast()),
                    (SIDE * 4) as u32,
                    &props,
                ) {
                    let dst = d2d_rect(ix + 3.0, iy + 3.0, ix + isz - 3.0, iy + isz - 3.0);
                    self.rt.DrawBitmap(
                        &bmp,
                        Some(&dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                    drew_bitmap = true;
                }
            }
        }
        if !drew_bitmap {
            let monogram: String = title.chars().take(1).collect();
            self.brush.SetColor(&rgba(badge_bg, 0.28));
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(ix + 2.0, iy + 2.0, ix + isz - 2.0, iy + isz - 2.0),
                    radiusX: 8.5,
                    radiusY: 8.5,
                },
                &self.brush,
            );
            self.draw_text(
                if monogram.is_empty() { "•" } else { &monogram },
                &self.fmt_title,
                ix + 12.0,
                iy,
                isz - 12.0,
                isz,
                0xF8FAFC,
                0.96,
            );
        }

        // Title + status pill
        let tx = ix + isz + 10.0;
        let tw = (CARD_W - (tx - x) - 10.0).max(40.0);
        self.draw_text(
            title,
            &self.fmt_title,
            tx,
            y + 9.0,
            tw,
            20.0,
            title_col,
            0.98,
        );

        let pill_y = y + 31.0;
        let pill_h = 18.0;
        self.brush.SetColor(&rgba(badge_bg, if dark { 0.22 } else { 0.14 }));
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: d2d_rect(tx, pill_y, tx + tw, pill_y + pill_h),
                radiusX: 9.0,
                radiusY: 9.0,
            },
            &self.brush,
        );
        self.draw_text(
            badge_text,
            &self.fmt_badge,
            tx + 7.0,
            pill_y,
            tw - 14.0,
            pill_h,
            badge_text_col,
            0.96,
        );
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

struct GhostWindow {
    hwnd: HWND,
    renderer: GhostRenderer,
    scale: f32,
    dark: bool,
    smooth_x: f32,
    smooth_y: f32,
    last_title: String,
    last_art_gen: Option<u64>,
    last_state: Option<GhostState>,
}

thread_local! {
    static GHOST: RefCell<Option<GhostWindow>> = const { RefCell::new(None) };
}

unsafe extern "system" fn ghost_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_ERASEBKGND => 1,
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

pub(super) unsafe fn show_or_move(
    owner: HWND,
    client_pt: [i32; 2],
    title: &str,
    art: Option<&PinArt>,
    state: GhostState,
) {
    let mut pt = POINT {
        x: client_pt[0],
        y: client_pt[1],
    };
    if ClientToScreen(owner, &mut pt) == 0 {
        let _ = GetCursorPos(&mut pt);
    }
    let dpi = GetDpiForWindow(owner).max(96);
    let scale = dpi as f32 / 96.0;
    let total_w = ((CARD_W + PAD * 2.0) * scale).ceil() as i32;
    let total_h = ((CARD_H + PAD * 2.0) * scale).ceil() as i32;
    let sx = pt.x - total_w / 2;
    let sy = pt.y - total_h + (PAD * scale * 0.4).round() as i32 - (10.0 * scale).round() as i32;

    let theme_id = harbor_studio::bridge::load_studio_theme_id();
    let dark = harbor_studio::bridge::find_studio_theme(&theme_id).dark;

    GHOST.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let need_create = borrow
            .as_ref()
            .is_none_or(|g| g.hwnd == 0 || IsWindow(g.hwnd) == 0);
        if need_create {
            let Ok(renderer) = GhostRenderer::new() else {
                return;
            };
            let module = GetModuleHandleW(null());
            let cls_name = wide(GHOST_CLASS);
            let cls = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(ghost_proc),
                hInstance: module,
                hCursor: LoadCursorW(0, IDC_ARROW),
                hbrBackground: 0,
                lpszClassName: cls_name.as_ptr(),
                ..zeroed()
            };
            let _ = RegisterClassW(&cls);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE,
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
                return;
            }
            *borrow = Some(GhostWindow {
                hwnd,
                renderer,
                scale,
                dark,
                smooth_x: sx as f32,
                smooth_y: sy as f32,
                last_title: String::new(),
                last_art_gen: None,
                last_state: None,
            });
        }
        let Some(ghost) = borrow.as_mut() else {
            return;
        };
        // Smooth cursor-lag damping for crisp floating drag feel
        let dx = sx as f32 - ghost.smooth_x;
        let dy = sy as f32 - ghost.smooth_y;
        if dx.abs() > 160.0 || dy.abs() > 160.0 {
            ghost.smooth_x = sx as f32;
            ghost.smooth_y = sy as f32;
        } else {
            ghost.smooth_x += dx * 0.58;
            ghost.smooth_y += dy * 0.58;
        }
        let draw_x = ghost.smooth_x.round() as i32;
        let draw_y = ghost.smooth_y.round() as i32;
        let art_gen = art.map(PinArt::generation);
        let dirty = ghost.last_title != title
            || ghost.last_art_gen != art_gen
            || ghost.last_state != Some(state)
            || ghost.dark != dark
            || (ghost.scale - scale).abs() > 0.01;
        if dirty {
            ghost.scale = scale;
            ghost.dark = dark;
            ghost.last_title = title.to_owned();
            ghost.last_art_gen = art_gen;
            ghost.last_state = Some(state);
            ghost.renderer.paint(ghost.hwnd, draw_x, draw_y, scale, dark, title, art, state);
            ShowWindow(ghost.hwnd, SW_SHOWNOACTIVATE);
        } else {
            SetWindowPos(
                ghost.hwnd,
                HWND_TOPMOST,
                draw_x,
                draw_y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    });
}

pub(super) unsafe fn hide() {
    GHOST.with(|slot| {
        if let Some(ghost) = slot.borrow_mut().take() {
            if ghost.hwnd != 0 && IsWindow(ghost.hwnd) != 0 {
                DestroyWindow(ghost.hwnd);
            }
        }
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
