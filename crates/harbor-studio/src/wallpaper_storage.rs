use harbor_app_preferences::resolve_data_root_from_env;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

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
        if avail > 0 && best.as_ref().map(|(b, _)| avail > *b).unwrap_or(true) {
            best = Some((avail, root_path.join("HarborDock-壁纸库")));
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(not(windows))]
fn find_largest_non_system_drive() -> Option<PathBuf> {
    None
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
            let sibling = exe_dir.join("HarborDock-壁纸库");
            if sibling.is_dir() {
                return sibling;
            }
            if let Some(parent) = exe_dir.parent() {
                let parent_lib = parent.join("HarborDock-壁纸库");
                if parent_lib.is_dir() {
                    return parent_lib;
                }
            }
        }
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
    use std::io::Write;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_DISPOSITION, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_CONTENT_TYPE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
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

    fn query_header_string(req: *mut std::ffi::c_void, info_level: u32) -> Option<String> {
        let mut bytes_len = 0u32;
        unsafe {
            WinHttpQueryHeaders(
                req,
                info_level,
                null(),
                null_mut(),
                &mut bytes_len,
                null_mut(),
            );
        }
        if bytes_len == 0 || bytes_len > 16384 {
            return None;
        }
        let u16_len = (bytes_len as usize).div_ceil(2) + 1;
        let mut buf = vec![0u16; u16_len];
        let ok = unsafe {
            WinHttpQueryHeaders(
                req,
                info_level,
                null(),
                buf.as_mut_ptr().cast(),
                &mut bytes_len,
                null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if text.is_empty() { None } else { Some(text) }
    }

    pub fn http_get_text(url: &str, max_bytes: usize) -> Result<String, String> {
        http_get_text_with_headers(url, None, max_bytes)
    }

    pub fn http_get_text_with_headers(
        url: &str,
        referer: Option<&str>,
        max_bytes: usize,
    ) -> Result<String, String> {
        let (https, host, port, path) = parse_url(url)?;
        let ua = wide(BROWSER_UA);
        let session = HNet(unsafe {
            WinHttpOpen(ua.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0)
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
        unsafe {
            WinHttpSetTimeouts(req.0, 10000, 10000, 18000, 20000);
        }
        let mut hdr = String::from("Accept: application/json, text/html, */*\r\n");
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
            if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 || avail == 0 {
                break;
            }
            let take = (avail as usize).min(65536);
            if out.len() + take > max_bytes {
                return Err("响应内容体积超出限制".into());
            }
            let mut chunk = vec![0u8; take];
            let mut read = 0u32;
            if unsafe { WinHttpReadData(req.0, chunk.as_mut_ptr().cast(), take as u32, &mut read) }
                == 0
                || read == 0
            {
                break;
            }
            out.extend_from_slice(&chunk[..read as usize]);
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn infer_ext_from_content_type(ct: &str) -> Option<&'static str> {
        let low = ct.to_ascii_lowercase();
        if low.contains("video/mp4") {
            Some("mp4")
        } else if low.contains("video/webm") {
            Some("webm")
        } else if low.contains("video/x-matroska") {
            Some("mkv")
        } else if low.contains("video/quicktime") {
            Some("mov")
        } else if low.contains("image/png") {
            Some("png")
        } else if low.contains("image/jpeg") || low.contains("image/jpg") {
            Some("jpg")
        } else if low.contains("image/webp") {
            Some("webp")
        } else if low.contains("image/gif") {
            Some("gif")
        } else {
            None
        }
    }

    pub fn http_download_to_file<F: FnMut(u64, u64)>(
        url: &str,
        dest: &Path,
        on_progress: F,
    ) -> Result<(), String> {
        http_download_to_file_ex(url, None, dest, on_progress).map(|_| ())
    }

    pub fn http_download_to_file_ex<F: FnMut(u64, u64)>(
        url: &str,
        referer: Option<&str>,
        dest: &Path,
        mut on_progress: F,
    ) -> Result<PathBuf, String> {
        let (https, host, port, path) = parse_url(url)?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目标分类目录失败：{e}"))?;
        }
        let ua = wide(BROWSER_UA);
        let session = HNet(unsafe {
            WinHttpOpen(ua.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0)
        });
        if session.0.is_null() {
            return Err("初始化 WinHTTP 会话失败".into());
        }
        let host_w = wide(&host);
        let conn = HNet(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) });
        if conn.0.is_null() {
            return Err(format!("连接下载源失败：{host}"));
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
            return Err("创建下载请求失败".into());
        }
        unsafe {
            WinHttpSetTimeouts(req.0, 12000, 12000, 30000, 45000);
        }
        let mut hdr = String::from("Accept: */*\r\n");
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
            return Err("下载源无响应".into());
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
            return Err(format!("下载失败：HTTP {status}"));
        }
        let content_type = query_header_string(req.0, WINHTTP_QUERY_CONTENT_TYPE).unwrap_or_default();
        let ct_low = content_type.to_ascii_lowercase();
        if ct_low.starts_with("text/html") || ct_low.starts_with("text/plain") {
            return Err(format!(
                "该下载地址返回了网页而非壁纸原文件（{content_type}），已跳过保存"
            ));
        }
        let total = query_header_string(req.0, WINHTTP_QUERY_CONTENT_LENGTH)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let mut final_dest = dest.to_path_buf();
        if let Some(real_ext) = infer_ext_from_content_type(&content_type) {
            let cur_ext = final_dest
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if cur_ext != real_ext && !(cur_ext == "jpeg" && real_ext == "jpg") {
                final_dest.set_extension(real_ext);
            }
        } else if let Some(cd) = query_header_string(req.0, WINHTTP_QUERY_CONTENT_DISPOSITION) {
            if let Some(ext) = ["mp4", "webm", "mkv", "mov", "png", "jpg", "jpeg", "webp", "gif"]
                .into_iter()
                .find(|e| cd.to_ascii_lowercase().contains(&format!(".{e}")))
            {
                final_dest.set_extension(if ext == "jpeg" { "jpg" } else { ext });
            }
        }
        let part_path = final_dest.with_extension(format!(
            "{}.part",
            final_dest
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("tmp")
        ));
        let mut file = std::fs::File::create(&part_path)
            .map_err(|e| format!("创建临时下载文件失败：{e}"))?;
        let mut received = 0u64;
        let mut buf = vec![0u8; 65536];
        loop {
            let mut avail = 0u32;
            if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 || avail == 0 {
                break;
            }
            let take = (avail as usize).min(buf.len());
            let mut read = 0u32;
            if unsafe { WinHttpReadData(req.0, buf.as_mut_ptr().cast(), take as u32, &mut read) }
                == 0
                || read == 0
            {
                break;
            }
            if let Err(e) = file.write_all(&buf[..read as usize]) {
                let _ = std::fs::remove_file(&part_path);
                return Err(format!("写入机械盘失败：{e}"));
            }
            received += read as u64;
            on_progress(received, total);
        }
        let _ = file.flush();
        drop(file);
        if received == 0 {
            let _ = std::fs::remove_file(&part_path);
            return Err("下载内容为空".into());
        }
        if final_dest.exists() {
            let _ = std::fs::remove_file(&final_dest);
        }
        std::fs::rename(&part_path, &final_dest)
            .map_err(|e| format!("落盘重命名失败：{e}"))?;
        Ok(final_dest)
    }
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
}
