//! Offscreen Direct2D/Direct3D11 renderer presented via UpdateLayeredWindow (edge Dock)
//! or GDI BitBlt (windowed preview). No HWND DXGI SwapChain is created, preventing
//! 1-bit SetWindowRgn jaggies and preventing third-party game overlay hooks (e.g. GamePP).
mod artwork;
mod paint;
use crate::{
    chrome::{Chrome, View},
    render::{backdrop, wh, Backdrop},
};
use harbor_dock_optics::{Mode, Optics};
use paint::Painter;
use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows::{
    core::{Interface, Result as WinResult},
    Win32::{
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
};
use windows_sys::Win32::{
    Foundation::{POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA},
};

fn fail(e: windows::core::Error) -> String {
    format!("图形设备：{e}")
}
fn props(alpha: D2D1_ALPHA_MODE, opts: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: alpha,
        },
        dpiX: 96.,
        dpiY: 96.,
        bitmapOptions: opts,
        ..Default::default()
    }
}
pub(super) unsafe fn bitmap(
    ctx: &ID2D1DeviceContext,
    data: &[u32],
    w: usize,
    h: usize,
) -> WinResult<ID2D1Bitmap1> {
    ctx.CreateBitmap(
        D2D_SIZE_U {
            width: w as u32,
            height: h as u32,
        },
        Some(data.as_ptr().cast()),
        (4 * w) as u32,
        &props(D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BITMAP_OPTIONS_NONE),
    )
}
struct Back {
    dpi: u32,
    which: Backdrop,
    bg: ID2D1Bitmap1,
    material: ID2D1Bitmap1,
    material_key: Option<([i32; 4], Mode)>,
}

struct LayeredDib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: u32,
    h: u32,
}

impl LayeredDib {
    unsafe fn new(w: u32, h: u32) -> Result<Self, String> {
        let dc = CreateCompatibleDC(0);
        if dc == 0 {
            return Err("创建离屏绘制 DC 失败".into());
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w as i32;
        bmi.bmiHeader.biHeight = -(h as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut raw: *mut c_void = null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut raw, 0, 0);
        if bmp == 0 || raw.is_null() {
            if bmp != 0 {
                DeleteObject(bmp);
            }
            DeleteDC(dc);
            return Err("创建 32-bit DIB 分层画布失败".into());
        }
        let old = SelectObject(dc, bmp);
        Ok(Self {
            dc,
            bmp,
            old,
            bits: raw.cast(),
            w,
            h,
        })
    }
}

impl Drop for LayeredDib {
    fn drop(&mut self) {
        unsafe {
            if self.dc != 0 {
                if self.old != 0 {
                    SelectObject(self.dc, self.old);
                }
                DeleteDC(self.dc);
            }
            if self.bmp != 0 {
                DeleteObject(self.bmp);
            }
        }
    }
}

struct Wallpaper {
    fingerprint: u64,
    bounds: [i32; 8],
    bitmap: ID2D1Bitmap1,
    brush: Option<ID2D1BitmapBrush1>,
}

pub struct Live {
    hwnd: isize,
    optics: Optics,
    painter: Painter,
    target_tex: Option<ID3D11Texture2D>,
    staging_tex: Option<ID3D11Texture2D>,
    dib: Option<LayeredDib>,
    size: [u32; 2],
    bg: Option<Back>,
    wallpaper: Option<Wallpaper>,
}
impl Live {
    pub fn new(hwnd: isize) -> Result<Self, String> {
        let optics = Optics::new()?;
        unsafe { Self::create(optics, hwnd).map_err(fail) }
    }
    unsafe fn create(optics: Optics, hwnd: isize) -> WinResult<Self> {
        let dx: IDXGIDevice1 = optics.device().cast()?;
        let fac: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let ctx = fac
            .CreateDevice(&dx)?
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let painter = Painter::new(ctx)?;
        Ok(Self {
            hwnd,
            optics,
            painter,
            target_tex: None,
            staging_tex: None,
            dib: None,
            size: [0, 0],
            bg: None,
            wallpaper: None,
        })
    }
    unsafe fn resize(&mut self, size: [u32; 2]) -> Result<(), String> {
        if self.size != size {
            let ctx = &self.painter.ctx;
            ctx.SetTarget(None);
            self.target_tex = None;
            self.staging_tex = None;
            let dev = self.optics.device();
            let rt_desc = D3D11_TEXTURE2D_DESC {
                Width: size[0],
                Height: size[1],
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut target_tex = None;
            dev.CreateTexture2D(&rt_desc, None, Some(&mut target_tex))
                .map_err(fail)?;
            let target_tex = target_tex.unwrap();
            let surface: IDXGISurface = target_tex.cast().map_err(fail)?;
            let b = ctx
                .CreateBitmapFromDxgiSurface(
                    &surface,
                    Some(&props(
                        D2D1_ALPHA_MODE_PREMULTIPLIED,
                        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    )),
                )
                .map_err(fail)?;
            ctx.SetTarget(&b);

            let stg_desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..rt_desc
            };
            let mut staging_tex = None;
            dev.CreateTexture2D(&stg_desc, None, Some(&mut staging_tex))
                .map_err(fail)?;
            let dib = LayeredDib::new(size[0], size[1])?;
            self.target_tex = Some(target_tex);
            self.staging_tex = staging_tex;
            self.dib = Some(dib);
            self.size = size;
            crate::telemetry::present::new_epoch();
        }
        Ok(())
    }
    unsafe fn copy_to_dib(&self) -> WinResult<()> {
        let (Some(src), Some(stg), Some(dib)) =
            (self.target_tex.as_ref(), self.staging_tex.as_ref(), self.dib.as_ref())
        else {
            return Ok(());
        };
        let dev = self.optics.device();
        let context = dev.GetImmediateContext()?;
        context.CopyResource(stg, src);
        let mut map = Default::default();
        context.Map(stg, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let w = dib.w as usize;
        let h = dib.h as usize;
        for y in 0..h {
            let row_src = map
                .pData
                .cast::<u8>()
                .add(y * map.RowPitch as usize)
                .cast::<u32>();
            let row_dst = dib.bits.add(y * w);
            std::ptr::copy_nonoverlapping(row_src, row_dst, w);
        }
        context.Unmap(stg, 0);
        Ok(())
    }
    unsafe fn wallpaper_for(&mut self, view: View) -> Option<Wallpaper> {
        let fingerprint = crate::wallpaper_blur::current_fingerprint()?;
        let mut origin = POINT { x: 0, y: 0 };
        if self.hwnd == 0 || ClientToScreen(self.hwnd, &mut origin) == 0 {
            return None;
        }
        let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if monitor == 0 || GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let screen = info.rcMonitor;
        let bounds = [
            origin.x, origin.y, view.w, view.h,
            screen.left, screen.top, screen.right, screen.bottom,
        ];
        if self.wallpaper.as_ref().is_some_and(|cached| {
            cached.fingerprint == fingerprint && cached.bounds == bounds
        }) {
            return self.wallpaper.take();
        }
        let target = RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x.checked_add(view.w)?,
            bottom: origin.y.checked_add(view.h)?,
        };
        let (width, height) = if view.w >= view.h { (256, 64) } else { (64, 256) };
        let (fingerprint, width, height, pixels) =
            crate::wallpaper_blur::sample_region(screen, target, width, height)?;
        let bitmap = bitmap(&self.painter.ctx, &pixels, width, height).ok()?;
        let brush = self.painter.ctx.CreateBitmapBrush(&bitmap, None, None).ok();
        Some(Wallpaper { fingerprint, bounds, bitmap, brush })
    }

    #[cfg(feature = "content-qa")]
    pub(crate) unsafe fn print_client(&self, target: HDC) {
        if let Some(dib) = self.dib.as_ref() {
            BitBlt(target, 0, 0, dib.w as i32, dib.h as i32, dib.dc, 0, 0, SRCCOPY);
        }
    }

    /// `submit=false` leaves the rendered buffer in place for the isolated visual regression.
    pub fn draw(&mut self, v: View, c: Chrome<'_>, submit: bool) -> Result<(), String> {
        unsafe {
            if v.w <= 0 || v.h <= 0 {
                return Ok(());
            }
            #[cfg(feature = "content-qa")]
            let attempt = crate::telemetry::content::begin(
                self.hwnd,
                v.w,
                v.h,
                if v.edge {
                    crate::telemetry::content::Backend::Layered
                } else {
                    crate::telemetry::content::Backend::LiveBitBlt
                },
                submit,
            );
            self.resize([v.w as u32, v.h as u32])?;
            if !v.edge
                && !self
                    .bg
                    .as_ref()
                    .is_some_and(|b| b.dpi == v.dpi && b.which == c.backdrop)
            {
                let size = wh(v.dpi);
                let pixels = backdrop(v.dpi, c.backdrop);
                let gpu = self.optics.upload(&pixels, size)?;
                let surface: IDXGISurface = gpu.cast().map_err(fail)?;
                self.bg = Some(Back {
                    dpi: v.dpi,
                    which: c.backdrop,
                    bg: bitmap(&self.painter.ctx, &pixels, size[0], size[1]).map_err(fail)?,
                    material: self
                        .painter
                        .ctx
                        .CreateBitmapFromDxgiSurface(
                            &surface,
                            Some(&props(
                                D2D1_ALPHA_MODE_PREMULTIPLIED,
                                D2D1_BITMAP_OPTIONS_NONE,
                            )),
                        )
                        .map_err(fail)?,
                    material_key: None,
                });
            }
            if !v.edge {
                let back = self.bg.as_mut().unwrap();
                let bounds = c.scene.surface(v.dpi).bounds;
                if !matches!(c.mode, Mode::Transparent | Mode::Solid)
                    && back.material_key != Some((bounds, c.mode))
                {
                    self.optics.draw_resident(bounds, v.dpi, c.mode)?;
                    back.material_key = Some((bounds, c.mode));
                }
            }
            self.wallpaper = if (v.edge || c.scene.smooth.is_some())
                && matches!(c.mode, Mode::Liquid | Mode::Frosted)
                && !c.palette.is_some_and(|palette| palette.high_contrast)
            {
                self.wallpaper_for(v)
            } else {
                None
            };
            #[cfg(feature = "content-qa")]
            crate::private_wallpaper_qa::begin_frame(
                self.hwnd,
                self.wallpaper.as_ref().filter(|_| submit).map(|image| image.fingerprint),
            );
            self.painter
                .draw(v, c, self.bg.as_ref(), self.wallpaper.as_ref())
                .map_err(fail)?;
            if submit {
                self.copy_to_dib().map_err(fail)?;
                let Some(dib) = self.dib.as_ref() else {
                    return Ok(());
                };
                let ok = if v.edge {
                    let size = SIZE {
                        cx: dib.w as i32,
                        cy: dib.h as i32,
                    };
                    let src_pt = POINT { x: 0, y: 0 };
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    let present = || {
                        UpdateLayeredWindow(
                            self.hwnd,
                            0,
                            null(),
                            &size,
                            dib.dc,
                            &src_pt,
                            0,
                            &blend,
                            ULW_ALPHA,
                        ) != 0
                    };
                    #[cfg(feature = "content-qa")]
                    let present = || attempt.submit(present);
                    present()
                } else {
                    let dc = GetDC(self.hwnd);
                    if dc != 0 {
                        let present = || {
                            BitBlt(dc, 0, 0, dib.w as i32, dib.h as i32, dib.dc, 0, 0, SRCCOPY) != 0
                        };
                        #[cfg(feature = "content-qa")]
                        let present = || attempt.submit(present);
                        let blitted = present();
                        ReleaseDC(self.hwnd, dc);
                        blitted
                    } else {
                        false
                    }
                };
                crate::telemetry::present::sample_offscreen(self.hwnd, ok);
                #[cfg(feature = "content-qa")]
                if ok {
                    if let Err(error) = crate::private_wallpaper_qa::presented(self.hwnd) {
                        crate::emit_debug_string(&error);
                    }
                }
            }
            Ok(())
        }
    }
    /// One explicit readback for QA; never called by WM_PAINT or the frame clock.
    pub fn capture(&self) -> Result<Vec<u32>, String> {
        unsafe { self.readback().map_err(fail) }
    }
    unsafe fn readback(&self) -> WinResult<Vec<u32>> {
        let (Some(src), Some(staging)) = (self.target_tex.as_ref(), self.staging_tex.as_ref())
        else {
            return Ok(Vec::new());
        };
        let dev = self.optics.device();
        let context = dev.GetImmediateContext()?;
        let mut desc = Default::default();
        src.GetDesc(&mut desc);
        context.CopyResource(staging, src);
        let mut map = Default::default();
        context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let mut dst = Vec::with_capacity((desc.Width * desc.Height) as usize);
        for y in 0..desc.Height {
            let ptr = map
                .pData
                .cast::<u8>()
                .add((y * map.RowPitch) as usize)
                .cast::<u32>();
            dst.extend_from_slice(std::slice::from_raw_parts(ptr, desc.Width as usize));
        }
        context.Unmap(staging, 0);
        Ok(dst)
    }
}
