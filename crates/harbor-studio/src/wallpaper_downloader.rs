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
            chunk_max_bytes: 2 * 1024 * 1024,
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
}

impl DownloadControl {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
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
    if !etag.is_empty() && !meta.etag.is_empty() && meta.etag != etag {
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
        let tmp = meta_path.with_extension("resume.tmp");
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

    struct OpenedResponse {
        req: HNet,
        _conn: HNet,
        _session: HNet,
        _tunnel: Option<crate::network_acceleration::PreferredConnectTunnel>,
        status: u32,
        final_url: String,
        content_type: String,
        content_disposition: Option<String>,
        content_length: u64,
        content_range: Option<String>,
        etag: String,
    }

    fn open_get_request(
        url: &str,
        referer: Option<&str>,
        range_header: Option<&str>,
        connect_ms: i32,
        recv_ms: i32,
    ) -> Result<OpenedResponse, String> {
        use crate::network_acceleration::RouteDecision;
        match crate::network_acceleration::resolve_route(url) {
            RouteDecision::CloudflareTunnel { ip, fallback_no_proxy } => {
                if let Ok(response) = open_request_at(
                    url,
                    referer,
                    range_header,
                    connect_ms.min(3500),
                    recv_ms,
                    Some(&ip),
                    None,
                    false,
                    "GET",
                ) {
                    if (200..300).contains(&response.status) {
                        return Ok(response);
                    }
                }
                open_request_at(
                    url,
                    referer,
                    range_header,
                    connect_ms,
                    recv_ms,
                    None,
                    None,
                    fallback_no_proxy,
                    "GET",
                )
            }
            RouteDecision::CustomProxy { proxy } => open_request_at(
                url,
                referer,
                range_header,
                connect_ms,
                recv_ms,
                None,
                Some(&proxy),
                false,
                "GET",
            ),
            RouteDecision::DirectNoProxy => {
                let res = open_request_at(
                    url,
                    referer,
                    range_header,
                    connect_ms,
                    recv_ms,
                    None,
                    None,
                    true,
                    "GET",
                );
                if res.is_err() {
                    crate::network_acceleration::maybe_trigger_auto_scan(url);
                }
                res
            }
            RouteDecision::SystemProxy => {
                let res = open_request_at(
                    url,
                    referer,
                    range_header,
                    connect_ms,
                    recv_ms,
                    None,
                    None,
                    false,
                    "GET",
                );
                if res.is_err() {
                    crate::network_acceleration::maybe_trigger_auto_scan(url);
                }
                res
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_request_at(
        url: &str, referer: Option<&str>, range_header: Option<&str>,
        connect_ms: i32, recv_ms: i32, preferred_ip: Option<&str>, custom_proxy: Option<&str>,
        force_no_proxy: bool, method: &str,
    ) -> Result<OpenedResponse, String> {
        use windows_sys::Win32::Networking::WinHttp::{
            WinHttpSetOption, WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
            WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        };
        let (https, host, port, path) = parse_url(url)?;
        let ua = wide(BROWSER_UA);
        let tunnel = match preferred_ip {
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
        let proxy_w = if let Some(item) = tunnel.as_ref() {
            Some(wide(&item.proxy_spec()))
        } else {
            custom_proxy
                .map(str::trim)
                .filter(|spec| !spec.is_empty())
                .map(wide)
        };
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
            return Err(format!("连接下载源失败：{host}"));
        }
        let verb = wide(method);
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
        if tunnel.is_some() {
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
        let etag = query_header_string(req.0, WINHTTP_QUERY_ETAG)
            .or_else(|| query_header_string(req.0, WINHTTP_QUERY_LAST_MODIFIED))
            .unwrap_or_default();

        Ok(OpenedResponse {
            req,
            _conn: conn,
            _session: session,
            _tunnel: tunnel,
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
            2500, 3000, Some(ip), None, false, "HEAD")?;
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

    fn stream_open_response_to_file<F: FnMut(DownloadProgress)>(
        resp: OpenedResponse,
        final_dest: &Path,
        control: &DownloadControl,
        on_progress: &mut F,
    ) -> Result<DownloadOutcome, String> {
        let part_path = part_path_for(final_dest);
        let mut file = std::fs::File::create(&part_path)
            .map_err(|e| format!("创建临时下载文件失败：{e}"))?;
        let mut buf = vec![0u8; IO_BUF_SIZE];
        let mut received = 0u64;
        let total = resp.content_length;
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
        if received == 0 || (total > 0 && received < total) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("下载不完整（已接收 {received}/{total} 字节）"));
        }
        if final_dest.exists() {
            let _ = std::fs::remove_file(final_dest);
        }
        std::fs::rename(&part_path, final_dest).map_err(|e| format!("落盘重命名失败：{e}"))?;
        on_progress(DownloadProgress {
            received_bytes: received,
            total_bytes: total.max(received),
            speed_bytes_per_sec: 0,
            connections: 1,
            resumed: false,
        });
        Ok(DownloadOutcome::Completed(final_dest.to_path_buf()))
    }

    fn download_single_stream_with_retry<F: FnMut(DownloadProgress)>(
        url: &str,
        referer: Option<&str>,
        dest: &Path,
        opts: &DownloadOptions,
        control: &DownloadControl,
        on_progress: &mut F,
    ) -> Result<DownloadOutcome, String> {
        let mut last_err = String::new();
        let max_attempts = opts.max_chunk_retries.clamp(1, 5);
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
            match open_get_request(url, referer, None, 12000, 45000) {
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
                        match stream_open_response_to_file(resp, &final_dest, control, on_progress)
                        {
                            Ok(outcome) => return Ok(outcome),
                            Err(e) => last_err = e,
                        }
                    }
                }
                Err(e) => last_err = e,
            }
            if attempt < max_attempts && !control.is_stopped() {
                let wait = (opts.retry_base_delay_ms * attempt as u64).min(3000);
                std::thread::sleep(Duration::from_millis(wait));
            }
        }
        Err(if last_err.is_empty() {
            "单流下载失败".into()
        } else {
            last_err
        })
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
        active: bool,
    }

    impl ActiveChunk {
        fn new(task: &ChunkTask) -> Self {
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
                active: true,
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
            if !slot.active {
                continue;
            }
            let remain = slot.remain();
            if remain < min_steal.saturating_mul(2) {
                continue;
            }
            let est_ms = if slot.speed_bps > 0 {
                remain.saturating_mul(1000) / slot.speed_bps
            } else if slot.started_at.elapsed() >= Duration::from_millis(250) {
                threshold_ms.saturating_add(1000)
            } else {
                threshold_ms.saturating_add(1)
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

    #[allow(clippy::too_many_arguments)]
    fn fetch_chunk_once(
        url: &str,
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
        worker_count: u8,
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
        let range_val = format!("bytes={req_start}-{req_end}");
        let resp = open_get_request(url, referer, Some(&range_val), 10000, 15000)
            .map_err(ChunkError::Transient)?;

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
        if let Some(cr) = resp.content_range.as_deref() {
            match parse_content_range_total(cr) {
                Some((s, _, tot)) if s == req_start && tot == total_bytes => {}
                _ => {
                    return Err(ChunkError::RangeIgnored);
                }
            }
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
                    if t.elapsed() >= Duration::from_millis(200) {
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
                        connections: worker_count,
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
        final_url: &str,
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

        let remaining_bytes = total_bytes.saturating_sub(already_bytes);
        let steal_min = opts.steal_min_chunk_bytes.max(16 * 1024);
        let max_useful_workers = pending
            .len()
            .max((remaining_bytes / steal_min).max(1) as usize);
        let worker_count = opts
            .max_connections
            .min(max_useful_workers)
            .clamp(1, 16) as u8;

        on_progress(DownloadProgress {
            received_bytes: already_bytes,
            total_bytes,
            speed_bytes_per_sec: 0,
            connections: worker_count,
            resumed,
        });

        let total_received = AtomicU64::new(already_bytes);
        if !pending.is_empty() {
            let queue = Mutex::new(pending);
            let active_slots: Mutex<Vec<Option<ActiveChunk>>> =
                Mutex::new((0..worker_count as usize).map(|_| None).collect());
            let root_remaining_parts = Mutex::new(initial_remaining_parts);
            let meta_guard = Mutex::new(&mut meta);
            let speed = Mutex::new(SpeedEstimator::new());
            let abort = AtomicBool::new(false);
            let range_ignored = AtomicBool::new(false);
            let first_err: Mutex<Option<String>> = Mutex::new(None);
            let progress_cb: Mutex<&mut (dyn FnMut(DownloadProgress) + Send)> =
                Mutex::new(on_progress);
            let last_emit = Mutex::new(Instant::now());

            std::thread::scope(|scope| {
                for worker_idx in 0..worker_count as usize {
                    let queue_ref = &queue;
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
                    scope.spawn(move || {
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
                            let task = match queue_ref
                                .lock()
                                .ok()
                                .and_then(|mut q| q.pop_front())
                                .or_else(|| {
                                    try_steal_slow_chunk(
                                        active_slots_ref,
                                        root_parts_ref,
                                        opts,
                                    )
                                }) {
                                Some(t) => t,
                                None => break,
                            };

                            let root_index = task.index;
                            if let Ok(mut guard) = active_slots_ref.lock() {
                                guard[worker_idx] = Some(ActiveChunk::new(&task));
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
                                    final_url,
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
                                    worker_count,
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
                                            let wait =
                                                (opts.retry_base_delay_ms
                                                    * (stagnant_attempts.max(1) as u64))
                                                    .min(2500);
                                            std::thread::sleep(Duration::from_millis(wait));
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
                    });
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

        if final_dest.exists() {
            let _ = std::fs::remove_file(final_dest);
        }
        std::fs::rename(&part_path, final_dest).map_err(|e| format!("落盘重命名失败：{e}"))?;
        let _ = std::fs::remove_file(&meta_path);

        let _ = total_received.load(Ordering::Relaxed);
        on_progress(DownloadProgress {
            received_bytes: total_bytes,
            total_bytes,
            speed_bytes_per_sec: 0,
            connections: worker_count,
            resumed,
        });
        Ok(ParallelOutcome::Outcome(DownloadOutcome::Completed(
            final_dest.to_path_buf(),
        )))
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

        let probe = match open_get_request(url, referer, Some("bytes=0-0"), 12000, 30000) {
            Ok(resp) => resp,
            Err(_) => {
                return download_single_stream_with_retry(
                    url,
                    referer,
                    dest,
                    opts,
                    control,
                    &mut on_progress,
                );
            }
        };

        if probe.status == 416 {
            drop(probe);
            return download_single_stream_with_retry(
                url,
                referer,
                dest,
                opts,
                control,
                &mut on_progress,
            );
        }
        if !(200..300).contains(&probe.status) {
            if is_terminal_http_status(probe.status) {
                return Err(format!("下载失败：HTTP {}", probe.status));
            }
            drop(probe);
            return download_single_stream_with_retry(
                url,
                referer,
                dest,
                opts,
                control,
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

        if probe.status == 206 {
            let total_bytes = probe
                .content_range
                .as_deref()
                .and_then(parse_content_range_total)
                .map(|(_, _, tot)| tot)
                .unwrap_or(0);
            let final_url = probe.final_url.clone();
            let etag = probe.etag.clone();
            drop(probe);

            if total_bytes >= opts.min_parallel_bytes && opts.max_connections > 1 {
                match download_parallel_chunks(
                    url,
                    &final_url,
                    referer,
                    &final_dest,
                    total_bytes,
                    &etag,
                    opts,
                    control,
                    &mut on_progress,
                )? {
                    ParallelOutcome::Outcome(out) => return Ok(out),
                    ParallelOutcome::FallbackSingle => {
                        return download_single_stream_with_retry(
                            &final_url,
                            referer,
                            &final_dest,
                            opts,
                            control,
                            &mut on_progress,
                        );
                    }
                }
            }
            return download_single_stream_with_retry(
                &final_url,
                referer,
                &final_dest,
                opts,
                control,
                &mut on_progress,
            );
        }

        let final_url = probe.final_url.clone();
        match stream_open_response_to_file(probe, &final_dest, control, &mut on_progress) {
            Ok(out) => Ok(out),
            Err(_) if !control.is_stopped() => download_single_stream_with_retry(
                &final_url,
                referer,
                &final_dest,
                opts,
                control,
                &mut on_progress,
            ),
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
    win_impl::download_file_with_options(
        url,
        referer,
        dest,
        &DownloadOptions::default(),
        control,
        |progress| {
            activity.report(progress.received_bytes, progress.total_bytes);
            on_progress(progress);
        },
    )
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

fn store_file_path() -> Option<PathBuf> {
    harbor_app_preferences::resolve_data_root_from_env()
        .map(|root| root.join("Wallpaper").join("download_tasks.json"))
}

fn load_persisted_tasks() -> Vec<DownloadTaskRecord> {
    let Some(path) = store_file_path() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut list: Vec<DownloadTaskRecord> = serde_json::from_str(&raw).unwrap_or_default();
    for task in &mut list {
        if task.status == "downloading" || task.status == "queued" {
            task.status = "paused".to_string();
            task.speed_bytes_per_sec = 0;
        }
    }
    list
}

fn persist_tasks(tasks: &[DownloadTaskRecord]) {
    let Some(path) = store_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let capped: Vec<&DownloadTaskRecord> = tasks.iter().take(60).collect();
    if let Ok(json) = serde_json::to_string_pretty(&capped) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn center_state() -> &'static Mutex<DownloadCenterState> {
    static CENTER: OnceLock<Mutex<DownloadCenterState>> = OnceLock::new();
    CENTER.get_or_init(|| {
        Mutex::new(DownloadCenterState {
            tasks: load_persisted_tasks(),
            controls: HashMap::new(),
        })
    })
}

pub fn download_center_snapshot() -> DownloadCenterSnapshot {
    let Ok(st) = center_state().lock() else {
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

pub fn register_or_update_task(record: DownloadTaskRecord, control: Option<Arc<DownloadControl>>) {
    if let Ok(mut st) = center_state().lock() {
        if let Some(ctrl) = control {
            st.controls.insert(record.id.clone(), ctrl);
        }
        if let Some(existing) = st.tasks.iter_mut().find(|t| t.id == record.id) {
            *existing = record;
        } else {
            st.tasks.insert(0, record);
        }
        if st.tasks.len() > 60 {
            st.tasks.truncate(60);
        }
        persist_tasks(&st.tasks);
    }
}

pub fn update_task_progress(task_id: &str, prog: &DownloadProgress) {
    if let Ok(mut st) = center_state().lock() {
        if let Some(t) = st.tasks.iter_mut().find(|t| t.id == task_id) {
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
    if let Ok(mut st) = center_state().lock() {
        st.controls.remove(task_id);
        if let Some(t) = st.tasks.iter_mut().find(|t| t.id == task_id) {
            t.status = status.to_string();
            t.speed_bytes_per_sec = 0;
            if let Some(p) = target_path {
                t.target_path = p;
            }
            if let Some(r) = received_bytes {
                t.received_bytes = r;
            }
            if let Some(tot) = total_bytes {
                if tot > 0 {
                    t.total_bytes = tot;
                }
            }
            t.error = error.unwrap_or_default();
            t.updated_at = now_unix_secs();
        }
        persist_tasks(&st.tasks);
    }
}

pub fn find_task_by_id(task_id: &str) -> Option<DownloadTaskRecord> {
    center_state()
        .lock()
        .ok()
        .and_then(|st| st.tasks.iter().find(|t| t.id == task_id).cloned())
}

pub fn find_active_or_paused_by_item(item_id: &str) -> Option<DownloadTaskRecord> {
    center_state().lock().ok().and_then(|st| {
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
        let mut st = center_state()
            .lock()
            .map_err(|_| "下载中心状态锁异常".to_string())?;
        if let Some(ctrl) = st.controls.get(task_id) {
            ctrl.paused.store(true, Ordering::Relaxed);
        }
        if let Some(t) = st.tasks.iter_mut().find(|t| t.id == task_id) {
            if t.status == "downloading" || t.status == "queued" {
                t.status = "paused".to_string();
                t.speed_bytes_per_sec = 0;
                t.updated_at = now_unix_secs();
                persist_tasks(&st.tasks);
            }
        } else {
            return Err("未找到该下载任务".into());
        }
    }
    crate::notify_studio_state_changed();
    Ok(download_center_snapshot())
}

pub fn cancel_task(task_id: &str) -> Result<DownloadCenterSnapshot, String> {
    let target_to_clean = {
        let mut st = center_state()
            .lock()
            .map_err(|_| "下载中心状态锁异常".to_string())?;
        if let Some(ctrl) = st.controls.get(task_id) {
            ctrl.canceled.store(true, Ordering::Relaxed);
        }
        if let Some(t) = st.tasks.iter_mut().find(|t| t.id == task_id) {
            let p = t.target_path.clone();
            if t.status != "done" {
                t.status = "canceled".to_string();
                t.speed_bytes_per_sec = 0;
                t.error.clear();
                t.updated_at = now_unix_secs();
                persist_tasks(&st.tasks);
            }
            Some(p)
        } else {
            return Err("未找到该下载任务".into());
        }
    };
    if let Some(p) = target_to_clean.filter(|s| !s.trim().is_empty()) {
        cleanup_partial_files(Path::new(&p));
    }
    crate::notify_studio_state_changed();
    Ok(download_center_snapshot())
}

pub fn remove_task_record(task_id: &str) -> Result<DownloadCenterSnapshot, String> {
    {
        let mut st = center_state()
            .lock()
            .map_err(|_| "下载中心状态锁异常".to_string())?;
        if let Some(ctrl) = st.controls.remove(task_id) {
            ctrl.canceled.store(true, Ordering::Relaxed);
        }
        let before = st.tasks.len();
        st.tasks.retain(|t| t.id != task_id);
        if st.tasks.len() != before {
            persist_tasks(&st.tasks);
        }
    }
    crate::notify_studio_state_changed();
    Ok(download_center_snapshot())
}

pub fn clear_finished_tasks() -> Result<DownloadCenterSnapshot, String> {
    {
        let mut st = center_state()
            .lock()
            .map_err(|_| "下载中心状态锁异常".to_string())?;
        st.tasks
            .retain(|t| matches!(t.status.as_str(), "downloading" | "queued" | "paused"));
        persist_tasks(&st.tasks);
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
}
