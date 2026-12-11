use crate::{
    control_ids as ids, LyricsUpdate, LyricsWindowError, LyricsWindowOptions, OwnerWindow,
    PlaybackHint, WINDOW_CLASS,
};
use std::{
    cell::Cell,
    ffi::c_void,
    marker::PhantomData,
    mem::{size_of, zeroed},
    rc::Rc,
    sync::{
        atomic::{AtomicIsize, Ordering},
        OnceLock,
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::{SS_EDITCONTROL, SS_LEFT},
        Threading::GetCurrentThreadId,
    },
    UI::{
        Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_SPACE},
        WindowsAndMessaging::*,
    },
};

const TITLE: &str = "HarborDesk · 桌面歌词";
const MIN_WIDTH: i32 = 380;
const MIN_HEIGHT: i32 = 250;
const MAX_LINE_BYTES: usize = 8 * 1024;

static CLASS_REGISTERED: OnceLock<Result<(), u32>> = OnceLock::new();
static LIVE_STATES: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static SELF_CHECK_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

struct WindowState {
    hwnd: HWND,
    current_label: HWND,
    current: HWND,
    next_label: HWND,
    next: HWND,
    status: HWND,
    close_button: HWND,
    last: LyricsUpdate,
}

impl WindowState {
    fn new() -> Self {
        LIVE_STATES.fetch_add(1, Ordering::SeqCst);
        Self {
            hwnd: 0,
            current_label: 0,
            current: 0,
            next_label: 0,
            next: 0,
            status: 0,
            close_button: 0,
            last: LyricsUpdate::loading(),
        }
    }
}

impl Drop for WindowState {
    fn drop(&mut self) {
        LIVE_STATES.fetch_sub(1, Ordering::SeqCst);
    }
}

/// `Rc` phantom statically prevents moving a Win32 owner across GUI threads.
pub(super) struct LyricsWindow {
    state: Box<WindowState>,
    thread_id: u32,
    options: LyricsWindowOptions,
    not_send_or_sync: PhantomData<Rc<()>>,
}

impl LyricsWindow {
    pub(super) fn new(
        owner: OwnerWindow,
        options: LyricsWindowOptions,
    ) -> Result<Self, LyricsWindowError> {
        if options.width < MIN_WIDTH || options.height < MIN_HEIGHT {
            return Err(LyricsWindowError::NativeOperationFailed);
        }
        ensure_class()?;
        let thread_id = unsafe { GetCurrentThreadId() };
        let owner_hwnd = owner as HWND;
        if owner != 0 {
            if unsafe { IsWindow(owner_hwnd) } == 0
                || unsafe { GetWindowThreadProcessId(owner_hwnd, std::ptr::null_mut()) }
                    != thread_id
            {
                return Err(LyricsWindowError::InvalidOwner);
            }
        }
        let mut state = Box::new(WindowState::new());
        let state_ptr: *mut WindowState = &mut *state;
        let class = wide(WINDOW_CLASS);
        let title = wide(TITLE);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN,
                options.left,
                options.top,
                options.width,
                options.height,
                owner_hwnd,
                0,
                GetModuleHandleW(std::ptr::null()),
                state_ptr.cast::<c_void>(),
            )
        };
        if hwnd == 0 {
            return Err(LyricsWindowError::NativeOperationFailed);
        }
        state.hwnd = hwnd;
        let children = unsafe { create_children(hwnd) };
        if children.is_err() {
            unsafe { DestroyWindow(hwnd) };
            return Err(LyricsWindowError::NativeOperationFailed);
        }
        let (current_label, current, next_label, next, status, close_button) = children.unwrap();
        state.current_label = current_label;
        state.current = current;
        state.next_label = next_label;
        state.next = next;
        state.status = status;
        state.close_button = close_button;
        let mut client: RECT = unsafe { zeroed() };
        if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
            unsafe { DestroyWindow(hwnd) };
            return Err(LyricsWindowError::NativeOperationFailed);
        }
        unsafe {
            layout_children(
                &*state,
                client.right - client.left,
                client.bottom - client.top,
            )
        };
        Ok(Self {
            state,
            thread_id,
            options,
            not_send_or_sync: PhantomData,
        })
    }

    pub(super) fn native_handle(&self) -> OwnerWindow {
        if unsafe { GetCurrentThreadId() } != self.thread_id {
            return 0;
        }
        if unsafe { IsWindow(self.state.hwnd) } == 0 {
            0
        } else {
            self.state.hwnd as OwnerWindow
        }
    }

    pub(super) fn is_visible(&self) -> bool {
        if unsafe { GetCurrentThreadId() } != self.thread_id
            || unsafe { IsWindow(self.state.hwnd) } == 0
        {
            return false;
        }
        unsafe { IsWindowVisible(self.state.hwnd) != 0 }
    }

    pub(super) fn show(&mut self) -> Result<(), LyricsWindowError> {
        self.ensure_thread()?;
        let hwnd = self.require_window()?;
        let command = if self.options.show_without_activation {
            SW_SHOWNOACTIVATE
        } else {
            SW_SHOW
        };
        unsafe {
            ShowWindow(hwnd, command);
            let insert_after = if self.options.always_on_top {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            if SetWindowPos(
                hwnd,
                insert_after,
                self.options.left,
                self.options.top,
                self.options.width,
                self.options.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            ) == 0
            {
                return Err(LyricsWindowError::NativeOperationFailed);
            }
        }
        Ok(())
    }

    pub(super) fn close(&mut self) -> Result<(), LyricsWindowError> {
        self.ensure_thread()?;
        let hwnd = self.require_window()?;
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        Ok(())
    }

    pub(super) fn update(&mut self, mut update: LyricsUpdate) -> Result<bool, LyricsWindowError> {
        self.ensure_thread()?;
        let _ = self.require_window()?;
        normalize(&mut update.current);
        normalize(&mut update.next);
        if update == self.state.last {
            return Ok(false);
        }
        if update.current != self.state.last.current {
            set_text(self.state.current, &display_line(&update.current))?;
        }
        if update.next != self.state.last.next {
            set_text(self.state.next, &display_line(&update.next))?;
        }
        if update.hint != self.state.last.hint {
            set_text(self.state.status, hint_text(update.hint))?;
        }
        self.state.last = update;
        Ok(true)
    }

    pub(super) fn pre_translate_message(
        &self,
        message: &mut MSG,
    ) -> Result<bool, LyricsWindowError> {
        self.ensure_thread()?;
        let hwnd = self.require_window()?;
        if message.hwnd != hwnd && unsafe { IsChild(hwnd, message.hwnd) } == 0 {
            return Ok(false);
        }
        if message.message == WM_KEYDOWN && message.wParam as u32 == VK_ESCAPE as u32 {
            unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
            return Ok(true);
        }
        if message.message == WM_KEYDOWN
            && (message.wParam as u32 == VK_RETURN as u32
                || message.wParam as u32 == VK_SPACE as u32)
            && message.hwnd == self.state.close_button
        {
            unsafe { SendMessageW(self.state.close_button, BM_CLICK, 0, 0) };
            return Ok(true);
        }
        Ok(unsafe { IsDialogMessageW(hwnd, message) != 0 })
    }

    fn require_window(&self) -> Result<HWND, LyricsWindowError> {
        if unsafe { IsWindow(self.state.hwnd) } == 0 {
            Err(LyricsWindowError::Closed)
        } else {
            Ok(self.state.hwnd)
        }
    }

    fn ensure_thread(&self) -> Result<(), LyricsWindowError> {
        if unsafe { GetCurrentThreadId() } == self.thread_id {
            Ok(())
        } else {
            Err(LyricsWindowError::WrongThread)
        }
    }
}

impl Drop for LyricsWindow {
    fn drop(&mut self) {
        if unsafe { GetCurrentThreadId() } == self.thread_id
            && unsafe { IsWindow(self.state.hwnd) } != 0
        {
            unsafe { DestroyWindow(self.state.hwnd) };
        }
    }
}

unsafe fn create_children(parent: HWND) -> Result<(HWND, HWND, HWND, HWND, HWND, HWND), ()> {
    let status = create_child(parent, "STATIC", "正在加载歌词…", ids::STATUS, SS_LEFT)?;
    let current_label = create_child(parent, "STATIC", "当前", 0, SS_LEFT)?;
    let current = create_child(
        parent,
        "STATIC",
        "—",
        ids::CURRENT,
        SS_LEFT | SS_EDITCONTROL,
    )?;
    let next_label = create_child(parent, "STATIC", "下一句", 0, SS_LEFT)?;
    let next = create_child(parent, "STATIC", "—", ids::NEXT, SS_LEFT | SS_EDITCONTROL)?;
    let close = create_child(
        parent,
        "BUTTON",
        "关闭歌词",
        ids::CLOSE,
        BS_PUSHBUTTON as u32 | WS_TABSTOP,
    )?;
    // Static labels are exposed in the native accessibility tree; only the
    // close button participates in the tab order.
    Ok((current_label, current, next_label, next, status, close))
}

unsafe fn create_child(
    parent: HWND,
    class_name: &str,
    caption: &str,
    control_id: u32,
    style: u32,
) -> Result<HWND, ()> {
    let class_name = wide(class_name);
    let caption = wide(caption);
    let hwnd = CreateWindowExW(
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
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    if hwnd == 0 {
        Err(())
    } else {
        Ok(hwnd)
    }
}

unsafe fn layout_children(state: &WindowState, width: i32, height: i32) {
    let margin = 16;
    let content_width = (width - margin * 2).max(1);
    let _ = MoveWindow(state.status, margin, 12, content_width, 24, 1);
    let _ = MoveWindow(state.current_label, margin, 46, content_width, 20, 1);
    let _ = MoveWindow(state.current, margin, 66, content_width, 66, 1);
    let _ = MoveWindow(state.next_label, margin, 140, content_width, 20, 1);
    let _ = MoveWindow(
        state.next,
        margin,
        160,
        content_width,
        (height - 220).max(24),
        1,
    );
    let button_width = 112;
    let _ = MoveWindow(
        state.close_button,
        width - margin - button_width,
        height - 42,
        button_width,
        28,
        1,
    );
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCCREATE => {
            let create = &*(lparam as *const CREATESTRUCTW);
            let state = create.lpCreateParams.cast::<WindowState>();
            if state.is_null() {
                return 0;
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_SIZE => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
            if !state.is_null() {
                let mut client: RECT = zeroed();
                if GetClientRect(hwnd, &mut client) != 0 {
                    layout_children(
                        &*state,
                        client.right - client.left,
                        client.bottom - client.top,
                    );
                }
            }
            0
        }
        WM_COMMAND if (wparam & 0xffff) as u32 == ids::CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_KEYDOWN if wparam as u32 == VK_ESCAPE as u32 => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_CLOSE => {
            // A user close dismisses the lyric surface, never the music window.
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut MINMAXINFO);
            info.ptMinTrackSize.x = MIN_WIDTH;
            info.ptMinTrackSize.y = MIN_HEIGHT;
            0
        }
        WM_NCDESTROY => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
            if !state.is_null() {
                (*state).hwnd = 0;
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

fn ensure_class() -> Result<(), LyricsWindowError> {
    match CLASS_REGISTERED.get_or_init(|| unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = wide(WINDOW_CLASS);
        let descriptor = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: 0,
        };
        if RegisterClassExW(&descriptor) != 0 {
            Ok(())
        } else {
            let error = GetLastError();
            if error == ERROR_CLASS_ALREADY_EXISTS {
                Ok(())
            } else {
                Err(error)
            }
        }
    }) {
        Ok(()) => Ok(()),
        Err(_) => Err(LyricsWindowError::NativeOperationFailed),
    }
}

fn set_text(hwnd: HWND, text: &str) -> Result<(), LyricsWindowError> {
    if unsafe { IsWindow(hwnd) } == 0 {
        return Err(LyricsWindowError::Closed);
    }
    let text = wide(text);
    if unsafe { SetWindowTextW(hwnd, text.as_ptr()) } == 0 {
        Err(LyricsWindowError::NativeOperationFailed)
    } else {
        Ok(())
    }
}

fn normalize(value: &mut String) {
    if value.len() > MAX_LINE_BYTES || value.contains('\0') {
        let mut safe = String::with_capacity(value.len().min(MAX_LINE_BYTES));
        for character in value.chars() {
            let character = if character == '\0' {
                '\u{fffd}'
            } else {
                character
            };
            if safe.len() + character.len_utf8() > MAX_LINE_BYTES {
                break;
            }
            safe.push(character);
        }
        *value = safe;
    }
}

fn display_line(value: &str) -> &str {
    if value.is_empty() {
        "—"
    } else {
        value
    }
}

fn hint_text(hint: PlaybackHint) -> &'static str {
    match hint {
        PlaybackHint::Loading => "正在加载歌词…",
        PlaybackHint::NoLyrics => "当前曲目没有歌词",
        PlaybackHint::Playing => "播放中",
        PlaybackHint::Paused => "已暂停",
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

pub(super) fn self_check() -> Result<(), String> {
    if SELF_CHECK_ACTIVE.with(|active| active.replace(true)) {
        return Err("桌面歌词隐藏自检不能重入".to_owned());
    }
    let result = run_self_check();
    SELF_CHECK_ACTIVE.with(|active| active.set(false));
    result
}

fn run_self_check() -> Result<(), String> {
    let thread_id = unsafe { GetCurrentThreadId() };
    let before_live = LIVE_STATES.load(Ordering::SeqCst);
    let mut quit: MSG = unsafe { zeroed() };
    let had_quit_before = unsafe { PeekMessageW(&mut quit, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } != 0;
    let mut options = LyricsWindowOptions::default();
    options.left = -30_000;
    options.top = -30_000;
    options.always_on_top = false;
    options.show_without_activation = true;

    let mut window = LyricsWindow::new(0, options).map_err(|e| e.to_string())?;
    let hwnd = window.native_handle() as HWND;
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return Err("隐藏自检未创建 Win32 歌词窗口".to_owned());
    }
    let active_before = unsafe { GetForegroundWindow() };
    window.show().map_err(|e| e.to_string())?;
    if !window.is_visible() {
        return Err("显示歌词窗口后 WS_VISIBLE 未生效".to_owned());
    }
    let rect = unsafe {
        let mut rect: RECT = zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return Err("隐藏自检无法读取歌词窗口边界".to_owned());
        }
        rect
    };
    if rect.left > -10_000 || rect.top > -10_000 {
        return Err("隐藏自检窗口未停放在屏幕工作区外".to_owned());
    }
    if active_before != 0 && unsafe { GetForegroundWindow() } != active_before {
        return Err("SW_SHOWNOACTIVATE 改变了前台窗口".to_owned());
    }

    let first = LyricsUpdate::playing("第一句 本地测试", "下一句 雨落");
    if !window.update(first.clone()).map_err(|e| e.to_string())? {
        return Err("首次歌词内容更新未触发".to_owned());
    }
    if window.update(first).map_err(|e| e.to_string())? {
        return Err("相同歌词快照重复写入原生控件".to_owned());
    }
    assert_control_text(hwnd, ids::CURRENT, "第一句 本地测试")?;
    assert_control_text(hwnd, ids::NEXT, "下一句 雨落")?;
    assert_control_text(hwnd, ids::STATUS, "播放中")?;

    let mut escape = MSG {
        hwnd,
        message: WM_KEYDOWN,
        wParam: VK_ESCAPE as WPARAM,
        lParam: 0,
        time: 0,
        pt: POINT { x: 0, y: 0 },
    };
    if !window
        .pre_translate_message(&mut escape)
        .map_err(|e| e.to_string())?
    {
        return Err("隐藏自检 Escape 未由宿主消息泵过滤".to_owned());
    }
    if window.is_visible() {
        return Err("Escape 未隐藏歌词窗口".to_owned());
    }
    assert_no_new_quit(had_quit_before)?;

    window.show().map_err(|e| e.to_string())?;
    if !window.is_visible() {
        return Err("第 2 次显示未重开歌词窗口".to_owned());
    }
    window
        .update(LyricsUpdate::paused("暂停时保留", "接下来"))
        .map_err(|e| e.to_string())?;
    assert_control_text(hwnd, ids::STATUS, "已暂停")?;
    assert_control_text(hwnd, ids::CURRENT, "暂停时保留")?;
    let close_button = unsafe { GetDlgItem(hwnd, ids::CLOSE as i32) };
    for key in [VK_RETURN, VK_SPACE] {
        let mut key_message = MSG {
            hwnd: close_button,
            message: WM_KEYDOWN,
            wParam: key as WPARAM,
            lParam: 0,
            time: 0,
            pt: POINT { x: 0, y: 0 },
        };
        if !window
            .pre_translate_message(&mut key_message)
            .map_err(|e| e.to_string())?
            || window.is_visible()
        {
            return Err(format!("关闭按钮键盘消息 {key} 未隐藏歌词窗口"));
        }
        assert_no_new_quit(had_quit_before)?;
        window.show().map_err(|e| e.to_string())?;
    }
    let close_button = unsafe { GetDlgItem(hwnd, ids::CLOSE as i32) };
    unsafe { SendMessageW(close_button, BM_CLICK, 0, 0) };
    if window.is_visible() {
        return Err("关闭歌词按钮命令未隐藏歌词窗口".to_owned());
    }
    assert_no_new_quit(had_quit_before)?;

    window.show().map_err(|e| e.to_string())?;
    window
        .update(LyricsUpdate::no_lyrics())
        .map_err(|e| e.to_string())?;
    assert_control_text(hwnd, ids::STATUS, "当前曲目没有歌词")?;
    window.close().map_err(|e| e.to_string())?;
    if window.is_visible() {
        return Err("API close 未隐藏歌词窗口".to_owned());
    }
    let child_handles = unsafe {
        [
            GetDlgItem(hwnd, ids::CURRENT as i32),
            GetDlgItem(hwnd, ids::NEXT as i32),
            GetDlgItem(hwnd, ids::STATUS as i32),
            GetDlgItem(hwnd, ids::CLOSE as i32),
        ]
    };
    drop(window);
    if unsafe { IsWindow(hwnd) } != 0
        || child_handles
            .iter()
            .any(|handle| unsafe { IsWindow(*handle) } != 0)
    {
        return Err("LyricsWindow::drop 后仍有顶层或子 HWND 存活".to_owned());
    }
    if LIVE_STATES.load(Ordering::SeqCst) != before_live {
        return Err("LyricsWindow::drop 后 owner state 未释放".to_owned());
    }
    if unsafe { GetCurrentThreadId() } != thread_id {
        return Err("隐藏自检离开了 GUI 线程".to_owned());
    }
    assert_no_new_quit(had_quit_before)?;
    Ok(())
}

fn assert_control_text(parent: HWND, id: u32, expected: &str) -> Result<(), String> {
    let child = unsafe { GetDlgItem(parent, id as i32) };
    if child == 0 {
        return Err(format!("隐藏自检缺少歌词控件 {id}"));
    }
    let mut buffer = [0u16; MAX_LINE_BYTES + 1];
    let count = unsafe { GetWindowTextW(child, buffer.as_mut_ptr(), buffer.len() as i32) };
    if count < 0 || String::from_utf16_lossy(&buffer[..count as usize]) != expected {
        return Err(format!("隐藏自检歌词控件 {id} 文本不匹配"));
    }
    Ok(())
}

fn assert_no_new_quit(had_quit_before: bool) -> Result<(), String> {
    let mut msg: MSG = unsafe { zeroed() };
    let has_quit = unsafe { PeekMessageW(&mut msg, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } != 0;
    if has_quit && !had_quit_before {
        Err("歌词窗口关闭向宿主 GUI 消息队列投递了 WM_QUIT".to_owned())
    } else {
        Ok(())
    }
}
