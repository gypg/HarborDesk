//! Render only the hidden window belonging to this process, never the desktop.
use super::*;
use crate::model::Tab;
use std::{ffi::c_void, fs::OpenOptions, io::Write};
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODA_DRAWENTIRE};

/// The system EDIT resets the viewport while printing. Give it a client-sized
/// origin-zero bitmap, then composite its real painted pixels into the parent.
unsafe fn edit_pixels(child: HWND, dst: HDC, w: i32, h: i32) {
    let dc = CreateCompatibleDC(dst);
    if dc == 0 {
        return;
    }
    let surface = CreateCompatibleBitmap(dst, w, h);
    if surface != 0 {
        let old = SelectObject(dc, surface);
        BitBlt(dc, 0, 0, w, h, dst, 0, 0, SRCCOPY);
        SendMessageW(
            child,
            WM_PRINTCLIENT,
            dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
        BitBlt(dst, 0, 0, w, h, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old);
        DeleteObject(surface);
    }
    DeleteDC(dc);
}

pub(super) fn save(h: HWND, path: &Path) -> Result<(), String> {
    unsafe {
        let mut rect: RECT = zeroed();
        if GetClientRect(h, &mut rect) == 0
            || !(1..=8192).contains(&rect.right)
            || !(1..=8192).contains(&rect.bottom)
        {
            return Err("无效的控制中心尺寸".into());
        }
        let (w, hgt) = (rect.right, rect.bottom);
        let dc = CreateCompatibleDC(0);
        if dc == 0 {
            return Err("创建绘图上下文失败".into());
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -hgt,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bitmap == 0 || bits.is_null() {
            if bitmap != 0 {
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
            return Err("创建位图失败".into());
        }
        let old = SelectObject(dc, bitmap);
        let visual_home = app(|a| a.visual && a.model.tab == Tab::Home).unwrap_or(false);
        let tray = tray_page::active();
        let background = if visual_home || tray_page::dark() {
            app(|a| a.visual_brush).unwrap_or(0)
        } else {
            0
        };
        FillRect(
            dc,
            &rect,
            if background != 0 {
                background
            } else {
                GetSysColorBrush(COLOR_BTNFACE)
            },
        );
        if tray {
            tray_page::background(h, dc);
        }
        for id in IDS {
            let child = GetDlgItem(h, id);
            if child == 0 || GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE == 0 {
                continue;
            }
            let mut pos: RECT = zeroed();
            GetWindowRect(child, &mut pos);
            let mut pt = POINT {
                x: pos.left,
                y: pos.top,
            };
            ScreenToClient(h, &mut pt);
            let saved = SaveDC(dc);
            if saved != 0 {
                SetViewportOrgEx(dc, pt.x, pt.y, std::ptr::null_mut());
                IntersectClipRect(dc, 0, 0, pos.right - pos.left, pos.bottom - pos.top);
                if (visual_home && visual::is_drawn(id)) || (tray && tray_page::owner(id)) {
                    // WM_PRINT on an owner-draw button asks the button
                    // procedure for its default face, not WM_DRAWITEM.  Feed
                    // the same DRAWITEMSTRUCT the live message loop would get.
                    let item = DRAWITEMSTRUCT {
                        CtlType: 0,
                        CtlID: id as u32,
                        itemID: 0,
                        itemAction: ODA_DRAWENTIRE,
                        itemState:
                            if windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(
                                child,
                            ) == 0
                            {
                                windows_sys::Win32::UI::Controls::ODS_DISABLED
                            } else {
                                0
                            },
                        hwndItem: child,
                        hDC: dc,
                        rcItem: RECT {
                            left: 0,
                            top: 0,
                            right: pos.right - pos.left,
                            bottom: pos.bottom - pos.top,
                        },
                        itemData: 0,
                    };
                    if tray {
                        tray_page::draw(h, &item);
                    } else {
                        visual::paint(h, &item);
                    }
                } else if tray && id == tray_page::FILTER {
                    edit_pixels(child, dc, pos.right - pos.left, pos.bottom - pos.top);
                } else {
                    SendMessageW(
                        child,
                        WM_PRINT,
                        dc as usize,
                        (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
                    );
                }
                RestoreDC(dc, saved);
            }
        }
        GdiFlush();
        let n = (w * hgt * 4) as usize;
        let pixels = std::slice::from_raw_parts(bits as *const u8, n);
        let result = (|| -> std::io::Result<()> {
            let mut header = [0u8; 54];
            header[..2].copy_from_slice(b"BM");
            for (i, v) in [
                (2, (54 + n) as u32),
                (10, 54),
                (14, 40),
                (18, w as u32),
                (22, (-hgt) as u32),
                (34, n as u32),
            ] {
                header[i..i + 4].copy_from_slice(&v.to_le_bytes())
            }
            header[26] = 1;
            header[28] = 32;
            let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
            f.write_all(&header)?;
            f.write_all(pixels)?;
            f.flush()
        })();
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        result.map_err(|e| e.to_string())
    }
}
