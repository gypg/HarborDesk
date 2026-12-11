//! Native Win32 list, buttons, file picker and event-driven playback polling.

use crate::{
    control_ids as ids,
    queue::{display_track_title, write_silent_wav, AudioTransport, MusicQueue},
    WINDOW_CLASS,
};
use harbor_music_playback::{Playback, PlaybackEventKind, PlaybackStatus};
use std::{
    cell::{Cell, RefCell},
    fs,
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        CreateFontIndirectW, DeleteObject, GetStockObject, UpdateWindow, COLOR_BTNFACE,
        DEFAULT_GUI_FONT, HBRUSH, HFONT,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_DONTADDTORECENT,
            OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
            OPENFILENAMEW,
        },
        Input::KeyboardAndMouse::{
            GetKeyState, VK_CONTROL, VK_DELETE, VK_LEFT, VK_O, VK_RETURN, VK_RIGHT, VK_SPACE,
        },
        WindowsAndMessaging::*,
    },
};

const TITLE: &str = "HarborDesk · 本地音乐";
const TIMER_POLL: usize = 1;
const POLL_INTERVAL_MS: u32 = 120;
const WS_EX_APPWINDOW: u32 = 0x0004_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_TABSTOP_STYLE: u32 = 0x0001_0000;
const WS_VSCROLL_STYLE: u32 = 0x0020_0000;
const LBS_NOTIFY_STYLE: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT_STYLE: u32 = 0x0100;
const LB_RESETCONTENT_MSG: u32 = 0x0184;
const LB_ADDSTRING_MSG: u32 = 0x0180;
const LB_SETCURSEL_MSG: u32 = 0x0186;
const LB_GETCURSEL_MSG: u32 = 0x0188;
const BTN_PUSHBUTTON_STYLE: u32 = 0x0000;
const STATIC_LEFT_STYLE: u32 = 0x0000;

thread_local! {
    static WINDOW: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static MAIN_HWND: Cell<HWND> = const { Cell::new(0) };
}

struct SystemFont(HFONT);
impl SystemFont {
    fn new() -> Self {
        let mut metrics: NONCLIENTMETRICSW = unsafe { zeroed() };
        metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        if unsafe {
            SystemParametersInfoW(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&mut metrics as *mut NONCLIENTMETRICSW).cast(),
                0,
            )
        } != 0
        {
            Self(unsafe { CreateFontIndirectW(&metrics.lfMessageFont) })
        } else {
            Self(0)
        }
    }
    fn handle(&self) -> HFONT {
        if self.0 != 0 {
            self.0
        } else {
            unsafe { GetStockObject(DEFAULT_GUI_FONT) }
        }
    }
}
impl Drop for SystemFont {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { DeleteObject(self.0) };
        }
    }
}

struct Widget {
    font: SystemFont,
    displayed: Vec<harbor_music_library::Track>,
    queue: MusicQueue<NativeTransport>,
    test_mode: bool,
}

struct NativeTransport {
    player: Playback,
}

impl NativeTransport {
    fn new() -> Result<Self, String> {
        Playback::new()
            .map(|player| Self { player })
            .map_err(|error| format!("启动 Windows 音频服务失败：{error}"))
    }
}

impl AudioTransport for NativeTransport {
    fn open(&mut self, path: &Path) -> Result<(), String> {
        self.player
            .open(path)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn play(&mut self) -> Result<(), String> {
        self.player.play().map_err(|error| error.to_string())
    }

    fn pause(&mut self) -> Result<(), String> {
        self.player.pause().map_err(|error| error.to_string())
    }

    fn resume(&mut self) -> Result<(), String> {
        self.player.resume().map_err(|error| error.to_string())
    }

    fn poll(&mut self) -> Result<Option<PlaybackEventKind>, String> {
        self.player
            .poll()
            .map(|event| event.map(|event| event.kind))
            .map_err(|error| error.to_string())
    }

    fn status(&self) -> PlaybackStatus {
        self.player.status()
    }

    fn close(&mut self) {
        self.player.close();
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn control_id(value: u32) -> i32 {
    value as i32
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WINDOW.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn create_control(
    parent: HWND,
    class_name: &str,
    caption: &str,
    id: u32,
    style: u32,
) -> Result<HWND, String> {
    let class_name = wide(class_name);
    let caption = wide(caption);
    let handle = unsafe {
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
            id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if handle == 0 {
        Err(format!(
            "创建音乐面板控件 {id:#x} 失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(handle)
    }
}

fn add_button(parent: HWND, text: &str, id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "BUTTON",
        text,
        id,
        BTN_PUSHBUTTON_STYLE | WS_TABSTOP_STYLE,
    )
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    create_control(
        hwnd,
        "STATIC",
        "播放队列",
        ids::QUEUE_LABEL,
        STATIC_LEFT_STYLE,
    )?;
    create_control(
        hwnd,
        "STATIC",
        "当前曲目：",
        ids::NOW_PLAYING_LABEL,
        STATIC_LEFT_STYLE,
    )?;
    create_control(
        hwnd,
        "STATIC",
        "暂无播放",
        ids::NOW_PLAYING,
        STATIC_LEFT_STYLE,
    )?;
    create_control(
        hwnd,
        "LISTBOX",
        "",
        ids::QUEUE,
        LBS_NOTIFY_STYLE | LBS_NOINTEGRALHEIGHT_STYLE | WS_VSCROLL_STYLE | WS_TABSTOP_STYLE,
    )?;
    add_button(hwnd, "刷新队列", ids::REFRESH)?;
    add_button(hwnd, "添加音乐…", ids::ADD_FILES)?;
    add_button(hwnd, "从队列移除", ids::REMOVE)?;
    add_button(hwnd, "播放选中曲目", ids::PLAY)?;
    add_button(hwnd, "暂停 / 恢复", ids::PAUSE_RESUME)?;
    add_button(hwnd, "上一曲", ids::PREVIOUS)?;
    add_button(hwnd, "下一曲", ids::NEXT)?;
    create_control(hwnd, "STATIC", "", ids::STATUS, STATIC_LEFT_STYLE)?;
    layout_controls(hwnd);
    refresh_list(hwnd);
    update_status(hwnd);
    update_timer(hwnd);
    let font = with_widget(|widget| widget.font.handle()).unwrap_or(0);
    for id in ids::QUEUE..=ids::NOW_PLAYING_LABEL {
        let ctrl = child(hwnd, id);
        if ctrl != 0 && font != 0 {
            unsafe { SendMessageW(ctrl, WM_SETFONT, font as usize, 1) };
        }
    }
    Ok(())
}

fn child(hwnd: HWND, id: u32) -> HWND {
    unsafe { GetDlgItem(hwnd, control_id(id)) }
}

fn move_child(hwnd: HWND, id: u32, x: i32, y: i32, width: i32, height: i32) {
    let target = child(hwnd, id);
    if target != 0 {
        unsafe { MoveWindow(target, x, y, width.max(1), height.max(1), 1) };
    }
}

fn layout_controls(hwnd: HWND) {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let width = (rect.right - rect.left).max(480);
    let height = (rect.bottom - rect.top).max(340);
    let margin = 20;
    let inner_width = width - margin * 2;
    move_child(hwnd, ids::QUEUE_LABEL, margin, 12, 150, 24);
    move_child(hwnd, ids::NOW_PLAYING_LABEL, margin + 150, 13, 85, 22);
    move_child(
        hwnd,
        ids::NOW_PLAYING,
        margin + 235,
        13,
        inner_width - 235,
        22,
    );
    move_child(hwnd, ids::QUEUE, margin, 44, inner_width, height - 164);

    let gap = 10;
    let button_width = (inner_width - gap * 3) / 4;
    let row_one_y = height - 108;
    let row_two_y = height - 64;
    for (position, id) in [ids::REFRESH, ids::ADD_FILES, ids::REMOVE, ids::PLAY]
        .into_iter()
        .enumerate()
    {
        move_child(
            hwnd,
            id,
            margin + position as i32 * (button_width + gap),
            row_one_y,
            button_width,
            34,
        );
    }
    for (position, id) in [ids::PAUSE_RESUME, ids::PREVIOUS, ids::NEXT]
        .into_iter()
        .enumerate()
    {
        move_child(
            hwnd,
            id,
            margin + position as i32 * (button_width + gap),
            row_two_y,
            button_width,
            34,
        );
    }
    move_child(hwnd, ids::STATUS, margin, height - 26, inner_width, 20);
}

fn set_text(hwnd: HWND, id: u32, text: &str) {
    let target = child(hwnd, id);
    if target != 0 {
        let text = wide(text);
        unsafe { SetWindowTextW(target, text.as_ptr()) };
    }
}

fn refresh_list(hwnd: HWND) {
    let list = child(hwnd, ids::QUEUE);
    if list == 0 {
        return;
    }
    // Keep the scroll anchor on explicit refresh. During ordinary playback there are no list messages.
    let top = unsafe { SendMessageW(list, 0x018e, 0, 0) }; // LB_GETTOPINDEX
    let Some((labels, selected, anchor)) = with_widget(|widget| {
        let tracks = widget.queue.tracks();
        let selected = tracks
            .iter()
            .position(|t| Some(t.id()) == widget.queue.selected_id());
        if tracks == widget.displayed.as_slice() {
            return (None, selected, None);
        }
        let anchor = usize::try_from(top)
            .ok()
            .and_then(|i| widget.displayed.get(i))
            .and_then(|old| tracks.iter().position(|t| old.id() == t.id()));
        let mut counts = std::collections::HashMap::new();
        for t in tracks {
            *counts
                .entry(t.title().to_ascii_lowercase())
                .or_insert(0usize) += 1;
        }
        let labels: Vec<String> = tracks
            .iter()
            .map(|t| {
                if counts[&t.title().to_ascii_lowercase()] == 1 {
                    return t.title().to_owned();
                }
                let parent = t
                    .path()
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .unwrap_or("本地目录");
                format!("{} — {}", t.title(), parent)
            })
            .collect();
        widget.displayed = tracks.to_vec();
        (Some(labels), selected, anchor)
    }) else {
        return;
    };
    if let Some(labels) = labels {
        unsafe { SendMessageW(list, LB_RESETCONTENT_MSG, 0, 0) };
        for label in labels {
            let text = wide(&label);
            unsafe { SendMessageW(list, LB_ADDSTRING_MSG, 0, text.as_ptr() as LPARAM) };
        }
    }
    let selected = selected.map_or(-1, |i| i as isize);
    if unsafe { SendMessageW(list, LB_GETCURSEL_MSG, 0, 0) } != selected {
        unsafe { SendMessageW(list, LB_SETCURSEL_MSG, selected as usize, 0) };
    }
    if let Some(row) = anchor {
        unsafe { SendMessageW(list, 0x0197, row, 0) };
    } // LB_SETTOPINDEX
}

fn update_status(hwnd: HWND) {
    let status = with_widget(|widget| {
        let active = widget
            .queue
            .active_id()
            .and_then(|id| widget.queue.tracks().iter().find(|track| track.id() == id))
            .map(|track| display_track_title(track, widget.queue.tracks()))
            .unwrap_or_else(|| "暂无播放".into());
        (widget.queue.status_text().to_owned(), active)
    });
    if let Some((status, active)) = status {
        set_text(hwnd, ids::STATUS, &status);
        set_text(hwnd, ids::NOW_PLAYING, &active);
    }
}

fn update_timer(hwnd: HWND) {
    unsafe { KillTimer(hwnd, TIMER_POLL) };
    let polling = with_widget(|widget| widget.queue.needs_poll()).unwrap_or(false);
    if polling && unsafe { SetTimer(hwnd, TIMER_POLL, POLL_INTERVAL_MS, None) } == 0 {
        with_widget(|widget| {
            widget
                .queue
                .show_error("无法启动播放事件计时器；请重试播放。");
            widget.queue.close();
        });
        update_status(hwnd);
    }
}

fn update_controls(hwnd: HWND) {
    refresh_list(hwnd);
    update_status(hwnd);
    update_timer(hwnd);
}

fn parse_file_dialog_buffer(buffer: &[u16]) -> Vec<PathBuf> {
    let fields: Vec<Vec<u16>> = buffer
        .split(|unit| *unit == 0)
        .take_while(|field| !field.is_empty())
        .map(<[u16]>::to_vec)
        .collect();
    if fields.len() == 1 {
        return vec![PathBuf::from(std::ffi::OsString::from_wide(&fields[0]))];
    }
    if fields.len() < 2 {
        return Vec::new();
    }
    let directory = PathBuf::from(std::ffi::OsString::from_wide(&fields[0]));
    fields[1..]
        .iter()
        .map(|name| directory.join(std::ffi::OsString::from_wide(name)))
        .collect()
}

fn choose_files(hwnd: HWND) -> Result<Option<Vec<PathBuf>>, String> {
    let mut buffer = vec![0u16; 65_536];
    let filter = wide(
        "音频文件\0*.mp3;*.m4a;*.m4b;*.aac;*.flac;*.wav;*.wave;*.ogg;*.oga;*.opus;*.wma;*.aif;*.aiff;*.alac;*.amr\0所有文件\0*.*\0\0",
    );
    let title = wide("添加本地音乐文件到播放队列");
    let mut dialog: OPENFILENAMEW = unsafe { zeroed() };
    dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = hwnd;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrTitle = title.as_ptr();
    dialog.Flags = OFN_EXPLORER
        | OFN_ALLOWMULTISELECT
        | OFN_FILEMUSTEXIST
        | OFN_PATHMUSTEXIST
        | OFN_HIDEREADONLY
        | OFN_NOCHANGEDIR
        | OFN_DONTADDTORECENT;
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("打开音乐文件选择器失败：{error:#x}"))
        };
    }
    let paths = parse_file_dialog_buffer(&buffer);
    Ok((!paths.is_empty()).then_some(paths))
}

fn selected_list_index(hwnd: HWND) -> Option<usize> {
    let index = unsafe { SendMessageW(child(hwnd, ids::QUEUE), LB_GETCURSEL_MSG, 0, 0) };
    (index >= 0).then_some(index as usize)
}

fn select_list_index(hwnd: HWND) {
    if let Some(index) = selected_list_index(hwnd) {
        with_widget(|widget| {
            if let Err(error) = widget.queue.select_index(index) {
                widget.queue.show_error(error);
            }
        });
        update_status(hwnd);
    }
}

fn add_selected_files(hwnd: HWND) {
    match choose_files(hwnd) {
        Ok(Some(paths)) => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.add_files(paths) {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        Ok(None) => {}
        Err(error) => {
            with_widget(|widget| widget.queue.show_error(error));
            update_status(hwnd);
        }
    }
}

fn command(hwnd: HWND, id: u32) -> bool {
    match id {
        ids::REFRESH => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.refresh() {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::ADD_FILES => add_selected_files(hwnd),
        ids::REMOVE => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.remove_selected() {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::PLAY => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.play_selected() {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::PAUSE_RESUME => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.toggle_pause() {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::PREVIOUS | ids::NEXT => {
            with_widget(|widget| {
                let result = if id == ids::PREVIOUS {
                    widget.queue.previous()
                } else {
                    widget.queue.next()
                };
                if let Err(error) = result {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        _ => return false,
    }
    true
}

fn is_descendant_or_owner(hwnd: HWND, target: HWND) -> bool {
    target == hwnd || (target != 0 && unsafe { IsChild(hwnd, target) } != 0)
}

fn keyboard_action(hwnd: HWND, target: HWND, key: WPARAM) -> bool {
    if !is_descendant_or_owner(hwnd, target) {
        return false;
    }
    let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
    if ctrl {
        match key as u16 {
            VK_O => return command(hwnd, ids::ADD_FILES),
            VK_LEFT => return command(hwnd, ids::PREVIOUS),
            VK_RIGHT => return command(hwnd, ids::NEXT),
            VK_SPACE => return command(hwnd, ids::PAUSE_RESUME),
            _ => {}
        }
    }
    if target == child(hwnd, ids::QUEUE) {
        match key as u16 {
            VK_RETURN => return command(hwnd, ids::PLAY),
            VK_DELETE => return command(hwnd, ids::REMOVE),
            _ => {}
        }
    }
    false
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
                with_widget(|widget| widget.queue.show_error(error));
                -1
            }
        },
        WM_GETMINMAXINFO if lparam != 0 => {
            let limits = unsafe { &mut *(lparam as *mut MINMAXINFO) };
            let mut min = RECT {
                left: 0,
                top: 0,
                right: 520,
                bottom: 350,
            };
            unsafe { AdjustWindowRectEx(&mut min, WS_OVERLAPPEDWINDOW, 0, WS_EX_APPWINDOW) };
            limits.ptMinTrackSize.x = min.right - min.left;
            limits.ptMinTrackSize.y = min.bottom - min.top;
            0
        }
        WM_SIZE => {
            layout_controls(hwnd);
            0
        }
        WM_COMMAND => {
            let id = (wparam as u32) & 0xffff;
            let notification = ((wparam as u32) >> 16) & 0xffff;
            if id == ids::QUEUE && notification == 1 {
                select_list_index(hwnd);
            } else if notification == 0 && command(hwnd, id) {
                return 0;
            }
            0
        }
        WM_TIMER if wparam == TIMER_POLL => {
            let (polling, changed) = with_widget(|widget| {
                let changed = if widget.queue.needs_poll() {
                    widget.queue.poll_changed().unwrap_or_else(|error| {
                        widget.queue.show_error(error);
                        widget.queue.close();
                        true
                    })
                } else {
                    false
                };
                (widget.queue.needs_poll(), changed)
            })
            .unwrap_or((false, false));
            if !polling {
                unsafe { KillTimer(hwnd, TIMER_POLL) };
            }
            if changed {
                refresh_list(hwnd);
                update_status(hwnd);
            }
            0
        }
        WM_KEYDOWN if keyboard_action(hwnd, hwnd, wparam) => 0,
        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            unsafe { KillTimer(hwnd, TIMER_POLL) };
            with_widget(|widget| widget.queue.close());
            let post_quit = with_widget(|widget| !widget.test_mode).unwrap_or(false);
            if post_quit {
                unsafe { PostQuitMessage(0) };
            }
            0
        }
        WM_NCDESTROY => {
            let result = unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            WINDOW.with(|slot| {
                slot.borrow_mut().take();
            });
            MAIN_HWND.with(|slot| slot.set(0));
            result
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn register_window_class() -> Result<(), String> {
    let class_name = wide(WINDOW_CLASS);
    let module = unsafe { GetModuleHandleW(null()) };
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module,
        hIcon: 0,
        hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        let error = unsafe { GetLastError() };
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("注册音乐面板窗口类失败：Win32 {error}"));
        }
    }
    Ok(())
}

fn create_window(
    profile_dir: Option<&Path>,
    test_mode: bool,
    visible: bool,
) -> Result<HWND, String> {
    register_window_class()?;
    let player = NativeTransport::new()?;
    let queue = match profile_dir {
        Some(profile) => MusicQueue::open_in(profile, player)?,
        None => MusicQueue::open_default(player)?,
    };
    WINDOW.with(|slot| {
        *slot.borrow_mut() = Some(Widget {
            font: SystemFont::new(),
            queue,
            test_mode,
            displayed: Vec::new(),
        });
    });
    let class_name = wide(WINDOW_CLASS);
    let title = wide(TITLE);
    let module = unsafe { GetModuleHandleW(null()) };
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            780,
            560,
            0,
            0,
            module,
            null(),
        )
    };
    if hwnd == 0 {
        WINDOW.with(|slot| {
            slot.borrow_mut().take();
        });
        return Err(format!(
            "创建本地音乐窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    MAIN_HWND.with(|slot| slot.set(hwnd));
    if visible {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            SetForegroundWindow(hwnd);
        }
    }
    Ok(hwnd)
}

fn message_loop() -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "本地音乐窗口消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            let window = MAIN_HWND.with(Cell::get);
            if window != 0 {
                if message.message == WM_KEYDOWN
                    && keyboard_action(window, message.hwnd, message.wParam)
                {
                    continue;
                }
                if IsDialogMessageW(window, &message) != 0 {
                    continue;
                }
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

pub(super) fn run() -> Result<(), String> {
    let hwnd = create_window(None, false, true)?;
    let result = message_loop();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    result
}

pub(super) fn self_check() -> Result<(), String> {
    let temp = SelfCheckDir::new()?;
    let profile = temp.0.join("LOCALAPPDATA").join("HarborDesk").join("Music");
    let media_dir = temp.0.join("fixtures");
    fs::create_dir_all(&media_dir).map_err(|error| error.to_string())?;
    let media_path = media_dir.join("keyboard-play.wav");
    write_silent_wav(&media_path).map_err(|error| error.to_string())?;
    let hwnd = create_window(Some(&profile), true, false)?;
    let check = (|| {
        for id in [
            ids::QUEUE,
            ids::REFRESH,
            ids::ADD_FILES,
            ids::REMOVE,
            ids::PLAY,
            ids::PAUSE_RESUME,
            ids::PREVIOUS,
            ids::NEXT,
            ids::STATUS,
            ids::NOW_PLAYING,
            ids::QUEUE_LABEL,
            ids::NOW_PLAYING_LABEL,
        ] {
            if child(hwnd, id) == 0 {
                return Err(format!("隐藏音乐窗口缺少控件 {id:#x}"));
            }
        }
        if with_widget(|widget| widget.queue.needs_poll()).unwrap_or(true) {
            return Err("空闲音乐队列不应启用事件轮询".into());
        }
        with_widget(|widget| widget.queue.add_files([&media_path]))
            .ok_or("音乐窗口自检状态缺失")?
            .map_err(|error| format!("导入临时静音 WAV 失败：{error}"))?;
        with_widget(|widget| widget.queue.select_index(0))
            .ok_or("音乐窗口自检状态缺失")?
            .map_err(|error| format!("选择临时静音 WAV 失败：{error}"))?;
        if !keyboard_action(hwnd, child(hwnd, ids::QUEUE), VK_RETURN as usize) {
            return Err("队列焦点下的 Enter 未触发播放命令".into());
        }
        if !with_widget(|widget| widget.queue.needs_poll() && widget.queue.active_id().is_some())
            .unwrap_or(false)
        {
            return Err("Enter 播放后未进入异步加载状态".into());
        }
        Ok(())
    })();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
    check?;
    if unsafe { IsWindow(hwnd) } != 0 || MAIN_HWND.with(Cell::get) != 0 {
        return Err("关闭隐藏的音乐面板未释放原生窗口".into());
    }
    let released_path = media_path.with_file_name("keyboard-play-released.wav");
    fs::rename(&media_path, &released_path)
        .map_err(|error| format!("关闭后临时 WAV 仍被占用：{error}"))?;
    fs::remove_file(&released_path)
        .map_err(|error| format!("清理已释放的临时 WAV 失败：{error}"))?;
    harbor_music_playback::self_check()?;
    Ok(())
}

struct SelfCheckDir(PathBuf);

impl SelfCheckDir {
    fn new() -> Result<Self, String> {
        for attempt in 0..100 {
            let path = std::env::temp_dir().join(format!(
                "harbor-music-panel-native-check-{}-{attempt}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("创建临时音乐面板目录失败：{error}")),
            }
        }
        Err("无法创建唯一的临时音乐面板目录".into())
    }
}

impl Drop for SelfCheckDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_select_dialog_buffer_parses_single_and_multiple_files() {
        let single = [
            "C:\\音频\\一.wav\0\0".encode_utf16().collect::<Vec<_>>(),
            vec![0; 4],
        ]
        .concat();
        assert_eq!(
            parse_file_dialog_buffer(&single),
            [PathBuf::from("C:\\音频\\一.wav")]
        );
        let multi: Vec<u16> = "C:\\音频\0一.wav\0二.wav\0\0".encode_utf16().collect();
        assert_eq!(
            parse_file_dialog_buffer(&multi),
            [
                PathBuf::from("C:\\音频\\一.wav"),
                PathBuf::from("C:\\音频\\二.wav")
            ]
        );
    }
}
