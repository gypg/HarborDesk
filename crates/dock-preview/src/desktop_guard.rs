use harbor_app_preferences::{runtime_log, trial};
use harbor_desktop_icon_visibility::guardian::{self, Guardian};
use std::{
    ffi::OsString,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

pub(super) const MODE: &str = "--desktop-watch";

pub(super) struct Owner(HANDLE);

impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

fn directory() -> Result<PathBuf, String> {
    let path = runtime_log::log_file_path().ok_or("未找到本机配置目录")?;
    let root = path.parent().ok_or("未找到桌面恢复记录目录")?;
    harbor_app_preferences::validate_local_path(root)?;
    Ok(root.to_path_buf())
}

fn acquire(root: &Path, timeout: u32) -> Result<Option<Owner>, String> {
    let mut profile = DefaultHasher::new();
    root.to_string_lossy().to_lowercase().hash(&mut profile);
    let name = crate::chrome::wide(&format!(
        "Local\\HarborDock.Shell.v1.{:016x}",
        profile.finish()
    ));
    unsafe {
        let handle = CreateMutexW(null(), 0, name.as_ptr());
        if handle == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        match WaitForSingleObject(handle, timeout) {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Some(Owner(handle))),
            result => {
                let error = std::io::Error::last_os_error();
                CloseHandle(handle);
                if result == WAIT_TIMEOUT {
                    Ok(None)
                } else {
                    Err(error.to_string())
                }
            }
        }
    }
}

pub(super) fn claim() -> Result<Owner, String> {
    acquire(&directory()?, 3000)?
        .ok_or_else(|| "另一份 HarborDock 正在管理或恢复桌面，请稍后重试。".into())
}

pub(super) fn start() -> Result<Option<Guardian>, String> {
    if trial::active() {
        return Ok(None);
    }
    let root = directory()?;
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("无法确认当前程序文件名")?;
    Guardian::start_mode(&root, name, None, MODE).map(Some)
}

pub(super) fn watch(parameters: &[OsString]) -> Result<(), String> {
    trial::require_daily()?;
    let [root, pid, _, _] = parameters else {
        return Err("桌面保护参数不完整".into());
    };
    if Path::new(root) != directory()? {
        return Err("桌面保护配置目录不符".into());
    }
    let parent = crate::widget_monitor::parent_pid(std::process::id())?;
    let dock = crate::verified_dock_window()?;
    let mut owner = 0;
    if dock == 0
        || unsafe { GetWindowThreadProcessId(dock, &mut owner) } == 0
        || owner != parent
        || pid.to_str() != Some(&parent.to_string())
    {
        return Err("桌面保护需要由正在接管的 Dock 启动".into());
    }
    let args = parameters
        .iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    guardian::watch(&args, |root| {
        let Some(_owner) = acquire(root, 3000)? else {
            if crate::verified_dock_window()? != 0 {
                return Ok(());
            }
            return Err("桌面所有权尚未释放，保留待恢复记录".into());
        };
        if crate::verified_dock_window()? == 0 {
            runtime_log::info("desktop-recovery", "Dock 已退出，守护进程按原记录释放桌面");
            harbor_studio::desktop_tools::session::recover_abandoned()?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_or_restarted_host_excludes_late_recovery() {
        let root = std::env::temp_dir().join(format!("desktop-guard-{}", std::process::id()));
        let other = root.join("other");
        let claim_elsewhere = || {
            let profile = root.clone();
            std::thread::spawn(move || acquire(&profile, 0).unwrap().is_some())
                .join()
                .unwrap()
        };
        for _ in 0..2 {
            let owner = acquire(&root, 0).unwrap().unwrap();
            assert!(!claim_elsewhere());
            assert!(acquire(&other, 0).unwrap().is_some());
            drop(owner);
            assert!(claim_elsewhere());
        }
    }

    #[test]
    fn watch_rejects_standalone_and_foreign_profiles() {
        assert!(watch(&[]).is_err());
        let mut args = [
            OsString::from("relative"),
            "0".into(),
            "0".into(),
            "wrong".into(),
        ];
        assert!(watch(&args).is_err());
        args[0] = directory().unwrap().into_os_string();
        assert!(watch(&args).is_err());
    }
}
