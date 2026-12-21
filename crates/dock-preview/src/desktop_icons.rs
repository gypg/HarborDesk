//! Desktop-icon entry is explicit; merely running the Dock never opens the store.
use std::path::{Path, PathBuf};

fn profile(local: Option<&std::ffi::OsStr>) -> Result<PathBuf, String> {
    let root = Path::new(local.ok_or("LOCALAPPDATA 不可用，桌面图标配置保持不变")?);
    if !root.is_absolute() {
        return Err("LOCALAPPDATA 必须为绝对路径".into());
    }
    Ok(root.join("HarborDesk").join("DesktopIcons"))
}

pub fn run() -> Result<(), String> {
    let local = std::env::var_os("LOCALAPPDATA");
    let dir = profile(local.as_deref())?;
    #[cfg(feature = "desktop-icons-qa")]
    if let Some(fixture) = std::env::var_os("HARBOR_DESKTOP_ICONS_QA_FIXTURE") {
        return harbor_desktop_icon_visibility::run_fixture(&dir, Path::new(&fixture));
    }
    harbor_desktop_icon_visibility::run(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_is_absolute_dedicated_and_does_not_need_to_exist() {
        let path = profile(Some(std::ffi::OsStr::new(r"C:\Synthetic AppData"))).unwrap();
        assert_eq!(path, PathBuf::from(r"C:\Synthetic AppData\HarborDesk\DesktopIcons"));
        assert!(profile(None).is_err());
        assert!(profile(Some(std::ffi::OsStr::new("relative"))).is_err());
    }
}
