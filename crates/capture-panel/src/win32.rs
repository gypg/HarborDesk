use crate::{
    controls::*,
    geometry::{self, Viewport},
    model::{Session, Tool, COLORS, FONT_SIZES, WIDTHS},
    CaptureBackend, Display, ScreenRect, WINDOW_CLASS,
};
use harbor_app_preferences::{
    runtime::{preferences_changed_message, ThemeSurface},
    scale_dip, tr, Language,
};
use harbor_capture_editor::{Annotation, Point, Rect, RgbaImage, MAX_TEXT_UNITS};
use std::{cell::UnsafeCell, mem::zeroed, path::PathBuf, ptr::null, rc::Rc};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE},
        LibraryLoader::GetModuleHandleW,
    },
    UI::{
        Controls::{BST_CHECKED, BST_UNCHECKED},
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

mod backend;
pub(super) mod clipboard;
mod ime;
mod region_overlay;
mod text;
mod verification;

const CANVAS_CLASS: &str = "HarborDesk.CapturePanel.Canvas.v1";
const CAPTURE_TIMER: usize = 1;
const CAPTURE_DELAY_MS: u32 = 120;
const EM_SETSEL_MSG: u32 = 0x00B1;
const BUTTONS: &[i32] = &[
    CAPTURE,
    REGION_CAPTURE,
    CROP,
    RECTANGLE,
    ARROW,
    PEN,
    HIGHLIGHTER,
    MOSAIC,
    TEXT,
    ERASER,
    RESET_CROP,
    UNDO,
    REDO,
    SAVE,
    COPY,
    TEXT_APPLY,
    CLOSE,
];
const EDIT_CONTROLS: &[i32] = &[
    CROP,
    RECTANGLE,
    ARROW,
    PEN,
    HIGHLIGHTER,
    MOSAIC,
    TEXT,
    ERASER,
    COLOR,
    WIDTH,
    RESET_CROP,
    UNDO,
    REDO,
    SAVE,
    COPY,
    TEXT_INPUT,
    FONT_SIZE,
    TEXT_APPLY,
];

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn system_error(action: &str) -> String {
    format!("{action}失败（Win32 {}）。", unsafe { GetLastError() })
}
fn dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}
fn px(dip: i32, dpi: u32) -> i32 {
    ((i64::from(dip) * i64::from(dpi) + 48) / 96) as i32
}
fn px_scaled(dip: i32, dpi: u32, scale: u16) -> i32 {
    scale_dip(dip, dpi, scale)
}
fn scale_for(hwnd: HWND) -> u16 {
    (unsafe { state_mut(hwnd) })
        .map(|s| s.theme.interface_scale())
        .unwrap_or(100)
}
fn window_title(lang: Language) -> &'static str {
    tr(
        lang,
        "HarborDesk · 截图与标注",
        "HarborDesk · 截圖與標註",
        "HarborDesk · Capture & Annotate",
    )
}
fn apply_localized_captions(hwnd: HWND, lang: Language) {
    unsafe {
        SetWindowTextW(hwnd, wide(window_title(lang)).as_ptr());
        for (id, zh_cn, zh_tw, en) in [
            (CAPTURE, "捕获当前屏幕", "擷取目前螢幕", "Capture Screen"),
            (REGION_CAPTURE, "区域截图", "區域截圖", "Region Capture"),
            (CROP, "裁切 C", "裁切 C", "Crop C"),
            (RECTANGLE, "矩形 R", "矩形 R", "Rect R"),
            (ARROW, "箭头 A", "箭頭 A", "Arrow A"),
            (PEN, "画笔 B", "畫筆 B", "Pen B"),
            (HIGHLIGHTER, "荧光笔 H", "螢光筆 H", "Highlight H"),
            (MOSAIC, "马赛克 M", "馬賽克 M", "Mosaic M"),
            (TEXT, "文字 T", "文字 T", "Text T"),
            (ERASER, "橡皮 E", "橡皮擦 E", "Eraser E"),
            (RESET_CROP, "恢复完整画面", "恢復完整畫面", "Reset Crop"),
            (UNDO, "撤销 Ctrl+Z", "復原 Ctrl+Z", "Undo Ctrl+Z"),
            (REDO, "重做 Ctrl+Y", "重做 Ctrl+Y", "Redo Ctrl+Y"),
            (SAVE, "另存 PNG…", "另存 PNG…", "Save PNG…"),
            (COPY, "复制图像 Ctrl+C", "複製影像 Ctrl+C", "Copy Ctrl+C"),
            (TEXT_APPLY, "应用文字 Ctrl+Enter", "套用文字 Ctrl+Enter", "Apply Text Ctrl+Enter"),
            (
                HELP,
                "Ctrl+S 另存 · Ctrl+C 复制图像 · Ctrl+Z/Y 撤销/重做 · Esc 取消/关闭",
                "Ctrl+S 另存 · Ctrl+C 複製影像 · Ctrl+Z/Y 復原/重做 · Esc 取消/關閉",
                "Ctrl+S Save · Ctrl+C Copy · Ctrl+Z/Y Undo/Redo · Esc Cancel/Close",
            ),
            (CLOSE, "关闭", "關閉", "Close"),
        ] {
            let child = GetDlgItem(hwnd, id);
            if child != 0 {
                SetWindowTextW(child, wide(tr(lang, zh_cn, zh_tw, en)).as_ptr());
            }
        }
    }
}
fn reload_preferences(hwnd: HWND) {
    let lang = if let Some(s) = unsafe { state_mut(hwnd) } {
        let _ = s.theme.reload_from_env();
        s.theme.language()
    } else {
        return;
    };
    apply_localized_captions(hwnd, lang);
    apply_skin(hwnd);
    rebuild_font(hwnd);
    layout(hwnd);
    unsafe {
        RedrawWindow(
            hwnd,
            null(),
            0,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        );
    }
}

fn apply_skin(hwnd: HWND) {
    let Some(palette) = (unsafe { state_mut(hwnd).map(|s| s.theme.palette()) }) else {
        return;
    };
    let opts = harbor_app_preferences::ui_kit::SkinOptions {
        primary_ids: &[CAPTURE, REGION_CAPTURE, SAVE],
        tonal_ids: &[COPY, TEXT_APPLY],
        danger_ids: &[],
        control_bg: None,
        card_child_ids: &[],
    };
    harbor_app_preferences::ui_kit::skin_window(hwnd, palette, &opts);
}

struct DpiScope(isize);
impl DpiScope {
    fn new() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for DpiScope {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

struct ComScope;
impl ComScope {
    fn new() -> Result<Self, String> {
        let result = unsafe {
            CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        if result < 0 {
            Err(format!(
                "初始化截图窗口 STA 失败（HRESULT 0x{:08X}）。",
                result as u32
            ))
        } else {
            Ok(Self)
        }
    }
}
impl Drop for ComScope {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Ports {
    capture: Rc<dyn CaptureBackend>,
    choose_png: Rc<dyn Fn(HWND) -> Result<Option<PathBuf>, String>>,
    copy_image: Rc<dyn Fn(HWND, &RgbaImage) -> Result<(), String>>,
}

struct Preview {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum CaptureMode {
    FullDisplay,
    Region,
}

#[derive(Clone, Copy)]
struct PendingCapture {
    display: Display,
    was_visible: bool,
    mode: CaptureMode,
}

struct State {
    session: Session,
    ports: Ports,
    displays: Vec<Display>,
    preview: Option<Preview>,
    pending: Option<PendingCapture>,
    region_overlay: HWND,
    saving: bool,
    owns_loop: bool,
    quit_posted: bool,
    font: HFONT,
    create_error: Option<String>,
    text_preview: Option<Annotation>,
    theme: ThemeSurface,
}

impl State {
    fn busy(&self) -> bool {
        self.pending.is_some() || self.saving || self.region_overlay != 0
    }
    fn rebuild_preview(&mut self) {
        let image = match (
            &self.text_preview,
            &self.session.editor,
            self.session.text_origin,
        ) {
            (Some(a), Some(editor), Some(_)) => editor
                .render_preview(a.clone())
                .map(Some)
                .map_err(|e| e.to_string()),
            _ => self.session.render(),
        };
        match image.and_then(|image| {
            image
                .map(|image| {
                    Ok(Preview {
                        width: image.width(),
                        height: image.height(),
                        bgra: geometry::bgra(&image)?,
                    })
                })
                .transpose()
        }) {
            Ok(preview) => self.preview = preview,
            Err(error) => {
                self.preview = None;
                self.session.status = error;
            }
        }
    }
}

/// Box lifetime extends past WM_NCDESTROY, including nested dialog dispatch.
/// No model reference is held across synchronous window/port calls.
struct Window {
    hwnd: HWND,
    state: Box<UnsafeCell<State>>,
}
impl Window {
    fn alive(&self) -> bool {
        (unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) }) == self.state.get() as isize
    }
    fn state(&self) -> &State {
        unsafe { &*self.state.get() }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        if self.alive() {
            unsafe { DestroyWindow(self.hwnd) };
        }
        let state = self.state.get_mut();
        if state.font != 0 {
            unsafe { DeleteObject(state.font) };
        }
    }
}
unsafe fn state_mut<'a>(hwnd: HWND) -> Option<&'a mut State> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut()
}

fn control(hwnd: HWND, class: &str, text: &str, id: i32, style: u32, ex: u32) -> HWND {
    unsafe {
        CreateWindowExW(
            ex,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            hwnd,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    }
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let button = WS_TABSTOP | BS_PUSHBUTTON as u32;
    let radio = WS_TABSTOP | BS_RADIOBUTTON as u32 | BS_PUSHLIKE as u32;
    let combo = WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32;
    let children = [
        control(hwnd, "BUTTON", "捕获当前屏幕", CAPTURE, button, 0),
        control(hwnd, "BUTTON", "区域截图", REGION_CAPTURE, button, 0),
        control(hwnd, "COMBOBOX", "显示器", DISPLAY, combo, 0),
        control(hwnd, "BUTTON", "裁切 C", CROP, radio | WS_GROUP, 0),
        control(hwnd, "BUTTON", "矩形 R", RECTANGLE, radio, 0),
        control(hwnd, "BUTTON", "箭头 A", ARROW, radio, 0),
        control(hwnd, "BUTTON", "画笔 B", PEN, radio, 0),
        control(hwnd, "BUTTON", "荧光笔 H", HIGHLIGHTER, radio, 0),
        control(hwnd, "BUTTON", "马赛克 M", MOSAIC, radio, 0),
        control(hwnd, "BUTTON", "文字 T", TEXT, radio, 0),
        control(hwnd, "BUTTON", "橡皮 E", ERASER, radio, 0),
        control(hwnd, "COMBOBOX", "标注颜色", COLOR, combo | WS_GROUP, 0),
        control(hwnd, "COMBOBOX", "标注线宽", WIDTH, combo, 0),
        control(hwnd, "BUTTON", "恢复完整画面", RESET_CROP, button, 0),
        control(hwnd, "BUTTON", "撤销 Ctrl+Z", UNDO, button, 0),
        control(hwnd, "BUTTON", "重做 Ctrl+Y", REDO, button, 0),
        control(hwnd, "BUTTON", "另存 PNG…", SAVE, button, 0),
        control(hwnd, "BUTTON", "复制图像 Ctrl+C", COPY, button, 0),
        control(
            hwnd,
            "EDIT",
            "",
            TEXT_INPUT,
            WS_TABSTOP
                | WS_VSCROLL
                | ES_MULTILINE as u32
                | ES_AUTOVSCROLL as u32
                | ES_WANTRETURN as u32,
            WS_EX_CLIENTEDGE,
        ),
        control(hwnd, "COMBOBOX", "文字字号", FONT_SIZE, combo, 0),
        control(hwnd, "BUTTON", "应用文字 Ctrl+Enter", TEXT_APPLY, button, 0),
        control(
            hwnd,
            CANVAS_CLASS,
            "图像预览；拖动进行裁切或标注",
            CANVAS,
            WS_TABSTOP | WS_BORDER,
            0,
        ),
        control(hwnd, "STATIC", "", STATUS, 0, 0),
        control(
            hwnd,
            "STATIC",
            "Ctrl+S 另存 · Ctrl+C 复制图像 · Ctrl+Z/Y 撤销/重做 · Esc 取消/关闭",
            HELP,
            0,
            0,
        ),
        control(hwnd, "BUTTON", "关闭", CLOSE, button, 0),
    ];
    if children.contains(&0) {
        return Err(system_error("创建截图面板控件"));
    }
    for (id, items, selected) in [
        (
            COLOR,
            COLORS
                .iter()
                .map(|(name, _)| name.to_string())
                .collect::<Vec<_>>(),
            0usize,
        ),
        (
            WIDTH,
            WIDTHS
                .iter()
                .map(|width| format!("线宽 {width} px"))
                .collect::<Vec<_>>(),
            1usize,
        ),
        (
            FONT_SIZE,
            FONT_SIZES
                .iter()
                .map(|size| format!("字号 {size}"))
                .collect::<Vec<_>>(),
            1usize,
        ),
    ] {
        let child = unsafe { GetDlgItem(hwnd, id) };
        for item in items {
            unsafe { SendMessageW(child, CB_ADDSTRING, 0, wide(&item).as_ptr() as isize) };
        }
        unsafe { SendMessageW(child, CB_SETCURSEL, selected, 0) };
    }
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, TEXT_INPUT),
            windows_sys::Win32::UI::Controls::EM_SETLIMITTEXT,
            MAX_TEXT_UNITS,
            0,
        )
    };
    refresh_displays(hwnd);
    let lang = (unsafe { state_mut(hwnd) })
        .map(|s| s.theme.language())
        .unwrap_or(Language::SimplifiedChinese);
    apply_localized_captions(hwnd, lang);
    rebuild_font(hwnd);
    layout(hwnd);
    render(hwnd);
    Ok(())
}

fn refresh_displays(hwnd: HWND) {
    let Some(port) = (unsafe { state_mut(hwnd) }).map(|s| s.ports.capture.clone()) else {
        return;
    };
    let identity = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let result = port.displays();
    if identity == 0 || unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } != identity {
        return;
    }
    let labels = if let Some(s) = unsafe { state_mut(hwnd) } {
        match result {
            Ok(displays) if !displays.is_empty() => {
                let labels = displays
                    .iter()
                    .enumerate()
                    .map(|(n, d)| {
                        format!(
                            "显示器 {}{}",
                            n + 1,
                            if d.primary { "（主屏）" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>();
                s.displays = displays;
                labels
            }
            Ok(_) => {
                s.displays.clear();
                s.session.status = "当前没有可捕获的显示器。".to_owned();
                Vec::new()
            }
            Err(error) => {
                s.displays.clear();
                s.session.status = error;
                Vec::new()
            }
        }
    } else {
        return;
    };
    let combo = unsafe { GetDlgItem(hwnd, DISPLAY) };
    unsafe {
        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
        SendMessageW(
            combo,
            CB_ADDSTRING,
            0,
            wide("当前窗口所在显示器").as_ptr() as isize,
        );
        for label in labels {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(&label).as_ptr() as isize);
        }
        SendMessageW(combo, CB_SETCURSEL, 0, 0);
    }
}

fn rebuild_font(hwnd: HWND) {
    let scale = scale_for(hwnd);
    let next = unsafe {
        CreateFontW(
            -px_scaled(14, dpi(hwnd), scale),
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
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        )
    };
    if next == 0 {
        return;
    }
    let Some(old) = (unsafe { state_mut(hwnd) }).map(|s| std::mem::replace(&mut s.font, next))
    else {
        unsafe { DeleteObject(next) };
        return;
    };
    for id in [
        CAPTURE,
        REGION_CAPTURE,
        DISPLAY,
        CROP,
        RECTANGLE,
        ARROW,
        PEN,
        HIGHLIGHTER,
        MOSAIC,
        TEXT,
        ERASER,
        COLOR,
        WIDTH,
        RESET_CROP,
        UNDO,
        REDO,
        SAVE,
        COPY,
        TEXT_INPUT,
        FONT_SIZE,
        TEXT_APPLY,
        CANVAS,
        STATUS,
        HELP,
        CLOSE,
    ] {
        unsafe { SendMessageW(GetDlgItem(hwnd, id), WM_SETFONT, next as usize, 1) };
    }
    if old != 0 {
        unsafe { DeleteObject(old) };
    }
}

fn layout(hwnd: HWND) {
    cancel_gesture(hwnd);
    let mut area: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut area) } == 0 {
        return;
    }
    let dpi = dpi(hwnd);
    let scale = scale_for(hwnd);
    let eff_dpi = (dpi as f32 * (scale.clamp(75, 200) as f32 / 100.0))
        .round()
        .max(48.0) as i32;
    let width = area.right * 96 / eff_dpi;
    let height = area.bottom * 96 / eff_dpi;
    for (id, r) in geometry::layout(width, height) {
        let height = if [DISPLAY, COLOR, WIDTH, FONT_SIZE].contains(&id) {
            260
        } else {
            r.height() as i32
        };
        unsafe {
            SetWindowPos(
                GetDlgItem(hwnd, id),
                0,
                px_scaled(r.left, dpi, scale),
                px_scaled(r.top, dpi, scale),
                px_scaled(r.width() as i32, dpi, scale),
                px_scaled(height, dpi, scale),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

fn render(hwnd: HWND) {
    let Some((status, ready, busy, tool, undo, redo)) = (unsafe { state_mut(hwnd) }).map(|s| {
        (
            s.session.status.clone(),
            s.session.editor.is_some(),
            s.busy(),
            s.session.tool,
            s.session.editor.as_ref().is_some_and(|e| e.can_undo()),
            s.session.editor.as_ref().is_some_and(|e| e.can_redo()),
        )
    }) else {
        return;
    };
    unsafe {
        let visible = IsWindowVisible(hwnd) != 0;
        let set_enabled = |id: i32, enable: bool| {
            let child = GetDlgItem(hwnd, id);
            if !enable && visible && GetFocus() == child {
                let fallback = if ready && !busy {
                    GetDlgItem(hwnd, CANVAS)
                } else {
                    GetDlgItem(hwnd, CLOSE)
                };
                if fallback != 0 && fallback != child {
                    SetFocus(fallback);
                }
            }
            EnableWindow(child, i32::from(enable));
        };
        SetWindowTextW(GetDlgItem(hwnd, STATUS), wide(&status).as_ptr());
        set_enabled(CAPTURE, !busy);
        set_enabled(REGION_CAPTURE, !busy);
        set_enabled(DISPLAY, !busy);
        for &id in EDIT_CONTROLS {
            set_enabled(id, ready && !busy);
        }
        set_enabled(UNDO, ready && undo && !busy);
        set_enabled(REDO, ready && redo && !busy);
        for id in [TEXT_INPUT, FONT_SIZE] {
            set_enabled(id, ready && !busy && tool == Tool::Text);
        }
        let text_ready = state_mut(hwnd).is_some_and(|s| s.session.text_origin.is_some());
        set_enabled(TEXT_APPLY, ready && !busy && text_ready);
        for (id, kind) in [
            (CROP, Tool::Crop),
            (RECTANGLE, Tool::Rectangle),
            (ARROW, Tool::Arrow),
            (PEN, Tool::Pen),
            (HIGHLIGHTER, Tool::Highlighter),
            (MOSAIC, Tool::Mosaic),
            (TEXT, Tool::Text),
            (ERASER, Tool::Eraser),
        ] {
            SendMessageW(
                GetDlgItem(hwnd, id),
                BM_SETCHECK,
                if kind == tool {
                    BST_CHECKED
                } else {
                    BST_UNCHECKED
                } as usize,
                0,
            );
        }
        InvalidateRect(GetDlgItem(hwnd, CANVAS), null(), 0);
    }
}

fn status(hwnd: HWND, message: String) {
    if let Some(s) = unsafe { state_mut(hwnd) } {
        s.session.status = message;
    }
    render(hwnd);
}

fn current_bounds(hwnd: HWND) -> Option<ScreenRect> {
    let mut info: MONITORINFO = unsafe { zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) } == 0
    {
        return None;
    }
    Some(ScreenRect {
        left: info.rcMonitor.left,
        top: info.rcMonitor.top,
        right: info.rcMonitor.right,
        bottom: info.rcMonitor.bottom,
    })
}

fn begin_capture(hwnd: HWND, mode: CaptureMode) {
    if (unsafe { state_mut(hwnd) }).is_none_or(|s| s.busy()) {
        return;
    }
    cancel_gesture(hwnd);
    let selected = unsafe { SendMessageW(GetDlgItem(hwnd, DISPLAY), CB_GETCURSEL, 0, 0) };
    let current = if selected == 0 {
        current_bounds(hwnd)
    } else {
        None
    };
    let display = (unsafe { state_mut(hwnd) }).and_then(|s| {
        if selected == 0 {
            s.displays
                .iter()
                .find(|d| Some(d.bounds) == current)
                .copied()
        } else if selected > 0 {
            s.displays.get(selected as usize - 1).copied()
        } else {
            None
        }
    });
    let Some(display) = display else {
        status(
            hwnd,
            "所选显示器不可用，请重新打开面板或选择显示器。".to_owned(),
        );
        return;
    };
    if let Err(error) = display.bounds.dimensions() {
        status(hwnd, error);
        return;
    }
    if let Err(error) = backend::disable_editor_transitions(hwnd) {
        status(hwnd, error);
        return;
    }
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    if let Some(s) = unsafe { state_mut(hwnd) } {
        s.pending = Some(PendingCapture {
            display,
            was_visible: visible,
            mode,
        });
        s.session.status = match mode {
            CaptureMode::FullDisplay => "正在隐藏面板并等待桌面刷新…".to_owned(),
            CaptureMode::Region => "正在冻结屏幕以框选截图区域…".to_owned(),
        };
    }
    render(hwnd);
    if visible {
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
    if unsafe { SetTimer(hwnd, CAPTURE_TIMER, CAPTURE_DELAY_MS, None) } == 0 {
        end_capture(hwnd, Err(system_error("等待捕获")));
    }
}

fn finish_capture(hwnd: HWND) {
    unsafe { KillTimer(hwnd, CAPTURE_TIMER) };
    let Some((port, pending)) =
        (unsafe { state_mut(hwnd) }).and_then(|s| s.pending.map(|p| (s.ports.capture.clone(), p)))
    else {
        return;
    };
    let identity = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    // In production this is the sole path to DwmFlush/GetDC/BitBlt. The
    // synthetic self-check substitutes this entire acquisition port.
    let result = port.capture(pending.display).and_then(|image| {
        if image.dimensions() == pending.display.bounds.dimensions()? {
            Ok(image)
        } else {
            Err("捕获返回尺寸与显示器不符；保留先前的编辑。".to_owned())
        }
    });
    if unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } != identity {
        return;
    }
    if pending.mode == CaptureMode::Region {
        match result {
            Ok(image) => {
                if let Some(s) = unsafe { state_mut(hwnd) } {
                    s.pending = None;
                }
                match region_overlay::create_overlay(
                    hwnd,
                    pending.display,
                    image,
                    pending.was_visible,
                ) {
                    Ok(overlay) => {
                        if let Some(s) = unsafe { state_mut(hwnd) } {
                            s.region_overlay = overlay;
                            s.session.status = "请在屏幕遮罩上拖动框选截图区域，Esc 取消。".to_owned();
                        }
                        render(hwnd);
                    }
                    Err(error) => fail_region_capture(hwnd, error, pending.was_visible),
                }
            }
            Err(error) => end_capture(hwnd, Err(error)),
        }
    } else {
        end_capture(hwnd, result);
    }
}

pub(super) fn detach_region_overlay(owner: HWND, overlay: HWND) {
    if owner != 0 && unsafe { IsWindow(owner) } != 0 {
        if let Some(s) = unsafe { state_mut(owner) } {
            if s.region_overlay == overlay {
                s.region_overlay = 0;
            }
        }
    }
}

pub(super) fn accept_region_capture(
    owner: HWND,
    image: RgbaImage,
    physical: ScreenRect,
    restore_visible: bool,
) {
    if owner == 0 || unsafe { IsWindow(owner) } == 0 {
        return;
    }
    if let Some(s) = unsafe { state_mut(owner) } {
        s.region_overlay = 0;
        s.session.accept_region_capture(image, physical);
        s.rebuild_preview();
    }
    render(owner);
    if restore_visible {
        unsafe {
            ShowWindow(owner, SW_SHOW);
            SetForegroundWindow(owner);
            SetFocus(GetDlgItem(owner, CANVAS));
        }
    }
}

pub(super) fn fail_region_capture(owner: HWND, error: String, restore_visible: bool) {
    if owner == 0 || unsafe { IsWindow(owner) } == 0 {
        return;
    }
    if let Some(s) = unsafe { state_mut(owner) } {
        s.region_overlay = 0;
        s.session.status = format!("区域截图失败：{error} 先前的编辑已保留。");
    }
    render(owner);
    if restore_visible {
        unsafe { ShowWindow(owner, SW_SHOW) };
    }
}

pub(super) fn cancel_region_capture(owner: HWND, restore_visible: bool) {
    if owner == 0 || unsafe { IsWindow(owner) } == 0 {
        return;
    }
    if let Some(s) = unsafe { state_mut(owner) } {
        s.region_overlay = 0;
        s.session.status = "已取消区域截图，保留先前的编辑。".to_owned();
    }
    render(owner);
    if restore_visible {
        unsafe { ShowWindow(owner, SW_SHOW) };
    }
}

fn end_capture(hwnd: HWND, result: Result<RgbaImage, String>) {
    let Some(visible) = (unsafe { state_mut(hwnd) }).and_then(|s| {
        let pending = s.pending.take()?;
        match result {
            Ok(image) => {
                s.session.accept_capture(image);
                s.rebuild_preview();
            }
            Err(error) => s.session.status = format!("捕获失败：{error} 先前的编辑已保留。"),
        }
        Some(pending.was_visible)
    }) else {
        return;
    };
    render(hwnd);
    if visible {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetFocus(GetDlgItem(hwnd, CANVAS));
        }
    }
}

fn cancel_capture(hwnd: HWND) -> bool {
    unsafe { KillTimer(hwnd, CAPTURE_TIMER) };
    let overlay = (unsafe { state_mut(hwnd) })
        .map(|s| std::mem::replace(&mut s.region_overlay, 0))
        .unwrap_or(0);
    if overlay != 0 {
        region_overlay::destroy_overlay(overlay);
        status(hwnd, "已取消区域截图，保留先前的编辑。".to_owned());
        return true;
    }
    let pending = (unsafe { state_mut(hwnd) }).and_then(|s| s.pending.take());
    if let Some(pending) = pending {
        status(hwnd, "已取消捕获，保留先前的编辑。".to_owned());
        if pending.was_visible {
            unsafe { ShowWindow(hwnd, SW_SHOW) };
        }
        true
    } else {
        false
    }
}

fn save(hwnd: HWND) {
    if !finish_text_if_pending(hwnd) {
        return;
    }
    cancel_gesture(hwnd);
    let Some(chooser) = (unsafe { state_mut(hwnd) }).and_then(|s| {
        if s.busy() || s.session.editor.is_none() {
            return None;
        }
        s.saving = true;
        Some(s.ports.choose_png.clone())
    }) else {
        return;
    };
    render(hwnd);
    let identity = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let chosen = chooser(hwnd);
    if unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } != identity {
        return;
    }
    if let Some(s) = unsafe { state_mut(hwnd) } {
        s.saving = false;
        s.session.status = match chosen {
            Ok(None) => "已取消另存，保留当前编辑。".to_owned(),
            Err(error) => error,
            Ok(Some(path)) => match s
                .session
                .editor
                .as_ref()
                .expect("saving session")
                .save_png_new(&path)
            {
                Ok(()) => "PNG 已另存为新文件；当前编辑仍可继续。".to_owned(),
                Err(error) => format!("另存失败：{error} 当前编辑已保留。"),
            },
        };
    }
    render(hwnd);
}

fn update_text_preview(hwnd: HWND) {
    let input = unsafe { GetDlgItem(hwnd, TEXT_INPUT) };
    let n = unsafe { GetWindowTextLengthW(input) }.max(0) as usize;
    let mut units = vec![0u16; n + 1];
    let read =
        unsafe { GetWindowTextW(input, units.as_mut_ptr(), units.len() as i32) }.max(0) as usize;
    let value = String::from_utf16_lossy(&units[..read]);
    let settings = (unsafe { state_mut(hwnd) }).and_then(|s| {
        s.text_preview = None;
        let origin = s.session.text_origin?;
        let editor = s.session.editor.as_ref()?;
        Some((
            origin,
            FONT_SIZES[s.session.font_size],
            editor
                .source()
                .width()
                .saturating_sub(origin.x.max(0) as u32),
            COLORS[s.session.color].1,
        ))
    });
    if let Some((origin, size, width, color)) = settings {
        let result = if value.trim().is_empty() {
            Ok(None)
        } else {
            text::stamp(value, size, width).map(|stamp| {
                Some(Annotation::Text {
                    origin,
                    stamp: std::sync::Arc::new(stamp),
                    color,
                })
            })
        };
        if let Some(s) = unsafe { state_mut(hwnd) } {
            match result {
                Ok(a) => s.text_preview = a,
                Err(e) => s.session.status = e,
            }
            s.rebuild_preview();
        }
    }
    render(hwnd);
}

fn apply_text(hwnd: HWND) -> bool {
    update_text_preview(hwnd);
    let applied = if let Some(s) = unsafe { state_mut(hwnd) } {
        match s.text_preview.take() {
            Some(Annotation::Text { stamp, .. }) => match s.session.apply_text(stamp) {
                Ok(changed) => changed,
                Err(e) => {
                    s.session.status = e;
                    false
                }
            },
            _ => {
                s.session.status = "请输入文字，再点击“应用文字”或 Ctrl+Enter。".to_owned();
                false
            }
        }
    } else {
        false
    };
    if let Some(s) = unsafe { state_mut(hwnd) } {
        s.rebuild_preview();
    }
    render(hwnd);
    if applied && unsafe { IsWindowVisible(hwnd) } != 0 {
        unsafe { SetFocus(GetDlgItem(hwnd, CANVAS)) };
    }
    applied
}

fn finish_text_if_pending(hwnd: HWND) -> bool {
    if (unsafe { state_mut(hwnd) }).is_some_and(|s| s.session.text_origin.is_some()) {
        apply_text(hwnd)
    } else {
        true
    }
}

fn copy_image(hwnd: HWND) {
    if !finish_text_if_pending(hwnd) {
        return;
    }
    cancel_gesture(hwnd);
    let Some((port, image)) = (unsafe { state_mut(hwnd) }).and_then(|s| {
        if s.busy() {
            return None;
        }
        match s.session.editor.as_ref()?.render() {
            Ok(image) => {
                s.saving = true;
                Some((s.ports.copy_image.clone(), image))
            }
            Err(e) => {
                s.session.status = e.to_string();
                None
            }
        }
    }) else {
        render(hwnd);
        return;
    };
    render(hwnd);
    let identity = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let result = port(hwnd, &image);
    if unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } != identity {
        return;
    }
    if let Some(s) = unsafe { state_mut(hwnd) } {
        s.saving = false;
        s.session.status = match result {
            Ok(()) => format!(
                "已复制 {} × {} 像素图像，可粘贴到其他应用。",
                image.width(),
                image.height()
            ),
            Err(e) => format!("{e} 当前编辑已保留。"),
        };
    }
    render(hwnd);
}

fn command(hwnd: HWND, id: i32) {
    if id == CLOSE {
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        return;
    }
    if (unsafe { state_mut(hwnd) }).is_none_or(|s| s.busy()) {
        return;
    }
    match id {
        CAPTURE => {
            begin_capture(hwnd, CaptureMode::FullDisplay);
            return;
        }
        REGION_CAPTURE => {
            begin_capture(hwnd, CaptureMode::Region);
            return;
        }
        SAVE => {
            save(hwnd);
            return;
        }
        COPY => {
            copy_image(hwnd);
            return;
        }
        TEXT_APPLY => {
            apply_text(hwnd);
            return;
        }
        _ => {}
    }
    cancel_gesture(hwnd);
    if let Some(s) = unsafe { state_mut(hwnd) } {
        match id {
            CROP => s.session.choose_tool(Tool::Crop),
            RECTANGLE => s.session.choose_tool(Tool::Rectangle),
            ARROW => s.session.choose_tool(Tool::Arrow),
            PEN => s.session.choose_tool(Tool::Pen),
            HIGHLIGHTER => s.session.choose_tool(Tool::Highlighter),
            MOSAIC => s.session.choose_tool(Tool::Mosaic),
            TEXT => s.session.choose_tool(Tool::Text),
            ERASER => s.session.choose_tool(Tool::Eraser),
            UNDO => {
                s.session.undo();
            }
            REDO => {
                s.session.redo();
            }
            RESET_CROP => {
                s.session.reset_crop();
            }
            _ => return,
        }
        s.rebuild_preview();
    }
    render(hwnd);
}

fn cancel_gesture(hwnd: HWND) -> bool {
    let changed = (unsafe { state_mut(hwnd) }).is_some_and(|s| {
        let changed = s.session.cancel();
        s.text_preview = None;
        if changed {
            s.rebuild_preview();
        }
        changed
    });
    let canvas = unsafe { GetDlgItem(hwnd, CANVAS) };
    if canvas != 0 && unsafe { GetCapture() } == canvas {
        unsafe { ReleaseCapture() };
    }
    if changed {
        render(hwnd);
    }
    changed
}

fn viewport(canvas: HWND) -> Option<Viewport> {
    let parent = unsafe { GetParent(canvas) };
    let mut area: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(canvas, &mut area) };
    (unsafe { state_mut(parent) }).and_then(|s| {
        s.session.editor.as_ref().and_then(|editor| {
            Viewport::fit(area.right, area.bottom, px(10, dpi(parent)), editor.crop())
        })
    })
}

fn pointer(canvas: HWND, msg: u32, p: Point) {
    let parent = unsafe { GetParent(canvas) };
    if (unsafe { state_mut(parent) }).is_none_or(|s| s.busy() || s.preview.is_none()) {
        return;
    }
    let Some(view) = viewport(canvas) else {
        return;
    };
    if msg == WM_LBUTTONDOWN && !view.contains(p) {
        return;
    }
    let p = view.image_edge(p);
    if (unsafe { state_mut(parent) }).is_some_and(|s| s.session.tool == Tool::Text) {
        if msg == WM_LBUTTONDOWN {
            if !finish_text_if_pending(parent) {
                return;
            }
            if let Some(s) = unsafe { state_mut(parent) } {
                s.session.begin(p);
            }
            update_text_preview(parent);
            if unsafe { IsWindowVisible(parent) } != 0 {
                unsafe { SetFocus(GetDlgItem(parent, TEXT_INPUT)) };
            }
        }
        return;
    }
    if let Some(s) = unsafe { state_mut(parent) } {
        match msg {
            WM_LBUTTONDOWN => {
                s.session.begin(p);
            }
            WM_MOUSEMOVE => {
                if !s.session.motion(p) {
                    return;
                }
            }
            WM_LBUTTONUP => {
                let _ = s.session.finish(p);
            }
            _ => return,
        }
        s.rebuild_preview();
    }
    if msg == WM_LBUTTONDOWN && unsafe { IsWindowVisible(parent) } != 0 {
        unsafe {
            SetFocus(canvas);
            SetCapture(canvas);
        }
    }
    if msg == WM_LBUTTONUP && unsafe { GetCapture() } == canvas {
        unsafe { ReleaseCapture() };
    }
    render(parent);
}

fn paint(canvas: HWND, dc: HDC) {
    let mut area: RECT = unsafe { zeroed() };
    let parent = unsafe { GetParent(canvas) };
    let palette = (unsafe { state_mut(parent) })
        .map(|s| s.theme.palette())
        .unwrap_or_else(|| ThemeSurface::from_env().palette());
    let bg_brush = (unsafe { state_mut(parent) })
        .map(|s| s.theme.surface_brush())
        .unwrap_or_else(|| unsafe { GetSysColorBrush(COLOR_APPWORKSPACE) });
    unsafe {
        GetClientRect(canvas, &mut area);
        FillRect(dc, &area, bg_brush);
    }
    let view = viewport(canvas);
    let font = (unsafe { state_mut(parent) }).map(|s| s.font).unwrap_or(0);
    let _font = if font != 0 {
        backend::Selected::new(dc, font).ok()
    } else {
        None
    };
    let Some(s) = (unsafe { state_mut(parent) }) else {
        return;
    };
    if let (Some(preview), Some(view)) = (&s.preview, view) {
        let d = view.destination;
        unsafe {
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchDIBits(
                dc,
                d.left,
                d.top,
                d.width() as i32,
                d.height() as i32,
                0,
                0,
                preview.width as i32,
                preview.height as i32,
                preview.bgra.as_ptr().cast(),
                &backend::bitmap_info(preview.width, preview.height),
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
        if let Some(g) = s.session.gesture.as_ref().filter(|g| g.tool == Tool::Crop) {
            let r = g.rect();
            let a = view.canvas_edge(Point::new(r.left, r.top));
            let b = view.canvas_edge(Point::new(r.right, r.bottom));
            // Invert the border so a crop remains visible over a white image.
            unsafe {
                DrawFocusRect(
                    dc,
                    &RECT {
                        left: a.x,
                        top: a.y,
                        right: b.x,
                        bottom: b.y,
                    },
                );
            }
        }
    } else {
        let label = wide(tr(
            s.theme.language(),
            "尚未捕获\n点击“捕获当前屏幕”后，在这里拖动裁切或添加标注。\n图片只在显式另存时写入新 PNG 文件。",
            "尚未擷取\n點擊「擷取目前螢幕」後，在此拖曳裁切或加入標註。\n圖片僅於顯式另存時寫入新 PNG 檔案。",
            "No capture yet\nClick \"Capture Screen\" then drag here to crop or annotate.\nImages are written to a new PNG only when explicitly saved.",
        ));
        let mut text = area;
        text.left += px(16, dpi(parent));
        text.right -= px(16, dpi(parent));
        text.top += px(44, dpi(parent));
        unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, palette.muted);
            DrawTextW(
                dc,
                label.as_ptr(),
                -1,
                &mut text,
                DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
            );
        }
    }
}

fn point(lp: LPARAM) -> Point {
    Point::new(
        lp as u16 as i16 as i32,
        (lp as u32 >> 16) as u16 as i16 as i32,
    )
}

unsafe extern "system" fn canvas_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_GETDLGCODE => DLGC_WANTARROWS as isize,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            paint(hwnd, dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE => {
            pointer(hwnd, msg, point(lp));
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            cancel_gesture(GetParent(hwnd));
            0
        }
        WM_SETFONT => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_KEYDOWN => {
            key_command(
                GetParent(hwnd),
                wp as u16,
                (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0,
                (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0,
            );
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn key_command(hwnd: HWND, key: u16, ctrl: bool, shift: bool) -> bool {
    if key == VK_ESCAPE {
        if !cancel_capture(hwnd) && !cancel_gesture(hwnd) {
            unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
        return true;
    }
    let id = match (key, ctrl, shift) {
        (0x5a, true, false) => UNDO,
        (0x59, true, _) | (0x5a, true, true) => REDO,
        (0x53, true, _) => SAVE,
        (0x43, true, _) => COPY,
        (VK_RETURN, true, _) => TEXT_APPLY,
        (0x43, false, true) => REGION_CAPTURE,
        (0x43, false, false) => CROP,
        (0x52, false, _) => RECTANGLE,
        (0x41, false, _) => ARROW,
        (0x42, false, _) => PEN,
        (0x48, false, _) => HIGHLIGHTER,
        (0x4d, false, _) => MOSAIC,
        (0x54, false, _) => TEXT,
        (0x45, false, _) => ERASER,
        _ => return false,
    };
    if unsafe { IsWindowEnabled(GetDlgItem(hwnd, id)) } != 0 {
        command(hwnd, id);
    }
    true
}

fn keyboard(hwnd: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } as u16 & 0x8000 != 0;
    let shift = unsafe { GetKeyState(VK_SHIFT as i32) } as u16 & 0x8000 != 0;
    keyboard_with_modifiers(hwnd, msg, ctrl, shift)
}

fn keyboard_with_modifiers(hwnd: HWND, msg: &MSG, ctrl: bool, shift: bool) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    let target = msg.hwnd;
    if target != hwnd && unsafe { IsChild(hwnd, target) } == 0 {
        return false;
    }
    if target == unsafe { GetDlgItem(hwnd, TEXT_INPUT) } {
        if msg.wParam == 0x41 && ctrl && !shift {
            // Native multiline Win32 EDIT does not bind Ctrl+A by default;
            // select all UTF-16 units cleanly while keeping focus on EDIT.
            unsafe { SendMessageW(target, EM_SETSEL_MSG, 0, -1) };
            return true;
        }
        if msg.wParam == 0x53 && ctrl {
            // Save commits a pending text stamp before opening the PNG chooser.
            command(hwnd, SAVE);
            return true;
        }
        if msg.wParam == VK_RETURN as usize && ctrl {
            command(hwnd, TEXT_APPLY);
            return true;
        }
        if msg.wParam == VK_ESCAPE as usize {
            cancel_gesture(hwnd);
            if unsafe { IsWindowVisible(hwnd) } != 0 {
                unsafe { SetFocus(GetDlgItem(hwnd, CANVAS)) };
            }
            return true;
        }
        // Native edit owns typing, IME, selection, copy and local undo.
        return false;
    }
    if [DISPLAY, COLOR, WIDTH, FONT_SIZE].iter().any(|&id| unsafe {
        GetDlgItem(hwnd, id) == target && SendMessageW(target, CB_GETDROPPEDSTATE, 0, 0) != 0
    }) {
        return false;
    }
    if key_command(hwnd, msg.wParam as u16, ctrl, shift) {
        return true;
    }
    let id = unsafe { GetDlgCtrlID(target) };
    if msg.wParam == VK_RETURN as usize
        && BUTTONS.contains(&id)
        && target == unsafe { GetDlgItem(hwnd, id) }
        && unsafe { IsWindowEnabled(target) } != 0
    {
        unsafe { SendMessageW(hwnd, WM_COMMAND, id as usize, target) };
        return true;
    }
    false
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            1
        }
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => {
                apply_skin(hwnd);
                0
            }
            Err(error) => {
                if let Some(s) = state_mut(hwnd) {
                    s.create_error = Some(error);
                }
                -1
            }
        },
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            let notification = wp >> 16;
            if lp == 0 || lp != GetDlgItem(hwnd, id) || IsWindowEnabled(lp) == 0 {
                return 0;
            }
            if notification == BN_CLICKED as usize && BUTTONS.contains(&id) {
                command(hwnd, id);
            } else if notification == EN_CHANGE as usize && id == TEXT_INPUT {
                update_text_preview(hwnd);
            } else if notification == CBN_SELCHANGE as usize
                && [COLOR, WIDTH, FONT_SIZE].contains(&id)
            {
                let pending_text = state_mut(hwnd).is_some_and(|s| s.session.text_origin.is_some());
                if !pending_text {
                    cancel_gesture(hwnd);
                }
                let selected = SendMessageW(lp, CB_GETCURSEL, 0, 0);
                if let Some(s) = state_mut(hwnd).filter(|s| !s.busy()) {
                    if id == COLOR && (0..COLORS.len() as isize).contains(&selected) {
                        s.session.color = selected as usize;
                    }
                    if id == WIDTH && (0..WIDTHS.len() as isize).contains(&selected) {
                        s.session.width = selected as usize;
                    }
                    if id == FONT_SIZE && (0..FONT_SIZES.len() as isize).contains(&selected) {
                        s.session.font_size = selected as usize;
                    }
                }
                if pending_text {
                    update_text_preview(hwnd);
                } else {
                    render(hwnd);
                }
            }
            0
        }
        WM_TIMER if wp == CAPTURE_TIMER => {
            finish_capture(hwnd);
            0
        }
        WM_KEYDOWN => {
            if key_command(
                hwnd,
                wp as u16,
                GetKeyState(VK_CONTROL as i32) as u16 & 0x8000 != 0,
                GetKeyState(VK_SHIFT as i32) as u16 & 0x8000 != 0,
            ) {
                0
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_SIZE => {
            if wp != SIZE_MINIMIZED as usize {
                layout(hwnd);
            }
            0
        }
        WM_DPICHANGED => {
            if lp != 0 {
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    0,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            rebuild_font(hwnd);
            layout(hwnd);
            0
        }
        WM_DISPLAYCHANGE => {
            cancel_capture(hwnd);
            cancel_gesture(hwnd);
            refresh_displays(hwnd);
            render(hwnd);
            0
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(lp as *mut MINMAXINFO);
            let scale = scale_for(hwnd);
            m.ptMinTrackSize.x = px_scaled(680, dpi(hwnd), scale);
            m.ptMinTrackSize.y = px_scaled(540, dpi(hwnd), scale);
            0
        }
        WM_ERASEBKGND => {
            if let Some(s) = state_mut(hwnd) {
                s.theme.erase_background(hwnd, wp as HDC);
                return 1;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            if let Some(s) = state_mut(hwnd) {
                let is_edit = msg == WM_CTLCOLOREDIT;
                let brush = s.theme.ctl_color(wp as HDC, is_edit);
                if !is_edit && IsWindowEnabled(lp) == 0 {
                    SetTextColor(wp as HDC, s.theme.palette().muted);
                }
                return brush;
            }
            SetBkColor(wp as HDC, GetSysColor(COLOR_WINDOW));
            SetTextColor(
                wp as HDC,
                GetSysColor(if IsWindowEnabled(lp) != 0 {
                    COLOR_WINDOWTEXT
                } else {
                    COLOR_GRAYTEXT
                }),
            );
            GetSysColorBrush(COLOR_WINDOW)
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            reload_preferences(hwnd);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, CAPTURE_TIMER);
            let overlay = state_mut(hwnd)
                .map(|s| std::mem::replace(&mut s.region_overlay, 0))
                .unwrap_or(0);
            if overlay != 0 {
                region_overlay::destroy_overlay(overlay);
            }
            let canvas = GetDlgItem(hwnd, CANVAS);
            if canvas != 0 && GetCapture() == canvas {
                ReleaseCapture();
            }
            let owns_loop = state_mut(hwnd).is_some_and(|s| {
                s.pending = None;
                s.saving = false;
                s.session.cancel();
                s.session.editor = None;
                s.preview = None;
                let owns = std::mem::replace(&mut s.owns_loop, false);
                s.quit_posted = owns;
                owns
            });
            // DestroyWindow alone does not unblock GetMessage when WM_CLOSE
            // arrives via a synchronous cross-thread SendMessage.
            if owns_loop {
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ if msg == preferences_changed_message() && msg != 0 => {
            reload_preferences(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn create_window(ports: Ports) -> Result<Window, String> {
    let module = unsafe { GetModuleHandleW(null()) };
    for (class, procedure, cursor) in [
        (
            WINDOW_CLASS,
            window_proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
            IDC_ARROW,
        ),
        (CANVAS_CLASS, canvas_proc, IDC_CROSS),
    ] {
        let name = wide(class);
        let mut wc: WNDCLASSEXW = unsafe { zeroed() };
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.hInstance = module;
        wc.lpfnWndProc = Some(procedure);
        wc.lpszClassName = name.as_ptr();
        wc.hCursor = unsafe { LoadCursorW(0, cursor) };
        wc.hbrBackground = unsafe { GetSysColorBrush(COLOR_WINDOW) };
        if unsafe { RegisterClassExW(&wc) } == 0
            && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
        {
            return Err(system_error("注册截图面板"));
        }
    }
    let theme = ThemeSurface::from_env();
    let initial_scale = theme.interface_scale();
    let initial_title = window_title(theme.language());
    let mut state = Box::new(UnsafeCell::new(State {
        session: Session::new(),
        ports,
        displays: Vec::new(),
        preview: None,
        pending: None,
        region_overlay: 0,
        saving: false,
        owns_loop: false,
        quit_posted: false,
        font: 0,
        create_error: None,
        text_preview: None,
        theme,
    }));
    let initial = unsafe { GetDpiForSystem() }.max(96);
    let mut work: RECT = unsafe { zeroed() };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) };
    let mut frame = RECT {
        left: 0,
        top: 0,
        right: px_scaled(900, initial, initial_scale),
        bottom: px_scaled(680, initial, initial_scale),
    };
    unsafe {
        AdjustWindowRectExForDpi(
            &mut frame,
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            0,
            WS_EX_CONTROLPARENT,
            initial,
        )
    };
    let width = (frame.right - frame.left).min((work.right - work.left).max(680));
    let height = (frame.bottom - frame.top).min((work.bottom - work.top).max(540));
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            wide(WINDOW_CLASS).as_ptr(),
            wide(initial_title).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) / 2,
            width,
            height,
            0,
            0,
            module,
            state.get().cast(),
        )
    };
    if hwnd == 0 {
        let s = state.get_mut();
        if s.font != 0 {
            unsafe { DeleteObject(s.font) };
        }
        return Err(s
            .create_error
            .take()
            .unwrap_or_else(|| system_error("创建截图面板")));
    }
    Ok(Window { hwnd, state })
}

fn owned_loop(window: &Window) -> Result<(), String> {
    if !window.alive() {
        return Ok(());
    }
    unsafe { (*window.state.get()).owns_loop = true };
    let result = (|| loop {
        let mut msg: MSG = unsafe { zeroed() };
        let received = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
        if received < 0 {
            break Err(system_error("读取截图面板消息"));
        }
        if received == 0 {
            if !window.state().quit_posted {
                unsafe { PostQuitMessage(msg.wParam as i32) };
            }
            break Ok(());
        }
        let overlay = window.state().region_overlay;
        let is_overlay = overlay != 0 && msg.hwnd == overlay;
        if is_overlay {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        } else if !keyboard(window.hwnd, &msg)
            && unsafe { IsDialogMessageW(window.hwnd, &msg) } == 0
        {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    })();
    unsafe { (*window.state.get()).owns_loop = false };
    result
}

pub(super) fn run() -> Result<(), String> {
    ime::prepare_registered_test_thread()?;
    let _com = ComScope::new()?;
    let _dpi = DpiScope::new();
    let window = create_window(Ports {
        capture: Rc::new(backend::ScreenCapture),
        choose_png: Rc::new(backend::choose_png),
        copy_image: Rc::new(clipboard::copy),
    })?;
    unsafe { ShowWindow(window.hwnd, SW_SHOWNORMAL) };
    owned_loop(&window)
}

pub(super) fn self_check() -> Result<(), String> {
    verification::exercise()
}

pub(super) fn native_edit_self_check() -> Result<(), String> {
    clipboard::verify_test_isolation()?;
    verification::native_edit_exercise()
}
