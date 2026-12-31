use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Default)]
pub struct DownloadProgress {
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub connections: u8,
    pub resumed: bool,
}

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub max_connections: usize,
    pub chunk_min_bytes: u64,
    pub chunk_max_bytes: u64,
    pub target_chunks: usize,
    pub max_chunk_retries: usize,
    pub min_parallel_bytes: u64,
    pub retry_base_delay_ms: u64,
    pub steal_min_chunk_bytes: u64,
    pub steal_threshold_ms: u64,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            max_connections: 8,
            chunk_min_bytes: 512 * 1024,
            chunk_max_bytes: 4 * 1024 * 1024,
            target_chunks: 24,
            max_chunk_retries: 5,
            min_parallel_bytes: 512 * 1024,
            retry_base_delay_ms: 400,
            steal_min_chunk_bytes: 256 * 1024,
            steal_threshold_ms: 1500,
        }
    }
}

#[derive(Debug, Default)]
pub struct DownloadControl {
    pub paused: AtomicBool,
    pub canceled: AtomicBool,
    task_id: Option<String>,
    keep_existing: bool,
}

impl DownloadControl {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(super) fn for_task(id: &str) -> Arc<Self> {
        Arc::new(Self { task_id: Some(id.to_string()), keep_existing: true, ..Self::default() })
    }

    pub(super) fn for_cloud() -> Self {
        Self { keep_existing: true, ..Self::default() }
    }

    fn bind_target(&self, target: &Path) -> Result<(), String> {
        if self.keep_existing && target.exists() {
            return Err("同名文件已存在，原文件已保留，请换一个名称".into());
        }
        let Some(id) = self.task_id.as_deref() else { return Ok(()) };
        let mut state = center_state()?;
        let index = state.tasks.iter().position(|task| task.id == id).ok_or("未找到该下载任务")?;
        if Path::new(&state.tasks[index].target_path) != target {
            state.require_free_target(target, Some(id))?;
            let old = std::mem::replace(&mut state.tasks[index].target_path, target.to_string_lossy().into_owned());
            if let Err(error) = state.save() {
                state.tasks[index].target_path = old;
                return Err(error);
            }
        }
        Ok(())
    }

    fn set_stage(&self, stage: &str) {
        let Some(id) = self.task_id.as_ref() else { return };
        if let Ok(mut state) = center_state() {
            let Some(task) = state.tasks.iter_mut().find(|task| &task.id == id && task.status == "downloading") else { return };
            task.stage = stage.to_string();
            task.connections = 0;
            task.speed_bytes_per_sec = 0;
        }
        crate::notify_studio_download_progress();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::Relaxed)
    }

    pub fn is_stopped(&self) -> bool {
        self.is_paused() || self.is_canceled()
    }
}

#[derive(Debug, Clone)]
pub enum DownloadOutcome {
    Completed(PathBuf),
    Paused {
        received_bytes: u64,
        total_bytes: u64,
    },
    Canceled,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadTaskRecord {
    pub id: String,
    pub item_id: String,
    pub title: String,
    pub source: String,
    pub source_label: String,
    pub category: String,
    pub kind: String,
    pub thumbnail_url: String,
    pub page_url: String,
    pub media_url: String,
    pub referer: String,
    pub target_path: String,
    pub status: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub connections: u8,
    pub resumed: bool,
    pub auto_apply: bool,
    #[serde(default, skip_deserializing, skip_serializing_if = "String::is_empty")]
    pub stage: String,
    pub error: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadCenterSnapshot {
    pub tasks: Vec<DownloadTaskRecord>,
    pub active_count: usize,
    pub paused_count: usize,
    pub done_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ResumeMeta {
    url: String,
    total_bytes: u64,
    etag: String,
    chunk_size: u64,
    completed: Vec<bool>,
}

#[derive(Debug, Clone)]
struct ChunkTask {
    index: usize,
    start: u64,
    end: u64,
    written: u64,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

const PROBE_CONNECT_TIMEOUT_MS: i32 = 3000;
const PROBE_RECEIVE_TIMEOUT_MS: i32 = 4000;
const SINGLE_CONNECT_TIMEOUT_MS: i32 = 3500;
const SINGLE_RECEIVE_TIMEOUT_MS: i32 = 6000;
const NO_PROGRESS_LIMIT: Duration = Duration::from_secs(15);

fn extract_resume_validator(etag: Option<&str>, last_modified: Option<&str>) -> String {
    if let Some(raw) = etag {
        let trimmed = raw.trim();
        if trimmed.len() >= 2
            && trimmed.starts_with('"')
            && trimmed.ends_with('"')
            && !trimmed[1..trimmed.len() - 1].contains('"')
            && !trimmed.contains('\r')
            && !trimmed.contains('\n')
        {
            return trimmed.to_string();
        }
        // Any present weak, malformed, or blank ETag disables resume and blocks Last-Modified fallback.
        return String::new();
    }
    last_modified
        .map(str::trim)
        .filter(|lm| !lm.is_empty() && !lm.contains('\r') && !lm.contains('\n'))
        .map(|lm| format!("lm:{lm}"))
        .unwrap_or_default()
}

fn parse_content_range_total(header: &str) -> Option<(u64, u64, u64)> {
    let trimmed = header.trim();
    let rest = trimmed
        .strip_prefix("bytes ")
        .or_else(|| trimmed.strip_prefix("BYTES "))?;
    let (range_part, total_part) = rest.split_once('/')?;
    let total = total_part.trim().parse::<u64>().ok()?;
    let (start_s, end_s) = range_part.trim().split_once('-')?;
    let start = start_s.trim().parse::<u64>().ok()?;
    let end = end_s.trim().parse::<u64>().ok()?;
    if start <= end && end < total {
        Some((start, end, total))
    } else {
        None
    }
}

fn compute_chunk_plan(total_bytes: u64, opts: &DownloadOptions) -> (u64, Vec<ChunkTask>) {
    let target = opts.target_chunks.max(1) as u64;
    let min_c = opts.chunk_min_bytes.max(16 * 1024);
    let max_c = opts.chunk_max_bytes.max(min_c);
    let chunk_size = total_bytes.div_ceil(target).clamp(min_c, max_c);
    let mut chunks = Vec::new();
    let mut start = 0u64;
    let mut index = 0usize;
    while start < total_bytes {
        let end = (start + chunk_size - 1).min(total_bytes - 1);
        chunks.push(ChunkTask {
            index,
            start,
            end,
            written: 0,
        });
        start = end + 1;
        index += 1;
    }
    (chunk_size, chunks)
}

pub fn part_path_for(final_dest: &Path) -> PathBuf {
    final_dest.with_extension(format!(
        "{}.part",
        final_dest
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("tmp")
    ))
}

pub fn resume_meta_path_for(final_dest: &Path) -> PathBuf {
    final_dest.with_extension(format!(
        "{}.resume.json",
        final_dest
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("tmp")
    ))
}

pub fn cleanup_partial_files(target_path: &Path) {
    let _ = std::fs::remove_file(part_path_for(target_path));
    let _ = std::fs::remove_file(resume_meta_path_for(target_path));
    let _ = std::fs::remove_file(resume_meta_path_for(target_path).with_extension("tmp"));
}

fn load_valid_resume_meta(
    meta_path: &Path,
    part_path: &Path,
    url: &str,
    total_bytes: u64,
    etag: &str,
    chunk_size: u64,
    chunk_count: usize,
) -> Option<ResumeMeta> {
    let part_len = std::fs::metadata(part_path).ok()?.len();
    if part_len != total_bytes {
        return None;
    }
    let raw = std::fs::read_to_string(meta_path).ok()?;
    let meta: ResumeMeta = serde_json::from_str(&raw).ok()?;
    if meta.url != url
        || meta.total_bytes != total_bytes
        || meta.chunk_size != chunk_size
        || meta.completed.len() != chunk_count
    {
        return None;
    }
    if etag.is_empty() || meta.etag.is_empty() || meta.etag != etag {
        return None;
    }
    if meta.completed.iter().any(|&done| done) {
        Some(meta)
    } else {
        None
    }
}

fn save_resume_meta(meta_path: &Path, meta: &ResumeMeta) {
    if let Ok(json) = serde_json::to_string(meta) {
        let tmp = meta_path.with_extension("tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, meta_path);
        }
    }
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

fn resolve_final_dest(dest: &Path, content_type: &str, content_disposition: Option<&str>) -> PathBuf {
    let mut final_dest = dest.to_path_buf();
    if let Some(real_ext) = infer_ext_from_content_type(content_type) {
        let cur_ext = final_dest
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if cur_ext != real_ext && !(cur_ext == "jpeg" && real_ext == "jpg") {
            final_dest.set_extension(real_ext);
        }
    } else if let Some(cd) = content_disposition {
        let low = cd.to_ascii_lowercase();
        if let Some(ext) = ["mp4", "webm", "mkv", "mov", "png", "jpg", "jpeg", "webp", "gif"]
            .into_iter()
            .find(|e| low.contains(&format!(".{e}")))
        {
            final_dest.set_extension(if ext == "jpeg" { "jpg" } else { ext });
        }
    }
    final_dest
}

struct SpeedEstimator {
    window_start: Instant,
    window_bytes: u64,
    last_speed: u64,
}

impl SpeedEstimator {
    fn new() -> Self {
        Self {
            window_start: Instant::now(),
            window_bytes: 0,
            last_speed: 0,
        }
    }

    fn record(&mut self, delta: u64) -> u64 {
        self.window_bytes = self.window_bytes.saturating_add(delta);
        let elapsed = self.window_start.elapsed();
        if elapsed >= Duration::from_millis(250) {
            let secs = elapsed.as_secs_f64();
            let instant_speed = if secs > 0.0 {
                (self.window_bytes as f64 / secs) as u64
            } else {
                0
            };
            self.last_speed = if self.last_speed == 0 {
                instant_speed
            } else {
                (self.last_speed * 3 + instant_speed * 7) / 10
            };
            self.window_start = Instant::now();
            self.window_bytes = 0;
        }
        self.last_speed
    }
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::ffi::OsStr;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::FileExt;
    use std::ptr::{null, null_mut};
    use std::rc::Rc;
    use std::sync::atomic::AtomicU8;
    use std::sync::mpsc;
    use crate::network_acceleration::{resolve_route_and_mode, RouteDecision};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpQueryOption, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
        WINHTTP_FLAG_SECURE, WINHTTP_OPTION_URL,
        WINHTTP_QUERY_CONTENT_DISPOSITION, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_CONTENT_RANGE, WINHTTP_QUERY_CONTENT_TYPE, WINHTTP_QUERY_ETAG,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LAST_MODIFIED, WINHTTP_QUERY_STATUS_CODE,
    };

    const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 HarborDock/1.0";
    const IO_BUF_SIZE: usize = 128 * 1024;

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

    fn query_optional_header_string(req: *mut std::ffi::c_void, info_level: u32) -> Option<String> {
        let mut bytes_len = 0u32;
        unsafe {
            WinHttpQueryHeaders(req, info_level, null(), null_mut(), &mut bytes_len, null_mut());
        }
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        if bytes_len == 0 {
            return if err == windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER {
                Some(String::new())
            } else {
                None
            };
        }
        if bytes_len > 16384 {
            return Some(String::new());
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
            return Some(String::new());
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]).trim().to_string())
    }

    fn query_final_url(req: *mut std::ffi::c_void) -> Option<String> {
        let mut bytes_len = 0u32;
        unsafe {
            WinHttpQueryOption(req, WINHTTP_OPTION_URL, null_mut(), &mut bytes_len);
        }
        if bytes_len == 0 || bytes_len > 32768 {
            return None;
        }
        let u16_len = (bytes_len as usize).div_ceil(2) + 1;
        let mut buf = vec![0u16; u16_len];
        let ok = unsafe {
            WinHttpQueryOption(req, WINHTTP_OPTION_URL, buf.as_mut_ptr().cast(), &mut bytes_len)
        };
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if text.starts_with("http://") || text.starts_with("https://") {
            Some(text)
        } else {
            None
        }
    }

    enum Access<'route> {
        System,
        Direct,
        OriginOnly,
        Proxy(&'route str),
        Tunnel(&'route str),
    }

    struct Connection {
        conn: HNet,
        _session: HNet,
        _tunnel: Option<crate::network_acceleration::PreferredConnectTunnel>,
    }

    struct Client<'url> {
        url: &'url str,
        route: RouteDecision,
        prefer_origin: bool,
        connection: Option<Rc<Connection>>,
    }

    struct OpenedResponse {
        req: HNet,
        _connection: Rc<Connection>,
        status: u32,
        final_url: String,
        content_type: String,
        content_disposition: Option<String>,
        content_length: u64,
        content_range: Option<String>,
        etag: String,
    }

    fn prefer_bing_origin(url: &str, mode: &str) -> bool {
        mode == "auto" && url.strip_prefix("https://www.bing.com/th?id=OHR.")
            .and_then(|name| name.strip_suffix("_UHD.jpg"))
            .is_some_and(|name| !name.is_empty() && name.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
            }))
    }

    impl<'url> Client<'url> {
        fn new(url: &'url str) -> Self {
            let (route, mode) = resolve_route_and_mode(url);
            let prefer_origin = route == RouteDecision::SystemProxy && prefer_bing_origin(url, mode);
            Self { url, route, prefer_origin, connection: None }
        }

        fn fallback_from_origin(&mut self) {
            if self.prefer_origin {
                self.connection = None;
                self.prefer_origin = false;
                harbor_app_preferences::runtime_log::info("wallpaper-download", "Bing 原图直连不可用，改用系统网络");
            }
            if let RouteDecision::CloudflareTunnel { fallback_no_proxy, .. } = self.route {
                self.connection = None;
                self.route = if fallback_no_proxy { RouteDecision::DirectNoProxy } else { RouteDecision::SystemProxy };
                let route = if fallback_no_proxy { "默认直连" } else { "系统网络" };
                harbor_app_preferences::runtime_log::info("wallpaper-download", format!("优选线路未返回有效内容，本次连接改用{route}"));
            }
        }

        fn get(
            &mut self,
            referer: Option<&str>,
            range_header: Option<&str>,
            connect_ms: i32,
            recv_ms: i32,
        ) -> Result<OpenedResponse, String> {
            if self.prefer_origin {
                if let Ok(response) = open_request_at(
                    self.url, None, range_header, connect_ms.min(2000), recv_ms.min(4000),
                    Access::OriginOnly, "GET", &mut self.connection,
                ) {
                    if matches!(response.status, 200 | 206)
                        && response.content_type.to_ascii_lowercase().starts_with("image/")
                    {
                        return Ok(response);
                    }
                }
                self.fallback_from_origin();
            }
            let access = match &self.route {
                RouteDecision::CloudflareTunnel { ip, fallback_no_proxy } => {
                    if let Ok(response) = open_request_at(
                        self.url, referer, range_header, connect_ms.min(3000), recv_ms.min(5000),
                        Access::Tunnel(ip), "GET", &mut None,
                    ) {
                        if matches!(response.status, 200 | 206) && !is_html_or_text_page(&response.content_type) {
                            return Ok(response);
                        }
                    }
                    let direct = *fallback_no_proxy;
                    self.fallback_from_origin();
                    if direct { Access::Direct } else { Access::System }
                }
                RouteDecision::CustomProxy { proxy } => Access::Proxy(proxy),
                RouteDecision::DirectNoProxy => Access::Direct,
                RouteDecision::SystemProxy => Access::System,
            };
            let result = open_request_at(
                self.url, referer, range_header, connect_ms, recv_ms,
                access, "GET", &mut self.connection,
            );
            if result.is_err() {
                self.connection = None;
                if matches!(self.route, RouteDecision::DirectNoProxy | RouteDecision::SystemProxy) {
                    crate::network_acceleration::maybe_trigger_auto_scan(self.url);
                }
            }
            result
        }
    }

    fn connect(
        https: bool, host: &str, port: u16, connect_ms: i32, access: &Access<'_>,
    ) -> Result<Connection, String> {
        use windows_sys::Win32::Networking::WinHttp::{
            WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
        };
        let ua = wide(BROWSER_UA);
        let tunnel = match access {
            Access::Tunnel(ip) if https && port == 443 => Some(
                crate::network_acceleration::PreferredConnectTunnel::start(
                    host,
                    ip,
                    connect_ms.max(800) as u64,
                )?,
            ),
            Access::Tunnel(_) => return Err("优选线路仅支持标准 HTTPS 443 端口".into()),
            _ => None,
        };
        let proxy_w = match access {
            Access::Proxy(spec) => Some(wide(spec)),
            _ => tunnel.as_ref().map(|item| wide(&item.proxy_spec())),
        };
        let (access_type, proxy_ptr) = match &proxy_w {
            Some(spec) => (WINHTTP_ACCESS_TYPE_NAMED_PROXY, spec.as_ptr()),
            None if matches!(access, Access::Direct | Access::OriginOnly) => (WINHTTP_ACCESS_TYPE_NO_PROXY, null()),
            None => (crate::network_acceleration::system_access_type(), null()),
        };
        let session = HNet(unsafe {
            WinHttpOpen(ua.as_ptr(), access_type, proxy_ptr, null(), 0)
        });
        if session.0.is_null() {
            return Err("初始化 WinHTTP 会话失败".into());
        }
        let host_w = wide(host);
        let conn = HNet(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) });
        if conn.0.is_null() {
            return Err(format!("连接下载源失败：{host}"));
        }
        Ok(Connection { conn, _session: session, _tunnel: tunnel })
    }

    #[allow(clippy::too_many_arguments)]
    fn open_request_at(
        url: &str, referer: Option<&str>, range_header: Option<&str>,
        connect_ms: i32, recv_ms: i32, access: Access<'_>,
        method: &str, cached: &mut Option<Rc<Connection>>,
    ) -> Result<OpenedResponse, String> {
        use windows_sys::Win32::Networking::WinHttp::{
            WinHttpSetOption, WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        };
        let (https, host, port, path) = parse_url(url)?;
        if cached.is_none() {
            *cached = Some(Rc::new(connect(
                https, &host, port, connect_ms, &access,
            )?));
        }
        let connection = cached.as_ref().unwrap();
        let verb = wide(method);
        let path_w = wide(&path);
        let flags = if https { WINHTTP_FLAG_SECURE } else { 0 };
        let req = HNet(unsafe {
            WinHttpOpenRequest(
                connection.conn.0,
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
        if matches!(access, Access::Tunnel(_) | Access::OriginOnly) {
            let mut redirects = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            if unsafe { WinHttpSetOption(req.0, WINHTTP_OPTION_REDIRECT_POLICY,
                (&mut redirects as *mut u32).cast(), 4) } == 0 {
                return Err("无法限制优选线路的重定向".into());
            }
        }
        unsafe {
            WinHttpSetTimeouts(req.0, connect_ms, connect_ms, connect_ms.max(1000), recv_ms);
        }
        let mut hdr = String::from("Accept: */*\r\nAccept-Encoding: identity\r\n");
        if let Some(rf) = referer.filter(|s| !s.trim().is_empty()) {
            hdr.push_str(&format!("Referer: {}\r\n", rf.trim()));
        }
        if let Some(rng) = range_header.filter(|s| !s.trim().is_empty()) {
            hdr.push_str(&format!("Range: {}\r\n", rng.trim()));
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
            return Err(format!("下载源无响应或连接中断（{host}，Windows 错误 {}）", unsafe {
                windows_sys::Win32::Foundation::GetLastError()
            }));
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
        let final_url = query_final_url(req.0).unwrap_or_else(|| url.to_string());
        let content_type = query_header_string(req.0, WINHTTP_QUERY_CONTENT_TYPE).unwrap_or_default();
        let content_disposition = query_header_string(req.0, WINHTTP_QUERY_CONTENT_DISPOSITION);
        let content_length = query_header_string(req.0, WINHTTP_QUERY_CONTENT_LENGTH)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let content_range = query_header_string(req.0, WINHTTP_QUERY_CONTENT_RANGE);
        let etag = extract_resume_validator(
            query_optional_header_string(req.0, WINHTTP_QUERY_ETAG).as_deref(),
            query_optional_header_string(req.0, WINHTTP_QUERY_LAST_MODIFIED).as_deref(),
        );

        Ok(OpenedResponse {
            req,
            _connection: Rc::clone(connection),
            status,
            final_url,
            content_type,
            content_disposition,
            content_length,
            content_range,
            etag,
        })
    }

    fn query_custom_header_string(req: *mut std::ffi::c_void, name: &str) -> Option<String> {
        use windows_sys::Win32::Networking::WinHttp::WINHTTP_QUERY_CUSTOM;
        let name_w = wide(name);
        let mut bytes_len = 0u32;
        unsafe {
            WinHttpQueryHeaders(
                req,
                WINHTTP_QUERY_CUSTOM,
                name_w.as_ptr(),
                null_mut(),
                &mut bytes_len,
                null_mut(),
            );
        }
        if bytes_len == 0 || bytes_len > 2048 {
            return None;
        }
        let u16_len = (bytes_len as usize).div_ceil(2) + 1;
        let mut buf = vec![0u16; u16_len];
        let ok = unsafe {
            WinHttpQueryHeaders(
                req,
                WINHTTP_QUERY_CUSTOM,
                name_w.as_ptr(),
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

    pub(super) fn probe_route(host: &str, ip: &str) -> Result<(u64, String), String> {
        let start = std::time::Instant::now();
        let response = open_request_at(&format!("https://{host}/"), None, None,
            2500, 3000, Access::Tunnel(ip), "HEAD", &mut None)?;
        let status_ok = (200..300).contains(&response.status)
            || response.status == 301
            || response.status == 302;
        if !status_ok
            || !query_header_string(response.req.0,
                windows_sys::Win32::Networking::WinHttp::WINHTTP_QUERY_SERVER)
                .is_some_and(|server| server.eq_ignore_ascii_case("cloudflare"))
        {
            return Err(format!("该线路未通过站点验证（HTTP {}）", response.status));
        }
        let colo = query_custom_header_string(response.req.0, "CF-RAY")
            .and_then(|ray| ray.rsplit('-').next().map(|part| part.to_string()))
            .unwrap_or_default();
        Ok((start.elapsed().as_millis() as u64, colo))
    }

    fn is_html_or_text_page(content_type: &str) -> bool {
        let low = content_type.to_ascii_lowercase();
        low.starts_with("text/html") || low.starts_with("text/plain")
    }

    fn is_terminal_http_status(status: u32) -> bool {
        matches!(status, 400 | 401 | 403 | 404 | 410 | 451)
    }

    fn commit_download(part: &Path, target: &Path, control: &DownloadControl) -> Result<(), String> {
        if !control.keep_existing {
            return std::fs::rename(part, target).map_err(|error| format!("落盘重命名失败：{error}"));
        }
        use std::os::windows::ffi::OsStrExt;
        let from: Vec<_> = part.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<_> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(from.as_ptr(), to.as_ptr()) } != 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            return Err("同名文件已存在，原文件已保留，请换一个名称".into());
        }
        Err(format!("保存壁纸失败：{error}"))
    }

    fn stream_open_response_to_file<F: FnMut(DownloadProgress)>(
        resp: OpenedResponse,
        final_dest: &Path,
        control: &DownloadControl,
        on_progress: &mut F,
    ) -> Result<DownloadOutcome, String> {
        let total = match resp.status {
            200 => resp.content_length,
            206 => match resp.content_range.as_deref().and_then(parse_content_range_total) {
                Some((0, end, size)) if end + 1 == size
                    && (resp.content_length == 0 || resp.content_length == size) => size,
                _ => return Err("源站未返回完整的壁纸文件".into()),
            },
            status => return Err(format!("下载失败：HTTP {status}")),
        };
        let part_path = part_path_for(final_dest);
        let _ = std::fs::remove_file(resume_meta_path_for(final_dest));
        let mut file = std::fs::File::create(&part_path)
            .map_err(|e| format!("创建临时下载文件失败：{e}"))?;
        let mut buf = vec![0u8; IO_BUF_SIZE];
        let mut received = 0u64;
        let mut speed = SpeedEstimator::new();
        loop {
            if control.is_canceled() {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Ok(DownloadOutcome::Canceled);
            }
            if control.is_paused() {
                drop(file);
                return Ok(DownloadOutcome::Paused {
                    received_bytes: received,
                    total_bytes: total,
                });
            }
            let mut avail = 0u32;
            if unsafe { WinHttpQueryDataAvailable(resp.req.0, &mut avail) } == 0 {
                let _ = std::fs::remove_file(&part_path);
                return Err("下载流读取中断".into());
            }
            if avail == 0 {
                break;
            }
            let take = (avail as usize).min(buf.len());
            let mut read = 0u32;
            if unsafe {
                WinHttpReadData(resp.req.0, buf.as_mut_ptr().cast(), take as u32, &mut read)
            } == 0
            {
                let _ = std::fs::remove_file(&part_path);
                return Err("下载流传输断开".into());
            }
            if read == 0 {
                break;
            }
            if let Err(e) = file.write_all(&buf[..read as usize]) {
                let _ = std::fs::remove_file(&part_path);
                return Err(format!("写入磁盘失败：{e}"));
            }
            received += read as u64;
            let spd = speed.record(read as u64);
            on_progress(DownloadProgress {
                received_bytes: received,
                total_bytes: total,
                speed_bytes_per_sec: spd,
                connections: 1,
                resumed: false,
            });
        }
        let _ = file.flush();
        drop(file);
        if received == 0 || (total > 0 && received != total) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("下载不完整（已接收 {received}/{total} 字节）"));
        }
        commit_download(&part_path, final_dest, control)?;
        on_progress(DownloadProgress {
            received_bytes: received,
            total_bytes: total.max(received),
            speed_bytes_per_sec: 0,
            connections: 1,
            resumed: false,
        });
        Ok(DownloadOutcome::Completed(final_dest.to_path_buf()))
    }

    fn retry_wait(millis: u64, control: &DownloadControl, abort: Option<&AtomicBool>) {
        let until = Instant::now() + Duration::from_millis(millis);
        while !control.is_stopped() && !abort.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(50)));
        }
    }

    fn download_single_stream_with_retry<F: FnMut(DownloadProgress)>(
        mut client: Client<'_>,
        reason: &str,
        referer: Option<&str>,
        dest: &Path,
        opts: &DownloadOptions,
        control: &DownloadControl,
        stall_since: Instant,
        on_progress: &mut F,
    ) -> Result<DownloadOutcome, String> {
        let mut last_err = reason.to_string();
        let mut last_progress_at = stall_since;
        let max_attempts = opts.max_chunk_retries.clamp(1, 3);
        for attempt in 1..=max_attempts {
            if control.is_canceled() {
                return Ok(DownloadOutcome::Canceled);
            }
            if control.is_paused() {
                return Ok(DownloadOutcome::Paused {
                    received_bytes: 0,
                    total_bytes: 0,
                });
            }
            let elapsed_no_progress = last_progress_at.elapsed();
            let remaining_ms = NO_PROGRESS_LIMIT
                .saturating_sub(elapsed_no_progress)
                .as_millis() as i32;
            if remaining_ms < 1000 {
                last_err = format!("连续 {} 秒无新数据 · {last_err}", NO_PROGRESS_LIMIT.as_secs());
                break;
            }
            let connect_ms = remaining_ms.min(SINGLE_CONNECT_TIMEOUT_MS);
            let recv_ms = remaining_ms.min(SINGLE_RECEIVE_TIMEOUT_MS);
            let stage = format!("单连接尝试 {attempt}/{max_attempts}，等待响应 · {last_err}");
            control.set_stage(&stage);
            harbor_app_preferences::runtime_log::info("wallpaper-download", &stage);
            match client.get(referer, None, connect_ms, recv_ms) {
                Ok(resp) => {
                    if !(200..300).contains(&resp.status) {
                        let err = format!("下载失败：HTTP {}", resp.status);
                        if is_terminal_http_status(resp.status) {
                            return Err(err);
                        }
                        last_err = err;
                    } else if is_html_or_text_page(&resp.content_type) {
                        return Err(format!(
                            "该下载地址返回了网页而非壁纸原文件（{}），已跳过保存",
                            resp.content_type
                        ));
                    } else {
                        let final_dest = resolve_final_dest(
                            dest,
                            &resp.content_type,
                            resp.content_disposition.as_deref(),
                        );
                        control.bind_target(&final_dest)?;
                        control.set_stage(&format!("单连接尝试 {attempt}/{max_attempts}，等待首块数据"));
                        let mut last_received = 0u64;
                        let mut tracked_progress = |p: DownloadProgress| {
                            if p.received_bytes > last_received {
                                last_received = p.received_bytes;
                                last_progress_at = Instant::now();
                            }
                            on_progress(p);
                        };
                        match stream_open_response_to_file(
                            resp,
                            &final_dest,
                            control,
                            &mut tracked_progress,
                        ) {
                            Ok(outcome) => return Ok(outcome),
                            Err(error) => {
                                client.fallback_from_origin();
                                last_err = error;
                            }
                        }
                    }
                }
                Err(e) => last_err = e,
            }
            if attempt < max_attempts && !control.is_stopped() {
                let remaining_after = NO_PROGRESS_LIMIT
                    .saturating_sub(last_progress_at.elapsed())
                    .as_millis() as u64;
                if remaining_after < 1000 {
                    last_err = format!("连续 {} 秒无新数据 · {last_err}", NO_PROGRESS_LIMIT.as_secs());
                    break;
                }
                client.connection = None;
                let wait = (opts.retry_base_delay_ms * attempt as u64)
                    .min(3000)
                    .min(remaining_after.saturating_sub(1000));
                control.set_stage(&format!("{last_err} · {wait} 毫秒后重试"));
                retry_wait(wait, control, None);
            }
        }
        if control.is_canceled() {
            return Ok(DownloadOutcome::Canceled);
        }
        if control.is_paused() {
            return Ok(DownloadOutcome::Paused { received_bytes: 0, total_bytes: 0 });
        }
        Err(format!("单连接尝试 {max_attempts} 次仍未完成：{last_err}"))
    }

    enum ChunkError {
        Stopped,
        RangeIgnored,
        Terminal(String),
        Transient(String),
    }

    struct ActiveChunk {
        root_index: usize,
        start: u64,
        end: u64,
        written: u64,
        in_flight: u64,
        speed_bps: u64,
        last_speed_check: Instant,
        last_speed_written: u64,
        started_at: Instant,
        splittable: bool,
    }

    impl ActiveChunk {
        fn new(task: &ChunkTask, splittable: bool) -> Self {
            let now = Instant::now();
            Self {
                root_index: task.index,
                start: task.start,
                end: task.end,
                written: task.written,
                in_flight: 0,
                speed_bps: 0,
                last_speed_check: now,
                last_speed_written: task.written,
                started_at: now,
                splittable,
            }
        }

        fn remain(&self) -> u64 {
            if self.end < self.start {
                return 0;
            }
            let total = self.end - self.start + 1;
            total.saturating_sub(self.written.saturating_add(self.in_flight))
        }
    }

    fn try_steal_slow_chunk(
        slots: &Mutex<Vec<Option<ActiveChunk>>>,
        root_remaining_parts: &Mutex<Vec<usize>>,
        opts: &DownloadOptions,
    ) -> Option<ChunkTask> {
        let min_steal = opts.steal_min_chunk_bytes.max(16 * 1024);
        let threshold_ms = opts.steal_threshold_ms.max(100);
        let mut guard = slots.lock().ok()?;
        let mut victim_idx: Option<usize> = None;
        let mut best_remain_ms = 0u64;
        let mut best_remain_bytes = 0u64;

        for (slot_idx, slot_opt) in guard.iter().enumerate() {
            let Some(slot) = slot_opt.as_ref() else {
                continue;
            };
            if !slot.splittable {
                continue;
            }
            let remain = slot.remain();
            if remain < min_steal.saturating_mul(2) {
                continue;
            }
            let elapsed = slot.started_at.elapsed().as_millis() as u64;
            let est_ms = if slot.speed_bps > 0 {
                remain.saturating_mul(1000) / slot.speed_bps
            } else if elapsed >= 200 && slot.written > 0 {
                remain.saturating_mul(elapsed) / slot.written
            } else if elapsed >= threshold_ms {
                threshold_ms.saturating_add(1000)
            } else {
                continue;
            };
            if est_ms > threshold_ms
                && (est_ms > best_remain_ms
                    || (est_ms == best_remain_ms && remain > best_remain_bytes))
            {
                best_remain_ms = est_ms;
                best_remain_bytes = remain;
                victim_idx = Some(slot_idx);
            }
        }

        let victim_idx = victim_idx?;
        let victim = guard[victim_idx].as_mut()?;
        let remain = victim.remain();
        if remain < min_steal.saturating_mul(2) {
            return None;
        }
        let steal_bytes = remain / 2;
        let new_end = victim.end;
        let new_start = new_end.saturating_sub(steal_bytes).saturating_add(1);
        if new_start <= victim.start.saturating_add(victim.written).saturating_add(victim.in_flight) {
            return None;
        }
        let root_index = victim.root_index;
        if let Ok(mut parts) = root_remaining_parts.lock() {
            parts[root_index] = parts[root_index].saturating_add(1);
        } else {
            return None;
        }
        victim.end = new_start - 1;
        Some(ChunkTask {
            index: root_index,
            start: new_start,
            end: new_end,
            written: 0,
        })
    }

    fn help_slow_worker(
        slots: &Mutex<Vec<Option<ActiveChunk>>>,
        root_parts: &Mutex<Vec<usize>>,
        opts: &DownloadOptions,
        control: &DownloadControl,
        abort: &AtomicBool,
    ) -> Option<ChunkTask> {
        let minimum = opts.steal_min_chunk_bytes.max(16 * 1024).saturating_mul(2);
        let started = Instant::now();
        while !control.is_stopped() && !abort.load(Ordering::Relaxed) {
            if let Some(chunk) = try_steal_slow_chunk(slots, root_parts, opts) {
                return Some(chunk);
            }
            if started.elapsed() >= Duration::from_millis(250)
                || !slots.lock().ok()?.iter().flatten().any(|slot| {
                    slot.splittable && slot.remain() >= minimum && slot.started_at.elapsed() < Duration::from_millis(200)
                })
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_chunk_once(
        client: &mut Client<'_>,
        initial: Option<&OpenedResponse>,
        etag: &str,
        referer: Option<&str>,
        file: &std::fs::File,
        slots: &Mutex<Vec<Option<ActiveChunk>>>,
        worker_idx: usize,
        total_received: &AtomicU64,
        speed: &Mutex<SpeedEstimator>,
        abort: &AtomicBool,
        control: &DownloadControl,
        progress_cb: &Mutex<&mut (dyn FnMut(DownloadProgress) + Send)>,
        last_emit: &Mutex<Instant>,
        total_bytes: u64,
        connections: &AtomicU8,
        resumed: bool,
        allow_slow_reconnect: bool,
    ) -> Result<(), ChunkError> {
        if control.is_stopped() || abort.load(Ordering::Relaxed) {
            return Err(ChunkError::Stopped);
        }
        let (root_index, req_start, req_end) = {
            let guard = slots
                .lock()
                .map_err(|_| ChunkError::Terminal("分块状态锁异常".into()))?;
            let Some(slot) = guard.get(worker_idx).and_then(|s| s.as_ref()) else {
                return Ok(());
            };
            let req_start = slot.start + slot.written;
            if req_start > slot.end {
                return Ok(());
            }
            (slot.root_index, req_start, slot.end)
        };
        let requested;
        let resp = if let Some(response) = initial {
            response
        } else {
            let range_val = format!("bytes={req_start}-{req_end}");
            requested = client.get(referer, Some(&range_val), 8000, 12000)
                .map_err(ChunkError::Transient)?;
            &requested
        };

        if resp.status == 200 {
            return Err(ChunkError::RangeIgnored);
        }
        if resp.status != 206 {
            let msg = format!("分块下载失败：HTTP {}", resp.status);
            if is_terminal_http_status(resp.status) {
                return Err(ChunkError::Terminal(msg));
            }
            return Err(ChunkError::Transient(msg));
        }
        if is_html_or_text_page(&resp.content_type) {
            return Err(ChunkError::Terminal(format!(
                "下载分块返回网页内容（{}）",
                resp.content_type
            )));
        }
        if initial.is_none() && (resp.content_range.as_deref().and_then(parse_content_range_total)
            != Some((req_start, req_end, total_bytes))
            || (resp.content_length != 0 && resp.content_length != req_end - req_start + 1)
            || (!etag.is_empty() && resp.etag != etag))
        {
            return Err(ChunkError::RangeIgnored);
        }

        let mut buf = vec![0u8; IO_BUF_SIZE];
        let mut slow_window_start = Instant::now();
        let mut slow_window_bytes = 0u64;
        loop {
            if control.is_stopped() || abort.load(Ordering::Relaxed) {
                return Err(ChunkError::Stopped);
            }
            let remain_before_read = {
                let guard = slots
                    .lock()
                    .map_err(|_| ChunkError::Terminal("分块状态锁异常".into()))?;
                guard
                    .get(worker_idx)
                    .and_then(|s| s.as_ref())
                    .map(|s| s.remain())
                    .unwrap_or(0)
            };
            if remain_before_read == 0 {
                return Ok(());
            }
            let mut avail = 0u32;
            if unsafe { WinHttpQueryDataAvailable(resp.req.0, &mut avail) } == 0 {
                return Err(ChunkError::Transient("分块读取中断".into()));
            }
            if avail == 0 {
                break;
            }
            let take = (avail as usize).min(buf.len()).min(remain_before_read as usize);
            if take == 0 {
                return Ok(());
            }
            let mut read = 0u32;
            if unsafe {
                WinHttpReadData(resp.req.0, buf.as_mut_ptr().cast(), take as u32, &mut read)
            } == 0
            {
                return Err(ChunkError::Transient("分块连接断开".into()));
            }
            if read == 0 {
                break;
            }
            let (mut offset, effective, finished) = {
                let mut guard = slots
                    .lock()
                    .map_err(|_| ChunkError::Terminal("分块状态锁异常".into()))?;
                let Some(slot) = guard.get_mut(worker_idx).and_then(|s| s.as_mut()) else {
                    return Ok(());
                };
                let remain = slot.remain();
                if remain == 0 {
                    return Ok(());
                }
                let effective = (read as u64).min(remain);
                let write_offset = slot.start + slot.written;
                slot.in_flight = slot.in_flight.saturating_add(effective);
                let finished = effective == remain;
                (write_offset, effective, finished)
            };
            let mut slice = &buf[..effective as usize];
            let mut write_err: Option<ChunkError> = None;
            while !slice.is_empty() {
                match file.seek_write(slice, offset) {
                    Ok(0) => {
                        write_err = Some(ChunkError::Terminal("磁盘写入返回 0 字节".into()));
                        break;
                    }
                    Ok(n) => {
                        slice = &slice[n..];
                        offset += n as u64;
                    }
                    Err(e) => {
                        write_err = Some(ChunkError::Terminal(format!("写入磁盘失败：{e}")));
                        break;
                    }
                }
            }
            if let Some(err) = write_err {
                if let Ok(mut guard) = slots.lock() {
                    if let Some(slot) = guard.get_mut(worker_idx).and_then(|s| s.as_mut()) {
                        slot.in_flight = slot.in_flight.saturating_sub(effective);
                    }
                }
                return Err(err);
            }
            let still_remaining = {
                let mut guard = slots
                    .lock()
                    .map_err(|_| ChunkError::Terminal("分块状态锁异常".into()))?;
                if let Some(slot) = guard.get_mut(worker_idx).and_then(|s| s.as_mut()) {
                    slot.in_flight = slot.in_flight.saturating_sub(effective);
                    slot.written = slot.written.saturating_add(effective);
                    let elapsed = slot.last_speed_check.elapsed();
                    if elapsed >= Duration::from_millis(300) {
                        let delta = slot.written.saturating_sub(slot.last_speed_written);
                        let ms = elapsed.as_millis().max(1) as u64;
                        slot.speed_bps = delta.saturating_mul(1000) / ms;
                        slot.last_speed_check = Instant::now();
                        slot.last_speed_written = slot.written;
                    }
                    slot.remain()
                } else {
                    0
                }
            };
            slow_window_bytes = slow_window_bytes.saturating_add(effective);
            let rec = total_received.fetch_add(effective, Ordering::Relaxed) + effective;
            let cur_speed = speed
                .lock()
                .map(|mut s| s.record(effective))
                .unwrap_or(0);
            let should_emit = last_emit
                .lock()
                .map(|mut t| {
                    if rec == effective || t.elapsed() >= Duration::from_millis(200) {
                        *t = Instant::now();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if should_emit {
                if let Ok(mut cb) = progress_cb.lock() {
                    cb(DownloadProgress {
                        received_bytes: rec.min(total_bytes),
                        total_bytes,
                        speed_bytes_per_sec: cur_speed,
                        connections: connections.load(Ordering::Relaxed),
                        resumed,
                    });
                }
            }
            if allow_slow_reconnect
                && !finished
                && still_remaining > 0
                && slow_window_start.elapsed() >= Duration::from_secs(6)
            {
                if slow_window_bytes < 24 * 1024 {
                    return Err(ChunkError::Transient(format!(
                        "分块 #{} 连接停滞，自动重连续传",
                        root_index
                    )));
                }
                slow_window_start = Instant::now();
                slow_window_bytes = 0;
            }
            if finished || still_remaining == 0 {
                return Ok(());
            }
        }

        let (written, expected_len) = slots
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .get(worker_idx)
                    .and_then(|s| s.as_ref())
                    .map(|s| (s.written, s.end.saturating_sub(s.start) + 1))
            })
            .unwrap_or((0, 0));
        if written < expected_len {
            Err(ChunkError::Transient(format!(
                "分块 #{} 提前结束（{}/{}）",
                root_index, written, expected_len
            )))
        } else {
            Ok(())
        }
    }

    enum ParallelOutcome {
        Outcome(DownloadOutcome),
        FallbackSingle,
    }

    #[allow(clippy::too_many_arguments)]
    fn download_parallel_chunks<F: FnMut(DownloadProgress) + Send>(
        original_url: &str,
        client: Client<'_>,
        first_range: Option<(u64, OpenedResponse)>,
        referer: Option<&str>,
        final_dest: &Path,
        total_bytes: u64,
        etag: &str,
        opts: &DownloadOptions,
        control: &DownloadControl,
        on_progress: &mut F,
    ) -> Result<ParallelOutcome, String> {
        let part_path = part_path_for(final_dest);
        let meta_path = resume_meta_path_for(final_dest);
        let (chunk_size, all_chunks) = compute_chunk_plan(total_bytes, opts);
        let chunk_count = all_chunks.len();

        let (mut meta, resumed) = match load_valid_resume_meta(
            &meta_path,
            &part_path,
            original_url,
            total_bytes,
            etag,
            chunk_size,
            chunk_count,
        ) {
            Some(existing) => (existing, true),
            None => {
                let f = std::fs::File::create(&part_path)
                    .map_err(|e| format!("创建临时下载文件失败：{e}"))?;
                f.set_len(total_bytes)
                    .map_err(|e| format!("预分配临时文件空间失败：{e}"))?;
                drop(f);
                let fresh = ResumeMeta {
                    url: original_url.to_string(),
                    total_bytes,
                    etag: etag.to_string(),
                    chunk_size,
                    completed: vec![false; chunk_count],
                };
                save_resume_meta(&meta_path, &fresh);
                (fresh, false)
            }
        };

        let mut pending = VecDeque::new();
        let mut already_bytes = 0u64;
        let mut initial_remaining_parts = vec![0usize; chunk_count];
        for chunk in all_chunks {
            if meta.completed[chunk.index] {
                already_bytes += chunk.end - chunk.start + 1;
            } else {
                initial_remaining_parts[chunk.index] = 1;
                pending.push_back(chunk);
            }
        }

        let mut reserved = VecDeque::new();
        let mut initial = first_range.and_then(|(end, response)| {
            if resumed || pending.front()?.start != 0 {
                return None;
            }
            while pending.front().is_some_and(|task| task.start <= end) {
                let mut task = pending.pop_front()?;
                if task.end > end {
                    pending.push_front(ChunkTask { start: end + 1, ..task.clone() });
                    task.end = end;
                    initial_remaining_parts[task.index] += 1;
                }
                reserved.push_back(task);
            }
            Some(response)
        });
        let max_useful_workers = pending.len() + usize::from(initial.is_some());
        let single_range = pending.is_empty() && reserved.len() > 1;
        let limit = if single_range { reserved.len().min(3) } else { max_useful_workers };
        let worker_count = opts.max_connections.min(limit).clamp(1, 16);
        let connections = AtomicU8::new(if single_range { 1 } else { worker_count as u8 });

        on_progress(DownloadProgress {
            received_bytes: already_bytes,
            total_bytes,
            speed_bytes_per_sec: 0,
            connections: connections.load(Ordering::Relaxed),
            resumed,
        });

        let total_received = AtomicU64::new(already_bytes);
        if max_useful_workers > 0 {
            let queue = Mutex::new(pending);
            let reserved = Mutex::new(reserved);
            let active_slots: Mutex<Vec<Option<ActiveChunk>>> =
                Mutex::new((0..worker_count).map(|_| None).collect());
            let root_remaining_parts = Mutex::new(initial_remaining_parts);
            let meta_guard = Mutex::new(&mut meta);
            let speed = Mutex::new(SpeedEstimator::new());
            let abort = AtomicBool::new(false);
            let range_ignored = AtomicBool::new(false);
            let first_err: Mutex<Option<String>> = Mutex::new(None);
            let progress_cb: Mutex<&mut (dyn FnMut(DownloadProgress) + Send)> =
                Mutex::new(on_progress);
            let last_emit = Mutex::new(Instant::now());

            let final_url = client.url;
            let route = client.route.clone();
            let prefer_origin = client.prefer_origin;
            let mut primary = Some(client);
            std::thread::scope(|scope| {
                let mut gates = Vec::new();
                for worker_idx in (0..worker_count).rev() {
                    let queue_ref = &queue;
                    let reserved_ref = &reserved;
                    let connections_ref = &connections;
                    let active_slots_ref = &active_slots;
                    let root_parts_ref = &root_remaining_parts;
                    let meta_guard_ref = &meta_guard;
                    let speed_ref = &speed;
                    let abort_ref = &abort;
                    let range_ignored_ref = &range_ignored;
                    let first_err_ref = &first_err;
                    let progress_cb_ref = &progress_cb;
                    let last_emit_ref = &last_emit;
                    let total_received_ref = &total_received;
                    let part_path_ref = &part_path;
                    let meta_path_ref = &meta_path;
                    let standby = single_range && worker_idx > 0;
                    let gate = standby.then(|| {
                        let (signal, receiver) = mpsc::channel::<()>();
                        gates.push(signal);
                        receiver
                    });
                    let worker = move |mut client: Client<'_>, mut response: Option<OpenedResponse>| {
                        if let Some(gate) = gate {
                            let window = opts.steal_threshold_ms.max(200);
                            let mut last = 0;
                            loop {
                                if !matches!(gate.recv_timeout(Duration::from_millis(window)), Err(mpsc::RecvTimeoutError::Timeout))
                                    || abort_ref.load(Ordering::Relaxed) || control.is_stopped()
                                    || reserved_ref.lock().map_or(true, |tasks| tasks.is_empty())
                                {
                                    return;
                                }
                                let received = total_received_ref.load(Ordering::Relaxed);
                                let rate = received.saturating_sub(last).saturating_mul(1000) / window;
                                if rate < 512 * 1024 && total_bytes.saturating_sub(received) > rate * 3 {
                                    break;
                                }
                                last = received;
                            }
                        }
                        let mut assisting = false;
                        let file = match OpenOptions::new().write(true).open(part_path_ref) {
                            Ok(f) => f,
                            Err(e) => {
                                if let Ok(mut g) = first_err_ref.lock() {
                                    if g.is_none() {
                                        *g = Some(format!("打开分块写入句柄失败：{e}"));
                                    }
                                }
                                abort_ref.store(true, Ordering::Relaxed);
                                return;
                            }
                        };

                        loop {
                            if control.is_stopped() || abort_ref.load(Ordering::Relaxed) {
                                break;
                            }
                            let mut splittable = true;
                            let next = if worker_idx == 0 || standby {
                                reserved_ref.lock().ok().and_then(|mut tasks| {
                                    if standby {
                                        tasks.pop_back()
                                    } else {
                                        let task = tasks.pop_front();
                                        splittable = tasks.is_empty() || response.is_none();
                                        task
                                    }
                                })
                            } else {
                                None
                            };
                            if next.is_none() {
                                response = None;
                            } else if standby && !assisting {
                                connections_ref.fetch_add(1, Ordering::Relaxed);
                                assisting = true;
                            }
                            let task = match next.or_else(|| queue_ref
                                .lock()
                                .ok()
                                .and_then(|mut queue| queue.pop_front()))
                                .or_else(|| {
                                    help_slow_worker(
                                        active_slots_ref,
                                        root_parts_ref,
                                        opts,
                                        control,
                                        abort_ref,
                                    )
                                }) {
                                Some(t) => t,
                                None => break,
                            };

                            let root_index = task.index;
                            if let Ok(mut guard) = active_slots_ref.lock() {
                                guard[worker_idx] = Some(ActiveChunk::new(&task, splittable));
                            }

                            let mut done = false;
                            let mut last_chunk_err = String::new();
                            let max_attempts = opts.max_chunk_retries.max(1);
                            let mut stagnant_attempts = 0usize;
                            let mut total_rounds = 0usize;
                            let max_total_rounds = (max_attempts * 3).max(12);
                            while stagnant_attempts < max_attempts && total_rounds < max_total_rounds {
                                if control.is_stopped() || abort_ref.load(Ordering::Relaxed) {
                                    break;
                                }
                                total_rounds += 1;
                                let written_before = active_slots_ref
                                    .lock()
                                    .ok()
                                    .and_then(|g| g[worker_idx].as_ref().map(|s| s.written))
                                    .unwrap_or(0);
                                match fetch_chunk_once(
                                    &mut client,
                                    response.as_ref(),
                                    etag,
                                    referer,
                                    &file,
                                    active_slots_ref,
                                    worker_idx,
                                    total_received_ref,
                                    speed_ref,
                                    abort_ref,
                                    control,
                                    progress_cb_ref,
                                    last_emit_ref,
                                    total_bytes,
                                    connections_ref,
                                    resumed,
                                    stagnant_attempts + 1 < max_attempts
                                        && total_rounds < max_total_rounds,
                                ) {
                                    Ok(()) => {
                                        done = true;
                                        break;
                                    }
                                    Err(ChunkError::Stopped) => {
                                        if let Ok(mut guard) = active_slots_ref.lock() {
                                            guard[worker_idx] = None;
                                        }
                                        return;
                                    }
                                    Err(ChunkError::RangeIgnored) => {
                                        if let Ok(mut guard) = active_slots_ref.lock() {
                                            guard[worker_idx] = None;
                                        }
                                        range_ignored_ref.store(true, Ordering::Relaxed);
                                        abort_ref.store(true, Ordering::Relaxed);
                                        return;
                                    }
                                    Err(ChunkError::Terminal(msg)) => {
                                        if let Ok(mut guard) = active_slots_ref.lock() {
                                            guard[worker_idx] = None;
                                        }
                                        if let Ok(mut g) = first_err_ref.lock() {
                                            if g.is_none() {
                                                *g = Some(msg);
                                            }
                                        }
                                        abort_ref.store(true, Ordering::Relaxed);
                                        return;
                                    }
                                    Err(ChunkError::Transient(msg)) => {
                                        response = None;
                                        client.fallback_from_origin();
                                        last_chunk_err = msg;
                                        let written_after = active_slots_ref
                                            .lock()
                                            .ok()
                                            .and_then(|g| g[worker_idx].as_ref().map(|s| s.written))
                                            .unwrap_or(written_before);
                                        if written_after > written_before + 16 * 1024 {
                                            stagnant_attempts = 0;
                                        } else {
                                            stagnant_attempts += 1;
                                        }
                                        if stagnant_attempts < max_attempts
                                            && total_rounds < max_total_rounds
                                            && !control.is_stopped()
                                            && !abort_ref.load(Ordering::Relaxed)
                                        {
                                            if total_rounds > 1 || written_after == written_before {
                                                let wait = (opts.retry_base_delay_ms
                                                    * stagnant_attempts.max(1) as u64).min(2500);
                                                retry_wait(wait, control, Some(abort_ref));
                                            }
                                        }
                                    }
                                }
                            }

                            if let Ok(mut guard) = active_slots_ref.lock() {
                                guard[worker_idx] = None;
                            }

                            if done {
                                let root_finished = root_parts_ref
                                    .lock()
                                    .map(|mut parts| {
                                        parts[root_index] = parts[root_index].saturating_sub(1);
                                        parts[root_index] == 0
                                    })
                                    .unwrap_or(false);
                                if root_finished {
                                    if let Ok(mut mg) = meta_guard_ref.lock() {
                                        mg.completed[root_index] = true;
                                        save_resume_meta(meta_path_ref, &mg);
                                    }
                                }
                            } else if !control.is_stopped() && !abort_ref.load(Ordering::Relaxed) {
                                if let Ok(mut g) = first_err_ref.lock() {
                                    if g.is_none() {
                                        *g = Some(if last_chunk_err.is_empty() {
                                            format!("分块 #{} 重试耗尽", root_index)
                                        } else {
                                            last_chunk_err
                                        });
                                    }
                                }
                                abort_ref.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                    };
                    if worker_idx == 0 {
                        worker(primary.take().unwrap(), initial.take());
                    } else {
                        let route = route.clone();
                        scope.spawn(move || {
                            worker(Client { url: final_url, route, prefer_origin, connection: None }, None)
                        });
                    }
                }
            });

            if control.is_canceled() {
                cleanup_partial_files(final_dest);
                return Ok(ParallelOutcome::Outcome(DownloadOutcome::Canceled));
            }
            if control.is_paused() {
                let committed: u64 = meta
                    .completed
                    .iter()
                    .enumerate()
                    .filter(|(_, &d)| d)
                    .map(|(idx, _)| {
                        let s = idx as u64 * chunk_size;
                        let e = (s + chunk_size - 1).min(total_bytes - 1);
                        e - s + 1
                    })
                    .sum();
                return Ok(ParallelOutcome::Outcome(DownloadOutcome::Paused {
                    received_bytes: committed.min(total_bytes),
                    total_bytes,
                }));
            }
            if range_ignored.load(Ordering::Relaxed) {
                cleanup_partial_files(final_dest);
                return Ok(ParallelOutcome::FallbackSingle);
            }
            if let Some(err) = first_err.into_inner().ok().flatten() {
                return Err(err);
            }
        }

        if !meta.completed.iter().all(|&done| done) {
            return Err("部分分块未完成，可在下载中心点击继续断点续传".into());
        }
        let actual_len = std::fs::metadata(&part_path)
            .map_err(|e| format!("校验临时文件失败：{e}"))?
            .len();
        if actual_len != total_bytes {
            return Err(format!("文件体积校验不一致（{actual_len}/{total_bytes}）"));
        }

        commit_download(&part_path, final_dest, control)?;
        let _ = std::fs::remove_file(&meta_path);

        let _ = total_received.load(Ordering::Relaxed);
        on_progress(DownloadProgress {
            received_bytes: total_bytes,
            total_bytes,
            speed_bytes_per_sec: 0,
            connections: connections.load(Ordering::Relaxed),
            resumed,
        });
        Ok(ParallelOutcome::Outcome(DownloadOutcome::Completed(
            final_dest.to_path_buf(),
        )))
    }

    #[cfg(test)]
    #[test]
    fn daily_origin_is_scoped_to_automatic_public_bing_images() {
        let url = "https://www.bing.com/th?id=OHR.Example_ZH-CN123_UHD.jpg";
        assert!(prefer_bing_origin(url, "auto"));
        assert!(!prefer_bing_origin(url, "custom-proxy"));
        assert!(!prefer_bing_origin(url, "cloudflare-direct"));
        for other in [
            url.replace("https:", "http:"),
            url.replace(".com/", ".com.example/"),
            url.replace("_UHD", "&extra=x_UHD"),
            url.replace("_UHD", "_800x480"),
            format!("{url}&token=123"),
        ] {
            assert!(!prefer_bing_origin(&other, "auto"));
        }
    }

    #[cfg(test)]
    #[test]
    fn origin_redirect_retries_original_url_on_a_fresh_connection() {
        use std::{io::Read, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/daily.jpg", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for attempt in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut bytes = [0; 4096];
                let length = stream.read(&mut bytes).unwrap();
                let headers = String::from_utf8_lossy(&bytes[..length]).to_ascii_lowercase();
                assert!(headers.starts_with("get /daily.jpg "));
                assert!(headers.contains("range: bytes=0-7"));
                assert_eq!(headers.contains("referer:"), attempt == 1);
                if attempt == 0 {
                    stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /wrong\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                } else {
                    stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-7/8\r\nContent-Type: image/jpeg\r\nContent-Length: 8\r\nConnection: close\r\n\r\n12345678").unwrap();
                }
            }
        });
        let mut client = Client {
            url: &url, route: RouteDecision::DirectNoProxy, prefer_origin: true, connection: None,
        };
        let response = client.get(Some("https://www.bing.com/"), Some("bytes=0-7"), 2000, 2000).unwrap();
        assert_eq!(response.status, 206);
        assert!(!client.prefer_origin);
        server.join().unwrap();
    }

    pub fn download_file_with_options<F: FnMut(DownloadProgress) + Send>(
        url: &str,
        referer: Option<&str>,
        dest: &Path,
        opts: &DownloadOptions,
        control: &DownloadControl,
        mut on_progress: F,
    ) -> Result<DownloadOutcome, String> {
        if control.is_canceled() {
            return Ok(DownloadOutcome::Canceled);
        }
        if control.is_paused() {
            return Ok(DownloadOutcome::Paused {
                received_bytes: 0,
                total_bytes: 0,
            });
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建目标分类目录失败：{e}"))?;
        }

        let started = Instant::now();
        let last_progress_ms = AtomicU64::new(0);
        let prev_bytes = AtomicU64::new(0);
        let mut on_progress = |p: DownloadProgress| {
            let prev = prev_bytes.load(Ordering::Relaxed);
            if p.received_bytes > prev {
                prev_bytes.store(p.received_bytes, Ordering::Relaxed);
                last_progress_ms.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
            }
            on_progress(p);
        };
        let last_progress_instant = || {
            started + Duration::from_millis(last_progress_ms.load(Ordering::Relaxed))
        };
        let mut client = Client::new(url);
        let probe_end = if resume_meta_path_for(dest).is_file() && part_path_for(dest).is_file() {
            0
        } else {
            opts.chunk_max_bytes.max(opts.chunk_min_bytes).max(16 * 1024) - 1
        };
        let range = format!("bytes=0-{probe_end}");
        control.set_stage("检查分段下载支持，等待来源响应");
        let probe = client.get(referer, Some(&range), PROBE_CONNECT_TIMEOUT_MS, PROBE_RECEIVE_TIMEOUT_MS);
        let status = match &probe {
            Ok(response) => format!("HTTP {}", response.status),
            Err(error) => error.clone(),
        };
        harbor_app_preferences::runtime_log::info("wallpaper-download", format!(
            "Range 探测耗时 {} ms，{status}", started.elapsed().as_millis(),
        ));
        let probe = match probe {
            Ok(resp) => resp,
            Err(error) => {
                return download_single_stream_with_retry(
                    client,
                    &error,
                    referer,
                    dest,
                    opts,
                    control,
                    last_progress_instant(),
                    &mut on_progress,
                );
            }
        };

        if !(200..300).contains(&probe.status) {
            if is_terminal_http_status(probe.status) {
                return Err(format!("下载失败：HTTP {}", probe.status));
            }
            drop(probe);
            return download_single_stream_with_retry(
                client,
                &format!("分段请求返回 {status}"),
                referer,
                dest,
                opts,
                control,
                last_progress_instant(),
                &mut on_progress,
            );
        }
        if is_html_or_text_page(&probe.content_type) {
            return Err(format!(
                "该下载地址返回了网页而非壁纸原文件（{}），已跳过保存",
                probe.content_type
            ));
        }

        let final_dest = resolve_final_dest(
            dest,
            &probe.content_type,
            probe.content_disposition.as_deref(),
        );

        control.bind_target(&final_dest)?;
        let final_url = probe.final_url.clone();
        if probe.status == 206 {
            let range = probe.content_range.as_deref().and_then(parse_content_range_total);
            match range {
                Some((0, end, total)) if end == probe_end.min(total - 1)
                    && (probe.content_length == 0 || probe.content_length == end + 1)
                    && total >= opts.min_parallel_bytes && opts.max_connections > 1 =>
                {
                    let etag = probe.etag.clone();
                    let client = if final_url == url { client } else { Client::new(&final_url) };
                    let outcome = download_parallel_chunks(
                        url, client, (end > 0).then_some((end, probe)), referer,
                        &final_dest, total, &etag, opts, control, &mut on_progress,
                    )?;
                    if let ParallelOutcome::Outcome(out) = outcome {
                        return Ok(out);
                    }
                    return download_single_stream_with_retry(
                        Client::new(&final_url), "来源不再支持分段", referer, &final_dest, opts, control, last_progress_instant(), &mut on_progress,
                    );
                }
                Some((0, end, total)) if end + 1 == total => {}
                _ => {
                    drop(probe);
                    return download_single_stream_with_retry(
                        Client::new(&final_url), "来源返回的分段不完整", referer, &final_dest, opts, control, last_progress_instant(), &mut on_progress,
                    );
                }
            }
        }

        control.set_stage("来源已响应，等待首块数据");
        match stream_open_response_to_file(probe, &final_dest, control, &mut on_progress) {
            Ok(out) => Ok(out),
            Err(error) if !control.is_stopped() => {
                client.fallback_from_origin();
                client.connection = None;
                let retry = if final_url == url { client } else { Client::new(&final_url) };
                download_single_stream_with_retry(
                    retry, &error, referer, &final_dest, opts, control, last_progress_instant(), &mut on_progress,
                )
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(windows)]
pub(crate) fn probe_cloudflare_route(host: &str, ip: &str) -> Result<(u64, String), String> {
    win_impl::probe_route(host, ip)
}

#[cfg(windows)]
pub fn download_file_accelerated<F: FnMut(DownloadProgress) + Send>(
    url: &str,
    referer: Option<&str>,
    dest: &Path,
    control: &DownloadControl,
    mut on_progress: F,
) -> Result<DownloadOutcome, String> {
    let mut activity = harbor_activity_island::activities::Download::start(
        harbor_activity_island::activities::Source::Wallpaper, 0, 0,
    );
    let started = Instant::now();
    let mut connections = 0;
    let mut resumed = false;
    let outcome = win_impl::download_file_with_options(
        url,
        referer,
        dest,
        &DownloadOptions::default(),
        control,
        |progress| {
            connections = connections.max(progress.connections);
            resumed |= progress.resumed;
            activity.report(progress.received_bytes, progress.total_bytes);
            on_progress(progress);
        },
    );
    let status = match &outcome {
        Ok(DownloadOutcome::Completed(_)) => "完成",
        Ok(DownloadOutcome::Paused { .. }) => "暂停",
        Ok(DownloadOutcome::Canceled) => "取消",
        Err(_) => "失败",
    };
    harbor_app_preferences::runtime_log::info("wallpaper-download", format!(
        "{status}，总耗时 {} ms，峰值连接数 {connections}，续传 {resumed}", started.elapsed().as_millis(),
    ));
    outcome
}

#[cfg(not(windows))]
pub fn download_file_accelerated<F: FnMut(DownloadProgress) + Send>(
    _url: &str,
    _referer: Option<&str>,
    _dest: &Path,
    _control: &DownloadControl,
    _on_progress: F,
) -> Result<DownloadOutcome, String> {
    Err("仅支持 Windows 平台下载".into())
}

// ─────────────────────────────────────────────────────────────────────────────
// Persistent Download Center (Queue, Pause / Resume / Cancel, Disk Persistence)
// ─────────────────────────────────────────────────────────────────────────────

struct DownloadCenterState {
    tasks: Vec<DownloadTaskRecord>,
    controls: HashMap<String, Arc<DownloadControl>>,
}

const HISTORY_LIMIT: usize = 60;

fn unfinished(task: &DownloadTaskRecord) -> bool {
    matches!(task.status.as_str(), "downloading" | "queued" | "paused")
}

pub(super) fn same_download_target(target: &Path, other: &str) -> bool {
    let other = Path::new(other);
    let stem = |path: &Path| path.file_stem().map(|name| name.to_string_lossy().to_lowercase());
    if stem(target) != stem(other) {
        return false;
    }
    let (Some(left), Some(right)) = (target.parent(), other.parent()) else { return true };
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase(),
        _ => true,
    }
}

impl DownloadCenterState {
    fn retain_history(&mut self, mut remaining: usize) {
        self.tasks.retain(|task| {
            if unfinished(task) || self.controls.contains_key(&task.id) {
                return true;
            }
            if remaining == 0 {
                return false;
            }
            remaining -= 1;
            true
        });
    }

    fn require_free_target(&self, target: &Path, except: Option<&str>) -> Result<(), String> {
        if self.tasks.iter().any(|task| Some(task.id.as_str()) != except
            && (unfinished(task) || self.controls.contains_key(&task.id))
            && same_download_target(target, &task.target_path))
            || crate::wallpaper_storage::cloud_uses_target(target)?
        {
            return Err("保存名称已被其他下载任务使用，请稍后再试".into());
        }
        Ok(())
    }

    fn save(&mut self) -> Result<(), String> {
        self.retain_history(HISTORY_LIMIT);
        let path = store_file_path().ok_or("无法找到下载中心目录")?;
        let parent = path.parent().ok_or("无法找到下载中心目录")?;
        let json = serde_json::to_vec_pretty(&self.tasks).map_err(|error| error.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::create_dir_all(parent)
            .and_then(|()| std::fs::write(&tmp, json))
            .and_then(|()| std::fs::rename(&tmp, &path))
            .map_err(|error| format!("无法保存下载记录：{error}"))
    }
}

pub(super) fn with_unclaimed_target<Value>(
    target: &Path,
    action: impl FnOnce() -> Result<Value, String>,
) -> Result<Value, String> {
    let state = center_state()?;
    state.require_free_target(target, None)?;
    action()
}

pub(super) fn ensure_tasks_loaded() -> Result<(), String> {
    center_state().map(drop)
}

fn store_file_path() -> Option<PathBuf> {
    harbor_app_preferences::resolve_data_root_from_env()
        .map(|root| root.join("Wallpaper").join("download_tasks.json"))
}

fn load_persisted_tasks() -> Result<Vec<DownloadTaskRecord>, String> {
    let path = store_file_path().ok_or("无法找到下载中心目录")?;
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("无法读取下载记录：{error}")),
    };
    let mut list: Vec<DownloadTaskRecord> = serde_json::from_str(&raw)
        .map_err(|error| format!("无法解析下载记录，已保留下载分片：{error}"))?;
    for task in &mut list {
        if unfinished(task) {
            task.status = "paused".to_string();
            task.speed_bytes_per_sec = 0;
            task.connections = 0;
        }
    }
    Ok(list)
}

fn center_state() -> Result<std::sync::MutexGuard<'static, DownloadCenterState>, String> {
    static CENTER: OnceLock<Mutex<DownloadCenterState>> = OnceLock::new();
    if CENTER.get().is_none() {
        let mut state = DownloadCenterState { tasks: load_persisted_tasks()?, controls: HashMap::new() };
        state.retain_history(HISTORY_LIMIT);
        let _ = CENTER.set(Mutex::new(state));
    }
    CENTER.get().unwrap().lock().map_err(|_| "下载中心状态锁异常".into())
}

pub fn download_center_snapshot() -> DownloadCenterSnapshot {
    let Ok(st) = center_state() else {
        return DownloadCenterSnapshot::default();
    };
    let mut active_count = 0usize;
    let mut paused_count = 0usize;
    let mut done_count = 0usize;
    for t in &st.tasks {
        match t.status.as_str() {
            "downloading" | "queued" => active_count += 1,
            "paused" => paused_count += 1,
            "done" => done_count += 1,
            _ => {}
        }
    }
    DownloadCenterSnapshot {
        tasks: st.tasks.clone(),
        active_count,
        paused_count,
        done_count,
    }
}

pub fn register_or_update_task(record: DownloadTaskRecord, control: Option<Arc<DownloadControl>>) -> Result<(), String> {
    let mut st = center_state()?;
    let id = record.id.clone();
    st.require_free_target(Path::new(&record.target_path), Some(&id))?;
    if st.tasks.iter().any(|task| task.id != record.id
        && (unfinished(task) || st.controls.contains_key(&task.id))
        && task.item_id == record.item_id)
    {
        return Err("壁纸或保存名称已被其他任务使用，请查看下载中心".into());
    }
    let starting = control.is_some();
    if let Some(ctrl) = control {
        if st.controls.contains_key(&record.id) {
            return Err("下载任务仍在收尾，请稍后重试".into());
        }
        st.controls.insert(record.id.clone(), ctrl);
    } else if !st.controls.get(&record.id).is_some_and(|ctrl| !ctrl.is_stopped()) {
        return Err("该任务已停止".into());
    }
    let previous = if let Some(existing) = st.tasks.iter_mut().find(|task| task.id == record.id) {
        Some(std::mem::replace(existing, record))
    } else {
        st.tasks.insert(0, record);
        None
    };
    if let Err(error) = st.save() {
        if starting {
            st.controls.remove(&id);
        }
        st.tasks.retain(|task| task.id != id);
        if let Some(previous) = previous {
            st.tasks.insert(0, previous);
        }
        return Err(error);
    }
    Ok(())
}

pub fn update_task_progress(task_id: &str, prog: &DownloadProgress) {
    if let Ok(mut st) = center_state() {
        if let Some(t) = st.tasks.iter_mut().find(|task| task.id == task_id && task.status == "downloading") {
            t.stage.clear();
            t.received_bytes = prog.received_bytes;
            if prog.total_bytes > 0 {
                t.total_bytes = prog.total_bytes;
            }
            t.speed_bytes_per_sec = prog.speed_bytes_per_sec;
            if prog.connections > 0 {
                t.connections = prog.connections;
            }
            t.resumed = prog.resumed;
            t.updated_at = now_unix_secs();
        }
    }
}

pub fn finish_task(
    task_id: &str,
    status: &str,
    target_path: Option<String>,
    received_bytes: Option<u64>,
    total_bytes: Option<u64>,
    error: Option<String>,
) {
    if let Ok(mut st) = center_state() {
        st.controls.remove(task_id);
        if let Some(index) = st.tasks.iter().position(|task| task.id == task_id) {
            let mut task = st.tasks.remove(index);
            if status == "done" || !(task.status == "canceled" || (task.status == "paused" && status == "error")) {
                task.status = status.to_string();
            }
            task.stage.clear();
            task.connections = 0;
            task.speed_bytes_per_sec = 0;
            if let Some(path) = target_path {
                task.target_path = path;
            }
            if let Some(received) = received_bytes {
                task.received_bytes = received;
            }
            if let Some(total) = total_bytes.filter(|total| *total > 0) {
                task.total_bytes = total;
            }
            if task.status == "canceled" && !task.target_path.is_empty() {
                let target = Path::new(&task.target_path);
                if st.require_free_target(target, None).is_ok() {
                    cleanup_partial_files(target);
                }
            }
            task.error = error.filter(|_| task.status == status).unwrap_or_default();
            task.updated_at = now_unix_secs();
            st.tasks.insert(0, task);
        }
        if let Err(error) = st.save() {
            harbor_app_preferences::runtime_log::error("wallpaper-download", error);
        }
    }
}

pub fn find_task_by_id(task_id: &str) -> Option<DownloadTaskRecord> {
    center_state()
        .ok()
        .and_then(|st| st.tasks.iter().find(|t| t.id == task_id).cloned())
}

pub fn find_active_or_paused_by_item(item_id: &str) -> Option<DownloadTaskRecord> {
    center_state().ok().and_then(|st| {
        st.tasks
            .iter()
            .find(|t| {
                t.item_id == item_id
                    && matches!(t.status.as_str(), "downloading" | "queued" | "paused")
            })
            .cloned()
    })
}

pub fn pause_task(task_id: &str) -> Result<DownloadCenterSnapshot, String> {
    {
        let mut st = center_state()?;
        if let Some(ctrl) = st.controls.get(task_id) {
            ctrl.paused.store(true, Ordering::Relaxed);
        }
        if let Some(t) = st.tasks.iter_mut().find(|t| t.id == task_id) {
            if t.status == "downloading" || t.status == "queued" {
                t.status = "paused".to_string();
                t.speed_bytes_per_sec = 0;
                t.connections = 0;
                t.updated_at = now_unix_secs();
                st.save()?;
            }
        } else {
            return Err("未找到该下载任务".into());
        }
    }
    crate::notify_studio_state_changed();
    Ok(download_center_snapshot())
}

pub fn cancel_task(task_id: &str) -> Result<DownloadCenterSnapshot, String> {
    {
        let mut st = center_state()?;
        let index = st.tasks.iter().position(|task| task.id == task_id).ok_or("未找到该下载任务")?;
        if st.tasks[index].status != "done" {
            let target = PathBuf::from(&st.tasks[index].target_path);
            let running = st.controls.get(task_id);
            if let Some(ctrl) = running {
                ctrl.canceled.store(true, Ordering::Relaxed);
            } else {
                st.require_free_target(&target, Some(task_id))?;
            }
            let clean_now = running.is_none() && !target.as_os_str().is_empty();
            let task = &mut st.tasks[index];
            task.status = "canceled".to_string();
            task.speed_bytes_per_sec = 0;
            task.connections = 0;
            task.stage.clear();
            task.error.clear();
            task.updated_at = now_unix_secs();
            st.save()?;
            if clean_now {
                cleanup_partial_files(&target);
            }
        }
    }
    crate::notify_studio_state_changed();
    Ok(download_center_snapshot())
}

pub fn remove_task_record(task_id: &str) -> Result<DownloadCenterSnapshot, String> {
    {
        let mut st = center_state()?;
        if st.controls.contains_key(task_id) {
            return Err("下载任务仍在收尾，请稍后再移除".into());
        }
        let before = st.tasks.len();
        st.tasks.retain(|t| t.id != task_id);
        if st.tasks.len() != before {
            st.save()?;
        }
    }
    crate::notify_studio_state_changed();
    Ok(download_center_snapshot())
}

pub fn clear_finished_tasks() -> Result<DownloadCenterSnapshot, String> {
    {
        let mut st = center_state()?;
        st.retain_history(0);
        st.save()?;
    }
    crate::notify_studio_state_changed();
    Ok(download_center_snapshot())
}

pub fn make_task_id(prefix: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{}-{seq}", now_unix_secs())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "harbor_dl_test_{}_{}_{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn unfinished_tasks_survive_history_limits_cleanup_and_restart() {
        const CHILD: &str = "HARBOR_DOWNLOAD_QUEUE_TEST";
        let Some(root) = std::env::var_os(CHILD).map(PathBuf::from) else {
            let temp = std::env::temp_dir();
            let root = temp_test_dir("queue");
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "wallpaper_downloader::tests::unfinished_tasks_survive_history_limits_cleanup_and_restart", "--nocapture"])
                .env(CHILD, &root)
                .env("LOCALAPPDATA", &root)
                .env("HARBORDOCK_WALLPAPER_LIBRARY", root.join("library"))
                .status().unwrap();
            assert!(result.success());
            assert!(root.join("library").is_dir());
            assert_eq!(root.canonicalize().unwrap().parent(), Some(temp.canonicalize().unwrap().as_path()));
            std::fs::remove_dir_all(root).unwrap();
            return;
        };
        assert_eq!(std::env::var_os("LOCALAPPDATA"), Some(root.clone().into_os_string()));
        assert!(store_file_path().unwrap().starts_with(&root));
        assert!(harbor_app_preferences::resolve_wallpaper_root_from_env().unwrap().starts_with(&root));
        assert_eq!(crate::wallpaper_storage::resolve_storage_dir(), root.join("library"));
        let category = root.join("library/游戏");
        let tasks = store_file_path().unwrap();
        std::fs::create_dir_all(tasks.parent().unwrap()).unwrap();
        std::fs::write(&tasks, "{").unwrap();
        std::fs::write(category.join("原图.png.part"), b"keep").unwrap();
        assert!(crate::wallpaper_storage::cleanup_stale_part_files().is_err());
        assert_eq!(std::fs::read(category.join("原图.png.part")).unwrap(), b"keep");
        std::fs::write(&tasks, "[]").unwrap();
        let register = |id: &str, name: &str, status: &str| {
            let record = DownloadTaskRecord {
                id: id.into(), item_id: id.into(), status: status.into(),
                target_path: category.join(name).to_string_lossy().into_owned(),
                connections: 4, speed_bytes_per_sec: 2500, ..Default::default()
            };
            register_or_update_task(record, Some(DownloadControl::for_task(id)))
        };
        register("paused", "原图.jpg", "downloading").unwrap();
        finish_task("paused", "paused", None, Some(10), Some(20), None);
        register("active", "active.mp4", "downloading").unwrap();
        register("queued", "next.jpg", "queued").unwrap();
        for number in 0..65 {
            let id = format!("complete-{number}");
            register(&id, &format!("{id}.png"), "downloading").unwrap();
            finish_task(&id, "done", None, None, None, None);
        }
        let snap = download_center_snapshot();
        assert_eq!((snap.active_count, snap.paused_count, snap.done_count), (2, 1, 60));
        assert!(!snap.tasks.iter().any(|task| task.id == "complete-0"));
        let saved = load_persisted_tasks().unwrap();
        assert_eq!(saved.len(), 63);
        for id in ["active", "paused", "queued"] {
            let task = saved.iter().find(|task| task.id == id).unwrap();
            assert_eq!(task.status, "paused");
            assert_eq!((task.speed_bytes_per_sec, task.connections), (0, 0));
        }
        for name in ["原图.png.part", "原图.png.resume.json", "原图.png.resume.tmp", "active.mp4.part", "next.jpg.part", "unused.jpg.part"] {
            std::fs::write(category.join(name), b"data").unwrap();
        }
        let (removed, bytes, _) = crate::wallpaper_storage::cleanup_stale_part_files().unwrap();
        assert_eq!((removed, bytes), (1, 4));
        assert!(!category.join("unused.jpg.part").exists());
        for name in ["原图.png.part", "原图.png.resume.json", "原图.png.resume.tmp", "active.mp4.part", "next.jpg.part"] {
            assert!(category.join(name).exists(), "{name}");
        }
        cancel_task("active").unwrap();
        assert!(remove_task_record("active").is_err());
        assert!(register("replacement", "active.mp4", "downloading").is_err());
        assert_eq!(clear_finished_tasks().unwrap().tasks.len(), 3);
        finish_task("active", "error", None, None, None, Some("stopped".into()));
        assert_eq!(find_task_by_id("active").unwrap().status, "canceled");
        assert!(!category.join("active.mp4.part").exists());
        register("replacement", "active.mp4", "downloading").unwrap();
        std::fs::write(category.join("active.mp4.part"), b"new").unwrap();
        let _ = cancel_task("active");
        assert_eq!(std::fs::read(category.join("active.mp4.part")).unwrap(), b"new");
        assert_eq!(clear_finished_tasks().unwrap().tasks.len(), 3);
        let control = center_state().unwrap().controls["replacement"].clone();
        control.bind_target(&category.join("active.webm")).unwrap();
        let saved = load_persisted_tasks().unwrap();
        let bound = saved.iter().find(|task| task.id == "replacement").unwrap();
        assert_eq!(Path::new(&bound.target_path), category.join("active.webm"));
        assert!(register("duplicate", "ACTIVE.MP4", "downloading").is_err());
        pause_task("replacement").unwrap();
        finish_task("replacement", "error", None, None, None, Some("stopped".into()));
        assert_eq!(find_task_by_id("replacement").unwrap().status, "paused");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/cloud.jpg", listener.local_addr().unwrap());
        let item = |id: &str, name: &str| serde_json::json!({
            "id":id, "category":"游戏", "fileName":name, "url":url,
        });
        let manifest = [item("blocked", "active.jpg"), item("free", "cloud.jpg")];
        std::fs::write(root.join("library/manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(crate::wallpaper_storage::start_cloud_download("blocked", false).is_err());
        assert!(crate::wallpaper_storage::start_cloud_download("free", false).unwrap().active);
        assert!(register("cloud", "cloud.png", "downloading").is_err());
        std::fs::write(category.join("cloud.png.part"), b"reserved").unwrap();
        crate::wallpaper_storage::cleanup_stale_part_files().unwrap();
        assert!(category.join("cloud.png.part").exists());
        listener.set_nonblocking(true).unwrap();
        let start = Instant::now();
        loop {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = parse_request_headers(&mut stream);
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata").unwrap();
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(10));
        }
        while crate::wallpaper_storage::cloud_uses_target(&category.join("cloud.png")).unwrap() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        let result = crate::wallpaper_storage::load_cloud_snapshot().download;
        assert_eq!(result.status, "done", "{}", result.error);
        assert_eq!(Path::new(&result.target_path), category.join("cloud.png"));
        assert_eq!(std::fs::read(result.target_path).unwrap(), b"data");
    }

    fn parse_request_headers(stream: &mut std::net::TcpStream) -> (String, Option<(u64, u64)>) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut tmp) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        }
        let text = String::from_utf8_lossy(&buf);
        let path = text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        let mut range = None;
        for line in text.lines() {
            let low = line.to_ascii_lowercase();
            if let Some(val) = low.strip_prefix("range:") {
                if let Some(spec) = val.trim().strip_prefix("bytes=") {
                    if let Some((s, e)) = spec.split_once('-') {
                        if let (Ok(start), Ok(end)) =
                            (s.trim().parse::<u64>(), e.trim().parse::<u64>())
                        {
                            range = Some((start, end));
                        }
                    }
                }
            }
        }
        (path, range)
    }

    fn make_payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 31 + 17) & 0xFF) as u8).collect()
    }

    #[test]
    #[ignore = "Requires HARBORDOCK_WALLPAPER_SAMPLE and empty LOCALAPPDATA; downloads without applying"]
    fn measure_wallpaper_transfer() {
        let url = std::env::var("HARBORDOCK_WALLPAPER_SAMPLE").unwrap();
        assert!(url.starts_with("https://www.bing.com/th?id=OHR.") || url.starts_with("http://127.0.0.1:"));
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        assert!(local.is_absolute() && local.read_dir().unwrap().next().is_none());
        let mut first = None;
        let mut connections = 0;
        let started = Instant::now();
        let referer = url.starts_with("https://").then_some("https://www.bing.com/");
        let target = local.join("sample.jpg");
        let control = DownloadControl::new();
        let observe = |progress: DownloadProgress| {
            connections = connections.max(progress.connections);
            if progress.received_bytes > 0 {
                first.get_or_insert(started.elapsed());
            }
        };
        let outcome = if let Ok(schedule) = std::env::var("HARBORDOCK_WALLPAPER_TEST_PLAN") {
            let (lanes, kib) = schedule.split_once(':').unwrap();
            let bytes = kib.parse::<u64>().unwrap() * 1024;
            let options = DownloadOptions {
                max_connections: lanes.parse().unwrap(),
                chunk_min_bytes: bytes,
                chunk_max_bytes: bytes,
                ..Default::default()
            };
            win_impl::download_file_with_options(&url, referer, &target, &options, &control, observe)
        } else {
            download_file_accelerated(&url, referer, &target, &control, observe)
        }.unwrap();
        let elapsed = started.elapsed().as_millis();
        let DownloadOutcome::Completed(saved) = outcome else { panic!("{outcome:?}") };
        let size = saved.metadata().unwrap().len();
        let digest = crate::updater::sha256_file(&saved).unwrap();
        println!("wallpaper bytes={size} elapsed_ms={elapsed} first_progress_ms={} connections={connections} sha256={digest}", first.unwrap().as_millis());
        if let Ok(expected) = std::env::var("HARBORDOCK_WALLPAPER_SHA256") {
            assert_eq!(digest, expected);
        }
    }

    #[test]
    fn parses_content_range_and_builds_contiguous_chunk_plan() {
        assert_eq!(
            parse_content_range_total("bytes 0-0/10485760"),
            Some((0, 0, 10_485_760))
        );
        assert_eq!(parse_content_range_total("bytes */100"), None);

        let opts = DownloadOptions {
            chunk_min_bytes: 64 * 1024,
            chunk_max_bytes: 256 * 1024,
            target_chunks: 8,
            ..Default::default()
        };
        let (chunk_size, plan) = compute_chunk_plan(600 * 1024 + 13, &opts);
        assert!(chunk_size >= 64 * 1024 && chunk_size <= 256 * 1024);
        assert_eq!(plan.first().unwrap().start, 0);
        assert_eq!(plan.last().unwrap().end, 600 * 1024 + 12);
        for pair in plan.windows(2) {
            assert_eq!(pair[0].end + 1, pair[1].start);
        }
    }

    #[test]
    fn first_range_is_payload_and_workers_reuse_connections() {
        for (size, first_limit, slow) in [
            (32 * 1024, 64 * 1024, false),
            (512 * 1024, 64 * 1024, false),
            (3_690_742, 4 * 1024 * 1024, false),
            (1_574_933, 375 * 1024, false),
            (2 * 1024 * 1024, 4 * 1024 * 1024, true),
        ] {
            let payload = Arc::new(make_payload(size));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let connections = AtomicUsize::new(0);
            let ranges = Mutex::new(Vec::new());
            let stop = AtomicBool::new(false);
            let dir = temp_test_dir("keepalive");
            let dest = dir.join("wall.jpg");
            let options = DownloadOptions {
                max_connections: 2,
                chunk_min_bytes: 64 * 1024,
                chunk_max_bytes: first_limit,
                min_parallel_bytes: 64 * 1024,
                steal_threshold_ms: if slow { 200 } else { 1500 },
                ..Default::default()
            };
            let mut peak = 0;
            std::thread::scope(|scope| {
                listener.set_nonblocking(true).unwrap();
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        let Ok((mut stream, _)) = listener.accept() else {
                            std::thread::sleep(Duration::from_millis(2));
                            continue;
                        };
                        connections.fetch_add(1, Ordering::Relaxed);
                        stream.set_nonblocking(false).unwrap();
                        let data = &payload;
                        let observed = &ranges;
                        scope.spawn(move || {
                            while let (_, Some((start, end))) = parse_request_headers(&mut stream) {
                                let end = end.min(size as u64 - 1);
                                observed.lock().unwrap().push((start, end));
                                let slice = &data[start as usize..=end as usize];
                                write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{size}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n", slice.len()).unwrap();
                                if slow && start == 0 {
                                    stream.write_all(&slice[..8192]).unwrap();
                                    std::thread::sleep(Duration::from_millis(500));
                                    let _ = stream.write_all(&slice[8192..]);
                                    break;
                                }
                                stream.write_all(slice).unwrap();
                            }
                        });
                    }
                });
                let outcome = win_impl::download_file_with_options(
                    &format!("http://{address}/image"), None, &dest, &options,
                    &DownloadControl::new(), |progress| peak = peak.max(progress.connections),
                );
                stop.store(true, Ordering::Relaxed);
                assert!(matches!(outcome, Ok(DownloadOutcome::Completed(_))), "{outcome:?}");
            });
            let mut expected = vec![(0, first_limit.min(size as u64) - 1)];
            for chunk in compute_chunk_plan(size as u64, &options).1 {
                if chunk.end >= first_limit {
                    expected.push((chunk.start.max(first_limit), chunk.end));
                }
            }
            let mut observed = ranges.into_inner().unwrap();
            observed.sort_unstable();
            if slow {
                assert_eq!(peak, 2);
                assert_eq!(observed[0], expected[0]);
                assert!(observed[1].0 > 0);
                assert!(observed[1..].windows(2).all(|pair| pair[0].1 + 1 == pair[1].0));
                assert_eq!(observed.last().unwrap().1, size as u64 - 1);
            } else {
                assert_eq!(observed, expected);
                assert_eq!(peak as usize, expected.len().min(2));
            }
            let accepted = connections.load(Ordering::Relaxed);
            println!("keep-alive: {size} bytes, {} ranges, {accepted} TCP connections", observed.len());
            assert!(accepted <= peak as usize);
            assert_eq!(std::fs::read(dest).unwrap(), *payload);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn parallel_range_download_handles_redirect_retry_and_content_type() {
        let payload = Arc::new(make_payload(640 * 1024 + 37));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let drop_once = Arc::new(AtomicUsize::new(0));
        let range_hits = Arc::new(AtomicUsize::new(0));

        let srv_payload = Arc::clone(&payload);
        let srv_stop = Arc::clone(&stop);
        let srv_drop = Arc::clone(&drop_once);
        let srv_hits = Arc::clone(&range_hits);
        let handle = std::thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            while !srv_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let p = Arc::clone(&srv_payload);
                        let d = Arc::clone(&srv_drop);
                        let h = Arc::clone(&srv_hits);
                        std::thread::spawn(move || {
                            let (path, range) = parse_request_headers(&mut stream);
                            if path == "/redirect" {
                                let resp = format!(
                                    "HTTP/1.1 302 Found\r\nLocation: http://{addr}/cdn/clip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                );
                                let _ = stream.write_all(resp.as_bytes());
                                return;
                            }
                            if let Some((start, end)) = range {
                                h.fetch_add(1, Ordering::Relaxed);
                                let end = end.min((p.len() - 1) as u64);
                                let slice = &p[start as usize..=end as usize];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nETag: \"v1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    p.len(),
                                    slice.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                if start > 0 && d.fetch_add(1, Ordering::Relaxed) == 0 && slice.len() > 2048 {
                                    let _ = stream.write_all(&slice[..2048]);
                                    return;
                                }
                                let _ = stream.write_all(slice);
                            } else {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    p.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                let _ = stream.write_all(&p);
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let dir = temp_test_dir("parallel");
        let dest = dir.join("sample.bin");
        let opts = DownloadOptions {
            max_connections: 4,
            chunk_min_bytes: 64 * 1024,
            chunk_max_bytes: 128 * 1024,
            target_chunks: 8,
            max_chunk_retries: 4,
            min_parallel_bytes: 128 * 1024,
            retry_base_delay_ms: 20,
            ..Default::default()
        };
        let ctrl = DownloadControl::new();
        let mut max_conns = 0u8;
        let outcome = win_impl::download_file_with_options(
            &format!("http://{addr}/redirect"),
            None,
            &dest,
            &opts,
            &ctrl,
            |p| {
                max_conns = max_conns.max(p.connections);
            },
        )
        .expect("parallel download should succeed");

        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        let saved = match outcome {
            DownloadOutcome::Completed(p) => p,
            other => panic!("expected Completed, got {other:?}"),
        };
        assert_eq!(saved.extension().and_then(|e| e.to_str()), Some("mp4"));
        assert!(max_conns >= 2);
        assert!(range_hits.load(Ordering::Relaxed) >= 5);
        assert_eq!(std::fs::read(&saved).unwrap(), *payload);
        assert!(!resume_meta_path_for(&saved).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_and_resume_skips_completed_chunks_and_matches_bytes() {
        let payload = Arc::new(make_payload(512 * 1024));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let fetched_ranges = Arc::new(Mutex::new(Vec::<(u64, u64)>::new()));

        let srv_payload = Arc::clone(&payload);
        let srv_stop = Arc::clone(&stop);
        let srv_ranges = Arc::clone(&fetched_ranges);
        let handle = std::thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            while !srv_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let p = Arc::clone(&srv_payload);
                        let r = Arc::clone(&srv_ranges);
                        std::thread::spawn(move || {
                            let (_, range) = parse_request_headers(&mut stream);
                            if let Some((start, end)) = range {
                                let end = end.min((p.len() - 1) as u64);
                                if !(start == 0 && end == 0) {
                                    r.lock().unwrap().push((start, end));
                                }
                                let slice = &p[start as usize..=end as usize];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Type: image/png\r\nETag: \"etag-42\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    p.len(),
                                    slice.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                let _ = stream.write_all(slice);
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let dir = temp_test_dir("resume");
        let dest = dir.join("wall.png");
        let url = format!("http://{addr}/wall.png");
        let opts = DownloadOptions {
            max_connections: 4,
            chunk_min_bytes: 128 * 1024,
            chunk_max_bytes: 128 * 1024,
            target_chunks: 4,
            max_chunk_retries: 3,
            min_parallel_bytes: 256 * 1024,
            retry_base_delay_ms: 10,
            ..Default::default()
        };
        let part_path = part_path_for(&dest);
        let meta_path = resume_meta_path_for(&dest);
        let mut prefilled = vec![0u8; payload.len()];
        prefilled[..256 * 1024].copy_from_slice(&payload[..256 * 1024]);
        std::fs::write(&part_path, &prefilled).unwrap();
        save_resume_meta(
            &meta_path,
            &ResumeMeta {
                url: url.clone(),
                total_bytes: payload.len() as u64,
                etag: "\"etag-42\"".into(),
                chunk_size: 128 * 1024,
                completed: vec![true, true, false, false],
            },
        );

        let ctrl = DownloadControl::new();
        let mut saw_resumed = false;
        let outcome = win_impl::download_file_with_options(&url, None, &dest, &opts, &ctrl, |p| {
            if p.resumed {
                saw_resumed = true;
            }
        })
        .expect("resume download should succeed");

        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        let saved = match outcome {
            DownloadOutcome::Completed(p) => p,
            other => panic!("expected Completed, got {other:?}"),
        };
        assert!(saw_resumed);
        let ranges = fetched_ranges.lock().unwrap();
        assert_eq!(ranges.len(), 2);
        assert!(ranges.iter().all(|(s, _)| *s >= 256 * 1024));
        assert_eq!(std::fs::read(&saved).unwrap(), *payload);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_cleans_partial_and_resume_files() {
        let dir = temp_test_dir("cancel");
        let dest = dir.join("clip.mp4");
        std::fs::write(part_path_for(&dest), b"partial").unwrap();
        std::fs::write(resume_meta_path_for(&dest), b"{}").unwrap();
        let ctrl = DownloadControl::new();
        ctrl.canceled.store(true, Ordering::Relaxed);
        let outcome = win_impl::download_file_with_options(
            "http://127.0.0.1:9/clip.mp4",
            None,
            &dest,
            &DownloadOptions::default(),
            &ctrl,
            |_| {},
        )
        .expect("canceled should return Ok(Canceled)");
        assert!(matches!(outcome, DownloadOutcome::Canceled));
        cleanup_partial_files(&dest);
        assert!(!part_path_for(&dest).exists());
        assert!(!resume_meta_path_for(&dest).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn falls_back_cleanly_when_server_ignores_range() {
        let payload = Arc::new(make_payload(200 * 1024));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));

        let srv_payload = Arc::clone(&payload);
        let srv_stop = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            while !srv_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let p = Arc::clone(&srv_payload);
                        std::thread::spawn(move || {
                            let _ = parse_request_headers(&mut stream);
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                p.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(&p);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let dir = temp_test_dir("fallback");
        let dest = dir.join("photo.bin");
        let ctrl = DownloadControl::new();
        let mut session = harbor_activity_island::activities::Session::default();
        let mut seen = None;
        let outcome = download_file_accelerated(
            &format!("http://{addr}/photo"),
            None,
            &dest,
            &ctrl,
            |progress| {
                let frame = session.poll(false).0;
                if let Some(job) = frame.downloads.iter().find(|job| job.bytes == progress.received_bytes && job.bytes > 0) {
                    assert_eq!(job.source, harbor_activity_island::activities::Source::Wallpaper);
                    seen = Some(job.id);
                }
            },
        )
        .expect("single-stream fallback should succeed");
        let id = seen.expect("wallpaper transfer should reach the activity surfaces");
        assert!(!session.poll(false).0.downloads.iter().any(|job| job.id == id));

        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        let saved = match outcome {
            DownloadOutcome::Completed(p) => p,
            other => panic!("expected Completed, got {other:?}"),
        };
        assert_eq!(saved.extension().and_then(|e| e.to_str()), Some("jpg"));
        assert_eq!(std::fs::read(&saved).unwrap(), *payload);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dynamic_work_stealing_splits_slow_chunk_and_matches_bytes() {
        let payload = Arc::new(make_payload(512 * 1024));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let fetched_ranges = Arc::new(Mutex::new(Vec::<(u64, u64)>::new()));

        let srv_payload = Arc::clone(&payload);
        let srv_stop = Arc::clone(&stop);
        let srv_ranges = Arc::clone(&fetched_ranges);
        let handle = std::thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            while !srv_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let p = Arc::clone(&srv_payload);
                        let r = Arc::clone(&srv_ranges);
                        std::thread::spawn(move || {
                            let (_path, range) = parse_request_headers(&mut stream);
                            let Some((start, end)) = range else {
                                return;
                            };
                            let end = end.min((p.len() - 1) as u64);
                            if !(start == 0 && end == 0) {
                                r.lock().unwrap().push((start, end));
                            }
                            let slice = &p[start as usize..=end as usize];
                            let hdr = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nETag: \"steal-1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                p.len(),
                                slice.len()
                            );
                            if stream.write_all(hdr.as_bytes()).is_err() {
                                return;
                            }
                            if start == 0 && end > 0 {
                                for chunk in slice.chunks(8 * 1024) {
                                    if stream.write_all(chunk).is_err() {
                                        return;
                                    }
                                    std::thread::sleep(Duration::from_millis(35));
                                }
                            } else {
                                let _ = stream.write_all(slice);
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let dir = temp_test_dir("steal");
        let dest = dir.join("slow_tail.mp4");
        let opts = DownloadOptions {
            max_connections: 2,
            chunk_min_bytes: 256 * 1024,
            chunk_max_bytes: 256 * 1024,
            target_chunks: 2,
            max_chunk_retries: 3,
            min_parallel_bytes: 128 * 1024,
            retry_base_delay_ms: 20,
            steal_min_chunk_bytes: 32 * 1024,
            steal_threshold_ms: 200,
        };
        let ctrl = DownloadControl::new();
        let outcome = win_impl::download_file_with_options(
            &format!("http://{addr}/slow.mp4"),
            None,
            &dest,
            &opts,
            &ctrl,
            |_| {},
        )
        .expect("work-stealing download should succeed");

        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();

        let saved = match outcome {
            DownloadOutcome::Completed(p) => p,
            other => panic!("expected Completed, got {other:?}"),
        };
        let ranges = fetched_ranges.lock().unwrap();
        assert!(
            ranges.len() >= 3,
            "expected idle worker to steal part of slow chunk 0, got ranges={ranges:?}"
        );
        assert!(
            ranges.iter().any(|&(s, e)| s > 0 && e < 256 * 1024),
            "expected stolen sub-range inside chunk 0, got ranges={ranges:?}"
        );
        assert_eq!(std::fs::read(&saved).unwrap(), *payload);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_validator_rejects_weak_etag_and_prevents_last_modified_fallback() {
        assert_eq!(
            extract_resume_validator(Some(" \"abc-123\" "), Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            "\"abc-123\""
        );
        assert_eq!(
            extract_resume_validator(Some("W/\"abc-123\""), Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            ""
        );
        assert_eq!(
            extract_resume_validator(Some(""), Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            ""
        );
        assert_eq!(
            extract_resume_validator(Some("unquoted"), Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            ""
        );
        assert_eq!(
            extract_resume_validator(Some("\"a\"b\""), Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            ""
        );
        assert_eq!(
            extract_resume_validator(None, Some(" Wed, 21 Oct 2015 07:28:00 GMT ")),
            "lm:Wed, 21 Oct 2015 07:28:00 GMT"
        );
        assert_eq!(extract_resume_validator(None, Some("  ")), "");
        assert_eq!(extract_resume_validator(None, None), "");
    }

    #[test]
    fn resume_meta_rejects_missing_or_mismatched_validator() {
        let dir = temp_test_dir("validator-meta");
        let dest = dir.join("clip.mp4");
        let part_path = part_path_for(&dest);
        let meta_path = resume_meta_path_for(&dest);
        std::fs::write(&part_path, vec![0u8; 256]).unwrap();
        let save = |etag: &str| {
            save_resume_meta(
                &meta_path,
                &ResumeMeta {
                    url: "http://127.0.0.1/clip.mp4".into(),
                    total_bytes: 256,
                    etag: etag.into(),
                    chunk_size: 128,
                    completed: vec![true, false],
                },
            );
        };
        save("\"strong-1\"");
        assert!(load_valid_resume_meta(&meta_path, &part_path, "http://127.0.0.1/clip.mp4", 256, "\"strong-1\"", 128, 2).is_some());
        assert!(load_valid_resume_meta(&meta_path, &part_path, "http://127.0.0.1/clip.mp4", 256, "", 128, 2).is_none());
        assert!(load_valid_resume_meta(&meta_path, &part_path, "http://127.0.0.1/clip.mp4", 256, "\"strong-2\"", 128, 2).is_none());
        save("");
        assert!(load_valid_resume_meta(&meta_path, &part_path, "http://127.0.0.1/clip.mp4", 256, "", 128, 2).is_none());
        assert!(load_valid_resume_meta(&meta_path, &part_path, "http://127.0.0.1/clip.mp4", 256, "\"strong-1\"", 128, 2).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn silent_source_stops_within_no_progress_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let srv_stop = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            let mut held = Vec::new();
            while !srv_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => held.push(stream),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
            drop(held);
        });

        let dir = temp_test_dir("silent-timeout");
        let dest = dir.join("silent.mp4");
        let opts = DownloadOptions {
            max_chunk_retries: 3,
            retry_base_delay_ms: 50,
            ..Default::default()
        };
        let ctrl = DownloadControl::new();
        let started = Instant::now();
        let res = win_impl::download_file_with_options(
            &format!("http://{addr}/silent.mp4"),
            None,
            &dest,
            &opts,
            &ctrl,
            |_| {},
        );
        let elapsed = started.elapsed();
        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();
        let _ = std::fs::remove_dir_all(&dir);

        assert!(res.is_err(), "expected silent source error, got {res:?}");
        assert!(
            elapsed < Duration::from_secs(20),
            "expected silent source abort within 20s (limit 15s), got {elapsed:?}"
        );
    }
}
