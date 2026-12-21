//! Accessible native editor for the profile-local first-level subtask sidecar.

#[cfg(test)]
#[path = "win32/test_thread.rs"]
mod g2_test_thread;
use crate::{
    control_ids as ids,
    model::{self, EditorModel, ParentInfo},
};
use harbor_todo_core::{Store, SubtaskStore, TaskFields};
use harbor_widget_layout::{
    instance::{acquire, Instance},
    native::{self, ControlFonts, FontRole},
    Kind, PositionStore, Prefs, Store as LayoutStore,
};
use std::{
    cell::RefCell,
    mem::zeroed,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        GetSysColor, GetSysColorBrush, InvalidateRect, SetBkMode, SetTextColor, UpdateWindow,
        COLOR_WINDOW, COLOR_WINDOWTEXT, HDC, TRANSPARENT,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{
            GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.Subtasks.v1";
const TITLE: &str = "HarborDesk · 子任务";
const BASE: [i32; 2] = [720, 600];
const TIMER_ID: usize = 1;
const REFRESH_MS: u32 = 2_000;
const WM_SETTEXT: u32 = 0x000C;
const LBN_SELCHANGE: u32 = 1;
const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const LB_GETCOUNT: u32 = 0x018B;
const BN_CLICKED: u32 = 0;
const WM_SETTINGCHANGE: u32 = 0x001A;
const SPI_SETWORKAREA: usize = 0x002F;
const SS_LEFT: u32 = 0x0000;
const SS_NOPREFIX: u32 = 0x0080;
const BS_PUSHBUTTON: u32 = 0x0000;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const LBS_NOTIFY: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
}

struct Widget {
    style_identity: Option<harbor_widget_style::runtime::Identity>,
    store: Store,
    subtasks: SubtaskStore,
    model: EditorModel,
    layout: Option<LayoutStore>,
    position: Option<PositionStore>,
    prefs: Prefs,
    notice: String,
    fonts: Option<ControlFonts>,
    font_scale: Option<f32>,
    move_origin: Option<(i32, i32)>,
    post_quit: bool,
}

impl Widget {
    fn open(store: Store, parent: ParentInfo, data_dir: &Path) -> Result<Self, String> {
        let parent_id = parent.id.clone();
        let subtasks = store.subtasks();
        let mut notice = String::new();
        let model = match subtasks.list(&parent_id) {
            Ok(rows) => EditorModel::new(parent, rows),
            Err(error) => {
                let text = error.to_string();
                notice = format!("子任务配置只读：{text}");
                EditorModel::with_storage_error(parent, text)
            }
        };

        let layout = match LayoutStore::open(Kind::Subtasks) {
            Ok(layout) => Some(layout),
            Err(error) => {
                append_notice(&mut notice, format!("组件锁定/缩放设置只读：{error}"));
                None
            }
        };
        let prefs = layout
            .as_ref()
            .map(|value| value.prefs())
            .unwrap_or_default();
        let position_dir = data_dir.join("Subtasks");
        let position = match PositionStore::open_in(&position_dir) {
            Ok(position) => Some(position),
            Err(error) => {
                append_notice(&mut notice, format!("窗口位置设置只读：{error}"));
                None
            }
        };
        Ok(Self {
            style_identity: Some(harbor_widget_style::runtime::Identity::new(
                data_dir,
                harbor_widget_style::Kind::Subtasks,
                &parent_id,
            )?),
            store,
            subtasks,
            model,
            layout,
            position,
            prefs,
            notice,
            fonts: None,
            font_scale: None,
            move_origin: None,
            post_quit: true,
        })
    }

    fn for_self_check(store: Store, parent: ParentInfo) -> Self {
        let subtasks = store.subtasks();
        let model = EditorModel::new(parent, Vec::new());
        Self {
            style_identity: None,
            store,
            subtasks,
            model,
            layout: None,
            position: None,
            prefs: Prefs::default(),
            notice: String::new(),
            fonts: None,
            font_scale: None,
            move_origin: None,
            post_quit: false,
        }
    }
}

fn append_notice(target: &mut String, text: String) {
    if !target.is_empty() {
        target.push_str("　·　");
    }
    target.push_str(&text);
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WIDGET.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn id(value: u32) -> i32 {
    value as i32
}

fn window_origin(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rect: RECT = unsafe { zeroed() };
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some((rect.left, rect.top))
}

fn control(hwnd: HWND, control_id: u32) -> HWND {
    unsafe { GetDlgItem(hwnd, id(control_id)) }
}

fn set_text(hwnd: HWND, control_id: u32, value: &str) {
    let child = control(hwnd, control_id);
    if child != 0 {
        let value = wide(value);
        unsafe { SendMessageW(child, WM_SETTEXT, 0, value.as_ptr() as LPARAM) };
    }
}

fn control_text(hwnd: HWND, control_id: u32) -> String {
    let child = control(hwnd, control_id);
    if child == 0 {
        return String::new();
    }
    let length = unsafe { GetWindowTextLengthW(child) }.max(0) as usize;
    let mut buffer = vec![0u16; length.saturating_add(1).min(20_000)];
    let copied = unsafe { GetWindowTextW(child, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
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
    let child = unsafe {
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
            null_mut(),
        )
    };
    if child == 0 {
        Err(format!(
            "创建子任务原生控件 {control_id:#x} 失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(child)
    }
}

fn add_static(parent: HWND, caption: &str, control_id: u32, style: u32) -> Result<HWND, String> {
    create_control(parent, "STATIC", caption, control_id, style, 0)
}

fn add_button(
    parent: HWND,
    caption: &str,
    control_id: u32,
    button_style: u32,
) -> Result<HWND, String> {
    create_control(
        parent,
        "BUTTON",
        caption,
        control_id,
        button_style | WS_TABSTOP,
        0,
    )
}

fn add_edit(parent: HWND, caption: &str, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "EDIT",
        caption,
        control_id,
        ES_AUTOHSCROLL as u32 | WS_BORDER | WS_TABSTOP,
        WS_EX_CLIENTEDGE,
    )
}

fn add_list(parent: HWND, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "LISTBOX",
        "",
        control_id,
        LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | WS_BORDER | WS_TABSTOP | WS_VSCROLL,
        WS_EX_CLIENTEDGE,
    )
}

fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

fn place(hwnd: HWND, control_id: u32, x: i32, y: i32, width: i32, height: i32, scale: f32) {
    let child = control(hwnd, control_id);
    if child == 0 {
        return;
    }
    unsafe {
        SetWindowPos(
            child,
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
    place(hwnd, ids::TITLE, 24, 18, 672, 34, scale);
    place(hwnd, ids::LIST, 24, 66, 444, 405, scale);
    place(hwnd, ids::EDIT, 492, 66, 204, 34, scale);
    place(hwnd, ids::NEW_DRAFT, 492, 116, 204, 34, scale);
    place(hwnd, ids::SAVE, 492, 158, 204, 34, scale);
    place(hwnd, ids::TOGGLE, 492, 200, 204, 34, scale);
    place(hwnd, ids::REMOVE, 492, 242, 204, 34, scale);
    place(hwnd, ids::RELOAD, 492, 284, 204, 34, scale);
    place(hwnd, ids::STATUS, 24, 488, 672, 54, scale);
    place(hwnd, ids::HINT, 24, 552, 672, 26, scale);
}

fn rebuild_fonts(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    let same = with_widget(|widget| {
        widget
            .font_scale
            .is_some_and(|old| (old - scale).abs() < f32::EPSILON)
    })
    .unwrap_or(false);
    if same {
        return;
    }
    let fonts = ControlFonts::new(scale);
    for control_id in ids::ALL {
        let role = match control_id {
            ids::TITLE => FontRole::Heading,
            ids::STATUS | ids::HINT => FontRole::Caption,
            ids::LIST => FontRole::Body,
            _ => FontRole::Body,
        };
        fonts.apply(control(hwnd, control_id), role);
    }
    let previous = with_widget(|widget| {
        widget.font_scale = Some(scale);
        widget.fonts.replace(fonts)
    })
    .flatten();
    drop(previous);
}

fn row_text(row: &harbor_todo_core::Subtask) -> String {
    format!("{} {}", if row.completed { "✓" } else { "□" }, row.title)
}

fn render(hwnd: HWND, sync_edit: bool) {
    let Some((rows, selected, title, status, writable, notice, draft)) = with_widget(|widget| {
        let status = if let Some(error) = &widget.model.storage_error {
            format!("子任务配置只读：{error}")
        } else if widget.model.parent.deleted {
            widget.model.read_only_reason()
        } else {
            format!("共 {} 个子任务。", widget.model.rows.len())
        };
        (
            widget.model.rows.clone(),
            widget.model.selected,
            if widget.model.parent.deleted {
                format!(
                    "子任务：{}（父任务在回收站，只读）",
                    widget.model.parent.title
                )
            } else {
                format!("子任务：{}", widget.model.parent.title)
            },
            status,
            widget.model.writable(),
            widget.notice.clone(),
            widget.model.draft.clone(),
        )
    }) else {
        return;
    };

    set_text(hwnd, ids::TITLE, &title);
    let list = control(hwnd, ids::LIST);
    if list != 0 {
        unsafe {
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            for row in &rows {
                let value = wide(&row_text(row));
                SendMessageW(list, LB_ADDSTRING, 0, value.as_ptr() as LPARAM);
            }
            if let Some(index) = selected.filter(|index| *index < rows.len()) {
                SendMessageW(list, LB_SETCURSEL, index, 0);
            }
        }
    }
    if sync_edit {
        set_text(hwnd, ids::EDIT, &draft);
    }
    let full_status = if notice.is_empty() {
        status
    } else {
        format!("{status}　·　{notice}")
    };
    set_text(hwnd, ids::STATUS, &full_status);
    set_text(
        hwnd,
        ids::HINT,
        "Tab/Shift+Tab 移动焦点；Ctrl+N 新建；Enter 保存；Space 切换；Delete 移除；Esc 取消草稿或关闭。",
    );

    unsafe {
        EnableWindow(control(hwnd, ids::EDIT), writable as i32);
        EnableWindow(control(hwnd, ids::NEW_DRAFT), writable as i32);
        EnableWindow(control(hwnd, ids::SAVE), writable as i32);
        EnableWindow(
            control(hwnd, ids::TOGGLE),
            (writable && selected.is_some()) as i32,
        );
        EnableWindow(
            control(hwnd, ids::REMOVE),
            (writable && selected.is_some()) as i32,
        );
        EnableWindow(control(hwnd, ids::RELOAD), 1);
    }
    let (prefs, layout_writable) =
        with_widget(|widget| (widget.prefs, widget.layout.is_some())).unwrap_or_default();
    native::sync_menu(hwnd, prefs, layout_writable);
}

fn sync_selected_from_list(hwnd: HWND) {
    let list = control(hwnd, ids::LIST);
    if list == 0 {
        return;
    }
    let selected = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
    if selected < 0 {
        return;
    }
    if with_widget(|widget| widget.model.select(selected as usize)).unwrap_or(false) {
        render(hwnd, true);
    }
}

fn new_draft(hwnd: HWND) {
    with_widget(|widget| widget.model.new_draft());
    render(hwnd, true);
    unsafe { SetFocus(control(hwnd, ids::EDIT)) };
}

fn save_current(hwnd: HWND) {
    let title = control_text(hwnd, ids::EDIT);
    if !verify_parent_is_active(hwnd) {
        render(hwnd, false);
        return;
    }
    let result = with_widget(|widget| widget.model.save(&widget.subtasks, title));
    match result {
        Some(Ok(())) => {
            with_widget(|widget| widget.notice.clear());
        }
        Some(Err(error)) => {
            with_widget(|widget| widget.notice = error);
        }
        None => {}
    }
    render(hwnd, false);
}

fn toggle_current(hwnd: HWND) {
    if !verify_parent_is_active(hwnd) {
        render(hwnd, false);
        return;
    }
    let result = with_widget(|widget| widget.model.toggle(&widget.subtasks));
    match result {
        Some(Ok(())) => {
            with_widget(|widget| widget.notice.clear());
        }
        Some(Err(error)) => {
            with_widget(|widget| widget.notice = error);
        }
        None => {}
    }
    render(hwnd, false);
}

fn remove_current(hwnd: HWND) {
    if !verify_parent_is_active(hwnd) {
        render(hwnd, false);
        return;
    }
    let result = with_widget(|widget| widget.model.remove(&widget.subtasks));
    let removed = matches!(result, Some(Ok(())));
    match result {
        Some(Ok(())) => {
            with_widget(|widget| widget.notice.clear());
        }
        Some(Err(error)) => {
            with_widget(|widget| widget.notice = error);
        }
        None => {}
    }
    render(hwnd, removed);
}

fn reload_current(hwnd: HWND) {
    let result = with_widget(|widget| widget.model.reload(&widget.subtasks));
    let loaded = matches!(result, Some(Ok(())));
    match result {
        Some(Ok(())) => {
            with_widget(|widget| widget.notice.clear());
        }
        Some(Err(error)) => {
            with_widget(|widget| widget.notice = error);
        }
        None => {}
    }
    // On unreadable data retain the visible, possibly unsaved edit instead of
    // writing the cached title back into the native EDIT control.
    render(hwnd, loaded);
}

fn refresh_if_changed(hwnd: HWND) {
    let result = with_widget(|widget| widget.model.reload_if_changed(&widget.subtasks));
    match result {
        Some(Ok(true)) => {
            with_widget(|widget| widget.notice.clear());
            // Only a clean editor takes this path. Display the title matching the
            // refreshed revision so a later Save cannot silently restore old text.
            render(hwnd, true);
        }
        Some(Ok(false)) => {}
        Some(Err(error)) => {
            with_widget(|widget| widget.notice = error);
            render(hwnd, false);
        }
        None => {}
    }
}

fn verify_parent_is_active(_hwnd: HWND) -> bool {
    let result = with_widget(|widget| widget.model.refresh_parent(&widget.store));
    match result {
        Some(Ok(())) => true,
        Some(Err(error)) => {
            with_widget(|widget| widget.notice = error);
            false
        }
        None => false,
    }
}

fn persist_position(hwnd: HWND) {
    let Some(point) = window_origin(hwnd) else {
        return;
    };
    let error = with_widget(|widget| {
        widget.position.as_mut().and_then(|position| {
            if position.get() == Some(point) {
                None
            } else {
                position.save(point).err()
            }
        })
    })
    .flatten();
    if let Some(error) = error {
        with_widget(|widget| widget.notice = format!("窗口位置未保存：{error}"));
        render(hwnd, false);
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
    let Some((old, next)) = with_widget(|widget| {
        native::choice(widget.prefs, command_id).map(|next| (widget.prefs, next))
    })
    .flatten() else {
        return false;
    };
    if old == next {
        return true;
    }
    let saved = with_widget(|widget| {
        let Some(layout) = &mut widget.layout else {
            widget.notice = "组件锁定/缩放设置为只读。".to_owned();
            return false;
        };
        match layout.save(next) {
            Ok(()) => {
                widget.prefs = next;
                true
            }
            Err(error) => {
                widget.notice = format!("组件布局未保存：{error}");
                false
            }
        }
    })
    .unwrap_or(false);
    if saved && old.scale != next.scale {
        let before = window_origin(hwnd);
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if let Err(error) = native::rescale(hwnd, BASE, next, None, dpi) {
            with_widget(|widget| widget.notice = format!("缩放已保存，窗口调整失败：{error}"));
        } else if window_origin(hwnd) != before {
            persist_position(hwnd);
        }
        rebuild_fonts(hwnd);
        layout_controls(hwnd);
    }
    native::sync_menu(
        hwnd,
        next,
        with_widget(|widget| widget.layout.is_some()).unwrap_or(false),
    );
    render(hwnd, false);
    true
}

fn handle_button(hwnd: HWND, command_id: u32) {
    match command_id {
        ids::NEW_DRAFT => new_draft(hwnd),
        ids::SAVE => save_current(hwnd),
        ids::TOGGLE => toggle_current(hwnd),
        ids::REMOVE => remove_current(hwnd),
        ids::RELOAD => reload_current(hwnd),
        _ => {}
    }
}

fn cancel_draft_or_close(hwnd: HWND) {
    let current = control_text(hwnd, ids::EDIT);
    let saved = with_widget(|widget| widget.model.draft.clone()).unwrap_or_default();
    if current != saved {
        set_text(hwnd, ids::EDIT, &saved);
        unsafe { SetFocus(control(hwnd, ids::EDIT)) };
    } else {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    add_static(hwnd, "", ids::TITLE, SS_LEFT | SS_NOPREFIX)?;
    add_list(hwnd, ids::LIST)?;
    add_edit(hwnd, "", ids::EDIT)?;
    add_button(hwnd, "新增草稿", ids::NEW_DRAFT, BS_PUSHBUTTON)?;
    add_button(hwnd, "保存", ids::SAVE, BS_DEFPUSHBUTTON)?;
    add_button(hwnd, "完成/撤销", ids::TOGGLE, BS_PUSHBUTTON)?;
    add_button(hwnd, "移除", ids::REMOVE, BS_PUSHBUTTON)?;
    add_static(hwnd, "", ids::STATUS, SS_LEFT | SS_NOPREFIX)?;
    add_button(hwnd, "重新加载", ids::RELOAD, BS_PUSHBUTTON)?;
    add_static(hwnd, "", ids::HINT, SS_LEFT | SS_NOPREFIX)?;
    rebuild_fonts(hwnd);
    render(hwnd, true);
    Ok(())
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
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = wparam as HDC;
            SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
            SetBkMode(dc, TRANSPARENT as i32);
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        }
        WM_CREATE => {
            if let Err(error) = create_controls(hwnd) {
                with_widget(|widget| widget.notice = error);
                return -1;
            }
            layout_controls(hwnd);
            0
        }
        WM_SIZE => {
            rebuild_fonts(hwnd);
            layout_controls(hwnd);
            0
        }
        WM_DPICHANGED => {
            let before = window_origin(hwnd);
            if lparam != 0 {
                let suggested = &*(lparam as *const RECT);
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
            let prefs = with_widget(|widget| widget.prefs).unwrap_or_default();
            let dpi = GetDpiForWindow(hwnd).max(96);
            if let Err(error) = native::rescale(hwnd, BASE, prefs, None, dpi) {
                with_widget(|widget| widget.notice = error);
            } else if window_origin(hwnd) != before {
                persist_position(hwnd);
            }
            rebuild_fonts(hwnd);
            layout_controls(hwnd);
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE
            if message == WM_DISPLAYCHANGE || wparam == SPI_SETWORKAREA =>
        {
            let before = window_origin(hwnd);
            let prefs = with_widget(|widget| widget.prefs).unwrap_or_default();
            let dpi = GetDpiForWindow(hwnd).max(96);
            if native::rescale(hwnd, BASE, prefs, None, dpi).is_ok()
                && window_origin(hwnd) != before
            {
                persist_position(hwnd);
            }
            rebuild_fonts(hwnd);
            layout_controls(hwnd);
            0
        }
        WM_ENTERSIZEMOVE => {
            with_widget(|widget| widget.move_origin = window_origin(hwnd));
            0
        }
        WM_EXITSIZEMOVE => {
            let (before, locked) = with_widget(|widget| (widget.move_origin, widget.prefs.locked))
                .unwrap_or((None, true));
            let after = window_origin(hwnd);
            with_widget(|widget| widget.move_origin = after);
            if !locked && before.is_some() && before != after {
                persist_position(hwnd);
            }
            0
        }
        WM_INITMENUPOPUP => {
            let (prefs, writable) =
                with_widget(|widget| (widget.prefs, widget.layout.is_some())).unwrap_or_default();
            native::sync_menu(hwnd, prefs, writable);
            0
        }
        WM_COMMAND => {
            let command_id = (wparam as u32) & 0xffff;
            let notification = ((wparam as u32) >> 16) & 0xffff;
            if lparam == 0 && choose_layout(hwnd, command_id) {
                return 0;
            }
            if command_id == ids::LIST && notification == LBN_SELCHANGE {
                sync_selected_from_list(hwnd);
            } else if notification == BN_CLICKED {
                handle_button(hwnd, command_id);
            }
            0
        }
        WM_TIMER if wparam == TIMER_ID => {
            // A second process may have changed a row. Refresh only when the
            // list has no unsaved editor text, preserving a conflict draft.
            let current = control_text(hwnd, ids::EDIT);
            let clean = with_widget(|widget| {
                current
                    == widget
                        .model
                        .selected_row()
                        .map_or("", |row| row.title.as_str())
            })
            .unwrap_or(false);
            if clean {
                refresh_if_changed(hwnd);
            }
            0
        }
        WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_ID);
            if with_widget(|widget| widget.post_quit).unwrap_or(false) {
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            let result = DefWindowProcW(hwnd, message, wparam, lparam);
            WIDGET.with(|slot| slot.borrow_mut().take());
            result
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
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
                "注册子任务窗口类失败：{}",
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
    rebuild_fonts(hwnd);
    layout_controls(hwnd);
    native::sync_menu(hwnd, next, true);
    Ok(())
}

fn create_window(widget: Widget, visible: bool) -> Result<HWND, String> {
    register_class()?;
    let prefs = widget.prefs;
    let position = widget.position.as_ref().and_then(PositionStore::get);
    WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
    let menu = match native::menu() {
        Ok(menu) => menu,
        Err(error) => {
            WIDGET.with(|slot| slot.borrow_mut().take());
            return Err(error);
        }
    };
    let rect = match initial_rect(prefs, position) {
        Ok(rect) => rect,
        Err(error) => {
            unsafe { DestroyMenu(menu) };
            WIDGET.with(|slot| slot.borrow_mut().take());
            return Err(error);
        }
    };
    let class_name = wide(CLASS);
    let title = wide(TITLE);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            menu,
            GetModuleHandleW(null()),
            null_mut(),
        )
    };
    if hwnd == 0 {
        unsafe { DestroyMenu(menu) };
        WIDGET.with(|slot| slot.borrow_mut().take());
        return Err(format!(
            "创建子任务窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    unsafe { SetTimer(hwnd, TIMER_ID, REFRESH_MS, None) };
    native::sync_menu(
        hwnd,
        prefs,
        with_widget(|widget| widget.layout.is_some()).unwrap_or(false),
    );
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
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            SetForegroundWindow(hwnd);
        }
        let list = control(hwnd, ids::LIST);
        unsafe {
            SetFocus(if list != 0 {
                list
            } else {
                control(hwnd, ids::EDIT)
            })
        };
    }
    Ok(hwnd)
}

fn profile_directory() -> Result<PathBuf, String> {
    let path = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| "HarborDesk 用户配置目录不可用".to_owned())?;
    if !path.is_absolute() {
        return Err("HarborDesk 用户配置目录不可用".to_owned());
    }
    Ok(path.join("HarborDesk").join("Todo"))
}

fn message_loop(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "子任务消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            if crate::keyboard::handle(hwnd, &message, || cancel_draft_or_close(hwnd)) {
                continue;
            }
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// Enter the normal profile-local singleton and show the editor.
pub(super) fn run_for(parent_id: &str) -> Result<(), String> {
    let data_dir = profile_directory()?;
    let store = Store::open(&data_dir).map_err(|error| error.to_string())?;
    let parent = model::find_parent(&store, parent_id)?;
    let lock_name = format!("subtasks-{parent_id}.instance.lock");
    let _owner = match acquire(&data_dir, &lock_name, CLASS)? {
        Instance::Owner(file) => file,
        Instance::Existing => return Ok(()),
    };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let hwnd = create_window(Widget::open(store, parent, &data_dir)?, true)?;
    let result = message_loop(hwnd);
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    result
}

fn click(hwnd: HWND, control_id: u32) {
    let child = control(hwnd, control_id);
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            (control_id as usize) | ((BN_CLICKED as usize) << 16),
            child as LPARAM,
        );
    }
}

/// Hidden native smoke test with a temporary parent and sidecar. It exercises
/// the same controls and command routing as the visible window, without the
/// singleton lock or user profile.
pub(super) fn self_check() -> Result<(), String> {
    static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "harbordesk-subtasks-widget-{}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let result = (|| {
        let store = Store::open(&dir).map_err(|error| error.to_string())?;
        let parent = store
            .create(
                TaskFields::new("自检父任务", "", None, None).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
        let info = ParentInfo {
            id: parent.id.clone(),
            title: parent.fields.title.clone(),
            deleted: false,
        };
        let hwnd = create_window(Widget::for_self_check(store.clone(), info), false)?;
        click(hwnd, ids::NEW_DRAFT);
        set_text(hwnd, ids::EDIT, "自检步骤");
        click(hwnd, ids::SAVE);
        let list = control(hwnd, ids::LIST);
        let count = unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) };
        if count != 1 {
            unsafe { DestroyWindow(hwnd) };
            return Err(format!("子任务自检新增数量错误：{count}"));
        }
        unsafe { SendMessageW(list, LB_SETCURSEL, 0, 0) };
        click(hwnd, ids::TOGGLE);
        click(hwnd, ids::RELOAD);
        let rows = store
            .subtasks()
            .list(&parent.id)
            .map_err(|error| error.to_string())?;
        if rows.len() != 1 || !rows[0].completed {
            unsafe { DestroyWindow(hwnd) };
            return Err("子任务自检切换状态失败".to_owned());
        }
        unsafe { DestroyWindow(hwnd) };
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
#[test]
fn d08_production_constructor_consumes_common_style_identity() {
    let _registered = g2_test_thread::prepare_registered().unwrap();
    let dir = std::env::temp_dir().join(format!(
        "d08-subtasks-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let store = Store::open(&dir).unwrap();
    let parent = ParentInfo {
        id: "d08-parent".into(),
        title: "保留草稿".into(),
        deleted: false,
    };
    let identity = harbor_widget_style::runtime::Identity::new(
        &dir,
        harbor_widget_style::Kind::Subtasks,
        &parent.id,
    )
    .unwrap();
    let mut widget = Widget::for_self_check(store.clone(), parent.clone());
    widget.style_identity = Some(identity.clone());
    let hwnd = create_window(widget, false).unwrap();
    let draft = wide("D08 未保存草稿");
    unsafe {
        SetWindowTextW(control(hwnd, ids::EDIT), draft.as_ptr());
    }
    let result = harbor_widget_style::native::runtime::verify_consumer(hwnd);
    let mut actual = [0u16; 80];
    let count = unsafe {
        GetWindowTextW(
            control(hwnd, ids::EDIT),
            actual.as_mut_ptr(),
            actual.len() as i32,
        )
    };
    assert_eq!(
        String::from_utf16_lossy(&actual[..count as usize]),
        "D08 未保存草稿"
    );
    unsafe {
        DestroyWindow(hwnd);
    }
    result.unwrap();
    let mut widget = Widget::for_self_check(store, parent);
    widget.style_identity = Some(identity.clone());
    let second = create_window(widget, false).unwrap();
    assert_eq!(
        harbor_widget_style::native::runtime::monitor(second)
            .unwrap()
            .applied
            .theme,
        2
    );
    unsafe {
        SendMessageW(second, WM_CLOSE, 0, 0);
    }
    assert!(!harbor_widget_style::runtime::should_restore(&identity).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}
