//! Read-only IDesktopWallpaper + GDI+ decoding. Only getter slots are callable.
use crate::optics::Image;
use std::{
    ffi::c_void,
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::RECT,
        System::Com::*,
        UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        },
    },
};
#[repr(C)]
struct Desktop {
    v: *const Vtable,
}
#[repr(C)]
struct Vtable {
    query: *const c_void,
    add: *const c_void,
    release: unsafe extern "system" fn(*mut Desktop) -> u32,
    set_wallpaper: *const c_void,
    wallpaper: unsafe extern "system" fn(*mut Desktop, *const u16, *mut *mut u16) -> i32,
    monitor_id: unsafe extern "system" fn(*mut Desktop, u32, *mut *mut u16) -> i32,
    count: unsafe extern "system" fn(*mut Desktop, *mut u32) -> i32,
    rect: unsafe extern "system" fn(*mut Desktop, *const u16, *mut RECT) -> i32,
    set_color: *const c_void,
    color: unsafe extern "system" fn(*mut Desktop, *mut u32) -> i32,
    set_position: *const c_void,
    position: unsafe extern "system" fn(*mut Desktop, *mut u32) -> i32,
}
struct Connection {
    p: *mut Desktop,
    uninit: bool,
}
impl Drop for Connection {
    fn drop(&mut self) {
        unsafe {
            ((*(*self.p).v).release)(self.p);
            if self.uninit {
                CoUninitialize();
            }
        }
    }
}
fn hr(value: i32) -> Result<(), String> {
    if value < 0 {
        Err(format!("壁纸读取 HRESULT {value:#x}"))
    } else {
        Ok(())
    }
}
fn string(call: impl FnOnce(*mut *mut u16) -> i32) -> Result<Vec<u16>, String> {
    let mut p = null_mut();
    let result = call(&mut p);
    let out = (|| {
        hr(result)?;
        if p.is_null() {
            return Err("壁纸返回空路径".into());
        }
        let mut n = 0;
        unsafe {
            while n < 32768 && *p.add(n) != 0 {
                n += 1;
            }
        }
        if n >= 32768 {
            return Err("壁纸路径过长".into());
        }
        Ok(unsafe { std::slice::from_raw_parts(p, n + 1) }.to_vec())
    })();
    if !p.is_null() {
        unsafe { CoTaskMemFree(p.cast()) }
    }
    out
}
#[derive(Clone)]
struct Monitor {
    rect: RECT,
    image: Image,
    original: [u32; 2],
}
#[derive(Clone)]
pub(super) struct Wallpaper {
    monitors: Vec<Monitor>,
    position: u32,
    color: u32,
}
impl Wallpaper {
    pub(super) fn load() -> Result<Self, String> {
        unsafe {
            let init = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
            // An existing MTA can still call this read-only COM server.
            if init < 0 && init != 0x80010106u32 as i32 {
                hr(init)?;
            }
            let cls = GUID {
                data1: 0xc2cf3110,
                data2: 0x460e,
                data3: 0x4fc1,
                data4: [0xb9, 0xd0, 0x8a, 0x1c, 0x0c, 0x9c, 0xc4, 0xbd],
            };
            let iid = GUID {
                data1: 0xb92b56a9,
                data2: 0x8b55,
                data3: 0x4e14,
                data4: [0x9a, 0x89, 0x01, 0x99, 0xbb, 0xb6, 0xf9, 0x3b],
            };
            let mut raw = null_mut();
            let result = CoCreateInstance(
                &cls,
                null_mut(),
                CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER,
                &iid,
                &mut raw,
            );
            if result < 0 || raw.is_null() {
                if init >= 0 {
                    CoUninitialize();
                }
                hr(result)?;
                return Err("壁纸 COM 对象为空".into());
            }
            let c = Connection {
                p: raw.cast(),
                uninit: init >= 0,
            };
            let v = &*(*c.p).v;
            let mut count = 0;
            hr((v.count)(c.p, &mut count))?;
            if count == 0 || count > 32 {
                return Err("壁纸显示器数量无效".into());
            }
            let mut position = 0;
            hr((v.position)(c.p, &mut position))?;
            if position > 5 {
                return Err("壁纸位置模式未知".into());
            }
            let mut color = 0;
            hr((v.color)(c.p, &mut color))?;
            let color = (color & 0xff) << 16 | (color & 0xff00) | (color >> 16 & 0xff);
            let mut monitors = Vec::new();
            for index in 0..count {
                let id = string(|out| (v.monitor_id)(c.p, index, out))?;
                let mut rect: RECT = zeroed();
                hr((v.rect)(c.p, id.as_ptr(), &mut rect))?;
                if rect.left >= rect.right || rect.top >= rect.bottom {
                    return Err("壁纸显示器矩形无效".into());
                }
                let path = string(|out| (v.wallpaper)(c.p, id.as_ptr(), out))?;
                if path.len() < 2 {
                    return Err("当前显示器没有可读静态壁纸".into());
                }
                let (image, original) = decode(&path)?;
                monitors.push(Monitor {
                    rect,
                    image,
                    original,
                });
            }
            Ok(Self {
                monitors,
                position,
                color,
            })
        }
    }
    pub(super) fn crop(&self, rect: RECT, width: usize, height: usize) -> Result<Image, String> {
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let sx = rect.left as f64
                    + (x as f64 + 0.5) * (rect.right - rect.left) as f64 / width as f64;
                let sy = rect.top as f64
                    + (y as f64 + 0.5) * (rect.bottom - rect.top) as f64 / height as f64;
                let Some(m) = self.monitors.iter().find(|m| {
                    sx >= m.rect.left as f64
                        && sx < m.rect.right as f64
                        && sy >= m.rect.top as f64
                        && sy < m.rect.bottom as f64
                }) else {
                    pixels.push(self.color);
                    continue;
                };
                let area = if self.position == 5 {
                    unsafe {
                        RECT {
                            left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                            top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                            right: GetSystemMetrics(SM_XVIRTUALSCREEN)
                                + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                            bottom: GetSystemMetrics(SM_YVIRTUALSCREEN)
                                + GetSystemMetrics(SM_CYVIRTUALSCREEN),
                        }
                    }
                } else {
                    m.rect
                };
                let (aw, ah) = (
                    (area.right - area.left) as f64,
                    (area.bottom - area.top) as f64,
                );
                // Decoded images retain the original dimensions separately via scale.
                let (iw, ih) = (m.original[0] as f64, m.original[1] as f64);
                let (mx, my) = (sx - area.left as f64, sy - area.top as f64);
                let (ix, iy) = match self.position {
                    2 => (mx / aw * iw, my / ah * ih),
                    3 | 4 | 5 => {
                        let k = if self.position == 3 {
                            (aw / iw).min(ah / ih)
                        } else {
                            (aw / iw).max(ah / ih)
                        };
                        ((mx - (aw - iw * k) / 2.) / k, (my - (ah - ih * k) / 2.) / k)
                    }
                    // Center/tile need source pixel dimensions; decode keeps them.
                    1 => (mx.rem_euclid(iw), my.rem_euclid(ih)),
                    _ => (mx - (aw - iw) / 2., my - (ah - ih) / 2.),
                };
                pixels.push(if ix < 0. || iy < 0. || ix >= iw || iy >= ih {
                    self.color
                } else {
                    m.image.sample(
                        ix * m.image.width as f64 / iw,
                        iy * m.image.height as f64 / ih,
                    )
                });
            }
        }
        Image::new(width, height, pixels)
    }
}
#[repr(C)]
struct Startup {
    version: u32,
    callback: *mut c_void,
    suppress_thread: i32,
    suppress_codecs: i32,
}
#[repr(C)]
struct BitmapData {
    width: u32,
    height: u32,
    stride: i32,
    format: i32,
    scan: *mut u8,
    reserved: usize,
}
#[link(name = "gdiplus")]
unsafe extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const Startup, output: *mut c_void) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateBitmapFromFile(path: *const u16, image: *mut *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
    fn GdipBitmapLockBits(
        image: *mut c_void,
        rect: *const RECT,
        flags: u32,
        format: i32,
        data: *mut BitmapData,
    ) -> i32;
    fn GdipBitmapUnlockBits(image: *mut c_void, data: *const BitmapData) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
}
struct Decoder(usize);
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) }
    }
}
struct Bitmap(*mut c_void);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.0);
        }
    }
}
fn gdip(code: i32) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("壁纸图像解码状态 {code}"))
    }
}
fn decode(path: &[u16]) -> Result<(Image, [u32; 2]), String> {
    unsafe {
        let mut token = 0;
        gdip(GdiplusStartup(
            &mut token,
            &Startup {
                version: 1,
                callback: null_mut(),
                suppress_thread: 0,
                suppress_codecs: 0,
            },
            null_mut(),
        ))?;
        let _decoder = Decoder(token);
        let mut raw = null_mut();
        gdip(GdipCreateBitmapFromFile(path.as_ptr(), &mut raw))?;
        let image = Bitmap(raw);
        let (mut width, mut height) = (0, 0);
        gdip(GdipGetImageWidth(image.0, &mut width))?;
        gdip(GdipGetImageHeight(image.0, &mut height))?;
        if width == 0
            || height == 0
            || width > 16384
            || height > 16384
            || width as u64 * height as u64 > 64 * 1024 * 1024
        {
            return Err("壁纸图像超出解码上限".into());
        }
        let rect = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        let mut data: BitmapData = zeroed();
        // GDI+ Rect is X/Y/Width/Height: origin is zero, so this matches RECT here.
        gdip(GdipBitmapLockBits(image.0, &rect, 1, 0x26200a, &mut data))?;
        let (w, h) = if width.max(height) > 2048 {
            let k = 2048. / width.max(height) as f64;
            (
                ((width as f64 * k).round() as usize).max(1),
                ((height as f64 * k).round() as usize).max(1),
            )
        } else {
            (width as usize, height as usize)
        };
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            let sy = y * height as usize / h;
            let row = data.scan.offset(sy as isize * data.stride as isize) as *const u32;
            for x in 0..w {
                pixels.push(*row.add(x * width as usize / w) & 0xffffff);
            }
        }
        let unlocked = GdipBitmapUnlockBits(image.0, &data);
        gdip(unlocked)?;
        Ok((Image::new(w, h, pixels)?, [width, height]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(position: u32) -> Wallpaper {
        Wallpaper {
            monitors: vec![Monitor {
                rect: RECT {
                    left: -2,
                    top: 0,
                    right: 2,
                    bottom: 2,
                },
                image: Image::new(2, 2, vec![0xff0000, 0x00ff00, 0x0000ff, 0xffffff]).unwrap(),
                original: [2, 2],
            }],
            position,
            color: 0x123456,
        }
    }
    #[test]
    fn center_tile_stretch_fit_fill_respect_negative_monitor_origins() {
        let rect = RECT {
            left: -2,
            top: 0,
            right: 2,
            bottom: 2,
        };
        let center = sample(0).crop(rect, 4, 2).unwrap();
        assert_eq!(center.pixels[0], 0x123456);
        assert_eq!(center.pixels[3], 0x123456);
        let tile = sample(1).crop(rect, 4, 2).unwrap();
        assert_eq!(tile.pixels[0], tile.pixels[2]);
        assert_eq!(tile.pixels[1], tile.pixels[3]);
        let stretch = sample(2).crop(rect, 4, 2).unwrap();
        let fit = sample(3).crop(rect, 4, 2).unwrap();
        let fill = sample(4).crop(rect, 4, 2).unwrap();
        assert_eq!(fit, center);
        assert_ne!(stretch.pixels, fill.pixels);
        assert!(fill.pixels.iter().all(|p| *p != 0x123456));
        let outside = sample(4)
            .crop(
                RECT {
                    left: 50,
                    top: 50,
                    right: 52,
                    bottom: 52,
                },
                2,
                2,
            )
            .unwrap();
        assert!(outside.pixels.iter().all(|p| *p == 0x123456));
    }
    #[test]
    fn gdi_plus_decodes_an_explicit_private_bmp_and_releases_file() {
        // A tiny top-down BMP validates the actual OS decoder and BGRA ABI.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("style42-decode-{}-{nonce}.bmp", std::process::id()));
        let mut bytes = Vec::new();
        bytes.extend(b"BM");
        bytes.extend(70u32.to_le_bytes());
        bytes.extend([0u8; 4]);
        bytes.extend(54u32.to_le_bytes());
        bytes.extend(40u32.to_le_bytes());
        bytes.extend(2i32.to_le_bytes());
        bytes.extend((-2i32).to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(32u16.to_le_bytes());
        bytes.extend([0u8; 24]);
        for p in [0xffff0000u32, 0xff00ff00, 0xff0000ff, 0xffffffff] {
            bytes.extend(p.to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let result = decode(&wide);
        std::fs::remove_file(&path).unwrap();
        let (image, original) = result.unwrap();
        assert_eq!(original, [2, 2]);
        assert_eq!(image.pixels, vec![0xff0000, 0x00ff00, 0x0000ff, 0xffffff]);
        assert!(decode(&wide).is_err());
    }
}
