use super::*;
use std::{ffi::c_void, os::windows::ffi::OsStringExt, ptr::null_mut};
use windows_sys::Win32::{
    Graphics::Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED},
    UI::Controls::Dialogs::*,
};

pub(super) fn disable_editor_transitions(hwnd: HWND) -> Result<(), String> {
    // SW_HIDE clears WS_VISIBLE before the compositor finishes its transition.
    // DwmFlush alone does not cancel that animation. Apply this to our editor
    // HWND only; it lasts until destruction and changes no system preference.
    let disabled: BOOL = 1;
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&disabled as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
    };
    if result < 0 {
        Err(format!("关闭截图面板过渡失败（HRESULT 0x{:08X}），请重试捕获。", result as u32))
    } else {
        Ok(())
    }
}

pub(super) struct ScreenCapture;

unsafe extern "system" fn monitor(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let out = &mut *(data as *mut Vec<Display>);
    let mut info: MONITORINFO = zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(handle, &mut info) == 0 {
        return 0;
    }
    out.push(Display {
        bounds: ScreenRect {
            left: info.rcMonitor.left,
            top: info.rcMonitor.top,
            right: info.rcMonitor.right,
            bottom: info.rcMonitor.bottom,
        },
        primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
    });
    1
}

impl CaptureBackend for ScreenCapture {
    fn displays(&self) -> Result<Vec<Display>, String> {
        let mut displays = Vec::<Display>::new();
        if unsafe {
            EnumDisplayMonitors(
                0,
                null(),
                Some(monitor),
                (&mut displays as *mut Vec<Display>) as isize,
            )
        } == 0
        {
            return Err(system_error("枚举显示器"));
        }
        displays.sort_by_key(|d| (!d.primary, d.bounds.left, d.bounds.top));
        if displays.is_empty() {
            return Err("当前会话没有可捕获的显示器。".to_owned());
        }
        Ok(displays)
    }

    fn capture(&self, display: Display) -> Result<RgbaImage, String> {
        let (width, height) = display.bounds.dimensions()?;
        // Hot-plug changes cannot silently redirect an earlier selection.
        if !self.displays()?.iter().any(|d| d.bounds == display.bounds) {
            return Err("显示器布局已变化，请重新选择显示器再捕获。".to_owned());
        }
        if unsafe { DwmFlush() } < 0 {
            return Err("等待桌面合成刷新失败，请重试捕获。".to_owned());
        }
        let size = width as usize * height as usize * 4;
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(size)
            .map_err(|_| "捕获内存不足。".to_owned())?;
        unsafe {
            let screen = ScreenDc(GetDC(0));
            if screen.0 == 0 {
                return Err(system_error("获取屏幕绘图上下文"));
            }
            let dc = MemoryDc(CreateCompatibleDC(screen.0));
            if dc.0 == 0 {
                return Err(system_error("创建捕获绘图上下文"));
            }
            let info = bitmap_info(width, height);
            let mut bits: *mut c_void = null_mut();
            let bitmap = Bitmap(CreateDIBSection(
                screen.0,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                0,
                0,
            ));
            if bitmap.0 == 0 || bits.is_null() {
                return Err(system_error("创建捕获位图"));
            }
            let selected = Selected::new(dc.0, bitmap.0)?;
            if BitBlt(
                dc.0,
                0,
                0,
                width as i32,
                height as i32,
                screen.0,
                display.bounds.left,
                display.bounds.top,
                SRCCOPY | CAPTUREBLT,
            ) == 0
            {
                return Err(system_error("捕获屏幕"));
            }
            if GdiFlush() == 0 {
                return Err(system_error("完成捕获绘制"));
            }
            append_rgba(
                &mut rgba,
                std::slice::from_raw_parts(bits.cast::<u8>(), size),
            );
            drop(selected);
        }
        RgbaImage::new(width, height, rgba).map_err(|e| e.to_string())
    }
}

pub(super) fn append_rgba(out: &mut Vec<u8>, bgra: &[u8]) {
    for p in bgra.chunks_exact(4) {
        out.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
}

pub(super) fn bitmap_info(width: u32, height: u32) -> BITMAPINFO {
    let mut info: BITMAPINFO = unsafe { zeroed() };
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width as i32;
    info.bmiHeader.biHeight = -(height as i32);
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    info
}

struct ScreenDc(HDC);
impl Drop for ScreenDc {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { ReleaseDC(0, self.0) };
        }
    }
}
pub(super) struct MemoryDc(pub HDC);
impl Drop for MemoryDc {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { DeleteDC(self.0) };
        }
    }
}
pub(super) struct Bitmap(pub HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { DeleteObject(self.0) };
        }
    }
}
pub(super) struct Selected {
    dc: HDC,
    old: HGDIOBJ,
}
impl Selected {
    pub fn new(dc: HDC, object: HGDIOBJ) -> Result<Self, String> {
        let old = unsafe { SelectObject(dc, object) };
        if old == 0 || old == -1 {
            Err(system_error("选择绘图对象"))
        } else {
            Ok(Self { dc, old })
        }
    }
}
impl Drop for Selected {
    fn drop(&mut self) {
        unsafe { SelectObject(self.dc, self.old) };
    }
}

unsafe extern "system" fn save_dialog_hook(_: HWND, _: u32, _: WPARAM, _: LPARAM) -> usize {
    // Select the standard Win32 dialog without a Shell view/COM host. Leave
    // its native controls, filename validation and keyboard handling intact.
    0
}

pub(super) fn choose_png(owner: HWND) -> Result<Option<PathBuf>, String> {
    let mut filename = vec![0u16; 32_768];
    let initial = wide("HarborDesk-capture.png");
    filename[..initial.len()].copy_from_slice(&initial);
    let filter = wide("PNG 图像 (*.png)\0*.png\0\0");
    let title = wide("另存 PNG（须使用新文件名）");
    let extension = wide("png");
    let mut dialog: OPENFILENAMEW = unsafe { zeroed() };
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = owner;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = 1;
    dialog.lpstrFile = filename.as_mut_ptr();
    dialog.nMaxFile = filename.len() as u32;
    dialog.lpstrTitle = title.as_ptr();
    dialog.lpstrDefExt = extension.as_ptr();
    dialog.lpfnHook = Some(save_dialog_hook);
    dialog.Flags = OFN_ENABLEHOOK
        | OFN_LONGNAMES
        | OFN_PATHMUSTEXIST
        | OFN_NOCHANGEDIR
        | OFN_HIDEREADONLY
        | OFN_NOREADONLYRETURN
        | OFN_DONTADDTORECENT;
    if unsafe { GetSaveFileNameW(&mut dialog) } == 0 {
        let code = unsafe { CommDlgExtendedError() };
        return if code == 0 {
            Ok(None)
        } else {
            Err(format!("打开另存对话框失败（代码 {code}）。"))
        };
    }
    let length = filename
        .iter()
        .position(|&u| u == 0)
        .ok_or("另存路径过长。")?;
    let path = PathBuf::from(std::ffi::OsString::from_wide(&filename[..length]));
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        return Err("请使用 .png 扩展名另存图像。".to_owned());
    }
    Ok(Some(path))
}
