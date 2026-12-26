use harbor_wallpaper_core::{Error, Store};
use serde_json::{json, Value};
use std::{path::Path, sync::Mutex};

#[cfg(windows)]
use harbor_wallpaper_core::{ApplyOutcome, WallpaperBackend};
#[cfg(windows)]
use harbor_wallpaper_windows::{ComDesktopWallpaper, WindowsWallpaperBackend};

static CHANGE: Mutex<()> = Mutex::new(());

fn store() -> Result<Store, String> {
    let root = harbor_app_preferences::local_app_data_from_env().ok_or("缺少壁纸恢复目录")?;
    Store::open_in(root.join("HarborDesk").join("StudioWallpaperPreview")).map_err(describe)
}

fn describe(error: Error) -> String {
    match error {
        Error::MonitorTopologyChanged => "显示器已变更，接回原屏幕后可以继续恢复".into(),
        Error::CorruptJournal | Error::UnsupportedVersion(_) => "预览恢复记录无法读取，已保留原记录".into(),
        Error::Busy | Error::TransactionPending => "上一次壁纸操作尚未结束，请先还原预览".into(),
        Error::InvalidCandidate => "请选择本地静态图片".into(),
        Error::Conflict(_) | Error::RecoveryPending(_) => "未能还原全部屏幕，已保留恢复记录，请检查原壁纸是否仍可读取".into(),
        other => format!("壁纸操作失败：{other}"),
    }
}

pub(crate) fn status() -> Value {
    match store().and_then(|store| store.pending().map_err(describe)) {
        Ok(Some(info)) => json!({
            "active":true,
            "path":info.candidate.monitors.first().and_then(|monitor| monitor.path.as_deref()),
            "needsRecovery":info.phase != harbor_wallpaper_core::JournalPhase::Applied,
        }),
        Ok(None) => json!({"active":false}),
        Err(error) => json!({"active":false,"error":error}),
    }
}

#[cfg(windows)]
fn backend() -> Result<WindowsWallpaperBackend<ComDesktopWallpaper>, String> {
    WindowsWallpaperBackend::connect().map_err(|error| format!("无法连接 Windows 壁纸服务：{error}"))
}

#[cfg(windows)]
fn finish(store: &Store) -> Result<usize, String> {
    if store.pending().map_err(describe)?.is_none() {
        return Ok(0);
    }
    store.end_preview(&mut backend()?).map_err(describe)
}

#[cfg(not(windows))]
fn finish(_store: &Store) -> Result<usize, String> {
    Ok(0)
}

pub(crate) fn end_preview() -> Result<usize, String> {
    if harbor_app_preferences::trial::active() {
        return Ok(0);
    }
    let _lock = CHANGE.lock().unwrap_or_else(|error| error.into_inner());
    finish(&store()?)
}

pub fn restore_preview_for_shutdown() {
    if let Err(error) = end_preview() {
        harbor_app_preferences::runtime_log::error("wallpaper-preview", error);
    }
}

#[cfg(windows)]
pub(crate) fn preview(path: &str) -> Result<String, String> {
    harbor_app_preferences::trial::require_daily()?;
    let _lock = CHANGE.lock().unwrap_or_else(|error| error.into_inner());
    if crate::live_wallpaper::current_status().active {
        return Err("请先停止动态壁纸，再临时预览静态图片".into());
    }
    if !Path::new(path).is_file() || crate::live_wallpaper::is_live_wallpaper_path(path) {
        return Err("临时预览需要本地静态图片".into());
    }
    let resolved = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    let resolved = resolved.to_string_lossy();
    let image = resolved.trim_start_matches(r"\\?\");
    harbor_wallpaper_core::validate_local_windows_path(image).map_err(|_| "请选择本地静态图片")?;
    let store = store()?;
    finish(&store)?;
    let mut backend = backend()?;
    let mut candidate = backend.snapshot().map_err(|error| format!("无法读取当前壁纸：{error}"))?;
    for monitor in &mut candidate.monitors {
        monitor.path = Some(image.into());
    }
    match store.apply(&mut backend, candidate) {
        Ok(ApplyOutcome::Applied(_)) => Ok("正在临时预览。可随时还原，退出 HarborDock 时自动还原。".into()),
        Ok(ApplyOutcome::Unchanged) => Ok("已经是当前系统壁纸".into()),
        Err(error) => Err(backend.last_refusal().map(|reason| reason.message().to_owned())
            .unwrap_or_else(|| describe(error))),
    }
}

#[cfg(not(windows))]
pub(crate) fn preview(_path: &str) -> Result<String, String> {
    Err("临时预览仅支持 Windows".into())
}

pub(crate) fn set_system(path: &str) -> Result<String, String> {
    harbor_app_preferences::trial::require_daily()?;
    if !Path::new(path).is_file() {
        return Err("壁纸文件不存在".into());
    }
    let _lock = CHANGE.lock().unwrap_or_else(|error| error.into_inner());
    finish(&store()?)?;
    let applied = crate::desktop_tools::apply_wallpaper_file(path)?;
    crate::live_wallpaper::stop_live_wallpaper();
    Ok(applied)
}

pub(crate) fn apply_download(path: &str, auto_apply: bool) -> Option<String> {
    if !auto_apply { return None; }
    let result = if crate::live_wallpaper::is_live_wallpaper_path(path) {
        crate::live_wallpaper::start_live_wallpaper(path, true).map(|_| ())
    } else {
        set_system(path).map(|_| ())
    };
    result.err().map(|error| format!("文件已保存，应用失败：{error}"))
}

pub(crate) fn download_message(title: &str, auto_apply: bool, error: &str) -> String {
    if !error.is_empty() { return format!("《{title}》{error}"); }
    if auto_apply {
        format!("《{title}》已保存在本地并应用")
    } else {
        format!("《{title}》已保存在本地壁纸库")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_file_and_application_are_reported_separately() {
        assert!(apply_download("", false).is_none());
        let failure = apply_download("", true).unwrap();
        assert!(download_message("图片", true, &failure).contains("文件已保存，应用失败"));
        assert!(!download_message("图片", false, "").contains("应用"));
        assert!(download_message("图片", true, "").contains("并应用"));
    }
}
