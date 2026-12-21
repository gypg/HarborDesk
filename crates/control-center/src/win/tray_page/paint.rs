//! Owner-draw only decorates real LISTBOX/STATIC/BUTTON controls. Do not synthesize application icons.
use super::*;
use super::{FAVORITE, VIEW};
use windows_sys::Win32::UI::Controls::{ODS_DISABLED, ODS_FOCUS, ODS_HOTLIGHT, ODS_SELECTED};
fn bgr(rgb: u32) -> u32 {
    (rgb & 0xff00) | ((rgb >> 16) & 255) | ((rgb & 255) << 16)
}
#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    card: u32,
    alt: u32,
    ink: u32,
    muted: u32,
    accent: u32,
    selected: u32,
    line: u32,
    on_accent: u32,
}
unsafe fn palette() -> Palette {
    if dark() {
        let t = visual::live_tokens();
        Palette {
            bg: t.canvas,
            card: t.card,
            alt: t.card_alt,
            ink: t.foreground,
            muted: t.muted,
            accent: t.accent,
            selected: t.accent_soft,
            line: t.border,
            on_accent: t.accent_ink,
        }
    } else {
        Palette {
            bg: GetSysColor(COLOR_WINDOW),
            card: GetSysColor(COLOR_WINDOW),
            alt: GetSysColor(COLOR_WINDOW),
            ink: GetSysColor(COLOR_WINDOWTEXT),
            muted: GetSysColor(COLOR_WINDOWTEXT),
            accent: GetSysColor(COLOR_HIGHLIGHT),
            selected: GetSysColor(COLOR_HIGHLIGHT),
            line: GetSysColor(COLOR_WINDOWTEXT),
            on_accent: GetSysColor(COLOR_HIGHLIGHTTEXT),
        }
    }
}
pub(in crate::win) fn owner(id: i32) -> bool {
    matches!(
        id,
        11 | READ_TRAY | KICK | SETTINGS | CLEAR | EMPTY | VIEW | FAVORITE
    )
}
pub(in crate::win) unsafe fn colors(dc: HDC, id: i32) -> isize {
    let p = palette();
    let c = if matches!(id, FILTER | LIST) {
        p.card
    } else {
        p.bg
    };
    SetTextColor(
        dc,
        if matches!(id, BRAND | STATUS | DETAIL | LABEL) {
            p.muted
        } else {
            p.ink
        },
    );
    SetBkColor(dc, c);
    SetBkMode(dc, OPAQUE as i32);
    SetDCBrushColor(dc, c);
    GetStockObject(DC_BRUSH)
}
unsafe fn area(dc: HDC, r: RECT, c: u32) {
    SetDCBrushColor(dc, c);
    FillRect(dc, &r, GetStockObject(DC_BRUSH));
}
unsafe fn string(dc: HDC, rect: RECT, font: HFONT, c: u32, s: &str, flags: u32) {
    let mut r = rect;
    if font != 0 {
        SelectObject(dc, font);
    }
    SetTextColor(dc, c);
    DrawTextW(
        dc,
        wide(s).as_ptr(),
        -1,
        &mut r,
        flags | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}
fn inset(r: RECT, x: i32, y: i32) -> RECT {
    RECT {
        left: r.left + x,
        top: r.top + y,
        right: r.right - x,
        bottom: r.bottom - y,
    }
}
/// The native borderless EDIT owns typing, IME, accessibility and selection.
/// Its inset frame belongs to the parent; keep it visible even for an empty query.
pub(in crate::win) unsafe fn background(h: HWND, dc: HDC) {
    let p = palette();
    area(dc, client_rect(h), p.bg);
    let edit = GetDlgItem(h, FILTER);
    let mut r: RECT = zeroed();
    if edit != 0 && GetWindowRect(edit, &mut r) != 0 {
        MapWindowPoints(0, h, (&mut r as *mut RECT).cast(), 2);
        let d = dpi(h);
        let frame = inset(r, -px(6, d), -px(5, d));
        visual::round_fill(dc, frame, px(6, d), p.card);
        visual::round_outline(
            dc,
            frame,
            px(6, d),
            if GetFocus() == edit { p.accent } else { p.line },
        );
    }
}
pub(in crate::win) unsafe fn draw(h: HWND, it: &DRAWITEMSTRUCT) -> bool {
    let id = it.CtlID as i32;
    if !active() || !(owner(id) || id == LIST) || it.hDC == 0 {
        return false;
    }
    let dc = it.hDC;
    let saved = SaveDC(dc);
    if saved == 0 {
        return false;
    }
    // Use the window's cached system-setting snapshot for the whole draw. The
    // SPI query belongs to initialization/setting-change handling, not paint.
    let high_contrast = app(|a| a.high_contrast).unwrap_or(false);
    let p = palette();
    let r = it.rcItem;
    let d = dpi(h);
    let k = |v| px(v, d);
    let focus = it.itemState & ODS_FOCUS != 0;
    let on = it.itemState & ODS_SELECTED != 0;
    let hot = it.itemState & ODS_HOTLIGHT != 0;
    let disabled = it.itemState & ODS_DISABLED != 0;
    let (f, small, bold) =
        app(|a| (a.fonts[0], a.visual_fonts.1, a.visual_fonts.0)).unwrap_or((0, 0, 0));
    SetBkMode(dc, TRANSPARENT as i32);
    if id == LIST {
        let n = it.itemID as usize;
        let entry = app(|a| a.rows.visible.get(n).cloned()).flatten();
        let hot = hover::index(it.hwndItem) == Some(n);
        let col = if on {
            p.selected
        } else if n % 2 == 0 {
            p.card
        } else {
            p.alt
        };
        area(dc, r, p.bg);
        let face = inset(r, k(2), k(2));
        visual::round_fill(dc, face, k(7), col);
        if hot && !on {
            let hot_line = if high_contrast {
                GetSysColor(COLOR_HIGHLIGHT)
            } else if dark() {
                p.accent
            } else {
                p.ink
            };
            visual::round_outline(dc, face, k(7), hot_line);
        }
        if let Some(item) = entry {
            let (glyph, swatch) = shortlist::badge(&item.name);
            if on {
                area(
                    dc,
                    RECT {
                        left: r.left + k(4),
                        right: r.left + k(7),
                        top: r.top + k(7),
                        bottom: r.bottom - k(7),
                    },
                    p.accent,
                );
            }
            let badge_rect = RECT {
                left: r.left + k(9),
                top: r.top + k(4),
                right: r.left + k(35),
                bottom: r.bottom - k(4),
            };
            let (badge_bg, badge_ink) = if high_contrast {
                if on {
                    (
                        GetSysColor(COLOR_HIGHLIGHT),
                        GetSysColor(COLOR_HIGHLIGHTTEXT),
                    )
                } else {
                    (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_WINDOWTEXT))
                }
            } else {
                let rgb = [0x315b79, 0x63477d, 0x81494d, 0x326a55, 0x79552f][swatch];
                (bgr(rgb), 0x00ff_ffff)
            };
            visual::round_fill(dc, badge_rect, k(13), badge_bg);
            if high_contrast {
                visual::round_outline(
                    dc,
                    badge_rect,
                    k(13),
                    GetSysColor(if on {
                        COLOR_HIGHLIGHTTEXT
                    } else {
                        COLOR_WINDOWTEXT
                    }),
                );
            }
            string(
                dc,
                badge_rect,
                bold,
                badge_ink,
                &glyph.to_string(),
                DT_VCENTER | DT_CENTER | DT_SINGLELINE,
            );

            let number = RECT {
                left: r.left + k(38),
                right: r.left + k(67),
                ..r
            };
            let ink = if on && !dark() { p.on_accent } else { p.ink };
            string(
                dc,
                number,
                small,
                if item.in_snapshot && !on {
                    p.muted
                } else {
                    ink
                },
                &format!("{:02}", item.ordinal),
                DT_VCENTER | DT_CENTER | DT_SINGLELINE,
            );
            let stale = !item.in_snapshot;
            let star_right = r.right - k(10);
            let star_left = star_right - k(25);
            let status_right = star_left - k(4);
            let name_right = if stale {
                status_right - k(69)
            } else {
                status_right - k(3)
            };
            let name_ink = if stale && !on { p.muted } else { ink };
            string(
                dc,
                RECT {
                    left: r.left + k(70),
                    right: name_right,
                    ..r
                },
                f,
                name_ink,
                &item.name,
                DT_VCENTER | DT_SINGLELINE | DT_LEFT,
            );
            if stale {
                string(
                    dc,
                    RECT {
                        left: name_right + k(2),
                        right: status_right,
                        ..r
                    },
                    small,
                    if on { ink } else { p.muted },
                    "不在当前列表",
                    DT_VCENTER | DT_SINGLELINE | DT_RIGHT,
                );
            }
            let star = if item.favorite { "★" } else { "☆" };
            let star_ink = if high_contrast {
                if item.favorite {
                    if on {
                        GetSysColor(COLOR_HIGHLIGHTTEXT)
                    } else {
                        GetSysColor(COLOR_HIGHLIGHT)
                    }
                } else if on {
                    p.on_accent
                } else {
                    p.muted
                }
            } else if item.favorite {
                bgr(0xf0b84b)
            } else if on {
                ink
            } else {
                p.muted
            };
            string(
                dc,
                RECT {
                    left: star_left,
                    right: star_right,
                    ..r
                },
                bold,
                star_ink,
                star,
                DT_VCENTER | DT_CENTER | DT_SINGLELINE,
            );
        }
    } else if id == EMPTY {
        area(dc, r, p.bg);
        let panel = inset(r, 1, 1);
        visual::round_fill(dc, panel, k(10), p.card);
        visual::round_outline(dc, panel, k(10), p.line);
        let s = field(h, EMPTY);
        let (title, sub) = s.split_once('\n').unwrap_or((&s, ""));
        let inner = inset(panel, k(15), k(3));
        let mid = (inner.top + inner.bottom) / 2;
        string(
            dc,
            RECT {
                bottom: mid,
                ..inner
            },
            bold,
            p.ink,
            title,
            DT_BOTTOM | DT_CENTER | DT_SINGLELINE,
        );
        string(
            dc,
            RECT {
                top: mid + k(4),
                ..inner
            },
            small,
            p.muted,
            sub,
            DT_CENTER | DT_WORDBREAK | DT_TOP,
        );
    } else {
        area(dc, r, p.bg);
        let button = inset(r, 1, 1);
        let primary = id == READ_TRAY && !disabled;
        let selected_view = id == VIEW && app(|a| a.bookmarks.view).unwrap_or(false);
        let selected_favorite = if id == FAVORITE && !disabled {
            let selected = index(SendMessageW(GetDlgItem(h, LIST), LB_GETCURSEL, 0, 0));
            selected
                .and_then(|row| {
                    app(|a| a.rows.visible.get(row).map(|item| item.favorite)).flatten()
                })
                .unwrap_or(false)
        } else {
            false
        };
        let active = on || selected_view || selected_favorite;
        let bg = if on {
            p.selected
        } else if primary {
            p.accent
        } else if selected_view || selected_favorite {
            p.selected
        } else if hot {
            p.alt
        } else {
            p.card
        };
        visual::round_fill(dc, button, k(8), bg);
        visual::round_outline(
            dc,
            button,
            k(8),
            if focus || hot { p.accent } else { p.line },
        );
        let fg = if disabled {
            p.muted
        } else if (primary && !on) || (!dark() && active) {
            p.on_accent
        } else {
            p.ink
        };
        string(
            dc,
            inset(button, k(3), 0),
            f,
            fg,
            &field(h, id),
            DT_VCENTER | DT_CENTER | DT_SINGLELINE,
        );
    }
    if focus {
        let ring = inset(r, k(4), k(3));
        if dark() {
            visual::round_outline(dc, ring, k(5), p.accent);
        } else {
            DrawFocusRect(dc, &ring);
        }
    }
    RestoreDC(dc, saved);
    true
}
