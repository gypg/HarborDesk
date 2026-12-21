//! Dock-lifetime reminder owner and validated compatibility exports.
use std::{fs, io::Write, path::{Path, PathBuf}};

pub fn background() -> Result<harbor_task_series::reminders::Background, String> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        .filter(|p| p.is_absolute()).ok_or("找不到选定的本地应用配置目录")?;
    Ok(harbor_task_series::reminders::Background::start(
        harbor_app_preferences::resolve_data_root(&local).join("Todo"),
    ))
}

#[cfg(windows)]
pub fn update_session(current_version: &str) -> Result<harbor_update_panel::session::HostSession, String> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("找不到选定的本地应用配置目录")?;
    harbor_update_panel::session::HostSession::start(current_version, local)
}

pub fn check_store(directory: &Path) -> Result<usize, String> {
    if !directory.is_absolute() { return Err("待办检查需要绝对配置目录".into()); }
    let store = harbor_todo_core::Store::open(directory).map_err(|e| e.to_string())?;
    let active = store.list(harbor_todo_core::Query::All).map_err(|e| e.to_string())?;
    let deleted = store.list(harbor_todo_core::Query::Deleted).map_err(|e| e.to_string())?;
    Ok(active.len() + deleted.len())
}

pub fn export_legacy(directory: &Path, destination: &Path) -> Result<(), String> {
    if !directory.is_absolute() || !destination.is_absolute() || destination.starts_with(directory)
        || !destination.parent().is_some_and(Path::is_dir) {
        return Err("兼容快照需要配置外的新绝对文件".into());
    }
    let source = directory.join(harbor_todo_core::STORE_FILE_NAME);
    let before = fs::read(&source).map_err(|e| e.to_string())?;
    let store = harbor_todo_core::Store::open(directory).map_err(|e| e.to_string())?;
    let bytes = store.legacy_snapshot().map_err(|e| e.to_string())?;
    if fs::read(&source).map_err(|e| e.to_string())? != before {
        return Err("待办在导出期间发生变化".into());
    }
    let mut file = fs::OpenOptions::new().create_new(true).write(true).open(destination).map_err(|e| e.to_string())?;
    file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
    if fs::read(&source).map_err(|e| e.to_string())? != before {
        return Err("待办在快照完成时发生变化".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("harbor-reminder-cli-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap(); root
    }
    #[test]
    fn missing_store_check_does_not_create_profile() {
        let root = root().join("missing"); assert_eq!(check_store(&root).unwrap(), 0); assert!(!root.exists());
    }
    #[test]
    fn legacy_export_preserves_source_and_refuses_existing_destination() {
        let root = root(); let profile = root.join("profile"); fs::create_dir(&profile).unwrap();
        let source = profile.join(harbor_todo_core::STORE_FILE_NAME);
        let original = br#"{"version":3,"tasks":[],"deliveries":[]}"#;
        fs::write(&source, original).unwrap(); let destination = root.join("legacy.json");
        export_legacy(&profile, &destination).unwrap();
        assert_eq!(fs::read(&source).unwrap(), original);
        let exported: serde_json::Value = serde_json::from_slice(&fs::read(&destination).unwrap()).unwrap();
        assert_eq!(exported["version"], 1); assert_eq!(exported["tasks"], serde_json::json!([]));
        let saved = fs::read(&destination).unwrap(); assert!(export_legacy(&profile, &destination).is_err());
        assert_eq!(fs::read(&destination).unwrap(), saved); assert_eq!(fs::read(&source).unwrap(), original);
    }
    #[test]
    fn invalid_store_and_inside_export_are_rejected_without_source_writes() {
        let root = root(); let source = root.join(harbor_todo_core::STORE_FILE_NAME);
        let original = br#"{"version":2,"tasks":[]}"#; fs::write(&source, original).unwrap();
        assert!(check_store(&root).is_err()); assert!(export_legacy(&root, &root.join("bad.json")).is_err());
        assert_eq!(fs::read(&source).unwrap(), original); assert!(!root.join("bad.json").exists());
    }
}
