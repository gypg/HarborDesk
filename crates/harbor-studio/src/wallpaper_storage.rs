use harbor_app_preferences::resolve_data_root_from_env;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static WALLPAPER_LIBRARY_REVISION: AtomicU64 = AtomicU64::new(1);

pub fn wallpaper_library_revision() -> u64 {
    WALLPAPER_LIBRARY_REVISION.load(Ordering::Acquire)
}

pub fn bump_wallpaper_library_revision() -> u64 {
    WALLPAPER_LIBRARY_REVISION.fetch_add(1, Ordering::AcqRel) + 1
}

pub fn is_supported_wallpaper_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif" | "mp4" | "webm" | "mkv" | "mov" | "m4v"
    )
}

pub fn is_supported_wallpaper_path(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    is_supported_wallpaper_ext(ext)
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WallpaperLibraryScanStatus {
    pub scanned_at: u64,
    pub storage_dir: String,
    pub scanned_roots: Vec<String>,
    pub total_count: usize,
    pub live_count: usize,
    pub static_count: usize,
    pub removed_stale_imported: usize,
    pub stale_part_files: usize,
}

fn scan_status_state() -> &'static Mutex<WallpaperLibraryScanStatus> {
    static ST: OnceLock<Mutex<WallpaperLibraryScanStatus>> = OnceLock::new();
    ST.get_or_init(|| Mutex::new(WallpaperLibraryScanStatus::default()))
}

pub fn current_scan_status() -> WallpaperLibraryScanStatus {
    scan_status_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WallpaperStorageConfig {
    #[serde(default)]
    pub storage_dir: String,
    #[serde(default)]
    pub manifest_url: String,
    #[serde(default)]
    pub playback_engine: String,
    #[serde(default)]
    pub mpv_path: String,
    #[serde(default)]
    pub home_carousel_paths: Vec<String>,
}

pub const HOME_CAROUSEL_DEFAULT_COUNT: usize = 6;
pub const HOME_CAROUSEL_MAX_COUNT: usize = 8;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MpvInstallStatus {
    pub active: bool,
    pub stage: String,
    pub message: String,
    pub version: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub connections: u8,
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WallpaperStorageInfo {
    pub path: String,
    pub is_custom: bool,
    pub drive_letter: String,
    pub is_system_drive: bool,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub manifest_url: String,
    pub playback_engine: String,
    pub mpv_available: bool,
    pub mpv_path: String,
    pub mpv_is_custom: bool,
    pub mpv_install: MpvInstallStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudCatalogItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub resolution: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub thumbnail_url: String,
    #[serde(default)]
    pub preview_url: String,
    #[serde(default)]
    pub media_url: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub downloaded: bool,
    #[serde(default)]
    pub local_path: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudDownloadStatus {
    pub active: bool,
    pub item_id: String,
    pub title: String,
    pub status: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub target_path: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudCatalogSnapshot {
    pub manifest_url: String,
    pub items: Vec<CloudCatalogItem>,
    pub download: CloudDownloadStatus,
}

fn download_state() -> &'static Mutex<CloudDownloadStatus> {
    static ST: OnceLock<Mutex<CloudDownloadStatus>> = OnceLock::new();
    ST.get_or_init(|| {
        Mutex::new(CloudDownloadStatus {
            status: "idle".to_string(),
            ..Default::default()
        })
    })
}

struct MpvInstallRuntime {
    status: MpvInstallStatus,
    control: Option<Arc<crate::wallpaper_downloader::DownloadControl>>,
}

fn mpv_install_state() -> &'static Mutex<MpvInstallRuntime> {
    static ST: OnceLock<Mutex<MpvInstallRuntime>> = OnceLock::new();
    ST.get_or_init(|| {
        Mutex::new(MpvInstallRuntime {
            status: MpvInstallStatus {
                stage: "idle".to_string(),
                ..Default::default()
            },
            control: None,
        })
    })
}

pub fn current_mpv_install_status() -> MpvInstallStatus {
    mpv_install_state()
        .lock()
        .map(|g| g.status.clone())
        .unwrap_or_default()
}

pub fn clear_custom_mpv_path() -> Result<WallpaperStorageInfo, String> {
    set_mpv_path("")
}

const FALLBACK_MPV_VERSION: &str = "20261210";
const FALLBACK_MPV_ASSET_NAME: &str = "mpv-x86_64-20261210-git-afd386480c.7z";
const FALLBACK_MPV_DOWNLOAD_URL: &str = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-x86_64-20261210-git-afd386480c.7z";
const FALLBACK_MPV_SIZE_BYTES: u64 = 34_578_079;

/// Selects the portable x86_64 `.7z` asset from a shinchiro/mpv-winbuild-cmake GitHub release.
pub(crate) fn parse_shinchiro_mpv_asset(
    release_json: &str,
) -> Result<(String, String, String, u64), String> {
    let val: Value =
        serde_json::from_str(release_json).map_err(|e| format!("解析官方 mpv 发布信息失败：{e}"))?;
    let tag = val
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let assets = val
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "官方 mpv 发布页缺少下载资源列表".to_string())?;

    let mut fallback: Option<(String, String, u64)> = None;
    for asset in assets {
        let name = asset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let url = asset
            .get("browser_download_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);
        let low = name.to_ascii_lowercase();
        if !(low.starts_with("mpv-x86_64-") && (low.ends_with(".7z") || low.ends_with(".zip"))) {
            continue;
        }
        if low.contains("dev") || low.contains("debug") || low.contains("pdb") {
            continue;
        }
        if !url.starts_with("https://") {
            continue;
        }
        if !low.contains("-v3-") {
            return Ok((tag, name.to_string(), url.to_string(), size));
        }
        if fallback.is_none() {
            fallback = Some((name.to_string(), url.to_string(), size));
        }
    }
    if let Some((name, url, size)) = fallback {
        return Ok((tag, name, url, size));
    }
    Err("未在官方发布列表找到兼容的 Windows x64 mpv 安装包".into())
}

/// Fallback HTML parser for `github.com/shinchiro/mpv-winbuild-cmake/releases/expanded_assets/<tag>`
/// when `api.github.com` is rate-limited (HTTP 403) on shared proxy IPs.
pub(crate) fn parse_shinchiro_mpv_html_assets(
    html: &str,
    tag_hint: &str,
) -> Result<(String, String, String, u64), String> {
    let mut fallback: Option<(String, String)> = None;
    let mut cursor = html;
    while let Some(pos) = cursor.find("href=\"") {
        let rest = &cursor[pos + 6..];
        let Some(end) = rest.find('"') else {
            break;
        };
        let href = &rest[..end];
        cursor = &rest[end + 1..];
        if !href.contains("/releases/download/") {
            continue;
        }
        let name = href.rsplit('/').next().unwrap_or("");
        let low = name.to_ascii_lowercase();
        if !(low.starts_with("mpv-x86_64-") && (low.ends_with(".7z") || low.ends_with(".zip"))) {
            continue;
        }
        if low.contains("dev") || low.contains("debug") || low.contains("pdb") {
            continue;
        }
        let full_url = if href.starts_with("https://") {
            href.to_string()
        } else if href.starts_with('/') {
            format!("https://github.com{href}")
        } else {
            continue;
        };
        let ver = href
            .split("/releases/download/")
            .nth(1)
            .and_then(|s| s.split('/').next())
            .filter(|s| !s.is_empty())
            .unwrap_or(tag_hint)
            .to_string();
        if !low.contains("-v3-") {
            return Ok((ver, name.to_string(), full_url, 0));
        }
        if fallback.is_none() {
            fallback = Some((ver, full_url));
        }
    }
    if let Some((ver, full_url)) = fallback {
        let name = full_url.rsplit('/').next().unwrap_or("mpv-x86_64.7z").to_string();
        return Ok((ver, name, full_url, 0));
    }
    Err("未在发布页 HTML 中找到兼容的 Windows x64 mpv 安装包".into())
}

#[cfg(windows)]
fn resolve_shinchiro_mpv_release() -> (String, String, String, u64) {
    let api_url = "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest";
    if let Ok(raw) = win_net::http_get_text_with_timeout(
        api_url,
        Some("https://github.com/"),
        2 * 1024 * 1024,
        8000,
        12000,
    ) {
        if let Ok(found) = parse_shinchiro_mpv_asset(&raw) {
            return found;
        }
    }
    // Level-2 fallback: parse public GitHub release HTML (avoids api.github.com 60/hr IP rate limit)
    if let Ok(latest_html) = win_net::http_get_text_with_timeout(
        "https://github.com/shinchiro/mpv-winbuild-cmake/releases/latest",
        Some("https://github.com/"),
        2 * 1024 * 1024,
        8000,
        12000,
    ) {
        if let Ok(found) = parse_shinchiro_mpv_html_assets(&latest_html, "") {
            return found;
        }
        if let Some(pos) = latest_html.find("/shinchiro/mpv-winbuild-cmake/releases/expanded_assets/") {
            let rest = &latest_html[pos..];
            if let Some(end) = rest.find(|c: char| c == '"' || c == '\'' || c.is_whitespace()) {
                let exp_path = &rest[..end];
                let tag = exp_path.rsplit('/').next().unwrap_or("");
                let exp_url = format!("https://github.com{exp_path}");
                if let Ok(exp_html) = win_net::http_get_text_with_timeout(
                    &exp_url,
                    Some("https://github.com/"),
                    2 * 1024 * 1024,
                    8000,
                    12000,
                ) {
                    if let Ok(found) = parse_shinchiro_mpv_html_assets(&exp_html, tag) {
                        return found;
                    }
                }
            }
        }
    }
    // Level-3 fallback: pinned verified official release asset
    (
        FALLBACK_MPV_VERSION.to_string(),
        FALLBACK_MPV_ASSET_NAME.to_string(),
        FALLBACK_MPV_DOWNLOAD_URL.to_string(),
        FALLBACK_MPV_SIZE_BYTES,
    )
}

#[cfg(windows)]
fn managed_mpv_runtime_dir() -> Result<PathBuf, String> {
    let root = resolve_data_root_from_env().ok_or_else(|| "无法解析 HarborDock 数据目录".to_string())?;
    let dir = root.join("wallpaper-runtime");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建解码组件目录失败：{e}"))?;
    Ok(dir)
}

#[cfg(windows)]
fn system_tar_supports_7z() -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(out) = std::process::Command::new("tar.exe")
        .arg("--version")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let txt = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    txt.contains("liblzma")
}

#[cfg(windows)]
fn find_local_7z_extractor(runtime_dir: &Path) -> Option<PathBuf> {
    let mut cands = vec![
        runtime_dir.join("7zr.exe"),
        PathBuf::from(r"C:\Program Files\7-Zip\7z.exe"),
        PathBuf::from(r"C:\Program Files (x86)\7-Zip\7z.exe"),
    ];
    if let Ok(path_env) = std::env::var("PATH") {
        for seg in path_env.split(';') {
            let base = PathBuf::from(seg.trim());
            for bin in ["7z.exe", "7za.exe", "7zr.exe"] {
                cands.push(base.join(bin));
            }
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

#[cfg(windows)]
fn find_file_recursive(root: &Path, target_lower: &str, depth: u8) -> Option<PathBuf> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return None;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if name == target_lower {
                return Some(p);
            }
        } else if p.is_dir() && depth < 4 {
            if let Some(found) = find_file_recursive(&p, target_lower, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

#[cfg(windows)]
fn extract_mpv_archive(
    archive_path: &Path,
    extract_dir: &Path,
    runtime_dir: &Path,
    ctrl: &crate::wallpaper_downloader::DownloadControl,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let _ = std::fs::remove_dir_all(extract_dir);
    std::fs::create_dir_all(extract_dir).map_err(|e| format!("创建临时解压目录失败：{e}"))?;

    let is_zip = archive_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("zip"))
        .unwrap_or(false);

    if is_zip || system_tar_supports_7z() {
        let status = std::process::Command::new("tar.exe")
            .args(["-xf"])
            .arg(archive_path)
            .args(["-C"])
            .arg(extract_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        if let Ok(st) = status {
            if st.success() && find_file_recursive(extract_dir, "mpv.exe", 0).is_some() {
                return Ok(());
            }
        }
    }

    let extractor = match find_local_7z_extractor(runtime_dir) {
        Some(exe) => exe,
        None => {
            let helper_dest = runtime_dir.join("_7zr_tmp.exe");
            match crate::wallpaper_downloader::download_file_accelerated(
                "https://www.7-zip.org/a/7zr.exe",
                Some("https://www.7-zip.org/"),
                &helper_dest,
                ctrl,
                |_| {},
            )? {
                crate::wallpaper_downloader::DownloadOutcome::Completed(saved) => saved,
                crate::wallpaper_downloader::DownloadOutcome::Canceled => {
                    return Err("已取消安装".into());
                }
                crate::wallpaper_downloader::DownloadOutcome::Paused { .. } => {
                    return Err("安装已暂停".into());
                }
            }
        }
    };

    let out_arg = format!("-o{}", extract_dir.to_string_lossy());
    let output = std::process::Command::new(&extractor)
        .arg("x")
        .arg("-y")
        .arg(archive_path)
        .arg(&out_arg)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("调用解压组件失败：{e}"))?;

    let tmp_helper = runtime_dir.join("_7zr_tmp.exe");
    if tmp_helper.is_file() {
        let _ = std::fs::remove_file(&tmp_helper);
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("解压官方 mpv 安装包失败：{}", stderr.trim()));
    }
    Ok(())
}

pub fn cancel_mpv_runtime_install() -> MpvInstallStatus {
    let snap = if let Ok(mut rt) = mpv_install_state().lock() {
        if let Some(ctrl) = rt.control.as_ref() {
            ctrl.canceled.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        rt.status.active = false;
        rt.status.stage = "canceled".to_string();
        rt.status.message = "已取消安装 mpv 硬解组件".to_string();
        rt.status.speed_bytes_per_sec = 0;
        rt.status.error.clear();
        rt.status.clone()
    } else {
        MpvInstallStatus::default()
    };
    crate::notify_studio_state_changed();
    snap
}

pub fn start_mpv_runtime_install() -> Result<MpvInstallStatus, String> {
    let ctrl = crate::wallpaper_downloader::DownloadControl::new();
    {
        let mut rt = mpv_install_state()
            .lock()
            .map_err(|_| "组件安装状态锁异常".to_string())?;
        if rt.status.active {
            return Ok(rt.status.clone());
        }
        rt.control = Some(ctrl.clone());
        rt.status = MpvInstallStatus {
            active: true,
            stage: "resolving".to_string(),
            message: "正在查询官方 mpv 最新版本...".to_string(),
            version: String::new(),
            received_bytes: 0,
            total_bytes: 0,
            speed_bytes_per_sec: 0,
            connections: 0,
            error: String::new(),
        };
    }
    crate::notify_studio_state_changed();

    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("harbor-mpv-runtime-install".into())
            .spawn(move || {
                let update_err = |msg: String| {
                    if !msg.contains("取消") && !msg.contains("暂停") {
                        harbor_app_preferences::runtime_log::error(
                            "wallpaper-live",
                            format!("mpv 解码组件安装失败：{msg}"),
                        );
                    }
                    if let Ok(mut rt) = mpv_install_state().lock() {
                        rt.control = None;
                        rt.status.active = false;
                        rt.status.stage = if msg.contains("取消") {
                            "canceled".to_string()
                        } else {
                            "error".to_string()
                        };
                        rt.status.speed_bytes_per_sec = 0;
                        rt.status.message = msg.clone();
                        rt.status.error = if rt.status.stage == "error" {
                            msg
                        } else {
                            String::new()
                        };
                    }
                    crate::notify_studio_state_changed();
                };

                let runtime_dir = match managed_mpv_runtime_dir() {
                    Ok(d) => d,
                    Err(e) => return update_err(e),
                };
                if ctrl.is_canceled() {
                    return update_err("已取消安装 mpv 硬解组件".into());
                }

                let (version, asset_name, download_url, asset_size) =
                    resolve_shinchiro_mpv_release();
                if ctrl.is_canceled() {
                    return update_err("已取消安装 mpv 硬解组件".into());
                }

                if let Ok(mut rt) = mpv_install_state().lock() {
                    rt.status.stage = "downloading".to_string();
                    rt.status.version = version.clone();
                    rt.status.total_bytes = asset_size;
                    rt.status.message = format!(
                        "正在多线程下载官方 mpv 硬解组件（{}）...",
                        if version.is_empty() { "最新版" } else { &version }
                    );
                }
                crate::notify_studio_state_changed();

                let dl_dir = runtime_dir.join("_downloads");
                let _ = std::fs::create_dir_all(&dl_dir);
                let archive_dest = dl_dir.join(sanitize_segment(&asset_name, "mpv-x86_64.7z"));
                let mut last_notify = std::time::Instant::now();
                let dl_res = crate::wallpaper_downloader::download_file_accelerated(
                    &download_url,
                    Some("https://github.com/"),
                    &archive_dest,
                    &ctrl,
                    |prog| {
                        if let Ok(mut rt) = mpv_install_state().lock() {
                            rt.status.received_bytes = prog.received_bytes;
                            if prog.total_bytes > 0 {
                                rt.status.total_bytes = prog.total_bytes;
                            }
                            rt.status.speed_bytes_per_sec = prog.speed_bytes_per_sec;
                            rt.status.connections = prog.connections;
                        }
                        if last_notify.elapsed() >= std::time::Duration::from_millis(220) {
                            last_notify = std::time::Instant::now();
                            crate::notify_studio_state_changed();
                        }
                    },
                );

                let saved_archive = match dl_res {
                    Ok(crate::wallpaper_downloader::DownloadOutcome::Completed(p)) => p,
                    Ok(crate::wallpaper_downloader::DownloadOutcome::Canceled) => {
                        crate::wallpaper_downloader::cleanup_partial_files(&archive_dest);
                        return update_err("已取消安装 mpv 硬解组件".into());
                    }
                    Ok(crate::wallpaper_downloader::DownloadOutcome::Paused { .. }) => {
                        return update_err("安装已暂停".into());
                    }
                    Err(e) => return update_err(format!("下载官方 mpv 硬解组件失败：{e}")),
                };

                if let Ok(mut rt) = mpv_install_state().lock() {
                    rt.status.stage = "extracting".to_string();
                    rt.status.speed_bytes_per_sec = 0;
                    rt.status.message = "正在自动解压并配置硬解组件...".to_string();
                }
                crate::notify_studio_state_changed();

                let extract_dir = runtime_dir.join("_extract_tmp");
                if let Err(e) = extract_mpv_archive(&saved_archive, &extract_dir, &runtime_dir, &ctrl) {
                    let _ = std::fs::remove_dir_all(&extract_dir);
                    return update_err(e);
                }

                let Some(found_mpv) = find_file_recursive(&extract_dir, "mpv.exe", 0) else {
                    let _ = std::fs::remove_dir_all(&extract_dir);
                    return update_err("安装包中未找到 mpv.exe，请重试".into());
                };
                let found_len = std::fs::metadata(&found_mpv).map(|m| m.len()).unwrap_or(0);
                if found_len < 1024 * 1024 {
                    let _ = std::fs::remove_dir_all(&extract_dir);
                    return update_err("解压出的 mpv.exe 文件异常，请重试".into());
                }

                let final_mpv = runtime_dir.join("mpv.exe");
                let cur_live = crate::live_wallpaper::current_status();
                let was_mpv_running = cur_live.active && cur_live.engine == "mpv";
                if was_mpv_running {
                    let _ = crate::live_wallpaper::stop_live_wallpaper();
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }

                if let Some(src_dir) = found_mpv.parent() {
                    if let Ok(rd) = std::fs::read_dir(src_dir) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            if !p.is_file() {
                                continue;
                            }
                            let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                                continue;
                            };
                            let low = fname.to_ascii_lowercase();
                            if low == "mpv.exe" || low.ends_with(".dll") {
                                let dst = runtime_dir.join(fname);
                                let _ = std::fs::remove_file(&dst);
                                if std::fs::rename(&p, &dst).is_err() {
                                    let _ = std::fs::copy(&p, &dst);
                                }
                            }
                        }
                    }
                }

                let _ = std::fs::remove_dir_all(&extract_dir);
                let _ = std::fs::remove_file(&saved_archive);
                let _ = std::fs::remove_dir_all(&dl_dir);

                if !final_mpv.is_file() {
                    return update_err("写入 mpv.exe 失败（可能被其他程序占用）".into());
                }

                // Clear stale custom path so discover_mpv_exe uses the freshly installed runtime.
                let mut cfg = load_config();
                cfg.mpv_path.clear();
                let _ = save_config(&cfg);

                if cur_live.active
                    && !cur_live.path.is_empty()
                    && normalize_playback_engine(&cfg.playback_engine) != "webview2"
                {
                    let _ = crate::live_wallpaper::stop_live_wallpaper();
                    let _ = crate::live_wallpaper::start_live_wallpaper(&cur_live.path, cur_live.muted);
                }

                if let Ok(mut rt) = mpv_install_state().lock() {
                    rt.control = None;
                    rt.status.active = false;
                    rt.status.stage = "done".to_string();
                    rt.status.speed_bytes_per_sec = 0;
                    if rt.status.total_bytes > 0 {
                        rt.status.received_bytes = rt.status.total_bytes;
                    } else {
                        rt.status.received_bytes = found_len;
                        rt.status.total_bytes = found_len;
                    }
                    rt.status.error.clear();
                    rt.status.message = if version.is_empty() {
                        "官方 mpv 硬解组件已安装就绪".to_string()
                    } else {
                        format!("官方 mpv 硬解组件（{version}）已安装就绪")
                    };
                }
                crate::notify_studio_state_changed();
            })
            .map_err(|e| format!("启动硬解组件安装线程失败：{e}"))?;
    }

    Ok(current_mpv_install_status())
}

fn config_file_path() -> Option<PathBuf> {
    resolve_data_root_from_env().map(|r| r.join("Wallpaper").join("storage_config.json"))
}

pub fn load_config() -> WallpaperStorageConfig {
    let Some(path) = config_file_path() else {
        return WallpaperStorageConfig::default();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<WallpaperStorageConfig>(&s).ok())
        .unwrap_or_default()
}

pub fn save_config(cfg: &WallpaperStorageConfig) -> Result<(), String> {
    let Some(path) = config_file_path() else {
        return Err("无法解析 HarborDock 配置目录".into());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
    }
    let text = serde_json::to_string_pretty(cfg).map_err(|e| format!("序列化配置失败：{e}"))?;
    std::fs::write(path, text).map_err(|e| format!("写入壁纸存储配置失败：{e}"))
}

fn normalize_wallpaper_path_str(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    abs.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string()
}

pub(crate) fn sanitize_home_carousel_paths(raw: &[String]) -> (Vec<String>, bool) {
    let mut out = Vec::with_capacity(raw.len().min(HOME_CAROUSEL_MAX_COUNT));
    let mut seen = HashSet::new();
    let mut changed = false;
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            changed = true;
            continue;
        }
        let path = Path::new(trimmed);
        if !is_supported_wallpaper_path(path) {
            changed = true;
            continue;
        }
        let cleaned = normalize_wallpaper_path_str(path);
        let key = cleaned.to_ascii_lowercase();
        if !seen.insert(key) {
            changed = true;
            continue;
        }
        if out.len() >= HOME_CAROUSEL_MAX_COUNT {
            changed = true;
            continue;
        }
        if cleaned != trimmed {
            changed = true;
        }
        out.push(cleaned);
    }
    if out.len() != raw.len() {
        changed = true;
    }
    (out, changed)
}

pub fn load_home_carousel_paths() -> Vec<String> {
    let mut cfg = load_config();
    let (cleaned, changed) = sanitize_home_carousel_paths(&cfg.home_carousel_paths);
    if changed {
        cfg.home_carousel_paths = cleaned.clone();
        let _ = save_config(&cfg);
    }
    cleaned
}

pub fn toggle_home_carousel_wallpaper(raw_path: &str) -> Result<(bool, Vec<String>), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("壁纸路径不能为空".into());
    }
    let path = Path::new(trimmed);
    if !is_supported_wallpaper_path(path) {
        return Err("所选壁纸文件不存在或格式不受支持".into());
    }
    let cleaned = normalize_wallpaper_path_str(path);
    let key = cleaned.to_ascii_lowercase();

    let mut cfg = load_config();
    let (mut list, _) = sanitize_home_carousel_paths(&cfg.home_carousel_paths);
    if let Some(pos) = list.iter().position(|item| item.to_ascii_lowercase() == key) {
        list.remove(pos);
        cfg.home_carousel_paths = list.clone();
        save_config(&cfg)?;
        bump_wallpaper_library_revision();
        crate::notify_studio_state_changed();
        return Ok((false, list));
    }
    if list.len() >= HOME_CAROUSEL_MAX_COUNT {
        return Err(format!(
            "首页轮播最多自选 {HOME_CAROUSEL_MAX_COUNT} 张，请先取消一张再添加"
        ));
    }
    list.push(cleaned);
    cfg.home_carousel_paths = list.clone();
    save_config(&cfg)?;
    bump_wallpaper_library_revision();
    crate::notify_studio_state_changed();
    Ok((true, list))
}

pub fn clear_home_carousel_wallpapers() -> Result<Vec<String>, String> {
    let mut cfg = load_config();
    if !cfg.home_carousel_paths.is_empty() {
        cfg.home_carousel_paths.clear();
        save_config(&cfg)?;
    }
    bump_wallpaper_library_revision();
    crate::notify_studio_state_changed();
    Ok(Vec::new())
}

pub fn move_home_carousel_wallpaper(raw_path: &str, delta: i32) -> Result<Vec<String>, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("壁纸路径不能为空".into());
    }
    let cleaned = normalize_wallpaper_path_str(Path::new(trimmed));
    let key = cleaned.to_ascii_lowercase();
    let mut cfg = load_config();
    let (mut list, _) = sanitize_home_carousel_paths(&cfg.home_carousel_paths);
    let Some(pos) = list.iter().position(|item| item.to_ascii_lowercase() == key) else {
        return Err("该壁纸尚未加入首页自选列表".into());
    };
    let target = if delta < 0 {
        pos.saturating_sub((-delta) as usize)
    } else {
        (pos + delta as usize).min(list.len().saturating_sub(1))
    };
    if target != pos {
        let item = list.remove(pos);
        list.insert(target, item);
        cfg.home_carousel_paths = list.clone();
        save_config(&cfg)?;
        bump_wallpaper_library_revision();
        crate::notify_studio_state_changed();
    }
    Ok(list)
}

pub fn set_storage_dir(dir: &str) -> Result<WallpaperStorageInfo, String> {
    let clean = dir.trim();
    if clean.is_empty() {
        return Err("目录路径不能为空".into());
    }
    let p = PathBuf::from(clean);
    if !p.is_absolute() {
        return Err("请选择绝对路径目录".into());
    }
    std::fs::create_dir_all(&p).map_err(|e| format!("目标目录不可写或无法创建：{e}"))?;
    let mut cfg = load_config();
    cfg.storage_dir = p.to_string_lossy().to_string();
    save_config(&cfg)?;
    let _ = scan_wallpaper_library_now();
    Ok(storage_info())
}

pub fn normalize_playback_engine(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mpv" => "mpv",
        "webview2" | "webview" | "compat" => "webview2",
        _ => "auto",
    }
}

pub fn current_playback_engine() -> &'static str {
    let cfg = load_config();
    normalize_playback_engine(&cfg.playback_engine)
}

pub fn set_playback_engine(engine: &str) -> Result<WallpaperStorageInfo, String> {
    let clean = normalize_playback_engine(engine);
    let mut cfg = load_config();
    cfg.playback_engine = clean.to_string();
    save_config(&cfg)?;
    Ok(storage_info())
}

pub fn set_mpv_path(path: &str) -> Result<WallpaperStorageInfo, String> {
    let clean = path.trim();
    if !clean.is_empty() {
        let p = PathBuf::from(clean);
        if !p.is_file() {
            return Err("指定的 mpv.exe 文件不存在".into());
        }
    }
    let mut cfg = load_config();
    cfg.mpv_path = clean.to_string();
    save_config(&cfg)?;
    Ok(storage_info())
}

#[cfg(windows)]
pub fn pick_mpv_exe_dialog() -> Result<Option<String>, String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH,
    };

    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    struct Guard(bool);
    impl Drop for Guard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _g = Guard(com_ok);

    let dlg: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL) }
        .map_err(|e| format!("打开文件选择框失败：{e}"))?;
    unsafe {
        let opts = dlg.GetOptions().unwrap_or_default();
        let _ = dlg.SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
        let title_w: Vec<u16> = "选择 mpv.exe 解码器程序"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let _ = dlg.SetTitle(windows::core::PCWSTR(title_w.as_ptr()));
        let name_w: Vec<u16> = "mpv 程序 (*.exe)".encode_utf16().chain(Some(0)).collect();
        let spec_w: Vec<u16> = "*.exe".encode_utf16().chain(Some(0)).collect();
        let filter = [COMDLG_FILTERSPEC {
            pszName: windows::core::PCWSTR(name_w.as_ptr()),
            pszSpec: windows::core::PCWSTR(spec_w.as_ptr()),
        }];
        let _ = dlg.SetFileTypes(&filter);
        if dlg.Show(None).is_err() {
            return Ok(None);
        }
        let item = dlg
            .GetResult()
            .map_err(|e| format!("读取所选文件失败：{e}"))?;
        let pwstr = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| format!("获取文件路径失败：{e}"))?;
        let path = pwstr.to_string().unwrap_or_default();
        CoTaskMemFree(Some(pwstr.0 as _));
        if path.trim().is_empty() {
            Ok(None)
        } else {
            Ok(Some(path))
        }
    }
}

#[cfg(not(windows))]
pub fn pick_mpv_exe_dialog() -> Result<Option<String>, String> {
    Err("仅支持 Windows".into())
}

pub fn set_manifest_url(url: &str) -> Result<WallpaperStorageInfo, String> {
    let clean = url.trim();
    if !clean.is_empty() && !clean.starts_with("https://") && !clean.starts_with("http://") {
        return Err("云端壁纸清单地址必须以 https:// 或 http:// 开头".into());
    }
    let mut cfg = load_config();
    cfg.manifest_url = clean.to_string();
    save_config(&cfg)?;
    Ok(storage_info())
}

#[cfg(windows)]
fn drive_space_bytes(path: &Path) -> (u64, u64) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let root = path
        .to_string_lossy()
        .chars()
        .take(3)
        .collect::<String>();
    if root.len() < 2 {
        return (0, 0);
    }
    let w: Vec<u16> = OsStr::new(&root).encode_wide().chain(Some(0)).collect();
    let mut avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok != 0 {
        (avail, total)
    } else {
        (0, 0)
    }
}

#[cfg(not(windows))]
fn drive_space_bytes(_path: &Path) -> (u64, u64) {
    (0, 0)
}

#[cfg(windows)]
fn find_largest_non_system_drive() -> Option<PathBuf> {
    const LIBRARY_DIR_NAME: &str = "HarborDock-壁纸库";
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    const DRIVE_FIXED: u32 = 3;
    let sys_letter = std::env::var("SystemDrive")
        .ok()
        .and_then(|s| s.chars().next())
        .unwrap_or('C')
        .to_ascii_uppercase();

    let mut best: Option<(u64, PathBuf)> = None;
    let mut existing_best: Option<(u64, PathBuf)> = None;
    for letter in 'D'..='Z' {
        if letter == sys_letter {
            continue;
        }
        let root_str = format!("{letter}:\\");
        let w: Vec<u16> = OsStr::new(&root_str).encode_wide().chain(Some(0)).collect();
        let dtype = unsafe { GetDriveTypeW(w.as_ptr()) };
        if dtype != DRIVE_FIXED {
            continue;
        }
        let root_path = PathBuf::from(&root_str);
        let (avail, _) = drive_space_bytes(&root_path);
        let candidate = root_path.join(LIBRARY_DIR_NAME);
        if candidate.is_dir()
            && existing_best
                .as_ref()
                .map(|(best_avail, _)| avail > *best_avail)
                .unwrap_or(true)
        {
            existing_best = Some((avail, candidate.clone()));
        }
        if avail > 0 && best.as_ref().map(|(b, _)| avail > *b).unwrap_or(true) {
            best = Some((avail, candidate));
        }
    }
    existing_best.or(best).map(|(_, path)| path)
}

#[cfg(not(windows))]
fn find_largest_non_system_drive() -> Option<PathBuf> {
    None
}

fn discover_existing_library_from_base(base: &Path, max_ascend: usize) -> Option<PathBuf> {
    let mut current = Some(base);
    for _ in 0..=max_ascend {
        let dir = current?;
        let candidate = dir.join("HarborDock-壁纸库");
        if candidate.is_dir() {
            return Some(candidate);
        }
        current = dir.parent();
    }
    None
}

fn discover_library_from_imported_paths(paths: &[String]) -> Option<PathBuf> {
    for raw in paths {
        let path = Path::new(raw.trim());
        for ancestor in path.ancestors() {
            if ancestor
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "HarborDock-壁纸库")
                && ancestor.is_dir()
            {
                return Some(ancestor.to_path_buf());
            }
        }
    }
    None
}

fn discover_library_from_imported_store() -> Option<PathBuf> {
    let store_path = harbor_app_preferences::resolve_data_root_from_env()?
        .join("Wallpaper")
        .join("imported_wallpapers.json");
    let raw = std::fs::read_to_string(store_path).ok()?;
    let imported: Vec<String> = serde_json::from_str(&raw).ok()?;
    discover_library_from_imported_paths(&imported)
}

/// Lume-inspired storage resolution:
/// 1) User-picked folder in storage_config.json wins
/// 2) HARBORDOCK_WALLPAPER_LIBRARY env var
/// 3) Existing HarborDock-壁纸库 beside/above the executable (on user's data/HDD drive)
/// 4) Largest writable non-system fixed drive (avoids C: SSD by default)
/// 5) Fallback to per-user app data only if no non-system drive exists
pub fn resolve_storage_dir() -> PathBuf {
    let cfg = load_config();
    if !cfg.storage_dir.trim().is_empty() {
        let chosen = PathBuf::from(cfg.storage_dir.trim());
        if chosen.is_absolute() && (chosen.is_dir() || std::fs::create_dir_all(&chosen).is_ok()) {
            return chosen;
        }
    }
    if let Ok(env_dir) = std::env::var("HARBORDOCK_WALLPAPER_LIBRARY") {
        let p = PathBuf::from(env_dir.trim());
        if p.is_dir() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if let Some(found) = discover_existing_library_from_base(exe_dir, 2) {
                return found;
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if let Some(found) = discover_existing_library_from_base(&cwd, 1) {
            return found;
        }
    }
    if let Some(found) = discover_library_from_imported_store() {
        return found;
    }
    if let Some(non_sys) = find_largest_non_system_drive() {
        return non_sys;
    }
    harbor_app_preferences::resolve_wallpaper_root_from_env()
        .unwrap_or_else(|| std::env::temp_dir().join("HarborDock-Wallpapers"))
}

pub fn storage_info() -> WallpaperStorageInfo {
    let cfg = load_config();
    let is_custom = !cfg.storage_dir.trim().is_empty();
    let dir = resolve_storage_dir();
    let dir_str = dir.to_string_lossy().to_string();
    let drive_letter = dir_str
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| format!("{}:", c.to_ascii_uppercase()))
        .unwrap_or_default();
    let sys_drive = std::env::var("SystemDrive")
        .unwrap_or_else(|_| "C:".to_string())
        .to_ascii_uppercase();
    let is_system_drive = !drive_letter.is_empty() && drive_letter == sys_drive;
    let (free_bytes, total_bytes) = drive_space_bytes(&dir);
    let mpv = crate::live_wallpaper::discover_mpv_exe();
    let mpv_is_custom = !cfg.mpv_path.trim().is_empty();
    WallpaperStorageInfo {
        path: dir_str,
        is_custom,
        drive_letter,
        is_system_drive,
        free_bytes,
        total_bytes,
        manifest_url: cfg.manifest_url,
        playback_engine: normalize_playback_engine(&cfg.playback_engine).to_string(),
        mpv_available: mpv.is_some(),
        mpv_path: mpv
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
        mpv_is_custom,
        mpv_install: current_mpv_install_status(),
    }
}

pub(crate) fn sanitize_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn target_path_for_cloud_item(storage_root: &Path, item: &CloudCatalogItem) -> PathBuf {
    let cat = sanitize_segment(
        if item.category.trim().is_empty() {
            "云端下载"
        } else {
            item.category.trim()
        },
        "云端下载",
    );
    let file_name = if !item.file_name.trim().is_empty() {
        sanitize_segment(&item.file_name, "wallpaper.mp4")
    } else {
        let ext = item
            .media_url
            .split('?')
            .next()
            .and_then(|u| Path::new(u).extension().and_then(|e| e.to_str()))
            .filter(|e| !e.is_empty() && e.len() <= 5)
            .unwrap_or(if item.kind == "video" { "mp4" } else { "png" });
        format!("{}.{}", sanitize_segment(&item.id, "wallpaper"), ext)
    };
    storage_root.join(cat).join(file_name)
}

fn parse_manifest_items(raw_json: &str) -> Result<Vec<CloudCatalogItem>, String> {
    let val: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("云端壁纸清单 JSON 解析失败：{e}"))?;
    let arr = val
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| val.as_array())
        .ok_or_else(|| "云端壁纸清单缺少 items 数组".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, row) in arr.iter().enumerate() {
        let media_url = row
            .get("mediaUrl")
            .or_else(|| row.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !media_url.starts_with("https://") && !media_url.starts_with("http://") {
            continue;
        }
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("cloud-{}", idx + 1));
        let title = row
            .get("title")
            .or_else(|| row.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string();
        let category = row
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("云端精选")
            .to_string();
        let kind = row
            .get("kind")
            .and_then(Value::as_str)
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| {
                if crate::live_wallpaper::is_live_wallpaper_path(&media_url) {
                    "video".to_string()
                } else {
                    "image".to_string()
                }
            });
        let width = row.get("width").and_then(Value::as_u64).unwrap_or(0);
        let height = row.get("height").and_then(Value::as_u64).unwrap_or(0);
        let resolution = row
            .get("resolution")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                if width > 0 && height > 0 {
                    format!("{width}x{height}")
                } else {
                    String::new()
                }
            });
        let file_name = row
            .get("fileName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        out.push(CloudCatalogItem {
            id,
            title,
            category,
            kind,
            resolution,
            size_bytes: row.get("sizeBytes").and_then(Value::as_u64).unwrap_or(0),
            thumbnail_url: row
                .get("thumbnailUrl")
                .or_else(|| row.get("poster"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            preview_url: row
                .get("previewUrl")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            media_url,
            file_name,
            sha256: row
                .get("sha256")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            downloaded: false,
            local_path: String::new(),
        });
    }
    Ok(out)
}

fn manifest_cache_path(storage_root: &Path) -> PathBuf {
    storage_root.join("cloud-manifest-cache.json")
}

fn annotate_local_presence(storage_root: &Path, items: &mut [CloudCatalogItem]) {
    for item in items.iter_mut() {
        let target = target_path_for_cloud_item(storage_root, item);
        if target.is_file() {
            item.downloaded = true;
            item.local_path = target.to_string_lossy().to_string();
        } else {
            item.downloaded = false;
            item.local_path.clear();
        }
    }
}

pub fn load_cloud_snapshot() -> CloudCatalogSnapshot {
    let cfg = load_config();
    let storage_root = resolve_storage_dir();
    let mut items = std::fs::read_to_string(manifest_cache_path(&storage_root))
        .ok()
        .or_else(|| std::fs::read_to_string(storage_root.join("manifest.json")).ok())
        .and_then(|s| parse_manifest_items(&s).ok())
        .unwrap_or_default();
    annotate_local_presence(&storage_root, &mut items);
    let download = download_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    CloudCatalogSnapshot {
        manifest_url: cfg.manifest_url,
        items,
        download,
    }
}

#[cfg(windows)]
pub(crate) mod win_net {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 HarborDock/1.0";

    struct HNet(*mut std::ffi::c_void);
    impl Drop for HNet {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn parse_url(url: &str) -> Result<(bool, String, u16, String), String> {
        let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r)
        } else {
            return Err("仅支持 http:// 或 https:// 地址".into());
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (
                h.to_string(),
                p.parse::<u16>().map_err(|_| "无效端口号".to_string())?,
            ),
            None => (authority.to_string(), if https { 443 } else { 80 }),
        };
        if host.is_empty() {
            return Err("无效主机名".into());
        }
        Ok((https, host, port, path.to_string()))
    }

    pub fn http_get_text(url: &str, max_bytes: usize) -> Result<String, String> {
        http_get_text_with_headers(url, None, max_bytes)
    }

    pub fn http_get_text_with_headers(
        url: &str,
        referer: Option<&str>,
        max_bytes: usize,
    ) -> Result<String, String> {
        http_get_text_with_timeout(url, referer, max_bytes, 10000, 18000)
    }

    pub fn http_get_text_with_timeout(
        url: &str,
        referer: Option<&str>,
        max_bytes: usize,
        connect_ms: i32,
        recv_ms: i32,
    ) -> Result<String, String> {
        use crate::network_acceleration::RouteDecision;
        match crate::network_acceleration::resolve_route(url) {
            RouteDecision::CloudflareTunnel { ip, fallback_no_proxy } => {
                if let Ok(text) = http_get_text_at(
                    url,
                    referer,
                    max_bytes,
                    connect_ms.min(3500),
                    recv_ms,
                    Some(&ip),
                    None,
                    false,
                ) {
                    return Ok(text);
                }
                http_get_text_at(url, referer, max_bytes, connect_ms, recv_ms, None, None, fallback_no_proxy)
            }
            RouteDecision::CustomProxy { proxy } => {
                http_get_text_at(url, referer, max_bytes, connect_ms, recv_ms, None, Some(&proxy), false)
            }
            RouteDecision::DirectNoProxy => {
                let res = http_get_text_at(url, referer, max_bytes, connect_ms, recv_ms, None, None, true);
                if res.is_err() {
                    crate::network_acceleration::maybe_trigger_auto_scan(url);
                }
                res
            }
            RouteDecision::SystemProxy => {
                let res = http_get_text_at(url, referer, max_bytes, connect_ms, recv_ms, None, None, false);
                if res.is_err() {
                    crate::network_acceleration::maybe_trigger_auto_scan(url);
                }
                res
            }
        }
    }

    fn http_get_text_at(
        url: &str, referer: Option<&str>, max_bytes: usize,
        connect_ms: i32, recv_ms: i32, preferred_ip: Option<&str>, custom_proxy: Option<&str>, force_no_proxy: bool,
    ) -> Result<String, String> {
        use windows_sys::Win32::Networking::WinHttp::{
            WinHttpSetOption, WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
            WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        };
        let (https, host, port, path) = parse_url(url)?;
        let ua = wide(BROWSER_UA);
        let _tunnel = match preferred_ip {
            Some(ip) if https && port == 443 => Some(
                crate::network_acceleration::PreferredConnectTunnel::start(
                    &host,
                    ip,
                    connect_ms.max(800) as u64,
                )?,
            ),
            Some(_) => return Err("优选线路仅支持标准 HTTPS 443 端口".into()),
            None => None,
        };
        let proxy_w = _tunnel
            .as_ref()
            .map(|item| wide(&item.proxy_spec()))
            .or_else(|| custom_proxy.map(wide));
        let (access_type, proxy_ptr) = match &proxy_w {
            Some(spec) => (WINHTTP_ACCESS_TYPE_NAMED_PROXY, spec.as_ptr()),
            None if force_no_proxy => (WINHTTP_ACCESS_TYPE_NO_PROXY, null()),
            None => (crate::network_acceleration::system_access_type(), null()),
        };
        let session = HNet(unsafe {
            WinHttpOpen(ua.as_ptr(), access_type, proxy_ptr, null(), 0)
        });
        if session.0.is_null() {
            return Err("初始化 WinHTTP 会话失败".into());
        }
        let host_w = wide(&host);
        let conn = HNet(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) });
        if conn.0.is_null() {
            return Err(format!("连接服务器失败：{host}"));
        }
        let verb = wide("GET");
        let path_w = wide(&path);
        let flags = if https { WINHTTP_FLAG_SECURE } else { 0 };
        let req = HNet(unsafe {
            WinHttpOpenRequest(
                conn.0,
                verb.as_ptr(),
                path_w.as_ptr(),
                null(),
                null(),
                null(),
                flags,
            )
        });
        if req.0.is_null() {
            return Err("创建网络请求失败".into());
        }
        if _tunnel.is_some() {
            let mut redirects = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            if unsafe { WinHttpSetOption(req.0, WINHTTP_OPTION_REDIRECT_POLICY,
                (&mut redirects as *mut u32).cast(), 4) } == 0
            {
                return Err("当前系统无法使用优选线路".into());
            }
        }
        unsafe {
            WinHttpSetTimeouts(req.0, connect_ms, connect_ms, connect_ms, recv_ms);
        }
        let mut hdr = String::from(
            "Accept: application/json, text/html, application/xhtml+xml, */*;q=0.8\r\nAccept-Language: zh-CN,zh;q=0.9,en;q=0.8\r\n",
        );
        if let Some(rf) = referer.filter(|s| !s.trim().is_empty()) {
            hdr.push_str(&format!("Referer: {}\r\n", rf.trim()));
        }
        let hdr_w = wide(&hdr);
        let sent = unsafe {
            WinHttpSendRequest(
                req.0,
                hdr_w.as_ptr(),
                u32::MAX,
                null_mut(),
                0,
                0,
                0,
            )
        };
        if sent == 0 || unsafe { WinHttpReceiveResponse(req.0, null_mut()) } == 0 {
            return Err(format!("请求 {host} 无响应或网络超时"));
        }
        let mut status = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                &mut status as *mut _ as *mut _,
                &mut status_len,
                null_mut(),
            );
        }
        if !(200..300).contains(&status) {
            return Err(format!("服务器 {host} 返回 HTTP {status}"));
        }
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 {
                return Err(format!(
                    "读取 {host} 响应失败（Windows 错误 {}）",
                    unsafe { windows_sys::Win32::Foundation::GetLastError() }
                ));
            }
            if avail == 0 {
                break;
            }
            let take = (avail as usize).min(65536);
            if out.len() + take > max_bytes {
                return Err("响应内容体积超出限制".into());
            }
            let mut chunk = vec![0u8; take];
            let mut read = 0u32;
            if unsafe { WinHttpReadData(req.0, chunk.as_mut_ptr().cast(), take as u32, &mut read) } == 0 {
                return Err(format!(
                    "读取 {host} 数据中断（Windows 错误 {}）",
                    unsafe { windows_sys::Win32::Foundation::GetLastError() }
                ));
            }
            if read == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..read as usize]);
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    pub fn http_download_to_file<F: FnMut(u64, u64) + Send>(
        url: &str,
        dest: &Path,
        on_progress: F,
    ) -> Result<(), String> {
        http_download_to_file_ex(url, None, dest, on_progress).map(|_| ())
    }

    pub fn http_download_to_file_ex<F: FnMut(u64, u64) + Send>(
        url: &str,
        referer: Option<&str>,
        dest: &Path,
        mut on_progress: F,
    ) -> Result<PathBuf, String> {
        let ctrl = crate::wallpaper_downloader::DownloadControl::new();
        match crate::wallpaper_downloader::download_file_accelerated(
            url,
            referer,
            dest,
            &ctrl,
            |prog| on_progress(prog.received_bytes, prog.total_bytes),
        )? {
            crate::wallpaper_downloader::DownloadOutcome::Completed(saved) => Ok(saved),
            crate::wallpaper_downloader::DownloadOutcome::Paused { .. } => {
                Err("下载已暂停".into())
            }
            crate::wallpaper_downloader::DownloadOutcome::Canceled => Err("下载已取消".into()),
        }
    }
}

pub fn remember_downloaded_wallpaper(raw_path: &str) {
    let p = Path::new(raw_path);
    if !is_supported_wallpaper_path(p) {
        return;
    }
    let Some(store) = harbor_app_preferences::resolve_data_root_from_env()
        .map(|r| r.join("Wallpaper").join("imported_wallpapers.json"))
    else {
        return;
    };
    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let cleaned = abs
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();
    let key = cleaned.to_ascii_lowercase();
    let mut list: Vec<String> = std::fs::read_to_string(&store)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default();
    list.retain(|item| {
        item.to_ascii_lowercase() != key && is_supported_wallpaper_path(Path::new(item))
    });
    list.insert(0, cleaned);
    list.truncate(260);
    if let Some(parent) = store.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(&list) {
        let _ = std::fs::write(store, text);
    }
    bump_wallpaper_library_revision();
}

fn collect_scan_roots() -> (PathBuf, Vec<PathBuf>) {
    let primary = resolve_storage_dir();
    let mut roots = Vec::new();
    let mut seen_roots = HashSet::new();
    let mut push_root = |dir: PathBuf| {
        if !dir.is_dir() {
            return;
        }
        let abs = std::fs::canonicalize(&dir).unwrap_or(dir);
        let cleaned = abs
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_string();
        if seen_roots.insert(cleaned.to_ascii_lowercase()) {
            roots.push(PathBuf::from(cleaned));
        }
    };
    push_root(primary.clone());
    if let Some(app_wp) = harbor_app_preferences::resolve_wallpaper_root_from_env() {
        push_root(app_wp);
    }
    (primary, roots)
}

fn walk_wallpaper_dir_stats(
    dir: &Path,
    depth: u8,
    seen_files: &mut HashSet<String>,
    live_count: &mut usize,
    static_count: &mut usize,
    stale_part_files: &mut usize,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() && depth < 4 {
            walk_wallpaper_dir_stats(
                &path,
                depth + 1,
                seen_files,
                live_count,
                static_count,
                stale_part_files,
            );
        } else if path.is_file() {
            let name_low = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if name_low.ends_with(".part") {
                *stale_part_files += 1;
                continue;
            }
            if !is_supported_wallpaper_path(&path) {
                continue;
            }
            let abs = std::fs::canonicalize(&path).unwrap_or(path);
            let cleaned = abs
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string();
            if seen_files.insert(cleaned.to_ascii_lowercase()) {
                if crate::live_wallpaper::is_live_wallpaper_path(&cleaned) {
                    *live_count += 1;
                } else {
                    *static_count += 1;
                }
            }
        }
    }
}

/// Scans configured wallpaper directories, removes broken/`.part` entries from
/// `imported_wallpapers.json`, refreshes library revision, and updates scan status.
pub fn scan_wallpaper_library_now() -> WallpaperLibraryScanStatus {
    let (primary, roots) = collect_scan_roots();
    let mut seen_files = HashSet::new();
    let mut live_count = 0usize;
    let mut static_count = 0usize;
    let mut stale_part_files = 0usize;

    for root in &roots {
        walk_wallpaper_dir_stats(
            root,
            0,
            &mut seen_files,
            &mut live_count,
            &mut static_count,
            &mut stale_part_files,
        );
    }

    let mut removed_stale_imported = 0usize;
    if let Some(store) = resolve_data_root_from_env()
        .map(|r| r.join("Wallpaper").join("imported_wallpapers.json"))
    {
        if let Ok(raw) = std::fs::read_to_string(&store) {
            if let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) {
                let mut cleaned_list = Vec::with_capacity(list.len());
                let mut seen_imported = HashSet::new();
                for item in list {
                    let p = Path::new(&item);
                    if !is_supported_wallpaper_path(p) {
                        removed_stale_imported += 1;
                        continue;
                    }
                    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                    let cleaned = abs
                        .to_string_lossy()
                        .trim_start_matches(r"\\?\")
                        .to_string();
                    let key = cleaned.to_ascii_lowercase();
                    if seen_imported.insert(key.clone()) {
                        if seen_files.insert(key) {
                            if crate::live_wallpaper::is_live_wallpaper_path(&cleaned) {
                                live_count += 1;
                            } else {
                                static_count += 1;
                            }
                        }
                        cleaned_list.push(cleaned);
                    } else {
                        removed_stale_imported += 1;
                    }
                }
                if removed_stale_imported > 0 {
                    if let Ok(text) = serde_json::to_string_pretty(&cleaned_list) {
                        let _ = std::fs::write(&store, text);
                    }
                }
            }
        }
    }

    let status = WallpaperLibraryScanStatus {
        scanned_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        storage_dir: primary.to_string_lossy().to_string(),
        scanned_roots: roots
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect(),
        total_count: live_count + static_count,
        live_count,
        static_count,
        removed_stale_imported,
        stale_part_files,
    };

    if let Ok(mut guard) = scan_status_state().lock() {
        *guard = status.clone();
    }
    let _ = load_home_carousel_paths();
    bump_wallpaper_library_revision();
    crate::notify_studio_state_changed();
    status
}

fn collect_active_protected_part_paths() -> HashSet<String> {
    let mut protected = HashSet::new();
    let snap = crate::wallpaper_downloader::download_center_snapshot();
    for task in snap.tasks {
        if !matches!(task.status.as_str(), "downloading" | "queued" | "paused") {
            continue;
        }
        let trimmed = task.target_path.trim();
        if trimmed.is_empty() {
            continue;
        }
        let dest = Path::new(trimmed);
        for candidate in [
            crate::wallpaper_downloader::part_path_for(dest),
            crate::wallpaper_downloader::resume_meta_path_for(dest),
            crate::wallpaper_downloader::resume_meta_path_for(dest).with_extension("resume.tmp"),
        ] {
            let norm = std::fs::canonicalize(&candidate)
                .unwrap_or(candidate)
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_ascii_lowercase();
            protected.insert(norm);
        }
    }
    protected
}

fn remove_orphan_part_files_in_dir(
    dir: &Path,
    depth: u8,
    protected: &HashSet<String>,
    removed_count: &mut usize,
    reclaimed_bytes: &mut u64,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() && depth < 4 {
            remove_orphan_part_files_in_dir(
                &path,
                depth + 1,
                protected,
                removed_count,
                reclaimed_bytes,
            );
        } else if path.is_file() {
            let name_low = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_part_artifact = name_low.ends_with(".part")
                || name_low.ends_with(".resume.json")
                || name_low.ends_with(".resume.tmp");
            if !is_part_artifact {
                continue;
            }
            let norm = std::fs::canonicalize(&path)
                .unwrap_or_else(|_| path.clone())
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_ascii_lowercase();
            if protected.contains(&norm) {
                continue;
            }
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if std::fs::remove_file(&path).is_ok() {
                if name_low.ends_with(".part") {
                    *removed_count += 1;
                }
                *reclaimed_bytes = reclaimed_bytes.saturating_add(size);
            }
        }
    }
}

/// Deletes orphan `.part` / `.resume.json` download artifacts that are not owned by
/// any active or paused Download Center task, then refreshes the library scan status.
pub fn cleanup_stale_part_files() -> (usize, u64, WallpaperLibraryScanStatus) {
    let (_primary, roots) = collect_scan_roots();
    let protected = collect_active_protected_part_paths();
    let mut removed_count = 0usize;
    let mut reclaimed_bytes = 0u64;
    for root in &roots {
        remove_orphan_part_files_in_dir(
            root,
            0,
            &protected,
            &mut removed_count,
            &mut reclaimed_bytes,
        );
    }
    let status = scan_wallpaper_library_now();
    (removed_count, reclaimed_bytes, status)
}

/// Runs an automatic wallpaper library scan once per process startup on a background thread.
pub fn scan_wallpaper_library_on_startup_async() {
    static STARTUP_SCAN: Once = Once::new();
    STARTUP_SCAN.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("harbor-wp-startup-scan".into())
            .spawn(|| {
                let _ = scan_wallpaper_library_now();
            });
    });
}

pub fn refresh_cloud_manifest(override_url: Option<&str>) -> Result<CloudCatalogSnapshot, String> {
    if let Some(u) = override_url {
        let _ = set_manifest_url(u)?;
    }
    let cfg = load_config();
    if cfg.manifest_url.trim().is_empty() {
        return Err("尚未配置云端壁纸清单地址（manifest.json URL）".into());
    }
    #[cfg(windows)]
    let raw = win_net::http_get_text(&cfg.manifest_url, 8 * 1024 * 1024)?;
    #[cfg(not(windows))]
    let raw: String = return Err("仅支持 Windows".into());

    let mut items = parse_manifest_items(&raw)?;
    let storage_root = resolve_storage_dir();
    let _ = std::fs::create_dir_all(&storage_root);
    let _ = std::fs::write(manifest_cache_path(&storage_root), &raw);
    annotate_local_presence(&storage_root, &mut items);
    let download = download_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    Ok(CloudCatalogSnapshot {
        manifest_url: cfg.manifest_url,
        items,
        download,
    })
}

pub fn start_cloud_download(item_id: &str, auto_apply: bool) -> Result<CloudDownloadStatus, String> {
    let snap = load_cloud_snapshot();
    let item = snap
        .items
        .into_iter()
        .find(|i| i.id == item_id)
        .ok_or_else(|| format!("云端清单中未找到壁纸：{item_id}"))?;
    let storage_root = resolve_storage_dir();
    let dest = target_path_for_cloud_item(&storage_root, &item);

    if dest.is_file() {
        let dest_str = dest.to_string_lossy().to_string();
        if auto_apply {
            if crate::live_wallpaper::is_live_wallpaper_path(&dest_str) {
                let _ = crate::live_wallpaper::start_live_wallpaper(&dest_str, true);
            } else {
                let _ = crate::live_wallpaper::stop_live_wallpaper();
                let _ = crate::desktop_tools::apply_wallpaper_file(&dest_str);
            }
        }
        return Ok(CloudDownloadStatus {
            active: false,
            item_id: item.id,
            title: item.title,
            status: "done".into(),
            received_bytes: item.size_bytes,
            total_bytes: item.size_bytes,
            target_path: dest_str,
            error: String::new(),
        });
    }

    {
        let mut st = download_state()
            .lock()
            .map_err(|_| "下载状态锁异常".to_string())?;
        if st.active {
            return Err(format!("正在下载《{}》，请稍候完成后再试", st.title));
        }
        *st = CloudDownloadStatus {
            active: true,
            item_id: item.id.clone(),
            title: item.title.clone(),
            status: "downloading".into(),
            received_bytes: 0,
            total_bytes: item.size_bytes,
            target_path: dest.to_string_lossy().to_string(),
            error: String::new(),
        };
    }
    crate::notify_studio_state_changed();

    #[cfg(windows)]
    {
        let dest_clone = dest.clone();
        std::thread::Builder::new()
            .name("harbor-cloud-wp-dl".into())
            .spawn(move || {
                let mut last_notify = std::time::Instant::now();
                let res = win_net::http_download_to_file(&item.media_url, &dest_clone, |rec, tot| {
                    if let Ok(mut st) = download_state().lock() {
                        st.received_bytes = rec;
                        if tot > 0 {
                            st.total_bytes = tot;
                        }
                    }
                    if last_notify.elapsed() >= std::time::Duration::from_millis(450) {
                        last_notify = std::time::Instant::now();
                        crate::notify_studio_state_changed();
                    }
                });
                match res {
                    Ok(()) => {
                        let final_path = dest_clone.to_string_lossy().to_string();
                        remember_downloaded_wallpaper(&final_path);
                        if let Ok(mut st) = download_state().lock() {
                            st.active = false;
                            st.status = "done".into();
                            st.target_path = final_path.clone();
                            st.error.clear();
                        }
                        if auto_apply {
                            if crate::live_wallpaper::is_live_wallpaper_path(&final_path) {
                                let _ = crate::live_wallpaper::start_live_wallpaper(&final_path, true);
                            } else {
                                let _ = crate::live_wallpaper::stop_live_wallpaper();
                                let _ = crate::desktop_tools::apply_wallpaper_file(&final_path);
                            }
                        }
                    }
                    Err(err) => {
                        if let Ok(mut st) = download_state().lock() {
                            st.active = false;
                            st.status = "error".into();
                            st.error = err;
                        }
                    }
                }
                crate::notify_studio_state_changed();
            })
            .map_err(|e| format!("启动云端壁纸下载线程失败：{e}"))?;
    }

    Ok(download_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default())
}

#[cfg(windows)]
pub fn pick_storage_folder_dialog() -> Result<Option<String>, String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
        SIGDN_FILESYSPATH,
    };

    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    struct Guard(bool);
    impl Drop for Guard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _g = Guard(com_ok);

    let dlg: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL) }
        .map_err(|e| format!("打开目录选择框失败：{e}"))?;
    unsafe {
        let opts = dlg.GetOptions().unwrap_or_default();
        let _ = dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let title_w: Vec<u16> = "选择壁纸库存放目录（推荐选择机械硬盘非 C 盘目录）"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let _ = dlg.SetTitle(windows::core::PCWSTR(title_w.as_ptr()));
        if dlg.Show(None).is_err() {
            return Ok(None);
        }
        let item = dlg
            .GetResult()
            .map_err(|e| format!("读取所选目录失败：{e}"))?;
        let pwstr = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| format!("获取目录路径失败：{e}"))?;
        let path = pwstr.to_string().unwrap_or_default();
        CoTaskMemFree(Some(pwstr.0 as _));
        if path.trim().is_empty() {
            Ok(None)
        } else {
            Ok(Some(path))
        }
    }
}

#[cfg(not(windows))]
pub fn pick_storage_folder_dialog() -> Result<Option<String>, String> {
    Err("仅支持 Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lume_style_cloud_manifest() {
        let sample = r#"{
            "version": 1,
            "items": [
                {
                    "id": "demo-4k",
                    "title": "星际房间 4K",
                    "category": "科幻赛博朋克",
                    "kind": "video",
                    "width": 3840,
                    "height": 2160,
                    "sizeBytes": 12216919,
                    "mediaUrl": "https://cdn.example.com/wallpapers/demo-4k.mp4"
                }
            ]
        }"#;
        let parsed = parse_manifest_items(sample).expect("manifest parses");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].resolution, "3840x2160");
        assert_eq!(parsed[0].kind, "video");
        let target = target_path_for_cloud_item(Path::new(r"F:\Wallpapers"), &parsed[0]);
        assert!(target.to_string_lossy().ends_with(r"科幻赛博朋克\demo-4k.mp4"));
    }

    #[test]
    fn normalizes_playback_engine_preferences() {
        assert_eq!(normalize_playback_engine("mpv"), "mpv");
        assert_eq!(normalize_playback_engine("WebView2"), "webview2");
        assert_eq!(normalize_playback_engine("compat"), "webview2");
        assert_eq!(normalize_playback_engine(""), "auto");
        assert_eq!(normalize_playback_engine("unknown"), "auto");
    }

    #[test]
    fn walk_wallpaper_dir_stats_counts_nested_media_and_stale_parts() {
        let base = std::env::temp_dir().join(format!(
            "harbor-wp-scan-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let nested = base.join("动漫二次元").join("精选");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("a.jpg"), b"jpg").unwrap();
        std::fs::write(nested.join("b.mp4"), b"mp4").unwrap();
        std::fs::write(nested.join("broken.jpg.part"), b"partial").unwrap();
        std::fs::write(nested.join("empty.png"), b"").unwrap();

        let mut seen = HashSet::new();
        let mut live = 0;
        let mut static_cnt = 0;
        let mut stale_parts = 0;
        walk_wallpaper_dir_stats(&base, 0, &mut seen, &mut live, &mut static_cnt, &mut stale_parts);
        assert_eq!(live, 1);
        assert_eq!(static_cnt, 1);
        assert_eq!(stale_parts, 1);
        assert!(!is_supported_wallpaper_path(&nested.join("broken.jpg.part")));
        assert!(!is_supported_wallpaper_path(&nested.join("empty.png")));
        assert!(is_supported_wallpaper_path(&nested.join("a.jpg")));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn selects_portable_x86_64_mpv_asset_over_v3_and_dev() {
        let sample = r#"{
            "tag_name": "20261210",
            "assets": [
                { "name": "mpv-dev-x86_64-20261210.7z", "size": 30000000, "browser_download_url": "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-dev-x86_64-20261210.7z" },
                { "name": "mpv-x86_64-v3-20261210.7z", "size": 34000000, "browser_download_url": "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-x86_64-v3-20261210.7z" },
                { "name": "mpv-x86_64-20261210-git-abc.7z", "size": 33000000, "browser_download_url": "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-x86_64-20261210-git-abc.7z" }
            ]
        }"#;
        let (ver, name, url, size) = parse_shinchiro_mpv_asset(sample).expect("selects x86_64");
        assert_eq!(ver, "20261210");
        assert_eq!(name, "mpv-x86_64-20261210-git-abc.7z");
        assert!(url.ends_with("mpv-x86_64-20261210-git-abc.7z"));
        assert_eq!(size, 33000000);
    }

    #[test]
    fn parses_shinchiro_html_assets_when_api_rate_limited() {
        let html = r#"
            <a href="/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-dev-x86_64-20261210.7z">dev</a>
            <a href="/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-x86_64-v3-20261210.7z">v3</a>
            <a href="/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-x86_64-20261210-git-afd386480c.7z">std</a>
        "#;
        let (ver, name, url, _) = parse_shinchiro_mpv_html_assets(html, "").expect("html fallback");
        assert_eq!(ver, "20261210");
        assert_eq!(name, "mpv-x86_64-20261210-git-afd386480c.7z");
        assert!(url.starts_with("https://github.com/shinchiro/"));
    }

    #[test]
    fn discovers_existing_library_from_imported_wallpaper_ancestors() {
        let root = std::env::temp_dir().join(format!(
            "harbor-wallpaper-discover-{}",
            std::process::id()
        ));
        let library = root.join("HarborDock-壁纸库");
        let nested = library.join("动态壁纸");
        std::fs::create_dir_all(&nested).unwrap();
        let sample = nested.join("scene.mp4");
        let imported = vec![
            root.join("missing").join("a.jpg").to_string_lossy().to_string(),
            sample.to_string_lossy().to_string(),
        ];
        assert_eq!(discover_library_from_imported_paths(&imported), Some(library.clone()));
        assert_eq!(discover_existing_library_from_base(&root, 0), Some(library));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore]
    fn live_mpv_runtime_install_smoke() {
        let st = start_mpv_runtime_install().expect("start install");
        println!("started: {:?}", st);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let cur = current_mpv_install_status();
            println!(
                "stage={} recv={}/{} speed={}B/s conns={} msg={} err={}",
                cur.stage,
                cur.received_bytes,
                cur.total_bytes,
                cur.speed_bytes_per_sec,
                cur.connections,
                cur.message,
                cur.error
            );
            if !cur.active {
                assert_eq!(cur.stage, "done", "mpv install failed: {}", cur.error);
                break;
            }
            assert!(std::time::Instant::now() < deadline, "mpv install timed out");
        }
        let exe = crate::live_wallpaper::discover_mpv_exe().expect("mpv.exe discovered");
        println!("discovered mpv: {}", exe.display());
        let out = std::process::Command::new(&exe)
            .arg("--version")
            .output()
            .expect("run mpv --version");
        assert!(out.status.success(), "mpv --version exit non-zero");
        let first_line = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        println!("mpv version: {first_line}");
        assert!(first_line.to_ascii_lowercase().contains("mpv"));
    }

    #[test]
    fn remove_orphan_part_files_deletes_orphans_and_keeps_protected_and_media() {
        let base = std::env::temp_dir().join(format!(
            "harbor-wp-clean-parts-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let nested = base.join("动漫二次元");
        std::fs::create_dir_all(&nested).unwrap();
        let real_mp4 = nested.join("real.mp4");
        let orphan_part = nested.join("orphan.jpg.part");
        let orphan_resume = nested.join("orphan.jpg.resume.json");
        let active_part = nested.join("active.mp4.part");
        std::fs::write(&real_mp4, b"mp4-bytes").unwrap();
        std::fs::write(&orphan_part, vec![1u8; 4096]).unwrap();
        std::fs::write(&orphan_resume, b"{}").unwrap();
        std::fs::write(&active_part, vec![2u8; 2048]).unwrap();

        let mut protected = HashSet::new();
        let active_norm = std::fs::canonicalize(&active_part)
            .unwrap_or_else(|_| active_part.clone())
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_ascii_lowercase();
        protected.insert(active_norm);

        let mut removed = 0usize;
        let mut reclaimed = 0u64;
        remove_orphan_part_files_in_dir(&base, 0, &protected, &mut removed, &mut reclaimed);

        assert_eq!(removed, 1);
        assert!(reclaimed >= 4096);
        assert!(real_mp4.exists());
        assert!(active_part.exists());
        assert!(!orphan_part.exists());
        assert!(!orphan_resume.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sanitize_home_carousel_paths_dedupes_prunes_missing_and_caps_at_eight() {
        let base = std::env::temp_dir().join(format!(
            "harbor-home-carousel-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&base).unwrap();
        let mut inputs = Vec::new();
        for idx in 1..=10 {
            let file = base.join(format!("wp-{idx}.mp4"));
            std::fs::write(&file, b"video").unwrap();
            inputs.push(file.to_string_lossy().to_string());
        }
        let dup = inputs[0].to_uppercase();
        inputs.insert(1, dup);
        inputs.insert(2, base.join("missing.mp4").to_string_lossy().to_string());
        let bad_ext = base.join("readme.txt");
        std::fs::write(&bad_ext, b"text").unwrap();
        inputs.insert(3, bad_ext.to_string_lossy().to_string());

        let (cleaned, changed) = sanitize_home_carousel_paths(&inputs);
        assert!(changed);
        assert_eq!(cleaned.len(), HOME_CAROUSEL_MAX_COUNT);
        assert!(cleaned[0].ends_with("wp-1.mp4"));
        assert!(cleaned[7].ends_with("wp-8.mp4"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
