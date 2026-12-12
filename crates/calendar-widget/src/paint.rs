//! Draw a light month grid while retaining native, focusable BUTTONs, hit
//! testing, accessible names and high-contrast system colours. No GDI object
//! is created in the draw path.
use crate::{control_ids as ids, task_link::DayCounts, CalendarState, Date};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, RECT},
    Graphics::Gdi::*,
    UI::{Controls::*, WindowsAndMessaging::*},
};

pub fn static_background(dc: HDC) -> LRESULT {
    unsafe {
        SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
        SetBkMode(dc, TRANSPARENT as i32);
        GetSysColorBrush(COLOR_WINDOW)
    }
}

fn date_at(state: &CalendarState, index: usize) -> Option<Date> {
    state.display_grid().get(index).copied().flatten()
}

unsafe fn rounded(dc: HDC, r: RECT, color: u32, radius: i32) {
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(DC_PEN));
    SetDCBrushColor(dc, color);
    SetDCPenColor(dc, color);
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
}

unsafe fn marker(dc: HDC, r: RECT, color: u32, rounded_shape: bool) {
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(DC_PEN));
    SetDCBrushColor(dc, color);
    SetDCPenColor(dc, color);
    if rounded_shape {
        RoundRect(
            dc,
            r.left,
            r.top,
            r.right,
            r.bottom,
            r.right - r.left,
            r.bottom - r.top,
        );
    } else {
        Rectangle(dc, r.left, r.top, r.right, r.bottom);
    }
}

/// # Safety
/// `l` must be the application's WM_DRAWITEM LPARAM, used only inside its WndProc.
pub unsafe fn draw_day(
    l: LPARAM,
    state: &CalendarState,
    counts: Option<DayCounts>,
    palette: Option<harbor_widget_style::native::Palette>,
) -> bool {
    if l == 0 {
        return false;
    }
    let d = &*(l as *const DRAWITEMSTRUCT);
    if d.CtlType != ODT_BUTTON
        || d.CtlID < ids::DAY_FIRST
        || d.CtlID >= ids::DAY_FIRST + ids::DAY_COUNT as u32
        || d.hDC == 0
    {
        return false;
    }
    let saved = SaveDC(d.hDC);
    if saved == 0 {
        return false;
    }
    let dc = d.hDC;
    let mut r = d.rcItem;
    if palette.is_none() {
        FillRect(dc, &r, GetSysColorBrush(COLOR_WINDOW));
    }
    let ink = palette.map_or_else(|| GetSysColor(COLOR_WINDOWTEXT), |p| p.text);
    let highlight = palette.map_or_else(|| GetSysColor(COLOR_HIGHLIGHT), |p| p.highlight);
    let highlight_text =
        palette.map_or_else(|| GetSysColor(COLOR_HIGHLIGHTTEXT), |p| p.highlight_text);
    let muted = palette.map_or_else(|| GetSysColor(COLOR_GRAYTEXT), |p| p.muted);
    let selected = state.selected();
    let today = state.today();
    if let Some(day) = date_at(state, (d.CtlID - ids::DAY_FIRST) as usize) {
        let height = (r.bottom - r.top).max(1);
        let inset = (height / 13).clamp(1, 7);
        r.left += inset;
        r.right -= inset;
        r.top += inset;
        r.bottom -= inset;
        let picked = day == selected;
        let pressing = d.itemState & ODS_SELECTED != 0;
        let text = if picked || pressing {
            rounded(dc, r, highlight, (height / 3).max(4));
            highlight_text
        } else if !state.includes_date(day)
            || day.month
                != (if state.preferences().theme == crate::CalendarTheme::Grid {
                    today.month
                } else {
                    selected.month
                })
        {
            muted
        } else {
            ink
        };
        let font = SendMessageW(d.hwndItem, WM_GETFONT, 0, 0);
        if font != 0 {
            SelectObject(dc, font);
        }
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, text);
        let digits: Vec<u16> = day.day.to_string().encode_utf16().collect();
        DrawTextW(
            dc,
            digits.as_ptr(),
            digits.len() as i32,
            &mut r,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if day == today {
            let x = (r.left + r.right) / 2;
            let dot = (height / 13).clamp(2, 6);
            let mark = RECT {
                left: x - dot,
                top: r.bottom - dot * 2 - 1,
                right: x + dot,
                bottom: r.bottom - 1,
            };
            rounded(
                dc,
                mark,
                if picked || pressing { text } else { highlight },
                dot * 2,
            );
        }
        if counts.is_some_and(|counts| counts.pending > 0 || counts.completed > 0) {
            let mark_size = (height / 13).clamp(2, 5);
            let center_y = r.bottom - mark_size - 1;
            if counts.is_some_and(|counts| counts.pending > 0) {
                let center_x = r.left + (r.right - r.left) / 4;
                marker(
                    dc,
                    RECT {
                        left: center_x - mark_size,
                        top: center_y - mark_size,
                        right: center_x + mark_size,
                        bottom: center_y + mark_size,
                    },
                    text,
                    true,
                );
            }
            if counts.is_some_and(|counts| counts.completed > 0) {
                let center_x = r.right - (r.right - r.left) / 4;
                marker(
                    dc,
                    RECT {
                        left: center_x - mark_size,
                        top: center_y - mark_size,
                        right: center_x + mark_size,
                        bottom: center_y + mark_size,
                    },
                    text,
                    false,
                );
            }
        }
        if d.itemState & ODS_FOCUS != 0 && d.itemState & ODS_NOFOCUSRECT == 0 {
            DrawFocusRect(dc, &d.rcItem);
        }
    }
    RestoreDC(dc, saved);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn painted_cells_always_describe_the_same_days_as_the_buttons() {
        for day in [
            Date::MIN,
            Date::MAX,
            Date::new(2024, 2, 29).unwrap(),
            Date::new(2023, 1, 1).unwrap(),
        ] {
            for theme in crate::CalendarTheme::ALL {
                let mut state = CalendarState::new(day, day).unwrap();
                state.set_preferences(crate::CalendarPreferences {
                    theme,
                    view: crate::BoardView::All,
                });
                for (i, date) in state.display_grid().into_iter().enumerate() {
                    assert_eq!(date_at(&state, i), date);
                }
            }
        }
    }
}
