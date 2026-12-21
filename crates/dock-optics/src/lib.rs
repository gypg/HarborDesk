//! Offline D3D11 rendering of the HarborDesk Dock materials.
//!
//! The input is a complete BGRA8 scene supplied by the caller. Frosted and
//! liquid modes composite the material shader's premultiplied color over the
//! scene and return opaque BGRA8 pixels; transparent mode returns every input
//! pixel unchanged. This crate never captures the desktop.

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Transparent,
    Frosted,
    Liquid,
    Solid,
}

#[cfg(windows)]
mod windows_renderer;

#[cfg(windows)]
pub struct Optics {
    renderer: windows_renderer::Renderer,
}

#[cfg(not(windows))]
pub struct Optics;

impl Optics {
    pub fn new() -> Result<Self, String> {
        #[cfg(windows)]
        {
            return windows_renderer::Renderer::new().map(|renderer| Self { renderer });
        }
        #[cfg(not(windows))]
        {
            Ok(Self)
        }
    }

    pub fn render(
        &mut self,
        backdrop: &[u32],
        wh: [usize; 2],
        bounds: [i32; 4],
        dpi: u32,
        mode: Mode,
    ) -> Result<Vec<u32>, String> {
        #[cfg(windows)]
        {
            return self.renderer.render(backdrop, wh, bounds, dpi, mode);
        }
        #[cfg(not(windows))]
        {
            let _ = (bounds, dpi, mode);
            if backdrop.len() != wh[0].saturating_mul(wh[1]) {
                return Err("backdrop length does not match wh".into());
            }
            Err("D05 material rendering requires Windows D3D11".into())
        }
    }
}

/// Resident material pass used by the interactive compositor. The output contains
/// the original premultiplied glass/shadow only. Its device, texture and mips
/// are reused across frames; GPU readback belongs to `render` (exports) only.
#[cfg(windows)]
impl Optics {
    pub fn device(&self) -> &windows::Win32::Graphics::Direct3D11::ID3D11Device {
        self.renderer.device()
    }
    pub fn upload(
        &mut self,
        pixels: &[u32],
        wh: [usize; 2],
    ) -> Result<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D, String> {
        self.renderer.upload(pixels, wh)
    }
    pub fn draw_resident(&self, bounds: [i32; 4], dpi: u32, mode: Mode) -> Result<(), String> {
        self.renderer.draw_resident(bounds, dpi, mode)
    }
}

#[cfg(all(test, windows))]
impl Optics {
    fn new_warp() -> Result<Self, String> {
        windows_renderer::Renderer::new_warp().map(|renderer| Self { renderer })
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{Mode, Optics};

    #[test]
    fn transparent_is_pixel_exact() {
        let source = [0x00112233, 0xffaabbcc, 0x80445566, 0x7f010203];
        let mut optics = Optics::new_warp().expect("offline D3D11 WARP device");
        assert_eq!(
            optics
                .render(&source, [2, 2], [0, 0, 2, 2], 96, Mode::Transparent)
                .expect("transparent render"),
            source
        );
    }

    #[test]
    fn default_dock_materials_make_distinct_opaque_pixels() {
        let wh = [320usize, 180usize];
        let mut source = Vec::with_capacity(wh[0] * wh[1]);
        for y in 0..wh[1] {
            for x in 0..wh[0] {
                let b = (x * 255 / (wh[0] - 1)) as u32;
                let g = (y * 255 / (wh[1] - 1)) as u32;
                let r = ((x + y) * 255 / (wh[0] + wh[1] - 2)) as u32;
                source.push(b | (g << 8) | (r << 16) | (0xff << 24));
            }
        }
        let bounds = [48, 36, 272, 144];
        let mut optics = Optics::new_warp().expect("offline D3D11 WARP device");
        let liquid = optics
            .render(&source, wh, bounds, 96, Mode::Liquid)
            .expect("liquid render");
        let frosted = optics
            .render(&source, wh, bounds, 96, Mode::Frosted)
            .expect("frosted render");
        let solid = optics
            .render(&source, wh, bounds, 96, Mode::Solid)
            .expect("solid render");
        assert_eq!(liquid.len(), source.len());
        assert_eq!(frosted.len(), source.len());
        assert_eq!(solid.len(), source.len());
        assert!(liquid.iter().all(|pixel| pixel >> 24 == 0xff));
        assert!(frosted.iter().all(|pixel| pixel >> 24 == 0xff));
        assert!(solid.iter().all(|pixel| pixel >> 24 == 0xff));
        assert_eq!(
            liquid[0], source[0],
            "the shadow vanishes at the backdrop edge"
        );
        assert_eq!(
            frosted[0], source[0],
            "the shadow vanishes at the backdrop edge"
        );
        assert_eq!(
            solid[0], source[0],
            "solid preserves backdrop outside bounds and shadow"
        );
        let changed_liquid = liquid.iter().zip(&source).filter(|(a, b)| a != b).count();
        let changed_frosted = frosted.iter().zip(&source).filter(|(a, b)| a != b).count();
        let changed_solid = solid.iter().zip(&source).filter(|(a, b)| a != b).count();
        let different_materials = liquid.iter().zip(&frosted).filter(|(a, b)| a != b).count();
        let solid_vs_liquid = solid.iter().zip(&liquid).filter(|(a, b)| a != b).count();
        let solid_vs_frosted = solid.iter().zip(&frosted).filter(|(a, b)| a != b).count();
        assert!(
            changed_liquid > 0,
            "liquid material did not affect the backdrop"
        );
        assert!(
            changed_frosted > 0,
            "frosted material did not affect the backdrop"
        );
        assert!(
            changed_solid > 0,
            "solid material did not affect the backdrop"
        );
        assert!(
            different_materials > 0,
            "liquid and frosted outputs are identical"
        );
        assert!(
            solid_vs_liquid > 0 && solid_vs_frosted > 0,
            "solid material must remain distinct from liquid and frosted"
        );

        let flat = vec![0xff80_8080; wh[0] * wh[1]];
        let flat_liquid = optics
            .render(&flat, wh, bounds, 96, Mode::Liquid)
            .expect("uniform liquid render");
        let center = flat_liquid[90 * wh[0] + 160].to_le_bytes();
        assert!(
            center[..3]
                .iter()
                .all(|channel| channel.abs_diff(128) <= 5),
            "original liquid-glass-studio lighting should preserve the flat center within 5/255: {center:?}"
        );
        let corner = flat_liquid[36 * wh[0] + 48].to_le_bytes();
        assert!(
            corner[..3]
                .iter()
                .all(|channel| channel.abs_diff(128) <= 20),
            "liquid keeps the rounded top-left corner open beneath its drop shadow"
        );

        let grid: Vec<u32> = (0..wh[1])
            .flat_map(|y| {
                (0..wh[0]).map(move |x| {
                    let value: u32 = if (x / 6 + y / 6) % 2 == 0 { 30 } else { 230 };
                    value | (value << 8) | (value << 16) | 0xff00_0000
                })
            })
            .collect();
        let sharp = optics
            .render(&grid, wh, bounds, 96, Mode::Liquid)
            .expect("patterned liquid render");
        let soft = optics
            .render(&grid, wh, bounds, 96, Mode::Frosted)
            .expect("patterned frosted render");
        let range = |pixels: &[u32]| {
            let mut values = (72..108)
                .flat_map(|y| (100..220).map(move |x| pixels[y * wh[0] + x]))
                .map(|color| ((color >> 8) & 0xff) as u8);
            let first = values.next().unwrap();
            values.fold((first, first), |(low, high), value| {
                (low.min(value), high.max(value))
            })
        };
        let (liquid_min, liquid_max) = range(&sharp);
        let (frosted_min, frosted_max) = range(&soft);
        assert!(
            liquid_max - liquid_min > 120,
            "liquid should retain 6 px backdrop detail, got {liquid_min}..{liquid_max}"
        );
        assert!(
            frosted_max - frosted_min < 60,
            "default frosted Dock pane should blur 6 px detail, got {frosted_min}..{frosted_max}"
        );
    }
}
