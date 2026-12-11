//! Native Win32 presentation for the caller-supplied Edge document snapshot.
//! The Shell read is deliberately outside this module: `run` receives the
//! already collected snapshot and only performs UI work and callback dispatch.

use crate::{
    control_ids as ids,
    model::{Pane, Section, ViewModel},
    Destination, EdgeDestinationSnapshot, WINDOW_CLASS,
};
use std::{
    cell::{Cell, RefCell},
    mem::{size_of, zeroed},
    ptr::null,
    sync::{Arc, Mutex},
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
    },
    Graphics::Gdi::{
        GetStockObject, GetSysColorBrush, UpdateWindow, COLOR_BTNFACE, DEFAULT_GUI_FONT,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{EnableWindow, GetFocus, VK_ESCAPE, VK_RETURN},
        WindowsAndMessaging::*,
    },
};

const WIDTH: i32 = 760;
const HEIGHT: i32 = 520;
const WS_CLIPCHILDREN_STYLE: u32 = 0x0200_0000;
const WS_TABSTOP_STYLE: u32 = 0x0001_0000;
const WS_VSCROLL_STYLE: u32 = 0x0020_0000;
const WS_BORDER_STYLE: u32 = 0x0080_0000;
const WS_EX_CLIENTEDGE_STYLE: u32 = 0x0000_0200;
const LBS_NOTIFY_STYLE: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT_STYLE: u32 = 0x0100;
const LBN_SELCHANGE: u32 = 1;
const LBN_DBLCLK: u32 = 2;
const LB_ADDSTRING_MESSAGE: u32 = 0x0180;
const LB_RESETCONTENT_MESSAGE: u32 = 0x0184;
const LB_SETCURSEL_MESSAGE: u32 = 0x0186;
const LB_GETCURSEL_MESSAGE: u32 = 0x0188;
const LB_GETCOUNT_MESSAGE: u32 = 0x018B;
const BUTTON_STYLE: u32 = 0;
const STATIC_STYLE: u32 = 0;

thread_local! {
    static WINDOW: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static SUPPRESS_QUIT: Cell<bool> = const { Cell::new(false) };
}

struct QuitSuppression;

impl QuitSuppression {
    fn enter() -> Self {
        SUPPRESS_QUIT.with(|value| value.set(true));
        Self
    }
}

impl Drop for QuitSuppression {
    fn drop(&mut self) {
        SUPPRESS_QUIT.with(|value| value.set(false));
    }
}

struct Widget {
    model: ViewModel,
    open: Box<dyn FnMut(&Destination) -> Result<(), String>>,
    recent_list: HWND,
    frequent_list: HWND,
    status: HWND,
    closed_tabs_status: HWND,
    last_section: Option<Section>,
    status_text: String,
    init_error: Option<String>,
}

impl Widget {
    fn new(
        snapshot: EdgeDestinationSnapshot,
        open: impl FnMut(&Destination) -> Result<(), String> + 'static,
    ) -> Self {
        let model = ViewModel::from_snapshot(snapshot);
        let status = if model.recent.count() + model.frequent.count() == 0 {
            "此配置当前没有可打开的系统文档。"
        } else {
            "请选择最近或常用项目。"
        };
        Self {
            model,
            open: Box::new(open),
            recent_list: 0,
            frequent_list: 0,
            status: 0,
            closed_tabs_status: 0,
            last_section: None,
            status_text: status.to_owned(),
            init_error: None,
        }
    }
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WINDOW.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn control_id(value: u32) -> i32 {
    value as i32
}

fn send_text(hwnd: HWND, text: &str) {
    let text = wide(text);
    unsafe {
        SendMessageW(hwnd, WM_SETTEXT, 0, text.as_ptr() as LPARAM);
    }
}

fn create_control(
    parent: HWND,
    class_name: &str,
    caption: &str,
    id: u32,
    style: u32,
    ex_style: u32,
) -> Result<HWND, String> {
    let class_name = wide(class_name);
    let caption = wide(caption);
    let hwnd = unsafe {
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
            id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd == 0 {
        Err(format!(
            "创建 Edge 文档面板控件 {id} 失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(hwnd)
    }
}

fn add_static(parent: HWND, text: &str, id: u32) -> Result<HWND, String> {
    create_control(parent, "STATIC", text, id, STATIC_STYLE, 0)
}

fn add_button(parent: HWND, text: &str, id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "BUTTON",
        text,
        id,
        BUTTON_STYLE | WS_TABSTOP_STYLE,
        0,
    )
}

fn add_list(parent: HWND, id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "LISTBOX",
        "",
        id,
        LBS_NOTIFY_STYLE
            | LBS_NOINTEGRALHEIGHT_STYLE
            | WS_VSCROLL_STYLE
            | WS_TABSTOP_STYLE
            | WS_BORDER_STYLE,
        WS_EX_CLIENTEDGE_STYLE,
    )
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let recent_label = add_static(hwnd, "最近项目", ids::RECENT_LABEL)?;
    let frequent_label = add_static(hwnd, "常用项目", ids::FREQUENT_LABEL)?;
    let recent_list = add_list(hwnd, ids::RECENT_LIST)?;
    let frequent_list = add_list(hwnd, ids::FREQUENT_LIST)?;
    let open = add_button(hwnd, "打开", ids::OPEN)?;
    unsafe { EnableWindow(open, 0) };
    let close = add_button(hwnd, "关闭", ids::CLOSE)?;
    let status = add_static(hwnd, "", ids::STATUS)?;
    let closed_tabs_status = add_static(hwnd, "", ids::CLOSED_TABS_STATUS)?;

    let (recent, frequent, closed_tabs, initial_status) = with_widget(|widget| {
        widget.recent_list = recent_list;
        widget.frequent_list = frequent_list;
        widget.status = status;
        widget.closed_tabs_status = closed_tabs_status;
        (
            widget.model.recent.clone(),
            widget.model.frequent.clone(),
            widget.model.closed_tabs.clone(),
            widget.status_text.clone(),
        )
    })
    .ok_or_else(|| "Edge 文档面板状态未初始化".to_owned())?;

    populate_list(recent_list, &recent);
    populate_list(frequent_list, &frequent);
    send_text(closed_tabs_status, &closed_tabs);
    send_text(status, &initial_status);

    let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
    for child in [
        recent_label,
        frequent_label,
        recent_list,
        frequent_list,
        open,
        close,
        status,
        closed_tabs_status,
    ] {
        unsafe {
            SendMessageW(child, WM_SETFONT, font as WPARAM, 1);
        }
    }
    layout_controls(hwnd);
    Ok(())
}

fn populate_list(hwnd: HWND, pane: &Pane) {
    unsafe {
        SendMessageW(hwnd, LB_RESETCONTENT_MESSAGE, 0, 0);
    }
    let mut labels = Vec::new();
    match pane {
        Pane::Items(items) => labels.extend(items.iter().map(|item| item.name.clone())),
        Pane::Empty => labels.push("（空列表）".to_owned()),
        Pane::Unavailable(reason) => labels.push(format!("不可用：{reason}")),
    }
    for label in labels {
        let label = wide(&label);
        unsafe {
            SendMessageW(hwnd, LB_ADDSTRING_MESSAGE, 0, label.as_ptr() as LPARAM);
        }
    }
}

fn layout_controls(hwnd: HWND) {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let width = (rect.right - rect.left).max(360);
    let height = (rect.bottom - rect.top).max(260);
    let margin = 16;
    let gap = 10;
    let column_width = ((width - margin * 2 - gap) / 2).max(140);
    let list_top = 38;
    let list_bottom = (height - 106).max(list_top + 60);
    let list_height = list_bottom - list_top;
    let right_x = margin + column_width + gap;

    let positions = [
        (ids::RECENT_LABEL, margin, 12, column_width, 22),
        (ids::FREQUENT_LABEL, right_x, 12, column_width, 22),
        (
            ids::RECENT_LIST,
            margin,
            list_top,
            column_width,
            list_height,
        ),
        (
            ids::FREQUENT_LIST,
            right_x,
            list_top,
            column_width,
            list_height,
        ),
        (ids::OPEN, margin, height - 64, 96, 28),
        (ids::CLOSE, margin + 106, height - 64, 96, 28),
        (
            ids::CLOSED_TABS_STATUS,
            right_x,
            height - 78,
            column_width,
            22,
        ),
        (ids::STATUS, margin, height - 32, width - margin * 2, 22),
    ];
    for (id, x, y, child_width, child_height) in positions {
        let child = unsafe { GetDlgItem(hwnd, control_id(id)) };
        if child != 0 {
            unsafe {
                MoveWindow(child, x, y, child_width, child_height, 1);
            }
        }
    }
}

fn set_status(text: impl Into<String>) {
    let text = text.into();
    let hwnd = with_widget(|widget| {
        widget.status_text = text.clone();
        widget.status
    })
    .unwrap_or(0);
    if hwnd != 0 {
        send_text(hwnd, &text);
    }
}

fn list_for_section(widget: &Widget, section: Section) -> HWND {
    match section {
        Section::Recent => widget.recent_list,
        Section::Frequent => widget.frequent_list,
    }
}

fn remember_selection(section: Section) {
    let other = with_widget(|widget| {
        widget.last_section = Some(section);
        match section {
            Section::Recent => widget.frequent_list,
            Section::Frequent => widget.recent_list,
        }
    })
    .unwrap_or(0);
    if other != 0 {
        unsafe {
            SendMessageW(other, LB_SETCURSEL_MESSAGE, usize::MAX, 0);
        }
    }
}

fn selected_destination() -> Option<Destination> {
    with_widget(|widget| {
        let section = widget.last_section.or_else(|| {
            let focus = unsafe { GetFocus() };
            if focus == widget.recent_list {
                Some(Section::Recent)
            } else if focus == widget.frequent_list {
                Some(Section::Frequent)
            } else {
                None
            }
        })?;
        let list = list_for_section(widget, section);
        let index = unsafe { SendMessageW(list, LB_GETCURSEL_MESSAGE, 0, 0) };
        if index < 0 {
            return None;
        }
        widget.model.selected(section, index as usize).cloned()
    })
    .flatten()
}

fn activate_selected() {
    let Some(destination) = selected_destination() else {
        set_status("请先选择一个可打开的项目。");
        return;
    };
    let result = with_widget(|widget| (widget.open)(&destination));
    match result {
        Some(Ok(())) => set_status(format!("已请求打开：{}", destination.name)),
        Some(Err(error)) => set_status(format!("打开失败：{error}")),
        None => set_status("面板状态已关闭。"),
    }
}

fn register_class(instance: HINSTANCE) -> Result<(), String> {
    let name = wide(WINDOW_CLASS);
    let class = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: 0,
        hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        hbrBackground: unsafe { GetSysColorBrush(COLOR_BTNFACE) },
        lpszMenuName: null(),
        lpszClassName: name.as_ptr(),
    };
    let registered = unsafe { RegisterClassW(&class) };
    if registered == 0 && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
        return Err("无法注册 Edge 文档面板窗口类".to_owned());
    }
    Ok(())
}

fn create_window(
    label: &str,
    snapshot: EdgeDestinationSnapshot,
    open: impl FnMut(&Destination) -> Result<(), String> + 'static,
) -> Result<HWND, String> {
    let already_running = WINDOW.with(|slot| slot.borrow().is_some());
    if already_running {
        return Err("Edge 文档面板已经在当前线程运行".to_owned());
    }
    WINDOW.with(|slot| *slot.borrow_mut() = Some(Widget::new(snapshot, open)));

    let instance = unsafe { GetModuleHandleW(null()) };
    if instance == 0 {
        clear_window();
        return Err("无法获取 Edge 文档面板模块句柄".to_owned());
    }
    if let Err(error) = register_class(instance) {
        clear_window();
        return Err(error);
    }
    let title = wide(&format!("HarborDesk · {label}"));
    let class = wide(WINDOW_CLASS);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN_STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WIDTH,
            HEIGHT,
            0,
            0,
            instance,
            null(),
        )
    };
    if hwnd == 0 {
        let error = format!(
            "无法创建 Edge 文档面板窗口：{}",
            std::io::Error::last_os_error()
        );
        clear_window();
        return Err(error);
    }
    let init_error = with_widget(|widget| widget.init_error.clone()).flatten();
    if let Some(error) = init_error {
        unsafe { DestroyWindow(hwnd) };
        clear_window();
        return Err(error);
    }
    Ok(hwnd)
}

fn clear_window() {
    WINDOW.with(|slot| {
        slot.borrow_mut().take();
    });
}

fn message_loop() -> Result<(), String> {
    let mut message: MSG = unsafe { zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, 0, 0, 0) };
        if result == -1 {
            return Err("Edge 文档面板消息循环读取失败".to_owned());
        }
        if result == 0 {
            return Ok(());
        }
        if message.message == WM_KEYDOWN && message.wParam == VK_ESCAPE as usize {
            let hwnd = with_widget(|_| unsafe { GetFocus() }).unwrap_or(0);
            let parent = if hwnd != 0 {
                unsafe { GetAncestor(hwnd, GA_ROOT) }
            } else {
                0
            };
            if parent != 0 {
                unsafe { DestroyWindow(parent) };
            }
            continue;
        }
        if message.message == WM_KEYDOWN && message.wParam == VK_RETURN as usize {
            let focus = unsafe { GetFocus() };
            let is_list =
                with_widget(|widget| focus == widget.recent_list || focus == widget.frequent_list)
                    .unwrap_or(false);
            if is_list {
                activate_selected();
                continue;
            }
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

pub(crate) fn run(
    label: &str,
    snapshot: EdgeDestinationSnapshot,
    open: impl FnMut(&Destination) -> Result<(), String> + 'static,
) -> Result<(), String> {
    let hwnd = create_window(label, snapshot, open)?;
    unsafe {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
    }
    let result = message_loop();
    clear_window();
    result
}

fn list_count(hwnd: HWND) -> usize {
    unsafe { SendMessageW(hwnd, LB_GETCOUNT_MESSAGE, 0, 0).max(0) as usize }
}

fn close_hidden(hwnd: HWND) {
    unsafe { DestroyWindow(hwnd) };
    clear_window();
}

pub(crate) fn self_check() -> Result<(), String> {
    let _suppress_quit = QuitSuppression::enter();
    let opened = Arc::new(Mutex::new(Vec::<String>::new()));
    let opened_for_callback = Arc::clone(&opened);
    let first = EdgeDestinationSnapshot {
        recent: crate::ListResult::Items(vec![Destination {
            name: "合成最近项目".to_owned(),
            target: "synthetic:recent".to_owned(),
        }]),
        frequent: crate::ListResult::Empty,
        closed_tabs: crate::ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
    };
    let hwnd = create_window("self-check", first, move |destination| {
        opened_for_callback
            .lock()
            .map_err(|_| "测试回调锁失败".to_owned())?
            .push(destination.target.clone());
        Ok(())
    })?;
    if unsafe { IsWindowVisible(hwnd) } != 0 {
        close_hidden(hwnd);
        return Err("self_check 创建了可见窗口".to_owned());
    }
    let (recent, frequent, recent_list) = with_widget(|widget| {
        (
            widget.model.recent.clone(),
            widget.model.frequent.clone(),
            widget.recent_list,
        )
    })
    .ok_or_else(|| "self_check 找不到窗口状态".to_owned())?;
    if recent.count() != 1
        || frequent.count() != 0
        || list_count(recent_list) != 1
        || with_widget(|widget| widget.status_text.clone()).unwrap_or_default()
            != "请选择最近或常用项目。"
    {
        close_hidden(hwnd);
        return Err("self_check 最近/空列表控件状态失败".to_owned());
    }
    with_widget(|widget| widget.last_section = Some(Section::Recent));
    unsafe {
        SendMessageW(recent_list, LB_SETCURSEL_MESSAGE, 0, 0);
        SendMessageW(
            hwnd,
            WM_COMMAND,
            (ids::RECENT_LIST as WPARAM) | ((LBN_DBLCLK as WPARAM) << 16),
            recent_list as LPARAM,
        );
    }
    if opened
        .lock()
        .map_err(|_| "测试回调锁失败".to_owned())?
        .as_slice()
        != ["synthetic:recent"]
    {
        close_hidden(hwnd);
        return Err("self_check Enter/选择回调状态失败".to_owned());
    }
    close_hidden(hwnd);

    let opened_for_failure = Arc::clone(&opened);
    let second = EdgeDestinationSnapshot {
        recent: crate::ListResult::Unavailable {
            reason: "合成列表失败".to_owned(),
        },
        frequent: crate::ListResult::Items(vec![Destination {
            name: "合成失败项目".to_owned(),
            target: "synthetic:failure".to_owned(),
        }]),
        closed_tabs: crate::ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
    };
    let hwnd = create_window("self-check-failure", second, move |destination| {
        opened_for_failure
            .lock()
            .map_err(|_| "测试回调锁失败".to_owned())?
            .push(destination.target.clone());
        Err("调用方拒绝合成目标".to_owned())
    })?;
    let (frequent_list, closed_text) =
        with_widget(|widget| (widget.frequent_list, widget.model.closed_tabs.clone()))
            .ok_or_else(|| "self_check 找不到失败窗口状态".to_owned())?;
    if list_count(frequent_list) != 1 || !closed_text.contains("未提供") {
        close_hidden(hwnd);
        return Err("self_check 失效/未绑定状态失败".to_owned());
    }
    with_widget(|widget| widget.last_section = Some(Section::Frequent));
    unsafe {
        SendMessageW(frequent_list, LB_SETCURSEL_MESSAGE, 0, 0);
        SendMessageW(
            hwnd,
            WM_COMMAND,
            (ids::FREQUENT_LIST as WPARAM) | ((LBN_DBLCLK as WPARAM) << 16),
            frequent_list as LPARAM,
        );
    }
    if !with_widget(|widget| widget.status_text.contains("调用方拒绝合成目标")).unwrap_or(false)
    {
        close_hidden(hwnd);
        return Err("self_check 打开失败提示失败".to_owned());
    }
    unsafe { SendMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE as WPARAM, 0) };
    if unsafe { IsWindow(hwnd) } != 0 {
        close_hidden(hwnd);
        return Err("self_check Escape 未关闭窗口".to_owned());
    }
    clear_window();
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => 0,
            Err(error) => {
                with_widget(|widget| widget.init_error = Some(error));
                -1
            }
        },
        WM_SIZE => {
            layout_controls(hwnd);
            0
        }
        WM_KEYDOWN if wparam == VK_ESCAPE as WPARAM => {
            DestroyWindow(hwnd);
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u32;
            let notification = ((wparam >> 16) & 0xffff) as u32;
            match id {
                ids::RECENT_LIST if notification == LBN_SELCHANGE => {
                    remember_selection(Section::Recent);
                    EnableWindow(
                        GetDlgItem(hwnd, ids::OPEN as i32),
                        i32::from(selected_destination().is_some()),
                    );
                    0
                }
                ids::FREQUENT_LIST if notification == LBN_SELCHANGE => {
                    remember_selection(Section::Frequent);
                    EnableWindow(
                        GetDlgItem(hwnd, ids::OPEN as i32),
                        i32::from(selected_destination().is_some()),
                    );
                    0
                }
                ids::RECENT_LIST if notification == LBN_DBLCLK => {
                    remember_selection(Section::Recent);
                    activate_selected();
                    0
                }
                ids::FREQUENT_LIST if notification == LBN_DBLCLK => {
                    remember_selection(Section::Frequent);
                    activate_selected();
                    0
                }
                ids::OPEN => {
                    activate_selected();
                    0
                }
                ids::CLOSE => {
                    DestroyWindow(hwnd);
                    0
                }
                _ => DefWindowProcW(hwnd, message, wparam, lparam),
            }
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if !SUPPRESS_QUIT.with(Cell::get) {
                PostQuitMessage(0);
            }
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[allow(dead_code)]
fn _layout_compile_anchor() {
    let _ = size_of::<MSG>();
}
