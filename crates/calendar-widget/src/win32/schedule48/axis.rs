use super::*;
const CLASS: &str = "HarborDesk.Calendar.ScheduleAxis48";
#[derive(Clone)]
pub(super) struct Hit {
    pub rect: RECT,
    pub row: usize,
}
fn geometry(hwnd: HWND, _agenda: &Agenda) -> (i32, i32, i32, i32, f32) {
    let mut r: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut r) };
    let scale = native::client_scale(unsafe { GetParent(hwnd) }, BASE);
    (r.right, r.bottom, px(44, scale), px(72, scale), scale)
}
pub(super) fn hits(hwnd: HWND, agenda: &Agenda) -> Vec<Hit> {
    let (width, height, gutter, head, scale) = geometry(hwnd, agenda);
    let col = (width - gutter).max(1) as f32 / agenda.dates.len().max(1) as f32;
    let scroll = unsafe { GetScrollPos(hwnd, SB_VERT) };
    let hour = 44.0 * scale;
    let mut out = Vec::new();
    for b in agenda.blocks() {
        let Some(column) = agenda.dates.iter().position(|d| *d == b.day) else {
            continue;
        };
        let lane = col / b.lanes as f32;
        let left = gutter + (column as f32 * col + b.lane as f32 * lane) as i32;
        let top = head + (b.start as f32 / 60.0 * hour) as i32 - scroll;
        let bottom = (head + (b.end as f32 / 60.0 * hour) as i32 - scroll).max(top + px(14, scale));
        if bottom <= head || top >= height {
            continue;
        }
        out.push(Hit {
            row: b.row,
            rect: RECT {
                left: left + 2,
                right: (left + lane as i32 - 2).max(left + 3),
                top: top.max(head),
                bottom: bottom.min(height),
            },
        });
    }
    for (column, day) in agenda.dates.iter().enumerate() {
        if let Some((row, _)) = agenda
            .rows
            .iter()
            .enumerate()
            .find(|(_, r)| r.day == *day && r.span.is_none())
        {
            let left = gutter + (column as f32 * col) as i32;
            out.push(Hit {
                row,
                rect: RECT {
                    left: left + 2,
                    right: left + col as i32 - 2,
                    top: px(38, scale),
                    bottom: head - 2,
                },
            });
        }
    }
    out
}
unsafe fn text(dc: HDC, value: &str, mut rect: RECT, color: u32) {
    unsafe {
        SetTextColor(dc, color);
        SetBkMode(dc, TRANSPARENT as i32);
        DrawTextW(
            dc,
            wide(value).as_ptr(),
            -1,
            &mut rect,
            DT_LEFT | DT_NOPREFIX | DT_END_ELLIPSIS | DT_SINGLELINE,
        );
    }
}
pub(super) fn draw(hwnd: HWND, dc: HDC) {
    let parent = unsafe { GetParent(hwnd) };
    let Some((agenda, current, selected)) = with_widget(|w| {
        w.schedule48
            .as_ref()
            .map(|h| (h.agenda.clone(), h.now, h.selected.clone()))
    })
    .flatten() else {
        return;
    };
    let (width, height, gutter, head, scale) = geometry(hwnd, &agenda);
    let col = (width - gutter).max(1) as f32 / agenda.dates.len().max(1) as f32;
    let hour = 44.0 * scale;
    let scroll = unsafe { GetScrollPos(hwnd, SB_VERT) };
    let palette = style::palette(parent);
    let ink = palette.map_or(0xffffff, |p| p.text);
    let accent = palette.map_or(0xff840a, |p| p.highlight);
    unsafe {
        let saved = SaveDC(dc);
        if !style::paint(parent, hwnd, dc) {
            let r = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            FillRect(dc, &r, GetSysColorBrush(COLOR_WINDOW));
        }
        let font = CreateFontW(
            -px(12, scale),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            DEFAULT_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        );
        let old = SelectObject(dc, font);
        for (i, d) in agenda.dates.iter().enumerate() {
            let x = gutter + (i as f32 * col) as i32;
            text(
                dc,
                &format!(
                    "{} 周{}",
                    schedule::civil(*d),
                    ["一", "二", "三", "四", "五", "六", "日"][d.weekday_mon0() as usize]
                ),
                RECT {
                    left: x + 3,
                    top: 4,
                    right: x + col as i32 - 2,
                    bottom: px(36, scale),
                },
                if *d == current.date { accent } else { ink },
            );
        }
        text(
            dc,
            "全天",
            RECT {
                left: 2,
                top: px(38, scale),
                right: gutter,
                bottom: head,
            },
            ink,
        );
        let clip = SaveDC(dc);
        IntersectClipRect(dc, 0, head, width, height);
        let pen = CreatePen(PS_SOLID, 1, 0x777777);
        let oldpen = SelectObject(dc, pen);
        for h in 0..=24 {
            let y = head + (h as f32 * hour) as i32 - scroll;
            MoveToEx(dc, gutter, y, std::ptr::null_mut());
            LineTo(dc, width, y);
            if h < 24 {
                text(
                    dc,
                    &format!("{h:02}:00"),
                    RECT {
                        left: 2,
                        top: y + 1,
                        right: gutter - 2,
                        bottom: y + px(18, scale),
                    },
                    ink,
                );
            }
        }
        for i in 0..=agenda.dates.len() {
            let x = gutter + (i as f32 * col) as i32;
            MoveToEx(dc, x, head, std::ptr::null_mut());
            LineTo(dc, x, height);
        }
        for hit in hits(hwnd, &agenda)
            .iter()
            .filter(|h| agenda.rows[h.row].span.is_some())
        {
            let row = &agenda.rows[hit.row];
            let brush = CreateSolidBrush(if row.completed { 0x555555 } else { accent });
            FillRect(dc, &hit.rect, brush);
            DeleteObject(brush);
            if selected.as_ref() == Some(&(row.source.id.clone(), row.day)) {
                FrameRect(dc, &hit.rect, GetSysColorBrush(COLOR_HIGHLIGHT));
            }
            let mut r = hit.rect;
            r.left += 3;
            r.right -= 2;
            r.top += 1;
            let span = row.span.unwrap();
            text(
                dc,
                &format!(
                    "{:02}:{:02} {}",
                    span.start.minute / 60,
                    span.start.minute % 60,
                    row.source.fields.title
                ),
                r,
                0xffffff,
            );
            if hit.rect.bottom - hit.rect.top > px(34, scale) {
                r.top += px(17, scale);
                let span = row.span.unwrap();
                text(
                    dc,
                    &format!(
                        "{:02}:{:02}–{:02}:{:02}",
                        span.start.minute / 60,
                        span.start.minute % 60,
                        span.end.minute / 60,
                        span.end.minute % 60
                    ),
                    r,
                    0xffffff,
                );
            }
        }
        if let Some(i) = agenda.dates.iter().position(|d| *d == current.date) {
            let y = head + (current.minute as f32 / 60.0 * hour) as i32 - scroll;
            let red = CreatePen(PS_SOLID, 2, 0x3a45ff);
            let previous = SelectObject(dc, red);
            MoveToEx(
                dc,
                gutter + (i as f32 * col) as i32,
                y,
                std::ptr::null_mut(),
            );
            LineTo(dc, gutter + ((i + 1) as f32 * col) as i32, y);
            SelectObject(dc, previous);
            DeleteObject(red);
        }
        SelectObject(dc, oldpen);
        DeleteObject(pen);
        RestoreDC(dc, clip);
        for hit in hits(hwnd, &agenda)
            .iter()
            .filter(|h| agenda.rows[h.row].span.is_none())
        {
            text(dc, &agenda.rows[hit.row].source.fields.title, hit.rect, ink);
        }
        if let Some(error) = agenda.error {
            text(
                dc,
                &error,
                RECT {
                    left: gutter,
                    top: head + 4,
                    right: width,
                    bottom: head + px(24, scale),
                },
                ink,
            );
        }
        SelectObject(dc, old);
        DeleteObject(font);
        RestoreDC(dc, saved);
    }
}
fn scroll(hwnd: HWND, position: i32) {
    unsafe {
        SetScrollPos(hwnd, SB_VERT, position, 1);
        InvalidateRect(hwnd, null(), 1);
    }
}
pub(super) fn position_initial(hwnd: HWND, agenda: &Agenda, current: LocalTime) {
    let scale = native::client_scale(unsafe { GetParent(hwnd) }, BASE);
    let mut minute = agenda
        .blocks()
        .iter()
        .map(|b| b.start)
        .min()
        .unwrap_or(480)
        .min(480);
    if agenda.dates.contains(&current.date) {
        minute = minute.min(current.minute);
    }
    scroll(
        hwnd,
        ((minute.saturating_sub(30)) as f32 / 60. * 44. * scale) as i32,
    );
}
fn resize(hwnd: HWND) {
    let mut r: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut r) };
    let scale = native::client_scale(unsafe { GetParent(hwnd) }, BASE);
    let mut info: SCROLLINFO = unsafe { zeroed() };
    info.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
    info.fMask = SIF_RANGE | SIF_PAGE;
    info.nMin = 0;
    info.nMax = px(24 * 44, scale);
    info.nPage = (r.bottom - px(72, scale)).max(1) as u32;
    unsafe {
        SetScrollInfo(hwnd, SB_VERT, &info, 1);
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut p: PAINTSTRUCT = unsafe { zeroed() };
            let dc = unsafe { BeginPaint(hwnd, &mut p) };
            draw(hwnd, dc);
            unsafe { EndPaint(hwnd, &p) };
            0
        }
        WM_SIZE => {
            resize(hwnd);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = (w >> 16) as i16 as i32;
            let p = unsafe { GetScrollPos(hwnd, SB_VERT) };
            scroll(hwnd, p - delta / 120 * 88);
            0
        }
        WM_VSCROLL => {
            let p = unsafe { GetScrollPos(hwnd, SB_VERT) };
            let next = match (w & 0xffff) as i32 {
                SB_LINEUP => p - 44,
                SB_LINEDOWN => p + 44,
                SB_PAGEUP => p - 250,
                SB_PAGEDOWN => p + 250,
                SB_THUMBTRACK | SB_THUMBPOSITION => (w >> 16) as i32,
                _ => p,
            };
            scroll(hwnd, next);
            0
        }
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
            let p = POINT {
                x: (l & 0xffff) as i16 as i32,
                y: ((l >> 16) & 0xffff) as i16 as i32,
            };
            let agenda = with_widget(|w| w.schedule48.as_ref().map(|h| h.agenda.clone())).flatten();
            let row = agenda.and_then(|agenda| {
                hits(hwnd, &agenda)
                    .into_iter()
                    .find(|r| {
                        p.x >= r.rect.left
                            && p.x < r.rect.right
                            && p.y >= r.rect.top
                            && p.y < r.rect.bottom
                    })
                    .map(|r| agenda.rows[r.row].clone())
            });
            if let Some(row) = row {
                with_widget(|w| {
                    if let Some(h) = w.schedule48.as_mut() {
                        h.selected = Some((row.source.id.clone(), row.day));
                    }
                });
                set_caption(unsafe { GetParent(hwnd) }, ids::STATUS, &row.caption());
                if msg == WM_LBUTTONDBLCLK {
                    let _ = editor::open(unsafe { GetParent(hwnd) }, Some(row));
                }
            }
            unsafe {
                InvalidateRect(hwnd, null(), 1);
            }
            0
        }
        WM_ERASEBKGND => 1,
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}
pub(crate) fn create(parent: HWND) -> Result<HWND, String> {
    unsafe {
        let cls = wide(CLASS);
        let mut wc: WNDCLASSW = zeroed();
        wc.lpszClassName = cls.as_ptr();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = GetModuleHandleW(null());
        wc.hCursor = LoadCursorW(0, IDC_ARROW);
        wc.style = CS_DBLCLKS;
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err("注册日程轴失败".into());
        }
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            wide("日程时间轴：滚轮滚动，双击编辑；选择后使用完成按钮").as_ptr(),
            WS_CHILD | WS_VSCROLL | WS_TABSTOP,
            0,
            0,
            1,
            1,
            parent,
            ids::SCHEDULE_AXIS as HMENU,
            wc.hInstance,
            null(),
        );
        if hwnd == 0 {
            Err("创建原生日程轴失败".into())
        } else {
            Ok(hwnd)
        }
    }
}
