use super::StagedPackage;
use crate::build_info::BuildInfo;
use std::path::Path;

#[cfg(windows)]
fn check_file_version(path: &Path, version: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    let filename: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let size = unsafe { GetFileVersionInfoSizeW(filename.as_ptr(), std::ptr::null_mut()) };
    if !(1..=1024 * 1024).contains(&size) {
        return Err("新版程序缺少有效的 Windows 版本信息".into());
    }
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    if unsafe { GetFileVersionInfoW(filename.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return Err("无法读取新版程序的 Windows 版本信息".into());
    }
    for (key, expected) in [
        ("OriginalFilename", "HarborDock.exe"),
        ("FileVersion", version),
        ("ProductVersion", version),
    ] {
        let query: Vec<_> = format!(r"\StringFileInfo\040904B0\{key}")
            .encode_utf16()
            .chain([0])
            .collect();
        let mut value = std::ptr::null_mut();
        let mut length = 0;
        let found = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                query.as_ptr(),
                &mut value,
                &mut length,
            )
        };
        if found == 0
            || value.is_null()
            || length == 0
            || length > 128
            || !(value as usize).is_multiple_of(2)
            || (value as usize) < data.as_ptr() as usize
            || (value as usize).saturating_add(2 * length as usize)
                > data.as_ptr() as usize + size as usize
        {
            return Err(format!("新版程序缺少 {key} 标识"));
        }
        let actual = unsafe { std::slice::from_raw_parts(value.cast::<u16>(), length as usize) };
        if String::from_utf16_lossy(actual).trim_end_matches('\0') != expected {
            return Err(format!(
                "新版程序 {key} 与发布版本 v{version} 不一致，请重新检查更新"
            ));
        }
    }
    Ok(())
}

#[cfg(all(windows, target_env = "msvc"))]
pub(crate) fn check_running_version() -> Result<(), String> {
    if crate::app_version() != "unknown" {
        let path = std::env::current_exe().map_err(|error| error.to_string())?;
        let hash = verify_payload(&path, crate::app_version())?;
        if crate::build_info().executable_sha256.as_deref() != Some(hash.as_str()) {
            return Err("运行中的程序与主控台记录的程序指纹不一致".into());
        }
    }
    Ok(())
}

pub(super) fn verify_payload(path: &Path, version: &str) -> Result<String, String> {
    let guard = harbor_update_installer::regular_read(path)?;
    let length = guard.metadata().map_err(|error| error.to_string())?.len();
    if !(512 * 1024..=super::MAX_PACKAGE_BYTES).contains(&length) {
        return Err("下载的程序大小异常，已中止安装".into());
    }
    harbor_update_installer::verify_pe_signature(path)?;
    #[cfg(windows)]
    check_file_version(path, version)?;
    harbor_update_installer::hash_file(path)
}

#[cfg(windows)]
pub(super) fn launch(
    build: &BuildInfo,
    package: &StagedPackage,
    version: &str,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    let original_hash = build
        .executable_sha256
        .as_deref()
        .ok_or("无法确认当前程序指纹，请手动更新")?;
    let target = std::env::current_exe().map_err(|error| error.to_string())?;
    if target != Path::new(&build.executable_path) || target == package.executable {
        return Err("更新目标位置已变化，请重新启动程序".into());
    }
    if verify_payload(&package.executable, version)? != package.executable_sha256 {
        return Err("已下载的新版程序已变化，请重新下载".into());
    }
    let class: Vec<_> = "HarborDesk.IndependentDock.Interactive"
        .encode_utf16()
        .chain([0])
        .collect();
    let dock = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    let mut owner = 0;
    if dock != 0 {
        unsafe { GetWindowThreadProcessId(dock, &mut owner) };
        if owner != std::process::id() {
            return Err("另一个 Dock 正在运行，请先从托盘退出该程序再更新".into());
        }
    }
    let mut installer = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
        ])
        .arg(include_str!("apply_update.ps1"))
        .env("HD_UPDATE_PID", std::process::id().to_string())
        .env("HD_UPDATE_TARGET", target)
        .env("HD_UPDATE_SOURCE", &package.executable)
        .env("HD_UPDATE_OLD", original_hash)
        .env("HD_UPDATE_NEW", &package.executable_sha256)
        .env("HD_UPDATE_DOCK", if dock == 0 { "0" } else { "1" })
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|error| format!("启动更新安装器失败：{error}"))?;
    if dock != 0 && unsafe { PostMessageW(dock, WM_CLOSE, 0, 0) } == 0 {
        let _ = installer.kill();
        return Err("无法正常退出 Dock，请从托盘退出后重试".into());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn launch(_: &BuildInfo, _: &StagedPackage, _: &str) -> Result<(), String> {
    Err("自动替换安装仅支持 Windows".into())
}
