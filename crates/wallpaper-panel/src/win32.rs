use crate::panel::{Panel, PanelStatus};
use crate::{control_ids as ids, WINDOW_CLASS};
use harbor_wallpaper_windows::WindowsWallpaperBackend;
use std::cell::{Cell, RefCell};
use std::env;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{GetStockObject, UpdateWindow, COLOR_BTNFACE, DEFAULT_GUI_FONT, HBRUSH},
    Storage::FileSystem::GetDriveTypeW,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::Dialogs::{
            GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
            OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
        Input::KeyboardAndMouse::EnableWindow,
        WindowsAndMessaging::*,
    },
};

const TITLE: &str = "HarborDesk · 静态壁纸预览";
const WIDTH: i32 = 720;
const HEIGHT: i32 = 340;
const WS_CLIPCHILDREN_STYLE: u32 = 0x0200_0000;
const WS_TABSTOP_STYLE: u32 = 0x0001_0000;
const WS_GROUP_STYLE: u32 = 0x0002_0000;
const BS_PUSHBUTTON_STYLE: u32 = 0;
const SS_LEFT_STYLE: u32 = 0;
const BM_CLICK_MESSAGE: u32 = 0x00F5;
const MAX_PICKER_PATH: usize = 32_768;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_RAMDISK: u32 = 6;

thread_local! {
    static UI: RefCell<Option<UiState>> = const { RefCell::new(None) };
    static SUPPRESS_QUIT: Cell<bool> = const { Cell::new(false) };
}

struct QuitSuppression;

impl QuitSuppression {
    fn enter() -> Self {
        SUPPRESS_QUIT.with(|suppress| suppress.set(true));
        Self
    }
}

impl Drop for QuitSuppression {
    fn drop(&mut self) {
        SUPPRESS_QUIT.with(|suppress| suppress.set(false));
    }
}

struct UiState {
    panel: Panel,
    status: HWND,
    selected_image: HWND,
    choose: HWND,
    apply: HWND,
    restore: HWND,
}

impl UiState {
    fn new(panel: Panel) -> Self {
        Self {
            panel,
            status: 0,
            selected_image: 0,
            choose: 0,
            apply: 0,
            restore: 0,
        }
    }
}

pub(crate) fn run() -> Result<(), String> {
    let data_dir = local_data_dir()?;
    let backend = WindowsWallpaperBackend::connect()
        .map_err(|_| "无法连接 Windows 桌面壁纸接口。".to_owned())?;
    let panel = Panel::open_in(data_dir, backend)?;
    run_native(panel, true)
}

fn local_data_dir() -> Result<PathBuf, String> {
    let base = env::var_os("LOCALAPPDATA")
        .ok_or_else(|| "找不到当前用户的 LOCALAPPDATA 配置目录。".to_owned())?;
    let base = PathBuf::from(base);
    if !base.is_absolute() {
        return Err("LOCALAPPDATA 必须是绝对路径。".into());
    }
    Ok(base.join("HarborDesk").join("WallpaperPanel"))
}

fn run_native(panel: Panel, visible: bool) -> Result<(), String> {
    UI.with(|slot| *slot.borrow_mut() = Some(UiState::new(panel)));
    let instance = unsafe { GetModuleHandleW(null()) };
    if instance == 0 {
        clear_ui();
        return Err("无法获取窗口模块句柄。".into());
    }
    register_class(instance)?;

    let title = wide(TITLE);
    let class_name = wide(WINDOW_CLASS);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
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
        clear_ui();
        return Err("无法创建壁纸预览窗口。".into());
    }
    if !controls_created() {
        unsafe { DestroyWindow(hwnd) };
        clear_ui();
        return Err("无法创建壁纸预览窗口控件。".into());
    }

    if visible {
        unsafe {
            ShowWindow(hwnd, SW_SHOWNORMAL);
            UpdateWindow(hwnd);
        }
        let exit_code = message_loop();
        clear_ui();
        if exit_code == 0 {
            Ok(())
        } else {
            Err("壁纸预览窗口消息循环异常退出。".into())
        }
    } else {
        Ok(())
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
        hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
        lpszMenuName: null(),
        lpszClassName: name.as_ptr(),
    };
    let registered = unsafe { RegisterClassW(&class) };
    if registered == 0 && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
        return Err("无法注册壁纸预览窗口类。".into());
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            if create_controls(hwnd).is_err() {
                return -1;
            }
            refresh_controls();
            0
        }
        WM_COMMAND => {
            let control_id = (wparam & 0xFFFF) as u32;
            match control_id {
                ids::CHOOSE_IMAGE => choose_image(hwnd),
                ids::APPLY_PREVIEW => with_panel_mut(|panel| {
                    panel.apply_preview();
                }),
                ids::RESTORE => with_panel_mut(|panel| {
                    panel.restore();
                }),
                ids::CLOSE => {
                    if request_close() {
                        DestroyWindow(hwnd);
                    }
                    return 0;
                }
                _ => return DefWindowProcW(hwnd, message, wparam, lparam),
            }
            refresh_controls();
            0
        }
        WM_CLOSE => {
            if request_close() {
                DestroyWindow(hwnd);
            } else {
                refresh_controls();
            }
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

fn create_controls(parent: HWND) -> Result<(), ()> {
    let instance = unsafe { GetModuleHandleW(null()) };
    let intro = create_child(
        parent,
        "STATIC",
        "所选图片会用于所有显示器，并保留当前填充方式。",
        18,
        18,
        660,
        26,
        0,
        SS_LEFT_STYLE,
        instance,
    )?;
    let status = create_child(
        parent,
        "STATIC",
        "",
        18,
        52,
        660,
        50,
        ids::STATUS,
        SS_LEFT_STYLE,
        instance,
    )?;
    let selected = create_child(
        parent,
        "STATIC",
        "尚未选择图片",
        18,
        112,
        660,
        28,
        ids::SELECTED_IMAGE,
        SS_LEFT_STYLE,
        instance,
    )?;
    let choose = create_child(
        parent,
        "BUTTON",
        "选择本机图片…",
        18,
        166,
        190,
        42,
        ids::CHOOSE_IMAGE,
        WS_TABSTOP_STYLE | WS_GROUP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let apply = create_child(
        parent,
        "BUTTON",
        "应用预览",
        220,
        166,
        190,
        42,
        ids::APPLY_PREVIEW,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let restore = create_child(
        parent,
        "BUTTON",
        "尝试恢复",
        422,
        166,
        155,
        42,
        ids::RESTORE,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let close = create_child(
        parent,
        "BUTTON",
        "关闭",
        590,
        166,
        100,
        42,
        ids::CLOSE,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
    for child in [intro, status, selected, choose, apply, restore, close] {
        unsafe { SendMessageW(child, WM_SETFONT, font as WPARAM, 1) };
    }
    UI.with(|slot| {
        let mut slot = slot.borrow_mut();
        let ui = slot.as_mut().ok_or(())?;
        ui.status = status;
        ui.selected_image = selected;
        ui.choose = choose;
        ui.apply = apply;
        ui.restore = restore;
        Ok::<(), ()>(())
    })?;
    Ok(())
}

fn create_child(
    parent: HWND,
    class: &str,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: u32,
    extra_style: u32,
    instance: HINSTANCE,
) -> Result<HWND, ()> {
    let class = wide(class);
    let text = wide(text);
    let child = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            WS_CHILD | WS_VISIBLE | extra_style,
            x,
            y,
            width,
            height,
            parent,
            id as usize as HMENU,
            instance,
            null(),
        )
    };
    if child == 0 {
        Err(())
    } else {
        Ok(child)
    }
}

fn choose_image(owner: HWND) {
    if !with_panel(|panel| panel.can_choose_image()) {
        return;
    }
    if let Some(path) = open_image_dialog(owner) {
        with_panel_mut(|panel| {
            panel.select_image(path);
        });
    }
}

fn open_image_dialog(owner: HWND) -> Option<PathBuf> {
    let filter = wide("图片文件\0*.bmp;*.jpg;*.jpeg;*.png\0所有文件\0*.*\0\0");
    let mut file = vec![0u16; MAX_PICKER_PATH];
    let mut dialog: OPENFILENAMEW = unsafe { zeroed() };
    dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = owner;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.lpstrFile = file.as_mut_ptr();
    dialog.nMaxFile = file.len() as u32;
    dialog.Flags = OFN_FILEMUSTEXIST
        | OFN_PATHMUSTEXIST
        | OFN_NOCHANGEDIR
        | OFN_HIDEREADONLY
        | OFN_DONTADDTORECENT;
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return None;
    }
    let length = file.iter().position(|unit| *unit == 0)?;
    Some(PathBuf::from(std::ffi::OsString::from_wide(
        &file[..length],
    )))
}

pub(crate) fn is_local_image_volume(path: &std::path::Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    if text.len() < 3 || !text.as_bytes()[0].is_ascii_alphabetic() || &text[1..3] != ":\\" {
        return false;
    }
    let root = wide(&text[..3]);
    // Query the local drive mapping before metadata is read so a mapped
    // network drive is rejected without opening a file on that share.
    matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_REMOVABLE | DRIVE_FIXED | DRIVE_RAMDISK
    )
}

fn request_close() -> bool {
    let may_close = with_panel_mut(|panel| panel.request_close());
    refresh_controls();
    may_close
}

fn refresh_controls() {
    let Some((
        status_hwnd,
        image_hwnd,
        choose,
        apply,
        restore,
        message,
        image,
        choose_enabled,
        apply_enabled,
        restore_enabled,
    )) = UI.with(|slot| {
        let slot = slot.borrow();
        let ui = slot.as_ref()?;
        Some((
            ui.status,
            ui.selected_image,
            ui.choose,
            ui.apply,
            ui.restore,
            ui.panel.status_message(),
            ui.panel.selected_image_name(),
            ui.panel.can_choose_image(),
            ui.panel.can_apply_preview(),
            ui.panel.can_restore(),
        ))
    })
    else {
        return;
    };
    let status_text = wide(message);
    let image_text = wide(image.as_deref().unwrap_or("尚未选择图片"));
    unsafe {
        SetWindowTextW(status_hwnd, status_text.as_ptr());
        SetWindowTextW(image_hwnd, image_text.as_ptr());
        EnableWindow(choose, i32::from(choose_enabled));
        EnableWindow(apply, i32::from(apply_enabled));
        EnableWindow(restore, i32::from(restore_enabled));
    }
}

fn with_panel<R>(f: impl FnOnce(&Panel) -> R) -> R
where
    R: Default,
{
    UI.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or_else(R::default, |ui| f(&ui.panel))
    })
}

fn with_panel_mut<R>(f: impl FnOnce(&mut Panel) -> R) -> R
where
    R: Default,
{
    UI.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map_or_else(R::default, |ui| f(&mut ui.panel))
    })
}

fn controls_created() -> bool {
    UI.with(|slot| {
        slot.borrow().as_ref().is_some_and(|ui| {
            ui.status != 0
                && ui.selected_image != 0
                && ui.choose != 0
                && ui.apply != 0
                && ui.restore != 0
        })
    })
}

fn message_loop() -> i32 {
    let mut message: MSG = unsafe { zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, 0, 0, 0) };
        if result == -1 {
            return 1;
        }
        if result == 0 {
            return message.wParam as i32;
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn clear_ui() {
    UI.with(|slot| *slot.borrow_mut() = None);
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn self_check() -> Result<(), String> {
    use crate::self_check::{TestBackend, TestDirectory};

    let _suppress_quit = QuitSuppression::enter();
    let root = TestDirectory::new("native-ui-acceptance");
    let image = root.image("ui-preview.png");
    let backend = TestBackend::new();
    let observer = backend.clone();
    let original = observer.state();
    let mut panel = Panel::open_in(root.path().join("isolated-profile"), backend)?;
    if panel.select_image(&image) != PanelStatus::ImageSelected {
        return Err("hidden Win32 acceptance could not select its isolated image".into());
    }
    let hwnd = create_hidden_window(panel)?;
    let apply = unsafe { GetDlgItem(hwnd, ids::APPLY_PREVIEW as i32) };
    if apply == 0 {
        unsafe { DestroyWindow(hwnd) };
        clear_ui();
        return Err("hidden Win32 acceptance could not locate Apply Preview".into());
    }
    unsafe { SendMessageW(apply, BM_CLICK_MESSAGE, 0, 0) };
    if current_status() != PanelStatus::PreviewActive
        || observer.setter_calls() != original.monitors.len()
    {
        unsafe { DestroyWindow(hwnd) };
        clear_ui();
        return Err("hidden Apply Preview control did not use the injected backend".into());
    }

    let restore = unsafe { GetDlgItem(hwnd, ids::RESTORE as i32) };
    unsafe { SendMessageW(restore, BM_CLICK_MESSAGE, 0, 0) };
    let normal_preview_restored = current_status() == PanelStatus::Restored
        && observer.state() == original
        && observer.setter_calls() == original.monitors.len() * 2;
    let close = unsafe { GetDlgItem(hwnd, ids::CLOSE as i32) };
    unsafe { SendMessageW(close, BM_CLICK_MESSAGE, 0, 0) };
    clear_ui();
    if !normal_preview_restored {
        return Err("hidden Restore control did not restore the injected desktop".into());
    }

    let close_backend = TestBackend::new();
    let close_observer = close_backend.clone();
    let close_original = close_observer.state();
    let mut panel = Panel::open_in(root.path().join("close-profile"), close_backend)?;
    panel.select_image(&image);
    let hwnd = create_hidden_window(panel)?;
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, ids::APPLY_PREVIEW as i32),
            BM_CLICK_MESSAGE,
            0,
            0,
        );
        SendMessageW(GetDlgItem(hwnd, ids::CLOSE as i32), BM_CLICK_MESSAGE, 0, 0);
    }
    let close_restored = current_status() == PanelStatus::Restored
        && close_observer.state() == close_original
        && close_observer.setter_calls() == close_original.monitors.len() * 2;
    clear_ui();
    if !close_restored {
        return Err("hidden Close control failed to restore the active preview".into());
    }

    let conflict_backend = TestBackend::new();
    let conflict_observer = conflict_backend.clone();
    let mut panel = Panel::open_in(root.path().join("conflict-profile"), conflict_backend)?;
    panel.select_image(&image);
    let hwnd = create_hidden_window(panel)?;
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, ids::APPLY_PREVIEW as i32),
            BM_CLICK_MESSAGE,
            0,
            0,
        );
    }
    conflict_observer.external_set("PANEL-TEST-DISPLAY-1", r"C:\manual-change.png");
    let writes_for_changed_monitor = conflict_observer.set_calls_for("PANEL-TEST-DISPLAY-1");
    unsafe {
        SendMessageW(GetDlgItem(hwnd, ids::CLOSE as i32), BM_CLICK_MESSAGE, 0, 0);
    }
    let conflict_visible = current_status() == PanelStatus::ExternalChange
        && conflict_observer.set_calls_for("PANEL-TEST-DISPLAY-1") == writes_for_changed_monitor
        && conflict_observer.state().monitors[0].path.as_deref() == Some(r"C:\manual-change.png")
        && conflict_observer.state().monitors[1].path.as_deref()
            == Some(r"D:\isolated-test\original-two.png");
    unsafe {
        SendMessageW(GetDlgItem(hwnd, ids::CLOSE as i32), BM_CLICK_MESSAGE, 0, 0);
    }
    clear_ui();
    if !conflict_visible {
        return Err("hidden close control failed to preserve an external wallpaper change".into());
    }
    Ok(())
}

fn create_hidden_window(panel: Panel) -> Result<HWND, String> {
    UI.with(|slot| *slot.borrow_mut() = Some(UiState::new(panel)));
    let instance = unsafe { GetModuleHandleW(null()) };
    register_class(instance)?;
    let class = wide(WINDOW_CLASS);
    let title = wide(TITLE);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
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
    if hwnd == 0 || !controls_created() {
        if hwnd != 0 {
            unsafe { DestroyWindow(hwnd) };
        }
        clear_ui();
        return Err("could not create hidden native controls for UI acceptance".into());
    }
    Ok(hwnd)
}

fn current_status() -> PanelStatus {
    UI.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or(PanelStatus::RecoveryFailed, |ui| ui.panel.status())
    })
}
