//! Map a stable slot to an explicit user action; decorative separators never dispatch.
use crate::chrome::wide;
use std::{path::PathBuf, process::Command, ptr::null};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::{
        Shell::{DragFinish, DragQueryFileW, DragQueryPoint, ShellExecuteW, HDROP, SHEmptyRecycleBinW, SHQueryRecycleBinW, SHQUERYRBINFO},
        WindowsAndMessaging::*,
    },
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start,
    Appearance,
    Edge(bool),
    EdgeHistory,
    EdgeDocuments,
    Wallpaper,
    Organizer,
    DesktopIcons,
    Taskbar,
    Performance,
    Spectrum,
    Updates,
    Account,
    Capture,
    Settings,
    Music,
    ActivityIsland,
    MusicFolder,
    Apps,
    SystemApps,
    Center,
    Weather,
    Clock,
    Calendar,
    CountdownDays,
    Pomodoro,
    TodoAll,
    TodoToday,
    Almanac,
    Moments,
    TaskSeries,
    Pinned(u32),
}

/// The panel menu and the edge Dock's Control Center context menu share these
/// command IDs. Never renumber existing items: native keyboard clients and
/// the process-restart tests use them to open panels through the real Dock.
pub const PANELS: &[(u32, &str, Action)] = &[
    (151, "天气与地点", Action::Weather),
    (152, "控制中心", Action::Center),
    (153, "时钟与倒计时", Action::Clock),
    (154, "日历", Action::Calendar),
    (155, "倒数日", Action::CountdownDays),
    (156, "番茄钟", Action::Pomodoro),
    (157, "全部待办", Action::TodoAll),
    (158, "今日待办", Action::TodoToday),
    (159, "黄历", Action::Almanac),
    (160, "时光 · 照片与视频", Action::Moments),
    (161, "重复日程与习惯", Action::TaskSeries),
    (162, "本地音乐队列", Action::Music),
    (163, "动态壁纸与多屏管理", Action::Wallpaper),
    (176, "桌面整理与收纳", Action::Organizer),
    (164, "系统性能", Action::Performance),
    (175, "音频频谱", Action::Spectrum),
    (165, "检查更新", Action::Updates),
    (177, "账号与云服务", Action::Account),
    (168, "截图与标注", Action::Capture), // 166/167 belong to startup material preferences.
    (174, "活动小岛", Action::ActivityIsland),
    (169, "统一设置", Action::Settings),
    (178, "桌面图标管理", Action::DesktopIcons),
    (179, "任务栏", Action::Taskbar),
];

pub fn panel(id: u32) -> Option<Action> {
    PANELS.iter().find(|p| p.0 == id).map(|p| p.2)
}

pub(crate) fn widget_kind(action: Action) -> Option<&'static str> {
    use Action::*;
    Some(match action {
        Weather => "weather",
        Clock => "clock",
        Calendar => "calendar",
        CountdownDays => "countdown",
        Pomodoro => "pomodoro",
        TodoAll => "todo-all",
        TodoToday => "todo",
        Almanac => "almanac",
        Moments => "moments",
        TaskSeries => "recurring",
        Performance => "performance",
        Spectrum => "spectrum",
        _ => return None,
    })
}

fn launch_child(flag: &str, name: &str) -> Result<(), String> {
    harbor_app_preferences::trial::inherit(&mut Command::new(std::env::current_exe().map_err(|e| e.to_string())?))
        .arg(flag)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{name}未能打开：{e}"))
}

fn spawn_in_process<F>(thread_name: &str, display_name: &str, f: F) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String> + Send + 'static,
{
    let label = display_name.to_string();
    std::thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || {
            if let Err(err) = f() {
                crate::emit_debug_string(&format!("HarborDock {label}: {err}\n"));
            }
        })
        .map(|_| ())
        .map_err(|e| format!("{display_name}未能打开：{e}"))
}

pub(crate) fn open_studio_in_process() -> Result<(), String> {
    spawn_in_process("harbor-studio", "主控台", || {
        match harbor_studio::run_studio(None) {
            Err(e) if e == "WEBVIEW2_MISSING" && !harbor_app_preferences::trial::active() => harbor_settings_panel::run(),
            other => other,
        }
    })
}

pub(crate) fn open_studio_page_in_process(page: &'static str) -> Result<(), String> {
    spawn_in_process("harbor-studio", "主控台", move || {
        match harbor_studio::run_studio(Some(page)) {
            Err(e) if e == "WEBVIEW2_MISSING" && !harbor_app_preferences::trial::active() => harbor_settings_panel::run(),
            other => other,
        }
    })
}

pub(crate) fn open_quick_center_in_process(
    anchor: Option<harbor_control_center::Bounds>,
) -> Result<(), String> {
    let anchor_arr = anchor.map(|r| [r.left, r.top, r.right, r.bottom]);
    spawn_in_process("harbor-quick-center", "控制中心", move || {
        match harbor_studio::run_quick_center(anchor_arr) {
            Err(e) if e == "WEBVIEW2_MISSING" => harbor_control_center::run_visual(anchor),
            other => other,
        }
    })
}

pub(crate) fn open_tray_popup_in_process(
    anchor: Option<harbor_control_center::Bounds>,
) -> Result<(), String> {
    let anchor_arr = anchor.map(|r| [r.left, r.top, r.right, r.bottom]);
    spawn_in_process("harbor-tray-popup", "后台托盘", move || {
        harbor_studio::run_tray_popup(anchor_arr)
    })
}

pub(crate) fn open_spotlight_in_process() -> Result<(), String> {
    spawn_in_process("harbor-spotlight", "聚焦搜索", || {
        match harbor_studio::run_spotlight() {
            Err(error) if error == "WEBVIEW2_MISSING" => crate::launcher::run(),
            result => result,
        }
    })
}

pub(crate) fn open_launcher_in_process() -> Result<(), String> {
    spawn_in_process("harbor-launcher", "启动台", || {
        match harbor_studio::run_launcher() {
            Err(e) if e == "WEBVIEW2_MISSING" => crate::launcher::run(),
            other => other,
        }
    })
}

pub(crate) fn open_glass_widget_in_process(kind: &'static str) -> Result<(), String> {
    let name = format!("harbor-widget-{kind}");
    spawn_in_process(&name, "桌面玻璃组件", move || {
        harbor_studio::run_glass_widget(kind)
    })
}

pub(crate) fn show_tasks_in_process() -> Result<(), String> {
    spawn_in_process("harbor-widget-todo-all", "全部待办", || {
        harbor_studio::show_glass_widget("todo-all")
    })
}

pub(crate) fn toggle_glass_widget_in_process(kind: &'static str) -> Result<bool, String> {
    if harbor_studio::is_glass_widget_running(kind) {
        let _ = harbor_studio::close_glass_widget(kind);
        return Ok(false);
    }
    open_glass_widget_in_process(kind)?;
    Ok(true)
}

pub(crate) fn open_activity_island_in_process() -> Result<(), String> {
    spawn_in_process("harbor-activity-island", "灵动岛", harbor_activity_island::run)
}

pub(crate) fn toggle_activity_island_in_process() -> Result<(), String> {
    unsafe {
        let existing = FindWindowW(wide(harbor_activity_island::WINDOW_CLASS).as_ptr(), null());
        if existing != 0 {
            harbor_studio::verify_running_copy(existing)?;
            let _ = PostMessageW(existing, WM_CLOSE, 0, 0);
            return Ok(());
        }
    }
    open_activity_island_in_process()
}

pub(crate) fn close_activity_island_in_process() {
    unsafe {
        let existing = FindWindowW(wide(harbor_activity_island::WINDOW_CLASS).as_ptr(), null());
        if existing != 0 && harbor_studio::verify_running_copy(existing).is_ok() {
            let _ = PostMessageW(existing, WM_CLOSE, 0, 0);
        }
    }
}

pub(crate) fn open_menubar_in_process() -> Result<(), String> {
    spawn_in_process("harbor-mac-menubar", "macOS 顶部状态栏", || {
        crate::window::menubar::run().map_err(|e| e.to_string())
    })
}

pub(crate) fn close_menubar_in_process() {
    unsafe {
        let existing = FindWindowW(wide(crate::window::menubar::WINDOW_CLASS).as_ptr(), null());
        if existing != 0 && harbor_studio::verify_running_copy(existing).is_ok() {
            let _ = PostMessageW(existing, WM_CLOSE, 0, 0);
            for _ in 0..30 {
                if FindWindowW(wide(crate::window::menubar::WINDOW_CLASS).as_ptr(), null()) == 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }
}

pub(crate) fn toggle_menubar_in_process() -> Result<bool, String> {
    unsafe {
        let existing = FindWindowW(wide(crate::window::menubar::WINDOW_CLASS).as_ptr(), null());
        if existing != 0 {
            harbor_studio::verify_running_copy(existing)?;
            let _ = PostMessageW(existing, WM_CLOSE, 0, 0);
            return Ok(false);
        }
    }
    open_menubar_in_process()?;
    Ok(true)
}

pub(crate) fn close_managed_windows() {
    for cls in [
        "HarborDesk.Studio.WebView2.v1",
        "HarborDesk.QuickCenter.WebView2.v1",
        "HarborDesk.Launcher.WebView2.v1",
        "HarborDesk.Spotlight.WebView2.v1",
        harbor_activity_island::WINDOW_CLASS,
    ] {
        unsafe {
            let hwnd = FindWindowW(wide(cls).as_ptr(), null());
            if hwnd != 0 && harbor_studio::verify_running_copy(hwnd).is_ok() {
                let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
    }
    close_menubar_in_process();
    harbor_studio::close_all_glass_widgets_preserve_session();
}

#[derive(Default)]
pub(crate) struct RecycleBin {
    count: u64,
    checked: Option<std::time::Instant>,
    pending: Option<std::thread::JoinHandle<Option<u64>>>,
}

impl RecycleBin {
    pub(crate) fn invalidate(&mut self) {
        self.checked = None;
    }

    pub(crate) fn poll(&mut self) -> u64 {
        if let Some(job) = self.pending.take_if(|job| job.is_finished()) {
            if let Ok(Some(count)) = job.join() {
                self.count = count;
            }
        }
        if self.pending.is_none() && self.checked.is_none_or(|time| time.elapsed().as_secs() >= 5) {
            self.checked = Some(std::time::Instant::now());
            self.pending = std::thread::Builder::new()
                .name("harbor-bin-count".into())
                .spawn(|| {
                    let mut info = SHQUERYRBINFO {
                        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                        i64Size: 0,
                        i64NumItems: 0,
                    };
                    let result = unsafe { SHQueryRecycleBinW(null(), &mut info) };
                    (result >= 0).then_some(info.i64NumItems.max(0) as u64)
                })
                .ok();
        }
        self.count
    }
}

pub(crate) fn open_recycle_bin() {
    let _ = std::process::Command::new("explorer.exe")
        .arg("shell:RecycleBinFolder")
        .spawn();
}

/// Invokes Windows' native confirmation prompt to empty the Recycle Bin cleanly on a worker thread.
pub(crate) fn empty_recycle_bin_async(dock_hwnd: windows_sys::Win32::Foundation::HWND) {
    if harbor_app_preferences::trial::active() {
        return;
    }
    let hwnd_val = dock_hwnd as isize;
    let _ = std::thread::Builder::new()
        .name("harbor-empty-trash".into())
        .spawn(move || unsafe {
            let _ = SHEmptyRecycleBinW(hwnd_val, null(), 0);
        });
}

/// Safely moves one or more files/folders into the Windows Recycle Bin (`FO_DELETE | FOF_ALLOWUNDO`).
pub(crate) fn recycle_files(
    hwnd: windows_sys::Win32::Foundation::HWND,
    paths: &[PathBuf],
) -> Result<usize, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NO_CONNECTED_ELEMENTS, FOF_NORECURSEREPARSE, FOF_WANTNUKEWARNING, FO_DELETE,
        SHFILEOPSTRUCTW,
    };
    harbor_app_preferences::trial::require_daily()?;
    if paths.is_empty() {
        return Err("没有可移入回收站的文件。".into());
    }
    let mut wide_list: Vec<u16> = Vec::new();
    for path in paths {
        let source = harbor_dock_pins::checked_item(path, path.is_dir())?;
        source.file_name().ok_or("请勿移入整个磁盘。")?;
        wide_list.extend(source.as_os_str().encode_wide());
        wide_list.push(0);
    }
    wide_list.push(0); // double NUL terminator required by SHFileOperationW
    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_DELETE,
        pFrom: wide_list.as_ptr(),
        pTo: null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NO_CONNECTED_ELEMENTS | FOF_NORECURSEREPARSE | FOF_WANTNUKEWARNING) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: null(),
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code == 0 && op.fAnyOperationsAborted == 0 {
        Ok(paths.len())
    } else if op.fAnyOperationsAborted != 0 {
        Err("已取消移入回收站。".into())
    } else {
        Err(format!("移入回收站失败（错误码 {code}）。"))
    }
}
pub fn primary(i: usize) -> Option<Action> {
    use Action::*;
    Some(match i {
        0 => Start,
        1 => Appearance,
        2 => Edge(false),
        3 => Music,
        5 => Apps,
        6 => Center,
        _ => return None,
    })
}
pub fn execute(
    hwnd: HWND,
    a: Action,
    anchor: Option<harbor_control_center::Bounds>,
    program: Option<&harbor_dock_pins::Program>,
) -> Result<(), String> {
    use Action::*;
    match a {
        Pinned(_) => harbor_studio::apps::open_pinned(
            hwnd, program.ok_or("这项应用已从 Dock 移除。")?,
        ),
        Appearance => Err("外观菜单需要窗口".into()),
        Edge(p) => crate::edge::launch(p),
        EdgeHistory => crate::edge::open_history(),
        EdgeDocuments => launch_child("--edge-documents", "Edge 系统文档"),
        Updates => open_studio_page_in_process("updates"),
        Account => open_studio_page_in_process("settings"),
        Capture => launch_child("--capture", "截图与标注"),
        ActivityIsland => open_activity_island_in_process(),
        Settings => open_studio_in_process(),
        Wallpaper => open_studio_page_in_process("wallpapers"),
        Organizer => open_studio_page_in_process("organizer"),
        DesktopIcons => open_studio_page_in_process("desktop-icons"),
        Taskbar => open_studio_page_in_process("taskbar"),
        Apps => open_launcher_in_process(),
        Music => open_studio_page_in_process("music"),
        Clock | Calendar | CountdownDays | Pomodoro | TodoAll | TodoToday | Almanac | Moments
        | TaskSeries | Weather | Performance | Spectrum => {
            open_glass_widget_in_process(widget_kind(a).ok_or("未知桌面组件")?)
        }
        Center => open_quick_center_in_process(anchor),
        Start => unsafe {
            let bar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            if bar == 0 || PostMessageW(bar, WM_SYSCOMMAND, SC_TASKLIST as usize, 0) == 0 {
                Err("未找到 Windows 开始菜单。".into())
            } else {
                Ok(())
            }
        },
        MusicFolder | SystemApps => {
            let target = if a == MusicFolder {
                "shell:My Music"
            } else {
                "shell:AppsFolder"
            };
            let rc = unsafe {
                ShellExecuteW(
                    hwnd,
                    wide("open").as_ptr(),
                    wide(target).as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                )
            };
            if rc > 32 {
                Ok(())
            } else {
                Err(format!("资源管理器没有打开该文件夹（Shell {rc}）。"))
            }
        }
    }
}
pub(super) unsafe fn drop_paths(h: HDROP) -> Result<(POINT, Vec<PathBuf>), String> {
    struct DropHandle(HDROP);
    impl Drop for DropHandle {
        fn drop(&mut self) {
            unsafe { DragFinish(self.0) }
        }
    }
    let _finish = DropHandle(h);
    let mut pt = POINT { x: 0, y: 0 };
    if DragQueryPoint(h, &mut pt) == 0 {
        return Err("拖入的路径无效".into());
    }
    read_files(h).map(|files| (pt, files))
}

pub(super) unsafe fn read_files(h: HDROP) -> Result<Vec<PathBuf>, String> {
    use std::os::windows::ffi::OsStringExt;
    let count = DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0);
    if count == 0 {
        return Err("拖入的路径无效".into());
    }
    if count > 64 {
        return Err("一次最多拖入 64 个项目。".into());
    }
    let mut out = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let n = DragQueryFileW(h, idx, std::ptr::null_mut(), 0);
        if n == 0 || n > 32767 {
            continue;
        }
        let mut s = vec![0u16; n as usize + 1];
        if DragQueryFileW(h, idx, s.as_mut_ptr(), n + 1) == n {
            out.push(std::ffi::OsString::from_wide(&s[..n as usize]).into());
        }
    }
    if out.len() != count as usize {
        return Err("拖入的路径无效".into());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_panels_have_unique_stable_commands() {
        use std::collections::HashSet;
        let mut ids = HashSet::new();
        for &(id, label, action) in PANELS {
            assert!(ids.insert(id) && !label.is_empty());
            assert!(!(170..=172).contains(&id), "theme commands are reserved");
            assert_eq!(panel(id), Some(action));
        }
        assert_eq!(
            [151, 152, 153, 154, 155, 156, 157, 158, 159, 160, 161, 162, 163, 164, 165, 168, 169, 174, 175, 176, 177, 178, 179]
                .map(panel),
            [
                Action::Weather,
                Action::Center,
                Action::Clock,
                Action::Calendar,
                Action::CountdownDays,
                Action::Pomodoro,
                Action::TodoAll,
                Action::TodoToday,
                Action::Almanac,
                Action::Moments,
                Action::TaskSeries,
                Action::Music,
                Action::Wallpaper,
                Action::Performance,
                Action::Updates,
                Action::Capture,
                Action::Settings,
                Action::ActivityIsland,
                Action::Spectrum,
                Action::Organizer,
                Action::Account,
                Action::DesktopIcons,
                Action::Taskbar,
            ]
            .map(Some)
        );
        assert_eq!(panel(113), None);
    }
    #[test]
    fn every_live_slot_has_one_action() {
        use Action::*;
        assert_eq!(
            (0..8).map(primary).collect::<Vec<_>>(),
            [
                Some(Start),
                Some(Appearance),
                Some(Edge(false)),
                Some(Music),
                None,
                Some(Apps),
                Some(Center),
                None
            ]
        );
    }
}
