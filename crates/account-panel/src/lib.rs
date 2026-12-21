//! Native account entry shared by the standalone panel and HarborDock.
use std::{ffi::OsString, path::Path};

#[cfg(windows)]
mod native;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn checked_arguments(args: &[OsString]) -> Result<Vec<String>> {
    let args = args
        .iter()
        .map(|value| {
            value
                .to_str()
                .map(str::to_owned)
                .ok_or("账号参数需要有效 Unicode")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut seen = std::collections::HashSet::new();
    let mut callback = false;
    let mut index = 0;
    while index < args.len() {
        let key = args[index].as_str();
        if !seen.insert(key) {
            return Err(format!("账号参数重复：{key}").into());
        }
        match key {
            "--hidden" | "--recover-corrupt" => index += 1,
            "--storage"
            | "--config"
            | "--write-default-config"
            | "--callback"
            | "--login-callback"
            | "--smoke-report"
            | "--ready-report"
            | "--lifecycle-report" => {
                if index + 1 >= args.len()
                    || args[index + 1].is_empty()
                    || args[index + 1].starts_with("--")
                {
                    return Err(format!("账号参数缺少值：{key}").into());
                }
                if key == "--callback" || key == "--login-callback" {
                    if callback {
                        return Err("一次只转交一个账号回调".into());
                    }
                    callback = true;
                }
                index += 2;
            }
            _ => return Err(format!("未知账号参数：{key}").into()),
        }
    }
    Ok(args)
}

/// Resolve the default account storage directory, honoring D15 custom data root migration.
pub fn default_storage_root() -> Result<std::path::PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .ok_or("LOCALAPPDATA 未设置，使用 --storage 指定账号数据目录")?;
    Ok(harbor_app_preferences::resolve_data_root(&local).join("Account"))
}

/// Read-only OIDC discovery, JWKS, and HTTP Date clock-skew probe against the configured platform.
/// Does not create or mutate any local credentials, tokens, or remote device sessions.
pub fn probe_platform(config_path: Option<&Path>) -> Result<harbor_account_core::PlatformProbe> {
    let config = if let Some(path) = config_path {
        harbor_account_core::config::ConfigStore::open(path)?
            .load()?
            .config
    } else if let Ok(root) = default_storage_root() {
        harbor_account_core::Config::load_from_storage_or_default(&root)?.config
    } else {
        harbor_account_core::Config::harbordock_default()
    };
    let mut api = harbor_account_core::api::Api::new(config)?;
    Ok(api.probe_platform(harbor_account_core::now())?)
}

/// User-visible entry. It reads only this application's own profile.
pub fn run(args: &[OsString]) -> Result<()> {
    let mut args = checked_arguments(args)?;
    if !args.iter().any(|value| value == "--storage") {
        let root = default_storage_root()?;
        args.extend(["--storage".to_owned(), root.to_string_lossy().into_owned()]);
    }
    #[cfg(windows)]
    {
        native::entry(&args)?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        Err("HarborDock account panel requires Windows".into())
    }
}

/// Exercise the real native entry, timer, worker shutdown and profile in a fresh directory.
pub fn self_check(directory: &Path) -> Result<()> {
    if !directory.is_absolute() || directory.exists() {
        return Err("账号检查需要一个全新的绝对目录".into());
    }
    std::fs::create_dir(directory)?;
    let storage = directory.join("data");
    let snapshot = directory.join("snapshot.json");
    let lifecycle = directory.join("lifecycle.json");
    let args = [
        OsString::from("--storage"),
        storage.into_os_string(),
        OsString::from("--hidden"),
        OsString::from("--smoke-report"),
        snapshot.clone().into_os_string(),
        OsString::from("--lifecycle-report"),
        lifecycle.clone().into_os_string(),
    ];
    run(&args)?;
    let state: serde_json::Value = serde_json::from_slice(&std::fs::read(&snapshot)?)?;
    let life: serde_json::Value = serde_json::from_slice(&std::fs::read(&lifecycle)?)?;
    if state["passed"] != true
        || state["window_visible"] != false
        || state["real_hwnd"].as_i64().unwrap_or(0) == 0
        || state["snapshot"]["status"] != "signed-out"
        || life["passed"] != true
        || life["window_destroyed"] != true
        || life["workers_stopped"] != true
        || life["userdata_cleared"] != true
        || life["default_borrow_failures"] != 0
        || life["message_loop_exit"] != 0
    {
        return Err("账号原生检查的窗口、状态或资源回收不符，原回执已保留".into());
    }
    let result = serde_json::json!({
        "passed": true, "kind": "actual_harbordock_account44_native_entry",
        "snapshot": state, "lifecycle": life, "external_platform": "pending"
    });
    std::fs::write(
        directory.join("check.json"),
        serde_json::to_vec_pretty(&result)?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(|value| OsString::from(*value)).collect()
    }
    #[test]
    fn native_entry_arguments_preserve_unicode_and_literal_paths() {
        let values = args(&[
            "--storage",
            "F:\\账户 [44] & data",
            "--hidden",
            "--ready-report",
            "F:\\回执.json",
        ]);
        assert_eq!(
            checked_arguments(&values).unwrap()[1],
            "F:\\账户 [44] & data"
        );
        assert!(checked_arguments(&[]).unwrap().is_empty());
    }
    #[test]
    fn native_entry_rejects_unknown_missing_and_duplicate_values() {
        for values in [
            args(&["--unknown"]),
            args(&["--storage"]),
            args(&["--config", "--hidden"]),
            args(&["--storage", "a", "--storage", "b"]),
            args(&["--hidden", "--hidden"]),
        ] {
            assert!(checked_arguments(&values).is_err());
        }
    }
    #[test]
    fn native_entry_accepts_explicit_callback_and_report_modes() {
        assert!(checked_arguments(&args(&[
            "--login-callback",
            "harbordock://login?code=x&state=y",
            "--config",
            "F:\\account.json",
            "--lifecycle-report",
            "F:\\life.json"
        ]))
        .is_ok());
        assert!(checked_arguments(&args(&["--callback", "a", "--login-callback", "b"])).is_err());
        assert!(checked_arguments(&args(&[
            "--write-default-config",
            "F:\\account.json",
            "--recover-corrupt"
        ]))
        .is_ok());
    }
}
