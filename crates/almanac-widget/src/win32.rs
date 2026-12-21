//! Native, accessible Win32 presentation and profile-scoped widget shell.

#[cfg(test)]
#[path = "win32/test_thread.rs"]
mod g2_test_thread;
use crate::{
    control_ids as ids,
    model::{self, DateError},
};
use harbor_almanac_core::Date;
use harbor_widget_layout::{
    instance::{acquire, Instance},
    native::{self, ControlFonts, FontRole},
    Kind, PositionStore, Prefs, Store as LayoutStore,
};
use std::{
    cell::RefCell,
    mem::zeroed,
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::GetLocalTime,
        SystemServices::{SS_LEFT, SS_NOPREFIX},
    },
    UI::{
        HiDpi::{
            AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow,
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{
            EnableWindow, GetFocus, GetKeyState, SetFocus, VK_RETURN, VK_SHIFT, VK_TAB,
        },
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.Almanac.v1";
const TITLE: &str = "HarborDesk · 黄历";
const BASE: [i32; 2] = [680, 720];
const MENU_LOCK: u32 = 4700;
const MENU_SCALE_FIRST: u32 = 4710;
const EN_KILLFOCUS: u32 = 0x0200;
const WM_SETTEXT: u32 = 0x000c;

struct Widget {
    style_identity: Option<harbor_widget_style::runtime::Identity>,
    selected: Date,
    date_text: String,
    date_status: String,
    layout: Option<LayoutStore>,
    position: Option<PositionStore>,
    prefs: Prefs,
    fonts: Option<ControlFonts>,
    font_scale: Option<f32>,
    last_origin: Option<(i32, i32)>,
    position_writes_enabled: bool,
    notice: String,
    post_quit: bool,
}

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static TEST_TODAY: std::cell::Cell<Option<Date>> = const { std::cell::Cell::new(None) };
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WIDGET.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn today() -> Result<Date, String> {
    if let Some(fixed) = TEST_TODAY.with(std::cell::Cell::get) {
        return Ok(fixed);
    }
    let mut local: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut local) };
    Date::new(local.wYear.into(), local.wMonth as u8, local.wDay as u8)
        .ok_or_else(|| "系统本地日期超出黄历 1900–2100 年数据范围".into())
}

fn data_directory() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("HarborDesk").join("Almanac"))
        .ok_or_else(|| "找不到有效的 LOCALAPPDATA 配置目录".into())
}

fn instance_data_directory(root: &Path, date_text: Option<&str>) -> PathBuf {
    let Some(date_text) = date_text else {
        return root.to_path_buf();
    };
    let key = match model::parse_date(date_text) {
        Ok(date) => model::format_date(date),
        Err(_) => format!("invalid-{:016x}", stable_hash(date_text.as_bytes())),
    };
    root.join("DateInstances").join(key)
}

fn stable_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

fn layout_requires_rescale(old: Prefs, next: Prefs) -> bool {
    old.scale != next.scale
}

fn should_persist_move(
    locked: bool,
    previous: Option<(i32, i32)>,
    current: Option<(i32, i32)>,
) -> bool {
    !locked && previous.is_some() && current.is_some() && previous != current
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn id(value: u32) -> i32 {
    value as i32
}

fn send_text(hwnd: HWND, value: &str) {
    let value = wide(value);
    unsafe { SendMessageW(hwnd, WM_SETTEXT, 0, value.as_ptr() as LPARAM) };
}

fn control_text(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut value = vec![0u16; length + 2];
    let copied = unsafe { GetWindowTextW(hwnd, value.as_mut_ptr(), value.len() as i32) };
    String::from_utf16_lossy(&value[..copied.max(0) as usize])
}

fn create_control(
    parent: HWND,
    class: &str,
    caption: &str,
    control_id: u32,
    style: u32,
    ex_style: u32,
) -> Result<HWND, String> {
    let class = wide(class);
    let caption = wide(caption);
    let control = unsafe {
        CreateWindowExW(
            ex_style,
            class.as_ptr(),
            caption.as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            parent,
            control_id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if control == 0 {
        Err(format!(
            "创建黄历原生控件 {control_id} 失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(control)
    }
}

fn add_static(parent: HWND, text: &str, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "STATIC",
        text,
        control_id,
        (SS_LEFT | SS_NOPREFIX) as u32,
        0,
    )
}

fn add_button(parent: HWND, text: &str, control_id: u32, default: bool) -> Result<HWND, String> {
    create_control(
        parent,
        "BUTTON",
        text,
        control_id,
        (if default {
            BS_DEFPUSHBUTTON
        } else {
            BS_PUSHBUTTON
        }) as u32
            | WS_TABSTOP
            | BS_NOTIFY as u32,
        0,
    )
}

fn add_date_edit(parent: HWND) -> Result<HWND, String> {
    create_control(
        parent,
        "EDIT",
        "",
        ids::ID_DATE_EDIT,
        ES_AUTOHSCROLL as u32 | WS_TABSTOP | WS_BORDER,
        WS_EX_CLIENTEDGE,
    )
}

fn add_details_edit(parent: HWND) -> Result<HWND, String> {
    create_control(
        parent,
        "EDIT",
        "",
        ids::ID_DETAILS,
        ES_MULTILINE as u32
            | ES_AUTOVSCROLL as u32
            | ES_READONLY as u32
            | ES_NOHIDESEL as u32
            | WS_VSCROLL
            | WS_TABSTOP
            | WS_BORDER,
        WS_EX_CLIENTEDGE,
    )
}

fn place(hwnd: HWND, control_id: u32, x: i32, y: i32, w: i32, h: i32, scale: f32) {
    let child = unsafe { GetDlgItem(hwnd, id(control_id)) };
    if child == 0 {
        return;
    }
    unsafe {
        SetWindowPos(
            child,
            0,
            (x as f32 * scale).round() as i32,
            (y as f32 * scale).round() as i32,
            ((w as f32 * scale).round() as i32).max(1),
            ((h as f32 * scale).round() as i32).max(1),
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn apply_fonts(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    let changed = with_widget(|widget| {
        widget
            .font_scale
            .is_none_or(|previous| (previous - scale).abs() >= f32::EPSILON)
    })
    .unwrap_or(true);
    if !changed {
        return;
    }
    let fonts = ControlFonts::new(scale);
    for control_id in ids::ALL {
        let child = unsafe { GetDlgItem(hwnd, id(control_id)) };
        if child == 0 {
            continue;
        }
        let role = match control_id {
            ids::ID_TITLE => FontRole::Heading,
            ids::ID_GREGORIAN | ids::ID_LUNAR | ids::ID_LABEL => FontRole::Day,
            ids::ID_STATUS | ids::ID_HINT | ids::ID_NOTICE => FontRole::Caption,
            _ => FontRole::Body,
        };
        fonts.apply(child, role);
    }
    let old = with_widget(|widget| {
        widget.font_scale = Some(scale);
        widget.fonts.replace(fonts)
    })
    .flatten();
    drop(old);
}

fn layout_controls(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    place(hwnd, ids::ID_TITLE, 20, 15, 640, 36, scale);
    place(hwnd, ids::ID_GREGORIAN, 20, 58, 640, 32, scale);
    place(hwnd, ids::ID_LUNAR, 20, 96, 640, 32, scale);
    place(hwnd, ids::ID_LABEL, 20, 134, 640, 28, scale);
    place(hwnd, ids::ID_DATE_PROMPT, 20, 175, 76, 30, scale);
    place(hwnd, ids::ID_DATE_EDIT, 102, 173, 160, 34, scale);
    place(hwnd, ids::ID_SHOW_DATE, 270, 173, 84, 34, scale);
    place(hwnd, ids::ID_PREVIOUS, 364, 173, 76, 34, scale);
    place(hwnd, ids::ID_TODAY, 450, 173, 78, 34, scale);
    place(hwnd, ids::ID_NEXT, 538, 173, 76, 34, scale);
    place(hwnd, ids::ID_STATUS, 20, 218, 640, 30, scale);
    place(hwnd, ids::ID_SOLAR_TERM, 20, 258, 640, 28, scale);
    place(hwnd, ids::ID_FESTIVALS, 20, 292, 640, 32, scale);
    place(hwnd, ids::ID_HOLIDAY, 20, 330, 640, 32, scale);
    place(hwnd, ids::ID_DIRECTIONS, 20, 368, 640, 28, scale);
    place(hwnd, ids::ID_DETAILS_PROMPT, 20, 408, 640, 28, scale);
    place(hwnd, ids::ID_DETAILS, 20, 442, 640, 218, scale);
    place(hwnd, ids::ID_HINT, 20, 670, 640, 24, scale);
    place(hwnd, ids::ID_NOTICE, 20, 698, 640, 18, scale);
}

fn localize_parse_error(error: DateError) -> &'static str {
    match error {
        DateError::Format => "日期格式请使用 YYYY-MM-DD。",
        DateError::Invalid => "这不是有效的公历日期。",
        DateError::OutsideRange => "黄历数据仅覆盖 1900-01-01 至 2100-12-31。",
    }
}

fn status_for(date: Date, requested_status: &str) -> String {
    if !requested_status.is_empty() {
        return requested_status.to_owned();
    }
    if model::lookup_date(date).is_none() {
        return "所选日期超出黄历数据范围（1900-01-01 至 2100-12-31）。".into();
    }
    let day = model::lookup_date(date).unwrap();
    match day.holiday {
        Some(holiday) if holiday.work => format!("{}：调休工作日。", holiday.name),
        Some(holiday) => format!("{}：放假。", holiday.name),
        None => "黄历数据已载入。".into(),
    }
}

fn render(hwnd: HWND) {
    let Some((date, date_text, date_status, notice)) = with_widget(|widget| {
        (
            widget.selected,
            widget.date_text.clone(),
            widget.date_status.clone(),
            widget.notice.clone(),
        )
    }) else {
        return;
    };
    let valid_selection = date_status.is_empty()
        && model::parse_date(&date_text).is_ok_and(|input_date| input_date == date);
    let day = valid_selection.then(|| model::lookup_date(date)).flatten();
    let date_text_control = unsafe { GetDlgItem(hwnd, id(ids::ID_DATE_EDIT)) };
    if unsafe { GetFocus() } != date_text_control && control_text(date_text_control) != date_text {
        send_text(date_text_control, &date_text);
    }
    let gregorian = if valid_selection {
        format!(
            "公历：{}　{}",
            model::format_date(date),
            date.weekday_sun0().map_or("星期未知", model::weekday_label)
        )
    } else {
        format!("公历：{date_text}")
    };
    set_caption(hwnd, ids::ID_GREGORIAN, &gregorian);
    set_caption(
        hwnd,
        ids::ID_LUNAR,
        &day.as_ref().map_or_else(
            || "农历：无数据".into(),
            |item| format!("农历：{}　（{}）", item.lunar_date, item.label),
        ),
    );
    set_caption(hwnd, ids::ID_LABEL, "黄历原始记录 · 宜忌按来源顺序保留");
    set_caption(hwnd, ids::ID_STATUS, &status_for(date, &date_status));
    set_caption(
        hwnd,
        ids::ID_SOLAR_TERM,
        &format!(
            "节气：{}",
            day.as_ref()
                .and_then(|item| item.solar_term)
                .unwrap_or("无")
        ),
    );
    set_caption(
        hwnd,
        ids::ID_FESTIVALS,
        &format!(
            "节日：{}",
            day.as_ref()
                .map_or("无".to_owned(), |item| model::join_source_items(
                    &item.festivals
                ))
        ),
    );
    set_caption(
        hwnd,
        ids::ID_HOLIDAY,
        &format!(
            "节假日：{}",
            day.as_ref().map_or_else(
                || "无数据".to_owned(),
                |item| model::holiday_description(item.holiday)
            )
        ),
    );
    set_caption(
        hwnd,
        ids::ID_DIRECTIONS,
        &format!(
            "方位：财神 {}　喜神 {}　福神 {}　阳贵人 {}",
            day.as_ref().map_or("—", |item| item.directions.wealth),
            day.as_ref().map_or("—", |item| item.directions.joy),
            day.as_ref().map_or("—", |item| item.directions.fortune),
            day.as_ref().map_or("—", |item| item.directions.yang_noble),
        ),
    );
    set_caption(
        hwnd,
        ids::ID_DETAILS_PROMPT,
        "宜忌、干支与方位明细（可滚动）",
    );
    send_text(
        unsafe { GetDlgItem(hwnd, id(ids::ID_DETAILS)) },
        &day.as_ref().map_or_else(
            || format!("所选日期（{date_text}）没有可用的黄历记录。\r\n内置数据范围：1900-01-01 至 2100-12-31。"),
            model::details,
        ),
    );
    set_caption(
        hwnd,
        ids::ID_HINT,
        "输入 YYYY-MM-DD 后按 Enter；Tab 切换日期与按钮；明细支持键盘滚动。",
    );
    set_caption(hwnd, ids::ID_NOTICE, &notice);
    let previous = model::shift_date(date, -1).is_some();
    let next = model::shift_date(date, 1).is_some();
    unsafe {
        EnableWindow(GetDlgItem(hwnd, id(ids::ID_PREVIOUS)), previous as i32);
        EnableWindow(GetDlgItem(hwnd, id(ids::ID_NEXT)), next as i32);
    }
}

fn set_caption(hwnd: HWND, control_id: u32, value: &str) {
    send_text(unsafe { GetDlgItem(hwnd, id(control_id)) }, value);
}

fn create_controls(hwnd: HWND, date_text: &str, date_status: &str) -> Result<(), String> {
    add_static(hwnd, "每日黄历", ids::ID_TITLE)?;
    add_static(hwnd, "", ids::ID_GREGORIAN)?;
    add_static(hwnd, "", ids::ID_LUNAR)?;
    add_static(hwnd, "", ids::ID_LABEL)?;
    add_static(hwnd, "日期", ids::ID_DATE_PROMPT)?;
    add_date_edit(hwnd)?;
    add_button(hwnd, "显示", ids::ID_SHOW_DATE, true)?;
    add_button(hwnd, "前一天", ids::ID_PREVIOUS, false)?;
    add_button(hwnd, "今天", ids::ID_TODAY, false)?;
    add_button(hwnd, "后一天", ids::ID_NEXT, false)?;
    add_static(hwnd, "", ids::ID_STATUS)?;
    add_static(hwnd, "", ids::ID_SOLAR_TERM)?;
    add_static(hwnd, "", ids::ID_FESTIVALS)?;
    add_static(hwnd, "", ids::ID_HOLIDAY)?;
    add_static(hwnd, "", ids::ID_DIRECTIONS)?;
    add_static(hwnd, "", ids::ID_DETAILS_PROMPT)?;
    add_details_edit(hwnd)?;
    add_static(hwnd, "", ids::ID_HINT)?;
    add_static(hwnd, "", ids::ID_NOTICE)?;
    with_widget(|widget| {
        widget.date_text = date_text.to_owned();
        widget.date_status = date_status.to_owned();
    });
    apply_fonts(hwnd);
    layout_controls(hwnd);
    render(hwnd);
    Ok(())
}

fn window_origin(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rect: RECT = unsafe { zeroed() };
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some((rect.left, rect.top))
}

fn save_position(hwnd: HWND, origin: (i32, i32)) {
    let error = with_widget(|widget| {
        if !widget.position_writes_enabled {
            return None;
        }
        widget
            .position
            .as_mut()
            .and_then(|position| position.save(origin).err())
    })
    .flatten();
    if let Some(error) = error {
        with_widget(|widget| {
            widget.notice = format!("窗口位置未保存：{error}");
            widget.position = None;
        });
        render(hwnd);
    }
}

fn apply_position_change(hwnd: HWND, previous: Option<(i32, i32)>) {
    let current = window_origin(hwnd);
    with_widget(|widget| widget.last_origin = current);
    if let (Some(previous), Some(current)) = (previous, current) {
        if previous != current {
            save_position(hwnd, current);
        }
    }
}

fn choose_layout(hwnd: HWND, command_id: u32) -> bool {
    if harbor_widget_style::native::runtime::is_attached(hwnd) {
        let old = with_widget(|w| w.prefs).unwrap_or_default();
        if let Some(next) = native::choice(old, command_id) {
            if let Err(error) = harbor_widget_style::native::runtime::set_layout(hwnd, next) {
                with_widget(|w| w.notice = error);
            }
            return true;
        }
    }
    if command_id != MENU_LOCK && !(MENU_SCALE_FIRST..MENU_SCALE_FIRST + 5).contains(&command_id) {
        return false;
    }
    let Some((old, next)) = with_widget(|widget| {
        native::choice(widget.prefs, command_id).map(|next| (widget.prefs, next))
    })
    .flatten() else {
        return false;
    };
    if old == next {
        return true;
    }
    let previous = window_origin(hwnd);
    let saved = with_widget(|widget| {
        let Some(layout) = &mut widget.layout else {
            widget.notice = "黄历缩放/锁定设置只读。".into();
            return false;
        };
        match layout.save(next) {
            Ok(()) => {
                widget.prefs = next;
                true
            }
            Err(error) => {
                widget.notice = format!("黄历缩放/锁定设置未保存：{error}");
                widget.layout = None;
                false
            }
        }
    })
    .unwrap_or(false);
    if saved && layout_requires_rescale(old, next) {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if let Err(error) = native::rescale(hwnd, BASE, next, None, dpi) {
            with_widget(|widget| widget.notice = format!("缩放已保存，调整窗口失败：{error}"));
        } else {
            apply_fonts(hwnd);
            layout_controls(hwnd);
            apply_position_change(hwnd, previous);
        }
    }
    if saved {
        native::sync_menu(hwnd, next, true);
    }
    render(hwnd);
    true
}

fn select_date(hwnd: HWND, date: Date) {
    with_widget(|widget| {
        widget.selected = date;
        widget.date_text = model::format_date(date);
        widget.date_status.clear();
        widget.notice.clear();
    });
    render(hwnd);
}

fn submit_date(hwnd: HWND) {
    let input = control_text(unsafe { GetDlgItem(hwnd, id(ids::ID_DATE_EDIT)) });
    match model::parse_date(&input) {
        Ok(date) => select_date(hwnd, date),
        Err(error) => {
            with_widget(|widget| {
                widget.date_text = input;
                widget.date_status = localize_parse_error(error).to_owned();
            });
            render(hwnd);
        }
    }
}

fn navigate(hwnd: HWND, direction: i8) {
    let selected = with_widget(|widget| widget.selected);
    if let Some(date) = selected.and_then(|date| model::shift_date(date, direction)) {
        select_date(hwnd, date);
    }
}

fn locked_move_response(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if with_widget(|widget| widget.prefs.locked).unwrap_or(false) {
        unsafe { native::locked_move(hwnd, message, wparam, lparam) }
    } else {
        None
    }
}

fn sync_menu(hwnd: HWND) {
    if let Some((prefs, writable)) = with_widget(|widget| (widget.prefs, widget.layout.is_some())) {
        native::sync_menu(hwnd, prefs, writable);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(result) =
        harbor_widget_style::native::runtime::dispatch(hwnd, message, wparam, lparam)
    {
        return result;
    }
    if let Some(result) = locked_move_response(hwnd, message, wparam, lparam) {
        return result;
    }
    match message {
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let dc = wparam as HDC;
            unsafe {
                SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                SetBkMode(dc, TRANSPARENT as i32);
                GetSysColorBrush(COLOR_WINDOW) as LRESULT
            }
        }
        WM_CTLCOLORBTN => {
            let dc = wparam as HDC;
            unsafe {
                SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                SetBkMode(dc, TRANSPARENT as i32);
                GetSysColorBrush(COLOR_WINDOW) as LRESULT
            }
        }
        WM_CREATE => {
            let (text, status) =
                with_widget(|widget| (widget.date_text.clone(), widget.date_status.clone()))
                    .unwrap_or_default();
            if let Err(error) = create_controls(hwnd, &text, &status) {
                with_widget(|widget| widget.notice = error);
                return -1;
            }
            0
        }
        WM_SIZE => {
            apply_fonts(hwnd);
            layout_controls(hwnd);
            0
        }
        WM_DPICHANGED => {
            if lparam != 0 {
                let suggested = unsafe { &*(lparam as *const RECT) };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        0,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            let prefs = with_widget(|widget| widget.prefs).unwrap_or_default();
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            if let Err(error) = native::rescale(hwnd, BASE, prefs, None, dpi) {
                with_widget(|widget| widget.notice = error);
            }
            apply_fonts(hwnd);
            layout_controls(hwnd);
            with_widget(|widget| widget.last_origin = window_origin(hwnd));
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE
            if message == WM_DISPLAYCHANGE || wparam == SPI_SETWORKAREA as usize =>
        {
            let previous = window_origin(hwnd);
            let prefs = with_widget(|widget| widget.prefs).unwrap_or_default();
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            if let Err(error) = native::rescale(hwnd, BASE, prefs, None, dpi) {
                with_widget(|widget| widget.notice = error);
            }
            apply_fonts(hwnd);
            layout_controls(hwnd);
            apply_position_change(hwnd, previous);
            0
        }
        WM_INITMENUPOPUP => {
            sync_menu(hwnd);
            0
        }
        WM_ENTERSIZEMOVE => {
            let origin = window_origin(hwnd);
            with_widget(|widget| widget.last_origin = origin);
            0
        }
        WM_EXITSIZEMOVE => {
            let (previous, locked) =
                with_widget(|widget| (widget.last_origin, widget.prefs.locked))
                    .unwrap_or((None, true));
            let current = window_origin(hwnd);
            with_widget(|widget| widget.last_origin = current);
            if should_persist_move(locked, previous, current) {
                if let Some(current) = current {
                    save_position(hwnd, current);
                }
            }
            0
        }
        WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            unsafe {
                InvalidateRect(hwnd, null(), 1);
                for control_id in ids::ALL {
                    InvalidateRect(GetDlgItem(hwnd, id(control_id)), null(), 1);
                }
            }
            0
        }
        WM_COMMAND => {
            let command_id = (wparam as u32) & 0xffff;
            let notification = ((wparam >> 16) & 0xffff) as u32;
            if lparam == 0 && choose_layout(hwnd, command_id) {
                return 0;
            }
            if command_id == ids::ID_DATE_EDIT && notification == EN_KILLFOCUS {
                submit_date(hwnd);
                return 0;
            }
            if notification == BN_CLICKED {
                match command_id {
                    ids::ID_SHOW_DATE => submit_date(hwnd),
                    ids::ID_PREVIOUS => navigate(hwnd, -1),
                    ids::ID_TODAY => match today() {
                        Ok(date) => select_date(hwnd, date),
                        Err(error) => {
                            with_widget(|widget| widget.date_status = error);
                            render(hwnd);
                        }
                    },
                    ids::ID_NEXT => navigate(hwnd, 1),
                    _ => {}
                }
            }
            0
        }
        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            if with_widget(|widget| widget.post_quit).unwrap_or(false) {
                unsafe { PostQuitMessage(0) };
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn register_class() -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class_name = wide(CLASS);
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: LoadIconW(0, IDI_APPLICATION),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "注册黄历窗口类失败：{}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

fn open_widget(data_dir: &Path, date_text: Option<&str>) -> Result<Widget, String> {
    let system_today = today()?;
    let (selected, date_text, date_status) = if let Some(input) = date_text {
        match model::parse_date(input) {
            Ok(date) => (date, model::format_date(date), String::new()),
            Err(error) => {
                let nearest_supported = if error == DateError::OutsideRange {
                    let year = input
                        .as_bytes()
                        .get(..4)
                        .filter(|year| year.iter().all(u8::is_ascii_digit))
                        .and_then(|year| std::str::from_utf8(year).ok())
                        .and_then(|year| year.parse::<i32>().ok());
                    year.map_or(system_today, |year| {
                        if year < Date::FIRST.year {
                            Date::FIRST
                        } else {
                            Date::LAST
                        }
                    })
                } else {
                    system_today
                };
                (
                    nearest_supported,
                    input.to_owned(),
                    localize_parse_error(error).to_owned(),
                )
            }
        }
    } else {
        (
            system_today,
            model::format_date(system_today),
            String::new(),
        )
    };
    let layout_dir = data_dir.join("WidgetLayout");
    let mut notice = String::new();
    let (layout, prefs) = match LayoutStore::open_in(&layout_dir, Kind::Almanac) {
        Ok(layout) => {
            let prefs = layout.prefs();
            (Some(layout), prefs)
        }
        Err(error) => {
            notice = format!("黄历缩放/锁定配置保持原样，只读：{error}");
            (None, Prefs::default())
        }
    };
    let position = match PositionStore::open_in(data_dir) {
        Ok(position) => Some(position),
        Err(error) => {
            if !notice.is_empty() {
                notice.push_str(" · ");
            }
            notice.push_str(&format!("黄历窗口位置配置保持原样，只读：{error}"));
            None
        }
    };
    Ok(Widget {
        style_identity: Some(harbor_widget_style::runtime::Identity::new(
            data_dir,
            harbor_widget_style::Kind::Almanac,
            "primary",
        )?),
        selected,
        date_text,
        date_status,
        layout,
        position,
        prefs,
        fonts: None,
        font_scale: None,
        last_origin: None,
        position_writes_enabled: false,
        notice,
        post_quit: true,
    })
}

fn for_self_check() -> Widget {
    let date = Date::new(2026, 2, 17).unwrap();
    Widget {
        style_identity: None,
        selected: date,
        date_text: model::format_date(date),
        date_status: String::new(),
        layout: None,
        position: None,
        prefs: Prefs::default(),
        fonts: None,
        font_scale: None,
        last_origin: None,
        position_writes_enabled: false,
        notice: String::new(),
        post_quit: false,
    }
}

fn initial_rect(prefs: Prefs, position: Option<(i32, i32)>) -> Result<RECT, String> {
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex_style = WS_EX_CONTROLPARENT;
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let area = native::work_area(position)?;
    native::placement(BASE, prefs, dpi, style, ex_style, area, position, 20)
}

// Apply only the actual instance; common Store owns persistence for these fields.
fn apply_unified_layout(hwnd: HWND, next: Prefs) -> Result<(), String> {
    let old = with_widget(|w| {
        let old = w.prefs;
        w.prefs = next;
        old
    })
    .ok_or("统一样式组件状态已退出")?;
    if old.scale != next.scale {
        native::rescale(
            hwnd,
            BASE,
            next,
            None,
            unsafe { GetDpiForWindow(hwnd) }.max(96),
        )?;
    }
    apply_fonts(hwnd);
    layout_controls(hwnd);
    native::sync_menu(hwnd, next, true);
    Ok(())
}

fn create_window(widget: Widget, visible: bool) -> Result<HWND, String> {
    register_class()?;
    let prefs = widget.prefs;
    let saved_position = widget.position.as_ref().and_then(PositionStore::get);
    WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
    let menu = match native::menu() {
        Ok(menu) => menu,
        Err(error) => {
            drop_state();
            return Err(error);
        }
    };
    let rect = match initial_rect(prefs, saved_position) {
        Ok(rect) => rect,
        Err(error) => {
            unsafe { DestroyMenu(menu) };
            drop_state();
            return Err(error);
        }
    };
    let class_name = wide(CLASS);
    let title = wide(TITLE);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            menu,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd == 0 {
        unsafe { DestroyMenu(menu) };
        drop_state();
        return Err(format!(
            "创建黄历窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let origin = window_origin(hwnd).unwrap_or((rect.left, rect.top));
    with_widget(|widget| widget.last_origin = Some(origin));
    sync_menu(hwnd);
    let actual_dpi = unsafe { GetDpiForWindow(hwnd) };
    let system_dpi = unsafe { GetDpiForSystem() };
    if actual_dpi != 0 && actual_dpi != system_dpi {
        if let Err(error) = native::rescale(hwnd, BASE, prefs, None, actual_dpi) {
            with_widget(|widget| widget.notice = error);
        }
        apply_fonts(hwnd);
        layout_controls(hwnd);
        with_widget(|widget| widget.last_origin = window_origin(hwnd));
    }
    if let Some(identity) = with_widget(|w| w.style_identity.clone()).flatten() {
        let seed = harbor_widget_style::runtime::Seed {
            layout: prefs,
            ..Default::default()
        };
        if let Err(error) = harbor_widget_style::native::runtime::attach(
            hwnd,
            identity,
            seed,
            harbor_widget_style::native::runtime::Consumer {
                layout: apply_unified_layout,
                paint: harbor_widget_style::native::runtime::PaintMode::Background,
            },
        ) {
            unsafe {
                DestroyWindow(hwnd);
            }
            return Err(error);
        }
    }
    if visible {
        unsafe {
            ShowWindow(hwnd, SW_SHOWNORMAL);
            UpdateWindow(hwnd);
            SetForegroundWindow(hwnd);
            SetFocus(GetDlgItem(hwnd, id(ids::ID_DATE_EDIT)));
        }
        with_widget(|widget| widget.position_writes_enabled = true);
    }
    Ok(hwnd)
}

fn drop_state() {
    let widget = WIDGET.with(|slot| slot.borrow_mut().take());
    drop(widget);
}

fn is_explicit_return_target(target_id: i32) -> bool {
    target_id == id(ids::ID_DATE_EDIT) || target_id == id(ids::ID_SHOW_DATE)
}

fn handle_explicit_return(hwnd: HWND, message: &MSG) -> bool {
    if !matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN)
        || message.wParam as u32 != VK_RETURN as u32
    {
        return false;
    }
    let target_id = unsafe { GetDlgCtrlID(message.hwnd) };
    if !is_explicit_return_target(target_id) {
        return false;
    }
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            (ids::ID_SHOW_DATE | (BN_CLICKED << 16)) as WPARAM,
            message.hwnd as LPARAM,
        );
    }
    true
}

fn navigate_tab(hwnd: HWND, focused: HWND, backwards: bool) -> bool {
    if focused == 0 || unsafe { GetParent(focused) } != hwnd {
        return false;
    }
    let next = unsafe { GetNextDlgTabItem(hwnd, focused, i32::from(backwards)) };
    if next == 0 || next == focused {
        return false;
    }
    unsafe { SetFocus(next) };
    true
}

fn handle_explicit_tab(hwnd: HWND, message: &MSG) -> bool {
    if message.message != WM_KEYDOWN || message.wParam as u32 != VK_TAB as u32 {
        return false;
    }
    let backwards = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
    navigate_tab(hwnd, message.hwnd, backwards)
}

fn message_loop(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "黄历窗口消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            if !handle_explicit_tab(hwnd, &message)
                && !handle_explicit_return(hwnd, &message)
                && IsDialogMessageW(hwnd, &message) == 0
            {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

fn run_with_date(date_text: Option<&str>) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let root = data_directory()?;
    let data_dir = instance_data_directory(&root, date_text);
    let owner = match acquire(&data_dir, "almanac.instance.lock", CLASS)? {
        Instance::Owner(file) => file,
        Instance::Existing => return Ok(()),
    };
    let hwnd = create_window(open_widget(&data_dir, date_text)?, true)?;
    let result = message_loop(hwnd);
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    drop_state();
    drop(owner);
    result
}

pub(super) fn run_today() -> Result<(), String> {
    run_with_date(None)
}

pub(super) fn run_date(date: &str) -> Result<(), String> {
    run_with_date(Some(date))
}

fn check_hidden_layout(hwnd: HWND) -> Result<(), String> {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 };
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
    let mut previous_effective_scale = 0.0f32;
    for scale_percent in [75, 100, 125, 150, 200] {
        let client_width = (BASE[0] as f32 * scale_percent as f32 / 100.).round() as i32;
        let client_height = (BASE[1] as f32 * scale_percent as f32 / 100.).round() as i32;
        let mut outer = RECT {
            left: 0,
            top: 0,
            right: client_width,
            bottom: client_height,
        };
        if unsafe { AdjustWindowRectExForDpi(&mut outer, style, 1, ex_style, dpi) } == 0 {
            return Err(format!("计算黄历 {scale_percent}% 自检窗口尺寸失败"));
        }
        if unsafe {
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                outer.right - outer.left,
                outer.bottom - outer.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        } == 0
        {
            return Err(format!("调整黄历 {scale_percent}% 自检窗口失败"));
        }
        apply_fonts(hwnd);
        layout_controls(hwnd);
        let actual_scale = native::client_scale(hwnd, BASE);
        if actual_scale + 0.005 < previous_effective_scale
            || actual_scale > scale_percent as f32 / 100. + 0.01
        {
            return Err(format!(
                "黄历 {scale_percent}% 自检的有效缩放比例异常：{actual_scale:.3}"
            ));
        }
        previous_effective_scale = actual_scale;
        let mut client: RECT = unsafe { zeroed() };
        if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
            return Err("读取黄历自检窗口客户区失败".into());
        }
        let (width, height) = (client.right - client.left, client.bottom - client.top);
        let mut rects = Vec::with_capacity(ids::ALL.len());
        for control_id in ids::ALL {
            let child = unsafe { GetDlgItem(hwnd, id(control_id)) };
            if child == 0 {
                return Err(format!("黄历 {scale_percent}% 自检缺少控件 {control_id}"));
            }
            let mut rect: RECT = unsafe { zeroed() };
            if unsafe { GetWindowRect(child, &mut rect) } == 0 {
                return Err(format!("读取黄历控件 {control_id} 几何信息失败"));
            }
            let mut points = [
                POINT {
                    x: rect.left,
                    y: rect.top,
                },
                POINT {
                    x: rect.right,
                    y: rect.bottom,
                },
            ];
            unsafe { MapWindowPoints(0, hwnd, points.as_mut_ptr(), 2) };
            rect = RECT {
                left: points[0].x,
                top: points[0].y,
                right: points[1].x,
                bottom: points[1].y,
            };
            if rect.left < 0
                || rect.top < 0
                || rect.right > width
                || rect.bottom > height
                || rect.right <= rect.left
                || rect.bottom <= rect.top
            {
                return Err(format!(
                    "黄历 {scale_percent}% 控件 {control_id} 超出窗口客户区"
                ));
            }
            rects.push((control_id, rect));
        }
        for (index, (first_id, first)) in rects.iter().enumerate() {
            for (second_id, second) in rects.iter().skip(index + 1) {
                let overlap_width = first.right.min(second.right) - first.left.max(second.left);
                let overlap_height = first.bottom.min(second.bottom) - first.top.max(second.top);
                if overlap_width > 1 && overlap_height > 1 {
                    return Err(format!(
                        "黄历 {scale_percent}% 控件 {first_id} 与 {second_id} 重叠 {overlap_width}x{overlap_height}"
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn self_check() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let fixed_today = Date::new(2026, 2, 17).unwrap();
    TEST_TODAY.with(|slot| slot.set(Some(fixed_today)));
    let result = (|| {
        let hwnd = create_window(for_self_check(), false)?;
        let check = (|| {
            for control_id in ids::ALL {
                if unsafe { GetDlgItem(hwnd, id(control_id)) } == 0 {
                    return Err(format!("黄历隐藏窗口缺少控件 {control_id}"));
                }
            }
            if !control_text(unsafe { GetDlgItem(hwnd, id(ids::ID_GREGORIAN)) })
                .contains("2026-02-17")
                || !control_text(unsafe { GetDlgItem(hwnd, id(ids::ID_LUNAR)) })
                    .contains("正月初一")
            {
                return Err("黄历春节公农历标题渲染失败".into());
            }
            let details = control_text(unsafe { GetDlgItem(hwnd, id(ids::ID_DETAILS)) });
            if !details.contains("宜（原始顺序）：") || !details.contains("方位：") {
                return Err("黄历宜忌与方位内容未写入可滚动原生编辑框".into());
            }
            check_hidden_layout(hwnd)
        })();
        unsafe { DestroyWindow(hwnd) };
        drop_state();
        check
    })();
    TEST_TODAY.with(|slot| slot.set(None));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_control_ids_are_unique() {
        let mut ids = ids::ALL.to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ids::ALL.len());
    }

    #[test]
    fn date_instances_have_independent_stable_profile_directories() {
        let root = Path::new(r"C:\almanac-profile");
        let default = instance_data_directory(root, None);
        let date_a = instance_data_directory(root, Some("2026-02-17"));
        let date_b = instance_data_directory(root, Some("2026-02-18"));
        assert_eq!(default, root);
        assert_ne!(date_a, default);
        assert_ne!(date_a, date_b);
        assert_eq!(date_a, instance_data_directory(root, Some("2026-02-17")));
        assert!(date_a.ends_with(Path::new("DateInstances/2026-02-17")));

        let malformed = instance_data_directory(root, Some("../../other-profile"));
        assert!(malformed.starts_with(root.join("DateInstances")));
        assert_eq!(
            malformed,
            instance_data_directory(root, Some("../../other-profile"))
        );
        assert_ne!(
            malformed,
            instance_data_directory(root, Some("../../different-profile"))
        );
    }

    #[test]
    fn lock_only_layout_change_does_not_rescale_or_clamp_outside_window() {
        let old = Prefs {
            locked: false,
            ..Prefs::default()
        };
        let next = Prefs {
            locked: true,
            ..old
        };
        let partly_outside_work_area = (-48, 12);
        assert!(!layout_requires_rescale(old, next));
        assert!(!should_persist_move(
            next.locked,
            Some(partly_outside_work_area),
            Some(partly_outside_work_area)
        ));
        assert_eq!(partly_outside_work_area, (-48, 12));
    }

    #[test]
    fn only_unlocked_completed_drag_with_changed_origin_is_persisted() {
        assert!(should_persist_move(false, Some((20, 30)), Some((21, 30))));
        assert!(!should_persist_move(true, Some((20, 30)), Some((21, 30))));
        assert!(!should_persist_move(false, None, Some((21, 30))));
        assert!(!should_persist_move(false, Some((20, 30)), Some((20, 30))));
    }

    #[test]
    fn explicit_enter_targets_only_date_editor_and_submit_button() {
        assert!(is_explicit_return_target(id(ids::ID_DATE_EDIT)));
        assert!(is_explicit_return_target(id(ids::ID_SHOW_DATE)));
        assert!(!is_explicit_return_target(id(ids::ID_DETAILS)));
        assert!(!is_explicit_return_target(id(ids::ID_DETAILS_PROMPT)));
        assert!(!is_explicit_return_target(0));
    }

    #[test]
    fn native_tab_navigation_moves_through_enabled_controls_both_ways() {
        let hwnd = create_window(for_self_check(), false).unwrap();
        let tab_ids = [
            ids::ID_DATE_EDIT,
            ids::ID_SHOW_DATE,
            ids::ID_PREVIOUS,
            ids::ID_TODAY,
            ids::ID_NEXT,
            ids::ID_DETAILS,
        ];
        let controls: Vec<_> = tab_ids
            .iter()
            .map(|&control_id| unsafe { GetDlgItem(hwnd, id(control_id)) })
            .collect();
        assert!(controls.iter().all(|&control| control != 0));

        for pair in controls.windows(2) {
            assert!(
                navigate_tab(hwnd, pair[0], false),
                "Tab should move from control {}",
                unsafe { GetDlgCtrlID(pair[0]) }
            );
            assert_eq!(unsafe { GetFocus() }, pair[1]);
        }
        for pair in controls.windows(2).rev() {
            assert!(
                navigate_tab(hwnd, pair[1], true),
                "Shift+Tab should move from control {}",
                unsafe { GetDlgCtrlID(pair[1]) }
            );
            assert_eq!(unsafe { GetFocus() }, pair[0]);
        }
        unsafe { DestroyWindow(hwnd) };
        drop_state();
    }

    #[test]
    fn public_self_check_exercises_real_hidden_controls() {
        crate::self_check().unwrap();
    }
}

#[cfg(test)]
#[test]
fn d08_production_constructor_consumes_common_style_identity() {
    let _registered = g2_test_thread::prepare_registered().unwrap();
    let dir = std::env::temp_dir().join(format!(
        "d08-Almanac-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let identity = harbor_widget_style::runtime::Identity::new(
        &dir,
        harbor_widget_style::Kind::Almanac,
        "primary",
    )
    .unwrap();
    let mut widget = for_self_check();
    widget.style_identity = Some(identity.clone());
    let hwnd = create_window(widget, false).unwrap();
    let result = harbor_widget_style::native::runtime::verify_consumer(hwnd);
    unsafe {
        DestroyWindow(hwnd);
    }
    drop_state();
    result.unwrap();
    assert!(harbor_widget_style::native::runtime::monitor(hwnd).is_err());
    let mut widget = for_self_check();
    widget.style_identity = Some(identity.clone());
    let second = create_window(widget, false).unwrap();
    let restored = harbor_widget_style::native::runtime::monitor(second).unwrap();
    assert_eq!((restored.applied.theme, restored.applied.locked), (2, true));
    unsafe {
        SendMessageW(second, WM_CLOSE, 0, 0);
    }
    drop_state();
    assert!(!harbor_widget_style::runtime::should_restore(&identity).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}
