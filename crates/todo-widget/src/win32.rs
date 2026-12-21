//! Accessible native Win32 shared-todo editor, cross-window refresh, and reminder UI.

use crate::{
    control_ids as ids,
    model::{current_reminder_text, fields_from_editor, file_stamp, WindowModel},
    View,
};
use harbor_todo_core::{CivilDate, Error, Query, ReminderBatch, Store, Task};
use harbor_widget_layout::{
    instance::{acquire, Instance},
    native::{self, ControlFonts, FontRole},
    Kind, PositionStore, Prefs, Store as LayoutStore,
};
use std::{
    cell::RefCell,
    fs,
    mem::zeroed,
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime},
        SystemServices::{SS_LEFT, SS_NOPREFIX},
    },
    UI::{
        HiDpi::{
            GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        WindowsAndMessaging::*,
    },
};

const TITLE: &str = "HarborDesk · 待办";
const BASE: [i32; 2] = [920, 700];
const TIMER_ID: usize = 1;
const POLL_MS: u32 = 1000;
const WM_SETTEXT: u32 = 0x000c;
const CLASS_STYLE: u32 = CS_HREDRAW | CS_VREDRAW;
const WM_APP_REFRESH: u32 = WM_APP + 37;

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
}

struct Widget {
    view: View,
    store: Store,
    data_dir: PathBuf,
    layout: Option<LayoutStore>,
    position: Option<PositionStore>,
    prefs: Prefs,
    model: WindowModel,
    checklist_badge: crate::checklist_badge::ChecklistBadge,
    visible_rows: Vec<Task>,
    editor_original_reminder_ms: Option<i64>,
    fonts: Option<ControlFonts>,
    font_scale: Option<f32>,
    user_dragged: bool,
    self_check: bool,
}

impl Widget {
    fn open(view: View, store: Store, data_dir: PathBuf) -> Self {
        let view_private_dir = view_private_directory(&data_dir, view);
        let position = PositionStore::open_in(&view_private_dir).ok();
        let layout_kind = layout_kind(view);
        let (layout, prefs, layout_status) =
            match LayoutStore::open_in(&view_private_dir, layout_kind) {
                Ok(layout) => {
                    let prefs = layout.prefs();
                    (Some(layout), prefs, String::new())
                }
                Err(_) => (
                    None,
                    Prefs::default(),
                    "组件缩放/锁定设置只读；待办数据仍可继续使用。".to_owned(),
                ),
            };

        // The owner checks and consumes due reminders before a notice can appear.
        let claim_status = match harbor_task_series::reminders::pump(&data_dir, utc_now_ms()) {
            Ok(batch) if !batch.items.is_empty() => reminder_status(&batch),
            Ok(_) => String::new(),
            Err(error) => format!("提醒状态暂不可读：{error}"),
        };
        let status = if !claim_status.is_empty() {
            claim_status
        } else {
            layout_status
        };
        let mut model = WindowModel::load(view, &store, &data_dir.join("tasks-v1.json"), status);
        let visible_rows: Vec<Task> = model.visible_tasks().into_iter().cloned().collect();
        if let Some(task) = visible_rows.first() {
            model.seed_task(
                task,
                current_reminder_text(task.fields.reminder_at_ms, utc_now_ms()),
            );
        }
        Self {
            view,
            store,
            data_dir,
            layout,
            position,
            prefs,
            model,
            checklist_badge: Default::default(),
            visible_rows,
            editor_original_reminder_ms: None,
            fonts: None,
            font_scale: None,
            user_dragged: false,
            self_check: false,
        }
    }

    fn for_self_check(view: View, store: Store, data_dir: PathBuf) -> Self {
        let mut widget = Self::open(view, store, data_dir);
        widget.layout = None;
        widget.prefs = Prefs::default();
        widget.model = WindowModel::load(
            view,
            &widget.store,
            &widget.data_dir.join("tasks-v1.json"),
            String::new(),
        );
        widget.self_check = true;
        widget
    }

    fn dirty(&self, hwnd: HWND) -> bool {
        self.model.is_dirty(
            &control_text(hwnd, ids::TITLE_EDIT),
            &control_text(hwnd, ids::NOTES_EDIT),
            &control_text(hwnd, ids::DATE_EDIT),
            &control_text(hwnd, ids::REMINDER_MINUTES_EDIT),
        )
    }

    fn build_visible_rows(&mut self) {
        self.visible_rows = self.model.visible_tasks().into_iter().cloned().collect();
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn window_id(id: u32) -> i32 {
    id as i32
}

fn view_private_directory(data_dir: &Path, view: View) -> PathBuf {
    let identity = match view {
        View::All => "TodoAll".to_owned(),
        View::Today(_) => "TodoToday".to_owned(),
        View::Date(date) => format!("TodoDate-{}", date.as_iso()),
    };
    data_dir.join("WidgetLayout").join(identity)
}

fn layout_kind(view: View) -> Kind {
    match view {
        View::All => Kind::TodoAll,
        View::Today(_) => Kind::TodoToday,
        View::Date(_) => Kind::TodoDate,
    }
}

fn window_origin(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rect: RECT = unsafe { zeroed() };
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some((rect.left, rect.top))
}

fn persist_window_position(widget: &mut Widget, point: (i32, i32)) -> Result<(), String> {
    if widget.self_check {
        return Ok(());
    }
    let Some(position) = widget.position.as_mut() else {
        return Err("待办窗口位置记录当前不可用".to_owned());
    };
    if position.get() != Some(point) {
        position.save(point)?;
    }
    Ok(())
}

fn save_window_position(hwnd: HWND, widget: &mut Widget) -> Result<(), String> {
    if widget.self_check || unsafe { IsIconic(hwnd) != 0 } {
        return Ok(());
    }
    let point = window_origin(hwnd).ok_or_else(|| "读取待办窗口位置失败".to_owned())?;
    persist_window_position(widget, point)
}

fn system_text_color(enabled: bool) -> i32 {
    if enabled {
        COLOR_WINDOWTEXT
    } else {
        COLOR_GRAYTEXT
    }
}

fn control_color(dc: HDC, control: HWND) -> LRESULT {
    let enabled = control == 0
        || unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(control) != 0
        };
    unsafe {
        SetTextColor(dc, GetSysColor(system_text_color(enabled)));
        SetBkMode(dc, TRANSPARENT as i32);
        GetSysColorBrush(COLOR_WINDOW) as LRESULT
    }
}

fn utc_now_ms() -> i64 {
    let mut time: FILETIME = unsafe { zeroed() };
    unsafe { GetSystemTimeAsFileTime(&mut time) };
    let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    ((i128::from(ticks) - 116_444_736_000_000_000_i128) / 10_000).clamp(0, i128::from(i64::MAX))
        as i64
}

fn local_today() -> Result<CivilDate, String> {
    let mut local: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut local) };
    CivilDate::new(local.wYear, local.wMonth as u8, local.wDay as u8)
        .map_err(|_| "系统本地公历日期无效".to_owned())
}

fn control_text(hwnd: HWND, control_id: u32) -> String {
    let control = unsafe { GetDlgItem(hwnd, window_id(control_id)) };
    if control == 0 {
        return String::new();
    }
    let count = unsafe { GetWindowTextLengthW(control) }.max(0) as usize;
    let mut buffer = vec![0_u16; count.saturating_add(1).min(20_000)];
    let copied = unsafe { GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
}

fn set_control_text(hwnd: HWND, control_id: u32, text: &str) {
    let control = unsafe { GetDlgItem(hwnd, window_id(control_id)) };
    if control != 0 {
        let text = wide(text);
        unsafe { SendMessageW(control, WM_SETTEXT, 0, text.as_ptr() as LPARAM) };
    }
}

fn create_control(
    parent: HWND,
    class_name: &str,
    caption: &str,
    control_id: u32,
    style: u32,
    ex_style: u32,
) -> Result<HWND, String> {
    let class_name = wide(class_name);
    let caption = wide(caption);
    let handle = unsafe {
        CreateWindowExW(
            ex_style,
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
    if handle == 0 {
        Err(format!("创建待办控件 {control_id:#x} 失败"))
    } else {
        Ok(handle)
    }
}

fn add_static(parent: HWND, text: &str, id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "STATIC",
        text,
        id,
        (SS_LEFT | SS_NOPREFIX) as u32,
        0,
    )
}

fn add_edit(parent: HWND, text: &str, id: u32, multiline: bool) -> Result<HWND, String> {
    let mut style = ES_AUTOHSCROLL as u32 | WS_BORDER | WS_TABSTOP;
    let mut ex_style = WS_EX_CLIENTEDGE;
    if multiline {
        style = ES_MULTILINE as u32
            | ES_AUTOVSCROLL as u32
            | WS_VSCROLL
            | ES_WANTRETURN as u32
            | WS_TABSTOP;
        ex_style = WS_EX_CLIENTEDGE;
    }
    create_control(parent, "EDIT", text, id, style, ex_style)
}

fn add_button(parent: HWND, text: &str, id: u32) -> Result<HWND, String> {
    create_control(parent, "BUTTON", text, id, BS_NOTIFY as u32 | WS_TABSTOP, 0)
}

fn open_recurring(hwnd: HWND, widget: &mut Widget) {
    match crate::launch_recurring(widget.view) {
        Ok(()) => status(hwnd, widget, "重复项在重复待办中查看。"),
        Err(error) => status(hwnd, widget, error),
    }
}

fn open_subtasks(hwnd: HWND, widget: &mut Widget) {
    let Some(id) = widget.model.checklist_parent() else {
        status(hwnd, widget, "请先保存或选中一条待办。");
        return;
    };
    let opened = std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|exe| crate::subtasks_command(exe, &widget.store, id))
        .and_then(|mut cmd| {
            cmd.spawn()
                .map(|_| ())
                .map_err(|e| format!("子任务窗口未能打开：{e}"))
        });
    match opened {
        Ok(()) => status(hwnd, widget, "已打开所选待办的子任务。"),
        Err(error) => status(hwnd, widget, error),
    }
}

fn create_controls(hwnd: HWND, widget: &mut Widget) -> Result<(), String> {
    add_static(hwnd, &widget.view.label(), ids::VIEW_HEADING)?;
    add_static(hwnd, "待办列表", ids::ID_HINT)?;
    create_control(
        hwnd,
        "LISTBOX",
        "",
        ids::TASK_LIST,
        (LBS_NOTIFY as u32) | (LBS_NOINTEGRALHEIGHT as u32) | WS_VSCROLL | WS_TABSTOP,
        WS_EX_CLIENTEDGE,
    )?;
    add_static(hwnd, "标题", ids::TITLE_LABEL)?;
    add_edit(hwnd, "", ids::TITLE_EDIT, false)?;
    add_static(hwnd, "备注", ids::NOTES_LABEL)?;
    add_edit(hwnd, "", ids::NOTES_EDIT, true)?;
    add_static(hwnd, "日期 · YYYY-MM-DD（空=无日期）", ids::DATE_LABEL)?;
    add_edit(hwnd, "", ids::DATE_EDIT, false)?;
    add_static(
        hwnd,
        "提醒 · 从现在起分钟数（空=不提醒）",
        ids::REMINDER_LABEL,
    )?;
    add_edit(hwnd, "", ids::REMINDER_MINUTES_EDIT, false)?;
    add_button(hwnd, "新建", ids::NEW_TASK)?;
    add_button(hwnd, "保存", ids::SAVE_TASK)?;
    add_button(hwnd, "标记完成", ids::TOGGLE_COMPLETED)?;
    add_button(hwnd, "移到回收站", ids::SOFT_DELETE)?;
    add_button(hwnd, "打开回收站", ids::TOGGLE_RECYCLE_BIN)?;
    add_button(hwnd, "恢复", ids::RESTORE_TASK)?;
    add_button(hwnd, "重新加载", ids::RELOAD_TASK)?;
    add_button(hwnd, "重复待办", ids::RECURRING_TASK)?;
    add_button(hwnd, "子任务", ids::SUBTASKS)?;
    add_static(hwnd, &widget.model.status, ids::STATUS)?;

    render_list(hwnd, widget, true);
    render_editor(hwnd, widget, None);
    if !widget.self_check && unsafe { SetTimer(hwnd, TIMER_ID, POLL_MS, None) } == 0 {
        return Err("启动待办共享状态检查失败".to_owned());
    }
    apply_geometry(hwnd, widget);
    apply_fonts(hwnd, widget);
    Ok(())
}

fn place(hwnd: HWND, control_id: u32, x: i32, y: i32, w: i32, h: i32, scale: f32) {
    let control = unsafe { GetDlgItem(hwnd, window_id(control_id)) };
    if control == 0 {
        return;
    }
    unsafe {
        SetWindowPos(
            control,
            0,
            (x as f32 * scale).round() as i32,
            (y as f32 * scale).round() as i32,
            ((w as f32 * scale).round() as i32).max(1),
            ((h as f32 * scale).round() as i32).max(1),
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn apply_geometry(hwnd: HWND, widget: &Widget) {
    let scale = native::client_scale(hwnd, BASE);
    place(hwnd, ids::VIEW_HEADING, 24, 14, 840, 36, scale);
    place(hwnd, ids::ID_HINT, 24, 68, 360, 24, scale);
    place(hwnd, ids::TASK_LIST, 24, 98, 396, 510, scale);
    place(hwnd, ids::TITLE_LABEL, 444, 68, 430, 24, scale);
    place(hwnd, ids::TITLE_EDIT, 444, 96, 450, 34, scale);
    place(hwnd, ids::NOTES_LABEL, 444, 140, 420, 24, scale);
    place(hwnd, ids::NOTES_EDIT, 444, 168, 450, 152, scale);
    place(hwnd, ids::DATE_LABEL, 444, 328, 430, 23, scale);
    place(hwnd, ids::DATE_EDIT, 444, 354, 240, 34, scale);
    place(hwnd, ids::REMINDER_LABEL, 444, 400, 440, 24, scale);
    place(hwnd, ids::REMINDER_MINUTES_EDIT, 444, 428, 240, 34, scale);
    place(hwnd, ids::NEW_TASK, 444, 482, 104, 38, scale);
    place(hwnd, ids::SAVE_TASK, 558, 482, 104, 38, scale);
    place(hwnd, ids::TOGGLE_COMPLETED, 672, 482, 132, 38, scale);
    place(hwnd, ids::SOFT_DELETE, 814, 482, 96, 38, scale);
    place(hwnd, ids::TOGGLE_RECYCLE_BIN, 444, 532, 126, 38, scale);
    place(hwnd, ids::RESTORE_TASK, 580, 532, 96, 38, scale);
    place(hwnd, ids::RELOAD_TASK, 686, 532, 108, 38, scale);
    place(hwnd, ids::RECURRING_TASK, 804, 532, 106, 38, scale);
    place(hwnd, ids::SUBTASKS, 24, 618, 180, 38, scale);
    place(hwnd, ids::STATUS, 444, 582, 466, 62, scale);

    set_control_text(
        hwnd,
        ids::TOGGLE_RECYCLE_BIN,
        if widget.model.show_deleted {
            "返回待办"
        } else {
            "打开回收站"
        },
    );
    enable(hwnd, ids::SAVE_TASK, widget.model.storage_error.is_none());
    enable(
        hwnd,
        ids::SUBTASKS,
        widget.model.checklist_parent().is_some(),
    );
    enable(
        hwnd,
        ids::TOGGLE_COMPLETED,
        widget.model.draft_id.is_some() && !widget.model.show_deleted,
    );
    enable(
        hwnd,
        ids::SOFT_DELETE,
        widget.model.draft_id.is_some() && !widget.model.show_deleted,
    );
    enable(
        hwnd,
        ids::RESTORE_TASK,
        widget.model.draft_id.is_some() && widget.model.show_deleted,
    );
}

fn enable(hwnd: HWND, control_id: u32, enabled: bool) {
    let control = unsafe { GetDlgItem(hwnd, window_id(control_id)) };
    if control != 0 {
        unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                control,
                i32::from(enabled),
            )
        };
    }
}

fn apply_fonts(hwnd: HWND, widget: &mut Widget) {
    let scale = native::client_scale(hwnd, BASE);
    if widget
        .font_scale
        .is_some_and(|old| (old - scale).abs() < f32::EPSILON)
    {
        return;
    }
    let fonts = ControlFonts::new(scale);
    for id in [
        ids::TASK_LIST,
        ids::TITLE_EDIT,
        ids::NOTES_EDIT,
        ids::DATE_EDIT,
        ids::REMINDER_MINUTES_EDIT,
        ids::NEW_TASK,
        ids::SAVE_TASK,
        ids::TOGGLE_COMPLETED,
        ids::SOFT_DELETE,
        ids::TOGGLE_RECYCLE_BIN,
        ids::RESTORE_TASK,
        ids::RELOAD_TASK,
        ids::RECURRING_TASK,
        ids::SUBTASKS,
    ] {
        fonts.apply(unsafe { GetDlgItem(hwnd, window_id(id)) }, FontRole::Body);
    }
    for id in [ids::VIEW_HEADING] {
        fonts.apply(
            unsafe { GetDlgItem(hwnd, window_id(id)) },
            FontRole::Heading,
        );
    }
    for id in [
        ids::ID_HINT,
        ids::TITLE_LABEL,
        ids::NOTES_LABEL,
        ids::DATE_LABEL,
        ids::REMINDER_LABEL,
        ids::STATUS,
    ] {
        fonts.apply(
            unsafe { GetDlgItem(hwnd, window_id(id)) },
            FontRole::Caption,
        );
    }
    widget.fonts = Some(fonts);
    widget.font_scale = Some(scale);
}

fn render_list(hwnd: HWND, widget: &mut Widget, preserve_selection: bool) {
    let previous = if preserve_selection {
        widget.model.draft_id.clone()
    } else {
        None
    };
    widget.build_visible_rows();
    let list = unsafe { GetDlgItem(hwnd, window_id(ids::TASK_LIST)) };
    if list == 0 {
        return;
    }
    unsafe { SendMessageW(list, LB_RESETCONTENT, 0, 0) };
    let mut selected_index = None;
    for (index, task) in widget.visible_rows.iter().enumerate() {
        let mark = if task.deleted {
            "[回收站]"
        } else if task.completed {
            "[完成]"
        } else {
            "[待办]"
        };
        let date = task
            .fields
            .due_date
            .map_or_else(String::new, |date| format!(" {date}"));
        let line = wide(&format!(
            "{mark}{}{date}  {}",
            if date.is_empty() { "" } else { " · " },
            task.fields.title
        ));
        let row = unsafe { SendMessageW(list, LB_ADDSTRING, 0, line.as_ptr() as LPARAM) };
        if row != LB_ERR as LRESULT && row >= 0 {
            unsafe { SendMessageW(list, LB_SETITEMDATA, row as WPARAM, index as LPARAM) };
            if previous.as_deref() == Some(task.id.as_str()) {
                selected_index = Some(row as WPARAM);
            }
        }
    }
    if let Some(index) = selected_index {
        unsafe { SendMessageW(list, LB_SETCURSEL, index, 0) };
    }
}

fn render_editor(hwnd: HWND, widget: &mut Widget, task: Option<&Task>) {
    if let Some(task) = task {
        let reminder_text = current_reminder_text(task.fields.reminder_at_ms, utc_now_ms());
        set_control_text(hwnd, ids::TITLE_EDIT, &task.fields.title);
        set_control_text(hwnd, ids::NOTES_EDIT, &task.fields.notes);
        set_control_text(
            hwnd,
            ids::DATE_EDIT,
            &task
                .fields
                .due_date
                .map_or_else(String::new, |date| date.as_iso()),
        );
        set_control_text(hwnd, ids::REMINDER_MINUTES_EDIT, &reminder_text);
        set_control_text(
            hwnd,
            ids::TOGGLE_COMPLETED,
            if task.completed {
                "撤销完成"
            } else {
                "标记完成"
            },
        );
        widget.model.seed_task(task, reminder_text);
        widget.editor_original_reminder_ms = task.fields.reminder_at_ms;
    } else {
        widget.model.clear_draft();
        widget.editor_original_reminder_ms = None;
        set_control_text(hwnd, ids::TITLE_EDIT, "");
        set_control_text(hwnd, ids::NOTES_EDIT, "");
        set_control_text(
            hwnd,
            ids::DATE_EDIT,
            &widget.model.new_task_date().unwrap_or_default(),
        );
        set_control_text(hwnd, ids::REMINDER_MINUTES_EDIT, "");
        set_control_text(hwnd, ids::TOGGLE_COMPLETED, "标记完成");
    }
    set_control_text(hwnd, ids::STATUS, &widget.model.status);
    refresh_checklist_badge(hwnd, widget);
    apply_geometry(hwnd, widget);
}

fn refresh_checklist_badge(hwnd: HWND, widget: &mut Widget) {
    let parent = widget.model.checklist_parent();
    if let Some(label) = widget
        .checklist_badge
        .refresh(&widget.data_dir, &widget.store, parent)
    {
        set_control_text(hwnd, ids::SUBTASKS, label);
    }
}

fn render_notification(hwnd: HWND, widget: &mut Widget, batch: &ReminderBatch) {
    widget.model.status = reminder_status(batch);
    set_control_text(hwnd, ids::STATUS, &widget.model.status);
}

fn reminder_status(batch: &ReminderBatch) -> String {
    let titles: Vec<&str> = batch
        .items
        .iter()
        .take(4)
        .map(|item| item.title.as_str())
        .collect();
    let suffix = if batch.items.len() > titles.len() {
        format!("，另有 {} 项", batch.items.len() - titles.len())
    } else {
        String::new()
    };
    format!(
        "已领取 {} 条到期提醒：{}{}。打开待办即可查看。",
        batch.items.len(),
        titles.join("、"),
        suffix
    )
}

fn status(hwnd: HWND, widget: &mut Widget, text: impl Into<String>) {
    widget.model.status = text.into();
    set_control_text(hwnd, ids::STATUS, &widget.model.status);
}

fn current_task(widget: &Widget) -> Option<Task> {
    let id = widget.model.draft_id.as_deref()?;
    widget
        .visible_rows
        .iter()
        .find(|task| task.id == id)
        .cloned()
}

fn select_task(hwnd: HWND, widget: &mut Widget, index: usize) {
    let Some(task) = widget.visible_rows.get(index).cloned() else {
        return;
    };
    if widget.dirty(hwnd) {
        if let Some(selected) = widget
            .visible_rows
            .iter()
            .position(|row| Some(row.id.as_str()) == widget.model.draft_id.as_deref())
        {
            let list = unsafe { GetDlgItem(hwnd, window_id(ids::TASK_LIST)) };
            unsafe { SendMessageW(list, LB_SETCURSEL, selected, 0) };
        }
        status(
            hwnd,
            widget,
            "当前草稿尚未保存；保存或点击“重新加载”后再切换任务。草稿已保留。".to_owned(),
        );
        return;
    }
    render_editor(hwnd, widget, Some(&task));
    status(
        hwnd,
        widget,
        if task.deleted {
            "回收站任务已载入。"
        } else {
            "任务已载入。"
        },
    );
}

fn read_selected_index(hwnd: HWND) -> Option<usize> {
    let list = unsafe { GetDlgItem(hwnd, window_id(ids::TASK_LIST)) };
    if list == 0 {
        return None;
    }
    let selected = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
    if selected == LB_ERR as LRESULT || selected < 0 {
        return None;
    }
    let index = unsafe { SendMessageW(list, LB_GETITEMDATA, selected as WPARAM, 0) };
    (index >= 0 && (index as usize) < usize::MAX).then_some(index as usize)
}

fn refresh_today_date(hwnd: HWND, widget: &mut Widget, today: CivilDate) -> bool {
    let clean_new_task =
        widget.model.baseline.is_none() && widget.model.draft_id.is_none() && !widget.dirty(hwnd);
    if !widget.model.rollover_today(today) {
        return false;
    }

    // Keep the native editor untouched when it contains a selected row or a
    // dirty draft. Only an untouched, empty new-task editor follows the new
    // default date automatically.
    widget.view = widget.model.view;
    set_control_text(hwnd, ids::VIEW_HEADING, &widget.view.label());
    render_list(hwnd, widget, true);
    if clean_new_task {
        set_control_text(
            hwnd,
            ids::DATE_EDIT,
            &widget.model.new_task_date().unwrap_or_default(),
        );
    }
    apply_geometry(hwnd, widget);
    true
}

fn refresh_from_store(hwnd: HWND, widget: &mut Widget, force: bool) {
    let stamp = match file_stamp(&widget.data_dir.join("tasks-v1.json")) {
        Ok(stamp) => stamp,
        Err(error) => {
            widget.model.storage_error = Some(Error::Io);
            status(hwnd, widget, error);
            apply_geometry(hwnd, widget);
            return;
        }
    };
    if !force && widget.model.storage_error.is_none() && stamp == widget.model.stamp {
        return;
    }
    let draft_dirty = widget.dirty(hwnd);
    let draft_id = widget.model.draft_id.clone();
    let active = match widget.store.list(Query::All) {
        Ok(tasks) => tasks,
        Err(error) => {
            widget.model.storage_error = Some(error);
            widget.model.stamp = stamp;
            status(
                hwnd,
                widget,
                "待办文件无法读取；保留上次成功列表与当前草稿，原文件未更改。".to_owned(),
            );
            apply_geometry(hwnd, widget);
            return;
        }
    };
    let deleted = match widget.store.list(Query::Deleted) {
        Ok(tasks) => tasks,
        Err(error) => {
            widget.model.storage_error = Some(error);
            widget.model.stamp = stamp;
            status(
                hwnd,
                widget,
                "回收站数据无法读取；原文件保持不变。".to_owned(),
            );
            apply_geometry(hwnd, widget);
            return;
        }
    };
    widget.model.storage_error = None;
    widget.model.active = active;
    widget.model.deleted = deleted;
    widget.model.stamp = stamp;
    widget.model.next_reminder_ms = crate::model::next_reminder(&widget.model.active);
    widget.model.retry_claim_after_ms = 0;
    widget.build_visible_rows();
    render_list(hwnd, widget, true);
    if !draft_dirty {
        if let Some(task) = draft_id.as_deref().and_then(|id| {
            widget
                .visible_rows
                .iter()
                .find(|task| task.id == id)
                .cloned()
        }) {
            render_editor(hwnd, widget, Some(&task));
        } else if draft_id.is_some() {
            render_editor(hwnd, widget, None);
        }
    }
    apply_geometry(hwnd, widget);
}

fn on_timer(hwnd: HWND, widget: &mut Widget) {
    if let Ok(today) = local_today() {
        refresh_today_date(hwnd, widget, today);
    }
    refresh_from_store(hwnd, widget, false);
    refresh_checklist_badge(hwnd, widget);
    if widget.model.storage_error.is_some() {
        return;
    }
    let now = utc_now_ms();
    if now >= widget.model.retry_claim_after_ms {
        match harbor_task_series::reminders::pump(&widget.data_dir, now) {
            Ok(batch) if !batch.items.is_empty() => {
                render_notification(hwnd, widget, &batch);
                widget.model.retry_claim_after_ms = now.saturating_add(3000);
                refresh_from_store(hwnd, widget, true);
            }
            Ok(_) => {
                widget.model.retry_claim_after_ms = now.saturating_add(5000);
            }
            Err(error) => {
                widget.model.retry_claim_after_ms = now.saturating_add(5000);
                status(hwnd, widget, format!("提醒领取暂不可用：{error}"));
            }
        }
    }
}

fn self_check_hot_replacement(hwnd: HWND, widget: &mut Widget) -> Result<(), String> {
    let path = widget.data_dir.join("tasks-v1.json");
    let original = fs::read(&path).map_err(|_| "待办热替换自测无法读取基准数据".to_owned())?;
    let modified = fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .map_err(|_| "待办热替换自测无法读取基准时间戳".to_owned())?;
    let task = widget
        .visible_rows
        .first()
        .cloned()
        .ok_or_else(|| "待办热替换自测缺少基准任务".to_owned())?;
    render_editor(hwnd, widget, Some(&task));
    set_control_text(hwnd, ids::TITLE_EDIT, "保留中的本地草稿");
    let revision = widget.model.expected_revision;
    let original_stamp = file_stamp(&path)
        .map_err(|_| "待办热替换自测无法读取基准身份".to_owned())?
        .ok_or_else(|| "待办热替换自测缺少文件身份".to_owned())?;

    let mut variants = Vec::new();
    let mut future = original.clone();
    let version_one = b"\"version\":1";
    let version_two = b"\"version\":2";
    let version_index = future
        .windows(version_one.len())
        .position(|window| window == version_one)
        .ok_or_else(|| "待办热替换自测无法构造未来版本".to_owned())?;
    future.splice(
        version_index..version_index + version_one.len(),
        version_two.iter().copied(),
    );
    variants.push((future, Error::UnsupportedVersion));

    let mut corrupt = original.clone();
    let title = task.fields.title.as_bytes();
    let title_index = corrupt
        .windows(title.len())
        .position(|window| window == title)
        .ok_or_else(|| "待办热替换自测无法构造损坏记录".to_owned())?;
    corrupt[title_index] = b'\n';
    variants.push((corrupt, Error::CorruptStore));

    let temp = widget.data_dir.join("todo-widget-self-check.tmp");
    for (invalid, expected_error) in variants {
        if invalid.len() != original.len() {
            return Err("待办热替换自测数据长度未保持一致".to_owned());
        }
        fs::write(&temp, &invalid).map_err(|_| "待办热替换自测写入失败".to_owned())?;
        let times = fs::FileTimes::new().set_modified(modified);
        fs::OpenOptions::new()
            .write(true)
            .open(&temp)
            .and_then(|file| file.set_times(times))
            .map_err(|_| "待办热替换自测无法保持原修改时间".to_owned())?;
        fs::rename(&temp, &path).map_err(|_| "待办热替换自测原子替换失败".to_owned())?;
        let invalid_stamp = file_stamp(&path)
            .map_err(|_| "待办热替换自测无法读取替换身份".to_owned())?
            .ok_or_else(|| "待办热替换自测替换文件消失".to_owned())?;
        if !original_stamp.same_time_and_length_but_replaced(&invalid_stamp) {
            return Err("待办热替换自测未观察到仅文件身份变化".to_owned());
        }
        refresh_from_store(hwnd, widget, false);
        if widget.model.storage_error != Some(expected_error)
            || widget.model.active.first().map(|row| row.id.as_str()) != Some(task.id.as_str())
            || widget.model.expected_revision != revision
            || control_text(hwnd, ids::TITLE_EDIT) != "保留中的本地草稿"
            || unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(GetDlgItem(
                    hwnd,
                    window_id(ids::SAVE_TASK),
                ))
            } != 0
        {
            return Err("坏待办热替换未保留上次列表/草稿并禁用保存".to_owned());
        }
    }

    fs::write(&temp, &original).map_err(|_| "待办热替换自测恢复写入失败".to_owned())?;
    fs::OpenOptions::new()
        .write(true)
        .open(&temp)
        .and_then(|file| file.set_times(fs::FileTimes::new().set_modified(modified)))
        .map_err(|_| "待办热替换自测无法保持恢复时间戳".to_owned())?;
    fs::rename(&temp, &path).map_err(|_| "待办热替换自测恢复原子替换失败".to_owned())?;
    refresh_from_store(hwnd, widget, false);
    if widget.model.storage_error.is_some()
        || widget.model.active.first().map(|row| row.id.as_str()) != Some(task.id.as_str())
        || widget.model.expected_revision != revision
        || control_text(hwnd, ids::TITLE_EDIT) != "保留中的本地草稿"
        || unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(GetDlgItem(
                hwnd,
                window_id(ids::SAVE_TASK),
            ))
        } == 0
    {
        return Err("待办文件修复后未恢复写入且保留草稿".to_owned());
    }
    Ok(())
}

fn save_task(hwnd: HWND, widget: &mut Widget) {
    if let Some(error) = widget.model.storage_error {
        status(hwnd, widget, format!("待办存储当前只读：{error}"));
        return;
    }
    let title = control_text(hwnd, ids::TITLE_EDIT);
    let notes = control_text(hwnd, ids::NOTES_EDIT);
    let date = control_text(hwnd, ids::DATE_EDIT);
    let reminder = control_text(hwnd, ids::REMINDER_MINUTES_EDIT);
    let now = utc_now_ms();
    let fields = match fields_from_editor(
        title,
        notes,
        &date,
        &reminder,
        widget.editor_original_reminder_ms,
        &widget.model.baseline_reminder_text,
        now,
    ) {
        Ok(fields) => fields,
        Err(error) => {
            status(hwnd, widget, error);
            return;
        }
    };
    let result = if let Some(id) = widget.model.draft_id.as_deref() {
        widget
            .store
            .update(id, widget.model.expected_revision, fields)
    } else {
        widget.store.create(fields)
    };
    match result {
        Ok(task) => {
            widget.model.storage_error = None;
            status(
                hwnd,
                widget,
                "已保存。其他待办窗口会在下一次文件变更检查时同步。".to_owned(),
            );
            refresh_from_store(hwnd, widget, true);
            render_editor(hwnd, widget, Some(&task));
        }
        Err(Error::RevisionConflict { expected, actual }) => {
            status(
                hwnd,
                widget,
                format!("任务已由另一窗口更新：当前 revision 为 {actual}，草稿仍基于 revision {expected} 并已完整保留。点击“重新加载”取得最新内容。"),
            );
        }
        Err(error) => {
            status(
                hwnd,
                widget,
                format!("保存失败：{error}。编辑草稿仍已保留。"),
            );
        }
    }
    apply_geometry(hwnd, widget);
}

fn new_task(hwnd: HWND, widget: &mut Widget) {
    if widget.dirty(hwnd) {
        status(
            hwnd,
            widget,
            "当前草稿尚未保存；先保存或重新加载再新建。草稿已保留。".to_owned(),
        );
        return;
    }
    render_editor(hwnd, widget, None);
    status(
        hwnd,
        widget,
        "新建待办；今日与日期窗口已预填视图日期。".to_owned(),
    );
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(GetDlgItem(
            hwnd,
            window_id(ids::TITLE_EDIT),
        ))
    };
}

fn reload_task(hwnd: HWND, widget: &mut Widget) {
    if let Some(id) = widget.model.draft_id.clone() {
        let task = if widget.model.show_deleted {
            widget
                .store
                .list(Query::Deleted)
                .ok()
                .and_then(|tasks| tasks.into_iter().find(|task| task.id == id))
        } else {
            widget.store.get(&id).ok()
        };
        if let Some(task) = task {
            render_editor(hwnd, widget, Some(&task));
            status(hwnd, widget, "草稿已丢弃并载入最新 revision。".to_owned());
            return;
        }
    }
    render_editor(hwnd, widget, None);
    status(
        hwnd,
        widget,
        "编辑框已重新载入；未保存的新建草稿已清除。".to_owned(),
    );
}

fn toggle_completed(hwnd: HWND, widget: &mut Widget) {
    if widget.dirty(hwnd) {
        status(
            hwnd,
            widget,
            "请先保存或重新加载编辑草稿，再切换完成状态；当前文本保持不变。".to_owned(),
        );
        return;
    }
    let Some(task) = current_task(widget) else {
        status(hwnd, widget, "请先从列表选择一条待办。".to_owned());
        return;
    };
    match widget
        .store
        .set_completed(&task.id, task.revision, !task.completed)
    {
        Ok(updated) => {
            refresh_from_store(hwnd, widget, true);
            if let Some(next) = widget
                .visible_rows
                .iter()
                .find(|row| row.id == updated.id)
                .cloned()
            {
                render_editor(hwnd, widget, Some(&next));
            }
            status(
                hwnd,
                widget,
                if updated.completed {
                    "任务已标为完成。"
                } else {
                    "已撤销完成。"
                },
            );
        }
        Err(Error::RevisionConflict { expected, actual }) => {
            status(hwnd, widget, format!("任务已由其他窗口更新（revision {actual}，本窗口为 {expected}）；请重新加载后重试。"));
        }
        Err(error) => status(hwnd, widget, format!("更新完成状态失败：{error}")),
    }
}

fn delete_task(hwnd: HWND, widget: &mut Widget) {
    if widget.dirty(hwnd) {
        status(
            hwnd,
            widget,
            "当前草稿尚未保存；请先保存或重新加载，避免丢弃编辑。".to_owned(),
        );
        return;
    }
    let Some(task) = current_task(widget) else {
        status(hwnd, widget, "请先从列表选择一条待办。".to_owned());
        return;
    };
    match widget.store.delete(&task.id, task.revision) {
        Ok(_) => {
            widget.model.show_deleted = false;
            refresh_from_store(hwnd, widget, true);
            render_editor(hwnd, widget, None);
            status(
                hwnd,
                widget,
                "任务已移到回收站；可打开回收站恢复。".to_owned(),
            );
        }
        Err(Error::RevisionConflict { expected, actual }) => {
            status(hwnd, widget, format!("任务已由其他窗口更新（revision {actual}，本窗口为 {expected}）；请重新加载后再移除。"));
        }
        Err(error) => status(hwnd, widget, format!("移动到回收站失败：{error}")),
    }
}

fn restore_task(hwnd: HWND, widget: &mut Widget) {
    let Some(task) = current_task(widget) else {
        status(hwnd, widget, "请先从回收站选择一条待办。".to_owned());
        return;
    };
    if widget.dirty(hwnd) {
        status(
            hwnd,
            widget,
            "当前草稿尚未保存；先保存或重新加载后再恢复任务。".to_owned(),
        );
        return;
    }
    match widget.store.restore(&task.id, task.revision) {
        Ok(_) => {
            refresh_from_store(hwnd, widget, true);
            render_editor(hwnd, widget, None);
            status(hwnd, widget, "任务已恢复到待办列表。".to_owned());
        }
        Err(Error::RevisionConflict { expected, actual }) => {
            status(hwnd, widget, format!("回收站任务已由另一窗口更新（revision {actual}，本窗口为 {expected}）；请重新加载后再恢复。"));
        }
        Err(error) => status(hwnd, widget, format!("恢复任务失败：{error}")),
    }
}

fn toggle_recycle_bin(hwnd: HWND, widget: &mut Widget) {
    if widget.dirty(hwnd) {
        status(
            hwnd,
            widget,
            "当前草稿尚未保存；先保存或重新加载后再切换回收站。草稿已保留。".to_owned(),
        );
        return;
    }
    widget.model.show_deleted = !widget.model.show_deleted;
    widget.model.clear_draft();
    render_list(hwnd, widget, false);
    render_editor(hwnd, widget, None);
    status(
        hwnd,
        widget,
        if widget.model.show_deleted {
            "回收站：选择任务后可恢复。"
        } else {
            "已返回待办列表。"
        },
    );
}

fn save_layout(hwnd: HWND, widget: &mut Widget, next: Prefs) {
    let Some(layout) = widget.layout.as_mut() else {
        status(hwnd, widget, "组件锁定/缩放设置只读。".to_owned());
        return;
    };
    let scale_changed = next.scale != widget.prefs.scale;
    let old_origin = scale_changed.then(|| window_origin(hwnd)).flatten();
    match layout.save(next) {
        Ok(()) => {
            widget.prefs = next;
            native::sync_menu(hwnd, widget.prefs, true);
            if scale_changed {
                apply_scale(hwnd, widget, None, unsafe { GetDpiForWindow(hwnd) });
                apply_geometry(hwnd, widget);
                apply_fonts(hwnd, widget);
            }
            let moved_by_clamp = old_origin
                .zip(window_origin(hwnd))
                .is_some_and(|(old, new)| old != new);
            let position_result = if moved_by_clamp {
                window_origin(hwnd)
                    .map(|point| persist_window_position(widget, point))
                    .unwrap_or_else(|| Err("读取待办窗口位置失败".to_owned()))
            } else {
                Ok(())
            };
            status(
                hwnd,
                widget,
                (if position_result.is_ok() {
                    "组件缩放/锁定设置已保存。"
                } else {
                    "组件缩放/锁定设置已保存；窗口位置记录暂不可用。"
                })
                .to_owned(),
            );
        }
        Err(_) => {
            widget.layout = None;
            native::sync_menu(hwnd, widget.prefs, false);
            status(
                hwnd,
                widget,
                "组件缩放/锁定设置无法保存；待办仍可继续使用。".to_owned(),
            );
        }
    }
}

fn locked_move_result(
    prefs: Prefs,
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if prefs.locked {
        unsafe { native::locked_move(hwnd, message, wparam, lparam) }
    } else {
        None
    }
}

fn apply_scale(hwnd: HWND, widget: &mut Widget, anchor: Option<(i32, i32)>, dpi: u32) {
    if let Err(error) = native::rescale(hwnd, BASE, widget.prefs, anchor, dpi.max(48)) {
        widget.model.status = format!("调整组件缩放失败：{error}");
        set_control_text(hwnd, ids::STATUS, &widget.model.status);
    }
}

fn set_initial_fonts(widget: &mut Widget, hwnd: HWND) {
    apply_fonts(hwnd, widget);
}

fn layout_commands(hwnd: HWND, widget: &mut Widget, command_id: u32) -> bool {
    if command_id == native::LOCK {
        let Some(next) = native::choice(widget.prefs, command_id) else {
            return false;
        };
        save_layout(hwnd, widget, next);
        true
    } else if let Some(next) = native::choice(widget.prefs, command_id) {
        save_layout(hwnd, widget, next);
        true
    } else {
        false
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    #[cfg(feature = "d08-style-adapter")]
    if let Some(result) =
        harbor_widget_style::native::runtime::dispatch(hwnd, message, wparam, lparam)
    {
        return result;
    }
    let prefs = WIDGET
        .try_with(|slot| {
            slot.try_borrow()
                .ok()
                .and_then(|state| state.as_ref().map(|widget| widget.prefs))
        })
        .ok()
        .flatten()
        .unwrap_or_default();
    if let Some(result) = locked_move_result(prefs, hwnd, message, wparam, lparam) {
        return result;
    }
    let handled = WIDGET.try_with(|slot| {
        let Ok(mut state) = slot.try_borrow_mut() else {
            return None;
        };
        let widget = state.as_mut()?;
        match message {
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                Some(control_color(wparam as HDC, lparam as HWND))
            }
            WM_CREATE => {
                let menu = match native::menu() {
                    Ok(menu) => menu,
                    Err(_) => return Some(-1),
                };
                unsafe { SetMenu(hwnd, menu) };
                native::sync_menu(hwnd, widget.prefs, widget.layout.is_some());
                if create_controls(hwnd, widget).is_err() {
                    return Some(-1);
                }
                Some(0)
            }
            WM_SIZE => {
                apply_geometry(hwnd, widget);
                set_initial_fonts(widget, hwnd);
                Some(0)
            }
            WM_MOVING => {
                widget.user_dragged = true;
                None
            }
            WM_EXITSIZEMOVE => {
                let user_dragged = std::mem::take(&mut widget.user_dragged);
                if user_dragged && !widget.prefs.locked {
                    if save_window_position(hwnd, widget).is_err() {
                        status(
                            hwnd,
                            widget,
                            "窗口位置记录失败；当前编辑不受影响。".to_owned(),
                        );
                    }
                }
                None
            }
            WM_TIMER if wparam == TIMER_ID => {
                on_timer(hwnd, widget);
                Some(0)
            }
            WM_TIMECHANGE | WM_POWERBROADCAST => {
                if let Ok(today) = local_today() {
                    refresh_today_date(hwnd, widget, today);
                }
                widget.model.retry_claim_after_ms = 0;
                on_timer(hwnd, widget);
                Some(0)
            }
            WM_APP_REFRESH => {
                refresh_from_store(hwnd, widget, true);
                Some(0)
            }
            WM_COMMAND => {
                let command_id = (wparam & 0xffff) as u32;
                let notification = ((wparam >> 16) & 0xffff) as u32;
                if command_id == native::LOCK
                    || (command_id >= native::SCALE_FIRST && command_id < native::SCALE_FIRST + 5)
                {
                    layout_commands(hwnd, widget, command_id);
                    return Some(0);
                }
                match (command_id, notification) {
                    (id, LBN_SELCHANGE) if id == ids::TASK_LIST => {
                        if let Some(index) = read_selected_index(hwnd) {
                            select_task(hwnd, widget, index);
                        }
                    }
                    (id, BN_CLICKED) if id == ids::NEW_TASK => new_task(hwnd, widget),
                    (id, BN_CLICKED) if id == ids::SAVE_TASK => save_task(hwnd, widget),
                    (id, BN_CLICKED) if id == ids::TOGGLE_COMPLETED => {
                        toggle_completed(hwnd, widget)
                    }
                    (id, BN_CLICKED) if id == ids::SOFT_DELETE => delete_task(hwnd, widget),
                    (id, BN_CLICKED) if id == ids::TOGGLE_RECYCLE_BIN => {
                        toggle_recycle_bin(hwnd, widget)
                    }
                    (id, BN_CLICKED) if id == ids::RESTORE_TASK => restore_task(hwnd, widget),
                    (id, BN_CLICKED) if id == ids::RELOAD_TASK => reload_task(hwnd, widget),
                    (id, BN_CLICKED) if id == ids::RECURRING_TASK => open_recurring(hwnd, widget),
                    (id, BN_CLICKED) if id == ids::SUBTASKS => open_subtasks(hwnd, widget),
                    _ => {}
                }
                Some(0)
            }
            WM_DPICHANGED => {
                if lparam != 0 {
                    let rect = unsafe { &*(lparam as *const RECT) };
                    let anchor = Some((rect.left, rect.top));
                    apply_scale(hwnd, widget, anchor, (wparam as u32 & 0xffff).max(48));
                }
                Some(0)
            }
            WM_DESTROY => {
                unsafe { KillTimer(hwnd, TIMER_ID) };
                widget.fonts.take();
                if !widget.self_check {
                    unsafe { PostQuitMessage(0) };
                }
                Some(0)
            }
            _ => None,
        }
    });
    match handled {
        Ok(Some(result)) => result,
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn register_class(class_name: &str) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_w = wide(class_name);
    let mut descriptor: WNDCLASSEXW = unsafe { zeroed() };
    descriptor.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
    descriptor.style = CLASS_STYLE;
    descriptor.lpfnWndProc = Some(window_proc);
    descriptor.hInstance = instance;
    descriptor.hCursor = unsafe { LoadCursorW(0, IDC_ARROW) };
    descriptor.hbrBackground = unsafe { GetSysColorBrush(COLOR_WINDOW) };
    descriptor.lpszClassName = class_w.as_ptr();
    if unsafe { RegisterClassExW(&descriptor) } != 0
        || std::io::Error::last_os_error().raw_os_error() == Some(1410)
    {
        Ok(())
    } else {
        Err("注册待办窗口类失败".to_owned())
    }
}

fn run_window(view: View, store: Store, data_dir: PathBuf) -> Result<(), String> {
    let instance_lock = view.instance_lock();
    let _instance = match acquire(&data_dir, &instance_lock, view.class())
        .map_err(|_| "待办窗口单实例初始化失败".to_owned())?
    {
        Instance::Existing => return Ok(()),
        owner @ Instance::Owner(_) => owner,
    };
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    register_class(view.class())?;
    let widget = Widget::open(view, store, data_dir.clone());
    let prefs = widget.prefs;
    let style = WS_OVERLAPPEDWINDOW;
    let ex_style = 0;
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let saved_position = widget.position.as_ref().and_then(PositionStore::get);
    let area = native::work_area(saved_position)?;
    let placement = native::placement(BASE, prefs, dpi, style, ex_style, area, saved_position, 24)?;
    WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
    let class = wide(view.class());
    let title = wide(&format!("{TITLE} · {}", view.label()));
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class.as_ptr(),
            title.as_ptr(),
            style,
            placement.left,
            placement.top,
            placement.right - placement.left,
            placement.bottom - placement.top,
            0,
            0,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd == 0 {
        WIDGET.with(|slot| slot.borrow_mut().take());
        return Err("创建待办原生窗口失败".to_owned());
    }
    let actual_dpi = unsafe { GetDpiForWindow(hwnd) };
    if actual_dpi != 0 && actual_dpi != dpi {
        let _ = WIDGET.try_with(|slot| {
            if let Ok(mut state) = slot.try_borrow_mut() {
                if let Some(widget) = state.as_mut() {
                    apply_scale(
                        hwnd,
                        widget,
                        Some((placement.left, placement.top)),
                        actual_dpi,
                    );
                }
            }
        });
    }
    #[cfg(feature = "d08-style-adapter")]
    if let Err(e) = attach_style(hwnd, view, &data_dir, prefs) {
        unsafe {
            DestroyWindow(hwnd);
        }
        WIDGET.with(|slot| slot.borrow_mut().take());
        return Err(e);
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
    }
    let mut message: MSG = unsafe { zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, 0, 0, 0) };
        if result == -1 {
            WIDGET.with(|slot| slot.borrow_mut().take());
            return Err("待办窗口消息循环失败".to_owned());
        }
        if result == 0 {
            break;
        }
        if crate::keyboard::handle(hwnd, &message) {
            continue;
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    WIDGET.with(|slot| slot.borrow_mut().take());
    Ok(())
}

pub(crate) fn run(view: View, store: Store, data_dir: PathBuf) -> Result<(), String> {
    run_window(view, store, data_dir)
}

#[cfg(feature = "d08-style-adapter")]
fn attach_style(hwnd: HWND, view: View, directory: &Path, prefs: Prefs) -> Result<(), String> {
    use harbor_widget_style::{
        native::runtime::{attach, Consumer, PaintMode},
        runtime::{Identity, Seed},
        Appearance, Kind as StyleKind,
    };
    let (kind, key) = match view {
        View::All => (StyleKind::TodoAll, "all".to_owned()),
        View::Today(_) => (StyleKind::TodoToday, "today".to_owned()),
        View::Date(d) => (StyleKind::TodoDate, format!("date-{}", d.as_iso())),
    };
    let identity = Identity::new(directory, kind, &key)?;
    attach(
        hwnd,
        identity,
        Seed {
            layout: prefs,
            appearance: Appearance::default(),
        },
        Consumer {
            layout: apply_adapter_layout,
            paint: PaintMode::Background,
        },
    )
}

#[cfg(feature = "d08-style-adapter")]
fn apply_adapter_layout(hwnd: HWND, prefs: Prefs) -> Result<(), String> {
    // Take the state out of TLS before USER32, just as the adapter requires.
    let mut widget = WIDGET
        .with(|s| s.borrow_mut().take())
        .ok_or("待办窗口已经关闭")?;
    widget.prefs = prefs;
    let result = native::rescale(
        hwnd,
        BASE,
        prefs,
        None,
        unsafe { GetDpiForWindow(hwnd) }.max(48),
    );
    if result.is_ok() {
        apply_geometry(hwnd, &mut widget);
        apply_fonts(hwnd, &mut widget);
    }
    WIDGET.with(|s| *s.borrow_mut() = Some(widget));
    result
}

fn self_check_today_rollover(hwnd: HWND, widget: &mut Widget) -> Result<(), String> {
    let initial = match widget.model.view {
        View::Today(date) => date,
        View::All | View::Date(_) => return Ok(()),
    };
    let date_a: CivilDate = "2024-02-28"
        .parse()
        .map_err(|_| "待办跨日自测起始日期无效".to_owned())?;
    let date_b =
        crate::model::next_date(date_a).ok_or_else(|| "待办跨日自测无法计算下一日".to_owned())?;
    let task = widget
        .model
        .active
        .first()
        .cloned()
        .ok_or_else(|| "待办跨日自测缺少基准任务".to_owned())?;

    let _ = refresh_today_date(hwnd, widget, date_a);
    render_editor(hwnd, widget, Some(&task));
    set_control_text(hwnd, ids::TITLE_EDIT, "跨日后保留的未保存草稿");
    let revision = widget.model.expected_revision;
    if !refresh_today_date(hwnd, widget, date_b)
        || widget.view != View::Today(date_b)
        || widget.model.expected_revision != revision
        || widget.model.draft_id.as_deref() != Some(task.id.as_str())
        || control_text(hwnd, ids::TITLE_EDIT) != "跨日后保留的未保存草稿"
        || control_text(hwnd, ids::DATE_EDIT)
            != task
                .fields
                .due_date
                .map_or_else(String::new, |date| date.as_iso())
    {
        return Err("今日视图跨日后未保留草稿/revision/日期字段".to_owned());
    }

    render_editor(hwnd, widget, None);
    if widget.model.new_task_date().as_deref() != Some("2024-02-29")
        || control_text(hwnd, ids::DATE_EDIT) != "2024-02-29"
    {
        return Err("今日视图跨日后新建默认日期未更新".to_owned());
    }
    let actual = local_today()?;
    let _ = refresh_today_date(hwnd, widget, initial);
    let _ = refresh_today_date(hwnd, widget, actual);
    Ok(())
}

fn self_check_view(view: View, base: &std::path::Path) -> Result<(), String> {
    let store = Store::open(base.join("profile"))
        .map_err(|error| format!("隔离待办测试仓库初始化失败：{error}"))?;
    if view == View::All
        && store
            .list(Query::All)
            .map_err(|e| e.to_string())?
            .is_empty()
    {
        let date = "2026-12-11"
            .parse::<CivilDate>()
            .map_err(|_| "待办热替换自测日期无效".to_owned())?;
        store
            .create(
                harbor_todo_core::TaskFields::new(
                    "热替换基准任务",
                    "native self-check",
                    Some(date),
                    None,
                )
                .map_err(|e| e.to_string())?,
            )
            .map_err(|e| format!("待办热替换自测无法创建基准任务：{e}"))?;
    }
    let data_dir = base.join("profile");
    register_class(view.class())?;
    let widget = Widget::for_self_check(view, store, data_dir);
    WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
    let class = wide(view.class());
    let title = wide("HarborDesk · 待办自动检查");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            920,
            700,
            0,
            0,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd == 0 {
        WIDGET.with(|slot| slot.borrow_mut().take());
        return Err("待办隐藏窗口控件创建失败".to_owned());
    }
    let missing: Vec<u32> = ids::ALL
        .iter()
        .copied()
        .filter(|id| unsafe { GetDlgItem(hwnd, window_id(*id)) } == 0)
        .collect();
    if missing.is_empty() {
        check_recurring_button_command(hwnd, view)?;
        WIDGET.with(|slot| {
            let mut state = slot
                .try_borrow_mut()
                .map_err(|_| "待办布局自测窗口状态不可用".to_owned())?;
            let widget = state
                .as_mut()
                .ok_or_else(|| "待办布局自测窗口状态已关闭".to_owned())?;
            if view == View::All {
                self_check_hot_replacement(hwnd, widget)?;
            }
            if matches!(view, View::Today(_)) {
                self_check_today_rollover(hwnd, widget)?;
            }
            check_layout_scales(hwnd, widget)
        })?;
    }
    unsafe { DestroyWindow(hwnd) };
    WIDGET.with(|slot| slot.borrow_mut().take());
    if !missing.is_empty() {
        return Err(format!("待办窗口遗漏自动化控件：{missing:?}"));
    }
    Ok(())
}

fn check_layout_scales(hwnd: HWND, widget: &mut Widget) -> Result<(), String> {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let area = native::work_area(None)?;
    let style = WS_OVERLAPPEDWINDOW;
    for scale in [75_u16, 100, 125, 150, 200] {
        let prefs = Prefs {
            locked: false,
            scale,
        };
        let rect = native::placement(BASE, prefs, dpi, style, 0, area, None, 24)?;
        if unsafe {
            SetWindowPos(
                hwnd,
                0,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        } == 0
        {
            return Err(format!("待办 {scale}% 布局自测无法调整窗口"));
        }
        apply_geometry(hwnd, widget);
        apply_fonts(hwnd, widget);
        check_controls_fit(hwnd, scale)?;
    }
    Ok(())
}

fn check_controls_fit(hwnd: HWND, scale: u16) -> Result<(), String> {
    let mut client: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
        return Err(format!("读取待办 {scale}% 客户区失败"));
    }
    for &id in ids::ALL {
        let child = unsafe { GetDlgItem(hwnd, window_id(id)) };
        if child == 0 {
            return Err(format!("待办 {scale}% 控件缺失：{id:#x}"));
        }
        let mut rect: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(child, &mut rect) } == 0 {
            return Err(format!("读取待办 {scale}% 控件位置失败：{id:#x}"));
        }
        let mut top_left = POINT {
            x: rect.left,
            y: rect.top,
        };
        let mut bottom_right = POINT {
            x: rect.right,
            y: rect.bottom,
        };
        if unsafe { ScreenToClient(hwnd, &mut top_left) } == 0
            || unsafe { ScreenToClient(hwnd, &mut bottom_right) } == 0
            || top_left.x < client.left
            || top_left.y < client.top
            || bottom_right.x > client.right
            || bottom_right.y > client.bottom
        {
            return Err(format!("待办 {scale}% 控件超出客户区：{id:#x}"));
        }
    }
    Ok(())
}

fn check_recurring_button_command(hwnd: HWND, view: View) -> Result<(), String> {
    if unsafe { GetDlgItem(hwnd, window_id(ids::RECURRING_TASK)) } == 0 {
        return Err("重复待办按钮控件缺失".to_owned());
    }
    let command = crate::recurring_command(PathBuf::from("harbordesk-self-check.exe"), view);
    let actual: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let expected: Vec<String> = match view {
        View::All => vec!["--recurring".to_owned()],
        View::Today(date) | View::Date(date) => {
            vec!["--recurring-date".to_owned(), date.as_iso()]
        }
    };
    if actual != expected {
        return Err(format!("重复待办按钮命令参数错误：{actual:?}"));
    }
    Ok(())
}

fn self_check_position_restore(root: &std::path::Path) -> Result<(), String> {
    let date_a: CivilDate = "2026-12-11".parse().unwrap();
    let date_b: CivilDate = "2026-12-12".parse().unwrap();
    let views = [
        (View::All, (41, 53)),
        (View::Today(date_a), (67, 79)),
        (View::Date(date_a), (83, 97)),
        (View::Date(date_b), (109, 127)),
    ];
    for &(view, point) in &views {
        let mut position = PositionStore::open_in(&view_private_directory(root, view))
            .map_err(|_| "待办测试位置存储打开失败".to_owned())?;
        position.save(point)?;
    }
    for &(view, point) in &views {
        let position = PositionStore::open_in(&view_private_directory(root, view))
            .map_err(|_| "待办测试位置存储重开失败".to_owned())?;
        if position.get() != Some(point) {
            return Err("待办各视图窗口位置重开恢复失败".to_owned());
        }
    }
    let prefs = Prefs::default();
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let area = native::work_area(None)?;
    for &(view, _) in &views {
        let position = PositionStore::open_in(&view_private_directory(root, view))
            .map_err(|_| "待办测试位置存储无法再次打开".to_owned())?;
        let restored = position
            .get()
            .ok_or_else(|| "待办测试锚点丢失".to_owned())?;
        let rect = native::placement(
            BASE,
            prefs,
            dpi,
            WS_OVERLAPPEDWINDOW,
            0,
            area,
            Some(restored),
            24,
        )?;
        if rect.left < area.left
            || rect.top < area.top
            || rect.right > area.right
            || rect.bottom > area.bottom
        {
            return Err("待办恢复位置没有夹回当前显示器工作区".to_owned());
        }
    }
    Ok(())
}

pub(crate) fn self_check() -> Result<(), String> {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let root =
        std::env::temp_dir().join(format!("harbor-todo-widget-check-{}", std::process::id()));
    fs::create_dir_all(&root).map_err(|_| "待办隔离检查目录创建失败".to_owned())?;
    let result = (|| {
        let today = local_today()?;
        self_check_view(View::All, &root)?;
        self_check_view(View::Today(today), &root)?;
        self_check_view(View::Date(today), &root)?;
        self_check_position_restore(&root.join("positions"))?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&root);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlocked_windows_allow_move_and_locked_windows_block_it() {
        let move_command = WM_SYSCOMMAND;
        let move_action = SC_MOVE as WPARAM;
        assert_eq!(
            locked_move_result(
                Prefs {
                    locked: false,
                    scale: 100,
                },
                0,
                move_command,
                move_action,
                0,
            ),
            None
        );
        assert_eq!(
            locked_move_result(
                Prefs {
                    locked: true,
                    scale: 100,
                },
                0,
                move_command,
                move_action,
                0,
            ),
            Some(0)
        );
    }

    #[test]
    fn every_todo_view_uses_its_public_layout_kind_and_each_date_gets_a_private_dir() {
        let date_a: CivilDate = "2026-12-11".parse().unwrap();
        let date_b: CivilDate = "2026-12-12".parse().unwrap();
        assert_eq!(layout_kind(View::All), Kind::TodoAll);
        assert_eq!(layout_kind(View::Today(date_a)), Kind::TodoToday);
        assert_eq!(layout_kind(View::Date(date_a)), Kind::TodoDate);
        assert_eq!(
            view_private_directory(Path::new("profile"), View::Date(date_a)),
            Path::new("profile")
                .join("WidgetLayout")
                .join("TodoDate-2026-12-11")
        );
        assert_ne!(
            view_private_directory(Path::new("profile"), View::Date(date_a)),
            view_private_directory(Path::new("profile"), View::Date(date_b))
        );
    }

    #[test]
    fn control_color_uses_theme_window_background_and_disabled_system_text_color() {
        assert_eq!(system_text_color(true), COLOR_WINDOWTEXT);
        assert_eq!(system_text_color(false), COLOR_GRAYTEXT);
    }
}
