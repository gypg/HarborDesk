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
    MusicFolder,
    Apps,
    SystemApps,
    Center,
    Weather,
    Clock,
    Pinned(u32),
}
pub fn primary(i: usize) -> Option<Action> {
    use Action::*;
    Some(match i {
        0 => Start,
        1 => Appearance,
        2 => Edge(false),
        3 => MusicFolder,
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
        Apps => Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg("--launcher")
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("应用搜索未能打开：{e}")),
        Clock => Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg("--clock")
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("时钟未能打开：{e}")),
        Weather => Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg("--weather")
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("天气面板未能打开：{e}")),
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
    fn every_live_slot_has_one_action() {
        use Action::*;
        assert_eq!(
            (0..8).map(primary).collect::<Vec<_>>(),
            [
                Some(Start),
                Some(Appearance),
                Some(Edge(false)),
                Some(MusicFolder),
                None,
                Some(Apps),
                Some(Center),
                None
            ]
        );
    }
}
