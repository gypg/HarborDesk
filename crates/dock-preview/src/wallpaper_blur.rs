//! Lightweight, cached desktop wallpaper decoder + vibrancy Gaussian-approx blur.
//! Supplies real wallpaper-tinted frosted backdrop textures for the edge Dock
//! and macOS top menu bar without DXGI SwapChains or screen-capture feedback loops.

use harbor_dock_theme::Palette;
use std::{
    ffi::c_void,
    fs,
    mem::zeroed,
    path::PathBuf,
    ptr::null_mut,
    sync::{Arc, Mutex, OnceLock},
    time::{Instant, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::RECT,
    UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETDESKWALLPAPER},
};

const SAMPLE_W: usize = 384;
const SAMPLE_H: usize = 216;
const POLL_INTERVAL_MS: u128 = 4000;

#[repr(C)]
struct GdiplusStartupInput {
    version: u32,
    callback: *mut c_void,
    suppress_thread: i32,
    suppress_codecs: i32,
}

#[repr(C)]
struct GdipBitmapData {
    width: u32,
    height: u32,
    stride: i32,
    format: i32,
    scan: *mut u8,
    reserved: usize,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut c_void,
    ) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateBitmapFromFile(path: *const u16, image: *mut *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
    fn GdipBitmapLockBits(
        image: *mut c_void,
        rect: *const RECT,
        flags: u32,
        format: i32,
        data: *mut GdipBitmapData,
    ) -> i32;
    fn GdipBitmapUnlockBits(image: *mut c_void, data: *const GdipBitmapData) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
}

struct CachedWallpaper {
    fingerprint: u64,
    palette: Option<Palette>,
    width: usize,
    height: usize,
    /// Premultiplied opaque BGRA (`0xFF_RR_GG_BB` as u32 LE) already blurred + vibrancy boosted.
    pixels: Vec<u32>,
}

#[derive(Default)]
struct WallpaperCache {
    last_checked: Option<Instant>,
    image: Option<Arc<CachedWallpaper>>,
}

static CACHE: OnceLock<Mutex<WallpaperCache>> = OnceLock::new();

fn current_wallpaper_path() -> Option<PathBuf> {
    #[cfg(feature = "content-qa")]
    if let Some(path) = crate::private_wallpaper_qa::path_override() {
        return path;
    }
    if cfg!(feature = "content-qa") {
        return None;
    }
    let mut buf = [0u16; 1024];
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            buf.as_mut_ptr().cast(),
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if len == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

fn path_fingerprint(path: &PathBuf) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in path.to_string_lossy().as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    if let Ok(meta) = fs::metadata(path) {
        h ^= meta.len();
        h = h.wrapping_mul(0x100000001b3);
        if let Ok(mtime) = meta.modified() {
            if let Ok(dur) = mtime.duration_since(UNIX_EPOCH) {
                h ^= dur.as_secs() ^ ((dur.subsec_nanos() as u64) << 32);
                h = h.wrapping_mul(0x100000001b3);
            }
        }
    }
    #[cfg(feature = "content-qa")]
    {
        h = crate::private_wallpaper_qa::fingerprint(path, h);
    }
    h
}

fn decode_and_downsample(path: &PathBuf) -> Option<(usize, usize, Vec<u32>)> {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        let mut token = 0usize;
        let input = GdiplusStartupInput {
            version: 1,
            callback: null_mut(),
            suppress_thread: 0,
            suppress_codecs: 0,
        };
        if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
            return None;
        }
        let mut img = null_mut();
        let status = GdipCreateBitmapFromFile(wide.as_ptr(), &mut img);
        if status != 0 || img.is_null() {
            GdiplusShutdown(token);
            return None;
        }
        let (mut src_w, mut src_h) = (0u32, 0u32);
        let ok_dims = GdipGetImageWidth(img, &mut src_w) == 0
            && GdipGetImageHeight(img, &mut src_h) == 0
            && src_w > 0
            && src_h > 0
            && src_w <= 16384
            && src_h <= 16384;
        if !ok_dims {
            GdipDisposeImage(img);
            GdiplusShutdown(token);
            return None;
        }
        let lock_rect = RECT {
            left: 0,
            top: 0,
            right: src_w as i32,
            bottom: src_h as i32,
        };
        let mut data: GdipBitmapData = zeroed();
        // PixelFormat32bppARGB = 0x26200A
        if GdipBitmapLockBits(img, &lock_rect, 1, 0x26200a, &mut data) != 0 || data.scan.is_null() {
            GdipDisposeImage(img);
            GdiplusShutdown(token);
            return None;
        }
        let out_w = SAMPLE_W;
        let out_h = SAMPLE_H;
        let mut out = vec![0xff000000u32; out_w * out_h];
        // Center-crop Fill mapping matching Windows default Fill wallpaper mode
        let src_aspect = src_w as f32 / src_h as f32;
        let dst_aspect = out_w as f32 / out_h as f32;
        let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > dst_aspect {
            let cw = src_h as f32 * dst_aspect;
            ((src_w as f32 - cw) * 0.5, 0.0, cw, src_h as f32)
        } else {
            let ch = src_w as f32 / dst_aspect;
            (0.0, (src_h as f32 - ch) * 0.5, src_w as f32, ch)
        };
        for y in 0..out_h {
            let sy = (crop_y + (y as f32 + 0.5) / out_h as f32 * crop_h)
                .clamp(0.0, (src_h - 1) as f32) as usize;
            let row_ptr = data.scan.offset(sy as isize * data.stride as isize) as *const u32;
            for x in 0..out_w {
                let sx = (crop_x + (x as f32 + 0.5) / out_w as f32 * crop_w)
                    .clamp(0.0, (src_w - 1) as f32) as usize;
                let px = *row_ptr.add(sx);
                out[y * out_w + x] = px;
            }
        }
        GdipBitmapUnlockBits(img, &data);
        GdipDisposeImage(img);
        GdiplusShutdown(token);
        Some((out_w, out_h, out))
    }
}

/// 3-pass separable box blur (approximates Gaussian sigma ~ radius) + vibrancy saturation boost.
pub(crate) fn blur_and_vibrancy(pixels: &mut [u32], w: usize, h: usize, radius: usize, sat: f32) {
    if w == 0 || h == 0 || pixels.len() != w * h || radius == 0 {
        return;
    }
    let mut tmp = vec![0u32; w * h];
    for _pass in 0..3 {
        // Horizontal pass: pixels -> tmp
        for y in 0..h {
            let row = y * w;
            let mut sr: u32 = 0;
            let mut sg: u32 = 0;
            let mut sb: u32 = 0;
            let span = (2 * radius + 1) as u32;
            for dx in -(radius as isize)..=(radius as isize) {
                let sx = dx.clamp(0, (w - 1) as isize) as usize;
                let p = pixels[row + sx];
                sr += (p >> 16) & 255;
                sg += (p >> 8) & 255;
                sb += p & 255;
            }
            for x in 0..w {
                tmp[row + x] = 0xff00_0000 | ((sr / span) << 16) | ((sg / span) << 8) | (sb / span);
                let out_x = (x as isize - radius as isize).clamp(0, (w - 1) as isize) as usize;
                let in_x = (x as isize + radius as isize + 1).clamp(0, (w - 1) as isize) as usize;
                let p_out = pixels[row + out_x];
                let p_in = pixels[row + in_x];
                sr = sr + ((p_in >> 16) & 255) - ((p_out >> 16) & 255);
                sg = sg + ((p_in >> 8) & 255) - ((p_out >> 8) & 255);
                sb = sb + (p_in & 255) - (p_out & 255);
            }
        }
        // Vertical pass: tmp -> pixels
        for x in 0..w {
            let mut sr: u32 = 0;
            let mut sg: u32 = 0;
            let mut sb: u32 = 0;
            let span = (2 * radius + 1) as u32;
            for dy in -(radius as isize)..=(radius as isize) {
                let sy = dy.clamp(0, (h - 1) as isize) as usize;
                let p = tmp[sy * w + x];
                sr += (p >> 16) & 255;
                sg += (p >> 8) & 255;
                sb += p & 255;
            }
            for y in 0..h {
                pixels[y * w + x] =
                    0xff00_0000 | ((sr / span) << 16) | ((sg / span) << 8) | (sb / span);
                let out_y = (y as isize - radius as isize).clamp(0, (h - 1) as isize) as usize;
                let in_y = (y as isize + radius as isize + 1).clamp(0, (h - 1) as isize) as usize;
                let p_out = tmp[out_y * w + x];
                let p_in = tmp[in_y * w + x];
                sr = sr + ((p_in >> 16) & 255) - ((p_out >> 16) & 255);
                sg = sg + ((p_in >> 8) & 255) - ((p_out >> 8) & 255);
                sb = sb + (p_in & 255) - (p_out & 255);
            }
        }
    }
    // Apple-style Vibrancy saturation boost
    if (sat - 1.0).abs() > 0.01 {
        for p in pixels.iter_mut() {
            let r = ((*p >> 16) & 255) as f32;
            let g = ((*p >> 8) & 255) as f32;
            let b = (*p & 255) as f32;
            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let nr = (lum + (r - lum) * sat).clamp(0.0, 255.0) as u32;
            let ng = (lum + (g - lum) * sat).clamp(0.0, 255.0) as u32;
            let nb = (lum + (b - lum) * sat).clamp(0.0, 255.0) as u32;
            *p = 0xff00_0000 | (nr << 16) | (ng << 8) | nb;
        }
    }
}

impl WallpaperCache {
    fn get(&mut self, path: impl FnOnce() -> Option<PathBuf>) -> Option<Arc<CachedWallpaper>> {
        let now = Instant::now();
        if self
            .last_checked
            .is_some_and(|last| now.duration_since(last).as_millis() < POLL_INTERVAL_MS)
        {
            return self.image.clone();
        }
        self.last_checked = Some(now);
        let previous = self.image.take();
        let path = path()?;
        let fingerprint = path_fingerprint(&path);
        self.image = if previous
            .as_ref()
            .is_some_and(|image| image.fingerprint == fingerprint)
        {
            previous
        } else {
            let (width, height, mut pixels) = decode_and_downsample(&path)?;
            let palette = Palette::from_wallpaper(&pixels);
            blur_and_vibrancy(&mut pixels, width, height, 8, 1.38);
            Some(Arc::new(CachedWallpaper {
                fingerprint,
                palette,
                width,
                height,
                pixels,
            }))
        };
        self.image.clone()
    }
}

fn ensure_cached() -> Option<Arc<CachedWallpaper>> {
    CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(current_wallpaper_path)
}

pub(crate) fn wallpaper_changed() {
    if let Some(cache) = CACHE.get() {
        cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .last_checked = None;
    }
}

pub(crate) fn current_palette() -> Option<Palette> {
    ensure_cached()?.palette
}

/// Returns the current wallpaper fingerprint (fast, throttled) so callers can reuse GPU bitmaps.
pub(crate) fn current_fingerprint() -> Option<u64> {
    Some(ensure_cached()?.fingerprint)
}

/// Samples the blurred wallpaper slice corresponding to `target` within `monitor`.
/// Returns `(fingerprint, out_w, out_h, premultiplied_bgra_pixels)`.
pub(crate) fn sample_region(
    monitor: RECT,
    target: RECT,
    out_w: usize,
    out_h: usize,
) -> Option<(u64, usize, usize, Vec<u32>)> {
    let mw = (monitor.right - monitor.left) as f32;
    let mh = (monitor.bottom - monitor.top) as f32;
    if mw <= 1.0 || mh <= 1.0 || out_w == 0 || out_h == 0 {
        return None;
    }
    let cached = ensure_cached()?;
    let (fp, sw, sh, src) = (
        cached.fingerprint,
        cached.width,
        cached.height,
        &cached.pixels,
    );
    let u0 = ((target.left - monitor.left) as f32 / mw).clamp(0.0, 1.0);
    let v0 = ((target.top - monitor.top) as f32 / mh).clamp(0.0, 1.0);
    let u1 = ((target.right - monitor.left) as f32 / mw).clamp(0.0, 1.0);
    let v1 = ((target.bottom - monitor.top) as f32 / mh).clamp(0.0, 1.0);
    let mut out = vec![0xff000000u32; out_w * out_h];
    for y in 0..out_h {
        let vf = v0 + (y as f32 + 0.5) / out_h as f32 * (v1 - v0);
        let sy = (vf * (sh - 1) as f32).clamp(0.0, (sh - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = sy - y0 as f32;
        for x in 0..out_w {
            let uf = u0 + (x as f32 + 0.5) / out_w as f32 * (u1 - u0);
            let sx = (uf * (sw - 1) as f32).clamp(0.0, (sw - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = sx - x0 as f32;
            let p00 = src[y0 * sw + x0];
            let p10 = src[y0 * sw + x1];
            let p01 = src[y1 * sw + x0];
            let p11 = src[y1 * sw + x1];
            let bilerp = |shift: u32| -> u32 {
                let c00 = ((p00 >> shift) & 255) as f32;
                let c10 = ((p10 >> shift) & 255) as f32;
                let c01 = ((p01 >> shift) & 255) as f32;
                let c11 = ((p11 >> shift) & 255) as f32;
                let top = c00 + (c10 - c00) * tx;
                let bot = c01 + (c11 - c01) * tx;
                (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u32
            };
            out[y * out_w + x] = 0xff00_0000 | (bilerp(16) << 16) | (bilerp(8) << 8) | bilerp(0);
        }
    }
    Some((fp, out_w, out_h, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_tint_reuses_the_decoder_and_restores_after_preview() {
        let root =
            std::env::temp_dir().join(format!("harbor-wallpaper-tint-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let image = |name: &str, pixel: u32| {
            let path = root.join(name);
            let mut bitmap = [0u8; 58];
            bitmap[..2].copy_from_slice(b"BM");
            for (offset, value) in [
                (2, 58),
                (10, 54),
                (14, 40),
                (18, 1),
                (22, 1),
                (26, 1),
                (28, 24),
            ] {
                bitmap[offset] = value;
            }
            bitmap[54..].copy_from_slice(&pixel.to_le_bytes());
            fs::write(&path, bitmap).unwrap();
            path
        };
        let original = image("初始.bmp", 0x561822);
        let preview = image("预览.bmp", 0xc8ebff);
        let mut cache = WallpaperCache::default();
        let before = cache.get(|| Some(original.clone())).unwrap();
        assert!(before.palette.unwrap().dark_background());
        assert!(Arc::ptr_eq(
            &before,
            &cache.get(|| panic!("unexpected poll")).unwrap()
        ));
        cache.last_checked = None;
        assert!(Arc::ptr_eq(
            &before,
            &cache.get(|| Some(original.clone())).unwrap()
        ));
        cache.last_checked = None;
        let during = cache.get(|| Some(preview.clone())).unwrap();
        assert!(!during.palette.unwrap().dark_background());
        cache.last_checked = None;
        let after = cache.get(|| Some(original.clone())).unwrap();
        assert_eq!(before.palette, after.palette);
        assert_eq!(before.pixels, after.pixels);
        fs::remove_file(&original).unwrap();
        cache.last_checked = None;
        assert!(cache.get(|| Some(original)).is_none());
        assert!(cache
            .get(|| panic!("missing image should be throttled"))
            .is_none());
        cache.last_checked = None;
        assert!(cache.get(|| Some(preview.clone())).is_some());
        cache.last_checked = None;
        assert!(cache.get(|| None).is_none());
        fs::remove_file(preview).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn blur_and_vibrancy_smooths_edges_and_keeps_opaque_alpha() {
        let mut px = vec![0xff102030u32; 16 * 16];
        for y in 4..12 {
            for x in 4..12 {
                px[y * 16 + x] = 0xffe06040;
            }
        }
        blur_and_vibrancy(&mut px, 16, 16, 2, 1.3);
        assert!(px.iter().all(|&p| (p >> 24) == 0xff));
        let edge_r = (px[3 * 16 + 8] >> 16) & 255;
        assert!(edge_r > 0x10 && edge_r < 0xe0);
    }
}
