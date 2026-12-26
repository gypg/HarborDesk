use std::{path::PathBuf, process::Command, sync::OnceLock};

const PROFILE: &str = "HARBORDOCK_COEXIST_ROOT";
pub const READ_ONLY: &str =
    "共存试用保留 Windows 设置。请从托盘退出，再直接打开 HarborDock.exe 使用日常模式。";
static ROOT: OnceLock<PathBuf> = OnceLock::new();

pub fn initialize(requested: bool) -> Result<(), String> {
    let root = match std::env::var_os(PROFILE) {
        Some(path) => PathBuf::from(path),
        None if !requested => return Ok(()),
        None => crate::local_app_data_from_env()
            .ok_or("找不到本机应用数据目录")?
            .join("HarborDock")
            .join("TrialData"),
    };
    crate::validate_local_path(&root)?;
    if !root
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("TrialData"))
    {
        return Err("共存试用需要独立的 TrialData 目录".into());
    }
    crate::store::safe_ancestors(&root.join("HarborDesk"))?;
    std::fs::create_dir_all(&root).map_err(|error| format!("无法创建共存目录：{error}"))?;
    ROOT.set(root).map_err(|_| "共存目录已确定")?;
    std::env::remove_var(PROFILE);
    Ok(())
}

pub(crate) fn root() -> Option<&'static PathBuf> {
    ROOT.get()
}

pub fn active() -> bool {
    root().is_some()
}

pub fn require_daily() -> Result<(), String> {
    if active() {
        Err(READ_ONLY.into())
    } else {
        Ok(())
    }
}

pub fn inherit(command: &mut Command) -> &mut Command {
    if let Some(path) = root() {
        command.env(PROFILE, path);
    }
    command
}

#[cfg(windows)]
const WINDOW_MARK: *const u16 = windows_sys::w!("HarborDock.Coexist");

#[cfg(windows)]
pub fn mark_window(window: isize) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::SetPropW;
    if active() && unsafe { SetPropW(window, WINDOW_MARK, 1) } == 0 {
        return Err("无法标记共存试用窗口".into());
    }
    Ok(())
}

#[cfg(windows)]
pub fn matches_window(window: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetPropW;
    (unsafe { GetPropW(window, WINDOW_MARK) } != 0) == active()
}
