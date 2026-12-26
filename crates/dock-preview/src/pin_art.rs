//! App artwork is acquired once when a `Scene` is built and cached for both renderers.
use harbor_dock_core::reflection::{self, Edge};
use harbor_dock_pins::Program;
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) const SIDE: usize = 64;
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub(crate) struct PinArt {
    generation: u64,
    pixels: std::sync::Arc<[u32]>,
    mirrors: [std::sync::Arc<[u32]>; 4],
    #[allow(dead_code)]
    badge: bool,
}

pub(crate) fn edge_index(edge: Edge) -> usize {
    match edge {
        Edge::Bottom => 0,
        Edge::Top => 1,
        Edge::Left => 2,
        Edge::Right => 3,
    }
}

impl PinArt {
    fn new(pixels: Vec<u32>, badge: bool) -> Self {
        let mirrors = [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right].map(|edge| {
            reflection::reflect(SIDE, SIDE, &pixels, 50, edge)
                .unwrap_or_else(|| vec![0; SIDE * SIDE])
                .into()
        });
        Self {
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            pixels: pixels.into(),
            mirrors,
            badge,
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub(crate) fn mirror(&self) -> &[u32] {
        &self.mirrors[0]
    }

    pub(crate) fn mirror_for(&self, edge: Edge) -> &[u32] {
        &self.mirrors[edge_index(edge)]
    }

    #[allow(dead_code)]
    pub(crate) fn is_badge(&self) -> bool {
        self.badge
    }
}

/// Extract the icon resource from the explicitly pinned local executable; use a
/// stable, title-derived identicon when its file or icon resource is unavailable.
pub(crate) fn load(program: &Program) -> PinArt {
    match program
        .local_icon_executable()
        .and_then(|path| extract(&path))
    {
        Some(pixels) => PinArt::new(pixels, false),
        None => PinArt::new(badge(&program.title()), true),
    }
}

pub(crate) fn folder(macos: bool) -> PinArt {
    use std::sync::OnceLock;
    static CLASSIC: OnceLock<PinArt> = OnceLock::new();
    static FUSION: OnceLock<PinArt> = OnceLock::new();
    let cache = if macos { &CLASSIC } else { &FUSION };
    cache.get_or_init(|| {
        let mut pixels = vec![0; SIDE * SIDE];
        let mut layer = |left: usize, top: usize, right: usize, bottom: usize, radius: f32, rgb: [u8; 3]| {
            for row in top..bottom {
                for column in left..right {
                    let edge_x = (column - left).min(right - 1 - column) as f32 + 0.5;
                    let edge_y = (row - top).min(bottom - 1 - row) as f32 + 0.5;
                    let distance = (radius - edge_x).max(0.).hypot((radius - edge_y).max(0.));
                    if distance < radius {
                        let depth = (row - top) as u8;
                        pixels[row * SIDE + column] = premultiply([
                            rgb[2].saturating_sub(depth / 2), rgb[1].saturating_sub(depth), rgb[0].saturating_sub(depth / 2),
                        ], 255);
                    }
                }
            }
        };
        let back = if macos { [42, 148, 218] } else { [231, 147, 35] };
        layer(4, 8, 30, 30, 5., back);
        layer(4, 14, 60, 55, 6., back);
        layer(10, 17, 54, 36, 3., [209, 226, 241]);
        layer(8, 20, 56, 37, 3., [250, 252, 255]);
        layer(3, 24, 61, 56, 6., if macos { [98, 206, 255] } else { [255, 209, 85] });
        layer(23, 40, 41, 43, 1.5, [255, 255, 255]);
        PinArt::new(pixels, false)
    }).clone()
}

#[cfg(windows)]
pub(crate) fn load_from_path_or_hwnd(
    path: &Path,
    hwnd: windows_sys::Win32::Foundation::HWND,
    title: &str,
) -> PinArt {
    if let Some(pixels) = extract(path) {
        return PinArt::new(pixels, false);
    }
    if let Some(pixels) = extract_from_hwnd(hwnd) {
        return PinArt::new(pixels, false);
    }
    PinArt::new(badge(title), true)
}

#[cfg(windows)]
fn extract_from_hwnd(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<Vec<u32>> {
    use windows_sys::Win32::{
        Graphics::Gdi::DeleteObject,
        UI::WindowsAndMessaging::{
            GetClassLongPtrW, GetIconInfo, SendMessageTimeoutW, GCLP_HICON, GCLP_HICONSM, HICON,
            ICONINFO, ICON_BIG, ICON_SMALL2, SMTO_ABORTIFHUNG, WM_GETICON,
        },
    };
    if hwnd == 0 {
        return None;
    }
    let mut icon: HICON = 0;
    for wparam in [ICON_BIG as usize, ICON_SMALL2 as usize] {
        let mut res: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                wparam,
                0,
                SMTO_ABORTIFHUNG,
                80,
                &mut res,
            )
        };
        if ok != 0 && res != 0 {
            icon = res as HICON;
            break;
        }
    }
    if icon == 0 {
        let h = unsafe { GetClassLongPtrW(hwnd, GCLP_HICON) };
        if h != 0 {
            icon = h as HICON;
        } else {
            let sm = unsafe { GetClassLongPtrW(hwnd, GCLP_HICONSM) };
            if sm != 0 {
                icon = sm as HICON;
            }
        }
    }
    if icon == 0 {
        return None;
    }
    let mut info: ICONINFO = unsafe { std::mem::zeroed() };
    if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        return None;
    }
    let color = if info.hbmColor != 0 {
        read_bitmap(info.hbmColor)
    } else {
        None
    };
    let mask = if info.hbmMask != 0 && info.hbmColor != 0 {
        color
            .as_ref()
            .and_then(|(width, height, _)| read_bitmap_sized(info.hbmMask, *width, *height))
    } else {
        None
    };
    let result = match color {
        Some((width, height, source)) => {
            let any_alpha = source.iter().any(|pixel| pixel >> 24 != 0);
            if !any_alpha && mask.is_none() {
                None
            } else {
                let mut straight = Vec::with_capacity(source.len());
                for (index, &pixel) in source.iter().enumerate() {
                    let [b, g, r, source_alpha] = pixel.to_le_bytes();
                    let alpha = if any_alpha {
                        source_alpha
                    } else {
                        let [mb, mg, mr, _] = mask.as_ref().unwrap()[index].to_le_bytes();
                        255 - ((u16::from(mb) + u16::from(mg) + u16::from(mr)) / 3) as u8
                    };
                    straight.push(premultiply([b, g, r], alpha));
                }
                Some(scale_bgra(&straight, width, height))
            }
        }
        None => None,
    };
    unsafe {
        if info.hbmColor != 0 {
            DeleteObject(info.hbmColor);
        }
        if info.hbmMask != 0 {
            DeleteObject(info.hbmMask);
        }
    }
    result
}

#[cfg(windows)]
fn extract(path: &Path) -> Option<Vec<u32>> {
    use windows_sys::Win32::{
        Graphics::Gdi::DeleteObject,
        UI::WindowsAndMessaging::{
            DestroyIcon, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO,
        },
    };

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut icon: HICON = 0;
    let mut icon_id = 0;
    let count = unsafe {
        PrivateExtractIconsW(
            wide.as_ptr(),
            0,
            SIDE as i32,
            SIDE as i32,
            &mut icon,
            &mut icon_id,
            1,
            0,
        )
    };
    if count == 0 || icon == 0 {
        return None;
    }

    let mut info: ICONINFO = unsafe { std::mem::zeroed() };
    let result = if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        None
    } else {
        let color = if info.hbmColor != 0 {
            read_bitmap(info.hbmColor)
        } else {
            None
        };
        let mask = if info.hbmMask != 0 && info.hbmColor != 0 {
            color
                .as_ref()
                .and_then(|(width, height, _)| read_bitmap_sized(info.hbmMask, *width, *height))
        } else {
            None
        };
        match color {
            Some((width, height, source)) => {
                let any_alpha = source.iter().any(|pixel| pixel >> 24 != 0);
                if !any_alpha && mask.is_none() {
                    None
                } else {
                    let mut straight = Vec::with_capacity(source.len());
                    for (index, &pixel) in source.iter().enumerate() {
                        let [b, g, r, source_alpha] = pixel.to_le_bytes();
                        let alpha = if any_alpha {
                            source_alpha
                        } else {
                            let [mb, mg, mr, _] = mask.as_ref().unwrap()[index].to_le_bytes();
                            255 - ((u16::from(mb) + u16::from(mg) + u16::from(mr)) / 3) as u8
                        };
                        straight.push(premultiply([b, g, r], alpha));
                    }
                    Some(scale_bgra(&straight, width, height))
                }
            }
            None => None,
        }
    };

    unsafe {
        if info.hbmColor != 0 {
            DeleteObject(info.hbmColor);
        }
        if info.hbmMask != 0 {
            DeleteObject(info.hbmMask);
        }
        let _ = DestroyIcon(icon);
    }
    result
}

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

#[cfg(windows)]
fn read_bitmap(
    bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
) -> Option<(usize, usize, Vec<u32>)> {
    use windows_sys::Win32::Graphics::Gdi::{GetObjectW, BITMAP};
    let mut dimensions: BITMAP = unsafe { std::mem::zeroed() };
    let copied = unsafe {
        GetObjectW(
            bitmap,
            std::mem::size_of::<BITMAP>() as i32,
            (&mut dimensions as *mut BITMAP).cast(),
        )
    };
    let width = usize::try_from(dimensions.bmWidth).ok()?;
    let height = usize::try_from(dimensions.bmHeight).ok()?;
    if copied == 0 || width == 0 || height == 0 || width > 512 || height > 512 {
        return None;
    }
    let mut pixels = vec![0u32; width.checked_mul(height)?];
    if read_bitmap_into(bitmap, width, height, &mut pixels) {
        Some((width, height, pixels))
    } else {
        None
    }
}

#[cfg(windows)]
fn read_bitmap_sized(
    bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    width: usize,
    height: usize,
) -> Option<Vec<u32>> {
    let mut pixels = vec![0u32; width.checked_mul(height)?];
    read_bitmap_into(bitmap, width, height, &mut pixels).then_some(pixels)
}

#[cfg(windows)]
fn read_bitmap_into(
    bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    width: usize,
    height: usize,
    pixels: &mut [u32],
) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, GetDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, RGBQUAD,
    };
    if pixels.len() != width.saturating_mul(height) {
        return false;
    }
    let dc = unsafe { CreateCompatibleDC(0) };
    if dc == 0 {
        return false;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..unsafe { std::mem::zeroed() }
        },
        bmiColors: [RGBQUAD {
            rgbBlue: 0,
            rgbGreen: 0,
            rgbRed: 0,
            rgbReserved: 0,
        }],
    };
    let lines = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    unsafe { DeleteDC(dc) };
    lines == height as i32
}

#[cfg(windows)]
fn premultiply([b, g, r]: [u8; 3], alpha: u8) -> u32 {
    let channel = |value: u8| ((u16::from(value) * u16::from(alpha) + 127) / 255) as u8;
    u32::from_le_bytes([channel(b), channel(g), channel(r), alpha])
}

#[cfg(windows)]
fn scale_bgra(source: &[u32], width: usize, height: usize) -> Vec<u32> {
    let mut scaled = vec![0u32; SIDE * SIDE];
    for y in 0..SIDE {
        let sy =
            ((y as f32 + 0.5) * height as f32 / SIDE as f32 - 0.5).clamp(0.0, (height - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(height - 1);
        let fy = sy - y0 as f32;
        for x in 0..SIDE {
            let sx = ((x as f32 + 0.5) * width as f32 / SIDE as f32 - 0.5)
                .clamp(0.0, (width - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(width - 1);
            let fx = sx - x0 as f32;
            let at = |px: usize, py: usize| source[py * width + px].to_le_bytes();
            let corners = [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)];
            let mut pixel = [0u8; 4];
            for channel in 0..4 {
                let top = corners[0][channel] as f32 * (1.0 - fx) + corners[1][channel] as f32 * fx;
                let bottom =
                    corners[2][channel] as f32 * (1.0 - fx) + corners[3][channel] as f32 * fx;
                pixel[channel] = (top * (1.0 - fy) + bottom * fy).round() as u8;
            }
            scaled[y * SIDE + x] = u32::from_le_bytes(pixel);
        }
    }
    scaled
}

/// A stable colored tile and mirrored 5×5 mark distinguish pins with no icon resource.
fn badge(title: &str) -> Vec<u32> {
    let mut seed = 0xcbf29ce484222325u64;
    for byte in title.bytes() {
        seed = (seed ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    let channel = |shift| 76 + ((seed >> shift) as u8 & 0x8f);
    let background = [channel(0), channel(8), channel(16)];
    let foreground = [248, 247, 239];
    let mut pixels = vec![0u32; SIDE * SIDE];
    for y in 4..60 {
        for x in 4..60 {
            let dx = (x as f32 - 32.0).abs() - 17.0;
            let dy = (y as f32 - 32.0).abs() - 17.0;
            let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - 11.0;
            let alpha = ((0.5 - distance) * 255.0).clamp(0.0, 255.0) as u8;
            if alpha != 0 {
                pixels[y * SIDE + x] = premultiply(background, alpha);
            }
        }
    }
    for row in 0..5 {
        for column in 0..3 {
            let bit = ((seed.rotate_left((row * 9 + column * 7) as u32)
                ^ seed.wrapping_mul((row * 5 + column + 1) as u64))
                >> ((row + column) % 31))
                & 1;
            if bit == 0 {
                continue;
            }
            for x_cell in [column, 4 - column] {
                let left = 14 + x_cell * 7;
                let top = 14 + row * 7;
                for y in top..top + 5 {
                    for x in left..left + 5 {
                        pixels[y * SIDE + x] = premultiply(foreground, 255);
                    }
                }
            }
        }
    }
    pixels
}

#[cfg(not(windows))]
fn extract(_: &Path) -> Option<Vec<u32>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_dock_pins::{Builtin, Key, Layout};

    fn temp_dir() -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "harbordesk-pin-icon-{}-{}",
            std::process::id(),
            NEXT_GENERATION.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn missing_executable_uses_a_repeatable_premultiplied_badge() {
        let root = temp_dir();
        let executable = root.join("NoIcon.exe");
        std::fs::write(&executable, []).unwrap();
        let program = Program::resolve(&executable).unwrap();

        let first = load(&program);
        let second = load(&program);

        assert!(first.is_badge());
        assert_eq!(first.pixels(), second.pixels());
        assert_eq!(first.mirror(), second.mirror());
        assert_eq!(first.pixels().len(), SIDE * SIDE);
        assert!(first.pixels().iter().all(|pixel| {
            let [b, g, r, a] = pixel.to_le_bytes();
            b <= a && g <= a && r <= a
        }));
        assert!(first.pixels().iter().any(|pixel| pixel >> 24 == 0));
        assert!(first.pixels().iter().any(|pixel| pixel >> 24 == 255));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn scene_loads_the_icon_resource_from_a_real_local_executable_pin() {
        let executable = std::env::var_os("WINDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(r"C:\Windows").to_owned())
            .join("explorer.exe");
        let program = Program::resolve(&executable).expect("local Windows Explorer executable");
        let mut layout = Layout::default();
        let key = layout.pin(program, 7).expect("pin a local executable");
        let scene = crate::scene::Scene::from_layout(&layout);
        let art = scene
            .pin_art(scene.handle(key).unwrap())
            .expect("scene caches pinned artwork");

        assert!(
            !art.is_badge(),
            "Explorer has an identifiable icon resource"
        );
        assert_eq!(art.pixels().len(), SIDE * SIDE);
        assert!(art.pixels().iter().any(|pixel| pixel >> 24 == 0));
        assert!(art.pixels().iter().any(|pixel| pixel >> 24 != 0));
        assert!(art.pixels().iter().all(|pixel| {
            let [b, g, r, a] = pixel.to_le_bytes();
            b <= a && g <= a && r <= a
        }));
    }

    #[test]
    fn loading_an_app_artwork_does_not_change_any_builtin_identity_or_order() {
        let root = temp_dir();
        let executable = root.join("Missing.exe");
        std::fs::write(&executable, []).unwrap();
        let mut layout = Layout::default();
        let key = layout
            .pin(Program::resolve(&executable).unwrap(), 0)
            .unwrap();
        let scene = crate::scene::Scene::from_layout(&layout);

        assert_eq!(scene.key(0), Some(Key::Builtin(Builtin::Start)));
        assert_eq!(scene.handle(key), Some(7));
        assert!(scene.pin_art(7).is_some_and(PinArt::is_badge));

        std::fs::remove_dir_all(root).unwrap();
    }
}
