//! Independent system tray icon for interactive Dock sessions.
//! Hidden checks and offscreen QA modes never register a tray icon.
use crate::chrome::wide;
use std::{mem::{size_of, zeroed}, ptr::null};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
            NOTIFYICONDATAW,
        },
        WindowsAndMessaging::*,
    },
};

pub(super) const CALLBACK_MSG: u32 = WM_APP + 610;
const TRAY_UID: u32 = 0x4844;
const CMD_TOGGLE_SHOW: u32 = 301;

pub(super) const TRAY_PANELS: &[(u32, &str)] = &[
    (169, "打开主控台 Studio"),
    (152, "控制中心"),
    (174, "灵动岛"),
    (176, "桌面整理与收纳"),
    (178, "桌面图标管理"),
    (179, "任务栏"),
    (163, "动态壁纸与多屏管理"),
    (168, "截图与标注"),
];

pub(super) struct TrayIcon {
    hwnd: HWND,
    registered: bool,
    taskbar_created_msg: u32,
}

impl TrayIcon {
    pub(super) unsafe fn register(hwnd: HWND) -> Self {
        let taskbar_created_msg = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let mut icon = Self {
            hwnd,
            registered: false,
            taskbar_created_msg,
        };
        icon.add();
        icon
    }

    pub(super) fn taskbar_created_msg(&self) -> u32 {
        self.taskbar_created_msg
    }

    pub(super) unsafe fn re_register(&mut self) {
        self.registered = false;
        self.add();
    }

    unsafe fn add(&mut self) {
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.hwnd;
        data.uID = TRAY_UID;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = CALLBACK_MSG;
        let module = GetModuleHandleW(null());
        let icon = LoadIconW(module, 1usize as *const u16);
        data.hIcon = if icon != 0 {
            icon
        } else {
            LoadIconW(0, IDI_APPLICATION)
        };
        let tip = wide(if harbor_app_preferences::trial::active() {
            "HarborDock · 共存试用"
        } else {
            "HarborDock · 桌面美化中心"
        });
        let copy_len = tip.len().min(data.szTip.len());
        data.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
        if copy_len == data.szTip.len() {
            data.szTip[copy_len - 1] = 0;
        }
        self.registered = Shell_NotifyIconW(NIM_ADD, &data) != 0;
    }

    pub(super) unsafe fn remove(&mut self) {
        if !self.registered {
            return;
        }
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.hwnd;
        data.uID = TRAY_UID;
        Shell_NotifyIconW(NIM_DELETE, &data);
        self.registered = false;
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe { self.remove() };
    }
}

pub(super) unsafe fn toggle_visibility(hwnd: HWND, edge_active: bool) {
    if edge_active {
        super::edge_host::show(hwnd);
    } else if IsWindowVisible(hwnd) == 0 {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
    } else if IsIconic(hwnd) != 0 {
        ShowWindow(hwnd, SW_RESTORE);
        SetForegroundWindow(hwnd);
    } else if GetForegroundWindow() == hwnd {
        ShowWindow(hwnd, SW_HIDE);
    } else {
        SetForegroundWindow(hwnd);
    }
}

pub(super) unsafe fn handle_event(hwnd: HWND, _wparam: WPARAM, lparam: LPARAM, edge_active: bool) {
    let event = (lparam as u32) & 0xffff;
    match event {
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
            if edge_active {
                super::command(hwnd, 169);
            } else {
                toggle_visibility(hwnd, edge_active);
            }
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            show_context_menu(hwnd, edge_active);
        }
        _ => {}
    }
}

unsafe fn show_context_menu(hwnd: HWND, edge_active: bool) {
    use super::modern_menu::{Entry, Icon};
    let toggle_label = if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        "显示 HarborDock"
    } else if edge_active {
        "唤起 HarborDock"
    } else {
        "隐藏 HarborDock"
    };
    let tool_children: Vec<Entry> = TRAY_PANELS
        .iter()
        .filter(|&&(id, _)| !matches!(id, 169 | 152 | 174))
        .map(|&(id, label)| Entry::action(id, label, Icon::Spark))
        .collect();
    let language = harbor_app_preferences::load_from_env().language;
    let widget_children = super::modern_menu::widget_entries(language);
    let mut entries = vec![
        Entry::Header(if harbor_app_preferences::trial::active() { "HarborDock · 共存试用" } else { "HarborDock" }.into()),
        Entry::action(169, "打开主控台 Studio", Icon::Settings),
        Entry::action(CMD_TOGGLE_SHOW, toggle_label, Icon::Open),
        Entry::Separator,
        Entry::submenu(
            "桌面风格",
            Icon::Spark,
            vec![
                Entry::checked(
                    188,
                    "macOS 经典风格（状态栏 + Dock）",
                    Icon::Spark,
                    super::with(|u| u.macos_style).unwrap_or(false),
                ),
                Entry::checked(
                    187,
                    "海港融合风格（灵动岛 + Dock）",
                    Icon::Layers,
                    !super::with(|u| u.macos_style).unwrap_or(false),
                ),
            ],
        ),
        Entry::action(152, "控制中心", Icon::Layers),
        Entry::action(174, "灵动岛", Icon::Spark),
        Entry::action(186, "macOS 顶部状态栏", Icon::Edge),
    ];
    if !widget_children.is_empty() {
        let label = harbor_app_preferences::tr(language, "桌面玻璃小组件", "桌面玻璃小工具", "Glass Widgets");
        entries.push(Entry::submenu(label, Icon::Layers, widget_children));
    }
    if !tool_children.is_empty() {
        entries.push(Entry::submenu("桌面工具", Icon::Spark, tool_children));
    }
    let live_wp = harbor_studio::current_live_wallpaper_status();
    if live_wp.active {
        let wp_label = if live_wp.manual_paused {
            "恢复动态壁纸播放"
        } else if live_wp.paused {
            "动态壁纸已自动暂停（点此手动暂停）"
        } else {
            "暂停动态壁纸"
        };
        entries.push(Entry::action(194, wp_label, Icon::Spark));
    }
    if !harbor_app_preferences::trial::active() {
        let icons_hidden = harbor_studio::desktop_tools::read_desktop_icons_status().hidden;
        entries.push(Entry::action(195, if icons_hidden {
            "恢复显示系统桌面图标"
        } else {
            "一键隐藏系统桌面图标"
        }, Icon::Layers));
    }
    entries.push(Entry::action(196, "检查更新（GitHub）", Icon::Open));
    entries.push(Entry::Separator);
    if edge_active {
        entries.push(Entry::checked(
            183,
            "始终置顶（暂停自动收起）",
            Icon::Topmost,
            super::edge_host::is_topmost(),
        ));
    }
    entries.push(Entry::action(
        113,
        if edge_active {
            "还原为窗口"
        } else {
            "切换为贴边 Dock"
        },
        Icon::Edge,
    ));
    entries.push(Entry::Separator);
    entries.push(Entry::danger(140, "退出 HarborDock", Icon::Power));

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let chosen = super::modern_menu::show(hwnd, pt, entries);
    if chosen == CMD_TOGGLE_SHOW {
        toggle_visibility(hwnd, edge_active);
    } else if chosen != 0 {
        super::command(hwnd, chosen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_menu_panel_ids_all_map_to_valid_actions() {
        for &(id, label) in TRAY_PANELS {
            assert!(!label.is_empty());
            assert!(
                crate::actions::panel(id).is_some(),
                "tray menu panel id {id} ({label}) must resolve to a valid Action"
            );
        }
    }

    #[test]
    fn dock_tray_and_macos_menus_cover_each_gallery_widget_once() {
        use super::super::modern_menu::{widget_entries, Entry};
        use harbor_app_preferences::Language;
        let mut expected = harbor_studio::widget_store::all_widget_kinds().to_vec();
        expected.sort_unstable();
        for language in [Language::SimplifiedChinese, Language::TraditionalChinese, Language::English] {
            let mut actual = Vec::new();
            for entry in widget_entries(language) {
                let Entry::Action { id, label, .. } = entry else { panic!("expected widget command") };
                assert!(!label.is_empty());
                let action = crate::actions::panel(id).unwrap();
                actual.push(crate::actions::widget_kind(action).unwrap());
            }
            actual.sort_unstable();
            assert_eq!(actual, expected);
        }
    }
}
