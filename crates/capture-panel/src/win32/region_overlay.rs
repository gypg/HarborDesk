//! Native frozen-display region selection overlay (`HarborDesk.CaptureRegion.v1`).
//!
//! Aligned 1:1 to physical display coordinates under Per-Monitor DPI v2. Never
//! modifies system settings or captures pixels on its own; it receives the
//! frozen `RgbaImage` from `win32::finish_capture` and returns either a
//! losslessly cropped region or a clean cancellation that preserves prior edits.

use super::*;
use crate::region::{self, RegionSelection};
use std::sync::OnceLock;

const WDA_EXCLUDEFROMCAPTURE_FLAG: u32 = 0x0000_0011;
const WM_PRINTCLIENT_MSG: u32 = 0x0318;

struct OverlayState {
    owner: HWND,
    restore_visible: bool,
    selection: RegionSelection,
    bright_bgra: Vec<u8>,
    dimmed_bgra: Vec<u8>,
    font: HFONT,
    finished: bool,
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        if self.font != 0 {
            unsafe { DeleteObject(self.font) };
            self.font = 0;
        }
    }
}

unsafe fn overlay_mut<'a>(hwnd: HWND) -> Option<&'a mut OverlayState> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState).as_mut()
}

fn ensure_overlay_class() -> Result<(), String> {
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| {
            let module = unsafe { GetModuleHandleW(null()) };
            let name = wide(crate::REGION_OVERLAY_CLASS);
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                lpfnWndProc: Some(overlay_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: module,
                hIcon: 0,
                hCursor: unsafe { LoadCursorW(0, IDC_CROSS) },
                hbrBackground: 0,
                lpszMenuName: null(),
                lpszClassName: name.as_ptr(),
            };
            if unsafe { RegisterClassW(&wc) } == 0
                && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
            {
                return Err(system_error("注册区域截图遮罩窗口类"));
            }
            Ok(())
        })
        .clone()
}

pub(super) fn create_overlay(
    owner: HWND,
    display: Display,
    source: RgbaImage,
    restore_visible: bool,
) -> Result<HWND, String> {
    ensure_overlay_class()?;
    let (w, h) = display.bounds.dimensions()?;
    let selection = RegionSelection::new(display, source)?;
    let bright_bgra = geometry::bgra(selection.source())?;
    let dimmed_bgra = region::dimmed_bgra(&bright_bgra)?;
    let font = unsafe {
        CreateFontW(
            -px(13, dpi(owner)),
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        )
    };
    let boxed = Box::new(OverlayState {
        owner,
        restore_visible,
        selection,
        bright_bgra,
        dimmed_bgra,
        font,
        finished: false,
    });
    let raw = Box::into_raw(boxed);
    let module = unsafe { GetModuleHandleW(null()) };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            wide(crate::REGION_OVERLAY_CLASS).as_ptr(),
            wide("HarborDock 区域截图").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            display.bounds.left,
            display.bounds.top,
            w as i32,
            h as i32,
            0,
            0,
            module,
            raw.cast(),
        )
    };
    if hwnd == 0 {
        unsafe { drop(Box::from_raw(raw)) };
        return Err(system_error("创建区域截图遮罩窗口"));
    }
    // Best-effort exclude the overlay itself from downstream screen capture.
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE_FLAG);
    }
    if restore_visible {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
        }
    }
    Ok(hwnd)
}

pub(super) fn destroy_overlay(hwnd: HWND) {
    if hwnd != 0 && unsafe { IsWindow(hwnd) } != 0 {
        if let Some(st) = unsafe { overlay_mut(hwnd) } {
            st.finished = true;
        }
        unsafe { DestroyWindow(hwnd) };
    }
}

pub(super) fn paint_overlay_to_dc(hwnd: HWND, target_dc: HDC) {
    let Some(st) = (unsafe { overlay_mut(hwnd) }) else {
        return;
    };
    let mut client: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut client) };
    let cw = (client.right - client.left).max(1);
    let ch = (client.bottom - client.top).max(1);
    let (sw, sh) = st.selection.dimensions();
    let info = backend::bitmap_info(sw, sh);

    // Double-buffer in a compatible DC so dragging never flickers.
    let mem_dc = unsafe { CreateCompatibleDC(target_dc) };
    let bmp = if mem_dc != 0 {
        unsafe { CreateCompatibleBitmap(target_dc, cw, ch) }
    } else {
        0
    };
    let (dc, old_bmp, buffered) = if mem_dc != 0 && bmp != 0 {
        let prev = unsafe { SelectObject(mem_dc, bmp) };
        (mem_dc, prev, true)
    } else {
        if bmp != 0 {
            unsafe { DeleteObject(bmp) };
        }
        if mem_dc != 0 {
            unsafe { DeleteDC(mem_dc) };
        }
        (target_dc, 0, false)
    };

    unsafe {
        SetStretchBltMode(dc, COLORONCOLOR);
        // 1. Full dimmed backdrop.
        StretchDIBits(
            dc,
            0,
            0,
            cw,
            ch,
            0,
            0,
            sw as i32,
            sh as i32,
            st.dimmed_bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );

        // 2. Spotlight original pixels inside the live selection via clip rect
        //    so top-down DIB coordinates never invert or drift.
        if let Some(sel) = st.selection.selection_local() {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, sel.left, sel.top, sel.right, sel.bottom);
            StretchDIBits(
                dc,
                0,
                0,
                cw,
                ch,
                0,
                0,
                sw as i32,
                sh as i32,
                st.bright_bgra.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if saved != 0 {
                RestoreDC(dc, saved);
            }

            // High-contrast double outline (accent outer + white inner).
            let outer_brush = CreateSolidBrush(0x00F6_823B); // RGB(59, 130, 246)
            let outer = RECT {
                left: sel.left,
                top: sel.top,
                right: sel.right,
                bottom: sel.bottom,
            };
            if outer_brush != 0 {
                FrameRect(dc, &outer, outer_brush);
                if sel.width() > 2 && sel.height() > 2 {
                    let mid = RECT {
                        left: sel.left + 1,
                        top: sel.top + 1,
                        right: sel.right - 1,
                        bottom: sel.bottom - 1,
                    };
                    FrameRect(dc, &mid, outer_brush);
                }
                DeleteObject(outer_brush);
            }
            if sel.width() > 4 && sel.height() > 4 {
                let inner_brush = CreateSolidBrush(0x00FF_FFFF);
                if inner_brush != 0 {
                    let inner = RECT {
                        left: sel.left + 2,
                        top: sel.top + 2,
                        right: sel.right - 2,
                        bottom: sel.bottom - 2,
                    };
                    FrameRect(dc, &inner, inner_brush);
                    DeleteObject(inner_brush);
                }
            }
        }

        // 3. Draw HUD pill with exact physical size/coordinates or instructions.
        let label = wide(&st.selection.hud_label());
        let old_font = if st.font != 0 {
            SelectObject(dc, st.font)
        } else {
            0
        };
        let mut measure = RECT {
            left: 0,
            top: 0,
            right: (cw - 24).max(160),
            bottom: 0,
        };
        DrawTextW(
            dc,
            label.as_ptr(),
            -1,
            &mut measure,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        let pad_x = 10;
        let pad_y = 5;
        let pill_w = ((measure.right - measure.left) + pad_x * 2).min((cw - 8).max(40));
        let pill_h = (measure.bottom - measure.top) + pad_y * 2;
        let (pill_x, pill_y) = if let Some(sel) = st.selection.selection_local() {
            let x = sel.left.clamp(4, (cw - pill_w - 4).max(4));
            let y = if sel.top >= pill_h + 8 {
                sel.top - pill_h - 6
            } else if sel.bottom + pill_h + 8 <= ch {
                sel.bottom + 6
            } else {
                (sel.top + 6).clamp(4, (ch - pill_h - 4).max(4))
            };
            (x, y)
        } else {
            (((cw - pill_w) / 2).max(4), 16.min((ch - pill_h - 4).max(4)))
        };
        let pill = RECT {
            left: pill_x,
            top: pill_y,
            right: (pill_x + pill_w).min(cw - 4).max(pill_x + 1),
            bottom: (pill_y + pill_h).min(ch - 4).max(pill_y + 1),
        };
        let bg = CreateSolidBrush(0x0024_1B16); // deep slate RGB(22, 27, 36)
        if bg != 0 {
            FillRect(dc, &pill, bg);
            DeleteObject(bg);
        }
        let border = CreateSolidBrush(0x0090_6848);
        if border != 0 {
            FrameRect(dc, &pill, border);
            DeleteObject(border);
        }
        let mut text_rect = RECT {
            left: pill.left + pad_x,
            top: pill.top + pad_y,
            right: (pill.right - pad_x).max(pill.left + 1),
            bottom: (pill.bottom - pad_y).max(pill.top + 1),
        };
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00FA_F8F5);
        DrawTextW(
            dc,
            label.as_ptr(),
            -1,
            &mut text_rect,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        if old_font != 0 {
            SelectObject(dc, old_font);
        }

        if buffered {
            BitBlt(target_dc, 0, 0, cw, ch, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old_bmp);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
    }
}

fn commit_selection(hwnd: HWND, rect: Option<Rect>) {
    let extracted = {
        let Some(st) = (unsafe { overlay_mut(hwnd) }) else {
            return;
        };
        if st.finished {
            return;
        }
        match st.selection.extract(rect) {
            Ok((image, phys)) => {
                st.finished = true;
                Some((st.owner, st.restore_visible, Ok((image, phys))))
            }
            Err(err) => {
                st.finished = true;
                Some((st.owner, st.restore_visible, Err(err)))
            }
        }
    };
    if unsafe { GetCapture() } == hwnd {
        unsafe { ReleaseCapture() };
    }
    unsafe { DestroyWindow(hwnd) };
    if let Some((owner, restore_visible, outcome)) = extracted {
        match outcome {
            Ok((image, phys)) => super::accept_region_capture(owner, image, phys, restore_visible),
            Err(err) => super::fail_region_capture(owner, err, restore_visible),
        }
    }
}

fn cancel_overlay(hwnd: HWND) {
    let info = {
        let Some(st) = (unsafe { overlay_mut(hwnd) }) else {
            return;
        };
        if st.finished {
            return;
        }
        st.finished = true;
        (st.owner, st.restore_visible)
    };
    if unsafe { GetCapture() } == hwnd {
        unsafe { ReleaseCapture() };
    }
    unsafe { DestroyWindow(hwnd) };
    super::cancel_region_capture(info.0, info.1);
}

unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            1
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            paint_overlay_to_dc(hwnd, dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_PRINTCLIENT_MSG => {
            if wp != 0 {
                paint_overlay_to_dc(hwnd, wp as HDC);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let p = point(lp);
            if let Some(st) = overlay_mut(hwnd) {
                st.selection.begin(p);
                if IsWindowVisible(hwnd) != 0 {
                    SetCapture(hwnd);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSEMOVE => {
            let p = point(lp);
            if let Some(st) = overlay_mut(hwnd) {
                if st.selection.motion(p) {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            let p = point(lp);
            let done = overlay_mut(hwnd).and_then(|st| st.selection.finish(p));
            if let Some(rect) = done {
                commit_selection(hwnd, Some(rect));
            } else {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_RBUTTONDOWN => {
            let had_drag = overlay_mut(hwnd).is_some_and(|st| st.selection.cancel_drag());
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if had_drag {
                InvalidateRect(hwnd, null(), 0);
            } else {
                cancel_overlay(hwnd);
            }
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if let Some(st) = overlay_mut(hwnd) {
                if st.selection.is_dragging() {
                    st.selection.cancel_drag();
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_KEYDOWN => {
            let key = wp as u16;
            let shift = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            let step = if shift { 10 } else { 1 };
            match key {
                VK_ESCAPE => {
                    cancel_overlay(hwnd);
                    0
                }
                VK_RETURN => {
                    let sel = overlay_mut(hwnd).and_then(|st| st.selection.selection_local());
                    commit_selection(hwnd, sel);
                    0
                }
                VK_LEFT => {
                    if overlay_mut(hwnd).is_some_and(|st| st.selection.nudge(-step, 0, false)) {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    0
                }
                VK_RIGHT => {
                    if overlay_mut(hwnd).is_some_and(|st| st.selection.nudge(step, 0, false)) {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    0
                }
                VK_UP => {
                    if overlay_mut(hwnd).is_some_and(|st| st.selection.nudge(0, -step, false)) {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    0
                }
                VK_DOWN => {
                    if overlay_mut(hwnd).is_some_and(|st| st.selection.nudge(0, step, false)) {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
        WM_CLOSE => {
            cancel_overlay(hwnd);
            0
        }
        WM_DESTROY => {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            let pending_cancel = overlay_mut(hwnd).and_then(|st| {
                if !st.finished {
                    st.finished = true;
                    Some((st.owner, st.restore_visible))
                } else {
                    None
                }
            });
            if let Some((owner, restore_visible)) = pending_cancel {
                super::cancel_region_capture(owner, restore_visible);
            }
            0
        }
        WM_NCDESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut OverlayState;
            if !ptr.is_null() {
                let st = Box::from_raw(ptr);
                super::detach_region_overlay(st.owner, hwnd);
                drop(st);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    const GR_GDIOBJECTS: u32 = 0;

    #[link(name = "user32")]
    extern "system" {
        fn GetGuiResources(hProcess: HANDLE, uiFlags: u32) -> u32;
    }

    #[test]
    fn small_selection_paint_does_not_leak_gdi_brushes() {
        let display = Display {
            bounds: ScreenRect {
                left: 0,
                top: 0,
                right: 64,
                bottom: 64,
            },
            primary: true,
        };
        let source = RgbaImage::new(64, 64, vec![0x80; 64 * 64 * 4]).expect("test image");
        let hwnd = create_overlay(0, display, source, false).expect("create hidden overlay");
        unsafe {
            let st = overlay_mut(hwnd).expect("overlay state");
            st.selection.begin(Point::new(10, 10));
            st.selection.motion(Point::new(13, 13));
            let sel = st.selection.selection_local().expect("small selection");
            assert!(sel.width() <= 4 && sel.height() <= 4);

            let screen_dc = GetDC(0);
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, 64, 64);
            let old = SelectObject(mem_dc, bmp);
            ReleaseDC(0, screen_dc);

            paint_overlay_to_dc(hwnd, mem_dc);
            let process = GetCurrentProcess();
            let before = GetGuiResources(process, GR_GDIOBJECTS);
            for _ in 0..32 {
                paint_overlay_to_dc(hwnd, mem_dc);
            }
            let after = GetGuiResources(process, GR_GDIOBJECTS);

            SelectObject(mem_dc, old);
            DeleteObject(bmp);
            DeleteDC(mem_dc);
            destroy_overlay(hwnd);

            assert!(
                after <= before + 2,
                "small selection paint leaked GDI objects: before={before}, after={after}"
            );
        }
    }
}
