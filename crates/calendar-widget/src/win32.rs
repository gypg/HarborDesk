//! Standalone native Win32 month view and profile-local single-instance shell.
#[path = "paint.rs"]
mod paint;
mod schedule48;
mod style42;
pub(super) fn calendar48_check() -> Result<(), String> {
    schedule48::check()
}
pub(super) fn calendar48_process(dir: &std::path::Path, seed: bool) -> Result<(), String> {
    schedule48::process(dir, seed)
}
use harbor_widget_style::native as style;

#[cfg(test)]
use crate::task_link::TaskLinkError;
use crate::{
    board::{self, Board},
    control_ids as ids,
    preferences::{BoardView, CalendarPreferences, CalendarTheme},
    presentation::{self, Layout, Rect},
    settings::{PreferencesStore, Restored, SettingsStore},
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
const BASE: [i32; 2] = [920, 680];
const HEADER_Y: i32 = 12;
const HEADER_H: i32 = 32;
const STATUS_Y: i32 = 540;
const STATUS_H: i32 = 80;
const HINT_Y: i32 = 632;
const HINT_H: i32 = 32;
const THEME_MENU_FIRST: u32 = 0x4800;
const VIEW_MENU_FIRST: u32 = 0x4810;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

fn id(value: u32) -> i32 {
    value as i32
}

struct LargeFont(HFONT);
impl Drop for LargeFont {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                DeleteObject(self.0);
            }
        }
    }
}

struct Widget {
    schedule48: Option<schedule48::Host>,
    state: CalendarState,
    settings: Option<SettingsStore>,
    preferences: Option<PreferencesStore>,
    layout: Option<Store>,
    prefs: Prefs,
    position: Option<(i32, i32)>,
    notice: String,
    reminder_error: Option<String>,
    task_link: Option<TaskLink>,
    task_view: TaskLinkView,
    board: Board,
    board_key: Option<(
        Date,
        CalendarPreferences,
        u64,
        Option<crate::task_link::TaskLinkError>,
    )>,
    large_font: Option<LargeFont>,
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
        let (preferences, restored_preferences) = match PreferencesStore::open_default() {
            Ok((store, restored)) => (Some(store), restored),
            Err(error) => {
                append_notice(&mut notice, format!("日历主题/看板只读：{error}"));
                (None, None)
            }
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
        let state = CalendarState::new_with_preferences(
            today,
            selected,
            restored_preferences.unwrap_or_default(),
        )?;
        let (task_link, task_view) = match TaskLink::open_default() {
            Ok(mut task_link) => {
                let view = task_link.refresh(&state.display_grid());
                (Some(task_link), view)
            }
            Err(error) => (None, TaskLinkView::unavailable(error)),
        };
        Ok(Self {
            schedule48: schedule48::Host::open_default().ok(),
            state,
            settings,
            preferences,
            layout,
            prefs,
            position,
            notice,
            reminder_error: None,
            task_link,
            task_view,
            board: Board::default(),
            board_key: None,
            large_font: None,
            fonts: None,
            font_scale: None,
            post_quit: true,
        })
    }

    fn for_self_check(today: Date, selected: Date) -> Result<Self, String> {
        let state = CalendarState::new(today, selected)?;
        let task_view = empty_task_view(&state.grid());
        Ok(Self {
            schedule48: None,
            state,
            settings: None,
            preferences: None,
            layout: None,
            prefs: Prefs::default(),
            position: None,
            notice: String::new(),
            reminder_error: None,
            task_link: None,
            task_view,
            board: Board::default(),
            board_key: None,
            large_font: None,
            fonts: None,
            font_scale: None,
            post_quit: false,
        })
    }

    fn save_user_change(&mut self) -> Result<(), String> {
        if !self.post_quit && self.settings.is_none() {
            return Ok(());
        }
        let Some(store) = &mut self.settings else {
            return Err("日历日期/位置配置为只读".into());
        };
        let saved = Restored {
            selected: self.state.selected(),
            position: self.position,
        };
        if let Err(error) = store.save_if_changed(saved) {
            self.notice = format!("日历日期/位置只读：{error}");
            self.settings = None;
            return Err(error);
        }
        Ok(())
    }

    fn save_preferences(&mut self, value: CalendarPreferences) -> Result<(), String> {
        let Some(store) = &mut self.preferences else {
            return Err("日历主题/看板配置为只读".into());
        };
        if let Err(error) = store.save_if_changed(value) {
            self.notice = format!("日历主题/看板只读：{error}");
            self.preferences = None;
            return Err(error);
        }
        Ok(())
    }

    fn set_preferences(&mut self, value: CalendarPreferences) -> Result<bool, String> {
        let before = self.state.clone();
        if self.state.preferences() == value {
            return Ok(false);
        }
        if self.post_quit || self.preferences.is_some() {
            self.save_preferences(value)?;
        }
        if !self.state.set_preferences(value) {
            self.state = before;
            return Ok(false);
        }
        Ok(true)
    }

    fn save_position(&mut self, position: (i32, i32)) {
        if self.position == Some(position) {
            return;
        }
        let before = self.position;
        self.position = Some(position);
        if self.save_user_change().is_err() {
            self.position = before;
        }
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
        ids::THEME_PREVIOUS,
        ids::THEME_NEXT,
        ids::VIEW_ALL,
        ids::VIEW_DAY,
        ids::VIEW_WEEK,
        ids::VIEW_MONTH,
        ids::STATUS,
        ids::BOARD_ROWS,
        ids::BOARD_HEADING,
        ids::THEME_DETAIL,
    ] {
        next.apply(unsafe { GetDlgItem(hwnd, id(control_id)) }, FontRole::Body);
    }
    next.apply(
        unsafe { GetDlgItem(hwnd, id(ids::MONTH_TITLE)) },
        FontRole::Heading,
    );
    next.apply(
        unsafe { GetDlgItem(hwnd, id(ids::THEME_NAME)) },
        FontRole::Heading,
    );
    next.apply(
        unsafe { GetDlgItem(hwnd, id(ids::THEME_HEADING)) },
        FontRole::Heading,
    );
    next.apply(
        unsafe { GetDlgItem(hwnd, id(ids::THEME_DAY)) },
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

    let face = wide("Microsoft YaHei UI");
    let large = unsafe {
        CreateFontW(
            -px(82, scale).max(1),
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
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face.as_ptr(),
        )
    };
    if large != 0 {
        unsafe {
            SendMessageW(
                GetDlgItem(hwnd, id(ids::THEME_DAY)),
                WM_SETFONT,
                large as usize,
                1,
            );
        }
    }
    let old_large = with_widget(|widget| widget.large_font.replace(LargeFont(large))).flatten();
    drop(old_large);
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
    controls.push(add_button(hwnd, "‹", ids::THEME_PREVIOUS)?);
    controls.push(add_centered_static(hwnd, "", ids::THEME_NAME)?);
    controls.push(add_button(hwnd, "›", ids::THEME_NEXT)?);
    for (index, view) in BoardView::ALL.into_iter().enumerate() {
        controls.push(add_button(
            hwnd,
            view.menu_label(),
            ids::VIEW_ALL + index as u32,
        )?);
    }
    for index in 0..7 {
        controls.push(add_centered_static(
            hwnd,
            "",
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
    controls.push(add_centered_static(hwnd, "", ids::THEME_HEADING)?);
    controls.push(add_centered_static(hwnd, "", ids::THEME_DAY)?);
    controls.push(add_static(hwnd, "", ids::THEME_DETAIL)?);
    controls.push(add_static(hwnd, "", ids::BOARD_HEADING)?);
    controls.push(create_control(
        hwnd,
        "LISTBOX",
        "任务看板：双击打开日期待办",
        ids::BOARD_ROWS,
        WS_TABSTOP
            | WS_BORDER
            | WS_VSCROLL
            | WS_HSCROLL
            | LBS_NOTIFY as u32
            | LBS_NOINTEGRALHEIGHT as u32,
    )?);
    controls.push(add_static(hwnd, "", ids::STATUS)?);
    controls.push(add_button(hwnd, "新建日程", ids::SCHEDULE_NEW)?);
    controls.push(add_button(hwnd, "编辑日程", ids::SCHEDULE_EDIT)?);
    controls.push(add_button(hwnd, "完成 / 撤销", ids::SCHEDULE_COMPLETE)?);
    controls.push(schedule48::create_axis(hwnd)?);
    controls.push(add_static(
        hwnd,
        "日期格：←/→ 按天，↑/↓ 按周，PgUp/PgDn 按月，Home 今天；看板：↑/↓ 选择，Enter/双击打开。",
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
    schedule48::refresh(hwnd);
    if let Some(profile) = with_widget(|w| w.state.preferences().theme as usize) {
        if style::snapshot(hwnd).is_some_and(|s| s.profile != profile) {
            let _ = style::set_profile(hwnd, profile);
        }
    }
    let board_changed = with_widget(|widget| {
        let key = (
            widget.state.selected(),
            widget.state.preferences(),
            widget.task_link.as_ref().map_or(0, TaskLink::revision),
            widget.task_view.error,
        );
        if widget.board_key == Some(key) {
            return false;
        }
        widget.board = widget
            .task_link
            .as_ref()
            .map(|link| link.board(&widget.state))
            .unwrap_or_default();
        if let Some(error) = widget.task_view.error_message() {
            widget.board.error = Some(error);
        }
        widget.board_key = Some(key);
        true
    })
    .unwrap_or(false);
    if board_changed {
        update_board_rows(hwnd);
    }
    schedule48::update_rows(hwnd);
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
    let mut status = task_status(&state, task_view, &notice);
    if let Some(error) = with_widget(|w| w.reminder_error.clone()).flatten() {
        status.push_str(&format!("\r\n提醒投递待重试：{error}"));
    }
    set_caption(hwnd, ids::STATUS, &status);
    set_caption(
        hwnd,
        ids::THEME_NAME,
        &format!(
            "{} · {}",
            state.preferences().theme.menu_label(),
            state.preferences().view.menu_label()
        ),
    );
    for column in 0..7 {
        set_caption(
            hwnd,
            ids::WEEKDAY_FIRST + column as u32,
            state.weekday_heading(column).trim_start_matches("星期"),
        );
    }
    for (index, view) in BoardView::ALL.into_iter().enumerate() {
        let control = unsafe { GetDlgItem(hwnd, id(ids::VIEW_ALL + index as u32)) };
        if control != 0 {
            unsafe {
                EnableWindow(control, i32::from(state.preferences().view != view));
            }
        }
    }
    let display_grid = state.display_grid();
    let tab_date = if display_grid.contains(&Some(selected)) {
        selected
    } else {
        state.today()
    };
    for (index, cell) in display_grid.into_iter().enumerate() {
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
                if date == tab_date {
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
    let (prefs, writable, calendar_preferences, calendar_writable) = with_widget(|widget| {
        (
            widget.prefs.clone(),
            widget.layout.is_some(),
            widget.state.preferences(),
            widget.preferences.is_some() || !widget.post_quit,
        )
    })
    .unwrap_or_default();
    native::sync_menu(hwnd, prefs, writable);
    sync_calendar_menu(hwnd, calendar_preferences, calendar_writable);
    for cid in [ids::THEME_PREVIOUS, ids::THEME_NEXT] {
        unsafe {
            EnableWindow(GetDlgItem(hwnd, id(cid)), i32::from(calendar_writable));
        }
    }
    update_card(hwnd);
    layout_controls(hwnd);
}

fn set_control_text(control: HWND, value: &str) {
    let value = wide(value);
    unsafe { SetWindowTextW(control, value.as_ptr()) };
}

fn append_calendar_menus(root: HMENU) -> Result<(), String> {
    unsafe {
        for (title, entries) in [
            (
                "日历主题(&T)",
                CalendarTheme::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (THEME_MENU_FIRST + i as u32, t.menu_label()))
                    .collect::<Vec<_>>(),
            ),
            (
                "看板视图(&V)",
                BoardView::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (VIEW_MENU_FIRST + i as u32, v.menu_label()))
                    .collect::<Vec<_>>(),
            ),
        ] {
            let popup = CreatePopupMenu();
            if popup == 0 {
                return Err("创建日历菜单失败".into());
            }
            let ok = entries.into_iter().all(|(command, label)| {
                AppendMenuW(popup, MF_STRING, command as usize, wide(label).as_ptr()) != 0
            }) && AppendMenuW(root, MF_POPUP, popup as usize, wide(title).as_ptr()) != 0;
            if !ok {
                DestroyMenu(popup);
                return Err("写入日历菜单失败".into());
            }
            // root owns each successfully attached popup and frees it on failure/close.
        }
    }
    Ok(())
}

fn sync_calendar_menu(hwnd: HWND, preferences: CalendarPreferences, writable: bool) {
    unsafe {
        let root = GetMenu(hwnd);
        if root == 0 {
            return;
        }
        let themes = GetSubMenu(root, 1);
        let views = GetSubMenu(root, 2);
        if themes == 0 || views == 0 {
            return;
        }
        for (index, _) in CalendarTheme::ALL.into_iter().enumerate() {
            EnableMenuItem(
                themes,
                THEME_MENU_FIRST + index as u32,
                MF_BYCOMMAND | if writable { MF_ENABLED } else { MF_GRAYED },
            );
        }
        CheckMenuRadioItem(
            themes,
            THEME_MENU_FIRST,
            THEME_MENU_FIRST + CalendarTheme::ALL.len() as u32 - 1,
            THEME_MENU_FIRST + preferences.theme as u32,
            MF_BYCOMMAND,
        );
        for (index, _) in BoardView::ALL.into_iter().enumerate() {
            EnableMenuItem(
                views,
                VIEW_MENU_FIRST + index as u32,
                MF_BYCOMMAND | if writable { MF_ENABLED } else { MF_GRAYED },
            );
        }
        let view_index = BoardView::ALL
            .iter()
            .position(|view| *view == preferences.view)
            .unwrap_or(0);
        CheckMenuRadioItem(
            views,
            VIEW_MENU_FIRST,
            VIEW_MENU_FIRST + BoardView::ALL.len() as u32 - 1,
            VIEW_MENU_FIRST + view_index as u32,
            MF_BYCOMMAND,
        );
    }
}

fn select_theme(hwnd: HWND, theme: CalendarTheme) {
    let changed = with_widget(|widget| {
        let mut next = widget.state.preferences();
        next.theme = theme;
        match widget.set_preferences(next) {
            Ok(changed) => changed,
            Err(error) => {
                widget.notice = format!("日历主题切换失败，已恢复原设置：{error}");
                false
            }
        }
    })
    .unwrap_or(false);
    if changed {
        refresh_task_view();
        update_controls(hwnd);
        invalidate_day_grid(hwnd);
    } else {
        update_controls(hwnd);
    }
}

fn select_view(hwnd: HWND, view: BoardView) {
    let changed = with_widget(|widget| {
        let mut next = widget.state.preferences();
        next.view = view;
        match widget.set_preferences(next) {
            Ok(changed) => changed,
            Err(error) => {
                widget.notice = format!("看板视图切换失败，已恢复原设置：{error}");
                false
            }
        }
    })
    .unwrap_or(false);
    if changed {
        refresh_task_view();
    }
    update_controls(hwnd);
    if changed {
        invalidate_day_grid(hwnd);
    }
}

fn cycle_theme(hwnd: HWND, direction: i8) {
    let current = with_widget(|widget| widget.state.preferences().theme);
    let Some(current) = current else { return };
    let index = current as i16;
    let len = CalendarTheme::ALL.len() as i16;
    let next = CalendarTheme::ALL[((index + i16::from(direction)).rem_euclid(len)) as usize];
    select_theme(hwnd, next);
}

fn place(hwnd: HWND, control_id: u32, rect: Rect, scale: f32) {
    let control = unsafe { GetDlgItem(hwnd, id(control_id)) };
    let Rect(x, y, w, h) = rect;
    if control != 0 {
        unsafe {
            SetWindowPos(
                control,
                0,
                px(x, scale),
                px(y, scale),
                px(w, scale).max(1),
                px(h, scale).max(1),
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
}
fn show_control(hwnd: HWND, control_id: u32, show: bool) {
    unsafe {
        ShowWindow(
            GetDlgItem(hwnd, id(control_id)),
            if show { SW_SHOWNA } else { SW_HIDE },
        );
    }
}
fn layout_controls(hwnd: HWND) {
    let Some(theme) = with_widget(|w| w.state.preferences().theme) else {
        return;
    };
    let scale = native::client_scale(hwnd, BASE);
    let layout = Layout::for_theme(theme);
    for (cid, rect) in [
        (ids::PREVIOUS_MONTH, Rect(16, HEADER_Y, 64, HEADER_H)),
        (ids::MONTH_TITLE, Rect(88, HEADER_Y, 172, HEADER_H)),
        (ids::NEXT_MONTH, Rect(268, HEADER_Y, 64, HEADER_H)),
        (ids::TODAY, Rect(340, HEADER_Y, 72, HEADER_H)),
        (ids::DAY_TODOS, Rect(420, HEADER_Y, 124, HEADER_H)),
        (ids::ALMANAC, Rect(552, HEADER_Y, 124, HEADER_H)),
        (ids::RECURRING, Rect(684, HEADER_Y, 220, HEADER_H)),
        (ids::THEME_PREVIOUS, Rect(16, 52, 44, 32)),
        (ids::THEME_NAME, Rect(68, 52, 320, 32)),
        (ids::THEME_NEXT, Rect(396, 52, 44, 32)),
        (ids::SCHEDULE_NEW, Rect(448, 52, 140, 32)),
        (ids::SCHEDULE_EDIT, Rect(596, 52, 144, 32)),
        (ids::SCHEDULE_COMPLETE, Rect(748, 52, 156, 32)),
        (ids::THEME_HEADING, layout.heading),
        (ids::THEME_DAY, layout.day),
        (ids::THEME_DETAIL, layout.detail),
        (ids::BOARD_HEADING, layout.board_heading),
        (ids::BOARD_ROWS, layout.board_rows),
        (ids::STATUS, Rect(16, STATUS_Y, 888, STATUS_H)),
        (ids::KEY_HINT, Rect(16, HINT_Y, 888, HINT_H)),
    ] {
        place(hwnd, cid, rect, scale);
    }
    for index in 0..4 {
        place(
            hwnd,
            ids::VIEW_ALL + index,
            Rect(16 + index as i32 * 224, 92, 216, 28),
            scale,
        );
    }
    let Rect(x, y, w, _) = layout.grid;
    for column in 0..7 {
        let cid = ids::WEEKDAY_FIRST + column;
        place(
            hwnd,
            cid,
            Rect(x + column as i32 * w / 7, y, w / 7 - 4, 24),
            scale,
        );
        show_control(hwnd, cid, layout.show_grid);
    }
    for index in 0..ids::DAY_COUNT {
        let cid = ids::DAY_FIRST + index as u32;
        place(hwnd, cid, layout.day_cell(index), scale);
        show_control(hwnd, cid, layout.show_grid);
    }
    show_control(
        hwnd,
        ids::THEME_DAY,
        !matches!(
            theme,
            CalendarTheme::Spacious | CalendarTheme::Todo | CalendarTheme::Grid
        ),
    );
    schedule48::layout(hwnd, scale, layout);
}

fn local_seconds() -> u32 {
    let mut local: SYSTEMTIME = unsafe { zeroed() };
    unsafe {
        GetLocalTime(&mut local);
    }
    u32::from(local.wHour) * 3600 + u32::from(local.wMinute) * 60 + u32::from(local.wSecond)
}
fn update_card(hwnd: HWND) {
    let Some((card, heading)) = with_widget(|w| {
        (
            presentation::card(&w.state, &w.board, local_seconds()),
            board::heading(&w.state, &w.board),
        )
    }) else {
        return;
    };
    for (cid, text) in [
        (ids::THEME_HEADING, card.heading),
        (ids::THEME_DAY, card.day),
        (ids::THEME_DETAIL, card.detail),
        (ids::BOARD_HEADING, heading),
    ] {
        set_caption(hwnd, cid, &text);
    }
    schedule48::heading(hwnd);
}
fn update_board_rows(hwnd: HWND) {
    if schedule48::update_rows(hwnd) {
        return;
    }
    let Some(board) = with_widget(|w| w.board.clone()) else {
        return;
    };
    let list = unsafe { GetDlgItem(hwnd, id(ids::BOARD_ROWS)) };
    let selected = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
    let top = unsafe { SendMessageW(list, LB_GETTOPINDEX, 0, 0) };
    unsafe {
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
    }
    let mut rows: Vec<String> = board.rows.iter().map(|r| r.caption()).collect();
    if rows.is_empty() {
        rows.push(
            board
                .error
                .clone()
                .unwrap_or_else(|| "当前范围没有待办；可用“当日待办”添加".into()),
        );
    } else if let Some(error) = board.error {
        rows.push(error);
    }
    let max_len = rows.iter().map(|r| r.chars().count()).max().unwrap_or(1);
    for row in rows {
        unsafe {
            SendMessageW(list, LB_ADDSTRING, 0, wide(&row).as_ptr() as LPARAM);
        }
    }
    let scale = native::client_scale(hwnd, BASE);
    unsafe {
        SendMessageW(
            list,
            LB_SETHORIZONTALEXTENT,
            px((max_len as i32).saturating_mul(14) + 24, scale).max(1) as usize,
            0,
        );
        if selected >= 0 {
            SendMessageW(list, LB_SETCURSEL, selected as usize, 0);
        }
        if top >= 0 {
            SendMessageW(list, LB_SETTOPINDEX, top as usize, 0);
        }
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, null(), 1);
    }
}
fn open_board_selection(hwnd: HWND) {
    if schedule48::edit_selected(hwnd) {
        return;
    }
    let index = unsafe { SendMessageW(GetDlgItem(hwnd, id(ids::BOARD_ROWS)), LB_GETCURSEL, 0, 0) };
    let date = with_widget(|w| w.board.rows.get(index as usize).map(|r| r.date)).flatten();
    let Some(date) = date else {
        return;
    };
    if TEST_TODAY.with(Cell::get).is_some() {
        TEST_OPEN_REQUEST.with(|r| r.set(date));
        return;
    }
    let result = match date {
        Some(date) => crate::task_link::open_day(date),
        None => crate::task_link::open_all(),
    };
    if let Err(e) = result {
        with_widget(|w| w.notice = format!("打开看板任务失败：{e}"));
        update_controls(hwnd);
    }
}

fn selected_control(hwnd: HWND) -> HWND {
    let selected = with_widget(|widget| (widget.state.selected(), widget.state.display_grid()));
    let Some((selected, grid)) = selected else {
        return 0;
    };
    grid.iter()
        .position(|date| *date == Some(selected))
        .map(|index| unsafe { GetDlgItem(hwnd, date_id(index)) })
        .unwrap_or(0)
}

fn focus_selected(hwnd: HWND) {
    let control = selected_control(hwnd);
    let theme = with_widget(|w| w.state.preferences().theme).unwrap_or(CalendarTheme::Spacious);
    let target = if control != 0 && Layout::for_theme(theme).show_grid {
        control
    } else {
        unsafe { GetDlgItem(hwnd, id(ids::TODAY)) }
    };
    if target != 0 {
        unsafe { SetFocus(target) };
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
    let changed = with_widget(|widget| {
        let before = widget.state.clone();
        let old_position = widget.position;
        if !widget.state.apply(action) {
            return false;
        }
        if let Some(position) = origin(hwnd) {
            widget.position = Some(position);
        }
        if let Err(error) = widget.save_user_change() {
            widget.state = before;
            widget.position = old_position;
            widget.notice = format!("日历操作未保存，已恢复原状态：{error}");
            return false;
        }
        true
    })
    .unwrap_or(false);
    if changed {
        refresh_task_view();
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
        let before = widget.state.clone();
        let old_position = widget.position;
        let cell = widget.state.display_grid()[index];
        let changed = cell.is_some_and(|date| widget.state.select(date));
        if !changed {
            return false;
        }
        if let Some(position) = origin(hwnd) {
            widget.position = Some(position);
        }
        if let Err(error) = widget.save_user_change() {
            widget.state = before;
            widget.position = old_position;
            widget.notice = format!("日期选择未保存，已恢复原状态：{error}");
            return false;
        }
        true
    })
    .unwrap_or(false);
    if changed {
        refresh_task_view();
        focus_selected(hwnd);
    }
    update_controls(hwnd);
}

fn refresh_task_view() -> bool {
    with_widget(|widget| {
        let visible_days = widget.state.display_grid();
        if !widget.post_quit && widget.task_link.is_none() {
            let next = empty_task_view(&visible_days);
            let changed = next != widget.task_view;
            widget.task_view = next;
            return changed;
        }
        if widget.task_link.is_none() {
            match TaskLink::open_default() {
                Ok(link) => widget.task_link = Some(link),
                Err(error) => {
                    let next = TaskLinkView::unavailable(error);
                    let changed = next != widget.task_view;
                    widget.task_view = next;
                    return changed;
                }
            }
        }
        let link = widget.task_link.as_mut().expect("initialized link");
        let before = link.revision();
        let next = link.refresh(&visible_days);
        let changed = next != widget.task_view || before != link.revision();
        widget.task_view = next;
        changed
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
    if target != 0 && target == unsafe { GetDlgItem(hwnd, id(ids::BOARD_ROWS)) } {
        return None;
    }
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
    if let Err(error) = style::remember_bounds(hwnd) {
        with_widget(|widget| append_notice(&mut widget.notice, error));
    }
    update_controls(hwnd);
    true
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // A WM_PRINT pass can share a DC between children. Bound the material
    // background to the current child's client area before it paints, so one
    // static/button cannot erase previously rendered board rows and headings.
    let clipped = matches!(message, WM_CTLCOLORSTATIC | WM_CTLCOLORBTN) && lparam != 0;
    let saved = if clipped {
        unsafe { SaveDC(wparam as HDC) }
    } else {
        0
    };
    if saved != 0 {
        let mut bounds: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(lparam as HWND, &mut bounds);
            IntersectClipRect(
                wparam as HDC,
                bounds.left,
                bounds.top,
                bounds.right,
                bounds.bottom,
            );
        }
    }
    let styled = style::handle_message(hwnd, message, wparam, lparam);
    if saved != 0 {
        unsafe {
            // WM_CTLCOLOR leaves text attributes for the control to consume.
            // Restore the clip while retaining those attributes from the host.
            let dc = wparam as HDC;
            let text = GetTextColor(dc);
            let background = GetBkColor(dc);
            let mode = GetBkMode(dc);
            RestoreDC(dc, saved);
            SetTextColor(dc, text);
            SetBkColor(dc, background);
            SetBkMode(dc, mode);
        }
    }
    if let Some(result) = styled {
        return result;
    }
    if let Some(result) = unsafe { locked_move_if_enabled(hwnd, message, wparam, lparam) } {
        return result;
    }
    match message {
        WM_DRAWITEM if lparam != 0 => {
            let Some((state, task_view)) = with_widget(|w| (w.state.clone(), w.task_view)) else {
                return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            };
            let item =
                unsafe { &*(lparam as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT) };
            let day_counts = item
                .CtlID
                .checked_sub(ids::DAY_FIRST)
                .and_then(|i| state.display_grid().get(i as usize).copied().flatten())
                .and_then(|d| task_view.counts_for(d));
            let palette = style::palette(hwnd);
            if palette.is_some() {
                style::paint(hwnd, item.hwndItem, item.hDC);
            }
            if unsafe { paint::draw_day(lparam, &state, day_counts, palette) } {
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
            let (choices, write) = with_widget(|w| {
                (
                    w.state.preferences(),
                    w.preferences.is_some() || !w.post_quit,
                )
            })
            .unwrap_or_default();
            sync_calendar_menu(hwnd, choices, write);
            0
        }
        WM_COMMAND => {
            let command_id = (wparam as u32) & 0xffff;
            let notification = ((wparam as u32) >> 16) & 0xffff;
            if notification == 0 && schedule48::command(hwnd, command_id) {
                return 0;
            }
            if command_id == ids::BOARD_ROWS && notification == LBN_DBLCLK {
                open_board_selection(hwnd);
                return 0;
            }
            if notification == 0 {
                if (THEME_MENU_FIRST..THEME_MENU_FIRST + 8).contains(&command_id) {
                    select_theme(
                        hwnd,
                        CalendarTheme::ALL[(command_id - THEME_MENU_FIRST) as usize],
                    );
                    return 0;
                }
                if (VIEW_MENU_FIRST..VIEW_MENU_FIRST + 4).contains(&command_id) {
                    select_view(
                        hwnd,
                        BoardView::ALL[(command_id - VIEW_MENU_FIRST) as usize],
                    );
                    return 0;
                }
                if (ids::VIEW_ALL..=ids::VIEW_MONTH).contains(&command_id) {
                    select_view(hwnd, BoardView::ALL[(command_id - ids::VIEW_ALL) as usize]);
                    return 0;
                }
                if command_id == ids::THEME_PREVIOUS {
                    cycle_theme(hwnd, -1);
                    return 0;
                }
                if command_id == ids::THEME_NEXT {
                    cycle_theme(hwnd, 1);
                    return 0;
                }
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
            pump_reminders(hwnd);
            let mut changed = false;
            if let Ok(today) = local_today() {
                changed = with_widget(|w| w.state.refresh_today(today)).unwrap_or(false);
            }
            changed |= refresh_task_view();
            changed |= schedule48::refresh(hwnd);
            if changed {
                update_controls(hwnd);
                invalidate_day_grid(hwnd);
            } else if with_widget(|w| w.state.preferences().theme == CalendarTheme::Remaining)
                .unwrap_or(false)
            {
                update_card(hwnd);
            }
            0
        }
        WM_TIMECHANGE | WM_POWERBROADCAST => {
            pump_reminders(hwnd);
            schedule48::force_refresh(hwnd);
            if let Ok(today) = local_today() {
                with_widget(|w| w.state.refresh_today(today));
            }
            update_controls(hwnd);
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
            schedule48::close_editor(hwnd);
            // Detach state and release the RefCell guard before the default
            // procedure can synchronously re-enter this window procedure.
            let retired = WIDGET.with(|slot| slot.borrow_mut().take());
            drop(retired);
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        // No RefCell guard survives the snapshot helpers above. In particular,
        // SC_CLOSE reaches DefWindowProc -> WM_CLOSE -> WM_NCDESTROY freely.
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
    if let Err(error) = append_calendar_menus(menu) {
        unsafe {
            DestroyMenu(menu);
        }
        WIDGET.with(|s| {
            s.borrow_mut().take();
        });
        return Err(error);
    }
    if let Err(error) = style::append_menu(menu) {
        unsafe {
            DestroyMenu(menu);
        }
        WIDGET.with(|slot| {
            slot.borrow_mut().take();
        });
        return Err(error);
    }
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
    if let Err(error) = style42::attach(hwnd, visible) {
        with_widget(|w| append_notice(&mut w.notice, error));
    }
    update_controls(hwnd);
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
            if schedule48::route_editor(&message) {
                continue;
            }
            if message.message == WM_KEYDOWN {
                if message.hwnd == GetDlgItem(hwnd, id(ids::BOARD_ROWS))
                    && message.wParam as u16 == VK_RETURN
                {
                    open_board_selection(hwnd);
                    continue;
                }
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

fn pump_reminders(hwnd: HWND) {
    let dir = with_widget(|w| w.schedule48.as_ref().map(|h| h.dir.clone())).flatten();
    if let Some(dir) = dir {
        let error =
            harbor_task_series::reminders::pump(&dir, harbor_task_series::reminders::utc_now_ms())
                .err()
                .map(|error| error.to_string());
        let changed = with_widget(|w| {
            if w.reminder_error == error {
                return false;
            }
            w.reminder_error = error;
            true
        })
        .unwrap_or(false);
        if changed {
            update_controls(hwnd);
        }
    }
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

mod calendar38_check;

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
        // Real CTLCOLOR on a shared memory DC must preserve the caller clip
        // and leave the host's text/transparent attributes for native controls.
        let dc = unsafe { CreateCompatibleDC(0) };
        if dc == 0 {
            return Err("日历绘制自检DC创建失败".into());
        }
        let mut before_clip: RECT = unsafe { zeroed() };
        let mut after_clip: RECT = unsafe { zeroed() };
        unsafe {
            IntersectClipRect(dc, 0, 0, BASE[0], BASE[1]);
            GetClipBox(dc, &mut before_clip);
            SetBkMode(dc, OPAQUE as i32);
            SendMessageW(
                hwnd,
                WM_CTLCOLORSTATIC,
                dc as usize,
                GetDlgItem(hwnd, id(ids::MONTH_TITLE)) as LPARAM,
            );
            GetClipBox(dc, &mut after_clip);
        }
        let attributes_ok = style::palette(hwnd).is_some_and(|palette| unsafe {
            GetTextColor(dc) == palette.text && GetBkMode(dc) == TRANSPARENT as i32
        });
        unsafe {
            DeleteDC(dc);
        }
        if !attributes_ok
            || [
                before_clip.left,
                before_clip.top,
                before_clip.right,
                before_clip.bottom,
            ] != [
                after_clip.left,
                after_clip.top,
                after_clip.right,
                after_clip.bottom,
            ]
        {
            return Err("日历共享DC裁剪或文字/透明属性未保留".into());
        }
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
    let result = result.and_then(|()| calendar38_check::verify(hwnd));
    unsafe { DestroyWindow(hwnd) };
    TEST_TODAY.with(|slot| slot.set(None));
    TEST_OPEN_REQUEST.with(|slot| slot.set(None));
    TEST_ALMANAC_REQUEST.with(|slot| slot.set(None));
    TEST_RECURRING_REQUEST.with(|slot| slot.set(None));
    result.and_then(|()| calendar38_check::restart())
}

pub(super) fn style42_check() -> Result<(), String> {
    style42::check()
}
pub(super) fn style42_run_restored() -> Result<(), String> {
    if style42::should_restore()? {
        run()
    } else {
        Ok(())
    }
}
