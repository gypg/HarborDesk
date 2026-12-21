use crate::panel::{CatalogTab, MonitorTarget, Panel, PanelStatus};
use crate::{control_ids as ids, WINDOW_CLASS};
use harbor_app_preferences::{
    resolve_data_root,
    runtime::{
        observe_running_game_executables, preferences_changed_message, ThemeSurface,
    },
    scale_dip, tr, Language,
};
use harbor_wallpaper_core::{CatalogFailure, DisplayRect};
use harbor_wallpaper_windows::{
    workerw::{
        is_display_covered_native, is_external_app_foreground_native,
        register_taskbar_created_message, NativeDynamicHost,
    },
    WindowsWallpaperBackend,
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        CreateFontW, DeleteObject, GetDC, GetDeviceCaps, GetStockObject, InvalidateRect,
        ReleaseDC, ScreenToClient, UpdateWindow, COLOR_BTNFACE, DEFAULT_CHARSET, DEFAULT_GUI_FONT,
        HBRUSH, HFONT, LOGPIXELSX,
    },
    Storage::FileSystem::GetDriveTypeW,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::Dialogs::{
            GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
            OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

const TITLE: &str = "HarborDesk · 动态壁纸与多屏管理";
const DEFAULT_WIDTH: i32 = 840;
const DEFAULT_HEIGHT: i32 = 580;
const MIN_WIDTH: i32 = 680;
const MIN_HEIGHT: i32 = 470;
const WATCHDOG_TIMER_ID: usize = 5900;
const WATCHDOG_INTERVAL_MS: u32 = 1000;

const WS_CLIPCHILDREN_STYLE: u32 = 0x0200_0000;
const WS_TABSTOP_STYLE: u32 = 0x0001_0000;
const WS_GROUP_STYLE: u32 = 0x0002_0000;
const WS_VSCROLL_STYLE: u32 = 0x0020_0000;
const WS_BORDER_STYLE: u32 = 0x0080_0000;
const BS_PUSHBUTTON_STYLE: u32 = 0;
const SS_LEFT_STYLE: u32 = 0;
const CBS_DROPDOWNLIST_STYLE: u32 = 0x0003;
const CBS_HASSTRINGS_STYLE: u32 = 0x0200;
const LBS_NOTIFY_STYLE: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT_STYLE: u32 = 0x0100;

const BM_CLICK_MESSAGE: u32 = 0x00F5;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_SETCURSEL: u32 = 0x014E;
const CBN_SELCHANGE: u32 = 1;

const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const LBN_SELCHANGE: u32 = 1;

const WM_POWERBROADCAST_MSG: u32 = 0x0218;
const PBT_APMSUSPEND_PARAM: usize = 0x0004;
const PBT_APMRESUMEAUTOMATIC_PARAM: usize = 0x0012;
const WM_DPICHANGED_MSG: u32 = 0x02E0;

const MAX_PICKER_PATH: usize = 32_768;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_RAMDISK: u32 = 6;

thread_local! {
    static UI: RefCell<Option<UiState>> = const { RefCell::new(None) };
    static SUPPRESS_QUIT: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED_MSG: Cell<u32> = const { Cell::new(0) };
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
    theme: ThemeSurface,
    hwnd: HWND,
    font: HFONT,
    owns_font: bool,
    dpi: u32,
    watchdog_running: bool,
    power_suspended: bool,
    last_list_selection: Option<usize>,
    policy_badge: HWND,
    status: HWND,
    selected_image: HWND,
    target_monitor: HWND,
    tab_catalog: HWND,
    tab_favorites: HWND,
    tab_history: HWND,
    toggle_favorite: HWND,
    refresh_catalog: HWND,
    catalog_list: HWND,
    choose: HWND,
    choose_video: HWND,
    apply_target: HWND,
    pause_resume: HWND,
    apply: HWND,
    restore: HWND,
    recover_dynamic: HWND,
    close: HWND,
}

impl UiState {
    fn new(panel: Panel) -> Self {
        Self {
            panel,
            theme: ThemeSurface::from_env(),
            hwnd: 0,
            font: 0,
            owns_font: false,
            dpi: 96,
            watchdog_running: false,
            power_suspended: false,
            last_list_selection: None,
            policy_badge: 0,
            status: 0,
            selected_image: 0,
            target_monitor: 0,
            tab_catalog: 0,
            tab_favorites: 0,
            tab_history: 0,
            toggle_favorite: 0,
            refresh_catalog: 0,
            catalog_list: 0,
            choose: 0,
            choose_video: 0,
            apply_target: 0,
            pause_resume: 0,
            apply: 0,
            restore: 0,
            recover_dynamic: 0,
            close: 0,
        }
    }

    fn all_controls(&self) -> [HWND; 18] {
        [
            self.policy_badge,
            self.status,
            self.selected_image,
            self.target_monitor,
            self.tab_catalog,
            self.tab_favorites,
            self.tab_history,
            self.toggle_favorite,
            self.refresh_catalog,
            self.catalog_list,
            self.choose,
            self.choose_video,
            self.apply_target,
            self.pause_resume,
            self.apply,
            self.restore,
            self.recover_dynamic,
            self.close,
        ]
    }
}

impl Drop for UiState {
    fn drop(&mut self) {
        if self.owns_font && self.font != 0 {
            unsafe { DeleteObject(self.font) };
            self.font = 0;
            self.owns_font = false;
        }
    }
}

pub(crate) fn run() -> Result<(), String> {
    let data_dir = local_data_dir()?;
    let local_app = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let mut backend = WindowsWallpaperBackend::connect()
        .map_err(|_| "无法连接 Windows 桌面壁纸接口。".to_owned())?;
    let monitors: Vec<(String, DisplayRect)> = backend
        .monitor_bounds()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let panel = Panel::open_full(
        data_dir,
        local_app.as_deref(),
        backend,
        NativeDynamicHost::desktop(),
        monitors,
    )?;
    run_native(panel, true)
}

fn local_data_dir() -> Result<PathBuf, String> {
    let base = env::var_os("LOCALAPPDATA")
        .ok_or_else(|| "找不到当前用户的 LOCALAPPDATA 配置目录。".to_owned())?;
    let base = PathBuf::from(base);
    if !base.is_absolute() {
        return Err("LOCALAPPDATA 必须是绝对路径。".into());
    }
    Ok(resolve_data_root(&base).join("WallpaperPanel"))
}

fn current_interface_scale() -> u16 {
    UI.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|ui| ui.theme.interface_scale())
            .unwrap_or(100)
    })
}

fn current_language() -> Language {
    UI.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|ui| ui.theme.language())
            .unwrap_or(Language::SimplifiedChinese)
    })
}

fn window_title(lang: Language) -> &'static str {
    tr(
        lang,
        TITLE,
        "HarborDesk · 動態桌布與多螢幕管理",
        "HarborDesk · Wallpapers & Multi-Monitor",
    )
}

fn apply_localized_captions(hwnd: HWND) {
    let lang = current_language();
    unsafe { SetWindowTextW(hwnd, wide(window_title(lang)).as_ptr()) };
    let pairs = UI.with(|slot| {
        let slot = slot.borrow();
        let ui = slot.as_ref()?;
        Some([
            (
                ui.toggle_favorite,
                tr(lang, "收藏 / 取消收藏", "收藏 / 取消收藏", "Favorite / Unfavorite"),
            ),
            (
                ui.refresh_catalog,
                tr(lang, "刷新目录", "重新整理目錄", "Refresh Catalog"),
            ),
            (
                ui.choose,
                tr(lang, "选择本机图片…", "選擇本機圖片…", "Choose Image…"),
            ),
            (
                ui.choose_video,
                tr(lang, "选择本地视频…", "選擇本機影片…", "Choose Video…"),
            ),
            (
                ui.apply_target,
                tr(lang, "应用所选屏幕", "套用所選螢幕", "Apply to Monitor"),
            ),
            (
                ui.apply,
                tr(lang, "应用预览", "套用預覽", "Apply Preview"),
            ),
            (
                ui.restore,
                tr(lang, "尝试恢复", "嘗試恢復", "Restore Wallpaper"),
            ),
            (
                ui.recover_dynamic,
                tr(lang, "恢复动态会话", "恢復動態工作階段", "Recover Dynamic"),
            ),
            (ui.close, tr(lang, "关闭", "關閉", "Close")),
        ])
    });
    if let Some(pairs) = pairs {
        for (h, text) in pairs {
            if h != 0 {
                unsafe { SetWindowTextW(h, wide(text).as_ptr()) };
            }
        }
    }
}

fn reload_preferences(hwnd: HWND) {
    UI.with(|slot| {
        if let Some(ui) = slot.borrow_mut().as_mut() {
            let _ = ui.theme.reload_from_env();
            if let Some(local) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
                if local.is_absolute() {
                    ui.panel.reload_preferences(&local);
                }
            }
        }
    });
    let dpi = current_dpi(hwnd);
    update_font_for_dpi(hwnd, dpi);
    apply_localized_captions(hwnd);
    apply_skin(hwnd);
    layout_controls(hwnd);
    refresh_list_box();
    refresh_controls();
    unsafe { InvalidateRect(hwnd, null(), 1) };
}

fn apply_skin(hwnd: HWND) {
    let palette = UI.with(|slot| slot.try_borrow().ok().and_then(|g| g.as_ref().map(|ui| ui.theme.palette())));
    if let Some(palette) = palette {
        let opts = harbor_app_preferences::ui_kit::SkinOptions {
            primary_ids: &[
                ids::APPLY_PREVIEW as i32,
                ids::APPLY_THIS_MONITOR as i32,
            ],
            tonal_ids: &[
                ids::CHOOSE_IMAGE as i32,
                ids::CHOOSE_VIDEO as i32,
                ids::PAUSE_RESUME_DYNAMIC as i32,
                ids::TOGGLE_FAVORITE as i32,
            ],
            danger_ids: &[],
            control_bg: None,
            card_child_ids: &[],
        };
        harbor_app_preferences::ui_kit::skin_window(hwnd, palette, &opts);
    }
}

fn run_native(panel: Panel, visible: bool) -> Result<(), String> {
    TASKBAR_CREATED_MSG.with(|slot| slot.set(register_taskbar_created_message()));
    let ui_state = UiState::new(panel);
    let init_lang = ui_state.theme.language();
    let init_scale = ui_state.theme.interface_scale();
    UI.with(|slot| *slot.borrow_mut() = Some(ui_state));
    let instance = unsafe { GetModuleHandleW(null()) };
    if instance == 0 {
        clear_ui();
        return Err("无法获取窗口模块句柄。".into());
    }
    register_class(instance)?;

    let title = wide(window_title(init_lang));
    let class_name = wide(WINDOW_CLASS);
    let init_w = scale_dip(DEFAULT_WIDTH, 96, init_scale);
    let init_h = scale_dip(DEFAULT_HEIGHT, 96, init_scale);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN_STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            init_w,
            init_h,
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
        let exit_code = message_loop(hwnd);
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
        style: CS_HREDRAW | CS_VREDRAW,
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
    let taskbar_msg = TASKBAR_CREATED_MSG.with(Cell::get);
    if taskbar_msg != 0 && message == taskbar_msg {
        handle_explorer_restarted();
        refresh_controls();
        return 0;
    }
    let prefs_msg = preferences_changed_message();
    if prefs_msg != 0 && message == prefs_msg {
        reload_preferences(hwnd);
        return 0;
    }

    match message {
        WM_CREATE => {
            if create_controls(hwnd).is_err() {
                return -1;
            }
            apply_localized_captions(hwnd);
            layout_controls(hwnd);
            populate_monitors_combo();
            refresh_list_box();
            refresh_controls();
            apply_skin(hwnd);
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            reload_preferences(hwnd);
            0
        }
        WM_ERASEBKGND => UI.with(|slot| {
            slot.try_borrow()
                .ok()
                .and_then(|g| g.as_ref().map(|ui| ui.theme.erase_background(hwnd, wparam as isize)))
        })
        .unwrap_or_else(|| DefWindowProcW(hwnd, message, wparam, lparam)),
        WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX => UI.with(|slot| {
            slot.try_borrow()
                .ok()
                .and_then(|g| {
                    g.as_ref()
                        .map(|ui| ui.theme.ctl_color(wparam as isize, message == WM_CTLCOLORLISTBOX))
                        .filter(|&b| b != 0)
                })
        })
        .unwrap_or_else(|| DefWindowProcW(hwnd, message, wparam, lparam)),
        WM_SIZE => {
            layout_controls(hwnd);
            0
        }
        WM_DPICHANGED_MSG => {
            let new_dpi = (wparam & 0xFFFF) as u32;
            if new_dpi >= 72 {
                update_font_for_dpi(hwnd, new_dpi);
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
                layout_controls(hwnd);
            }
            0
        }
        WM_GETMINMAXINFO => {
            if lparam != 0 {
                let dpi = current_dpi(hwnd);
                let info = &mut *(lparam as *mut MINMAXINFO);
                info.ptMinTrackSize.x = scale_px(MIN_WIDTH, dpi);
                info.ptMinTrackSize.y = scale_px(MIN_HEIGHT, dpi);
            }
            0
        }
        WM_TIMER => {
            if wparam == WATCHDOG_TIMER_ID {
                run_watchdog_tick();
                refresh_controls();
            }
            0
        }
        WM_POWERBROADCAST_MSG => {
            let suspended = match wparam {
                PBT_APMSUSPEND_PARAM => Some(true),
                PBT_APMRESUMEAUTOMATIC_PARAM => Some(false),
                _ => None,
            };
            if let Some(flag) = suspended {
                UI.with(|slot| {
                    if let Some(ui) = slot.borrow_mut().as_mut() {
                        ui.power_suspended = flag;
                    }
                });
                run_watchdog_tick();
                refresh_controls();
            }
            1
        }
        WM_COMMAND => {
            let control_id = (wparam & 0xFFFF) as u32;
            let notify_code = ((wparam >> 16) & 0xFFFF) as u32;
            match control_id {
                ids::CHOOSE_IMAGE => choose_image(hwnd),
                ids::CHOOSE_VIDEO => choose_video(hwnd),
                ids::APPLY_PREVIEW => {
                    with_panel_mut(|panel| {
                        panel.apply_preview();
                    });
                    sync_watchdog_timer(hwnd);
                    refresh_list_box();
                }
                ids::APPLY_THIS_MONITOR => {
                    with_panel_mut(|panel| {
                        panel.apply_selected_for_target();
                    });
                    sync_watchdog_timer(hwnd);
                    refresh_list_box();
                }
                ids::PAUSE_RESUME_DYNAMIC => {
                    with_panel_mut(|panel| {
                        panel.toggle_dynamic_pause();
                    });
                }
                ids::RESTORE => {
                    with_panel_mut(|panel| {
                        panel.restore();
                    });
                    sync_watchdog_timer(hwnd);
                }
                ids::RECOVER_DYNAMIC => {
                    with_panel_mut(|panel| {
                        panel.recover_pending_dynamic();
                    });
                    sync_watchdog_timer(hwnd);
                }
                ids::TAB_CATALOG => {
                    with_panel_mut(|panel| panel.set_active_tab(CatalogTab::Catalog));
                    set_list_selection(None);
                    refresh_list_box();
                }
                ids::TAB_FAVORITES => {
                    with_panel_mut(|panel| panel.set_active_tab(CatalogTab::Favorites));
                    set_list_selection(None);
                    refresh_list_box();
                }
                ids::TAB_HISTORY => {
                    with_panel_mut(|panel| panel.set_active_tab(CatalogTab::History));
                    set_list_selection(None);
                    refresh_list_box();
                }
                ids::TOGGLE_FAVORITE => {
                    let sel = current_list_selection().unwrap_or(0);
                    with_panel_mut(|panel| {
                        let _ = panel.toggle_favorite_at(sel);
                    });
                    refresh_list_box();
                }
                ids::REFRESH_CATALOG => {
                    refresh_catalog_from_env_or_cache();
                    refresh_list_box();
                }
                ids::TARGET_MONITOR if notify_code == CBN_SELCHANGE => {
                    let idx = UI.with(|slot| {
                        slot.borrow().as_ref().map(|ui| {
                            SendMessageW(ui.target_monitor, CB_GETCURSEL, 0, 0) as i32
                        })
                    });
                    if let Some(sel) = idx {
                        let target = if sel <= 0 {
                            MonitorTarget::AllMonitors
                        } else {
                            MonitorTarget::Single((sel - 1) as usize)
                        };
                        with_panel_mut(|panel| panel.set_target_monitor(target));
                    }
                }
                ids::CATALOG_LIST if notify_code == LBN_SELCHANGE => {
                    let sel = UI.with(|slot| {
                        slot.borrow()
                            .as_ref()
                            .map(|ui| SendMessageW(ui.catalog_list, LB_GETCURSEL, 0, 0) as i32)
                    });
                    if let Some(idx) = sel.filter(|i| *i >= 0) {
                        set_list_selection(Some(idx as usize));
                        with_panel_mut(|panel| {
                            panel.select_list_entry(idx as usize);
                        });
                    }
                }
                ids::CLOSE => {
                    if request_close(hwnd) {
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
            if request_close(hwnd) {
                DestroyWindow(hwnd);
            } else {
                refresh_controls();
            }
            0
        }
        WM_DESTROY => {
            stop_watchdog_timer(hwnd);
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
    let dpi = current_dpi(parent);
    let (font, owns_font) = create_ui_font(dpi);

    let policy_badge = create_child(
        parent,
        "STATIC",
        "",
        ids::POLICY_BADGE,
        SS_LEFT_STYLE,
        instance,
    )?;
    let status = create_child(parent, "STATIC", "", ids::STATUS, SS_LEFT_STYLE, instance)?;
    let selected_image = create_child(
        parent,
        "STATIC",
        "尚未选择壁纸",
        ids::SELECTED_IMAGE,
        SS_LEFT_STYLE,
        instance,
    )?;
    let target_monitor = create_child(
        parent,
        "COMBOBOX",
        "",
        ids::TARGET_MONITOR,
        WS_TABSTOP_STYLE | WS_VSCROLL_STYLE | CBS_DROPDOWNLIST_STYLE | CBS_HASSTRINGS_STYLE,
        instance,
    )?;
    let tab_catalog = create_child(
        parent,
        "BUTTON",
        "壁纸目录",
        ids::TAB_CATALOG,
        WS_TABSTOP_STYLE | WS_GROUP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let tab_favorites = create_child(
        parent,
        "BUTTON",
        "收藏夹",
        ids::TAB_FAVORITES,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let tab_history = create_child(
        parent,
        "BUTTON",
        "历史记录",
        ids::TAB_HISTORY,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let toggle_favorite = create_child(
        parent,
        "BUTTON",
        "收藏 / 取消收藏",
        ids::TOGGLE_FAVORITE,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let refresh_catalog = create_child(
        parent,
        "BUTTON",
        "刷新目录",
        ids::REFRESH_CATALOG,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let catalog_list = create_child(
        parent,
        "LISTBOX",
        "",
        ids::CATALOG_LIST,
        WS_TABSTOP_STYLE
            | WS_VSCROLL_STYLE
            | WS_BORDER_STYLE
            | LBS_NOTIFY_STYLE
            | LBS_NOINTEGRALHEIGHT_STYLE,
        instance,
    )?;
    let choose = create_child(
        parent,
        "BUTTON",
        "选择本机图片…",
        ids::CHOOSE_IMAGE,
        WS_TABSTOP_STYLE | WS_GROUP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let choose_video = create_child(
        parent,
        "BUTTON",
        "选择本地视频…",
        ids::CHOOSE_VIDEO,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let apply_target = create_child(
        parent,
        "BUTTON",
        "应用所选屏幕",
        ids::APPLY_THIS_MONITOR,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let pause_resume = create_child(
        parent,
        "BUTTON",
        "暂停动态壁纸",
        ids::PAUSE_RESUME_DYNAMIC,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let apply = create_child(
        parent,
        "BUTTON",
        "应用预览",
        ids::APPLY_PREVIEW,
        WS_TABSTOP_STYLE | WS_GROUP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let restore = create_child(
        parent,
        "BUTTON",
        "尝试恢复",
        ids::RESTORE,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let recover_dynamic = create_child(
        parent,
        "BUTTON",
        "恢复动态会话",
        ids::RECOVER_DYNAMIC,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;
    let close = create_child(
        parent,
        "BUTTON",
        "关闭",
        ids::CLOSE,
        WS_TABSTOP_STYLE | BS_PUSHBUTTON_STYLE,
        instance,
    )?;

    for child in [
        policy_badge,
        status,
        selected_image,
        target_monitor,
        tab_catalog,
        tab_favorites,
        tab_history,
        toggle_favorite,
        refresh_catalog,
        catalog_list,
        choose,
        choose_video,
        apply_target,
        pause_resume,
        apply,
        restore,
        recover_dynamic,
        close,
    ] {
        unsafe { SendMessageW(child, WM_SETFONT, font as WPARAM, 1) };
    }

    UI.with(|slot| {
        let mut slot = slot.borrow_mut();
        let ui = slot.as_mut().ok_or(())?;
        ui.hwnd = parent;
        ui.dpi = dpi;
        ui.font = font;
        ui.owns_font = owns_font;
        ui.policy_badge = policy_badge;
        ui.status = status;
        ui.selected_image = selected_image;
        ui.target_monitor = target_monitor;
        ui.tab_catalog = tab_catalog;
        ui.tab_favorites = tab_favorites;
        ui.tab_history = tab_history;
        ui.toggle_favorite = toggle_favorite;
        ui.refresh_catalog = refresh_catalog;
        ui.catalog_list = catalog_list;
        ui.choose = choose;
        ui.choose_video = choose_video;
        ui.apply_target = apply_target;
        ui.pause_resume = pause_resume;
        ui.apply = apply;
        ui.restore = restore;
        ui.recover_dynamic = recover_dynamic;
        ui.close = close;
        Ok::<(), ()>(())
    })?;
    Ok(())
}

fn create_child(
    parent: HWND,
    class: &str,
    text: &str,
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
            0,
            0,
            10,
            10,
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

fn layout_controls(parent: HWND) {
    let mut client: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(parent, &mut client) } == 0 {
        return;
    }
    let w = (client.right - client.left).max(120);
    let h = (client.bottom - client.top).max(120);
    let dpi = current_dpi(parent);
    let pad = scale_px(16, dpi);
    let gap = scale_px(10, dpi);
    let inner_w = (w - pad * 2).max(200);

    let policy_h = scale_px(22, dpi);
    let status_h = scale_px(44, dpi);
    let select_h = scale_px(28, dpi);
    let tab_h = scale_px(32, dpi);
    let btn_h = scale_px(36, dpi);
    let combo_drop_h = scale_px(220, dpi);

    let y_policy = pad;
    let y_status = y_policy + policy_h + scale_px(6, dpi);
    let y_select = y_status + status_h + scale_px(8, dpi);
    let y_tabs = y_select + select_h + scale_px(10, dpi);
    let y_list = y_tabs + tab_h + scale_px(8, dpi);

    let bottom_block_h = btn_h * 2 + gap + pad;
    let y_row6 = (h - bottom_block_h).max(y_list + scale_px(80, dpi));
    let y_row7 = y_row6 + btn_h + gap;
    let list_h = (y_row6 - y_list - gap).max(scale_px(72, dpi));

    let combo_w = scale_px(220, dpi).min(inner_w / 2);
    let selected_w = (inner_w - combo_w - gap).max(100);

    let move_ctrl = |hwnd: HWND, x: i32, y: i32, cw: i32, ch: i32| {
        if hwnd != 0 {
            unsafe { MoveWindow(hwnd, x, y, cw.max(1), ch.max(1), 1) };
        }
    };

    UI.with(|slot| {
        let slot = slot.borrow();
        let Some(ui) = slot.as_ref() else {
            return;
        };

        move_ctrl(ui.policy_badge, pad, y_policy, inner_w, policy_h);
        move_ctrl(ui.status, pad, y_status, inner_w, status_h);
        move_ctrl(ui.selected_image, pad, y_select + scale_px(4, dpi), selected_w, select_h - scale_px(4, dpi));
        move_ctrl(
            ui.target_monitor,
            pad + selected_w + gap,
            y_select,
            combo_w,
            combo_drop_h,
        );

        // Row 4: 5 tab & catalog action buttons
        let tab_cols = 5;
        let tab_w = (inner_w - gap * (tab_cols - 1)) / tab_cols;
        let tab_handles = [
            ui.tab_catalog,
            ui.tab_favorites,
            ui.tab_history,
            ui.toggle_favorite,
            ui.refresh_catalog,
        ];
        for (idx, handle) in tab_handles.into_iter().enumerate() {
            let x = pad + (idx as i32) * (tab_w + gap);
            let cw = if idx + 1 == tab_cols as usize {
                pad + inner_w - x
            } else {
                tab_w
            };
            move_ctrl(handle, x, y_tabs, cw, tab_h);
        }

        // Row 5: ListBox
        move_ctrl(ui.catalog_list, pad, y_list, inner_w, list_h);

        // Row 6: 4 dynamic / media buttons
        let row6 = [
            ui.choose,
            ui.choose_video,
            ui.apply_target,
            ui.pause_resume,
        ];
        let col4_w = (inner_w - gap * 3) / 4;
        for (idx, handle) in row6.into_iter().enumerate() {
            let x = pad + (idx as i32) * (col4_w + gap);
            let cw = if idx == 3 { pad + inner_w - x } else { col4_w };
            move_ctrl(handle, x, y_row6, cw, btn_h);
        }

        // Row 7: 4 static preview & recovery buttons
        let row7 = [ui.apply, ui.restore, ui.recover_dynamic, ui.close];
        for (idx, handle) in row7.into_iter().enumerate() {
            let x = pad + (idx as i32) * (col4_w + gap);
            let cw = if idx == 3 { pad + inner_w - x } else { col4_w };
            move_ctrl(handle, x, y_row7, cw, btn_h);
        }
    });
    unsafe { InvalidateRect(parent, null(), 1) };
}

fn populate_monitors_combo() {
    UI.with(|slot| {
        let slot = slot.borrow();
        let Some(ui) = slot.as_ref() else {
            return;
        };
        if ui.target_monitor == 0 {
            return;
        }
        unsafe { SendMessageW(ui.target_monitor, CB_RESETCONTENT, 0, 0) };
        for label in ui.panel.monitor_labels() {
            let w = wide(&label);
            unsafe {
                SendMessageW(
                    ui.target_monitor,
                    CB_ADDSTRING,
                    0,
                    w.as_ptr() as LPARAM,
                );
            }
        }
        let sel = match ui.panel.target_monitor() {
            MonitorTarget::AllMonitors => 0,
            MonitorTarget::Single(idx) => (idx + 1) as WPARAM,
        };
        unsafe { SendMessageW(ui.target_monitor, CB_SETCURSEL, sel, 0) };
    });
}

fn refresh_list_box() {
    UI.with(|slot| {
        let slot = slot.borrow();
        let Some(ui) = slot.as_ref() else {
            return;
        };
        if ui.catalog_list == 0 {
            return;
        }
        unsafe { SendMessageW(ui.catalog_list, LB_RESETCONTENT, 0, 0) };
        let items = ui.panel.visible_list_entries();
        for entry in &items {
            let w = wide(&entry.label);
            unsafe {
                SendMessageW(ui.catalog_list, LB_ADDSTRING, 0, w.as_ptr() as LPARAM);
            }
        }
        if let Some(sel) = ui.last_list_selection.filter(|idx| *idx < items.len()) {
            unsafe { SendMessageW(ui.catalog_list, LB_SETCURSEL, sel, 0) };
        }
    });
}

fn current_list_selection() -> Option<usize> {
    UI.with(|slot| slot.borrow().as_ref().and_then(|ui| ui.last_list_selection))
}

fn set_list_selection(sel: Option<usize>) {
    UI.with(|slot| {
        if let Some(ui) = slot.borrow_mut().as_mut() {
            ui.last_list_selection = sel;
        }
    });
}

fn refresh_catalog_from_env_or_cache() {
    let manifest_env = env::var_os("HARBOR_WALLPAPER_CATALOG_MANIFEST").map(PathBuf::from);
    with_panel_mut(|panel| {
        panel.refresh_catalog(|| {
            if let Some(path) = manifest_env {
                fs::read(path).map_err(|_| CatalogFailure::Offline)
            } else {
                Err(CatalogFailure::Offline)
            }
        });
    });
}

fn sync_watchdog_timer(hwnd: HWND) {
    let need_timer = with_panel(|panel| panel.active_dynamic_count() > 0);
    UI.with(|slot| {
        if let Some(ui) = slot.borrow_mut().as_mut() {
            if need_timer && !ui.watchdog_running {
                unsafe { SetTimer(hwnd, WATCHDOG_TIMER_ID, WATCHDOG_INTERVAL_MS, None) };
                ui.watchdog_running = true;
            } else if !need_timer && ui.watchdog_running {
                unsafe { KillTimer(hwnd, WATCHDOG_TIMER_ID) };
                ui.watchdog_running = false;
            }
        }
    });
}

fn stop_watchdog_timer(hwnd: HWND) {
    UI.with(|slot| {
        if let Some(ui) = slot.borrow_mut().as_mut() {
            if ui.watchdog_running {
                unsafe { KillTimer(hwnd, WATCHDOG_TIMER_ID) };
                ui.watchdog_running = false;
            }
        }
    });
}

fn run_watchdog_tick() {
    let (monitors, power_suspended, configured_games) = UI.with(|slot| {
        let slot = slot.borrow();
        match slot.as_ref() {
            Some(ui) => (
                ui.panel.monitor_ids_and_bounds().to_vec(),
                ui.power_suspended,
                ui.theme.preferences().game_programs.clone(),
            ),
            None => (Vec::new(), false, Vec::new()),
        }
    });
    if monitors.is_empty() {
        return;
    }
    let mut covered = BTreeSet::new();
    for (id, bounds) in &monitors {
        if is_display_covered_native(*bounds) {
            covered.insert(id.clone());
        }
    }
    let ext_fg = is_external_app_foreground_native();
    let observed_games = observe_running_game_executables(&configured_games);
    let observed_refs: Vec<&str> = observed_games.iter().map(String::as_str).collect();
    with_panel_mut(|panel| {
        panel.reconcile_runtime(&covered, &observed_refs, ext_fg, false, power_suspended);
    });
}

fn handle_explorer_restarted() {
    let updated = WindowsWallpaperBackend::connect()
        .ok()
        .and_then(|mut b| b.monitor_bounds().ok())
        .map(|m| m.into_iter().collect());
    with_panel_mut(|panel| {
        panel.on_explorer_restarted(updated);
    });
    populate_monitors_combo();
}

fn choose_image(owner: HWND) {
    if !with_panel(|panel| panel.can_choose_image()) {
        return;
    }
    if let Some(path) = open_file_dialog(
        owner,
        "图片文件\0*.bmp;*.jpg;*.jpeg;*.png\0所有文件\0*.*\0\0",
    ) {
        with_panel_mut(|panel| {
            panel.select_image(path);
        });
    }
}

fn choose_video(owner: HWND) {
    if let Some(path) = open_file_dialog(
        owner,
        "本地视频壁纸\0*.mp4;*.webm;*.mkv;*.mov\0所有文件\0*.*\0\0",
    ) {
        with_panel_mut(|panel| {
            panel.select_video(path);
        });
    }
}

fn open_file_dialog(owner: HWND, filter_spec: &str) -> Option<PathBuf> {
    let filter = wide(filter_spec);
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
    matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_REMOVABLE | DRIVE_FIXED | DRIVE_RAMDISK
    )
}

fn request_close(hwnd: HWND) -> bool {
    let may_close = with_panel_mut(|panel| panel.request_close());
    sync_watchdog_timer(hwnd);
    refresh_controls();
    may_close
}

fn set_enabled_preserving_focus(hwnd: HWND, enabled: bool, fallback_focus: HWND) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        if !enabled && GetFocus() == hwnd && fallback_focus != 0 {
            SetFocus(fallback_focus);
        }
        EnableWindow(hwnd, i32::from(enabled));
    }
}

fn refresh_controls() {
    struct Snapshot {
        policy_badge: HWND,
        status_hwnd: HWND,
        image_hwnd: HWND,
        choose: HWND,
        apply_target: HWND,
        pause_resume: HWND,
        apply: HWND,
        restore: HWND,
        recover_dynamic: HWND,
        close: HWND,
        tab_catalog: HWND,
        tab_favorites: HWND,
        tab_history: HWND,
        toggle_favorite: HWND,
        policy_text: String,
        status_text: &'static str,
        selected_text: String,
        pause_label: &'static str,
        choose_enabled: bool,
        apply_target_enabled: bool,
        pause_enabled: bool,
        apply_enabled: bool,
        restore_enabled: bool,
        recover_dynamic_enabled: bool,
        has_list_items: bool,
        active_tab: CatalogTab,
    }

    let Some(snap) = UI.with(|slot| {
        let slot = slot.borrow();
        let ui = slot.as_ref()?;
        Some(Snapshot {
            policy_badge: ui.policy_badge,
            status_hwnd: ui.status,
            image_hwnd: ui.selected_image,
            choose: ui.choose,
            apply_target: ui.apply_target,
            pause_resume: ui.pause_resume,
            apply: ui.apply,
            restore: ui.restore,
            recover_dynamic: ui.recover_dynamic,
            close: ui.close,
            tab_catalog: ui.tab_catalog,
            tab_favorites: ui.tab_favorites,
            tab_history: ui.tab_history,
            toggle_favorite: ui.toggle_favorite,
            policy_text: ui.panel.policy_summary(),
            status_text: ui.panel.status_message(),
            selected_text: ui
                .panel
                .selected_image_name()
                .unwrap_or_else(|| "尚未选择壁纸（可从下方目录选择动态场景，或选择本地图片/视频）".into()),
            pause_label: if ui.panel.is_selected_dynamic_paused() {
                "恢复动态壁纸"
            } else {
                "暂停动态壁纸"
            },
            choose_enabled: ui.panel.can_choose_image(),
            apply_target_enabled: ui.panel.can_apply_selected_target(),
            pause_enabled: ui.panel.can_pause_or_resume_dynamic(),
            apply_enabled: ui.panel.can_apply_preview(),
            restore_enabled: ui.panel.can_restore(),
            recover_dynamic_enabled: ui.panel.can_recover_dynamic(),
            has_list_items: !ui.panel.visible_list_entries().is_empty(),
            active_tab: ui.panel.active_tab(),
        })
    }) else {
        return;
    };

    let policy_w = wide(&snap.policy_text);
    let status_w = wide(snap.status_text);
    let selected_w = wide(&snap.selected_text);
    let pause_w = wide(snap.pause_label);
    let cat_label = wide(if snap.active_tab == CatalogTab::Catalog {
        "• 壁纸目录"
    } else {
        "壁纸目录"
    });
    let fav_label = wide(if snap.active_tab == CatalogTab::Favorites {
        "• 收藏夹"
    } else {
        "收藏夹"
    });
    let hist_label = wide(if snap.active_tab == CatalogTab::History {
        "• 历史记录"
    } else {
        "历史记录"
    });

    unsafe {
        SetWindowTextW(snap.policy_badge, policy_w.as_ptr());
        SetWindowTextW(snap.status_hwnd, status_w.as_ptr());
        SetWindowTextW(snap.image_hwnd, selected_w.as_ptr());
        SetWindowTextW(snap.pause_resume, pause_w.as_ptr());
        SetWindowTextW(snap.tab_catalog, cat_label.as_ptr());
        SetWindowTextW(snap.tab_favorites, fav_label.as_ptr());
        SetWindowTextW(snap.tab_history, hist_label.as_ptr());
    }

    set_enabled_preserving_focus(snap.choose, snap.choose_enabled, snap.close);
    set_enabled_preserving_focus(snap.apply_target, snap.apply_target_enabled, snap.close);
    set_enabled_preserving_focus(snap.pause_resume, snap.pause_enabled, snap.close);
    set_enabled_preserving_focus(snap.apply, snap.apply_enabled, snap.close);
    set_enabled_preserving_focus(snap.restore, snap.restore_enabled, snap.close);
    set_enabled_preserving_focus(
        snap.recover_dynamic,
        snap.recover_dynamic_enabled,
        snap.close,
    );
    set_enabled_preserving_focus(snap.toggle_favorite, snap.has_list_items, snap.close);
}

fn current_dpi(hwnd: HWND) -> u32 {
    if hwnd != 0 {
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi >= 72 {
            return dpi;
        }
    }
    let dc = unsafe { GetDC(hwnd) };
    if dc == 0 {
        return 96;
    }
    let dpi = unsafe { GetDeviceCaps(dc, LOGPIXELSX as i32) };
    unsafe { ReleaseDC(hwnd, dc) };
    if dpi >= 72 {
        dpi as u32
    } else {
        96
    }
}

fn scale_px(px: i32, dpi: u32) -> i32 {
    scale_dip(px, dpi, current_interface_scale())
}

fn create_ui_font(dpi: u32) -> (HFONT, bool) {
    let height = -scale_px(14, dpi);
    let face = wide("Microsoft YaHei UI");
    let font = unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            5,
            0,
            face.as_ptr(),
        )
    };
    if font != 0 {
        (font, true)
    } else {
        (unsafe { GetStockObject(DEFAULT_GUI_FONT) } as HFONT, false)
    }
}

fn update_font_for_dpi(hwnd: HWND, new_dpi: u32) {
    let (new_font, owns) = create_ui_font(new_dpi);
    let old_and_controls = UI.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let ui = borrow.as_mut()?;
        let old = if ui.owns_font && ui.font != 0 {
            Some(ui.font)
        } else {
            None
        };
        ui.font = new_font;
        ui.owns_font = owns;
        ui.dpi = new_dpi;
        Some((old, ui.all_controls()))
    });
    if let Some((old_font, controls)) = old_and_controls {
        for child in controls {
            if child != 0 {
                unsafe { SendMessageW(child, WM_SETFONT, new_font as WPARAM, 1) };
            }
        }
        // Delete the previous HFONT only after every child control has switched away from it.
        if let Some(old_font) = old_font {
            unsafe { DeleteObject(old_font) };
        }
    }
    let _ = hwnd;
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
        slot.borrow()
            .as_ref()
            .is_some_and(|ui| ui.all_controls().into_iter().all(|h| h != 0))
    })
}

fn message_loop(main_hwnd: HWND) -> i32 {
    let mut message: MSG = unsafe { zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, 0, 0, 0) };
        if result == -1 {
            return 1;
        }
        if result == 0 {
            return message.wParam as i32;
        }
        if message.message == WM_KEYDOWN && message.wParam == VK_ESCAPE as usize {
            unsafe { PostMessageW(main_hwnd, WM_CLOSE, 0, 0) };
            continue;
        }
        if unsafe { IsDialogMessageW(main_hwnd, &mut message) } == 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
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

    // 1. Original hidden static Apply + Restore + Close flow
    let backend = TestBackend::new();
    let observer = backend.clone();
    let original = observer.state();
    let mut panel = Panel::open_in(root.path().join("isolated-profile"), backend)?;
    if panel.select_image(&image) != PanelStatus::ImageSelected {
        return Err("hidden Win32 acceptance could not select its isolated image".into());
    }
    let hwnd = create_hidden_window(panel)?;
    verify_zero_overlap_and_bounds(hwnd)?;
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

    // 2. Close auto-restores active preview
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

    // 3. External change conflict preserved on Close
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

    // 4. D12 isolated-parent NativeDynamicHost procedural render + pause + favorite + Explorer restart
    let host_parent = create_isolated_host_parent()?;
    let dyn_backend = TestBackend::new();
    let dyn_monitors = vec![
        (
            "PANEL-TEST-DISPLAY-1".to_owned(),
            DisplayRect::new(0, 0, 320, 180),
        ),
        (
            "PANEL-TEST-DISPLAY-2".to_owned(),
            DisplayRect::new(320, 0, 640, 180),
        ),
    ];
    let panel = Panel::open_full(
        root.path().join("d12-profile"),
        None,
        dyn_backend,
        NativeDynamicHost::isolated_parent(host_parent),
        dyn_monitors,
    )?;
    let hwnd = create_hidden_window(panel)?;

    // Also verify zero-overlap at minimum resize dimensions
    unsafe {
        MoveWindow(hwnd, 0, 0, MIN_WIDTH, MIN_HEIGHT, 0);
    }
    verify_zero_overlap_and_bounds(hwnd)?;

    // Select first catalog item (Aurora), apply to selected monitor(s), toggle pause, toggle favorite
    with_panel_mut(|p| {
        p.set_target_monitor(MonitorTarget::Single(0));
        p.select_list_entry(0);
    });
    refresh_controls();
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, ids::APPLY_THIS_MONITOR as i32),
            BM_CLICK_MESSAGE,
            0,
            0,
        );
    }
    let dyn_active = current_status() == PanelStatus::DynamicActive
        && with_panel(|p| p.active_dynamic_count() == 1);

    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, ids::PAUSE_RESUME_DYNAMIC as i32),
            BM_CLICK_MESSAGE,
            0,
            0,
        );
    }
    let dyn_paused = current_status() == PanelStatus::DynamicPaused;

    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, ids::TOGGLE_FAVORITE as i32),
            BM_CLICK_MESSAGE,
            0,
            0,
        );
        SendMessageW(
            GetDlgItem(hwnd, ids::TAB_FAVORITES as i32),
            BM_CLICK_MESSAGE,
            0,
            0,
        );
    }
    let fav_count = with_panel(|p| p.visible_list_entries().len());

    // Simulate Explorer restart recovery while keeping manual pause intact
    let rep = with_panel_mut(|p| p.on_explorer_restarted(None));
    let explorer_ok = rep.reattached_monitors.len() == 1
        && with_panel(|p| p.explorer_recoveries() == 1 && p.is_selected_dynamic_paused());

    unsafe {
        SendMessageW(GetDlgItem(hwnd, ids::CLOSE as i32), BM_CLICK_MESSAGE, 0, 0);
        DestroyWindow(host_parent);
    }
    clear_ui();

    if !dyn_active || !dyn_paused || fav_count != 1 || !explorer_ok {
        return Err(format!(
            "D12 hidden dynamic UI self-check failed (active={dyn_active}, paused={dyn_paused}, fav={fav_count}, explorer={explorer_ok})"
        ));
    }
    Ok(())
}

fn create_isolated_host_parent() -> Result<HWND, String> {
    let instance = unsafe { GetModuleHandleW(null()) };
    let class = wide("STATIC");
    let title = wide("HarborDesk.IsolatedDynamicHost");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            -4000,
            -4000,
            640,
            180,
            0,
            0,
            instance,
            null(),
        )
    };
    if hwnd == 0 {
        Err("could not create isolated dynamic host parent window".into())
    } else {
        Ok(hwnd)
    }
}

fn verify_zero_overlap_and_bounds(parent: HWND) -> Result<(), String> {
    let mut client: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(parent, &mut client) } == 0 {
        return Err("GetClientRect failed during layout self-check".into());
    }
    let controls = UI.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|ui| ui.all_controls().to_vec())
            .unwrap_or_default()
    });
    let mut rects: Vec<(i32, RECT)> = Vec::new();
    for h in controls {
        let id = unsafe { GetDlgCtrlID(h) };
        let mut r: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(h, &mut r) } == 0 {
            return Err(format!("GetWindowRect failed for control {id}"));
        }
        let mut tl = POINT {
            x: r.left,
            y: r.top,
        };
        let mut br = POINT {
            x: r.right,
            y: r.bottom,
        };
        unsafe {
            ScreenToClient(parent, &mut tl);
            ScreenToClient(parent, &mut br);
        }
        let cr = RECT {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        };
        if cr.left < 0
            || cr.top < 0
            || cr.right > client.right
            || cr.bottom > client.bottom
            || cr.right <= cr.left
            || cr.bottom <= cr.top
        {
            return Err(format!(
                "control {id} out of client bounds: ({},{},{},{}) vs client ({},{})",
                cr.left, cr.top, cr.right, cr.bottom, client.right, client.bottom
            ));
        }
        rects.push((id, cr));
    }
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let (id_a, a) = rects[i];
            let (id_b, b) = rects[j];
            let inter_x = a.right.min(b.right) - a.left.max(b.left);
            let inter_y = a.bottom.min(b.bottom) - a.top.max(b.top);
            if inter_x > 0 && inter_y > 0 {
                return Err(format!("controls {id_a} and {id_b} overlap"));
            }
        }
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
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN_STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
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

#[cfg(test)]
mod win32_dpi_font_tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::{GetObjectW, LOGFONTW};

    #[test]
    fn hidden_window_dpi_change_replaces_hfont_before_deleting_previous_handle() {
        use crate::self_check::{TestBackend, TestDirectory};

        let _suppress_quit = QuitSuppression::enter();
        let root = TestDirectory::new("dpi-font-lifecycle");
        let panel = Panel::open_in(root.path().join("profile"), TestBackend::new())
            .expect("open isolated wallpaper panel");
        let hwnd = create_hidden_window(panel).expect("create hidden wallpaper window");
        assert!(current_dpi(hwnd) >= 72);

        let close_btn = unsafe { GetDlgItem(hwnd, ids::CLOSE as i32) };
        assert_ne!(close_btn, 0);
        let font_before = unsafe { SendMessageW(close_btn, WM_GETFONT, 0, 0) } as HFONT;
        assert_ne!(font_before, 0);
        let mut lf: LOGFONTW = unsafe { zeroed() };
        assert!(
            unsafe {
                GetObjectW(
                    font_before,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            } > 0,
            "initial wallpaper control HFONT must be live"
        );

        let suggested = RECT {
            left: 20,
            top: 20,
            right: 20 + 1260,
            bottom: 20 + 870,
        };
        let dpi_144: usize = (144usize << 16) | 144usize;
        unsafe {
            SendMessageW(
                hwnd,
                WM_DPICHANGED_MSG,
                dpi_144,
                (&suggested as *const RECT) as isize,
            );
        }

        let font_after = unsafe { SendMessageW(close_btn, WM_GETFONT, 0, 0) } as HFONT;
        assert_ne!(font_after, 0);
        assert_ne!(font_after, font_before);
        assert!(
            unsafe {
                GetObjectW(
                    font_after,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            } > 0,
            "new wallpaper HFONT must be live after WM_DPICHANGED"
        );
        assert_eq!(
            unsafe {
                GetObjectW(
                    font_before,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            },
            0,
            "previous wallpaper HFONT must be freed after WM_SETFONT"
        );

        unsafe { DestroyWindow(hwnd) };
        clear_ui();
        assert_eq!(
            unsafe {
                GetObjectW(
                    font_after,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            },
            0,
            "final wallpaper HFONT must be freed when UiState drops"
        );
    }
}
