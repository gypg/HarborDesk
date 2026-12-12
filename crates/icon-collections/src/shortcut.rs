use std::path::{Path, PathBuf};

#[cfg(windows)]
fn with_link<T>(
    operation: impl FnOnce(windows::Win32::UI::Shell::IShellLinkW) -> Result<T, String>,
) -> Result<T, String> {
    use windows::Win32::{
        System::Com::*,
        UI::Shell::{IShellLinkW, ShellLink},
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
        .ok()
        .map_err(|e| format!("初始化快捷方式 COM 失败：{e}"))?;
    let _apartment = Apartment;
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| e.to_string())?;
    operation(link)
}
#[cfg(windows)]
pub fn create(path: &Path, target: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::{Interface, PCWSTR},
        Win32::System::Com::IPersistFile,
    };
    if path.exists() {
        return Err("快捷方式同名文件已存在".into());
    }
    with_link(|link| {
        let target_w: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        let path_w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            link.SetPath(PCWSTR(target_w.as_ptr()))
                .map_err(|e| e.to_string())?;
            let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
            file.Save(PCWSTR(path_w.as_ptr()), true)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    })
}
#[cfg(windows)]
pub fn target(path: &Path) -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::{Interface, PCWSTR},
        Win32::System::Com::{IPersistFile, STGM_READ},
    };
    with_link(|link| {
        let path_w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut raw = vec![0u16; 32768];
        unsafe {
            let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
            file.Load(PCWSTR(path_w.as_ptr()), STGM_READ)
                .map_err(|e| e.to_string())?;
            // SLGP_RAWPATH；不 Resolve、不查找目标、不更新 .lnk。
            link.GetPath(&mut raw, std::ptr::null_mut(), 4)
                .map_err(|e| e.to_string())?;
        }
        let end = raw.iter().position(|c| *c == 0).ok_or("快捷方式目标过长")?;
        if end == 0 {
            return Err("快捷方式没有文件目标".into());
        }
        Ok(PathBuf::from(
            String::from_utf16(&raw[..end]).map_err(|_| "快捷方式目标字符无效")?,
        ))
    })
}
#[cfg(not(windows))]
pub fn create(_path: &Path, _target: &Path) -> Result<(), String> {
    Err("创建 .lnk 需要 Windows Shell".into())
}
#[cfg(not(windows))]
pub fn target(_path: &Path) -> Result<PathBuf, String> {
    Err("读取 .lnk 需要 Windows Shell".into())
}
