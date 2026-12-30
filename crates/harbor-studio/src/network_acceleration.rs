//! Optional, per-origin Cloudflare routing. The URL, TLS name and certificate
//! validation remain unchanged; only the TCP destination for allowlisted HTTPS
//! origins is routed through an in-process one-shot loopback CONNECT tunnel.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

pub const HOSTS: &[&str] = &[
    "motionbgs.com",
    "wallhaven.cc",
    "wallpaperwaves.com",
    "safebooru.org",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RouteDecision {
    CloudflareTunnel { ip: String, fallback_no_proxy: bool },
    CustomProxy { proxy: String },
    DirectNoProxy,
    SystemProxy,
}

pub fn normalize_network_mode(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cloudflare-direct" => "cloudflare-direct",
        "custom-proxy" => "custom-proxy",
        _ => "auto",
    }
}

pub fn normalize_custom_proxy(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() > 256
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || !ch.is_ascii())
    {
        return Err("代理地址格式无效，请填写如 127.0.0.1:7897 或 http://127.0.0.1:7897".into());
    }
    let (scheme, authority) = if let Some(rest) = trimmed.strip_prefix("http://") {
        ("http", rest)
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        ("http", rest)
    } else if let Some(rest) = trimmed.strip_prefix("socks5://") {
        ("socks", rest)
    } else if let Some(rest) = trimmed.strip_prefix("socks://") {
        ("socks", rest)
    } else if let Some(rest) = trimmed.strip_prefix("socks=") {
        ("socks", rest)
    } else {
        ("http", trimmed)
    };
    let authority = authority.trim_end_matches('/');
    if authority.contains('/') || authority.contains('@') || authority.contains('?') {
        return Err("代理地址仅支持 主机:端口（如 127.0.0.1:7897）".into());
    }
    let Some((host, port_str)) = authority.rsplit_once(':') else {
        return Err("代理地址缺少端口号，例如 127.0.0.1:7897".into());
    };
    let port = port_str
        .parse::<u16>()
        .ok()
        .filter(|&val| val > 0)
        .ok_or_else(|| "代理端口号无效（需为 1-65535）".to_string())?;
    if host.is_empty()
        || !host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '[' | ']' | ':'))
    {
        return Err("代理主机名无效，请检查输入".into());
    }
    if scheme == "socks" {
        Ok(format!("socks={host}:{port}"))
    } else {
        Ok(format!("{host}:{port}"))
    }
}

pub(crate) fn winhttp_proxy_spec(raw: &str) -> Option<String> {
    let normalized = normalize_custom_proxy(raw).ok()?;
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

pub(crate) fn resolve_route(url: &str) -> RouteDecision {
    resolve_route_and_mode(url).0
}

pub(crate) fn resolve_route_and_mode(url: &str) -> (RouteDecision, &'static str) {
    let force_direct = std::env::var_os("HARBORDOCK_NETWORK_DIRECT").is_some_and(|s| s == "1");
    let state = harbor_app_preferences::shell_state::load_from_env();
    let mode = if force_direct { "cloudflare-direct" } else { normalize_network_mode(&state.network_mode) };
    (resolve_route_with_state(url, &state, mode), mode)
}

fn resolve_route_with_state(
    url: &str,
    state: &harbor_app_preferences::shell_state::ShellState,
    mode: &str,
) -> RouteDecision {
    if mode == "custom-proxy" {
        if let Some(proxy) = winhttp_proxy_spec(&state.custom_proxy_url) {
            return RouteDecision::CustomProxy { proxy };
        }
        return RouteDecision::SystemProxy;
    }

    let maybe_ip = preferred_ip_in_state(url, state, mode == "cloudflare-direct");
    if let Some(ip) = maybe_ip {
        return RouteDecision::CloudflareTunnel {
            ip,
            fallback_no_proxy: mode == "cloudflare-direct",
        };
    }

    if mode == "cloudflare-direct" {
        RouteDecision::DirectNoProxy
    } else {
        RouteDecision::SystemProxy
    }
}

fn preferred_ip_in_state(
    url: &str,
    state: &harbor_app_preferences::shell_state::ShellState,
    ignore_enabled_flag: bool,
) -> Option<String> {
    let authority = url.strip_prefix("https://")?.split(['/', '?', '#']).next()?;
    let route_host = route_host_for(authority)?;
    if !ignore_enabled_flag && !state.cloudflare_acceleration_enabled {
        return None;
    }
    let ip = state.cloudflare_preferred_ips.get(route_host)?;
    let parsed = ip.parse::<Ipv4Addr>().ok()?;
    is_allowed_cloudflare_ip(parsed).then(|| ip.clone())
}

pub(crate) fn maybe_trigger_auto_scan(url: &str) {
    let Some(authority) = url.strip_prefix("https://").and_then(|rest| rest.split(['/', '?', '#']).next()) else {
        return;
    };
    let Some(route_host) = route_host_for(authority) else {
        return;
    };
    let saved = harbor_app_preferences::shell_state::load_from_env();
    if normalize_network_mode(&saved.network_mode) == "custom-proxy" {
        return;
    }
    if saved.cloudflare_preferred_ips.contains_key(route_host)
        && saved.cloudflare_acceleration_enabled
    {
        return;
    }
    static LAST_AUTO_SCAN: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    let lock = LAST_AUTO_SCAN.get_or_init(|| Mutex::new(None));
    let mut last = lock.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|ts| ts.elapsed() < Duration::from_secs(300)) {
        return;
    }
    *last = Some(Instant::now());
    drop(last);
    let _ = start_scan();
}

pub fn set_network_config(mode: &str, custom_proxy: Option<&str>) -> Result<Value, String> {
    let normalized_mode = normalize_network_mode(mode);
    let validated_proxy = match custom_proxy {
        Some(raw) => Some(normalize_custom_proxy(raw)?),
        None => None,
    };
    if normalized_mode == "custom-proxy" {
        let effective_proxy = match validated_proxy.as_deref() {
            Some(val) => val.to_string(),
            None => harbor_app_preferences::shell_state::load_from_env().custom_proxy_url,
        };
        if effective_proxy.trim().is_empty() {
            return Err("请先填写自定义代理地址（例如 127.0.0.1:7897）".into());
        }
    }
    let updated = harbor_app_preferences::shell_state::update_in_env(|state| {
        state.network_mode = normalized_mode.to_string();
        if let Some(proxy) = validated_proxy {
            state.custom_proxy_url = proxy;
        }
        if normalized_mode == "cloudflare-direct" && !state.cloudflare_preferred_ips.is_empty() {
            state.cloudflare_acceleration_enabled = true;
        }
    })?;
    if normalized_mode == "cloudflare-direct" && updated.cloudflare_preferred_ips.is_empty() {
        let _ = start_scan();
    }
    crate::notify_studio_state_changed();
    Ok(state_json())
}

const CLOUDFLARE_IPV4_CIDRS: &[([u8; 4], u8)] = &[
    ([173, 245, 48, 0], 20),
    ([103, 21, 244, 0], 22),
    ([103, 22, 200, 0], 22),
    ([103, 31, 4, 0], 22),
    ([141, 101, 64, 0], 18),
    ([108, 162, 192, 0], 18),
    ([190, 93, 240, 0], 20),
    ([188, 114, 96, 0], 20),
    ([197, 234, 240, 0], 22),
    ([198, 41, 128, 0], 17),
    ([162, 158, 0, 0], 15),
    ([104, 16, 0, 0], 12),
    ([172, 64, 0, 0], 13),
    ([131, 0, 72, 0], 22),
];

const CANDIDATES: &[[u8; 4]] = &[
    [104, 16, 132, 229],
    [104, 16, 133, 229],
    [104, 17, 148, 22],
    [104, 18, 32, 7],
    [162, 159, 135, 42],
    [162, 159, 136, 42],
    [104, 16, 248, 249],
    [104, 16, 249, 249],
    [172, 64, 155, 1],
    [188, 114, 96, 3],
    [188, 114, 97, 3],
    [104, 21, 16, 1],
];

pub(crate) fn cloudflare_candidates() -> &'static [[u8; 4]] {
    CANDIDATES
}

pub(crate) fn route_host_for(host: &str) -> Option<&'static str> {
    match host {
        "motionbgs.com" => Some("motionbgs.com"),
        "wallhaven.cc" | "w.wallhaven.cc" | "th.wallhaven.cc" => Some("wallhaven.cc"),
        "wallpaperwaves.com" => Some("wallpaperwaves.com"),
        "safebooru.org" => Some("safebooru.org"),
        _ => None,
    }
}

pub(crate) fn is_allowed_cloudflare_ip(ip: Ipv4Addr) -> bool {
    let raw = u32::from(ip);
    CLOUDFLARE_IPV4_CIDRS.iter().any(|&(base, prefix)| {
        let mask = if prefix == 0 {
            0
        } else {
            u32::MAX << (32 - prefix)
        };
        (raw & mask) == (u32::from(Ipv4Addr::from(base)) & mask)
    })
}

pub(crate) struct PreferredConnectTunnel {
    port: u16,
    shutdown: Arc<AtomicBool>,
}

impl PreferredConnectTunnel {
    pub(crate) fn start(
        expected_host: &str,
        preferred_ip: &str,
        connect_timeout_ms: u64,
    ) -> Result<Self, String> {
        if route_host_for(expected_host).is_none() {
            return Err(format!("域名不在 Cloudflare 优选白名单内：{expected_host}"));
        }
        let parsed_ip = preferred_ip
            .parse::<Ipv4Addr>()
            .map_err(|_| "无效的优选 IP 地址".to_string())?;
        if !is_allowed_cloudflare_ip(parsed_ip) {
            return Err("优选 IP 不在 Cloudflare 官方网段内".into());
        }
        Self::start_unchecked(expected_host, SocketAddr::from((parsed_ip, 443)), connect_timeout_ms)
    }

    pub(crate) fn start_for_updater(
        expected_host: &str,
        preferred_ip: &str,
        connect_timeout_ms: u64,
    ) -> Result<Self, String> {
        let host = expected_host.trim().to_ascii_lowercase();
        if host.is_empty()
            || host == "localhost"
            || host.ends_with(".localhost")
            || host.ends_with(".local")
            || !host.contains('.')
            || !host
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-'))
        {
            return Err(format!("无效的更新目标主机：{expected_host}"));
        }
        let parsed_ip = preferred_ip
            .trim()
            .parse::<Ipv4Addr>()
            .map_err(|_| "无效的优选 IP 地址".to_string())?;
        if !harbor_app_preferences::shell_state::is_safe_public_ipv4(parsed_ip) {
            return Err("优选 IP 必须是公网 IPv4 地址".into());
        }
        Self::start_unchecked(&host, SocketAddr::from((parsed_ip, 443)), connect_timeout_ms)
    }

    fn start_unchecked(
        expected_host: &str,
        upstream_addr: SocketAddr,
        connect_timeout_ms: u64,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|err| format!("创建本地优选隧道失败：{err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("读取本地隧道端口失败：{err}"))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|err| format!("配置本地隧道失败：{err}"))?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_flag = Arc::clone(&shutdown);
        let target_host = expected_host.to_ascii_lowercase();
        let timeout_ms = connect_timeout_ms.clamp(800, 15_000);
        std::thread::Builder::new()
            .name("harbor-cf-tunnel".into())
            .spawn(move || {
                let deadline = Instant::now() + Duration::from_millis(timeout_ms + 3000);
                let client = loop {
                    if shutdown_flag.load(Ordering::Relaxed) || Instant::now() >= deadline {
                        return;
                    }
                    match listener.accept() {
                        Ok((stream, peer)) => {
                            if peer.ip().is_loopback() {
                                break stream;
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(4));
                        }
                        Err(_) => return,
                    }
                };
                drop(listener);
                handle_connect_client(client, &target_host, upstream_addr, timeout_ms);
            })
            .map_err(|err| format!("启动本地优选隧道线程失败：{err}"))?;
        Ok(Self { port, shutdown })
    }

    pub(crate) fn proxy_spec(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

impl Drop for PreferredConnectTunnel {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

fn parse_connect_target(header_bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(header_bytes).ok()?;
    let first_line = text.lines().next()?.trim_end_matches('\r');
    let mut parts = first_line.split_whitespace();
    let method = parts.next()?;
    let authority = parts.next()?;
    let version = parts.next()?;
    if method != "CONNECT" || !version.starts_with("HTTP/1.") || parts.next().is_some() {
        return None;
    }
    Some(authority.to_ascii_lowercase())
}

fn handle_connect_client(
    mut client: TcpStream,
    expected_host: &str,
    upstream_addr: SocketAddr,
    connect_timeout_ms: u64,
) {
    let _ = client.set_nonblocking(false);
    let _ = client.set_nodelay(true);
    let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = client.set_write_timeout(Some(Duration::from_secs(5)));

    let mut header_buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    loop {
        match client.read(&mut chunk) {
            Ok(0) => return,
            Ok(bytes_read) => {
                header_buf.extend_from_slice(&chunk[..bytes_read]);
                if header_buf.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
                if header_buf.len() >= 4096 {
                    let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
                    return;
                }
            }
            Err(_) => return,
        }
    }

    let expected_authority = format!("{expected_host}:443");
    if parse_connect_target(&header_buf).as_deref() != Some(expected_authority.as_str()) {
        let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n");
        return;
    }

    let upstream = match TcpStream::connect_timeout(
        &upstream_addr,
        Duration::from_millis(connect_timeout_ms),
    ) {
        Ok(stream) => stream,
        Err(_) => {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n");
            return;
        }
    };
    let _ = upstream.set_nodelay(true);
    let _ = upstream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = upstream.set_write_timeout(Some(Duration::from_secs(60)));
    let _ = client.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = client.set_write_timeout(Some(Duration::from_secs(60)));

    if client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .is_err()
    {
        return;
    }
    let _ = client.flush();

    let Ok(mut client_write) = client.try_clone() else {
        return;
    };
    let Ok(mut upstream_read) = upstream.try_clone() else {
        return;
    };
    let mut upstream_write = upstream;

    fn relay_buffered(reader: &mut TcpStream, writer: &mut TcpStream) {
        let mut buf = [0u8; 64 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if writer.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
    }

    let relay_back = std::thread::spawn(move || {
        relay_buffered(&mut upstream_read, &mut client_write);
        let _ = client_write.shutdown(Shutdown::Write);
    });
    relay_buffered(&mut client, &mut upstream_write);
    let _ = upstream_write.shutdown(Shutdown::Write);
    let _ = relay_back.join();
}

#[derive(Default)]
struct ScanState {
    running: bool,
    completed: usize,
    results: BTreeMap<String, Value>,
    message: String,
}
fn scan() -> &'static Mutex<ScanState> {
    static STATE: OnceLock<Mutex<ScanState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ScanState::default()))
}

#[cfg(windows)]
pub(crate) fn system_access_type() -> u32 {
    use windows_sys::Win32::Networking::WinHttp::{WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY};
    if std::env::var_os("HARBORDOCK_NETWORK_DIRECT").is_some_and(|s| s == "1") {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    }
}

/// Explicit diagnostic: saves routes only to this process's LOCALAPPDATA profile.
pub fn direct_network_check() -> Result<String, String> {
    if std::env::var_os("HARBORDOCK_NETWORK_DIRECT").is_none_or(|s| s != "1") {
        return Err("直连验收需要设置 HARBORDOCK_NETWORK_DIRECT=1".into());
    }
    run_scan();
    let results = std::thread::scope(|scope| {
        let workers: Vec<_> = ["motionbgs", "bing", "safebooru", "loopwalls", "wallpaperwaves", "wallhaven"]
            .into_iter().map(|source| scope.spawn(move || {
                let start = std::time::Instant::now();
                #[cfg(windows)]
                let result = crate::wallpaper_online::execute_online_query(
                    &crate::wallpaper_online::OnlineQuery::normalized(source, "", "all", "all", "latest", 1));
                #[cfg(not(windows))]
                let result: Result<(Vec<crate::wallpaper_online::OnlineWallpaperItem>, bool, Vec<String>), String> = Err("仅支持 Windows".into());
                match result {
                    Ok((items, _, notes)) => {
                        let download = (source == "bing").then(|| download_check(&items));
                        json!({"source":source,"items":items.len(),"notes":notes,"download":download,
                            "elapsedMs":start.elapsed().as_millis()})
                    },
                    Err(error) => json!({"source":source,"error":error,"elapsedMs":start.elapsed().as_millis()}),
                }
            })).collect();
        workers.into_iter().filter_map(|w| w.join().ok()).collect::<Vec<_>>()
    });
    Ok(json!({"mode":"direct-no-proxy","acceleration":state_json(),"sources":results}).to_string())
}

fn download_check(items: &[crate::wallpaper_online::OnlineWallpaperItem]) -> Value {
    let start = std::time::Instant::now();
    let result = (|| -> Result<Value, String> {
        let item = items.iter().find(|i| !i.media_url.is_empty()).ok_or("没有可下载的 Bing 壁纸")?;
        let root = harbor_app_preferences::resolve_data_root_from_env().ok_or("找不到验收目录")?
            .join("NetworkCheck");
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let dest = root.join("bing-direct.jpg");
        let control = crate::wallpaper_downloader::DownloadControl::new();
        let mut connections = 0;
        let outcome = crate::wallpaper_downloader::download_file_accelerated(
            &item.media_url, Some(&item.page_url), &dest, &control, |progress| {
                connections = connections.max(progress.connections);
                if progress.total_bytes > 20 * 1024 * 1024 || progress.received_bytes > 20 * 1024 * 1024 {
                    control.canceled.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            })?;
        if !matches!(outcome, crate::wallpaper_downloader::DownloadOutcome::Completed(_)) {
            return Err("验收文件超过大小上限或下载未完成".into());
        }
        let bytes = std::fs::read(&dest).map_err(|e| e.to_string())?;
        if !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            return Err("下载内容不是 JPEG 图片".into());
        }
        Ok(json!({"ok":true,"path":dest,"bytes":bytes.len(),"connections":connections,"url":item.media_url}))
    })();
    let mut report = result.unwrap_or_else(|error| json!({"ok":false,"error":error}));
    report["elapsedMs"] = json!(start.elapsed().as_millis());
    report
}

pub fn preferred_ip(url: &str) -> Option<String> {
    let state = harbor_app_preferences::shell_state::load_from_env();
    preferred_ip_in_state(url, &state, false)
}

fn routing_summary(saved: &harbor_app_preferences::shell_state::ShellState) -> Value {
    let mode = normalize_network_mode(&saved.network_mode);
    let mut matched = BTreeMap::new();
    let mut missing = Vec::new();
    for &host in HOSTS {
        if let Some(ip) = preferred_ip_in_state(&format!("https://{host}/"), saved, true) {
            matched.insert(host, ip);
        } else {
            missing.push(host);
        }
    }
    let active = mode == "cloudflare-direct" || (mode == "auto" && saved.cloudflare_acceleration_enabled);
    json!({
        "networkMode": mode,
        "customProxyUrl": saved.custom_proxy_url,
        "supportedCount": HOSTS.len(),
        "supportedHosts": HOSTS,
        "missingHosts": missing,
        "readyCount": matched.len(),
        "activeCount": if active { matched.len() } else { 0 },
        "enabled": saved.cloudflare_acceleration_enabled,
        "routes": matched,
    })
}

pub fn state_json() -> Value {
    let mut summary = routing_summary(&harbor_app_preferences::shell_state::load_from_env());
    let state = scan().lock().unwrap_or_else(|e| e.into_inner());
    summary["running"] = json!(state.running);
    summary["completed"] = json!(state.completed);
    summary["total"] = json!(HOSTS.len() * CANDIDATES.len());
    summary["results"] = json!(state.results);
    summary["message"] = json!(state.message);
    summary
}

pub fn start_scan() -> Result<(), String> {
    {
        let mut state = scan().lock().unwrap_or_else(|e| e.into_inner());
        if state.running { return Ok(()); }
        *state = ScanState { running: true, message: "正在验证各站的 HTTPS 直连线路…".into(), ..Default::default() };
    }
    if let Err(e) = std::thread::Builder::new().name("harbor-cdn-route-scan".into()).spawn(run_scan) {
        scan().lock().unwrap_or_else(|e| e.into_inner()).running = false;
        return Err(format!("无法启动线路检测：{e}"));
    }
    Ok(())
}

fn run_scan() {
    let collected = std::thread::scope(|scope| {
        let workers: Vec<_> = HOSTS.iter().map(|&host| scope.spawn(move || {
            let best = Mutex::new(None::<(String, u64, String)>);
            let failures = Mutex::new(Vec::<Value>::new());
            std::thread::scope(|inner_scope| {
                let mut handles = Vec::new();
                for &address in CANDIDATES {
                    let best_ref = &best;
                    let failures_ref = &failures;
                    handles.push(inner_scope.spawn(move || {
                        let ip = Ipv4Addr::from(address).to_string();
                        #[cfg(windows)]
                        let result = crate::wallpaper_downloader::probe_cloudflare_route(host, &ip);
                        #[cfg(not(windows))]
                        let result: Result<(u64, String), String> = Err("仅支持 Windows".into());
                        match result {
                            Ok((ms, colo)) => {
                                let mut guard = best_ref.lock().unwrap_or_else(|e| e.into_inner());
                                if guard.as_ref().is_none_or(|(_, old, _)| ms < *old) {
                                    *guard = Some((ip.clone(), ms, colo));
                                }
                            }
                            Err(error) => {
                                failures_ref
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push(json!({"ip": ip, "error": error}));
                            }
                        }
                        let snapshot = best_ref.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        let mut state = scan().lock().unwrap_or_else(|e| e.into_inner());
                        state.completed += 1;
                        state.results.insert(host.to_string(), match &snapshot {
                            Some((best_ip, ms, colo)) => json!({
                                "ip": best_ip,
                                "latencyMs": ms,
                                "colo": colo,
                                "status": "ready"
                            }),
                            None => json!({"status": "testing"}),
                        });
                    }));
                }
                for handle in handles {
                    let _ = handle.join();
                }
            });
            let final_best = best.into_inner().unwrap_or_else(|e| e.into_inner());
            let final_failures = failures.into_inner().unwrap_or_else(|e| e.into_inner());
            scan().lock().unwrap_or_else(|e| e.into_inner()).results.insert(host.to_string(), match &final_best {
                Some((ip, ms, colo)) => json!({
                    "ip": ip,
                    "latencyMs": ms,
                    "colo": colo,
                    "status": "ready"
                }),
                None => json!({"status": "unavailable", "failures": final_failures}),
            });
            (host.to_string(), final_best.map(|(ip, ms, _)| (ip, ms)))
        })).collect();
        workers.into_iter().filter_map(|w| w.join().ok()).collect::<Vec<_>>()
    });
    let routes: BTreeMap<_, _> = collected.into_iter().filter_map(|(host, best)| best.map(|(ip, _)| (host, ip))).collect();
    let count = routes.len();
    let saved = harbor_app_preferences::shell_state::update_in_env(|s| {
        s.cloudflare_preferred_ips = routes;
        s.cloudflare_acceleration_enabled = count > 0;
    });
    let mut state = scan().lock().unwrap_or_else(|e| e.into_inner());
    state.running = false;
    state.message = match saved {
        Ok(_) => format!("已匹配 {count}/{} 组站点，未匹配的站点继续按当前网络设置连接", HOSTS.len()),
        Err(e) => format!("保存线路失败：{e}"),
    };
    drop(state);
    crate::notify_studio_state_changed();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overrides_never_apply_to_http_other_origins_or_credentials() {
        for url in ["http://motionbgs.com/", "https://motionbgs.com.evil.test/",
            "https://user@motionbgs.com/", "https://127.0.0.1/", "https://www.bing.com/",
            "https://github.com/file", "https://wallhaven.cc:443/", "https://loopwalls.com/"] {
            assert_eq!(preferred_ip(url), None);
        }
        assert_eq!(route_host_for("w.wallhaven.cc"), Some("wallhaven.cc"));
        assert_eq!(route_host_for("th.wallhaven.cc"), Some("wallhaven.cc"));
        assert_eq!(route_host_for("wallpaperwaves.com"), Some("wallpaperwaves.com"));
        assert_eq!(route_host_for("loopwalls.com"), None);
    }

    #[test]
    fn cloudflare_cidr_validation_accepts_candidates_and_rejects_private_or_foreign_ips() {
        for &octets in CANDIDATES {
            assert!(is_allowed_cloudflare_ip(Ipv4Addr::from(octets)));
        }
        assert!(!is_allowed_cloudflare_ip(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_allowed_cloudflare_ip(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(!is_allowed_cloudflare_ip(Ipv4Addr::new(192, 168, 1, 1)));
        assert!(!is_allowed_cloudflare_ip(Ipv4Addr::new(8, 8, 8, 8)));
    }

    #[test]
    fn connect_tunnel_rejects_mismatched_host_and_relays_exact_host() {
        let upstream = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let upstream_addr = upstream.local_addr().unwrap();
        let echo_thread = std::thread::spawn(move || {
            if let Ok((mut socket, _)) = upstream.accept() {
                let mut buf = [0u8; 16];
                let count = socket.read(&mut buf).unwrap_or(0);
                let _ = socket.write_all(&buf[..count]);
            }
        });

        let reject_tunnel =
            PreferredConnectTunnel::start_unchecked("motionbgs.com", upstream_addr, 2000).unwrap();
        let mut bad_client = TcpStream::connect(reject_tunnel.proxy_spec()).unwrap();
        bad_client
            .write_all(b"CONNECT evil.example:443 HTTP/1.1\r\nHost: evil.example:443\r\n\r\n")
            .unwrap();
        let mut reply = String::new();
        bad_client.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 403"));

        let ok_tunnel =
            PreferredConnectTunnel::start_unchecked("motionbgs.com", upstream_addr, 2000).unwrap();
        let mut good_client = TcpStream::connect(ok_tunnel.proxy_spec()).unwrap();
        good_client
            .write_all(b"CONNECT motionbgs.com:443 HTTP/1.1\r\nHost: motionbgs.com:443\r\n\r\n")
            .unwrap();
        let mut header = [0u8; 39];
        good_client.read_exact(&mut header).unwrap();
        assert_eq!(&header, b"HTTP/1.1 200 Connection Established\r\n\r\n");
        good_client.write_all(b"ping").unwrap();
        let mut echoed = [0u8; 4];
        good_client.read_exact(&mut echoed).unwrap();
        assert_eq!(&echoed, b"ping");
        drop(good_client);
        let _ = echo_thread.join();
    }

    #[test]
    fn counts_valid_groups_separately_from_enabled_routes() {
        let mut saved = harbor_app_preferences::shell_state::ShellState::default();
        let address = Ipv4Addr::from(CANDIDATES[0]).to_string();
        for host in HOSTS.iter().take(3) {
            saved.cloudflare_preferred_ips.insert(host.to_string(), address.clone());
        }
        saved.cloudflare_preferred_ips.insert("th.wallhaven.cc".into(), address);
        saved.cloudflare_preferred_ips.insert(HOSTS[3].into(), "invalid".into());
        saved.network_mode = "auto".into();
        saved.cloudflare_acceleration_enabled = false;
        let report = routing_summary(&saved);
        assert_eq!(report["readyCount"], 3);
        assert_eq!(report["activeCount"], 0);
        assert_eq!(report["supportedCount"], 4);
        assert_eq!(report["missingHosts"], json!([HOSTS[3]]));
        saved.cloudflare_acceleration_enabled = true;
        assert_eq!(routing_summary(&saved)["activeCount"], 3);
        saved.network_mode = "custom-proxy".into();
        assert_eq!(routing_summary(&saved)["activeCount"], 0);
        saved.network_mode = "cloudflare-direct".into();
        assert_eq!(routing_summary(&saved)["activeCount"], 3);
    }

    #[test]
    fn three_network_modes_and_custom_proxy_validation() {
        assert_eq!(normalize_custom_proxy("127.0.0.1:7897").unwrap(), "127.0.0.1:7897");
        assert_eq!(normalize_custom_proxy("http://127.0.0.1:7897/").unwrap(), "127.0.0.1:7897");
        assert_eq!(normalize_custom_proxy("socks5://127.0.0.1:10808").unwrap(), "socks=127.0.0.1:10808");
        assert!(normalize_custom_proxy("127.0.0.1").is_err());
        assert!(normalize_custom_proxy("http://user:pass@127.0.0.1:7897").is_err());

        let mut state = harbor_app_preferences::shell_state::ShellState::default();
        state.cloudflare_acceleration_enabled = true;
        state
            .cloudflare_preferred_ips
            .insert("motionbgs.com".into(), "162.159.135.42".into());

        state.network_mode = "auto".into();
        assert_eq!(
            resolve_route_with_state("https://motionbgs.com/", &state, &state.network_mode),
            RouteDecision::CloudflareTunnel {
                ip: "162.159.135.42".into(),
                fallback_no_proxy: false,
            }
        );
        assert_eq!(
            resolve_route_with_state("https://loopwalls.com/", &state, &state.network_mode),
            RouteDecision::SystemProxy
        );

        state.network_mode = "cloudflare-direct".into();
        assert_eq!(
            resolve_route_with_state("https://loopwalls.com/", &state, &state.network_mode),
            RouteDecision::DirectNoProxy
        );

        state.network_mode = "custom-proxy".into();
        state.custom_proxy_url = "http://127.0.0.1:7897".into();
        assert_eq!(
            resolve_route_with_state("https://wallhaven.cc/api/v1/search", &state, &state.network_mode),
            RouteDecision::CustomProxy {
                proxy: "127.0.0.1:7897".into(),
            }
        );
    }
}
