//! Map a stable slot to an explicit user action; decorative separators never dispatch.
use crate::chrome::wide;
use std::{path::PathBuf, process::Command, ptr::null};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::{
        Shell::{DragFinish, DragQueryFileW, DragQueryPoint, ShellExecuteW, HDROP},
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
    Spectrum,
    DesktopIcons,
    Taskbar,
    IconCollections,
    DesktopCollections,
    Performance,
    Updates,
    Capture,
    Settings,
    Account,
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
    (161, "重复待办", Action::TaskSeries),
    (162, "本地音乐队列", Action::Music),
    (174, "活动小岛", Action::ActivityIsland),
    (163, "静态壁纸预览与恢复", Action::Wallpaper),
    (164, "系统性能", Action::Performance),
    (165, "检查更新", Action::Updates),
    (168, "截图与标注", Action::Capture), // 166/167 belong to startup material preferences.
    (169, "统一设置", Action::Settings),
    (173, "音频频谱", Action::Spectrum),
    (175, "桌面图标管理", Action::DesktopIcons), // 174 is reserved for the active island.
    (176, "任务栏", Action::Taskbar),
    (177, "图标收纳 · 指定目录", Action::IconCollections),
    (178, "账号与在线服务", Action::Account),
    (179, "桌面图标收纳 · 多窗口", Action::DesktopCollections),
];

pub fn panel(id: u32) -> Option<Action> {
    PANELS.iter().find(|p| p.0 == id).map(|p| p.2)
}

fn launch_child(flag: &str, name: &str) -> Result<(), String> {
    Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg(flag)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{name}未能打开：{e}"))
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
        Pinned(_) => program
            .ok_or("这项应用已从 Dock 移除。")?
            .launch()
            .map(|_| ()),
        Appearance => Err("外观菜单需要窗口".into()),
        Edge(p) => crate::edge::launch(p),
        EdgeHistory => crate::edge::open_history(),
        EdgeDocuments => launch_child("--edge-documents", "Edge 系统文档"),
        Spectrum => launch_child("--spectrum", "音频频谱"),
        Taskbar => launch_child("--taskbar", "任务栏"),
        IconCollections => launch_child("--icon-collections", "图标收纳"),
        DesktopCollections => launch_child("--desktop-collections", "桌面图标收纳"),
        DesktopIcons => launch_child("--desktop-icons", "桌面图标管理"),
        Performance => launch_child("--performance", "系统性能"),
        Updates => launch_child("--updates", "检查更新"),
        Capture => launch_child("--capture", "截图与标注"),
        Settings => launch_child("--settings", "统一设置"),
        Account => launch_child("--account", "账号与在线服务"),
        Wallpaper => launch_child("--wallpaper", "静态壁纸预览与恢复"),
        Apps => launch_child("--launcher", "应用搜索"),
        Music => launch_child("--music", "本地音乐队列"),
        ActivityIsland => launch_child("--activity-island", "活动小岛"),
        Clock => crate::widget_monitor::launch(crate::widget_monitor::Spec::new("clock", "")),
        Calendar => launch_child("--calendar", "日历"),
        CountdownDays => launch_child("--countdown-days", "倒数日"),
        Pomodoro => crate::widget_monitor::launch(crate::widget_monitor::Spec::new("pomodoro", "")),
        TodoAll => crate::widget_monitor::launch(crate::widget_monitor::Spec::new("todo", "")),
        TodoToday => crate::widget_monitor::launch(crate::widget_monitor::Spec::new("todo-today", "")),
        Almanac => crate::widget_monitor::launch(crate::widget_monitor::Spec::new("almanac", "")),
        Moments => crate::widget_monitor::launch(crate::widget_monitor::Spec::new("moments", "")),
        TaskSeries => {
            let mut now: windows_sys::Win32::Foundation::SYSTEMTIME=unsafe{std::mem::zeroed()};
            unsafe{windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now)};
            crate::widget_monitor::launch(crate::widget_monitor::Spec::new("recurring", &format!("{:04}-{:02}-{:02}",now.wYear,now.wMonth,now.wDay)))
        },
        Weather => launch_child("--weather", "天气面板"),
        Center => {
            let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
            cmd.arg("--control-center");
            if let Some(r) = anchor {
                cmd.arg(format!(
                    "--anchor={},{},{},{}",
                    r.left, r.top, r.right, r.bottom
                ));
            }
            cmd.spawn()
                .map(|_| ())
                .map_err(|e| format!("控制中心未能打开：{e}"))
        }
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
pub(super) unsafe fn drop_path(h: HDROP) -> Result<(POINT, PathBuf), String> {
    struct DropHandle(HDROP);
    impl Drop for DropHandle {
        fn drop(&mut self) {
            unsafe { DragFinish(self.0) }
        }
    }
    let _finish = DropHandle(h);
    let mut pt = POINT { x: 0, y: 0 };
    if DragQueryPoint(h, &mut pt) == 0 || DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0) != 1
    {
        return Err("请一次拖入一个本地应用程序（.exe）或快捷方式（.lnk）。".into());
    }
    let n = DragQueryFileW(h, 0, std::ptr::null_mut(), 0);
    if n == 0 || n > 32767 {
        return Err("拖入的路径无效".into());
    }
    let mut s = vec![0u16; n as usize + 1];
    if DragQueryFileW(h, 0, s.as_mut_ptr(), n + 1) != n {
        return Err("拖入的路径不完整".into());
    }
    use std::os::windows::ffi::OsStringExt;
    Ok((pt, std::ffi::OsString::from_wide(&s[..n as usize]).into()))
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
            [
                151, 152, 153, 154, 155, 156, 157, 158, 159, 160, 161, 162, 174, 163, 164, 165,
                168, 169, 173, 175, 176, 177, 178, 179
            ]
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
                Action::ActivityIsland,
                Action::Wallpaper,
                Action::Performance,
                Action::Updates,
                Action::Capture,
                Action::Settings,
                Action::Spectrum,
                Action::DesktopIcons,
                Action::Taskbar,
                Action::IconCollections,
                Action::Account,
                Action::DesktopCollections,
            ]
            .map(Some)
        );
        assert_eq!(panel(113), None);
        assert_eq!(panel(174), Some(Action::ActivityIsland));
        assert_eq!(panel(175), Some(Action::DesktopIcons));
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
