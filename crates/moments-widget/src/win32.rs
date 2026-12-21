//! Native window, profile controls, file picker/drop handling and frame paint.

use crate::control_ids as ids;
use harbor_moments_library::{Availability, Library, MediaKind as LibraryKind};
use harbor_moments_playback::{source_crop, Controller, MediaFrame, MediaKind, Update};
use harbor_widget_layout::{
    instance::{acquire, Instance},
    native::{self, ControlFonts, FontRole},
    Kind, PositionStore, Prefs, Store as LayoutStore,
};
use std::{
    cell::RefCell,
    fs,
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        BeginPaint, DrawTextW, EndPaint, FillRect, GetSysColor, GetSysColorBrush, InvalidateRect,
        SetBkMode, SetTextColor, StretchDIBits, UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        COLOR_GRAYTEXT, COLOR_WINDOW, DIB_RGB_COLORS, DT_CENTER, DT_VCENTER, DT_WORDBREAK,
        PAINTSTRUCT, SRCCOPY, TRANSPARENT,
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::{SS_LEFT, SS_NOPREFIX},
    },
    UI::{
        Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_DONTADDTORECENT,
            OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
            OPENFILENAMEW,
        },
        HiDpi::{
            GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_O, VK_SHIFT, VK_SPACE},
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.Moments.v1";
const TITLE: &str = "HarborDesk · 时光相册";
const BASE: [i32; 2] = [900, 640];
const WM_APP_FRAME: u32 = WM_APP + 61;
const TIMER_ROTATE: usize = 1;
const PHOTO_INTERVAL: Duration = Duration::from_secs(8);
const PANEL_X: i32 = 256;
const PANEL_Y: i32 = 64;
const PANEL_W: i32 = 632;
const PANEL_H: i32 = 520;

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
}

struct Widget {
    style_identity: Option<harbor_widget_style::runtime::Identity>,
    library: Library,
    layout: Option<LayoutStore>,
    prefs: Prefs,
    position: Option<PositionStore>,
    controller: Option<Controller>,
    generation: u64,
    frame: Option<Arc<MediaFrame>>,
    status: String,
    fonts: Option<ControlFonts>,
    font_scale: Option<f32>,
    user_paused: bool,
    minimized: bool,
    photo_deadline: Option<Instant>,
    photo_remaining: Option<Duration>,
    completed_loops: u64,
    test_mode: bool,
}

impl Widget {
    fn open_at(data_dir: &Path, test_mode: bool) -> Result<Self, String> {
        let library = Library::open_in(data_dir).map_err(|error| error.to_string())?;
        let position = match PositionStore::open_in(data_dir) {
            Ok(position) => Some(position),
            Err(_) => None,
        };
        let layout_dir = data_dir.join("WidgetLayout");
        let (layout, prefs, status) = match LayoutStore::open_in(&layout_dir, Kind::Moments) {
            Ok(layout) => {
                let prefs = layout.prefs();
                (Some(layout), prefs, String::new())
            }
            Err(error) => (
                None,
                Prefs::default(),
                format!("组件锁定/缩放只读：{error}"),
            ),
        };
        let mut widget = Self {
            style_identity: if test_mode {
                None
            } else {
                Some(harbor_widget_style::runtime::Identity::new(
                    data_dir,
                    harbor_widget_style::Kind::Moments,
                    "primary",
                )?)
            },
            library,
            layout,
            prefs,
            position,
            controller: None,
            generation: 0,
            frame: None,
            status,
            fonts: None,
            font_scale: None,
            user_paused: false,
            minimized: false,
            photo_deadline: None,
            photo_remaining: None,
            completed_loops: 0,
            test_mode,
        };
        widget.update_selection_status();
        Ok(widget)
    }

    fn blocked(&self) -> bool {
        self.user_paused || self.minimized
    }

    fn update_selection_status(&mut self) {
        if let Some(item) = self.library.current() {
            let availability = match item.availability() {
                Availability::Available => "",
                Availability::Missing => " · 文件不存在",
                Availability::NotAFile => " · 不是文件",
                Availability::Inaccessible => " · 无法读取",
            };
            let name = item
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("未命名文件");
            self.status = format!("{} · {}{}", name, kind_caption(item.kind()), availability);
        } else if self.library.is_read_only() {
            self.status = format!("资料库只读：{:?}", self.library.mode());
        } else {
            self.status = "资料库为空。添加本地照片或视频，或拖放文件到此窗口。".into();
        }
    }

    fn save_layout(&mut self, next: Prefs) -> Result<(), String> {
        let Some(layout) = self.layout.as_mut() else {
            return Err("组件布局设置为只读".into());
        };
        match layout.save(next) {
            Ok(()) => {
                self.prefs = next;
                Ok(())
            }
            Err(error) => {
                self.layout = None;
                self.status = format!("组件锁定/缩放只读：{error}");
                Err(error)
            }
        }
    }
}

fn kind_caption(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::Photo => "照片",
        LibraryKind::Video => "视频",
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn id(value: u32) -> i32 {
    value as i32
}

fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WIDGET.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn data_directory() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("HarborDesk").join("Moments"))
        .ok_or_else(|| "找不到有效的 LOCALAPPDATA 时光相册配置目录".into())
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
            "创建时光相册控件 {control_id:#x} 失败：{}",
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

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let controls = [
        add_button(hwnd, "添加照片/视频…", ids::ADD_FILES)?,
        add_button(hwnd, "上一项", ids::PREVIOUS)?,
        add_button(hwnd, "下一项", ids::NEXT)?,
        add_button(hwnd, "暂停", ids::PLAY_PAUSE)?,
        add_button(hwnd, "从清单移除", ids::REMOVE)?,
    ];
    let list = create_control(
        hwnd,
        "LISTBOX",
        "",
        ids::MEDIA_LIST,
        LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32 | WS_VSCROLL | WS_TABSTOP,
    )?;
    let status = create_control(
        hwnd,
        "STATIC",
        "",
        ids::STATUS,
        (SS_LEFT | SS_NOPREFIX) as u32,
    )?;
    let _ = (controls, list, status);
    rebuild_fonts(hwnd);
    layout_controls(hwnd);
    refresh_list(hwnd);
    update_status_control(hwnd);
    Ok(())
}

fn rebuild_fonts(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    if with_widget(|widget| {
        widget
            .font_scale
            .is_some_and(|old| (old - scale).abs() < f32::EPSILON)
    })
    .unwrap_or(false)
    {
        return;
    }
    let fonts = ControlFonts::new(scale);
    for control_id in [
        ids::ADD_FILES,
        ids::PREVIOUS,
        ids::NEXT,
        ids::PLAY_PAUSE,
        ids::REMOVE,
        ids::MEDIA_LIST,
    ] {
        fonts.apply(unsafe { GetDlgItem(hwnd, id(control_id)) }, FontRole::Body);
    }
    fonts.apply(
        unsafe { GetDlgItem(hwnd, id(ids::STATUS)) },
        FontRole::Caption,
    );
    let old = with_widget(|widget| {
        widget.font_scale = Some(scale);
        widget.fonts.replace(fonts)
    })
    .flatten();
    drop(old);
}

fn place(hwnd: HWND, control_id: u32, x: i32, y: i32, w: i32, h: i32, scale: f32) {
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
            px(w, scale).max(1),
            px(h, scale).max(1),
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn layout_controls(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    place(hwnd, ids::ADD_FILES, 16, 16, 142, 36, scale);
    place(hwnd, ids::PREVIOUS, 168, 16, 78, 36, scale);
    place(hwnd, ids::NEXT, 256, 16, 78, 36, scale);
    place(hwnd, ids::PLAY_PAUSE, 344, 16, 96, 36, scale);
    place(hwnd, ids::REMOVE, 450, 16, 130, 36, scale);
    place(hwnd, ids::MEDIA_LIST, 16, 64, 224, 520, scale);
    place(hwnd, ids::STATUS, 16, 600, 868, 24, scale);
}

fn panel_rect(hwnd: HWND) -> RECT {
    let scale = native::client_scale(hwnd, BASE);
    RECT {
        left: px(PANEL_X, scale),
        top: px(PANEL_Y, scale),
        right: px(PANEL_X + PANEL_W, scale),
        bottom: px(PANEL_Y + PANEL_H, scale),
    }
}

fn list_row(item: &harbor_moments_library::MediaItem, duplicate_name: bool) -> String {
    let availability = match item.availability() {
        Availability::Available => "",
        Availability::Missing => " [丢失]",
        Availability::NotAFile => " [非文件]",
        Availability::Inaccessible => " [不可读]",
    };
    let name = item
        .path()
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("未命名文件");
    let name = if duplicate_name {
        let parent = item
            .path()
            .parent()
            .map(|value| value.to_string_lossy())
            .unwrap_or_else(|| std::borrow::Cow::Borrowed("未知目录"));
        format!("{name}  ·  {parent}")
    } else {
        name.to_owned()
    };
    format!("{}  ·  {}{}", name, kind_caption(item.kind()), availability)
}

fn refresh_list(hwnd: HWND) {
    let (rows, current) = with_widget(|widget| {
        let items = widget.library.items();
        (
            items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    let file_name = item.path().file_name();
                    let duplicate_name = file_name.is_some_and(|file_name| {
                        items.iter().enumerate().any(|(other_index, other)| {
                            index != other_index && other.path().file_name() == Some(file_name)
                        })
                    });
                    list_row(item, duplicate_name)
                })
                .collect::<Vec<_>>(),
            widget.library.current_index(),
        )
    })
    .unwrap_or_default();
    let list = unsafe { GetDlgItem(hwnd, id(ids::MEDIA_LIST)) };
    if list == 0 {
        return;
    }
    unsafe {
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        for row in rows {
            let row = wide(&row);
            SendMessageW(list, LB_ADDSTRING, 0, row.as_ptr() as LPARAM);
        }
        if let Some(current) = current {
            SendMessageW(list, LB_SETCURSEL, current, 0);
        }
    }
}

fn update_status_control(hwnd: HWND) {
    let status = with_widget(|widget| widget.status.clone()).unwrap_or_default();
    let text = wide(&status);
    unsafe { SetWindowTextW(GetDlgItem(hwnd, id(ids::STATUS)), text.as_ptr()) };
}

fn set_status(hwnd: HWND, status: String) {
    with_widget(|widget| widget.status = status);
    update_status_control(hwnd);
}

fn apply_blocked_change(hwnd: HWND, was_blocked: bool) {
    let Some(blocked) = with_widget(|widget| {
        let blocked = widget.blocked();
        let remaining = if blocked && !was_blocked {
            widget
                .photo_deadline
                .take()
                .map(|deadline| deadline.saturating_duration_since(Instant::now()))
        } else {
            None
        };
        if remaining.is_some() {
            widget.photo_remaining = remaining;
        }
        let deadline = if !blocked && was_blocked {
            widget
                .photo_remaining
                .take()
                .map(|left| Instant::now() + left)
        } else {
            None
        };
        if deadline.is_some() {
            widget.photo_deadline = deadline;
        }
        if let Some(controller) = widget.controller.as_ref() {
            controller.set_paused(blocked);
        }
        blocked
    }) else {
        return;
    };
    let caption = if blocked { "播放" } else { "暂停" };
    let caption = wide(caption);
    unsafe { SetWindowTextW(GetDlgItem(hwnd, id(ids::PLAY_PAUSE)), caption.as_ptr()) };
    arm_rotation(hwnd);
}

fn effective_dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}

fn save_position(hwnd: HWND) {
    let test_mode = with_widget(|widget| widget.test_mode).unwrap_or(true);
    if test_mode || unsafe { IsIconic(hwnd) } != 0 {
        return;
    }
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let _ = with_widget(|widget| {
        if let Some(position) = widget.position.as_mut() {
            if position.get() != Some((rect.left, rect.top)) {
                if let Err(error) = position.save((rect.left, rect.top)) {
                    widget.status = format!("窗口位置未保存：{error}");
                }
            }
        }
    });
    update_status_control(hwnd);
}

fn apply_layout_choice(hwnd: HWND, command_id: u32) -> bool {
    if harbor_widget_style::native::runtime::is_attached(hwnd) {
        let old = with_widget(|w| w.prefs).unwrap_or_default();
        if let Some(next) = native::choice(old, command_id) {
            if let Err(error) = harbor_widget_style::native::runtime::set_layout(hwnd, next) {
                with_widget(|w| w.status = error);
            }
            return true;
        }
    }
    let Some((next, saved)) = with_widget(|widget| {
        let Some(next) = native::choice(widget.prefs, command_id) else {
            return None;
        };
        Some((next, widget.save_layout(next).is_ok()))
    })
    .flatten() else {
        return false;
    };
    if !saved {
        sync_menu(hwnd);
        update_status_control(hwnd);
        return true;
    }
    if command_id != native::LOCK {
        let mut old: RECT = unsafe { zeroed() };
        let anchor = if unsafe { GetWindowRect(hwnd, &mut old) } != 0 {
            Some((old.left, old.top))
        } else {
            None
        };
        if let Err(error) = native::rescale(hwnd, BASE, next, anchor, effective_dpi(hwnd)) {
            set_status(hwnd, format!("缩放已保存；窗口调整失败：{error}"));
        } else {
            rebuild_fonts(hwnd);
            layout_controls(hwnd);
            save_position(hwnd);
        }
    }
    sync_menu(hwnd);
    true
}

fn sync_menu(hwnd: HWND) {
    let (prefs, writable) =
        with_widget(|widget| (widget.prefs, widget.layout.is_some())).unwrap_or_default();
    native::sync_menu(hwnd, prefs, writable);
}

fn start_current(hwnd: HWND) {
    unsafe { KillTimer(hwnd, TIMER_ROTATE) };
    let Some(()) = with_widget(|widget| {
        widget.frame = None;
        widget.photo_deadline = None;
        widget.photo_remaining = None;
        widget.completed_loops = 0;
        widget.update_selection_status();
        if let Some(controller) = widget.controller.as_ref() {
            let generation = match widget.library.current() {
                Some(item) => controller.select(
                    item.path().to_path_buf(),
                    match item.kind() {
                        LibraryKind::Photo => MediaKind::Photo,
                        LibraryKind::Video => MediaKind::Video,
                    },
                    widget.blocked(),
                ),
                None => controller.clear(),
            };
            widget.generation = generation;
        }
    }) else {
        return;
    };
    update_status_control(hwnd);
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

fn after_library_change(hwnd: HWND) {
    refresh_list(hwnd);
    start_current(hwnd);
}

fn step_library(hwnd: HWND, forward: bool) {
    let outcome = with_widget(|widget| {
        if forward {
            widget.library.next()
        } else {
            widget.library.previous()
        }
    });
    match outcome {
        Some(Ok(true)) => after_library_change(hwnd),
        Some(Ok(false)) => {}
        Some(Err(error)) => set_status(hwnd, format!("切换媒体失败：{error}")),
        None => {}
    }
}

fn select_library_index(hwnd: HWND, index: usize) {
    let result = with_widget(|widget| widget.library.select(index));
    match result {
        Some(Ok(true)) => after_library_change(hwnd),
        Some(Ok(false)) => {}
        Some(Err(error)) => set_status(hwnd, format!("选择媒体失败：{error}")),
        None => {}
    }
}

fn set_user_paused(hwnd: HWND, paused: bool) {
    let was_blocked = with_widget(|widget| {
        let old = widget.blocked();
        widget.user_paused = paused;
        old
    })
    .unwrap_or(false);
    apply_blocked_change(hwnd, was_blocked);
}

fn toggle_pause(hwnd: HWND) {
    let paused = with_widget(|widget| !widget.user_paused).unwrap_or(false);
    set_user_paused(hwnd, paused);
}

fn remove_current(hwnd: HWND) {
    let outcome = with_widget(|widget| widget.library.remove_current());
    match outcome {
        Some(Ok(true)) => after_library_change(hwnd),
        Some(Ok(false)) => set_status(hwnd, "清单中没有可移除的媒体。".into()),
        Some(Err(error)) => set_status(hwnd, format!("从清单移除失败：{error}")),
        None => {}
    }
}

fn import_paths(hwnd: HWND, paths: &[PathBuf]) -> bool {
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return false;
    }
    let outcome = with_widget(|widget| widget.library.import_paths(paths));
    match outcome {
        Some(Ok(report)) => {
            if report.added != 0 {
                after_library_change(hwnd);
            }
            set_status(
                hwnd,
                format!(
                    "已添加 {} 项；重复 {}、不支持 {}、路径无效 {}、超限 {}。",
                    report.added,
                    report.duplicates,
                    report.unsupported,
                    report.non_absolute + report.too_long,
                    report.limit_reached
                ),
            );
            true
        }
        Some(Err(error)) => {
            set_status(hwnd, format!("添加媒体失败：{error}"));
            false
        }
        None => false,
    }
}

fn parse_file_dialog_buffer(buffer: &[u16]) -> Vec<PathBuf> {
    let fields: Vec<Vec<u16>> = buffer
        .split(|&unit| unit == 0)
        .take_while(|field| !field.is_empty())
        .map(<[u16]>::to_vec)
        .collect();
    if fields.is_empty() {
        return Vec::new();
    }
    if fields.len() == 1 {
        return vec![PathBuf::from(std::ffi::OsString::from_wide(&fields[0]))];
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
        "照片和视频\0*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp;*.tif;*.tiff;*.heic;*.heif;*.mp4;*.m4v;*.mov;*.wmv;*.avi;*.mkv;*.webm\0所有文件\0*.*\0\0",
    );
    let title = wide("添加照片或视频到时光相册");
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
            Err(format!("打开文件选择器失败：{error:#x}"))
        };
    }
    let paths = parse_file_dialog_buffer(&buffer);
    Ok((!paths.is_empty()).then_some(paths))
}

fn select_files_dialog(hwnd: HWND) {
    match choose_files(hwnd) {
        Ok(Some(paths)) => {
            let _ = import_paths(hwnd, &paths);
        }
        Ok(None) => {}
        Err(error) => set_status(hwnd, error),
    }
}

struct DropHandle(HDROP);
impl Drop for DropHandle {
    fn drop(&mut self) {
        unsafe { DragFinish(self.0) }
    }
}

fn dropped_paths(handle: HDROP) -> Vec<PathBuf> {
    let _finish = DropHandle(handle);
    let count = unsafe { DragQueryFileW(handle, u32::MAX, null_mut(), 0) };
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let length = unsafe { DragQueryFileW(handle, index, null_mut(), 0) };
        if length == 0 {
            continue;
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let copied =
            unsafe { DragQueryFileW(handle, index, buffer.as_mut_ptr(), buffer.len() as u32) };
        if copied != 0 {
            paths.push(PathBuf::from(std::ffi::OsString::from_wide(
                &buffer[..copied as usize],
            )));
        }
    }
    paths
}

fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = unsafe { zeroed() };
    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
    if dc == 0 {
        return;
    }
    let mut client: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut client) };
    let brush = unsafe { GetSysColorBrush(COLOR_WINDOW) };
    if !harbor_widget_style::native::paint(hwnd, hwnd, dc) {
        unsafe { FillRect(dc, &client, brush) };
    }
    let target = panel_rect(hwnd);
    let frame = with_widget(|widget| widget.frame.clone()).flatten();
    if let Some(frame) = frame {
        let dest_w = target.right.saturating_sub(target.left).max(1) as u32;
        let dest_h = target.bottom.saturating_sub(target.top).max(1) as u32;
        if let Some([sx, sy, sw, sh]) =
            source_crop([frame.width(), frame.height()], [dest_w, dest_h])
        {
            let mut info: BITMAPINFO = unsafe { zeroed() };
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: frame.width() as i32,
                biHeight: -(frame.height() as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: (frame.width() * frame.height() * 4) as u32,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            unsafe {
                StretchDIBits(
                    dc,
                    target.left,
                    target.top,
                    dest_w as i32,
                    dest_h as i32,
                    sx as i32,
                    sy as i32,
                    sw as i32,
                    sh as i32,
                    frame.pixels_bgra().as_ptr().cast(),
                    &info,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            }
        }
    } else {
        let hint = with_widget(|widget| widget.status.clone()).unwrap_or_default();
        let hint = wide(&hint);
        let mut area = target;
        unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, GetSysColor(COLOR_GRAYTEXT));
            DrawTextW(
                dc,
                hint.as_ptr(),
                -1,
                &mut area,
                DT_CENTER | DT_VCENTER | DT_WORDBREAK,
            );
        }
    }
    unsafe { EndPaint(hwnd, &ps) };
}

fn process_frame_message(hwnd: HWND) {
    let update = with_widget(|widget| widget.controller.as_ref().and_then(Controller::take_latest))
        .flatten();
    match update {
        Some(Update::Frame {
            generation,
            frame,
            serial,
            completed_loops,
        }) => {
            let (accepted, is_video, looped) = with_widget(|widget| {
                if generation != widget.generation {
                    return (false, false, false);
                }
                let is_video = widget
                    .library
                    .current()
                    .is_some_and(|item| item.kind() == LibraryKind::Video);
                let looped = is_video && completed_loops > widget.completed_loops;
                widget.completed_loops = completed_loops;
                widget.frame = Some(frame);
                if !is_video && serial == 1 && widget.library.items().len() > 1 {
                    widget.photo_remaining = Some(PHOTO_INTERVAL);
                    if !widget.blocked() {
                        widget.photo_deadline = Some(Instant::now() + PHOTO_INTERVAL);
                    }
                }
                (true, is_video, looped)
            })
            .unwrap_or_default();
            if !accepted {
                return;
            }
            if !is_video && serial == 1 {
                arm_rotation(hwnd);
            }
            unsafe { InvalidateRect(hwnd, null(), 0) };
            if is_video
                && looped
                && with_widget(|widget| widget.library.items().len() > 1).unwrap_or(false)
            {
                step_library(hwnd, true);
            }
        }
        Some(Update::Failed {
            generation,
            message,
        }) => {
            let valid = with_widget(|widget| generation == widget.generation).unwrap_or(false);
            if valid {
                set_status(hwnd, format!("媒体打开失败：{message}"));
                unsafe { InvalidateRect(hwnd, null(), 0) };
            }
        }
        None => {}
    }
}

/// USER timers repeat until killed. Install one only while there is an actual
/// photo deadline. A stopped, empty, minimized or video-only window has none.
fn arm_rotation(hwnd: HWND) {
    unsafe { KillTimer(hwnd, TIMER_ROTATE) };
    let deadline = with_widget(|w| w.photo_deadline.filter(|_| !w.blocked())).flatten();
    if let Some(deadline) = deadline {
        let delay = deadline.saturating_duration_since(Instant::now());
        let ms = delay
            .as_nanos()
            .div_ceil(1_000_000)
            .clamp(1, i32::MAX as u128) as u32;
        if unsafe { SetTimer(hwnd, TIMER_ROTATE, ms, None) } == 0 {
            set_status(hwnd, "未能启动照片轮播；仍可手动切换。".into());
        }
    }
}

fn on_rotation_timer(hwnd: HWND) {
    unsafe { KillTimer(hwnd, TIMER_ROTATE) };
    let due = with_widget(|widget| {
        if widget.blocked() || widget.minimized || widget.photo_deadline.is_none() {
            return false;
        }
        let now = Instant::now();
        if widget
            .photo_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            widget.photo_deadline = None;
            widget.photo_remaining = None;
            widget.library.items().len() > 1
        } else {
            false
        }
    })
    .unwrap_or(false);
    if due {
        step_library(hwnd, true);
    } else {
        // A queued WM_TIMER from an older selection must not advance the new
        // one early or lose its later deadline.
        arm_rotation(hwnd);
    }
}

fn choose_action(hwnd: HWND, command_id: u32) -> bool {
    match command_id {
        ids::ADD_FILES => select_files_dialog(hwnd),
        ids::PREVIOUS => step_library(hwnd, false),
        ids::NEXT => step_library(hwnd, true),
        ids::PLAY_PAUSE => toggle_pause(hwnd),
        ids::REMOVE => remove_current(hwnd),
        _ => return false,
    }
    true
}

fn toggle_key(hwnd: HWND, target: HWND, key: WPARAM) -> bool {
    let is_our_child = target == hwnd || (target != 0 && unsafe { IsChild(hwnd, target) } != 0);
    if !is_our_child {
        return false;
    }
    let control = unsafe { GetKeyState(VK_CONTROL.into()) < 0 };
    let shift = unsafe { GetKeyState(VK_SHIFT.into()) < 0 };
    match key as u16 {
        VK_O if control => {
            select_files_dialog(hwnd);
            true
        }
        VK_SPACE if control && shift => {
            toggle_pause(hwnd);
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
    if let Some(result) =
        harbor_widget_style::native::runtime::dispatch(hwnd, message, wparam, lparam)
    {
        return result;
    }
    if let Some(result) = unsafe {
        with_widget(|widget| {
            if widget.prefs.locked {
                native::locked_move(hwnd, message, wparam, lparam)
            } else {
                None
            }
        })
        .flatten()
    } {
        return result;
    }
    match message {
        WM_CREATE => {
            if let Err(error) = create_controls(hwnd) {
                with_widget(|widget| widget.status = error);
                return -1;
            }
            let notify_hwnd = hwnd;
            match Controller::new(move || unsafe {
                PostMessageW(notify_hwnd, WM_APP_FRAME, 0, 0);
            }) {
                Ok(controller) => {
                    with_widget(|widget| widget.controller = Some(controller));
                }
                Err(error) => {
                    with_widget(|widget| widget.status = format!("播放线程启动失败：{error}"));
                }
            }
            if with_widget(|widget| widget.controller.is_some()).unwrap_or(false) {
                start_current(hwnd);
            }
            unsafe {
                DragAcceptFiles(hwnd, 1);
            }
            sync_menu(hwnd);
            0
        }
        WM_SIZE => {
            rebuild_fonts(hwnd);
            layout_controls(hwnd);
            let minimized = wparam as u32 == SIZE_MINIMIZED;
            let was_blocked = with_widget(|widget| {
                let was = widget.blocked();
                widget.minimized = minimized;
                was
            })
            .unwrap_or(false);
            apply_blocked_change(hwnd, was_blocked);
            0
        }
        WM_DPICHANGED if lparam != 0 => {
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
            let prefs = with_widget(|widget| widget.prefs).unwrap_or_default();
            let _ = native::rescale(hwnd, BASE, prefs, None, effective_dpi(hwnd));
            rebuild_fonts(hwnd);
            layout_controls(hwnd);
            0
        }
        WM_INITMENUPOPUP => {
            sync_menu(hwnd);
            0
        }
        WM_COMMAND => {
            let command_id = (wparam as u32) & 0xffff;
            let notification = ((wparam as u32) >> 16) & 0xffff;
            if notification == 0 {
                if choose_action(hwnd, command_id) {
                    return 0;
                }
                if apply_layout_choice(hwnd, command_id) {
                    return 0;
                }
            } else if command_id == ids::MEDIA_LIST && notification == LBN_SELCHANGE as u32 {
                let list = unsafe { GetDlgItem(hwnd, id(ids::MEDIA_LIST)) };
                let selected = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
                if selected >= 0 {
                    select_library_index(hwnd, selected as usize);
                }
            }
            0
        }
        WM_COPYDATA => match unsafe { crate::handoff::receive(lparam) } {
            Ok(paths) => {
                if import_paths(hwnd, &paths) {
                    1
                } else {
                    0
                }
            }
            Err(_) => 0,
        },
        WM_DROPFILES => {
            let paths = dropped_paths(wparam as HDROP);
            if !paths.is_empty() {
                let _ = import_paths(hwnd, &paths);
            }
            0
        }
        WM_APP_FRAME => {
            process_frame_message(hwnd);
            0
        }
        WM_TIMER if wparam == TIMER_ROTATE => {
            on_rotation_timer(hwnd);
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_KEYDOWN => {
            if toggle_key(hwnd, hwnd, wparam) {
                0
            } else {
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
        }
        WM_EXITSIZEMOVE => {
            save_position(hwnd);
            0
        }
        WM_CLOSE => {
            save_position(hwnd);
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            unsafe { InvalidateRect(hwnd, null(), 1) };
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_ROTATE);
                DragAcceptFiles(hwnd, 0);
            }
            let controller = with_widget(|widget| widget.controller.take()).flatten();
            drop(controller);
            let post_quit = with_widget(|widget| !widget.test_mode).unwrap_or(false);
            if post_quit {
                unsafe { PostQuitMessage(0) };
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

fn initial_rect(widget: &Widget) -> Result<RECT, String> {
    let style = WS_OVERLAPPEDWINDOW;
    let ex_style = WS_EX_CONTROLPARENT;
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let position = widget.position.as_ref().and_then(PositionStore::get);
    let area = native::work_area(position)?;
    native::placement(BASE, widget.prefs, dpi, style, ex_style, area, position, 24)
}

fn register_class() -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide(CLASS);
    let mut class: WNDCLASSEXW = unsafe { zeroed() };
    class.cbSize = size_of::<WNDCLASSEXW>() as u32;
    class.style = CS_HREDRAW | CS_VREDRAW;
    class.lpfnWndProc = Some(window_proc);
    class.hInstance = instance;
    class.hCursor = unsafe { LoadCursorW(0, IDC_ARROW) };
    class.hbrBackground = unsafe { GetSysColorBrush(COLOR_WINDOW) };
    class.lpszClassName = class_name.as_ptr();
    if unsafe { RegisterClassExW(&class) } != 0
        || std::io::Error::last_os_error().raw_os_error() == Some(1410)
    {
        Ok(())
    } else {
        Err(format!(
            "注册时光相册窗口类失败：{}",
            std::io::Error::last_os_error()
        ))
    }
}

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
    let rect = initial_rect(&widget)?;
    let menu = native::menu()?;
    let prefs = widget.prefs;
    WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
    let class = wide(CLASS);
    let title = wide(TITLE);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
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
            "创建时光相册窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let writable = with_widget(|widget| widget.layout.is_some()).unwrap_or(false);
    native::sync_menu(hwnd, prefs, writable);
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
                paint: harbor_widget_style::native::runtime::PaintMode::Content,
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
    }
    Ok(hwnd)
}

fn message_loop(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "时光相册消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            if message.message == WM_KEYDOWN && toggle_key(hwnd, message.hwnd, message.wParam) {
                continue;
            }
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

fn import_initial_files(widget: &mut Widget, files: &[PathBuf]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let report = widget
        .library
        .import_paths(files)
        .map_err(|error| error.to_string())?;
    widget.status = format!(
        "已添加 {} 项；重复 {}、不支持 {}、路径无效 {}、超限 {}。",
        report.added,
        report.duplicates,
        report.unsupported,
        report.non_absolute + report.too_long,
        report.limit_reached
    );
    Ok(())
}

fn run_inner(files: &[PathBuf], test_mode: bool) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let data_dir = if test_mode {
        std::env::temp_dir().join(format!(
            "HarborDesk-Moments-self-check-{}",
            std::process::id()
        ))
    } else {
        data_directory()?
    };
    let _instance = if test_mode {
        None
    } else {
        match acquire(&data_dir, "moments-widget.instance.lock", CLASS)? {
            Instance::Owner(file) => Some(file),
            Instance::Existing if files.is_empty() => return Ok(()),
            Instance::Existing => return crate::handoff::forward(&data_dir, files),
        }
    };
    let mut widget = Widget::open_at(&data_dir, test_mode)?;
    if let Err(error) = import_initial_files(&mut widget, files) {
        widget.status = format!("导入媒体失败：{error}");
    }
    let hwnd = create_window(widget, !test_mode)?;
    let result = message_loop(hwnd);
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    result
}

/// Run the regular profile-local Moments window until it closes.
pub(super) fn run() -> Result<(), String> {
    run_inner(&[], false)
}

/// Run the regular window with explicit paths imported before first paint.
pub(super) fn run_with_files(files: &[PathBuf]) -> Result<(), String> {
    run_inner(files, false)
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, String> {
        for attempt in 0..1000u32 {
            let path = std::env::temp_dir().join(format!(
                "HarborDesk-Moments-widget-check-{}-{attempt}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("创建 Moments 原生自检目录失败：{error}")),
            }
        }
        Err("无法创建唯一 Moments 自检目录".into())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn self_check() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let temp = TempDir::new()?;
    let mut widget = Widget::open_at(&temp.0, true)?;
    let fixtures = [
        temp.0.join("fixture-photo.jpg"),
        temp.0.join("fixture-video.mp4"),
    ];
    import_initial_files(&mut widget, &fixtures)?;
    let hwnd = create_window(widget, false)?;
    let result = (|| {
        for control_id in [
            ids::ADD_FILES,
            ids::PREVIOUS,
            ids::NEXT,
            ids::PLAY_PAUSE,
            ids::REMOVE,
            ids::MEDIA_LIST,
            ids::STATUS,
        ] {
            if unsafe { GetDlgItem(hwnd, id(control_id)) } == 0 {
                return Err(format!("Moments 隐藏窗口缺少控件 {control_id:#x}"));
            }
        }
        let list = unsafe { GetDlgItem(hwnd, id(ids::MEDIA_LIST)) };
        let style = unsafe { GetWindowLongW(list, GWL_STYLE) as u32 };
        if style & WS_TABSTOP == 0 || style & LBS_NOTIFY as u32 == 0 {
            return Err("媒体列表必须可键盘聚焦并通知选择变化".into());
        }
        if unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) } != 2 {
            return Err("初始资料库项目没有显示在原生列表中".into());
        }
        let add_button = unsafe { GetDlgItem(hwnd, id(ids::ADD_FILES)) };
        let add_style = unsafe { GetWindowLongW(add_button, GWL_STYLE) as u32 };
        if add_style & WS_TABSTOP == 0 {
            return Err("添加文件按钮必须可键盘聚焦".into());
        }
        let mut rect: RECT = unsafe { zeroed() };
        if unsafe { GetClientRect(hwnd, &mut rect) } == 0
            || rect.right < BASE[0]
            || rect.bottom < BASE[1]
        {
            return Err("Moments 自检窗口客户区未保持基准尺寸".into());
        }
        unsafe { SendMessageW(hwnd, WM_COMMAND, ids::NEXT as WPARAM, 0) };
        if with_widget(|widget| widget.library.current_index()) != Some(Some(1)) {
            return Err("下一项按钮没有切换到第二个清单项目".into());
        }
        unsafe { SendMessageW(hwnd, WM_COMMAND, ids::PREVIOUS as WPARAM, 0) };
        if with_widget(|widget| widget.library.current_index()) != Some(Some(0)) {
            return Err("上一项按钮没有恢复首个清单项目".into());
        }
        let list_select = ((LBN_SELCHANGE as usize) << 16) | ids::MEDIA_LIST as usize;
        unsafe {
            SendMessageW(list, LB_SETCURSEL, 1, 0);
            SendMessageW(hwnd, WM_COMMAND, list_select, list as LPARAM);
        }
        if with_widget(|widget| widget.library.current_index()) != Some(Some(1)) {
            return Err("原生清单选择通知没有切换当前媒体".into());
        }
        unsafe { SendMessageW(hwnd, WM_COMMAND, ids::PREVIOUS as WPARAM, 0) };
        for (index, scale) in harbor_widget_layout::SCALES.iter().copied().enumerate() {
            if !apply_layout_choice(hwnd, native::SCALE_FIRST + index as u32)
                || with_widget(|widget| widget.prefs.scale) != Some(scale)
            {
                return Err(format!("{scale}% Moments 缩放菜单选项未保存"));
            }
        }
        if !apply_layout_choice(hwnd, native::LOCK)
            || !with_widget(|widget| widget.prefs.locked).unwrap_or(false)
            || unsafe { native::locked_move(hwnd, WM_SYSCOMMAND, SC_MOVE as usize, 0) }.is_none()
        {
            return Err("位置锁定没有拦截原生系统移动命令".into());
        }
        if !apply_layout_choice(hwnd, native::LOCK)
            || with_widget(|widget| widget.prefs.locked).unwrap_or(true)
        {
            return Err("位置解锁没有恢复窗口移动".into());
        }
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::PLAY_PAUSE as WPARAM,
                GetDlgItem(hwnd, id(ids::PLAY_PAUSE)) as LPARAM,
            );
        }
        if !with_widget(|widget| widget.blocked()).unwrap_or(false) {
            return Err("暂停命令未更新播放状态".into());
        }
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::PLAY_PAUSE as WPARAM,
                GetDlgItem(hwnd, id(ids::PLAY_PAUSE)) as LPARAM,
            );
        }
        if with_widget(|widget| widget.blocked()).unwrap_or(true) {
            return Err("恢复命令未恢复播放状态".into());
        }
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::REMOVE as WPARAM,
                GetDlgItem(hwnd, id(ids::REMOVE)) as LPARAM,
            );
        }
        if with_widget(|widget| widget.library.items().len()) != Some(1)
            || fixtures.iter().any(|path| path.exists())
        {
            return Err("从清单移除没有只改变资料库记录".into());
        }
        Ok(())
    })();
    unsafe { DestroyWindow(hwnd) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_dialog_multiselect_buffer_becomes_explicit_paths() {
        let single: Vec<u16> = r"C:\Images\one.jpg".encode_utf16().chain([0, 0]).collect();
        assert_eq!(
            parse_file_dialog_buffer(&single),
            [PathBuf::from(r"C:\Images\one.jpg")]
        );
        let multi: Vec<u16> = r"C:\Images"
            .encode_utf16()
            .chain([0])
            .chain("one.jpg".encode_utf16())
            .chain([0])
            .chain("two.png".encode_utf16())
            .chain([0, 0])
            .collect();
        assert_eq!(
            parse_file_dialog_buffer(&multi),
            [
                PathBuf::from(r"C:\Images\one.jpg"),
                PathBuf::from(r"C:\Images\two.png"),
            ]
        );
        assert!(parse_file_dialog_buffer(&[0, 0]).is_empty());
    }

    #[test]
    fn native_locked_move_filter_preserves_other_system_commands() {
        unsafe {
            assert!(native::locked_move(1, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0).is_some());
            assert!(native::locked_move(1, WM_SYSCOMMAND, SC_MOVE as usize, 0).is_some());
            assert_eq!(
                native::locked_move(1, WM_SYSCOMMAND, SC_CLOSE as usize, 0),
                None
            );
        }
    }
}

#[cfg(test)]
#[test]
fn d08_production_constructor_consumes_common_style_identity() {
    let dir = std::env::temp_dir().join(format!(
        "d08-moments-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let neighbor = dir.join("legacy-future-neighbor.json");
    std::fs::write(&neighbor, b"future data\r\n").unwrap();
    let identity = harbor_widget_style::runtime::Identity::new(
        &dir,
        harbor_widget_style::Kind::Moments,
        "primary",
    )
    .unwrap();
    let mut widget = Widget::open_at(&dir, true).unwrap();
    widget.style_identity = Some(identity.clone());
    let hwnd = create_window(widget, false).unwrap();
    let result = harbor_widget_style::native::runtime::verify_consumer(hwnd);
    unsafe {
        SendMessageW(hwnd, harbor_widget_style::native::SHUTDOWN_MESSAGE, 0, 0);
    }
    result.unwrap();
    assert!(harbor_widget_style::runtime::should_restore(&identity).unwrap());
    let mut widget = Widget::open_at(&dir, true).unwrap();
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
    assert_eq!(std::fs::read(neighbor).unwrap(), b"future data\r\n");
    std::fs::remove_dir_all(dir).unwrap();
}
