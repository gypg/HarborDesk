//! Standalone native Win32 panel. Model and storage stay platform-independent;
//! this module owns controls, local-date sampling, layout, and window messages.

mod style42;
use harbor_widget_style::native as style;

use crate::{
    control_ids as ids,
    model::{parse_date, DateStatus},
    store::{directory, Store},
    CountMode, Document, Event, EventOptions, Preset,
};
use harbor_calendar_widget::Date;
use harbor_widget_layout::{
    instance::{acquire, Instance},
    native::{self as frame, ControlFonts, FontRole},
    Kind, Prefs, Store as LayoutStore,
};
use std::{
    cell::{Cell, RefCell},
    mem::zeroed,
    path::Path,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime},
    UI::{
        HiDpi::{
            GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled, SetFocus, VK_DELETE},
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = crate::WINDOW_CLASS;
const TITLE: &str = "HarborDesk · 倒数日";
const TIMER_ID: usize = 12;
const TIMER_MS: u32 = 30_000;
const CLIENT_BASE: [i32; 2] = [820, 570];
const PAD: i32 = 16;
const ACCEL_NEW: u32 = 4890;
const ACCEL_DELETE: u32 = 4891;

thread_local! {
    static FONTS: RefCell<Option<(f32, ControlFonts)>> = const { RefCell::new(None) };
    static SUPPRESS_QUIT: Cell<bool> = const { Cell::new(false) };
    static MOVE_START: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}
fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}
fn scale(hwnd: HWND) -> f32 {
    frame::client_scale(hwnd, CLIENT_BASE)
}

struct Widget {
    store: Option<Store>,
    document: Document,
    layout_store: Option<LayoutStore>,
    prefs: Prefs,
    selected_id: Option<u64>,
    read_only: bool,
    status: String,
    last_local_date: Option<Date>,
}

impl Widget {
    fn open(data_dir: &Path) -> Self {
        Self::open_with_layout(data_dir, LayoutStore::open(Kind::CountdownDays))
    }

    fn open_with_layout(data_dir: &Path, layout_result: Result<LayoutStore, String>) -> Self {
        let (store, document, read_only, status) = match Store::open_in(data_dir) {
            Ok(store) => {
                let document = store.document().clone();
                (Some(store), document, false, "就绪。".to_owned())
            }
            Err(error) => (None, Document::default(), true, format!("只读：{error}")),
        };
        let (layout_store, prefs, status) = match layout_result {
            Ok(layout) => {
                let prefs = layout.prefs();
                (Some(layout), prefs, status)
            }
            Err(error) => (
                None,
                Prefs::default(),
                format!("{status} 布局只读：{error}"),
            ),
        };
        Self {
            store,
            document,
            layout_store,
            prefs,
            selected_id: None,
            read_only,
            status,
            last_local_date: today().ok(),
        }
    }

    fn commit(&mut self, next: Document, status: &str) -> bool {
        if self.read_only {
            return false;
        }
        let Some(store) = self.store.as_mut() else {
            return false;
        };
        match store.save(&next) {
            Ok(()) => {
                self.document = next;
                self.status = status.to_owned();
                true
            }
            Err(error) => {
                self.status = format!("未保存：{error}");
                false
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static TEST_TODAY: Cell<Option<Date>> = const { Cell::new(None) };
    static SUPPRESS_UI: Cell<bool> = const { Cell::new(false) };
}

fn with<T>(f: impl FnOnce(&mut Widget) -> T) -> Option<T> {
    STATE.with(|state| state.borrow_mut().as_mut().map(f))
}

fn today() -> Result<Date, String> {
    if let Some(fixed) = TEST_TODAY.with(Cell::get) {
        return Ok(fixed);
    }
    let mut local: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut local) };
    Date::new(i32::from(local.wYear), local.wMonth as u8, local.wDay as u8)
        .ok_or_else(|| "系统本地公历日期超出支持范围".to_owned())
}

fn invalidate(hwnd: HWND) {
    unsafe {
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Refresh countdown labels only when the local civil date has changed.
fn refresh_local_date(hwnd: HWND) -> bool {
    let Ok(current) = today() else {
        return false;
    };
    let changed = with(|widget| {
        if widget.last_local_date == Some(current) {
            false
        } else {
            widget.last_local_date = Some(current);
            true
        }
    })
    .unwrap_or(false);
    if changed {
        sync_controls(hwnd);
        invalidate(hwnd);
    }
    changed
}

fn rebuild_fonts(hwnd: HWND) {
    // Keep RefCell borrows away from synchronous WM_SETFONT dispatch. New
    // fonts reach every child before the prior set is released.
    let factor = frame::client_scale(hwnd, CLIENT_BASE);
    if FONTS.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|(old_factor, _)| (old_factor - factor).abs() < 0.01)
    }) {
        return;
    }
    let next = ControlFonts::new(factor);
    let assignments = [
        (ids::EVENT_LIST, 0u8),
        (ids::TITLE_EDIT, 0),
        (ids::DATE_EDIT, 0),
        (ids::ADD, 0),
        (ids::SAVE, 0),
        (ids::DELETE, 0),
        (ids::STATUS, 2),
        (ids::KEY_HINT, 2),
        (ids::EVENTS_LABEL, 1),
        (ids::TITLE_LABEL, 2),
        (ids::DATE_LABEL, 2),
        (ids::PRESET, 0),
        (ids::PRESET_LABEL, 2),
        (ids::MODE, 0),
        (ids::MODE_LABEL, 2),
        (ids::YEARLY, 0),
        (ids::READING, 2),
    ];
    for (id, role) in assignments {
        let role = match role {
            1 => FontRole::Heading,
            2 => FontRole::Caption,
            _ => FontRole::Body,
        };
        next.apply(control(hwnd, id), role);
    }
    let old = FONTS.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), Some((factor, next))));
    drop(old);
}

fn make_control(hwnd: HWND, class: &str, text: &str, style: i32, id: u32) -> Result<HWND, String> {
    let instance = unsafe { GetModuleHandleW(null()) };
    let tab_stop = if class == "STATIC" {
        0
    } else {
        WS_TABSTOP as i32
    };
    let handle = unsafe {
        CreateWindowExW(
            if class == "EDIT" { WS_EX_CLIENTEDGE } else { 0 },
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            (WS_CHILD as i32 | WS_VISIBLE as i32 | tab_stop | style) as u32,
            0,
            0,
            10,
            10,
            hwnd,
            id as usize as HMENU,
            instance,
            null(),
        )
    };
    if handle == 0 {
        Err(format!(
            "创建控件 {id} 失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(handle)
    }
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    make_control(
        hwnd,
        "LISTBOX",
        "",
        LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | WS_VSCROLL as i32 | WS_BORDER as i32,
        ids::EVENT_LIST,
    )?;
    make_control(hwnd, "EDIT", "", ES_AUTOHSCROLL, ids::TITLE_EDIT)?;
    make_control(hwnd, "EDIT", "", ES_AUTOHSCROLL, ids::DATE_EDIT)?;
    make_control(hwnd, "BUTTON", "新建事件", BS_PUSHBUTTON, ids::ADD)?;
    make_control(hwnd, "BUTTON", "保存修改", BS_DEFPUSHBUTTON, ids::SAVE)?;
    make_control(hwnd, "BUTTON", "删除事件", BS_PUSHBUTTON, ids::DELETE)?;
    make_control(hwnd, "STATIC", "", 0x80, ids::STATUS)?;
    make_control(
        hwnd,
        "STATIC",
        "Ctrl+N 新建　Enter 保存　Delete 删除选中项",
        0x80,
        ids::KEY_HINT,
    )?;
    make_control(hwnd, "STATIC", "倒数日事件", 0x80, ids::EVENTS_LABEL)?;
    make_control(hwnd, "STATIC", "标题", 0x80, ids::TITLE_LABEL)?;
    make_control(hwnd, "STATIC", "公历日期 YYYY-MM-DD", 0x80, ids::DATE_LABEL)?;
    make_control(hwnd, "STATIC", "日子（8 项预设）", 0x80, ids::PRESET_LABEL)?;
    make_control(
        hwnd,
        "COMBOBOX",
        "",
        CBS_DROPDOWNLIST | WS_VSCROLL as i32,
        ids::PRESET,
    )?;
    make_control(hwnd, "STATIC", "计数方式", 0x80, ids::MODE_LABEL)?;
    make_control(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST, ids::MODE)?;
    make_control(
        hwnd,
        "BUTTON",
        "每年重复（倒数时生效）",
        BS_AUTOCHECKBOX,
        ids::YEARLY,
    )?;
    make_control(
        hwnd,
        "STATIC",
        "选择预设，或填写自定义标题和日期。",
        0x80,
        ids::READING,
    )?;
    unsafe {
        for preset in Preset::UI_ALL {
            SendDlgItemMessageW(
                hwnd,
                ids::PRESET as i32,
                CB_ADDSTRING,
                0,
                wide(preset.title()).as_ptr() as LPARAM,
            );
        }
        for label in ["倒数（距离目标日）", "正计时（从起始日累计）"] {
            SendDlgItemMessageW(
                hwnd,
                ids::MODE as i32,
                CB_ADDSTRING,
                0,
                wide(label).as_ptr() as LPARAM,
            );
        }
        SendDlgItemMessageW(hwnd, ids::PRESET as i32, CB_SETCURSEL, 7, 0);
        SendDlgItemMessageW(hwnd, ids::MODE as i32, CB_SETCURSEL, 0, 0);
    }
    unsafe {
        SendDlgItemMessageW(
            hwnd,
            ids::TITLE_EDIT as i32,
            0x00c5,
            crate::model::MAX_TITLE_CHARS * 2,
            0,
        );
        SendDlgItemMessageW(hwnd, ids::DATE_EDIT as i32, 0x00c5, 10, 0);
    }
    sync_controls(hwnd);
    Ok(())
}

fn control(hwnd: HWND, id: u32) -> HWND {
    unsafe { GetDlgItem(hwnd, id as i32) }
}

fn place(hwnd: HWND, id: u32, x: i32, y: i32, width: i32, height: i32, factor: f32) {
    let child = control(hwnd, id);
    if child != 0 {
        unsafe {
            MoveWindow(
                child,
                px(x, factor),
                px(y, factor),
                px(width, factor),
                px(height, factor),
                1,
            );
        }
    }
}

fn layout(hwnd: HWND) {
    let factor = scale(hwnd);
    let mut client: RECT = unsafe { zeroed() };
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    // Client dimensions are physical pixels. Convert them to logical DIPs
    // before deriving positions; `place` scales the geometry exactly once.
    let width = (client.right as f32 / factor).round() as i32;
    let height = (client.bottom as f32 / factor).round() as i32;
    let side = 300;
    let content_width = width - side - PAD * 3;
    place(
        hwnd,
        ids::EVENT_LIST,
        PAD,
        46,
        content_width,
        height - 238,
        factor,
    );
    let x = width - side - PAD;
    place(hwnd, ids::EVENTS_LABEL, PAD, 0, content_width, 42, factor);
    place(hwnd, ids::PRESET_LABEL, x, 14, side, 22, factor);
    // A dropdown's window height includes the popup list; Windows exposes
    // only its closed selection field to geometry/accessibility queries.
    place(hwnd, ids::PRESET, x, 40, side, 30, factor);
    place(hwnd, ids::TITLE_LABEL, x, 80, side, 22, factor);
    place(hwnd, ids::TITLE_EDIT, x, 108, side, 30, factor);
    place(hwnd, ids::DATE_LABEL, x, 148, side, 22, factor);
    place(hwnd, ids::DATE_EDIT, x, 176, side, 30, factor);
    place(hwnd, ids::MODE_LABEL, x, 216, side, 22, factor);
    place(hwnd, ids::MODE, x, 244, side, 30, factor);
    place(hwnd, ids::YEARLY, x, 282, side, 28, factor);
    place(hwnd, ids::ADD, x, 322, side, 32, factor);
    place(hwnd, ids::SAVE, x, 364, side, 32, factor);
    place(hwnd, ids::DELETE, x, 406, side, 32, factor);
    place(
        hwnd,
        ids::READING,
        PAD,
        height - 184,
        content_width,
        104,
        factor,
    );
    place(
        hwnd,
        ids::STATUS,
        PAD,
        height - 74,
        width - PAD * 2,
        42,
        factor,
    );
    place(
        hwnd,
        ids::KEY_HINT,
        PAD,
        height - 30,
        width - PAD * 2,
        22,
        factor,
    );
    rebuild_fonts(hwnd);
    sync_controls(hwnd);
}

fn set_text(hwnd: HWND, id: u32, value: &str) {
    unsafe {
        SetWindowTextW(control(hwnd, id), wide(value).as_ptr());
    }
}

fn text(hwnd: HWND, id: u32) -> String {
    unsafe {
        let child = control(hwnd, id);
        let len = GetWindowTextLengthW(child).max(0) as usize;
        let mut buffer = vec![0u16; len + 1];
        let copied =
            GetWindowTextW(child, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
        String::from_utf16_lossy(&buffer[..copied])
    }
}

fn sync_controls(hwnd: HWND) {
    let snapshot = with(|widget| {
        (
            widget.document.clone(),
            widget.selected_id,
            widget.read_only,
            widget.status.clone(),
        )
    });
    let Some((document, selected, read_only, status)) = snapshot else {
        return;
    };
    unsafe {
        let list = control(hwnd, ids::EVENT_LIST);
        let top_index = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        let today = today().ok();
        let mut selection = -1;
        for event in &document.events {
            let text = today
                .map(|date| {
                    event
                        .display(date)
                        .unwrap_or_else(|error| format!("{} · {error}", event.title))
                })
                .unwrap_or_else(|| format!("{} · {}", event.title, crate::format_date(event.date)));
            let row = SendMessageW(list, LB_ADDSTRING, 0, wide(&text).as_ptr() as LPARAM);
            if row >= 0 {
                SendMessageW(list, LB_SETITEMDATA, row as usize, event.id as LPARAM);
                if Some(event.id) == selected {
                    selection = row as i32;
                }
            }
        }
        if selection >= 0 {
            SendMessageW(list, LB_SETCURSEL, selection as usize, 0);
        }
        let count = SendMessageW(list, LB_GETCOUNT, 0, 0);
        if count > 0 {
            SendMessageW(list, LB_SETTOPINDEX, top_index.min(count as usize - 1), 0);
        }
        let writable = !read_only && with(|widget| widget.store.is_some()).unwrap_or(false);
        let options = editor_options(hwnd);
        let custom = options.preset == Preset::Custom;
        EnableWindow(control(hwnd, ids::PRESET), writable as BOOL);
        EnableWindow(control(hwnd, ids::MODE), writable as BOOL);
        EnableWindow(control(hwnd, ids::TITLE_EDIT), (writable && custom) as BOOL);
        EnableWindow(control(hwnd, ids::DATE_EDIT), (writable && custom) as BOOL);
        EnableWindow(
            control(hwnd, ids::YEARLY),
            (writable && custom && options.mode == CountMode::Down) as BOOL,
        );
        EnableWindow(control(hwnd, ids::ADD), writable as BOOL);
        EnableWindow(
            control(hwnd, ids::SAVE),
            (writable && selected.is_some()) as BOOL,
        );
        EnableWindow(
            control(hwnd, ids::DELETE),
            (writable && selected.is_some()) as BOOL,
        );
        SetWindowTextW(control(hwnd, ids::STATUS), wide(&status).as_ptr());
    }
    sync_layout_menu(hwnd);
    update_preview(hwnd);
}

fn list_row_text(hwnd: HWND, index: usize) -> Result<String, String> {
    let list = control(hwnd, ids::EVENT_LIST);
    let length = unsafe { SendMessageW(list, LB_GETTEXTLEN, index, 0) };
    if !(0..=8192).contains(&length) {
        return Err(format!("读取倒数日列表行 {index} 长度失败"));
    }
    let mut buffer = vec![0u16; length as usize + 1];
    let copied = unsafe { SendMessageW(list, LB_GETTEXT, index, buffer.as_mut_ptr() as LPARAM) };
    if copied != length {
        return Err(format!("读取倒数日列表行 {index} 失败"));
    }
    Ok(String::from_utf16_lossy(&buffer[..copied as usize]))
}

fn fill_selected_fields(hwnd: HWND) {
    if let Some(event) = with(|widget| {
        widget
            .selected_id
            .and_then(|id| widget.document.event(id).cloned())
    })
    .flatten()
    {
        set_editor_options(hwnd, event.options);
        set_text(hwnd, ids::TITLE_EDIT, &event.title);
        set_text(hwnd, ids::DATE_EDIT, &crate::format_date(event.date));
    } else {
        set_editor_options(hwnd, EventOptions::default());
        set_text(hwnd, ids::TITLE_EDIT, "");
        set_text(hwnd, ids::DATE_EDIT, "");
    }
    sync_controls(hwnd);
}

fn selected_id(hwnd: HWND) -> Option<u64> {
    unsafe {
        let row = SendDlgItemMessageW(hwnd, ids::EVENT_LIST as i32, LB_GETCURSEL, 0, 0);
        if row == LB_ERR as LRESULT {
            return None;
        }
        let id = SendDlgItemMessageW(
            hwnd,
            ids::EVENT_LIST as i32,
            LB_GETITEMDATA,
            row as usize,
            0,
        );
        (id != LB_ERR as LRESULT).then_some(id as u64)
    }
}

fn select_row(hwnd: HWND) {
    let selected = selected_id(hwnd);
    with(|widget| widget.selected_id = selected);
    sync_controls(hwnd);
    fill_selected_fields(hwnd);
}

fn editor_options(hwnd: HWND) -> EventOptions {
    unsafe {
        let preset = SendDlgItemMessageW(hwnd, ids::PRESET as i32, CB_GETCURSEL, 0, 0);
        EventOptions {
            preset: Preset::UI_ALL
                .get(preset as usize)
                .copied()
                .unwrap_or_default(),
            mode: if SendDlgItemMessageW(hwnd, ids::MODE as i32, CB_GETCURSEL, 0, 0) == 1 {
                CountMode::Up
            } else {
                CountMode::Down
            },
            yearly: SendDlgItemMessageW(hwnd, ids::YEARLY as i32, BM_GETCHECK, 0, 0) == 1,
        }
    }
}
fn set_editor_options(hwnd: HWND, options: EventOptions) {
    unsafe {
        let index = Preset::UI_ALL
            .iter()
            .position(|p| *p == options.preset)
            .unwrap();
        SendDlgItemMessageW(hwnd, ids::PRESET as i32, CB_SETCURSEL, index, 0);
        SendDlgItemMessageW(
            hwnd,
            ids::MODE as i32,
            CB_SETCURSEL,
            usize::from(options.mode == CountMode::Up),
            0,
        );
        SendDlgItemMessageW(
            hwnd,
            ids::YEARLY as i32,
            BM_SETCHECK,
            usize::from(options.yearly),
            0,
        );
    }
}
fn editor_event(hwnd: HWND) -> Result<Event, String> {
    let mut options = editor_options(hwnd);
    let (title, date) = if options.preset == Preset::Custom {
        let title = text(hwnd, ids::TITLE_EDIT);
        crate::model::validate_title(&title)?;
        (title, parse_date(&text(hwnd, ids::DATE_EDIT))?)
    } else {
        options.mode = CountMode::Down;
        options.yearly = false;
        (
            options.preset.title().to_owned(),
            options.preset.target(today()?)?,
        )
    };
    Ok(Event {
        id: 0,
        title,
        date,
        options,
    })
}
fn update_preview(hwnd: HWND) {
    if control(hwnd, ids::READING) == 0 {
        return;
    }
    let preview = editor_event(hwnd)
        .and_then(|event| event.read(today()?))
        .map(|r| r.preview());
    set_text(hwnd, ids::READING, &preview.unwrap_or_else(|error| error));
}
fn preset_changed(hwnd: HWND) {
    let mut options = editor_options(hwnd);
    if options.preset != Preset::Custom {
        options.mode = CountMode::Down;
        options.yearly = false;
        set_editor_options(hwnd, options);
        set_text(hwnd, ids::TITLE_EDIT, options.preset.title());
        if let Ok(date) = today().and_then(|today| options.preset.target(today)) {
            set_text(hwnd, ids::DATE_EDIT, &crate::format_date(date));
        }
    }
    sync_controls(hwnd);
}
fn mode_changed(hwnd: HWND) {
    let mut options = editor_options(hwnd);
    if options.mode == CountMode::Up && options.preset != Preset::Custom {
        // Lume starts a new personal anniversary today when changing a
        // holiday into count-up mode.
        options.preset = Preset::Custom;
        options.yearly = false;
        set_editor_options(hwnd, options);
        set_text(hwnd, ids::TITLE_EDIT, "纪念日");
        if let Ok(date) = today() {
            set_text(hwnd, ids::DATE_EDIT, &crate::format_date(date));
        }
    }
    sync_controls(hwnd);
}
fn add_event(hwnd: HWND) {
    let event = match editor_event(hwnd) {
        Ok(event) => event,
        Err(error) => {
            with(|widget| widget.status = error);
            sync_controls(hwnd);
            return;
        }
    };
    let result = with(|widget| {
        let mut next = widget.document.clone();
        match next.add_with_options(&event.title, event.date, event.options) {
            Ok(id) if widget.commit(next, "事件已新建并保存。") => {
                widget.selected_id = Some(id);
                true
            }
            Ok(_) => false,
            Err(error) => {
                widget.status = error;
                false
            }
        }
    })
    .unwrap_or(false);
    sync_controls(hwnd);
    if result {
        invalidate(hwnd);
    }
}
fn save_event(hwnd: HWND) {
    let event = match editor_event(hwnd) {
        Ok(event) => event,
        Err(error) => {
            with(|widget| widget.status = error);
            sync_controls(hwnd);
            return;
        }
    };
    with(|widget| {
        let Some(id) = widget.selected_id else {
            widget.status = "先选择一条事件。".into();
            return;
        };
        let mut next = widget.document.clone();
        match next.edit_with_options(id, &event.title, event.date, event.options) {
            Ok(()) => {
                widget.commit(next, "事件已更新并保存。");
            }
            Err(error) => widget.status = error,
        }
    });
    sync_controls(hwnd);
    invalidate(hwnd);
}

fn delete_event(hwnd: HWND) {
    let deleted = with(|widget| {
        let Some(id) = widget.selected_id else {
            widget.status = "先选择一条事件。".into();
            return false;
        };
        let mut next = widget.document.clone();
        match next.remove(id) {
            Ok(()) => {
                if widget.commit(next, "事件已删除并保存。") {
                    widget.selected_id = widget.document.events.first().map(|event| event.id);
                    true
                } else {
                    false
                }
            }
            Err(error) => {
                widget.status = error;
                false
            }
        }
    })
    .unwrap_or(false);
    sync_controls(hwnd);
    if deleted {
        fill_selected_fields(hwnd);
    }
    invalidate(hwnd);
}

fn refresh_position(hwnd: HWND) {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { IsIconic(hwnd) != 0 || GetWindowRect(hwnd, &mut rect) == 0 } {
        return;
    }
    with(|widget| {
        let point = Some((rect.left, rect.top));
        if widget.read_only || widget.document.position == point {
            return;
        }
        let mut next = widget.document.clone();
        next.position = point;
        widget.commit(next, "窗口位置已保存。");
    });
}

fn window_origin(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        None
    } else {
        Some((rect.left, rect.top))
    }
}

fn check_control_geometry(hwnd: HWND, scale_percent: u16) -> Result<(), String> {
    let mut client: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
        return Err(format!("读取 {scale_percent}% 客户区失败"));
    }

    let ids = [
        ids::EVENT_LIST,
        ids::TITLE_EDIT,
        ids::DATE_EDIT,
        ids::ADD,
        ids::SAVE,
        ids::DELETE,
        ids::STATUS,
        ids::KEY_HINT,
        ids::EVENTS_LABEL,
        ids::TITLE_LABEL,
        ids::DATE_LABEL,
        ids::PRESET,
        ids::PRESET_LABEL,
        ids::MODE,
        ids::MODE_LABEL,
        ids::YEARLY,
        ids::READING,
    ];
    let mut bounds = Vec::with_capacity(ids.len());
    for id in ids {
        let child = control(hwnd, id);
        let mut rect: RECT = unsafe { zeroed() };
        if child == 0 || unsafe { GetWindowRect(child, &mut rect) } == 0 {
            return Err(format!("读取 {scale_percent}% 控件 {id} 边界失败"));
        }
        unsafe {
            MapWindowPoints(0, hwnd, &mut rect as *mut RECT as *mut POINT, 2);
        }
        if rect.left < client.left
            || rect.top < client.top
            || rect.right > client.right
            || rect.bottom > client.bottom
            || rect.left >= rect.right
            || rect.top >= rect.bottom
        {
            return Err(format!(
                "缩放 {scale_percent}% 时控件 {id} 越出客户区：({}, {}, {}, {})，客户区 {}x{}",
                rect.left, rect.top, rect.right, rect.bottom, client.right, client.bottom
            ));
        }
        bounds.push((id, rect));
    }

    for first in 0..bounds.len() {
        for second in first + 1..bounds.len() {
            let (first_id, a) = bounds[first];
            let (second_id, b) = bounds[second];
            if a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom {
                return Err(format!(
                    "缩放 {scale_percent}% 时控件 {first_id} 与 {second_id} 重叠"
                ));
            }
        }
    }
    Ok(())
}

fn sync_layout_menu(hwnd: HWND) {
    if let Some((prefs, writable)) = with(|widget| (widget.prefs, widget.layout_store.is_some())) {
        frame::sync_menu(hwnd, prefs, writable);
    }
}

fn layout_choice(hwnd: HWND, command: u32) -> bool {
    let Some((old, next)) =
        with(|widget| frame::choice(widget.prefs, command).map(|next| (widget.prefs, next)))
            .flatten()
    else {
        return false;
    };
    if old == next {
        return true;
    }
    let saved = with(|widget| match widget.layout_store.as_mut() {
        Some(store) => match store.save(next) {
            Ok(()) => {
                widget.prefs = next;
                widget.status = "组件布局已保存。".into();
                true
            }
            Err(error) => {
                widget.status = format!("布局未保存：{error}");
                false
            }
        },
        None => false,
    })
    .unwrap_or(false);
    if saved && old.scale != next.scale {
        apply_scale(hwnd, None, unsafe { GetDpiForWindow(hwnd) });
    }
    if saved {
        if let Err(error) = style::remember_bounds(hwnd) {
            with(|widget| widget.status = error);
        }
    }
    sync_controls(hwnd);
    true
}

fn apply_scale(hwnd: HWND, anchor: Option<(i32, i32)>, dpi: u32) {
    let prefs = with(|widget| widget.prefs).unwrap_or_default();
    if let Err(error) = frame::rescale(hwnd, CLIENT_BASE, prefs, anchor, dpi) {
        with(|widget| widget.status = error);
    }
    layout(hwnd);
    refresh_position(hwnd);
}

fn popup_menu() -> Result<HMENU, String> {
    let menu = frame::menu()?;
    if let Err(error) = style::append_menu(menu) {
        unsafe {
            DestroyMenu(menu);
        }
        return Err(error);
    }
    Ok(menu)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(result) = style::handle_message(hwnd, message, wparam, lparam) {
        return result;
    }
    if matches!(
        message,
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_SYSCOMMAND | WM_MOVING
    ) && with(|widget| widget.prefs.locked) == Some(true)
    {
        if let Some(result) = unsafe { frame::locked_move(hwnd, message, wparam, lparam) } {
            return result;
        }
    }
    match message {
        WM_CREATE => {
            if let Err(error) = create_controls(hwnd) {
                report(&error);
                return -1;
            }
            layout(hwnd);
            if unsafe { SetTimer(hwnd, TIMER_ID, TIMER_MS, None) } == 0 {
                return -1;
            }
            0
        }
        WM_SIZE => {
            layout(hwnd);
            0
        }
        WM_DPICHANGED => {
            let anchor = if lparam != 0 {
                let r = unsafe { &*(lparam as *const RECT) };
                Some((r.left, r.top))
            } else {
                None
            };
            apply_scale(hwnd, anchor, (wparam as u32 & 0xffff).max(48));
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE
            if message == WM_DISPLAYCHANGE || wparam == SPI_SETWORKAREA as usize =>
        {
            apply_scale(hwnd, None, unsafe { GetDpiForWindow(hwnd) });
            0
        }
        WM_INITMENUPOPUP => {
            sync_layout_menu(hwnd);
            0
        }
        WM_TIMER if wparam == TIMER_ID => {
            refresh_local_date(hwnd);
            0
        }
        WM_POWERBROADCAST if wparam as u32 == 7 || wparam as u32 == 18 => {
            refresh_local_date(hwnd);
            1
        }
        WM_TIMECHANGE => {
            refresh_local_date(hwnd);
            0
        }
        WM_ENTERSIZEMOVE => {
            MOVE_START.with(|origin| origin.set(window_origin(hwnd)));
            0
        }
        WM_EXITSIZEMOVE => {
            let start = MOVE_START.with(|origin| origin.replace(None));
            if start.is_some() && start != window_origin(hwnd) {
                refresh_position(hwnd);
            }
            0
        }
        WM_COMMAND => {
            let command = (wparam & 0xffff) as u32;
            if layout_choice(hwnd, command) {
                return 0;
            }
            let code = ((wparam >> 16) & 0xffff) as u32;
            match (command, code) {
                (ACCEL_NEW, 0) => {
                    with(|widget| {
                        widget.selected_id = None;
                        widget.status = "填写标题和日期后新建事件。".into();
                    });
                    sync_controls(hwnd);
                    fill_selected_fields(hwnd);
                    unsafe {
                        SetFocus(control(hwnd, ids::TITLE_EDIT));
                    }
                }
                (ACCEL_DELETE, 0) if unsafe { GetFocus() } == control(hwnd, ids::EVENT_LIST) => {
                    delete_event(hwnd)
                }
                (id, LBN_SELCHANGE) if id == ids::EVENT_LIST => select_row(hwnd),
                (id, BN_CLICKED) if id == ids::ADD => add_event(hwnd),
                (id, BN_CLICKED) if id == ids::SAVE => save_event(hwnd),
                (id, BN_CLICKED) if id == ids::DELETE => delete_event(hwnd),
                (id, CBN_SELCHANGE) if id == ids::PRESET => preset_changed(hwnd),
                (id, CBN_SELCHANGE) if id == ids::MODE => mode_changed(hwnd),
                (id, BN_CLICKED) if id == ids::YEARLY => update_preview(hwnd),
                (id, EN_CHANGE) if id == ids::TITLE_EDIT || id == ids::DATE_EDIT => {
                    update_preview(hwnd)
                }
                _ => {}
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLORSTATIC => unsafe {
            let child = lparam as HWND;
            let text_color = if IsWindowEnabled(child) != 0 {
                COLOR_WINDOWTEXT
            } else {
                COLOR_GRAYTEXT
            };
            SetTextColor(wparam as HDC, GetSysColor(text_color));
            SetBkColor(wparam as HDC, GetSysColor(COLOR_WINDOW));
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        },
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = unsafe { zeroed() };
            let dc = unsafe { BeginPaint(hwnd, &mut paint) };
            let mut client: RECT = unsafe { zeroed() };
            unsafe {
                GetClientRect(hwnd, &mut client);
                FillRect(dc, &client, GetSysColorBrush(COLOR_WINDOW));
                EndPaint(hwnd, &paint);
            }
            0
        }
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_ID);
                if !SUPPRESS_QUIT.with(Cell::get) {
                    PostQuitMessage(0);
                }
            }
            0
        }
        WM_NCDESTROY => {
            drop_state();
            let retired = FONTS.with(|slot| slot.borrow_mut().take());
            drop(retired);
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        // The state snapshots above release their RefCell guards before
        // SC_CLOSE can re-enter through DefWindowProc and destroy the HWND.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn report(error: &str) {
    if SUPPRESS_UI.with(Cell::get) {
        return;
    }
    unsafe {
        MessageBoxW(
            0,
            wide(error).as_ptr(),
            wide(TITLE).as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn register() -> Result<(), String> {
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
                "注册倒数日窗口类失败：{}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

fn build(visible: bool) -> Result<HWND, String> {
    register()?;
    let (position, prefs) =
        with(|widget| (widget.document.position, widget.prefs)).unwrap_or((None, Prefs::default()));
    unsafe {
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let ex_style = WS_EX_CONTROLPARENT;
        let dpi = GetDpiForSystem().max(96);
        let area = frame::work_area(position)?;
        let rect = frame::placement(CLIENT_BASE, prefs, dpi, style, ex_style, area, position, 24)?;
        let menu = popup_menu()?;
        let hwnd = CreateWindowExW(
            ex_style,
            wide(CLASS).as_ptr(),
            wide(TITLE).as_ptr(),
            style,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            menu,
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd == 0 {
            let error = std::io::Error::last_os_error();
            DestroyMenu(menu);
            return Err(format!("创建倒数日窗口失败：{error}"));
        }
        sync_layout_menu(hwnd);
        let actual_dpi = GetDpiForWindow(hwnd);
        if actual_dpi != 0 && actual_dpi != dpi {
            apply_scale(hwnd, position, actual_dpi);
        }
        if let Err(error) = style42::attach(hwnd, visible) {
            with(|w| w.status = error);
        }
        sync_controls(hwnd);
        if visible {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
        }
        Ok(hwnd)
    }
}

fn accelerators() -> Result<HACCEL, String> {
    let entries = [
        ACCEL {
            fVirt: (FVIRTKEY | FCONTROL) as u8,
            key: b'N' as u16,
            cmd: ACCEL_NEW as u16,
        },
        ACCEL {
            fVirt: FVIRTKEY as u8,
            key: VK_DELETE as u16,
            cmd: ACCEL_DELETE as u16,
        },
    ];
    let table = unsafe { CreateAcceleratorTableW(entries.as_ptr(), entries.len() as i32) };
    if table == 0 {
        Err("创建倒数日键盘快捷键失败".into())
    } else {
        Ok(table)
    }
}

fn drop_state() {
    let retired = STATE.with(|state| state.borrow_mut().take());
    drop(retired);
}

fn loop_messages(hwnd: HWND, accelerators: HACCEL) -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "倒数日消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            if TranslateAcceleratorW(hwnd, accelerators, &message) != 0 {
                continue;
            }
            if IsDialogMessageW(hwnd, &message) != 0 {
                continue;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

pub fn run() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let data_dir = directory()?;
    let _instance = match acquire(&data_dir, "countdown.instance.lock", CLASS)? {
        Instance::Owner(file) => file,
        Instance::Existing => return Ok(()),
    };
    STATE.with(|state| *state.borrow_mut() = Some(Widget::open(&data_dir)));
    let hwnd = match build(true) {
        Ok(hwnd) => hwnd,
        Err(error) => {
            drop_state();
            return Err(error);
        }
    };
    let accelerators = match accelerators() {
        Ok(table) => table,
        Err(error) => {
            unsafe {
                DestroyWindow(hwnd);
            }
            drop_state();
            return Err(error);
        }
    };
    let result = loop_messages(hwnd, accelerators);
    unsafe {
        DestroyAcceleratorTable(accelerators);
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
    }
    drop_state();
    result
}

pub fn self_check() -> Result<(), String> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "HarborCountdownDays-native-check-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).map_err(|error| format!("创建原生自检目录失败：{error}"))?;
    let layout_dir = root.join("layout");
    let mut hwnd: HWND = 0;
    let result = (|| {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        TEST_TODAY.with(|date| date.set(Date::new(2024, 2, 28)));
        SUPPRESS_UI.with(|suppress| suppress.set(true));
        SUPPRESS_QUIT.with(|suppress| suppress.set(true));
        STATE.with(|state| {
            *state.borrow_mut() = Some(Widget::open_with_layout(
                &root.join("data"),
                LayoutStore::open_in(&layout_dir, Kind::CountdownDays),
            ))
        });
        hwnd = build(false)?;
        for id in [
            ids::EVENT_LIST,
            ids::TITLE_EDIT,
            ids::DATE_EDIT,
            ids::ADD,
            ids::SAVE,
            ids::DELETE,
            ids::STATUS,
            ids::KEY_HINT,
            ids::EVENTS_LABEL,
            ids::TITLE_LABEL,
            ids::DATE_LABEL,
            ids::PRESET,
            ids::PRESET_LABEL,
            ids::MODE,
            ids::MODE_LABEL,
            ids::YEARLY,
            ids::READING,
        ] {
            if unsafe { GetDlgItem(hwnd, id as i32) } == 0 {
                return Err(format!("原生自检缺少控件 {id}"));
            }
        }
        set_text(hwnd, ids::TITLE_EDIT, "闰日自检");
        set_text(hwnd, ids::DATE_EDIT, "2024-02-29");
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::ADD as usize | ((BN_CLICKED as usize) << 16),
                control(hwnd, ids::ADD) as LPARAM,
            );
        }
        sync_controls(hwnd);
        if with(|widget| widget.document.events.len()) != Some(1) {
            return Err("原生新增事件控件未写入模型".into());
        }
        let event = with(|widget| widget.document.events[0].clone()).unwrap();
        if event.status(Date::new(2024, 2, 28).unwrap())? != DateStatus::Remaining(1) {
            return Err("原生倒数状态显示自检失败".into());
        }
        // Exercise the real controls, not only the platform-independent model:
        // Spring Festival resolves from the frozen test date and count-up
        // creates a custom anniversary anchored at that same date.
        unsafe {
            SendDlgItemMessageW(hwnd, ids::PRESET as i32, CB_SETCURSEL, 0, 0);
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::PRESET as usize | ((CBN_SELCHANGE as usize) << 16),
                control(hwnd, ids::PRESET) as LPARAM,
            );
        }
        if text(hwnd, ids::TITLE_EDIT) != "春节" || text(hwnd, ids::DATE_EDIT) != "2025-01-29" {
            return Err("原生农历春节预设没有解析到下一次日期".into());
        }
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::ADD as usize | ((BN_CLICKED as usize) << 16),
                control(hwnd, ids::ADD) as LPARAM,
            );
        }
        let preset_event = with(|widget| widget.document.events.last().cloned())
            .flatten()
            .ok_or("原生预设事件未新增")?;
        if preset_event.options.preset != Preset::SpringFestival
            || preset_event.date != Date::new(2025, 1, 29).unwrap()
        {
            return Err("原生农历预设没有保存解析结果".into());
        }
        unsafe {
            // Selecting count-up directly from a holiday follows Lume's
            // behavior: it creates a custom anniversary anchored today.
            SendDlgItemMessageW(hwnd, ids::PRESET as i32, CB_SETCURSEL, 0, 0);
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::PRESET as usize | ((CBN_SELCHANGE as usize) << 16),
                control(hwnd, ids::PRESET) as LPARAM,
            );
            SendDlgItemMessageW(hwnd, ids::MODE as i32, CB_SETCURSEL, 1, 0);
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::MODE as usize | ((CBN_SELCHANGE as usize) << 16),
                control(hwnd, ids::MODE) as LPARAM,
            );
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::ADD as usize | ((BN_CLICKED as usize) << 16),
                control(hwnd, ids::ADD) as LPARAM,
            );
        }
        let up_event = with(|widget| widget.document.events.last().cloned())
            .flatten()
            .ok_or("原生正计时事件未新增")?;
        if up_event.options.mode != CountMode::Up
            || up_event.options.preset != Preset::Custom
            || up_event.date != Date::new(2024, 2, 28).unwrap()
        {
            return Err("原生正计时控件没有保存纪念日锚点".into());
        }

        let mut populated = with(|widget| widget.document.clone()).unwrap();
        for index in 1..70 {
            populated.add(
                &format!("滚动测试 {index:02}"),
                Date::new(2024, 2, 29).unwrap(),
            )?;
        }
        if !with(|widget| widget.commit(populated, "72 条列表自检。")).unwrap_or(false) {
            return Err("写入 72 条倒数日自检记录失败".into());
        }
        sync_controls(hwnd);
        let list = control(hwnd, ids::EVENT_LIST);
        if unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) } != 72 {
            return Err("倒数日 72 条列表自检数量错误".into());
        }
        unsafe {
            SendMessageW(list, LB_SETTOPINDEX, 36, 0);
        }
        if unsafe { SendMessageW(list, LB_GETTOPINDEX, 0, 0) } != 36 {
            return Err("倒数日列表滚动至第 36 行失败".into());
        }
        if !list_row_text(hwnd, 0)?.contains("还剩 1 天") {
            return Err("日期变化前倒数日状态不正确".into());
        }
        set_text(hwnd, ids::TITLE_EDIT, "未保存的草稿标题");
        set_text(hwnd, ids::DATE_EDIT, "2099-12-30");
        unsafe {
            SendMessageW(hwnd, WM_TIMER, TIMER_ID, 0);
        }
        if unsafe { SendMessageW(list, LB_GETTOPINDEX, 0, 0) } != 36
            || text(hwnd, ids::TITLE_EDIT) != "未保存的草稿标题"
            || text(hwnd, ids::DATE_EDIT) != "2099-12-30"
        {
            return Err("同一自然日的闲置刷新改动了列表滚动位置或输入草稿".into());
        }
        TEST_TODAY.with(|date| date.set(Date::new(2024, 2, 29)));
        unsafe {
            SendMessageW(hwnd, WM_TIMECHANGE, 0, 0);
        }
        if !list_row_text(hwnd, 0)?.contains("今天") {
            return Err("跨自然日后倒数日标签未刷新".into());
        }
        if unsafe { SendMessageW(list, LB_GETTOPINDEX, 0, 0) } != 36
            || text(hwnd, ids::TITLE_EDIT) != "未保存的草稿标题"
            || text(hwnd, ids::DATE_EDIT) != "2099-12-30"
        {
            return Err("跨自然日刷新改动了列表滚动位置或输入草稿".into());
        }

        if !layout_choice(hwnd, frame::LOCK)
            || with(|widget| widget.prefs.locked) != Some(true)
            || unsafe { frame::locked_move(hwnd, WM_SYSCOMMAND, SC_MOVE as usize, 0) } != Some(0)
        {
            return Err("组件锁定菜单或锁定移动检查失败".into());
        }
        sync_layout_menu(hwnd);
        let menu = unsafe { GetSubMenu(GetMenu(hwnd), 0) };
        if menu == 0 || unsafe { GetMenuState(menu, frame::LOCK, MF_BYCOMMAND) } & MF_CHECKED == 0 {
            return Err("组件锁定菜单状态未更新".into());
        }

        let fonts = [
            (ids::EVENT_LIST, 14),
            (ids::TITLE_EDIT, 14),
            (ids::DATE_EDIT, 14),
            (ids::ADD, 14),
            (ids::SAVE, 14),
            (ids::DELETE, 14),
            (ids::STATUS, 12),
            (ids::KEY_HINT, 12),
            (ids::TITLE_LABEL, 12),
            (ids::DATE_LABEL, 12),
            (ids::EVENTS_LABEL, 22),
            (ids::PRESET, 14),
            (ids::PRESET_LABEL, 12),
            (ids::MODE, 14),
            (ids::MODE_LABEL, 12),
            (ids::YEARLY, 14),
            (ids::READING, 12),
        ];
        for (index, scale) in harbor_widget_layout::SCALES.iter().copied().enumerate() {
            if !layout_choice(hwnd, frame::SCALE_FIRST + index as u32)
                || with(|widget| widget.prefs.scale) != Some(scale)
            {
                return Err(format!("缩放菜单 {scale}% 选择检查失败"));
            }
            sync_layout_menu(hwnd);
            if unsafe { GetMenuState(menu, frame::SCALE_FIRST + index as u32, MF_BYCOMMAND) }
                & MF_CHECKED
                == 0
            {
                return Err(format!("缩放 {scale}% 菜单未显示已选中状态"));
            }
            check_control_geometry(hwnd, scale)?;
            let factor = frame::client_scale(hwnd, CLIENT_BASE);
            for (id, points) in fonts {
                let child = control(hwnd, id);
                let font = unsafe { SendMessageW(child, WM_GETFONT, 0, 0) } as HFONT;
                let mut description: LOGFONTW = unsafe { zeroed() };
                let copied = unsafe {
                    GetObjectW(
                        font,
                        std::mem::size_of::<LOGFONTW>() as i32,
                        &mut description as *mut LOGFONTW as _,
                    )
                };
                let expected = (points as f32 * factor).round().max(1.) as i32;
                if child == 0 || font == 0 || copied == 0 || -description.lfHeight != expected {
                    return Err(format!("缩放 {scale}% 后控件 {id} 字体未匹配有效缩放比例"));
                }
            }
        }

        if !layout_choice(hwnd, frame::SCALE_FIRST + 3) {
            return Err("设置位置边界自检的初始缩放失败".into());
        }
        let before = window_origin(hwnd).ok_or("读取位置边界自检窗口失败")?;
        let area = frame::work_area(Some(before))?;
        if unsafe {
            SetWindowPos(
                hwnd,
                0,
                area.right - 24,
                area.bottom - 24,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            )
        } == 0
        {
            return Err("将位置边界自检窗口移至工作区边缘失败".into());
        }
        if !layout_choice(hwnd, frame::SCALE_FIRST + 4) {
            return Err("触发缩放后工作区夹回检查失败".into());
        }
        let mut final_rect: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(hwnd, &mut final_rect) } == 0
            || final_rect.left < area.left
            || final_rect.top < area.top
            || final_rect.right > area.right
            || final_rect.bottom > area.bottom
        {
            return Err("缩放后的倒数日窗口未完整夹回工作区".into());
        }
        let final_position = Some((final_rect.left, final_rect.top));
        let in_memory_position = with(|widget| widget.document.position).flatten();
        let saved_position =
            Store::open_in(&root.join("data")).map(|store| store.document().position)?;
        if in_memory_position != final_position || saved_position != final_position {
            return Err("缩放夹回工作区后的最终窗口位置未保存".into());
        }
        let layout_prefs = LayoutStore::open_in(&layout_dir, Kind::CountdownDays)?.prefs();
        if layout_prefs
            != (Prefs {
                locked: true,
                scale: 200,
            })
        {
            return Err("倒数日锁定与缩放偏好未写入独立 sidecar".into());
        }

        // Close the native window and reopen the same private profile. The
        // list and rich event options must come from disk, not thread state.
        unsafe {
            DestroyWindow(hwnd);
        }
        hwnd = 0;
        drop_state();
        STATE.with(|state| {
            *state.borrow_mut() = Some(Widget::open_with_layout(
                &root.join("data"),
                LayoutStore::open_in(&layout_dir, Kind::CountdownDays),
            ))
        });
        hwnd = build(false)?;
        let reopened_count =
            unsafe { SendMessageW(control(hwnd, ids::EVENT_LIST), LB_GETCOUNT, 0, 0) };
        if reopened_count != 72 {
            return Err(format!("关闭窗口后重启恢复事件数量错误：{reopened_count}"));
        }
        if !list_row_text(hwnd, 0)?.contains("今天") {
            return Err("关闭窗口后重启未恢复倒数日列表状态".into());
        }
        let restored_up = with(|widget| {
            widget
                .document
                .events
                .iter()
                .find(|event| event.options.mode == CountMode::Up)
                .cloned()
        })
        .flatten();
        if restored_up.is_none() {
            return Err("关闭窗口后重启未恢复正计时事件".into());
        }
        Ok(())
    })();
    if hwnd != 0 && unsafe { IsWindow(hwnd) } != 0 {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    drop_state();
    TEST_TODAY.with(|date| date.set(None));
    SUPPRESS_UI.with(|suppress| suppress.set(false));
    SUPPRESS_QUIT.with(|suppress| suppress.set(false));
    let removed = std::fs::remove_dir_all(&root);
    result?;
    removed.map_err(|error| format!("清理原生自检文件失败：{error}"))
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
