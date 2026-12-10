use super::super::*;
use windows_sys::Win32::UI::Controls::{ODA_DRAWENTIRE, ODS_FOCUS, ODS_SELECTED, WM_MOUSELEAVE};

/// Paint one native owner-draw item into a private bitmap. No screen or user pixels.
unsafe fn pixels(h: HWND, id: usize, flags: u32, d: u32) -> Vec<u32> {
    let w = px(225, d);
    let height = px(34, d);
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bits = std::ptr::null_mut();
    let dc = CreateCompatibleDC(0);
    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
    assert!(dc != 0 && bitmap != 0 && !bits.is_null());
    let old = SelectObject(dc, bitmap);
    let mut item: DRAWITEMSTRUCT = zeroed();
    item.CtlID = LIST as u32;
    item.hwndItem = GetDlgItem(h, LIST);
    item.hDC = dc;
    item.itemID = id as u32;
    item.itemAction = ODA_DRAWENTIRE;
    item.itemState = flags;
    item.rcItem = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: height,
    };
    assert!(tray_page::draw(h, &item));
    GdiFlush();
    let out = std::slice::from_raw_parts(bits.cast::<u32>(), (w * height) as usize).to_vec();
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    out
}

#[test]
fn hover_is_visible_without_selecting_and_never_follows_a_recycled_row() {
    for d in [96, 120, 144, 192] {
        unsafe {
            let _reset = Reset(DPI.with(|v| v.replace(Some(d))));
            let window = Window(create_mode(true, None, true).unwrap());
            let h = window.0;
            action(h, 14);
            app(|a| {
                a.tray
                    .finish(Ok((0..40).map(|n| format!("测试条目 {n}")).collect()))
            });
            render(h);
            let list = GetDlgItem(h, LIST);
            let filter = GetDlgItem(h, FILTER);
            SetFocus(filter);
            for hc in [false, true] {
                app(|a| a.high_contrast = hc);
                // Clearing the previous query preserves its selected item by name.
                // Start each palette on a definite row different from the pointer target.
                assert_eq!(SendMessageW(list, LB_SETCURSEL, 0, 0), 0);
                SendMessageW(list, LB_SETTOPINDEX, 0, 0);
                let mut row: RECT = zeroed();
                assert_ne!(
                    SendMessageW(list, LB_GETITEMRECT, 1, (&mut row as *mut RECT) as isize),
                    -1
                );
                let lp = (((row.top + row.bottom) / 2) as isize) << 16 | 12;
                let normal = pixels(h, 1, 0, d);
                SendMessageW(list, WM_MOUSEMOVE, 0, lp);
                let hot = pixels(h, 1, 0, d);
                let selected = pixels(h, 1, ODS_SELECTED, d);
                let focused = pixels(h, 1, ODS_SELECTED | ODS_FOCUS, d);
                assert!(
                    normal != hot,
                    "{d} DPI hc={hc}: hover row did not change pixels"
                );
                assert!(hot != selected && selected != focused);
                assert_eq!(SendMessageW(list, LB_GETCURSEL, 0, 0), 0);
                assert_eq!(GetFocus(), filter);
                SendMessageW(list, WM_MOUSELEAVE, 0, 0);
                assert!(pixels(h, 1, 0, d) == normal);
                SendMessageW(list, WM_MOUSEMOVE, 0, lp);
                SendMessageW(list, LB_SETTOPINDEX, 12, 0);
                assert!(
                    pixels(h, 1, 0, d) == normal,
                    "scroll retained the old hover index"
                );
                SendMessageW(list, LB_SETTOPINDEX, 0, 0);
                SendMessageW(list, WM_MOUSEMOVE, 0, lp);
                text(h, FILTER, "条目 1");
                text(h, FILTER, "");
                assert!(
                    pixels(h, 1, 0, d) == normal,
                    "new projection inherited hover"
                );
                text(h, FILTER, "条目 19");
                assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), 1);
                let last = pixels(h, 0, 0, d);
                SendMessageW(list, WM_MOUSEMOVE, 0, lp); // inside client, below its only item
                assert!(pixels(h, 0, 0, d) == last, "blank space highlighted a row");
                text(h, FILTER, "");
            }
        }
    }
}
