use super::catalog::{self, Entry};
use harbor_app_preferences::{
    runtime::{preferences_changed_message, ThemeSurface},
    scale_dip,
};
use std::{
    mem::zeroed,
    ptr::null,
    sync::mpsc::{self, Receiver},
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{
            AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow,
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP},
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.Launcher.v1";
const TITLE: &str = "HarborDock · 应用启动台";
const ID_QUERY: i32 = 4101;
const ID_LIST: i32 = 4102;
const ID_STATUS: i32 = 4103;
const LOAD_TIMER: usize = 1;
const LOAD_POLL_MS: u32 = 45;
const RESULT_LIMIT: usize = 80;
const CLIENT_W: i32 = 660;
const CLIENT_H: i32 = 520;
const PAD: i32 = 20;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

struct UiState {
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selected_entry: Option<usize>,
    receiver: Receiver<Result<Vec<Entry>, String>>,
    loading: bool,
    load_error: Option<String>,
    launching: bool,
    status: String,
    font: HFONT,
    theme: ThemeSurface,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<UiState>> = const { std::cell::RefCell::new(None) };
}

fn with_state<T>(f: impl FnOnce(&mut UiState) -> T) -> Option<T> {
    STATE.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(f))
}

fn current_interface_scale() -> u16 {
    with_state(|state| state.theme.interface_scale())
        .unwrap_or_else(|| harbor_app_preferences::load_from_env().interface_scale)
}

fn px(value: i32, dpi: u32) -> i32 {
    scale_dip(value, dpi, current_interface_scale())
}

unsafe fn dpi(hwnd: HWND) -> u32 {
    let value = GetDpiForWindow(hwnd);
    if value == 0 {
        GetDpiForSystem().max(96)
    } else {
        value
    }
}

unsafe fn make_control(
    hwnd: HWND,
    class: &str,
    caption: &str,
    style: u32,
    ex_style: u32,
    id: i32,
) -> HWND {
    let class = wide(class);
    let caption = wide(caption);
    CreateWindowExW(
        ex_style,
        class.as_ptr(),
        caption.as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        0,
        0,
        1,
        1,
        hwnd,
        id as isize,
        GetModuleHandleW(null()),
        null(),
    )
}

unsafe fn make_font(hwnd: HWND) -> HFONT {
    let face = wide("Segoe UI");
    CreateFontW(
        -px(15, dpi(hwnd)),
        0,
        0,
        0,
        FW_NORMAL as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_DONTCARE) as u32,
        face.as_ptr(),
    )
}

unsafe fn apply_font(hwnd: HWND, font: HFONT) {
    for id in [ID_QUERY, ID_LIST, ID_STATUS] {
        let control = GetDlgItem(hwnd, id);
        if control != 0 {
            SendMessageW(control, WM_SETFONT, font as usize, 1);
        }
    }
    SendMessageW(
        GetDlgItem(hwnd, ID_LIST),
        LB_SETITEMHEIGHT,
        0,
        px(27, dpi(hwnd)) as isize,
    );
}

unsafe fn refresh_font_tracked(hwnd: HWND) -> HFONT {
    let font = make_font(hwnd);
    if font == 0 {
        return 0;
    }
    let Some(old) = with_state(|state| std::mem::replace(&mut state.font, font)) else {
        DeleteObject(font);
        return font;
    };
    apply_font(hwnd, font);
    if old != 0 {
        DeleteObject(old);
    }
    font
}

unsafe fn refresh_font(hwnd: HWND) {
    let _ = refresh_font_tracked(hwnd);
}

unsafe fn reload_preferences(hwnd: HWND) {
    let scale_changed = with_state(|state| {
        let prev_scale = state.theme.interface_scale();
        let _ = state.theme.reload_from_env();
        state.theme.interface_scale() != prev_scale
    })
    .unwrap_or(false);
    if scale_changed {
        refresh_font(hwnd);
        layout(hwnd);
    }
    apply_skin(hwnd);
    InvalidateRect(hwnd, null(), 1);
}

unsafe fn apply_skin(hwnd: HWND) {
    let palette = with_state(|state| state.theme.palette());
    if let Some(palette) = palette {
        let opts = harbor_app_preferences::ui_kit::SkinOptions::default();
        harbor_app_preferences::ui_kit::skin_window(hwnd, palette, &opts);
    }
}

fn clear_state() {
    let state = STATE.with(|slot| slot.try_borrow_mut().ok()?.take());
    if let Some(state) = state {
        unsafe {
            if state.font != 0 {
                DeleteObject(state.font);
            }
        }
    }
}

unsafe fn layout(hwnd: HWND) {
    let dpi = dpi(hwnd);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let width = (client.right - client.left).max(1);
    let height = (client.bottom - client.top).max(1);
    let pad = px(PAD, dpi).min((width / 10).max(4));
    let gap = px(12, dpi).min((height / 20).max(2));
    let query_height = px(38, dpi).min((height / 5).max(px(24, dpi)));
    let status_height = px(46, dpi).min((height / 4).max(px(28, dpi)));
    let content_width = (width - pad * 2).max(1);
    let list_top = pad + query_height + gap;
    let list_height = (height - list_top - status_height - gap - pad).max(1);
    SetWindowPos(
        GetDlgItem(hwnd, ID_QUERY),
        0,
        pad,
        pad,
        content_width,
        query_height.max(1),
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
    SetWindowPos(
        GetDlgItem(hwnd, ID_LIST),
        0,
        pad,
        list_top,
        content_width,
        list_height,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
    SetWindowPos(
        GetDlgItem(hwnd, ID_STATUS),
        0,
        pad,
        list_top + list_height + gap,
        content_width,
        status_height.max(1),
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

unsafe fn set_status(hwnd: HWND, text: &str) {
    let text = wide(text);
    SetWindowTextW(GetDlgItem(hwnd, ID_STATUS), text.as_ptr());
}

unsafe fn query_text(hwnd: HWND) -> String {
    let edit = GetDlgItem(hwnd, ID_QUERY);
    let length = GetWindowTextLengthW(edit).max(0) as usize;
    let mut buffer = vec![0u16; length + 1];
    let copied = GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buffer[..copied])
}

fn label_for(entry: &Entry) -> String {
    let name = entry
        .name
        .replace('\r', " ")
        .replace('\n', " ")
        .replace('\t', " ");
    let group = entry
        .group
        .replace('\r', " ")
        .replace('\n', " ")
        .replace('\t', " ");
    if group.trim().is_empty() {
        name
    } else {
        format!("{name}    ·    {group}")
    }
}

unsafe fn render_results(hwnd: HWND, query: &str) {
    let (labels, selected, loading, note) = with_state(|state| {
        let indices = catalog::search(&state.entries, query, RESULT_LIMIT);
        let selected = state
            .selected_entry
            .filter(|old| indices.contains(old))
            .or_else(|| indices.first().copied());
        state.visible = indices;
        state.selected_entry = selected;
        state.status = if let Some(error) = &state.load_error {
            format!("读取应用列表失败：{error}")
        } else if state.entries.is_empty() {
            "没有发现可启动的应用。".to_owned()
        } else if state.visible.is_empty() {
            "没有匹配的应用；试试更短的名称。".to_owned()
        } else {
            format!(
                "匹配 {} 项。↑/↓ 选择，Enter 启动，Esc 清除或关闭。",
                state.visible.len()
            )
        };
        let labels = state
            .visible
            .iter()
            .filter_map(|index| state.entries.get(*index))
            .map(label_for)
            .collect::<Vec<_>>();
        (
            labels,
            selected.and_then(|entry| state.visible.iter().position(|visible| *visible == entry)),
            state.loading,
            state.status.clone(),
        )
    })
    .unwrap_or_else(|| (Vec::new(), None, false, "启动台状态不可用。".to_owned()));

    let list = GetDlgItem(hwnd, ID_LIST);
    SendMessageW(list, WM_SETREDRAW, 0, 0);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    let mut insertion_failed = false;
    for label in &labels {
        let label = wide(label);
        let inserted = SendMessageW(list, LB_ADDSTRING, 0, label.as_ptr() as isize);
        if inserted == LB_ERR as isize || inserted == LB_ERRSPACE as isize {
            insertion_failed = true;
            break;
        }
    }
    if let Some(index) = selected.filter(|_| !insertion_failed) {
        SendMessageW(list, LB_SETCURSEL, index, 0);
    }
    SendMessageW(list, WM_SETREDRAW, 1, 0);
    if insertion_failed {
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        with_state(|state| {
            state.visible.clear();
            state.selected_entry = None;
        });
    }
    InvalidateRect(list, null(), 1);

    if insertion_failed {
        set_status(hwnd, "列表空间不足，无法显示全部搜索结果。");
    } else if loading {
        set_status(
            hwnd,
            "正在读取应用列表…　输入名称搜索，↑/↓ 选择，Enter 启动，Esc 关闭。",
        );
    } else {
        set_status(hwnd, &note);
    }
}

unsafe fn refresh_query(hwnd: HWND) {
    if with_state(|state| state.launching).unwrap_or(false) {
        set_status(hwnd, "正在启动所选应用…");
        return;
    }
    let query = query_text(hwnd);
    let loading = with_state(|state| {
        state.selected_entry = None;
        state.loading
    })
    .unwrap_or(true);
    if loading {
        set_status(
            hwnd,
            "正在读取应用列表…　输入名称搜索，↑/↓ 选择，Enter 启动，Esc 关闭。",
        );
    } else {
        render_results(hwnd, &query);
    }
}

unsafe fn finish_load(hwnd: HWND) {
    let loaded = with_state(|state| {
        let result = state.receiver.try_recv();
        match result {
            Ok(result) => {
                state.loading = false;
                Some(result)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                state.loading = false;
                Some(Err("应用目录后台线程已退出。".to_owned()))
            }
        }
    })
    .flatten();
    let Some(loaded) = loaded else { return };
    KillTimer(hwnd, LOAD_TIMER);
    match loaded {
        Ok(entries) => {
            with_state(|state| {
                state.entries = entries;
                state.load_error = None;
            });
            let query = query_text(hwnd);
            render_results(hwnd, &query);
        }
        Err(error) => {
            with_state(|state| {
                state.load_error = Some(error.clone());
                state.status = format!("读取应用列表失败：{error}");
            });
            set_status(hwnd, &format!("读取应用列表失败：{error}"));
        }
    }
}

unsafe fn selected_row(hwnd: HWND) -> Option<usize> {
    let row = SendMessageW(GetDlgItem(hwnd, ID_LIST), LB_GETCURSEL, 0, 0);
    usize::try_from(row).ok()
}

unsafe fn launch_selected(hwnd: HWND) {
    let Some(row) = selected_row(hwnd) else {
        let loading = with_state(|state| state.loading).unwrap_or(false);
        set_status(
            hwnd,
            if loading {
                "正在读取应用列表，请稍候。"
            } else {
                "没有可启动的匹配项。输入关键词搜索，或清除搜索条件。"
            },
        );
        return;
    };
    let launch = with_state(|state| -> Option<Result<Entry, String>> {
        if state.launching {
            return None;
        }
        let Some(&index) = state.visible.get(row) else {
            return Some(Err("所选应用已不在当前搜索结果中，请重新选择。".to_owned()));
        };
        let Some(entry) = state.entries.get(index).cloned() else {
            return Some(Err("应用目录中的所选项目已失效，请重新搜索。".to_owned()));
        };
        state.launching = true;
        // Clone before releasing the state borrow so launch() remains safe if
        // it synchronously re-enters the UI and destroys the launcher window.
        Some(Ok(entry))
    })
    .flatten();

    let entry = match launch {
        Some(Ok(entry)) => entry,
        Some(Err(error)) => {
            set_status(hwnd, &format!("无法启动所选项目：{error}"));
            return;
        }
        None => return,
    };
    let outcome = entry.launch();
    let still_open = IsWindow(hwnd) != 0;
    if still_open {
        with_state(|state| {
            state.launching = false;
            if let Err(error) = &outcome {
                state.status = format!("启动失败：{error}");
            }
        });
    }

    match outcome {
        Ok(()) if still_open => {
            DestroyWindow(hwnd);
        }
        Ok(()) => {}
        Err(error) if still_open => {
            render_results(hwnd, &query_text(hwnd));
            set_status(
                hwnd,
                &format!("启动失败：{error}　窗口仍保留，可重新选择或重试。"),
            );
            SetFocus(GetDlgItem(hwnd, ID_QUERY));
        }
        Err(_) => {}
    }
}

unsafe fn set_selection(hwnd: HWND, row: usize) {
    let list = GetDlgItem(hwnd, ID_LIST);
    let count = SendMessageW(list, LB_GETCOUNT, 0, 0);
    if count <= 0 {
        return;
    }
    let row = row.min(count as usize - 1);
    SendMessageW(list, LB_SETCURSEL, row, 0);
    with_state(|state| state.selected_entry = state.visible.get(row).copied());
}

unsafe fn handle_key(hwnd: HWND, focus: HWND, key: u32, lparam: LPARAM) -> bool {
    // Ignore the operating-system key-repeat stream for actions that launch or close.
    if lparam & (1 << 30) != 0 && (key == VK_RETURN as u32 || key == VK_ESCAPE as u32) {
        return true;
    }
    match key {
        k if k == VK_RETURN as u32 => {
            launch_selected(hwnd);
            true
        }
        k if k == VK_ESCAPE as u32 => {
            if !query_text(hwnd).is_empty() {
                SetWindowTextW(GetDlgItem(hwnd, ID_QUERY), wide("").as_ptr());
                SetFocus(GetDlgItem(hwnd, ID_QUERY));
            } else {
                DestroyWindow(hwnd);
            }
            true
        }
        k if (k == VK_DOWN as u32 || k == VK_UP as u32) && focus == GetDlgItem(hwnd, ID_QUERY) => {
            let backwards = k == VK_UP as u32;
            let current = selected_row(hwnd);
            let row = with_state(|state| {
                if state.visible.is_empty() {
                    None
                } else {
                    let last = state.visible.len() - 1;
                    Some(match (current, backwards) {
                        (Some(index), true) => index.saturating_sub(1),
                        (Some(index), false) => index.saturating_add(1).min(last),
                        (None, true) => last,
                        (None, false) => 0,
                    })
                }
            })
            .flatten();
            if let Some(row) = row {
                set_selection(hwnd, row);
            }
            true
        }
        _ => false,
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let edit = make_control(
                hwnd,
                "EDIT",
                "",
                WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                WS_EX_CLIENTEDGE,
                ID_QUERY,
            );
            let list = make_control(
                hwnd,
                "LISTBOX",
                "",
                WS_TABSTOP
                    | WS_VSCROLL
                    | LBS_NOTIFY as u32
                    | LBS_NOINTEGRALHEIGHT as u32
                    | LBS_HASSTRINGS as u32,
                WS_EX_CLIENTEDGE,
                ID_LIST,
            );
            let status = make_control(
                hwnd,
                "STATIC",
                "正在读取应用列表…",
                0x2000, // SS_EDITCONTROL: wrap long error details in the status control.
                0,
                ID_STATUS,
            );
            if edit == 0 || list == 0 || status == 0 {
                return -1;
            }
            apply_skin(hwnd);
            let font = make_font(hwnd);
            if font != 0 {
                let stored = with_state(|state| std::mem::replace(&mut state.font, font));
                match stored {
                    Some(old) => {
                        apply_font(hwnd, font);
                        if old != 0 {
                            DeleteObject(old);
                        }
                    }
                    None => {
                        DeleteObject(font);
                        let fallback = GetStockObject(DEFAULT_GUI_FONT) as HFONT;
                        apply_font(hwnd, fallback);
                    }
                }
            } else {
                let fallback = GetStockObject(DEFAULT_GUI_FONT) as HFONT;
                apply_font(hwnd, fallback);
            }
            layout(hwnd);
            if SetTimer(hwnd, LOAD_TIMER, LOAD_POLL_MS, None) == 0 {
                set_status(hwnd, "无法启动应用目录轮询；请重新打开启动台。");
                return -1;
            }
            0
        }
        WM_SIZE => {
            layout(hwnd);
            0
        }
        WM_DPICHANGED => {
            if lparam != 0 {
                let suggested = &*(lparam as *const RECT);
                SetWindowPos(
                    hwnd,
                    0,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            refresh_font(hwnd);
            layout(hwnd);
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as i32;
            let notification = ((wparam >> 16) & 0xffff) as u32;
            match (id, notification) {
                (ID_QUERY, EN_CHANGE) => refresh_query(hwnd),
                (ID_LIST, LBN_SELCHANGE) => {
                    let selected = selected_row(hwnd).and_then(|row| {
                        with_state(|state| state.visible.get(row).copied()).flatten()
                    });
                    with_state(|state| state.selected_entry = selected);
                }
                (ID_LIST, LBN_DBLCLK) => launch_selected(hwnd),
                _ => {}
            }
            0
        }
        WM_TIMER if wparam == LOAD_TIMER => {
            finish_load(hwnd);
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            reload_preferences(hwnd);
            0
        }
        m if m != 0 && m == preferences_changed_message() => {
            reload_preferences(hwnd);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, LOAD_TIMER);
            PostQuitMessage(0);
            0
        }
        WM_NCDESTROY => {
            clear_state();
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_ERASEBKGND => {
            let brush = with_state(|state| state.theme.brush()).unwrap_or(0);
            if brush != 0 {
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                FillRect(wparam as HDC, &r, brush);
                1
            } else {
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let is_input = message == WM_CTLCOLOREDIT || message == WM_CTLCOLORLISTBOX;
            let colors = with_state(|state| {
                let palette = state.theme.palette();
                let (bg, brush) = if is_input {
                    (palette.surface, state.theme.surface_brush())
                } else {
                    (palette.background, state.theme.brush())
                };
                (palette.foreground, bg, brush)
            });
            if let Some((fg, bg, brush)) = colors {
                if brush != 0 {
                    SetBkColor(wparam as HDC, bg);
                    SetTextColor(wparam as HDC, fg);
                    return brush as LRESULT;
                }
            }
            SetBkColor(wparam as HDC, GetSysColor(COLOR_WINDOW));
            SetTextColor(wparam as HDC, GetSysColor(COLOR_WINDOWTEXT));
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn create_window() -> Result<HWND, String> {
    let instance = GetModuleHandleW(null());
    let class = wide(CLASS);
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hCursor: LoadCursorW(0, IDC_ARROW),
        hIcon: LoadIconW(0, IDI_APPLICATION),
        hbrBackground: GetSysColorBrush(COLOR_WINDOW),
        lpszClassName: class.as_ptr(),
        ..zeroed()
    };
    if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(format!(
            "注册启动台窗口类失败：{}",
            std::io::Error::last_os_error()
        ));
    }

    let style = (WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN)
        & !WS_THICKFRAME
        & !WS_MAXIMIZEBOX;
    let dpi = GetDpiForSystem().max(96);
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: px(CLIENT_W, dpi),
        bottom: px(CLIENT_H, dpi),
    };
    if AdjustWindowRectExForDpi(&mut rect, style, 0, WS_EX_CONTROLPARENT, dpi) == 0 {
        return Err(format!(
            "计算启动台窗口尺寸失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let mut work_area: RECT = zeroed();
    if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work_area as *mut RECT).cast(), 0) == 0 {
        work_area = RECT {
            left: 0,
            top: 0,
            right: rect.right - rect.left,
            bottom: rect.bottom - rect.top,
        };
    }
    let width = (rect.right - rect.left)
        .min(work_area.right - work_area.left)
        .max(1);
    let height = (rect.bottom - rect.top)
        .min(work_area.bottom - work_area.top)
        .max(1);
    let x = work_area.left + ((work_area.right - work_area.left) - width) / 2;
    let y = work_area.top + ((work_area.bottom - work_area.top) - height) / 2;
    let hwnd = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class.as_ptr(),
        wide(TITLE).as_ptr(),
        style,
        x,
        y,
        width,
        height,
        0,
        0,
        instance,
        null(),
    );
    if hwnd == 0 {
        Err(format!(
            "创建启动台窗口失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(hwnd)
    }
}

pub(super) fn run() -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (sender, receiver) = mpsc::channel();
        let spawn_error_sender = sender.clone();
        let worker = thread::Builder::new()
            .name("harbordock-launcher-catalog".to_owned())
            .spawn(move || {
                let _ = sender.send(catalog::discover());
            });
        if let Err(error) = worker {
            let _ = spawn_error_sender.send(Err(format!("无法启动应用目录后台线程：{error}")));
        }
        STATE.with(|slot| {
            *slot.borrow_mut() = Some(UiState {
                entries: Vec::new(),
                visible: Vec::new(),
                selected_entry: None,
                receiver,
                loading: true,
                load_error: None,
                launching: false,
                status: "正在读取应用列表…".to_owned(),
                font: 0,
                theme: ThemeSurface::from_env(),
            });
        });

        let hwnd = match create_window() {
            Ok(hwnd) => hwnd,
            Err(error) => {
                clear_state();
                return Err(error);
            }
        };
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
        SetFocus(GetDlgItem(hwnd, ID_QUERY));

        let mut message: MSG = zeroed();
        let result = loop {
            match GetMessageW(&mut message, 0, 0, 0) {
                -1 => {
                    break Err(format!(
                        "启动台消息循环失败：{}",
                        std::io::Error::last_os_error()
                    ))
                }
                0 => break Ok(()),
                _ => {
                    if message.message == WM_KEYDOWN
                        && handle_key(hwnd, GetFocus(), message.wParam as u32, message.lParam)
                    {
                        continue;
                    }
                    if IsDialogMessageW(hwnd, &mut message) == 0 {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
        };
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        clear_state();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    const GR_GDIOBJECTS: u32 = 0;

    #[link(name = "user32")]
    extern "system" {
        fn GetGuiResources(hProcess: HANDLE, uiFlags: u32) -> u32;
    }

    thread_local! {
        static ORIG_CHILD_PROC: Cell<isize> = const { Cell::new(0) };
        static STATE_ALIVE_ON_CHILD_DESTROY: Cell<bool> = const { Cell::new(false) };
        static FONT_VALID_ON_CHILD_DESTROY: Cell<bool> = const { Cell::new(false) };
    }

    unsafe extern "system" fn child_destroy_probe(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        if msg == WM_DESTROY {
            let font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
            let mut lf: LOGFONTW = zeroed();
            let bytes = GetObjectW(
                font,
                std::mem::size_of::<LOGFONTW>() as i32,
                (&mut lf as *mut LOGFONTW).cast(),
            );
            FONT_VALID_ON_CHILD_DESTROY.with(|slot| slot.set(bytes > 0));
            STATE_ALIVE_ON_CHILD_DESTROY
                .with(|slot| slot.set(STATE.with(|s| s.borrow().is_some())));
        }
        let orig = ORIG_CHILD_PROC.with(Cell::get);
        if orig != 0 {
            let proc_fn: WNDPROC = Some(std::mem::transmute(orig));
            CallWindowProcW(proc_fn, hwnd, msg, wp, lp)
        } else {
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }

    #[test]
    fn refresh_font_without_state_does_not_leak_hfont() {
        clear_state();
        unsafe {
            let font = refresh_font_tracked(0);
            assert_ne!(font, 0, "make_font should succeed on desktop");
            let mut lf: LOGFONTW = zeroed();
            let bytes = GetObjectW(
                font,
                std::mem::size_of::<LOGFONTW>() as i32,
                (&mut lf as *mut LOGFONTW).cast(),
            );
            assert_eq!(
                bytes, 0,
                "refresh_font without UiState must DeleteObject the created HFONT"
            );
            let process = GetCurrentProcess();
            let before = GetGuiResources(process, GR_GDIOBJECTS);
            for _ in 0..256 {
                refresh_font(0);
            }
            let after = GetGuiResources(process, GR_GDIOBJECTS);
            assert!(
                after <= before + 64,
                "refresh_font without UiState leaked GDI HFONTs across 256 calls: before={before}, after={after}"
            );
        }
    }

    #[test]
    fn destroy_keeps_launcher_font_alive_until_wm_ncdestroy_after_children_destroyed() {
        clear_state();
        let (_tx, rx) = mpsc::channel();
        STATE.with(|slot| {
            *slot.borrow_mut() = Some(UiState {
                entries: Vec::new(),
                visible: Vec::new(),
                selected_entry: None,
                receiver: rx,
                loading: false,
                load_error: None,
                launching: false,
                status: String::new(),
                font: 0,
                theme: ThemeSurface::from_env(),
            });
        });
        let hwnd = unsafe { create_window().expect("create hidden launcher window") };
        let font = with_state(|s| s.font).unwrap_or(0);
        assert_ne!(font, 0, "launcher must own a created HFONT");

        unsafe {
            let child = GetDlgItem(hwnd, ID_QUERY);
            assert_ne!(child, 0);
            STATE_ALIVE_ON_CHILD_DESTROY.with(|slot| slot.set(false));
            FONT_VALID_ON_CHILD_DESTROY.with(|slot| slot.set(false));
            let orig = SetWindowLongPtrW(
                child,
                GWLP_WNDPROC,
                child_destroy_probe as *const () as isize,
            );
            ORIG_CHILD_PROC.with(|slot| slot.set(orig));
            DestroyWindow(hwnd);
            // Drain WM_QUIT posted by WM_DESTROY so later tests on this thread are unaffected.
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, 0, WM_QUIT, WM_QUIT, PM_REMOVE) != 0 {}
        }

        assert!(
            STATE_ALIVE_ON_CHILD_DESTROY.with(Cell::get)
                && FONT_VALID_ON_CHILD_DESTROY.with(Cell::get),
            "launcher dropped state / deleted HFONT before child WM_DESTROY"
        );
        assert!(
            STATE.with(|slot| slot.borrow().is_none()),
            "launcher state must be released after DestroyWindow"
        );
        let mut lf: LOGFONTW = unsafe { zeroed() };
        assert_eq!(
            unsafe {
                GetObjectW(
                    font,
                    std::mem::size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            },
            0,
            "launcher HFONT must be deleted once WM_NCDESTROY finishes"
        );
    }

    #[test]
    fn syscolorchange_and_preferences_broadcast_refresh_launcher_theme_brush() {
        clear_state();
        let (_tx, rx) = mpsc::channel();
        STATE.with(|slot| {
            *slot.borrow_mut() = Some(UiState {
                entries: Vec::new(),
                visible: Vec::new(),
                selected_entry: None,
                receiver: rx,
                loading: false,
                load_error: None,
                launching: false,
                status: String::new(),
                font: 0,
                theme: ThemeSurface::from_env(),
            });
        });
        let hwnd = unsafe { create_window().expect("create hidden launcher window") };
        let initial_brush = with_state(|s| s.theme.brush()).unwrap_or(0);
        assert_ne!(initial_brush, 0);

        unsafe {
            SendMessageW(hwnd, WM_SYSCOLORCHANGE, 0, 0);
        }
        let after_sys_brush = with_state(|s| s.theme.brush()).unwrap_or(0);
        assert_ne!(after_sys_brush, 0);
        assert_ne!(
            after_sys_brush, initial_brush,
            "WM_SYSCOLORCHANGE must rebuild ThemeSurface brush"
        );

        let pref_msg = preferences_changed_message();
        assert_ne!(pref_msg, 0);
        unsafe {
            SendMessageW(hwnd, pref_msg, 0, 0);
        }
        let after_pref_brush = with_state(|s| s.theme.brush()).unwrap_or(0);
        assert_ne!(after_pref_brush, 0);
        assert_ne!(
            after_pref_brush, after_sys_brush,
            "preferences_changed_message must reload ThemeSurface brush"
        );

        unsafe {
            DestroyWindow(hwnd);
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, 0, WM_QUIT, WM_QUIT, PM_REMOVE) != 0 {}
        }
        clear_state();
    }
}
