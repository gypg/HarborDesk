//! Standalone native Win32 month view and profile-local single-instance shell.
#[path = "paint.rs"]
mod paint;

#[cfg(test)]
use crate::task_link::TaskLinkError;
use crate::{
    control_ids as ids,
    settings::{Restored, SettingsStore},
    state::{CalendarAction, CalendarState},
    task_link::{DayCounts, TaskLink, TaskLinkView, VISIBLE_DAY_COUNT},
    Date,
};
use harbor_widget_layout::{
    native::{self, ControlFonts, FontRole},
    Kind, Prefs, Store,
};
use std::{
    cell::{Cell, RefCell},
    mem::zeroed,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::GetLocalTime,
        SystemServices::{SS_CENTER, SS_CENTERIMAGE, SS_LEFT, SS_NOPREFIX},
    },
    UI::{
        HiDpi::{
            GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{
            EnableWindow, GetKeyState, SetFocus, VK_A, VK_CONTROL, VK_DOWN, VK_HOME, VK_LEFT,
            VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_UP,
        },
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.Calendar.v1";
const TITLE: &str = "HarborDesk · 日历";
const TIMER_ID: usize = 1;
const REFRESH_MS: u32 = 1_000;
const BASE: [i32; 2] = [560, 512];
const HEADER_Y: i32 = 12;
const HEADER_H: i32 = 32;
const DOW_Y: i32 = 56;
const GRID_Y: i32 = 84;
const CELL_W: i32 = 72;
const CELL_H: i32 = 48;
const COL_STEP: i32 = 76;
const ROW_STEP: i32 = 52;
const STATUS_Y: i32 = 402;
const STATUS_H: i32 = 38;
const HINT_Y: i32 = 480;
const HINT_H: i32 = 20;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

fn id(value: u32) -> i32 {
    value as i32
}

struct Widget {
    state: CalendarState,
    settings: Option<SettingsStore>,
    layout: Option<Store>,
    prefs: Prefs,
    position: Option<(i32, i32)>,
    notice: String,
    task_link: Option<TaskLink>,
    task_view: TaskLinkView,
    fonts: Option<ControlFonts>,
    font_scale: Option<f32>,
    post_quit: bool,
}

impl Widget {
    fn open() -> Result<Self, String> {
        let today = local_today()?;
        let (settings, restored, mut notice) = match SettingsStore::open_default() {
            Ok((settings, restored)) => (Some(settings), restored, String::new()),
            Err(error) => (None, None, format!("日历设置只读：{error}")),
        };
        let layout = match Store::open(Kind::Calendar) {
            Ok(layout) => Some(layout),
            Err(error) => {
                append_notice(&mut notice, format!("组件锁定/缩放只读：{error}"));
                None
            }
        };
        let prefs = layout
            .as_ref()
            .map(|store| store.prefs().clone())
            .unwrap_or_default();
        let selected = restored.map_or(today, |saved| saved.selected);
        let position = restored.and_then(|saved| saved.position);
        let state = CalendarState::new(today, selected)?;
        let (task_link, task_view) = match TaskLink::open_default() {
            Ok(mut task_link) => {
                let view = task_link.refresh(&state.grid());
                (Some(task_link), view)
            }
            Err(error) => (None, TaskLinkView::unavailable(error)),
        };
        Ok(Self {
            state,
            settings,
            layout,
            prefs,
            position,
            notice,
            task_link,
            task_view,
            fonts: None,
            font_scale: None,
            post_quit: true,
        })
    }

    fn for_self_check(today: Date, selected: Date) -> Result<Self, String> {
        let state = CalendarState::new(today, selected)?;
        let task_view = empty_task_view(&state.grid());
        Ok(Self {
            state,
            settings: None,
            layout: None,
            prefs: Prefs::default(),
            position: None,
            notice: String::new(),
            task_link: None,
            task_view,
            fonts: None,
            font_scale: None,
            post_quit: false,
        })
    }

    fn save_user_change(&mut self) {
        let Some(store) = &mut self.settings else {
            return;
        };
        let saved = Restored {
            selected: self.state.selected(),
            position: self.position,
        };
        if let Err(error) = store.save_if_changed(saved) {
            self.notice = format!("日历设置只读：{error}");
            self.settings = None;
        }
    }

    fn save_position(&mut self, position: (i32, i32)) {
        if self.position == Some(position) {
            return;
        }
        self.position = Some(position);
        self.save_user_change();
    }

    fn save_layout(&mut self, next: Prefs) -> Result<(), String> {
        let Some(store) = &mut self.layout else {
            return Err("组件布局设置为只读".into());
        };
        match store.save(next.clone()) {
            Ok(()) => {
                self.prefs = next;
                Ok(())
            }
            Err(error) => {
                self.layout = None;
                self.notice = format!("组件锁定/缩放只读：{error}");
                Err(error)
            }
        }
    }
}

fn append_notice(target: &mut String, text: String) {
    if !target.is_empty() {
        target.push_str(" · ");
    }
    target.push_str(&text);
}

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static TEST_TODAY: Cell<Option<Date>> = const { Cell::new(None) };
    static TEST_OPEN_REQUEST: Cell<Option<Date>> = const { Cell::new(None) };
    static TEST_ALMANAC_REQUEST: Cell<Option<Date>> = const { Cell::new(None) };
    static TEST_RECURRING_REQUEST: Cell<Option<Date>> = const { Cell::new(None) };
}

fn empty_task_view(visible_days: &[Option<Date>; VISIBLE_DAY_COUNT]) -> TaskLinkView {
    TaskLinkView {
        days: Some(std::array::from_fn(|index| DayCounts {
            date: visible_days[index],
            pending: 0,
            completed: 0,
        })),
        stale: false,
        error: None,
    }
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WIDGET.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn local_today() -> Result<Date, String> {
    if let Some(fixed) = TEST_TODAY.with(Cell::get) {
        return Ok(fixed);
    }
    let mut local: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut local) };
    Date::new(local.wYear.into(), local.wMonth as u8, local.wDay as u8)
        .ok_or_else(|| "系统本地日期超出日历支持范围".into())
}

fn date_id(index: usize) -> i32 {
    id(ids::DAY_FIRST + index as u32)
}

fn create_control(
    parent: HWND,
    class_name: &str,
    caption: &str,
    control_id: u32,
    style: u32,
) -> Result<HWND, String> {
    let class_name = wide(class_name);
    let caption = wide(caption);
    let control = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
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
            "创建日历控件 {control_id:#x} 失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(control)
    }
}

fn add_button(parent: HWND, caption: &str, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "BUTTON",
        caption,
        control_id,
        (BS_PUSHBUTTON | BS_NOTIFY) as u32 | WS_TABSTOP,
    )
}

fn add_static(parent: HWND, caption: &str, control_id: u32) -> Result<HWND, String> {
    create_control(parent, "STATIC", caption, control_id, SS_LEFT | SS_NOPREFIX)
}

fn add_centered_static(parent: HWND, caption: &str, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "STATIC",
        caption,
        control_id,
        SS_CENTER | SS_CENTERIMAGE | SS_NOPREFIX,
    )
}

fn rebuild_fonts(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    let previous_scale = with_widget(|widget| widget.font_scale).flatten();
    if previous_scale.is_some_and(|previous| (previous - scale).abs() < f32::EPSILON) {
        return;
    }

    let next = ControlFonts::new(scale);
    for control_id in [
        ids::PREVIOUS_MONTH,
        ids::NEXT_MONTH,
        ids::TODAY,
        ids::DAY_TODOS,
        ids::ALMANAC,
        ids::RECURRING,
        ids::STATUS,
    ] {
        next.apply(unsafe { GetDlgItem(hwnd, id(control_id)) }, FontRole::Body);
    }
    next.apply(
        unsafe { GetDlgItem(hwnd, id(ids::MONTH_TITLE)) },
        FontRole::Heading,
    );
    next.apply(
        unsafe { GetDlgItem(hwnd, id(ids::KEY_HINT)) },
        FontRole::Caption,
    );
    for index in 0..7 {
        next.apply(
            unsafe { GetDlgItem(hwnd, id(ids::WEEKDAY_FIRST + index)) },
            FontRole::Caption,
        );
    }
    for index in 0..ids::DAY_COUNT {
        next.apply(unsafe { GetDlgItem(hwnd, date_id(index)) }, FontRole::Day);
    }

    let previous = with_widget(|widget| {
        widget.font_scale = Some(scale);
        widget.fonts.replace(next)
    })
    .flatten();
    drop(previous);
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let previous = add_button(hwnd, "上月", ids::PREVIOUS_MONTH)?;
    let heading = add_centered_static(hwnd, "", ids::MONTH_TITLE)?;
    let next = add_button(hwnd, "下月", ids::NEXT_MONTH)?;
    let today = add_button(hwnd, "今天", ids::TODAY)?;
    let day_todos = create_control(
        hwnd,
        "BUTTON",
        "当日待办",
        ids::DAY_TODOS,
        (BS_DEFPUSHBUTTON | BS_NOTIFY) as u32 | WS_TABSTOP,
    )?;
    let almanac = add_button(hwnd, "当日黄历", ids::ALMANAC)?;
    let recurring = add_button(hwnd, "当日重复待办", ids::RECURRING)?;
    let mut controls = vec![
        previous, heading, next, today, day_todos, almanac, recurring,
    ];
    for (index, weekday) in ["一", "二", "三", "四", "五", "六", "日"]
        .into_iter()
        .enumerate()
    {
        controls.push(add_centered_static(
            hwnd,
            weekday,
            ids::WEEKDAY_FIRST + index as u32,
        )?);
    }
    for index in 0..ids::DAY_COUNT {
        controls.push(create_control(
            hwnd,
            "BUTTON",
            "",
            ids::DAY_FIRST + index as u32,
            (BS_OWNERDRAW | BS_NOTIFY) as u32 | WS_TABSTOP,
        )?);
    }
    controls.push(add_static(hwnd, "", ids::STATUS)?);
    controls.push(add_static(
        hwnd,
        "Tab 到日期格；←/→ 按天，↑/↓ 按周，PgUp/PgDn 按月，Home 回今天。",
        ids::KEY_HINT,
    )?);
    drop(controls);
    rebuild_fonts(hwnd);
    update_controls(hwnd);
    Ok(())
}

fn set_caption(hwnd: HWND, control_id: u32, value: &str) {
    let caption = wide(value);
    unsafe {
        SetWindowTextW(GetDlgItem(hwnd, id(control_id)), caption.as_ptr());
    }
}

fn task_status(state: &CalendarState, task_view: TaskLinkView, notice: &str) -> String {
    let selected = state.selected();
    let (selected_line, today_line) = state
        .status()
        .split_once("；本地今天：")
        .map(|(selected, today)| (selected.to_owned(), today.to_owned()))
        .unwrap_or_else(|| {
            (
                format!("已选日期：{}", crate::state::format_date(selected)),
                format!("{}。", crate::state::format_date(state.today())),
            )
        });
    let mut status = selected_line;
    if let Some(counts) = task_view.counts_for(selected) {
        status.push_str(&format!(
            "；此日待办 {} 项；已完成 {} 项",
            counts.pending, counts.completed
        ));
    }
    status.push_str("。\r\n本地今天：");
    status.push_str(&today_line);
    if let Some(error) = task_view.error_message() {
        status.push_str("  ·  ");
        status.push_str(&error);
    }
    if !notice.is_empty() {
        status.push_str("  ·  ");
        status.push_str(notice);
    }
    status
}

fn update_controls(hwnd: HWND) {
    let Some((state, task_view, notice)) = with_widget(|widget| {
        (
            widget.state.clone(),
            widget.task_view,
            widget.notice.clone(),
        )
    }) else {
        return;
    };
    let selected = state.selected();
    set_caption(
        hwnd,
        ids::MONTH_TITLE,
        &format!("{}年{}月", selected.year, selected.month),
    );
    let status = task_status(&state, task_view, &notice);
    set_caption(hwnd, ids::STATUS, &status);
    for (index, cell) in state.grid().into_iter().enumerate() {
        let control = unsafe { GetDlgItem(hwnd, date_id(index)) };
        if control == 0 {
            continue;
        }
        let mut style = unsafe { GetWindowLongW(control, GWL_STYLE) as u32 };
        match cell {
            Some(date) => {
                unsafe { EnableWindow(control, 1) };
                let marker = if date == selected {
                    "，已选"
                } else if date == state.today() {
                    "，今天"
                } else {
                    ""
                };
                let counts = task_view.counts_for(date);
                let task_name = counts
                    .map(|counts| {
                        format!(
                            "；此日待办 {} 项；已完成 {} 项",
                            counts.pending, counts.completed
                        )
                    })
                    .unwrap_or_default();
                let caption = format!(
                    "{}年{}月{}日，星期{}{}{}",
                    date.year,
                    date.month,
                    date.day,
                    ["一", "二", "三", "四", "五", "六", "日"][usize::from(date.weekday_mon0())],
                    marker,
                    task_name
                );
                set_control_text(control, &caption);
                if date == selected {
                    style |= WS_TABSTOP;
                } else {
                    style &= !WS_TABSTOP;
                }
            }
            None => {
                unsafe { EnableWindow(control, 0) };
                set_control_text(control, "");
                style &= !WS_TABSTOP;
            }
        }
        unsafe {
            SetWindowLongW(control, GWL_STYLE, style as i32);
        }
    }
    let (prefs, writable) =
        with_widget(|widget| (widget.prefs.clone(), widget.layout.is_some())).unwrap_or_default();
    native::sync_menu(hwnd, prefs, writable);
}

fn set_control_text(control: HWND, value: &str) {
    let value = wide(value);
    unsafe { SetWindowTextW(control, value.as_ptr()) };
}

fn logical_position(index: usize) -> (i32, i32) {
    let row = index as i32 / 7;
    let column = index as i32 % 7;
    (16 + column * COL_STEP, GRID_Y + row * ROW_STEP)
}

fn place(hwnd: HWND, control_id: u32, x: i32, y: i32, width: i32, height: i32, scale: f32) {
    let control = unsafe { GetDlgItem(hwnd, id(control_id)) };
    if control == 0 {
        return;
    }
    unsafe {
        SetWindowPos(
            control,
            0,
            px(x, scale),
            px(y, scale),
            px(width, scale).max(1),
            px(height, scale).max(1),
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn layout_controls(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    place(hwnd, ids::PREVIOUS_MONTH, 16, HEADER_Y, 64, HEADER_H, scale);
    place(hwnd, ids::MONTH_TITLE, 88, HEADER_Y, 172, HEADER_H, scale);
    place(hwnd, ids::NEXT_MONTH, 268, HEADER_Y, 64, HEADER_H, scale);
    place(hwnd, ids::TODAY, 340, HEADER_Y, 72, HEADER_H, scale);
    place(hwnd, ids::DAY_TODOS, 420, HEADER_Y, 124, HEADER_H, scale);
    place(hwnd, ids::ALMANAC, 420, 444, 124, 28, scale);
    place(hwnd, ids::RECURRING, 220, 444, 184, 28, scale);
    for column in 0..7 {
        place(
            hwnd,
            ids::WEEKDAY_FIRST + column as u32,
            16 + column as i32 * COL_STEP,
            DOW_Y,
            CELL_W,
            22,
            scale,
        );
    }
    for index in 0..ids::DAY_COUNT {
        let (x, y) = logical_position(index);
        place(
            hwnd,
            ids::DAY_FIRST + index as u32,
            x,
            y,
            CELL_W,
            CELL_H,
            scale,
        );
    }
    place(hwnd, ids::STATUS, 16, STATUS_Y, 528, STATUS_H, scale);
    place(hwnd, ids::KEY_HINT, 16, HINT_Y, 396, HINT_H, scale);
}

fn selected_control(hwnd: HWND) -> HWND {
    let selected = with_widget(|widget| widget.state.selected());
    let Some(selected) = selected else { return 0 };
    let grid = selected.grid();
    grid.iter()
        .position(|date| *date == Some(selected))
        .map(|index| unsafe { GetDlgItem(hwnd, date_id(index)) })
        .unwrap_or(0)
}

fn focus_selected(hwnd: HWND) {
    let control = selected_control(hwnd);
    if control != 0 {
        unsafe { SetFocus(control) };
    }
}

fn origin(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        None
    } else {
        Some((rect.left, rect.top))
    }
}

fn persist_position(hwnd: HWND) {
    if unsafe { IsIconic(hwnd) } != 0 {
        return;
    }
    if let Some(position) = origin(hwnd) {
        with_widget(|widget| widget.save_position(position));
        update_controls(hwnd);
    }
}

fn rescale_for_user_choice(hwnd: HWND, prefs: Prefs, dpi: u32) -> Result<(), String> {
    let current = origin(hwnd).ok_or_else(|| "读取组件位置失败".to_owned())?;
    let saved_anchor = with_widget(|widget| widget.position).flatten();
    let anchor = if let Some(anchor) = saved_anchor {
        anchor
    } else {
        let area = native::work_area(Some(current))?;
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 };
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
        let default_rect = native::placement(BASE, prefs, dpi, style, ex_style, area, None, 20)?;
        (default_rect.left, default_rect.top)
    };
    native::rescale(hwnd, BASE, prefs, Some(anchor), dpi)
}

fn apply_action(hwnd: HWND, action: CalendarAction) {
    let changed = with_widget(|widget| widget.state.apply(action)).unwrap_or(false);
    if changed {
        refresh_task_view();
        if let Some(position) = origin(hwnd) {
            with_widget(|widget| {
                widget.position = Some(position);
                widget.save_user_change();
            });
        } else {
            with_widget(|widget| widget.save_user_change());
        }
        update_controls(hwnd);
        focus_selected(hwnd);
    } else {
        update_controls(hwnd);
    }
}

fn select_grid_cell(hwnd: HWND, index: usize) {
    if index >= ids::DAY_COUNT {
        return;
    }
    let changed = with_widget(|widget| {
        let cell = widget.state.grid()[index];
        cell.is_some_and(|date| widget.state.select(date))
    })
    .unwrap_or(false);
    if changed {
        refresh_task_view();
        if let Some(position) = origin(hwnd) {
            with_widget(|widget| {
                widget.position = Some(position);
                widget.save_user_change();
            });
        } else {
            with_widget(|widget| widget.save_user_change());
        }
        update_controls(hwnd);
        focus_selected(hwnd);
    }
}

fn refresh_task_view() -> bool {
    with_widget(|widget| {
        let visible_days = widget.state.grid();
        if !widget.post_quit {
            let next = empty_task_view(&visible_days);
            let changed = next != widget.task_view;
            widget.task_view = next;
            return changed;
        }
        if widget.task_link.is_none() {
            match TaskLink::open_default() {
                Ok(mut task_link) => {
                    widget.task_view = task_link.refresh(&visible_days);
                    widget.task_link = Some(task_link);
                    return true;
                }
                Err(error) => {
                    let next = TaskLinkView::unavailable(error);
                    let changed = widget.task_view != next;
                    widget.task_view = next;
                    return changed;
                }
            }
        }

        let next = widget
            .task_link
            .as_mut()
            .expect("task link was initialized above")
            .refresh(&visible_days);
        if next == widget.task_view {
            false
        } else {
            widget.task_view = next;
            true
        }
    })
    .unwrap_or(false)
}

fn invalidate_day_grid(hwnd: HWND) {
    for index in 0..ids::DAY_COUNT {
        let control = unsafe { GetDlgItem(hwnd, date_id(index)) };
        if control != 0 {
            unsafe { InvalidateRect(control, null(), 1) };
        }
    }
}

fn open_selected_day(hwnd: HWND) {
    let selected = with_widget(|widget| widget.state.selected());
    let Some(selected) = selected else { return };
    if TEST_TODAY.with(Cell::get).is_some() {
        TEST_OPEN_REQUEST.with(|request| request.set(Some(selected)));
        return;
    }
    if let Err(error) = crate::task_link::open_day(selected) {
        with_widget(|widget| widget.notice = format!("打开当日待办失败：{error}"));
        update_controls(hwnd);
    }
}

fn open_selected_almanac(hwnd: HWND) {
    let selected = with_widget(|widget| widget.state.selected());
    let Some(selected) = selected else { return };
    if TEST_TODAY.with(Cell::get).is_some() {
        TEST_ALMANAC_REQUEST.with(|request| request.set(Some(selected)));
        return;
    }
    if let Err(error) = crate::almanac_link::open_day(selected) {
        with_widget(|widget| widget.notice = format!("打开当日黄历失败：{error}"));
        update_controls(hwnd);
    }
}

fn open_selected_recurring_day(hwnd: HWND) {
    let selected = with_widget(|widget| widget.state.selected());
    let Some(selected) = selected else { return };
    if TEST_TODAY.with(Cell::get).is_some() {
        TEST_RECURRING_REQUEST.with(|request| request.set(Some(selected)));
        return;
    }
    if let Err(error) = crate::task_link::open_recurring_day(selected) {
        with_widget(|widget| widget.notice = format!("打开当日重复待办失败：{error}"));
        update_controls(hwnd);
    }
}

fn is_day_todos_command(control_id: u32, notification: u32) -> bool {
    control_id == ids::DAY_TODOS && notification == 0
}

fn is_almanac_command(control_id: u32, notification: u32) -> bool {
    control_id == ids::ALMANAC && notification == 0
}

fn is_recurring_command(control_id: u32, notification: u32) -> bool {
    control_id == ids::RECURRING && notification == 0
}

fn message_targets_calendar(hwnd: HWND, target: HWND) -> bool {
    target == hwnd || (target != 0 && unsafe { IsChild(hwnd, target) } != 0)
}

unsafe fn locked_move_if_enabled(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if !with_widget(|widget| widget.prefs.locked).unwrap_or(false) {
        return None;
    }
    unsafe { native::locked_move(hwnd, message, wparam, lparam) }
}

fn action_for_key(key: WPARAM) -> Option<CalendarAction> {
    match key as u16 {
        VK_LEFT => Some(CalendarAction::PreviousDay),
        VK_RIGHT => Some(CalendarAction::NextDay),
        VK_UP => Some(CalendarAction::PreviousWeek),
        VK_DOWN => Some(CalendarAction::NextWeek),
        VK_PRIOR => Some(CalendarAction::PreviousMonth),
        VK_NEXT => Some(CalendarAction::NextMonth),
        VK_HOME => Some(CalendarAction::Today),
        _ => None,
    }
}

fn action_for_message(hwnd: HWND, target: HWND, key: WPARAM) -> Option<CalendarAction> {
    message_targets_calendar(hwnd, target)
        .then(|| action_for_key(key))
        .flatten()
}

fn day_todos_key(target: HWND, day_todos: HWND, key: WPARAM) -> bool {
    target == day_todos && matches!(key as u16, VK_RETURN | VK_SPACE)
}

fn handle_day_todos_key(hwnd: HWND, target: HWND, key: WPARAM) -> bool {
    let button = unsafe { GetDlgItem(hwnd, id(ids::DAY_TODOS)) };
    if !day_todos_key(target, button, key) {
        return false;
    }
    open_selected_day(hwnd);
    true
}

fn almanac_key(target: HWND, almanac: HWND, key: WPARAM) -> bool {
    target == almanac && matches!(key as u16, VK_RETURN | VK_SPACE)
}

fn handle_almanac_key(hwnd: HWND, target: HWND, key: WPARAM) -> bool {
    let button = unsafe { GetDlgItem(hwnd, id(ids::ALMANAC)) };
    if !almanac_key(target, button, key) {
        return false;
    }
    open_selected_almanac(hwnd);
    true
}

fn recurring_key(target: HWND, recurring: HWND, key: WPARAM) -> bool {
    target == recurring && matches!(key as u16, VK_RETURN | VK_SPACE)
}

fn handle_recurring_key(hwnd: HWND, target: HWND, key: WPARAM) -> bool {
    let button = unsafe { GetDlgItem(hwnd, id(ids::RECURRING)) };
    if !recurring_key(target, button, key) {
        return false;
    }
    open_selected_recurring_day(hwnd);
    true
}

fn is_almanac_shortcut(key: WPARAM, control: bool, shift: bool) -> bool {
    key as u16 == VK_A && control && shift
}

fn handle_almanac_shortcut(hwnd: HWND, target: HWND, key: WPARAM) -> bool {
    if !message_targets_calendar(hwnd, target)
        || !is_almanac_shortcut(key, unsafe { GetKeyState(VK_CONTROL.into()) < 0 }, unsafe {
            GetKeyState(VK_SHIFT.into()) < 0
        })
    {
        return false;
    }
    open_selected_almanac(hwnd);
    true
}

#[cfg(test)]
mod native_tests {
    use super::*;

    #[test]
    fn keyboard_navigation_uses_standard_virtual_key_codes() {
        assert_eq!(
            action_for_key(VK_LEFT.into()),
            Some(CalendarAction::PreviousDay)
        );
        assert_eq!(
            action_for_key(VK_RIGHT.into()),
            Some(CalendarAction::NextDay)
        );
        assert_eq!(
            action_for_key(VK_UP.into()),
            Some(CalendarAction::PreviousWeek)
        );
        assert_eq!(
            action_for_key(VK_DOWN.into()),
            Some(CalendarAction::NextWeek)
        );
        assert_eq!(
            action_for_key(VK_PRIOR.into()),
            Some(CalendarAction::PreviousMonth)
        );
        assert_eq!(
            action_for_key(VK_NEXT.into()),
            Some(CalendarAction::NextMonth)
        );
        assert_eq!(action_for_key(VK_HOME.into()), Some(CalendarAction::Today));
        assert_eq!(action_for_key(0), None);
    }

    #[test]
    fn queued_keyboard_messages_targeting_the_parent_are_navigated() {
        assert_eq!(
            action_for_message(1, 1, VK_RIGHT.into()),
            Some(CalendarAction::NextDay)
        );
        assert_eq!(action_for_message(1, 0, VK_RIGHT.into()), None);
        assert_eq!(action_for_message(1, 2, VK_RIGHT.into()), None);
    }

    #[test]
    fn day_todos_uses_the_stable_button_command_id() {
        assert_eq!(ids::DAY_TODOS, 0x1107);
        assert!(is_day_todos_command(ids::DAY_TODOS, 0));
        assert!(!is_day_todos_command(ids::DAY_TODOS, 1));
        assert!(!is_day_todos_command(ids::TODAY, 0));
        assert!(day_todos_key(2, 2, VK_RETURN.into()));
        assert!(day_todos_key(2, 2, VK_SPACE.into()));
        assert!(!day_todos_key(2, 3, VK_RETURN.into()));
    }

    #[test]
    fn almanac_uses_the_stable_button_command_id_and_keyboard_activation() {
        assert_eq!(ids::ALMANAC, 0x1108);
        assert!(is_almanac_command(ids::ALMANAC, 0));
        assert!(!is_almanac_command(ids::ALMANAC, 1));
        assert!(!is_almanac_command(ids::DAY_TODOS, 0));
        assert!(almanac_key(2, 2, VK_RETURN.into()));
        assert!(almanac_key(2, 2, VK_SPACE.into()));
        assert!(!almanac_key(2, 3, VK_RETURN.into()));
        assert!(is_almanac_shortcut(VK_A.into(), true, true));
        assert!(!is_almanac_shortcut(VK_A.into(), true, false));
        assert!(!is_almanac_shortcut(VK_A.into(), false, true));
    }

    #[test]
    fn recurring_button_uses_the_stable_command_id_and_keyboard_activation() {
        assert_eq!(ids::RECURRING, 0x1109);
        assert!(is_recurring_command(ids::RECURRING, 0));
        assert!(!is_recurring_command(ids::RECURRING, 1));
        assert!(!is_recurring_command(ids::ALMANAC, 0));
        assert!(recurring_key(2, 2, VK_RETURN.into()));
        assert!(recurring_key(2, 2, VK_SPACE.into()));
        assert!(!recurring_key(2, 3, VK_RETURN.into()));
    }

    #[test]
    fn selected_task_status_reports_counts_and_stale_errors_without_faking_zero() {
        let date = Date::new(2024, 2, 28).unwrap();
        let state = CalendarState::new(date, date).unwrap();
        let mut days = empty_task_view(&state.grid()).days.unwrap();
        let index = days
            .iter()
            .position(|counts| counts.date == Some(date))
            .unwrap();
        days[index].pending = 4;
        let view = TaskLinkView {
            days: Some(days),
            stale: false,
            error: None,
        };
        let status = task_status(&state, view, "");
        let mut lines = status.split("\r\n");
        let selected_line = lines.next().unwrap();
        let today_line = lines.next().unwrap();
        assert!(selected_line.starts_with("已选日期：2024年2月28日，星期三"));
        assert!(selected_line.contains("此日待办 4 项"));
        assert!(today_line.starts_with("本地今天：2024年2月28日，星期三"));

        let corrupt =
            TaskLinkView::unavailable(TaskLinkError::Store(harbor_todo_core::Error::CorruptStore));
        let status = task_status(&state, corrupt, "");
        assert!(status.contains("共享待办数据损坏或格式无效"));
        assert!(status.contains("当前没有可用的待办计数"));
        assert!(!status.contains("此日待办 0 项"));
    }

    #[test]
    fn anchor_done_bucket_is_visible_in_native_selected_date_status() {
        let date = Date::new(2024, 2, 29).unwrap();
        let state = CalendarState::new(date, date).unwrap();
        let mut days = empty_task_view(&state.grid()).days.unwrap();
        let index = days
            .iter()
            .position(|counts| counts.date == Some(date))
            .unwrap();
        days[index].pending = 1;
        days[index].completed = 1;
        let view = TaskLinkView {
            days: Some(days),
            stale: false,
            error: None,
        };

        let status = task_status(&state, view, "");
        let selected = status.split("\r\n").next().unwrap();
        assert!(selected.starts_with("已选日期：2024年2月29日，星期四"));
        assert!(selected.contains("此日待办 1 项"));
        assert!(selected.contains("已完成 1 项"));

        days[index].pending = 0;
        let done_view = TaskLinkView {
            days: Some(days),
            stale: false,
            error: None,
        };
        let done_status = task_status(&state, done_view, "");
        let done_selected = done_status.split("\r\n").next().unwrap();
        assert!(done_selected.contains("此日待办 0 项"));
        assert!(done_selected.contains("已完成 1 项"));
    }

    #[test]
    fn locked_move_filter_follows_the_saved_preference() {
        let today = Date::new(2024, 2, 29).unwrap();
        let widget = Widget::for_self_check(today, today).unwrap();
        WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
        assert_eq!(
            unsafe { locked_move_if_enabled(0, WM_SYSCOMMAND, SC_MOVE as usize, 0) },
            None,
            "an unlocked calendar leaves the system move command enabled"
        );
        with_widget(|widget| widget.prefs.locked = true);
        assert_eq!(
            unsafe { locked_move_if_enabled(0, WM_SYSCOMMAND, SC_MOVE as usize, 0) },
            Some(0),
            "a locked calendar consumes the system move command"
        );
        with_widget(|widget| widget.prefs.locked = false);
        assert_eq!(
            unsafe { locked_move_if_enabled(0, WM_SYSCOMMAND, SC_MOVE as usize, 0) },
            None
        );
        WIDGET.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}

fn handle_day_click(hwnd: HWND, control_id: u32) -> bool {
    let first = ids::DAY_FIRST;
    if control_id < first || control_id >= first + ids::DAY_COUNT as u32 {
        return false;
    }
    select_grid_cell(hwnd, (control_id - first) as usize);
    true
}

fn handle_layout_command(hwnd: HWND, command_id: u32) -> bool {
    let Some(next) = with_widget(|widget| {
        let next = native::choice(widget.prefs.clone(), command_id)?;
        match widget.save_layout(next.clone()) {
            Ok(()) => Some(next),
            Err(_) => None,
        }
    })
    .flatten() else {
        update_controls(hwnd);
        return true;
    };
    if command_id != native::LOCK {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let position_before = origin(hwnd);
        match rescale_for_user_choice(hwnd, next, dpi) {
            Ok(()) if origin(hwnd) != position_before => persist_position(hwnd),
            Ok(()) => {}
            Err(error) => {
                with_widget(|widget| widget.notice = format!("缩放已保存；窗口调整失败：{error}"));
            }
        }
    }
    native::sync_menu(
        hwnd,
        next,
        with_widget(|widget| widget.layout.is_some()).unwrap_or(false),
    );
    update_controls(hwnd);
    true
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(result) = unsafe { locked_move_if_enabled(hwnd, message, wparam, lparam) } {
        return result;
    }
    match message {
        WM_DRAWITEM if lparam != 0 => {
            let (selected, today, task_view) = with_widget(|widget| {
                (
                    widget.state.selected(),
                    widget.state.today(),
                    widget.task_view,
                )
            })
            .unwrap_or((
                Date::MIN,
                Date::MIN,
                TaskLinkView {
                    days: None,
                    stale: false,
                    error: None,
                },
            ));
            let item =
                unsafe { &*(lparam as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT) };
            let day_counts =
                if (ids::DAY_FIRST..ids::DAY_FIRST + ids::DAY_COUNT as u32).contains(&item.CtlID) {
                    selected
                        .grid()
                        .get((item.CtlID - ids::DAY_FIRST) as usize)
                        .copied()
                        .flatten()
                        .and_then(|date| task_view.counts_for(date))
                } else {
                    None
                };
            if unsafe { paint::draw_day(lparam, selected, today, day_counts) } {
                1
            } else {
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
        }
        WM_CTLCOLORSTATIC => paint::static_background(wparam as HDC) as LRESULT,
        WM_ACTIVATE if (wparam & 0xffff) as u32 != WA_INACTIVE => {
            focus_selected(hwnd);
            0
        }
        WM_CREATE => {
            if let Err(error) = create_controls(hwnd) {
                with_widget(|widget| widget.notice = error);
                return -1;
            }
            layout_controls(hwnd);
            unsafe { SetTimer(hwnd, TIMER_ID, REFRESH_MS, None) };
            0
        }
        WM_SIZE => {
            rebuild_fonts(hwnd);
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
                let prefs = with_widget(|widget| widget.prefs.clone()).unwrap_or_default();
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let _ = native::rescale(hwnd, BASE, prefs, None, dpi);
                rebuild_fonts(hwnd);
            }
            0
        }
        WM_INITMENUPOPUP => {
            let (prefs, writable) =
                with_widget(|widget| (widget.prefs.clone(), widget.layout.is_some()))
                    .unwrap_or_default();
            native::sync_menu(hwnd, prefs, writable);
            0
        }
        WM_COMMAND => {
            let command_id = (wparam as u32) & 0xffff;
            let notification = ((wparam as u32) >> 16) & 0xffff;
            if notification == 0 {
                let day = ids::DAY_FIRST..ids::DAY_FIRST + ids::DAY_COUNT as u32;
                if is_day_todos_command(command_id, notification) {
                    open_selected_day(hwnd);
                    return 0;
                }
                if is_almanac_command(command_id, notification) {
                    open_selected_almanac(hwnd);
                    return 0;
                }
                if is_recurring_command(command_id, notification) {
                    open_selected_recurring_day(hwnd);
                    return 0;
                }
                match command_id {
                    id if id == ids::PREVIOUS_MONTH => {
                        apply_action(hwnd, CalendarAction::PreviousMonth);
                        return 0;
                    }
                    id if id == ids::NEXT_MONTH => {
                        apply_action(hwnd, CalendarAction::NextMonth);
                        return 0;
                    }
                    id if id == ids::TODAY => {
                        if let Ok(today) = local_today() {
                            with_widget(|widget| {
                                widget.state.refresh_today(today);
                            });
                            apply_action(hwnd, CalendarAction::Today);
                        }
                        return 0;
                    }
                    _ if day.contains(&command_id) => {
                        handle_day_click(hwnd, command_id);
                        return 0;
                    }
                    _ => {
                        handle_layout_command(hwnd, command_id);
                        return 0;
                    }
                }
            }
            0
        }
        WM_TIMER if wparam == TIMER_ID => {
            let mut changed = refresh_task_view();
            if let Ok(today) = local_today() {
                changed |= with_widget(|widget| widget.state.refresh_today(today)).unwrap_or(false);
            }
            if changed {
                update_controls(hwnd);
                invalidate_day_grid(hwnd);
            }
            0
        }
        WM_EXITSIZEMOVE => {
            persist_position(hwnd);
            0
        }
        WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            unsafe { InvalidateRect(hwnd, null(), 1) };
            0
        }
        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_ID);
                if with_widget(|widget| widget.post_quit).unwrap_or(false) {
                    PostQuitMessage(0);
                }
            }
            0
        }
        WM_NCDESTROY => {
            let result = unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            WIDGET.with(|slot| {
                slot.borrow_mut().take();
            });
            result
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
                "注册日历窗口类失败：{}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

fn initial_rect(prefs: Prefs, position: Option<(i32, i32)>) -> Result<RECT, String> {
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex_style = WS_EX_CONTROLPARENT;
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let area = native::work_area(position)?;
    native::placement(BASE, prefs, dpi, style, ex_style, area, position, 20)
}

fn create_window(widget: Widget, visible: bool) -> Result<HWND, String> {
    register_class()?;
    let prefs = widget.prefs.clone();
    let position = widget.position;
    WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
    let menu = match native::menu() {
        Ok(menu) => menu,
        Err(error) => {
            WIDGET.with(|slot| {
                slot.borrow_mut().take();
            });
            return Err(error);
        }
    };
    let rect = match initial_rect(prefs, position) {
        Ok(rect) => rect,
        Err(error) => {
            unsafe { DestroyMenu(menu) };
            WIDGET.with(|slot| {
                slot.borrow_mut().take();
            });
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
        WIDGET.with(|slot| {
            slot.borrow_mut().take();
        });
        return Err(format!(
            "创建日历窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let writable = with_widget(|widget| widget.layout.is_some()).unwrap_or(false);
    native::sync_menu(hwnd, prefs, writable);
    if visible {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            SetForegroundWindow(hwnd);
        }
        focus_selected(hwnd);
    }
    Ok(hwnd)
}

fn loop_messages(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "日历消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            if message.message == WM_KEYDOWN {
                if handle_recurring_key(hwnd, message.hwnd, message.wParam)
                    || handle_almanac_key(hwnd, message.hwnd, message.wParam)
                    || handle_almanac_shortcut(hwnd, message.hwnd, message.wParam)
                {
                    continue;
                }
                if handle_day_todos_key(hwnd, message.hwnd, message.wParam) {
                    continue;
                }
                if let Some(action) = action_for_message(hwnd, message.hwnd, message.wParam) {
                    apply_action(hwnd, action);
                    continue;
                }
            }
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// Enter the regular, per-user single-instance native calendar.
pub(super) fn run() -> Result<(), String> {
    let dir = SettingsStore::config_dir()?;
    let _owner =
        match harbor_widget_layout::instance::acquire(&dir, "calendar.instance.lock", CLASS)? {
            harbor_widget_layout::instance::Instance::Owner(file) => file,
            harbor_widget_layout::instance::Instance::Existing => return Ok(()),
        };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let hwnd = create_window(Widget::open()?, true)?;
    let result = loop_messages(hwnd);
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    result
}

fn click(hwnd: HWND, control_id: u32) {
    let control = unsafe { GetDlgItem(hwnd, id(control_id)) };
    let command = control_id as u16 as usize;
    unsafe { SendMessageW(hwnd, WM_COMMAND, command, control as LPARAM) };
}

fn count_grid_tabstops(hwnd: HWND) -> usize {
    (0..ids::DAY_COUNT)
        .filter(|index| {
            let control = unsafe { GetDlgItem(hwnd, date_id(*index)) };
            control != 0 && unsafe { GetWindowLongW(control, GWL_STYLE) as u32 & WS_TABSTOP } != 0
        })
        .count()
}

/// Real native controls are created hidden using synthetic dates and no user
/// stores. The test sends button notifications, validates all 42 date controls
/// and the single roving tab stop, then destroys the HWND without touching
/// settings or the process singleton.
#[cfg(test)]
mod test_thread;

pub(super) fn self_check() -> Result<(), String> {
    #[cfg(test)]
    let isolated = test_thread::prepare_registered()?;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let today = Date::new(2024, 2, 29).expect("known leap day");
    TEST_TODAY.with(|slot| slot.set(Some(today)));
    let initial = Date::new(2024, 1, 31).expect("known date");
    let mut widget = Widget::for_self_check(today, initial)?;
    let initial_index = widget
        .state
        .grid()
        .iter()
        .position(|cell| *cell == Some(initial))
        .expect("selected date is in its grid");
    let mut initial_counts = widget.task_view.days.expect("self-check empty view");
    initial_counts[initial_index].pending = 3;
    initial_counts[initial_index].completed = 1;
    widget.task_view.days = Some(initial_counts);
    let hwnd = match create_window(widget, false) {
        Ok(hwnd) => hwnd,
        Err(error) => {
            TEST_TODAY.with(|slot| slot.set(None));
            return Err(format!("隐藏日历控件自检创建失败：{error}"));
        }
    };
    let result = (|| {
        #[cfg(test)]
        test_thread::isolate_controls(hwnd, isolated)?;
        #[cfg(test)]
        test_thread::verify_controls(&[hwnd], isolated)?;
        for control_id in [
            ids::PREVIOUS_MONTH,
            ids::NEXT_MONTH,
            ids::TODAY,
            ids::DAY_TODOS,
            ids::ALMANAC,
            ids::RECURRING,
            ids::MONTH_TITLE,
            ids::STATUS,
        ] {
            if unsafe { GetDlgItem(hwnd, id(control_id)) } == 0 {
                return Err(format!("日历自检缺少控件 {control_id:#x}"));
            }
        }
        let task_button = unsafe { GetDlgItem(hwnd, id(ids::DAY_TODOS)) };
        let task_style = unsafe { GetWindowLongW(task_button, GWL_STYLE) as u32 };
        if task_style & WS_TABSTOP == 0
            || task_style & BS_TYPEMASK as u32 != BS_DEFPUSHBUTTON as u32
        {
            return Err("当日待办按钮必须是可聚焦的原生默认按钮".into());
        }
        let mut button_name = [0u16; 80];
        let button_name_len = unsafe {
            GetWindowTextW(
                task_button,
                button_name.as_mut_ptr(),
                button_name.len() as i32,
            )
        };
        if String::from_utf16_lossy(&button_name[..button_name_len.max(0) as usize]) != "当日待办"
        {
            return Err("当日待办按钮的可访问名称不正确".into());
        }
        let almanac_button = unsafe { GetDlgItem(hwnd, id(ids::ALMANAC)) };
        let almanac_style = unsafe { GetWindowLongW(almanac_button, GWL_STYLE) as u32 };
        if almanac_style & WS_TABSTOP == 0
            || almanac_style & BS_TYPEMASK as u32 != BS_PUSHBUTTON as u32
        {
            return Err("当日黄历按钮必须是可聚焦的原生按钮".into());
        }
        let almanac_name_len = unsafe {
            GetWindowTextW(
                almanac_button,
                button_name.as_mut_ptr(),
                button_name.len() as i32,
            )
        };
        if String::from_utf16_lossy(&button_name[..almanac_name_len.max(0) as usize]) != "当日黄历"
        {
            return Err("当日黄历按钮的可访问名称不正确".into());
        }
        if unsafe { GetNextDlgTabItem(hwnd, task_button, 0) } != almanac_button {
            return Err("当日黄历按钮未紧跟在当日待办之后".into());
        }
        let recurring_button = unsafe { GetDlgItem(hwnd, id(ids::RECURRING)) };
        let recurring_style = unsafe { GetWindowLongW(recurring_button, GWL_STYLE) as u32 };
        if recurring_style & WS_TABSTOP == 0
            || recurring_style & BS_TYPEMASK as u32 != BS_PUSHBUTTON as u32
        {
            return Err("当日重复待办按钮必须是可聚焦的原生按钮".into());
        }
        let recurring_name_len = unsafe {
            GetWindowTextW(
                recurring_button,
                button_name.as_mut_ptr(),
                button_name.len() as i32,
            )
        };
        if String::from_utf16_lossy(&button_name[..recurring_name_len.max(0) as usize])
            != "当日重复待办"
        {
            return Err("当日重复待办按钮的可访问名称不正确".into());
        }
        if unsafe { GetNextDlgTabItem(hwnd, almanac_button, 0) } != recurring_button {
            return Err("当日重复待办按钮未紧跟在当日黄历之后".into());
        }
        for index in 0..ids::DAY_COUNT {
            let control = unsafe { GetDlgItem(hwnd, date_id(index)) };
            if control == 0 {
                return Err(format!("日历自检缺少第 {index} 个日期按钮"));
            }
            let style = unsafe { GetWindowLongW(control, GWL_STYLE) as u32 };
            if style & BS_TYPEMASK as u32 != BS_OWNERDRAW as u32 {
                return Err(format!("日期按钮 {index} 未保持 BS_OWNERDRAW"));
            }
        }
        if count_grid_tabstops(hwnd) != 1 {
            return Err("日期格必须恰有一个 roving tabstop".into());
        }
        let initial_control = selected_control(hwnd);
        if initial_control == 0 || !message_targets_calendar(hwnd, initial_control) {
            return Err("当前选中日期未注册为可键盘导航目标".into());
        }
        let mut accessible_name = [0u16; 160];
        let length = unsafe {
            GetWindowTextW(
                initial_control,
                accessible_name.as_mut_ptr(),
                accessible_name.len() as i32,
            )
        };
        let name = String::from_utf16_lossy(&accessible_name[..length.max(0) as usize]);
        if !name.contains("2024年1月31日")
            || !name.contains("星期三")
            || !name.contains("已选")
            || !name.contains("此日待办 3 项")
            || !name.contains("已完成 1 项")
        {
            return Err(format!("日期按钮的可读名称不完整：{name}"));
        }
        let mut text = [0u16; 160];
        let copied = unsafe {
            GetWindowTextW(
                GetDlgItem(hwnd, id(ids::STATUS)),
                text.as_mut_ptr(),
                text.len() as i32,
            )
        };
        let status = String::from_utf16_lossy(&text[..copied.max(0) as usize]);
        if !status.contains("此日待办 3 项") {
            return Err(format!("选中日期状态缺少待办数量：{status}"));
        }
        click(hwnd, ids::PREVIOUS_MONTH);
        if with_widget(|widget| widget.state.selected()) != Date::new(2023, 12, 31) {
            return Err("上月按钮没有移动选中日期".into());
        }
        click(hwnd, ids::NEXT_MONTH);
        if with_widget(|widget| widget.state.selected()) != Some(initial) {
            return Err("下月按钮没有恢复选中日期".into());
        }
        click(hwnd, ids::TODAY);
        if with_widget(|widget| widget.state.selected()) != Some(today) {
            return Err("今天按钮没有选择合成的本地日期".into());
        }
        let march_first = Date::new(2024, 3, 1).expect("known date");
        let index = with_widget(|widget| {
            widget
                .state
                .grid()
                .iter()
                .position(|cell| *cell == Some(march_first))
        })
        .flatten()
        .ok_or("相邻月日期不在六行网格中")?;
        click(hwnd, ids::DAY_FIRST + index as u32);
        if with_widget(|widget| widget.state.selected()) != Some(march_first) {
            return Err("相邻月日期按钮没有选择目标日期".into());
        }
        let mut accessible_name = [0u16; 160];
        let selected = selected_control(hwnd);
        let length = unsafe {
            GetWindowTextW(
                selected,
                accessible_name.as_mut_ptr(),
                accessible_name.len() as i32,
            )
        };
        let name = String::from_utf16_lossy(&accessible_name[..length.max(0) as usize]);
        if !name.contains("2024年3月1日")
            || !name.contains("星期五")
            || !name.contains("已选")
            || !name.contains("此日待办 0 项")
        {
            return Err(format!("相邻月日期按钮名称未随选择更新：{name}"));
        }
        if count_grid_tabstops(hwnd) != 1 {
            return Err("相邻月选择后 roving tabstop 数量不为一".into());
        }
        let mut text = [0u16; 160];
        let copied = unsafe {
            GetWindowTextW(
                GetDlgItem(hwnd, id(ids::STATUS)),
                text.as_mut_ptr(),
                text.len() as i32,
            )
        };
        let status = String::from_utf16_lossy(&text[..copied.max(0) as usize]);
        if !status.contains("已选日期：2024年3月1日，星期五")
            || !status.contains("此日待办 0 项")
            || !status.contains("本地今天：2024年2月29日，星期四")
        {
            return Err(format!("日历状态不可读：{status}"));
        }

        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::DAY_TODOS as WPARAM,
                task_button as LPARAM,
            );
        }
        if TEST_OPEN_REQUEST.with(Cell::get) != Some(march_first) {
            return Err("当日待办按钮没有将当前选择日期送入打开请求".into());
        }
        TEST_OPEN_REQUEST.with(|slot| slot.set(None));
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::ALMANAC as WPARAM,
                almanac_button as LPARAM,
            );
        }
        if TEST_ALMANAC_REQUEST.with(Cell::get) != Some(march_first) {
            return Err("当日黄历按钮没有将当前选择日期送入打开请求".into());
        }
        TEST_ALMANAC_REQUEST.with(|slot| slot.set(None));
        if !handle_almanac_key(hwnd, almanac_button, VK_RETURN.into())
            || TEST_ALMANAC_REQUEST.with(Cell::get) != Some(march_first)
        {
            return Err("Enter 没有从当日黄历按钮打开当前选择日期".into());
        }
        TEST_ALMANAC_REQUEST.with(|slot| slot.set(None));
        if !handle_almanac_key(hwnd, almanac_button, VK_SPACE.into())
            || TEST_ALMANAC_REQUEST.with(Cell::get) != Some(march_first)
        {
            return Err("Space 没有从当日黄历按钮打开当前选择日期".into());
        }
        TEST_ALMANAC_REQUEST.with(|slot| slot.set(None));
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::RECURRING as WPARAM,
                recurring_button as LPARAM,
            );
        }
        if TEST_RECURRING_REQUEST.with(Cell::get) != Some(march_first) {
            return Err("当日重复待办按钮没有将当前选择日期送入打开请求".into());
        }
        TEST_RECURRING_REQUEST.with(|slot| slot.set(None));
        if !handle_recurring_key(hwnd, recurring_button, VK_RETURN.into())
            || TEST_RECURRING_REQUEST.with(Cell::get) != Some(march_first)
        {
            return Err("Enter 没有从当日重复待办按钮打开当前选择日期".into());
        }
        TEST_RECURRING_REQUEST.with(|slot| slot.set(None));
        if !handle_recurring_key(hwnd, recurring_button, VK_SPACE.into())
            || TEST_RECURRING_REQUEST.with(Cell::get) != Some(march_first)
        {
            return Err("Space 没有从当日重复待办按钮打开当前选择日期".into());
        }
        if !handle_day_todos_key(hwnd, task_button, VK_RETURN.into())
            || TEST_OPEN_REQUEST.with(Cell::get) != Some(march_first)
        {
            return Err("Enter 没有从当日待办按钮打开当前选择日期".into());
        }
        TEST_OPEN_REQUEST.with(|slot| slot.set(None));
        if !handle_day_todos_key(hwnd, task_button, VK_SPACE.into())
            || TEST_OPEN_REQUEST.with(Cell::get) != Some(march_first)
        {
            return Err("Space 没有从当日待办按钮打开当前选择日期".into());
        }
        Ok(())
    })();
    unsafe { DestroyWindow(hwnd) };
    TEST_TODAY.with(|slot| slot.set(None));
    TEST_OPEN_REQUEST.with(|slot| slot.set(None));
    TEST_ALMANAC_REQUEST.with(|slot| slot.set(None));
    TEST_RECURRING_REQUEST.with(|slot| slot.set(None));
    result
}
