//! A native named ListBox and filter edit. Native selection, scrolling, and accessible strings are retained.
use super::*;
use windows_sys::Win32::UI::{
    Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETSEL},
    Input::KeyboardAndMouse::{GetFocus, GetKeyState, VK_CONTROL, VK_F5, VK_RETURN},
};
mod bookmarks;
mod hover;
mod paint;
mod rows;
mod shortlist;
pub(super) use bookmarks::{Bookmarks, BOOKMARK_READY};
pub(super) use rows::Rows;
pub(super) const LABEL: i32 = 74;
pub(super) const FILTER: i32 = 75;
pub(super) const CLEAR: i32 = 76;
pub(super) const LIST: i32 = 77;
pub(super) const EMPTY: i32 = 78;
pub(super) const DETAIL: i32 = 79;
pub(super) const VIEW: i32 = 80;
pub(super) const FAVORITE: i32 = 81;
pub(super) const OWN: [i32; 8] = [LABEL, FILTER, CLEAR, LIST, EMPTY, DETAIL, VIEW, FAVORITE];
pub(super) fn active() -> bool {
    app(|a| a.visual && a.model.tab == Tab::Tray).unwrap_or(false)
}
pub(super) unsafe fn focus_on_entry(h: HWND) {
    let id = app(|a| {
        if !a.rows.visible.is_empty() {
            LIST
        } else if a.tray.busy() || !a.tray.items().is_empty() {
            FILTER
        } else {
            READ_TRAY
        }
    })
    .unwrap_or(FILTER);
    SetFocus(GetDlgItem(h, id));
}
pub(super) fn dark() -> bool {
    app(|a| a.visual && a.model.tab == Tab::Tray && !a.high_contrast).unwrap_or(false)
}
pub(super) fn high_contrast() -> bool {
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    unsafe {
        let mut hc: HIGHCONTRASTW = zeroed();
        hc.cbSize = size_of::<HIGHCONTRASTW>() as u32;
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        ) != 0
            && hc.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}
pub(super) fn extra(id: i32) -> Option<(&'static str, &'static str, u32, u32)> {
    use windows_sys::Win32::System::SystemServices::{SS_ENDELLIPSIS, SS_NOPREFIX, SS_OWNERDRAW};
    Some(match id {
        LABEL => ("STATIC", "筛选", SS_NOPREFIX, 0),
        FILTER => ("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, 0),
        CLEAR => ("BUTTON", "清除", WS_TABSTOP | BS_OWNERDRAW as u32, 0),
        VIEW => ("BUTTON", "查看常用", WS_TABSTOP | BS_OWNERDRAW as u32, 0),
        FAVORITE => ("BUTTON", "加入常用", WS_TABSTOP | BS_OWNERDRAW as u32, 0),
        LIST => (
            "LISTBOX",
            "通知区域项目",
            WS_TABSTOP
                | WS_VSCROLL
                | (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
            0,
        ),
        EMPTY => ("STATIC", "", SS_OWNERDRAW, 0),
        DETAIL => ("STATIC", "", SS_NOPREFIX | SS_ENDELLIPSIS, 0),
        _ => return None,
    })
}
pub(super) unsafe fn init(h: HWND) {
    hover::attach(GetDlgItem(h, LIST));
    let e = GetDlgItem(h, FILTER);
    SendMessageW(e, EM_SETLIMITTEXT, 96, 0);
    SendMessageW(
        e,
        EM_SETCUEBANNER,
        1,
        wide("输入名称查找").as_ptr() as isize,
    );
    for id in OWN {
        ShowWindow(GetDlgItem(h, id), SW_HIDE);
    }
}
unsafe fn show(h: HWND, id: i32, on: bool) {
    let child = GetDlgItem(h, id);
    if child != 0 && (GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0) != on {
        ShowWindow(child, if on { SW_SHOWNA } else { SW_HIDE });
    }
}
unsafe fn button(h: HWND, id: i32, owner: bool) {
    let c = GetDlgItem(h, id);
    if c == 0 {
        return;
    }
    let style = GetWindowLongW(c, GWL_STYLE) as u32;
    let next =
        (style & !(BS_TYPEMASK as u32)) | if owner { BS_OWNERDRAW } else { BS_PUSHBUTTON } as u32;
    if next != style {
        SetWindowLongW(c, GWL_STYLE, next as i32);
        SetWindowPos(
            c,
            0,
            0,
            0,
            0,
            0,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_FRAMECHANGED,
        );
    }
}
pub(super) fn leave(h: HWND) {
    if app(|a| std::mem::take(&mut a.showing_tray)) != Some(true) {
        return;
    }
    unsafe {
        for id in OWN {
            show(h, id, false);
        }
        for id in [11, KICK, SETTINGS, READ_TRAY] {
            button(h, id, false);
        }
        InvalidateRect(h, null(), 1);
    }
}
pub(super) fn render(h: HWND) {
    let enter = app(|a| !std::mem::replace(&mut a.showing_tray, true)).unwrap_or(false);
    unsafe {
        if enter {
            app(|a| a.bookmarks.reload(h));
            for id in [12, 13, 14, BODY] {
                show(h, id, false);
            }
            for id in [11, KICK, SETTINGS, READ_TRAY] {
                button(h, id, true);
            }
            for id in [
                BRAND, 11, TITLE, STATUS, LABEL, FILTER, CLEAR, DETAIL, VIEW, FAVORITE, READ_TRAY,
                KICK, SETTINGS,
            ] {
                show(h, id, true);
            }
            text(h, 11, "返回总览");
            text(h, TITLE, "系统托盘");
            text(h, KICK, "转到系统托盘");
            text(h, SETTINGS, "任务栏设置");
            layout(h);
            InvalidateRect(h, null(), 1);
        }
        sync(h);
    }
}
fn field(h: HWND, id: i32) -> String {
    unsafe {
        // A 256-character MSAA name can use 512 UTF-16 code units.
        let mut b = [0u16; 640];
        let n = GetWindowTextW(GetDlgItem(h, id), b.as_mut_ptr(), b.len() as i32);
        String::from_utf16_lossy(&b[..n.max(0) as usize])
    }
}
fn label(h: HWND, id: i32, s: &str) {
    if field(h, id) != s {
        text(h, id, s);
    }
}
fn index(v: isize) -> Option<usize> {
    usize::try_from(v).ok()
}
unsafe fn sync(h: HWND) {
    let list = GetDlgItem(h, LIST);
    let query = field(h, FILTER);
    let sel = index(SendMessageW(list, LB_GETCURSEL, 0, 0));
    let top = index(SendMessageW(list, LB_GETTOPINDEX, 0, 0)).unwrap_or(0);
    let Some((patch, d, total, count, busy, note, view, saved)) = app(|a| {
        let next = shortlist::project(a.tray.items(), &a.bookmarks.saved, &query, a.bookmarks.view);
        let p = a.rows.update(next, sel, top);
        (
            p,
            a.tray.describe(),
            a.tray.items().len(),
            a.rows.visible.len(),
            a.tray.busy(),
            a.bookmarks.notice.clone().or_else(|| a.note.clone()),
            a.bookmarks.view,
            a.bookmarks.saved.len(),
        )
    }) else {
        return;
    };
    if let Some(p) = patch {
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        for s in &p.labels {
            SendMessageW(list, LB_ADDSTRING, 0, wide(s).as_ptr() as isize);
        }
        if let Some(s) = p.selected {
            SendMessageW(list, LB_SETCURSEL, s, 0);
            SendMessageW(list, LB_SETTOPINDEX, p.top, 0);
        }
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, null(), 1);
    }
    let empty = if view && saved == 0 {
        (
            "还没有常用项".to_owned(),
            "回到全部项目，选中一行后点「加入常用」。".to_string(),
        )
    } else if (if view { saved } else { total }) > 0 && count == 0 && !query.trim().is_empty() {
        (
            "没有匹配的项目".to_owned(),
            "换个关键词，或点「清除」显示全部项目。".to_string(),
        )
    } else {
        (d.heading.to_string(), d.detail.clone())
    };
    label(h, EMPTY, &format!("{}\n{}", empty.0, empty.1));
    label(
        h,
        TITLE,
        if view {
            "系统托盘 · 常用"
        } else {
            "系统托盘"
        },
    );
    label(
        h,
        VIEW,
        &if view {
            "查看全部".to_owned()
        } else {
            format!("查看常用 ({saved})")
        },
    );
    if count == 0 && GetFocus() == list {
        SetFocus(GetDlgItem(h, FILTER));
    }
    show(h, LIST, count > 0);
    show(h, EMPTY, count == 0);
    let status = if let Some(s) = note {
        s
    } else if view {
        format!("已保存 {saved} 项常用；当前显示 {count} 项。")
    } else if !query.trim().is_empty() && total > 0 {
        format!("{}　/　匹配 {count} 项", d.status)
    } else {
        d.status
    };
    label(h, STATUS, &status);
    label(
        h,
        READ_TRAY,
        if busy {
            "正在刷新…"
        } else {
            "刷新列表"
        },
    );
    let refresh = GetDlgItem(h, READ_TRAY);
    if busy && GetFocus() == refresh {
        // Move before disabling the focused button. A completed read must not steal focus back.
        SetFocus(if count > 0 {
            list
        } else {
            GetDlgItem(h, FILTER)
        });
    }
    EnableWindow(refresh, (!busy) as i32);
    EnableWindow(GetDlgItem(h, CLEAR), (!query.is_empty()) as i32);
    detail(h, GetFocus() == list);
}
fn selected_item(h: HWND) -> Option<shortlist::Item> {
    let i = unsafe { index(SendMessageW(GetDlgItem(h, LIST), LB_GETCURSEL, 0, 0)) }?;
    app(|a| a.rows.visible.get(i).cloned()).flatten()
}
fn selected(h: HWND) -> Option<String> {
    selected_item(h).map(|r| r.name)
}
fn detail(h: HWND, browsing: bool) {
    let row = selected_item(h);
    let can_set = row.is_some() && app(|a| a.bookmarks.can_set()) == Some(true);
    label(
        h,
        FAVORITE,
        if row.as_ref().is_some_and(|r| r.favorite) {
            "移出常用"
        } else {
            "加入常用"
        },
    );
    unsafe {
        let b = GetDlgItem(h, FAVORITE);
        if !can_set && GetFocus() == b {
            SetFocus(GetDlgItem(h, if row.is_some() { LIST } else { VIEW }));
        }
        EnableWindow(b, can_set as i32);
    }
    let description = || {
        row.as_ref().map(|r| {
            let mut name = r.accessible_name();
            if !r.favorite && r.ordinal > 1 {
                name.push_str(&format!(" · 同名第 {} 项", r.ordinal));
            }
            name
        })
    };
    let stale = || app(|a| a.tray.stale_detail().map(str::to_owned)).flatten();
    let hint = if browsing {
        description().or_else(stale)
    } else {
        stale().or_else(description)
    }
    .unwrap_or_else(|| "要操作应用图标，点「转到系统托盘」，再用方向键选择。".into());
    label(h, DETAIL, &hint);
}
fn full_name(h: HWND) {
    if let Some(s) = selected(h) {
        if app(|a| a.fixture) == Some(true) {
            return;
        }
        unsafe {
            MessageBoxW(
                h,
                wide(&s).as_ptr(),
                wide("托盘项目名称").as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
}
pub(super) fn native_action(h: HWND, operation: harbor_tray_bridge::Operation) {
    let Some(row) = selected_item(h) else { return; };
    let result = app(|a| {
        let identity = a.tray.identity(&row.name, row.ordinal)
            .ok_or_else(|| "此项目没有当前可操作身份，请刷新列表后重试。".to_owned())?;
        if unsafe { SetTimer(h, TIMER, 200, None) } == 0 {
            return Err("无法启动托盘操作计时器。".to_owned());
        }
        a.tray_action.start(identity, operation)
    }).unwrap_or_else(|| Err("控制中心已关闭。".into()));
    app(|a| a.note = Some(match result {
        Ok(()) => "正在请求选中项目的原生操作…".into(),
        Err(e) => e,
    }));
    render(h);
}
pub(super) unsafe fn notify(h: HWND, id: i32, notification: u32) {
    match (id, notification) {
        (FILTER, EN_CHANGE) => sync(h),
        (FILTER, EN_SETFOCUS | EN_KILLFOCUS) => {
            InvalidateRect(h, null(), 1);
        }
        (LIST, LBN_SELCHANGE) => detail(h, GetFocus() == GetDlgItem(h, LIST)),
        (LIST, LBN_SETFOCUS) => detail(h, true),
        (LIST, LBN_KILLFOCUS) => detail(h, false),
        (LIST, LBN_DBLCLK) => full_name(h),
        (VIEW, 0) => {
            app(|a| a.bookmarks.view = !a.bookmarks.view);
            sync(h);
            SetFocus(GetDlgItem(
                h,
                if app(|a| !a.rows.visible.is_empty()) == Some(true) {
                    LIST
                } else {
                    VIEW
                },
            ));
        }
        (FAVORITE, 0) => toggle(h),
        (CLEAR, 0) => {
            text(h, FILTER, "");
            SetFocus(GetDlgItem(h, FILTER));
        }
        _ => {}
    }
}
unsafe fn toggle(h: HWND) {
    if let Some(row) = selected_item(h) {
        app(|a| a.bookmarks.set(h, &row));
        sync(h);
    }
}
pub(super) unsafe fn dispatch_key(h: HWND, message: &MSG) -> bool {
    matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) && key(h, message.wParam as u32)
}
pub(super) unsafe fn key(h: HWND, key: u32) -> bool {
    if !active() {
        return false;
    }
    match key {
        v if v == VK_F5 as u32 => {
            if app(|a| !a.tray.busy()) == Some(true) {
                action(h, READ_TRAY);
            }
        }
        70 if GetKeyState(VK_CONTROL as i32) < 0 => {
            let e = GetDlgItem(h, FILTER);
            SetFocus(e);
            SendMessageW(e, EM_SETSEL, 0, -1);
        }
        68 if GetKeyState(VK_CONTROL as i32) < 0 && GetFocus() == GetDlgItem(h, LIST) => toggle(h),
        v if v == windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_APPS as u32
            && GetFocus() == GetDlgItem(h, LIST) => native_action(h, harbor_tray_bridge::Operation::ContextMenu),
        v if v == windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_F10 as u32
            && GetKeyState(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT as i32) < 0
            && GetFocus() == GetDlgItem(h, LIST) => native_action(h, harbor_tray_bridge::Operation::ContextMenu),
        79 if GetKeyState(VK_CONTROL as i32) < 0 && GetFocus() == GetDlgItem(h, LIST) =>
            native_action(h, harbor_tray_bridge::Operation::Focus),
        v if v == VK_RETURN as u32 && [VIEW, FAVORITE].contains(&GetDlgCtrlID(GetFocus())) => {
            SendMessageW(GetFocus(), BM_CLICK, 0, 0);
        }
        v if v == VK_RETURN as u32 && GetFocus() == GetDlgItem(h, LIST) => full_name(h),
        v if v == VK_ESCAPE as u32 => {
            if !field(h, FILTER).is_empty() {
                text(h, FILTER, "");
                SetFocus(GetDlgItem(h, FILTER));
            } else {
                action(h, 11);
            }
        }
        _ => return false,
    }
    true
}
pub(super) unsafe fn geometry(h: HWND, d: u32, inner: i32, height: i32) {
    let mv = |id, x, y, w: i32, v: i32| {
        let c = GetDlgItem(h, id);
        if c != 0 {
            MoveWindow(c, px(x, d), px(y, d), px(w.max(1), d), px(v.max(1), d), 1);
        }
    };
    mv(BRAND, 20, 12, inner - 100, 20);
    mv(11, inner - 70, 8, 90, 27);
    mv(TITLE, 20, 41, inner - 117, 32);
    mv(VIEW, inner - 90, 41, 110, 30);
    mv(STATUS, 21, 79, inner, 26);
    mv(LABEL, 21, 118, 40, 24);
    mv(FILTER, 69, 117, inner - 117, 21);
    mv(CLEAR, inner - 34, 112, 54, 30);
    for id in [LIST, EMPTY] {
        mv(id, 20, 151, inner, height - 245);
    }
    mv(DETAIL, 21, height - 86, inner - 112, 35);
    mv(FAVORITE, inner - 84, height - 86, 104, 31);
    let third = (inner - 16) / 3;
    for (i, id) in [READ_TRAY, KICK, SETTINGS].into_iter().enumerate() {
        mv(
            id,
            20 + (third + 8) * i as i32,
            height - 47,
            if i == 2 {
                inner - 2 * (third + 8)
            } else {
                third
            },
            33,
        );
    }
    let list = GetDlgItem(h, LIST);
    if list != 0 {
        SendMessageW(list, LB_SETITEMHEIGHT, 0, px(34, d) as isize);
    }
}
pub(super) use paint::{background, colors, draw, owner};
