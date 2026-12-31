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
pub(super) fn requires_bundle(target: &Path) -> bool {
    let Some(versions) = target.parent().and_then(Path::parent) else {
        return false;
    };
    let Some(root) = versions.parent() else {
        return false;
    };
    (versions
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("versions"))
        && root
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("HarborDock"))
        && root
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name.eq_ignore_ascii_case("Programs")))
        || root.join("state.bin").is_file() && root.join("versions").is_dir()
}

#[cfg(windows)]
fn managed_update(
    command: &mut std::process::Command,
    local: &Path,
    target: &Path,
    current: &str,
    version: &str,
    package: &StagedPackage,
) -> Result<(), String> {
    use harbor_update_installer::{hash_bytes, hash_file, safe_directory};
    let root = local.join(r"Programs\HarborDock");
    let versions = root.join("versions");
    let folder = target.parent().ok_or("无法确认正在更新的程序目录")?;
    command.env("HD_UPDATE_MANAGED", "0");
    if !requires_bundle(target) {
        return Ok(());
    }
    if !folder.parent().is_some_and(|parent| {
        parent
            .as_os_str()
            .eq_ignore_ascii_case(versions.as_os_str())
    }) {
        return Err("此安装目录不属于当前数据环境，请用对应用户的安装器启动".into());
    }
    safe_directory(folder)?;
    if !root.join("state.bin").is_file()
        || !target
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("HarborDock.exe"))
        || folder.file_name().and_then(|name| name.to_str()) != Some(current)
        || harbor_update_catalog::Version::parse(version).is_err()
    {
        return Err("安装目录与正在运行的版本不一致，请核对已安装的活动版本".into());
    }
    let archive = package
        .archive
        .as_ref()
        .filter(|_| package.managed)
        .ok_or("安装版需要完整的 Windows ZIP，请重新检查更新")?;
    if hash_file(archive)? != package.package_sha256 {
        return Err("已下载的安装包已变化，请重新下载".into());
    }
    for (path, bytes, key) in [
        (
            "tools/user-install/HarborDock-UserInstall.ps1",
            include_bytes!("../../../../tools/user-install/HarborDock-UserInstall.ps1").as_slice(),
            "HD_UPDATE_TOOL_HASH",
        ),
        (
            "tools/verify-portable.ps1",
            include_bytes!("../../../../tools/verify-portable.ps1").as_slice(),
            "HD_UPDATE_VERIFIER_HASH",
        ),
    ] {
        let expected = hash_bytes(bytes);
        if hash_file(&folder.join(path)).ok().as_deref() != Some(expected.as_str()) {
            return Err("当前版本的安装工具不完整，请用原版 ZIP 修复后再更新".into());
        }
        command.env(key, expected);
    }
    let mut probe = std::process::Command::new(command.get_program());
    use std::os::windows::process::CommandExt;
    let status = probe
        .env_remove("PSModulePath")
        .env("LOCALAPPDATA", local)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(folder.join("tools/user-install/HarborDock-UserInstall.ps1"))
        .arg("Status")
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|error| format!("无法核对安装状态：{error}"))?;
    if !status.status.success()
        || !serde_json::from_slice::<serde_json::Value>(&status.stdout)
            .is_ok_and(|state| state["ActiveVersion"] == current)
    {
        return Err("无法确认活动版本，请先用安装器核对 Status，再从当前活动版本更新".into());
    }
    command.env("HD_UPDATE_MANAGED", "1");
    Ok(())
}

#[cfg(windows)]
pub(crate) fn signal_ready() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    let Ok(ticket) = std::env::var("HD_UPDATE_READY") else { return };
    if ticket.len() != 32 || !ticket.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return;
    }
    let name: Vec<_> = format!("Local\\HarborDock.Update.{ticket}\0").encode_utf16().collect();
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if event != 0 {
            SetEvent(event);
            CloseHandle(event);
        }
    }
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
    let system = std::env::var_os("SystemRoot").ok_or("找不到 Windows 系统目录")?;
    let mut command = std::process::Command::new(
        Path::new(&system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    let local = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute()).ok_or("未找到本地数据目录")?;
    managed_update(
        &mut command,
        &local,
        &target,
        build.version,
        version,
        package,
    )?;
    if !package.managed && super::rollback::options(build.version).contains(&version) {
        let mut startup = harbor_app_preferences::registry::WindowsStartup::production();
        harbor_app_preferences::startup::prepare_legacy_startup(&target, &mut startup)
            .map_err(|error| format!("无法为旧版核对登录启动项：{error}"))?;
    }
    let mut installer = harbor_app_preferences::trial::inherit(&mut command)
        .env_remove("PSModulePath")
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
        .env("HD_UPDATE_CURRENT", build.version)
        .env("HD_UPDATE_VERSION", version)
        .env("HD_UPDATE_ARCHIVE", package.archive.as_deref().unwrap_or(Path::new("")))
        .env("HD_UPDATE_ARCHIVE_HASH", &package.package_sha256)
        .env_remove("HD_UPDATE_READY")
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn managed_locations_never_fall_back_to_portable_replacement() {
        let local = std::env::temp_dir().join(harbor_update_installer::nonce());
        let root = local.join(r"Programs\HarborDock");
        let target = root.join(r"versions\1.0.0-preview.1\HarborDock.exe");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        assert!(requires_bundle(&target));
        assert!(requires_bundle(Path::new(
            r"C:\User\PROGRAMS\harbordock\VERSIONS\1.0.0\HarborDock.exe"
        )));
        let portable = local.join(r"trial\bin\HarborDock.exe");
        assert!(!requires_bundle(&portable));
        let archive = local.join("bundle.zip");
        fs::write(&archive, b"bundle").unwrap();
        let mut package = StagedPackage {
            executable: local.join("ready.exe"),
            executable_sha256: String::new(),
            archive: Some(archive.clone()),
            managed: true,
            package_sha256: harbor_update_installer::hash_file(&archive).unwrap(),
        };
        let check = |path: &Path, package: &StagedPackage| {
            let mut command = Command::new("unused");
            managed_update(
                &mut command,
                &local,
                path,
                "1.0.0-preview.1",
                "1.0.0",
                package,
            )
        };
        check(&portable, &package).unwrap();
        assert!(check(&target, &package).unwrap_err().contains("安装目录"));
        fs::write(root.join("state.bin"), b"isolated").unwrap();
        assert!(check(&target, &package).unwrap_err().contains("安装工具"));
        fs::write(&archive, b"changed").unwrap();
        assert!(check(&target, &package).unwrap_err().contains("已变化"));
        package.archive = None;
        assert!(check(&target, &package).unwrap_err().contains("ZIP"));
        fs::remove_file(root.join("state.bin")).unwrap();
        fs::remove_file(archive).unwrap();
        for path in target
            .parent()
            .unwrap()
            .ancestors()
            .take_while(|path| path.starts_with(&local))
        {
            fs::remove_dir(path).unwrap();
        }
    }
}
