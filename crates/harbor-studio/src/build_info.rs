use harbor_update_catalog::Version;
use serde::Serialize;
use std::sync::OnceLock;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    pub coexist: bool,
    pub version: &'static str,
    pub release_channel: &'static str,
    pub build_number: String,
    pub executable_path: String,
    pub executable_sha256: Option<String>,
    pub data_directory: String,
}

fn release_fields(version: &str) -> (&'static str, String) {
    let Ok(parsed) = Version::parse(version) else {
        return ("unknown", String::new());
    };
    let channel = if parsed.preview().is_some() {
        "preview"
    } else {
        "stable"
    };
    let number = format!(
        "{}.{}.{}.{}",
        parsed.major(),
        parsed.minor(),
        parsed.patch(),
        parsed.preview().unwrap_or_default()
    );
    (channel, number)
}

pub fn build_info() -> &'static BuildInfo {
    static INFO: OnceLock<BuildInfo> = OnceLock::new();
    INFO.get_or_init(|| {
        let version = crate::app_version();
        let (release_channel, build_number) = release_fields(version);
        let executable = std::env::current_exe().ok();
        BuildInfo {
            coexist: harbor_app_preferences::trial::active(),
            version,
            release_channel,
            build_number,
            executable_path: executable
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            executable_sha256: executable
                .as_deref()
                .and_then(|path| harbor_update_installer::hash_file(path).ok()),
            data_directory: harbor_app_preferences::resolve_data_root_from_env()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
        }
    })
}

#[cfg(windows)]
pub fn verify_running_copy(window: isize) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    if !harbor_app_preferences::trial::matches_window(window) {
        return Err("切换共存试用与日常模式前，请先从托盘退出 HarborDock。".into());
    }
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(window, &mut owner) };
    if owner == std::process::id() {
        return Ok(());
    }
    let running = crate::tray_popup::process_exe_path(owner)
        .ok_or("无法确认正在运行的 HarborDock 位置，请从托盘退出后重试。")?;
    let requested = std::env::current_exe().map_err(|error| error.to_string())?;
    check_copy_paths(&running, &requested)
}

#[cfg(any(windows, test))]
fn check_copy_paths(running: &std::path::Path, requested: &std::path::Path) -> Result<(), String> {
    if running == requested
        || matches!((running.canonicalize(), requested.canonicalize()), (Ok(left), Ok(right)) if left == right)
    {
        return Ok(());
    }
    Err(format!(
        "另一份 HarborDock 正在运行。请先从托盘退出，再启动所选版本。\n\n正在运行：{}\n本次选择：{}",
        running.display(), requested.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_fields_match_windows_version_resources() {
        assert_eq!(
            release_fields("0.7.4-preview.12"),
            ("preview", "0.7.4.12".into())
        );
        assert_eq!(release_fields("0.7.4"), ("stable", "0.7.4.0".into()));
        assert_eq!(release_fields("unknown"), ("unknown", String::new()));
    }

    #[test]
    fn forwarding_refuses_a_different_copy_with_the_same_filename() {
        let installed = std::path::Path::new(r"C:\程序\HarborDock.exe");
        let trial = std::path::Path::new(r"F:\本机 试用\HarborDock.exe");
        assert!(check_copy_paths(installed, installed).is_ok());
        let message = check_copy_paths(installed, trial).unwrap_err();
        assert!(message.contains("本机 试用") && message.contains("程序"));
    }
}
