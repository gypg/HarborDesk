//! Owner-draw overview cards for the existing control window.
//!
//! The cards are the same two `BUTTON` controls (IDs 12 and 13) that the old
//! window already used for navigation.  Only their draw style and rectangle
//! change; `WM_COMMAND`, keyboard focus, screen-reader text and the radio /
//! tray backends stay exactly where they were.

use super::{app, dpi, px, wide};
use crate::model::{name, Center};
use harbor_app_preferences::{
    runtime::{resolve_theme_palette, ThemeSurface},
    ui_kit::{self, blend_color, rgb, PixelBuffer, UiTokens},
};
use harbor_radio_panel::model::Page;
use harbor_radio_panel::model::{problem_title, Problem};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::*,
    UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
    UI::WindowsAndMessaging::{
        GetDlgItem, GetWindowLongW, MoveWindow, SetWindowLongW, SetWindowPos, SetWindowTextW,
        ShowWindow, BS_OWNERDRAW, BS_PUSHBUTTON, BS_TYPEMASK, GWL_STYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNA,
    },
};

pub(super) const CARD_WIFI: i32 = 12;
pub(super) const CARD_BLUETOOTH: i32 = 13;
const TRAY_LINK: i32 = 14;

const CARD_HEIGHT: i32 = 208;
const CARD_GAP: i32 = 10;

pub(super) fn live_tokens() -> UiTokens {
    let prefs = harbor_app_preferences::load_from_env();
    let palette = resolve_theme_palette(prefs.ui_theme);
    UiTokens::from_palette(palette)
}

pub(super) fn live_background() -> u32 {
    live_tokens().canvas
}

pub(super) fn live_ink() -> u32 {
    live_tokens().foreground
}

pub(super) fn apply_chrome_and_skin(hwnd: HWND) {
    let surface = ThemeSurface::from_env();
    let opts = ui_kit::SkinOptions {
        primary_ids: &[11],
        tonal_ids: &[],
        danger_ids: &[],
        control_bg: None,
        card_child_ids: &[],
    };
    surface.skin_window(hwnd, &opts);
}

pub(super) fn is_card(id: i32) -> bool {
    id == CARD_WIFI || id == CARD_BLUETOOTH
}

/// The tray entry stays a real navigation button but shares the overview
/// surface, so a themed white push button does not cut through the panel.
pub(super) fn is_drawn(id: i32) -> bool {
    is_card(id) || id == TRAY_LINK
}

/// The offline check needs to know that an owner-draw pass completed without
/// replacing the button with a custom child window.
pub(super) fn paints(h: HWND) -> bool {
    app(|a| a.visual && a.visual_fonts.0 != 0 && a.visual_brush != 0).unwrap_or(false)
        && unsafe { GetDlgItem(h, CARD_WIFI) != 0 }
}

/// Put the two real buttons side by side under the heading.  Logical units are
/// converted here so `WM_SIZE` and `WM_DPICHANGED` keep the same grid.
pub(super) fn layout(h: HWND, d: u32, inner: i32) {
    unsafe {
        let gap = px(CARD_GAP, d);
        let width = (px(inner, d) - gap) / 2;
        let x = px(20, d);
        let y = px(86, d);
        let height = px(CARD_HEIGHT, d);
        for (index, id) in [CARD_WIFI, CARD_BLUETOOTH].into_iter().enumerate() {
            let card = GetDlgItem(h, id);
            if card != 0 {
                let left = x + index as i32 * (width + gap);
                MoveWindow(card, left, y, width, height, 1);
            }
        }
    }
}

/// Switch the two navigation buttons between a tab and an owner-draw card.
/// The accessible name remains the button's window text either way.
pub(super) fn set_card_style(h: HWND, cards: bool) {
    unsafe {
        for id in [CARD_WIFI, CARD_BLUETOOTH, TRAY_LINK] {
            let control = GetDlgItem(h, id);
            if control == 0 {
                continue;
            }
            ShowWindow(control, SW_SHOWNA);
            let old = GetWindowLongW(control, GWL_STYLE) as u32;
            let kind = if cards {
                BS_OWNERDRAW as u32
            } else {
                BS_PUSHBUTTON as u32
            };
            let next = (old & !(BS_TYPEMASK as u32)) | kind;
            if next != old {
                SetWindowLongW(control, GWL_STYLE, next as i32);
                SetWindowPos(
                    control,
                    0,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }
}

/// Update the text Windows exposes to a screen reader and to `IsDialogMessageW`.
/// The real title and status are kept on two lines; the accessible name keeps
/// the whole string, including the explicit action.
pub(super) fn sync_names(h: HWND) {
    if let Some((wifi, bluetooth)) = app(|a| {
        (
            card_status(&a.model, Page::Wifi),
            card_status(&a.model, Page::Bluetooth),
        )
    }) {
        unsafe {
            let wifi = wide(&format!("Wi-Fi 网络，{wifi}，按 Enter 打开列表"));
            let bluetooth = wide(&format!("蓝牙设备，{bluetooth}，按 Enter 打开列表"));
            SetWindowTextW(GetDlgItem(h, CARD_WIFI), wifi.as_ptr());
            SetWindowTextW(GetDlgItem(h, CARD_BLUETOOTH), bluetooth.as_ptr());
        }
    }
}

pub(super) fn paint(h: HWND, item: &DRAWITEMSTRUCT) -> bool {
    let id = item.CtlID as i32;
    if !is_drawn(id) || item.hDC == 0 {
        return false;
    }
    if id == TRAY_LINK {
        return paint_tray(item);
    }
    let page = if id == CARD_WIFI {
        Page::Wifi
    } else {
        Page::Bluetooth
    };
    let Some((status, fonts)) = app(|a| {
        (card_status(&a.model, page), (a.visual_fonts.0, a.visual_fonts.1))
    }) else {
        return false;
    };
    if fonts.0 == 0 || fonts.1 == 0 {
        return false;
    }
    let title = if page == Page::Wifi {
        "Wi-Fi 网络"
    } else {
        "蓝牙设备"
    };
    let d = dpi(h);
    let pressed = item.itemState & ODS_SELECTED != 0;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let focus = item.itemState & ODS_FOCUS != 0;
    let tokens = live_tokens();
    let w = (item.rcItem.right - item.rcItem.left).max(1);
    let h_px = (item.rcItem.bottom - item.rcItem.top).max(1);
    let pad = px(3, d) as f32;
    let rad = px(14, d) as f32;
    let badge_accent = if tokens.high_contrast {
        tokens.accent
    } else if page == Page::Wifi {
        rgb(47, 143, 255)
    } else {
        rgb(124, 92, 250)
    };

    let mut buf = PixelBuffer::new(w, h_px, tokens.canvas);
    let card_fill = if pressed {
        blend_color(tokens.card, tokens.accent, if tokens.dark { 0.14 } else { 0.08 })
    } else {
        tokens.card
    };
    if !tokens.high_contrast {
        buf.card_shadow(
            pad,
            pad,
            w as f32 - pad * 2.0,
            h_px as f32 - pad * 2.0,
            rad,
            tokens.dark,
        );
    }
    let border_col = if focus { tokens.accent } else { tokens.border };
    let border_w = if focus || tokens.high_contrast { 2.0 } else { 1.0 };
    buf.round_rect(
        pad,
        pad,
        (w as f32 - pad * 2.0).max(4.0),
        (h_px as f32 - pad * 2.0).max(4.0),
        rad,
        Some((card_fill, 1.0)),
        Some((border_col, 1.0, border_w)),
    );

    let badge_r = px(18, d) as f32;
    let bcx = pad + px(16, d) as f32 + badge_r;
    let bcy = pad + px(16, d) as f32 + badge_r;
    let badge_bg = if disabled {
        tokens.control
    } else {
        blend_color(tokens.card, badge_accent, if tokens.dark { 0.24 } else { 0.14 })
    };
    buf.circle(bcx, bcy, badge_r, badge_bg, 1.0);
    let glyph_col = if disabled { tokens.muted } else { badge_accent };
    if page == Page::Wifi {
        buf.circle(bcx, bcy + px(5, d) as f32, px(2, d).max(2) as f32, glyph_col, 1.0);
        buf.round_rect(
            bcx - px(6, d) as f32,
            bcy - px(1, d) as f32,
            px(12, d) as f32,
            px(2, d).max(2) as f32,
            px(1, d) as f32,
            Some((glyph_col, 1.0)),
            None,
        );
        buf.round_rect(
            bcx - px(9, d) as f32,
            bcy - px(6, d) as f32,
            px(18, d) as f32,
            px(2, d).max(2) as f32,
            px(1, d) as f32,
            Some((glyph_col, 0.85)),
            None,
        );
    } else {
        let s = px(6, d) as f32;
        buf.line(bcx, bcy - s * 1.3, bcx, bcy + s * 1.3, 2.0, glyph_col, 1.0);
        buf.line(bcx, bcy - s * 1.3, bcx + s * 0.9, bcy - s * 0.45, 2.0, glyph_col, 1.0);
        buf.line(bcx + s * 0.9, bcy - s * 0.45, bcx - s * 0.75, bcy + s * 0.75, 2.0, glyph_col, 1.0);
        buf.line(bcx, bcy + s * 1.3, bcx + s * 0.9, bcy + s * 0.45, 2.0, glyph_col, 1.0);
        buf.line(bcx + s * 0.9, bcy + s * 0.45, bcx - s * 0.75, bcy - s * 0.75, 2.0, glyph_col, 1.0);
    }

    let short: String = status.chars().take(74).collect();
    let hint = if page == Page::Wifi {
        "打开网络列表"
    } else {
        "打开设备列表"
    };
    let ip = pad.round() as i32;
    ui_kit::present_buffer(item.hDC, item.rcItem.left, item.rcItem.top, &buf, |mem| unsafe {
        let old = SelectObject(mem, fonts.0);
        SetTextColor(mem, if disabled { tokens.muted } else { tokens.foreground });
        let mut title_rect = RECT {
            left: ip + px(16, d),
            top: ip + px(60, d),
            right: w - ip - px(32, d),
            bottom: ip + px(86, d),
        };
        DrawTextW(
            mem,
            wide(title).as_ptr(),
            -1,
            &mut title_rect,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SetTextColor(mem, tokens.muted);
        let mut arrow_rect = RECT {
            left: w - ip - px(32, d),
            top: ip + px(18, d),
            right: w - ip - px(14, d),
            bottom: ip + px(46, d),
        };
        DrawTextW(
            mem,
            wide("›").as_ptr(),
            -1,
            &mut arrow_rect,
            DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        SelectObject(mem, fonts.1);
        SetTextColor(mem, tokens.muted);
        let mut status_rect = RECT {
            left: ip + px(16, d),
            top: ip + px(92, d),
            right: w - ip - px(16, d),
            bottom: h_px - ip - px(36, d),
        };
        DrawTextW(
            mem,
            wide(&short).as_ptr(),
            -1,
            &mut status_rect,
            DT_LEFT | DT_TOP | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SetTextColor(mem, if disabled { tokens.muted } else { badge_accent });
        let mut hint_rect = RECT {
            left: ip + px(16, d),
            top: h_px - ip - px(32, d),
            right: w - ip - px(16, d),
            bottom: h_px - ip - px(12, d),
        };
        DrawTextW(
            mem,
            wide(hint).as_ptr(),
            -1,
            &mut hint_rect,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(mem, old);
    });
    true
}

fn paint_tray(item: &DRAWITEMSTRUCT) -> bool {
    let Some(fonts) = app(|a| a.visual_fonts) else {
        return false;
    };
    if fonts.0 == 0 {
        return false;
    }
    let d = dpi(item.hwndItem);
    let pressed = item.itemState & ODS_SELECTED != 0;
    let focus = item.itemState & ODS_FOCUS != 0;
    let tokens = live_tokens();
    let w = (item.rcItem.right - item.rcItem.left).max(1);
    let h_px = (item.rcItem.bottom - item.rcItem.top).max(1);
    let pad = px(2, d) as f32;
    let rad = px(12, d) as f32;
    let mut buf = PixelBuffer::new(w, h_px, tokens.canvas);
    let fill = if pressed {
        tokens.control_pressed
    } else {
        tokens.card
    };
    if !tokens.high_contrast {
        buf.card_shadow(pad, pad, w as f32 - pad * 2.0, h_px as f32 - pad * 2.0, rad, tokens.dark);
    }
    buf.round_rect(
        pad,
        pad,
        (w as f32 - pad * 2.0).max(4.0),
        (h_px as f32 - pad * 2.0).max(4.0),
        rad,
        Some((fill, 1.0)),
        Some((
            if focus { tokens.accent } else { tokens.border },
            1.0,
            if focus || tokens.high_contrast { 2.0 } else { 1.0 },
        )),
    );
    let dot_col = if tokens.high_contrast { tokens.accent } else { rgb(16, 185, 129) };
    buf.circle(pad + px(18, d) as f32, h_px as f32 * 0.5, px(4, d).max(3) as f32, dot_col, 1.0);

    let ip = pad.round() as i32;
    ui_kit::present_buffer(item.hDC, item.rcItem.left, item.rcItem.top, &buf, |mem| unsafe {
        let old = SelectObject(mem, fonts.0);
        SetTextColor(mem, tokens.foreground);
        let mut label = RECT {
            left: ip + px(30, d),
            right: w - ip - px(34, d),
            top: 0,
            bottom: h_px,
        };
        DrawTextW(
            mem,
            wide("系统托盘").as_ptr(),
            -1,
            &mut label,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        SetTextColor(mem, tokens.accent);
        let mut arrow = RECT {
            right: w - ip - px(14, d),
            left: w - ip - px(34, d),
            top: 0,
            bottom: h_px,
        };
        DrawTextW(
            mem,
            wide("›").as_ptr(),
            -1,
            &mut arrow,
            DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        SelectObject(mem, old);
    });
    true
}

/// Status text reused by the paint and the accessible name.  "Not read",
/// "read" and "timed out" are distinct; the settled empty list is not an
/// error and does not reuse the not-read copy.
fn card_status(model: &Center, page: Page) -> String {
    if model.radio.loading(page) {
        return "正在读取…".into();
    }
    if let Some(problem) = model.radio.problem(page) {
        return match problem {
            Problem::TimedOut => "读取超时 · 后台可能仍在等待".into(),
            other => problem_title(other).into(),
        };
    }
    if !model.radio.settled(page) {
        return "尚未读取 · 打开列表后按刷新".into();
    }
    match page {
        Page::Wifi => {
            let n = model.radio.row_count(page);
            match model.radio.wifi().items.iter().find(|row| row.connected) {
                Some(row) => format!("已读 · 已连接 {}", name(&row.ssid)),
                None if n == 0 => "已读 · 没有可见网络".into(),
                None => format!("已读 · {n} 个网络"),
            }
        }
        Page::Bluetooth => {
            let n = model.radio.row_count(page);
            let connected = model
                .radio
                .bluetooth()
                .items
                .iter()
                .filter(|row| row.connected)
                .count();
            match (n, connected) {
                (0, _) => "已读 · 没有已配对设备".into(),
                (_, 0) => format!("已读 · {n} 台已配对"),
                _ => format!("已读 · {connected} 台已连接 / {n} 台"),
            }
        }
    }
}

pub(super) fn round_fill(hdc: HDC, rect: RECT, radius: i32, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let pen = CreatePen(PS_SOLID, 1, color);
        if brush == 0 || pen == 0 {
            if brush != 0 {
                DeleteObject(brush);
            }
            if pen != 0 {
                DeleteObject(pen);
            }
            return;
        }
        let old_brush = SelectObject(hdc, brush);
        let old_pen = SelectObject(hdc, pen);
        RoundRect(
            hdc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        DeleteObject(pen);
        DeleteObject(brush);
    }
}

pub(super) fn round_outline(hdc: HDC, rect: RECT, radius: i32, color: u32) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color);
        if pen == 0 {
            return;
        }
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let old_pen = SelectObject(hdc, pen);
        RoundRect(
            hdc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        DeleteObject(pen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_radio_panel::model::{LoadResult, Outcome, WifiNetwork, FETCH_TIMEOUT};
    use std::time::Instant;

    #[test]
    fn cards_keep_not_read_read_and_timeout_distinct() {
        let mut center = Center::new();
        assert!(card_status(&center, Page::Wifi).starts_with("尚未读取"));
        let now = Instant::now();
        let _ = center.radio.begin_load_at(Page::Wifi, now);
        assert_eq!(card_status(&center, Page::Wifi), "正在读取…");
        center.radio.poll_timeout(Page::Wifi, now + FETCH_TIMEOUT);
        assert!(card_status(&center, Page::Wifi).contains("读取超时"));

        let mut center = Center::new();
        let request = center.radio.begin_load_at(Page::Wifi, now);
        center.radio.apply(LoadResult {
            page: Page::Wifi,
            generation: request.generation,
            outcome: Outcome::Wifi(vec![WifiNetwork {
                ssid: "卡片测试".into(),
                signal: 80,
                secured: true,
                connected: true,
                known: true,
            }]),
        });
        assert_eq!(card_status(&center, Page::Wifi), "已读 · 已连接 卡片测试");

        let mut center = Center::new();
        let _ = center.radio.begin_load_at(Page::Wifi, now);
        assert_eq!(
            card_status(&center, Page::Bluetooth),
            "尚未读取 · 打开列表后按刷新"
        );
    }
}
