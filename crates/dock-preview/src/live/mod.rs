//! The interactive renderer never maps a GPU resource. Offline exports keep their own reference renderer.
mod artwork;
mod paint;
use crate::{
    chrome::{Chrome, View},
    render::{backdrop, wh, Backdrop},
};
use harbor_dock_optics::{Mode, Optics};
use paint::Painter;
use windows::{
    core::{Interface, Result as WinResult},
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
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
pub struct Live {
    optics: Optics,
    swap: IDXGISwapChain1,
    painter: Painter,
    size: [u32; 2],
    bg: Option<Back>,
}
impl Live {
    pub fn new(hwnd: isize) -> Result<Self, String> {
        let optics = Optics::new()?;
        unsafe { Self::create(optics, hwnd).map_err(fail) }
    }
    unsafe fn create(optics: Optics, hwnd: isize) -> WinResult<Self> {
        let dx: IDXGIDevice1 = optics.device().cast()?;
        dx.SetMaximumFrameLatency(1)?;
        let factory: IDXGIFactory2 = dx.GetAdapter()?.GetParent()?;
        let hwnd = HWND(hwnd as _);
        let swap = factory.CreateSwapChainForHwnd(
            optics.device(),
            hwnd,
            &DXGI_SWAP_CHAIN_DESC1 {
                Width: 1,
                Height: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            },
            None,
            None,
        )?;
        factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
        let fac: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let ctx = fac
            .CreateDevice(&dx)?
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let painter = Painter::new(ctx)?;
        Ok(Self {
            optics,
            swap,
            painter,
            size: [0, 0],
            bg: None,
        })
    }
    unsafe fn resize(&mut self, size: [u32; 2]) -> WinResult<()> {
        if self.size != size {
            let ctx = &self.painter.ctx;
            ctx.SetTarget(None);
            self.swap.ResizeBuffers(
                0,
                size[0],
                size[1],
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
            let target: IDXGISurface = self.swap.GetBuffer(0)?;
            let b = ctx.CreateBitmapFromDxgiSurface(
                &target,
                Some(&props(
                    D2D1_ALPHA_MODE_IGNORE,
                    D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                )),
            )?;
            ctx.SetTarget(&b);
            self.size = size;
            // Includes the first resize of every new swap chain (display recovery).
            crate::telemetry::present::new_epoch();
        }
        Ok(())
    }
    /// `submit=false` leaves the rendered buffer in place for the isolated visual regression.
    pub fn draw(&mut self, v: View, c: Chrome<'_>, submit: bool) -> Result<(), String> {
        unsafe {
            if v.w <= 0 || v.h <= 0 {
                return Ok(());
            }
            self.resize([v.w as u32, v.h as u32]).map_err(fail)?;
            if !self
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
            let back = self.bg.as_mut().unwrap();
            let bounds = c.scene.surface(v.dpi).bounds;
            if c.mode != Mode::Transparent && back.material_key != Some((bounds, c.mode)) {
                self.optics.draw_resident(bounds, v.dpi, c.mode)?;
                back.material_key = Some((bounds, c.mode));
            }
            self.painter.draw(v, c, back).map_err(fail)?;
            if submit {
                let hr = self.swap.Present(0, DXGI_PRESENT(0));
                crate::telemetry::present::sample(&self.swap, hr);
                hr.ok().map_err(fail)?;
            }
            Ok(())
        }
    }
    /// One explicit readback for QA; never called by WM_PAINT or the frame clock.
    pub fn capture(&self) -> Result<Vec<u32>, String> {
        unsafe { self.readback().map_err(fail) }
    }
    unsafe fn readback(&self) -> WinResult<Vec<u32>> {
        let src: ID3D11Texture2D = self.swap.GetBuffer(0)?;
        let dev = self.optics.device();
        let context = dev.GetImmediateContext()?;
        let mut desc = Default::default();
        src.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        dev.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.unwrap();
        context.CopyResource(&staging, &src);
        let mut map = Default::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let mut dst = Vec::with_capacity((desc.Width * desc.Height) as usize);
        for y in 0..desc.Height {
            let ptr = map
                .pData
                .cast::<u8>()
                .add((y * map.RowPitch) as usize)
                .cast::<u32>();
            dst.extend_from_slice(std::slice::from_raw_parts(ptr, desc.Width as usize));
        }
        context.Unmap(&staging, 0);
        Ok(dst)
    }
}
