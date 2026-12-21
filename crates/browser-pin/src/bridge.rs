//! An explicit loopback link to the browser's native sessions API.
//! Extension storage owns the selected profile; no global media keys or Shell lists are used.
use crate::sessions::{Binding, Browser, ClosedTab, State, MAX_CLOSED};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, io::{Read, Write}, net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

pub const EXTENSION_ID: &str = "ekljgnfjhmjngimmpkobeneeglcndiae";
const ENDPOINT: &str = "browser-session-endpoint-v1.json";
const REGISTRY: &str = "browser-session-links-v1.json";
const MAX_BODY: usize = 256 * 1024;
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }
fn token() -> Result<String, String> {
    let mut guid = windows_sys::core::GUID::from_u128(0);
    if unsafe { windows_sys::Win32::System::Com::CoCreateGuid(&mut guid) } < 0 { return Err("创建浏览器连接身份失败".into()); }
    Ok(format!("{:08x}{:04x}{:04x}{}", guid.data1, guid.data2, guid.data3, guid.data4.iter().map(|v| format!("{v:02x}")).collect::<String>()))
}
fn atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let before = fs::read(path).ok();
    let temporary = path.with_extension(format!("{}-new", token()?));
    let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&temporary).map_err(|e| e.to_string())?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
    if fs::read(path).ok() != before { return Err("浏览器连接配置已被其他进程修改".into()); }
    fs::rename(&temporary, path).map_err(|e| format!("保存浏览器连接配置失败：{e}"))
}
fn bounded_json<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<T, String> {
    let mut bytes = Vec::new(); fs::File::open(path).map_err(|e| e.to_string())?.take(MAX_BODY as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BODY { return Err("浏览器连接配置过大".into()); }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Endpoint { version: u32, port: u16, secret: String, pid: u32, generation: String }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link { pub token: String, pub binding: Binding }
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry { version: u32, links: Vec<Link> }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot { pub revision: u64, pub state: State, pub live: bool, pub label: String }
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Restore { request_id: String, session_id: String, revision: u64 }
#[derive(Default)]
struct Live { tabs: Vec<ClosedTab>, revision: u64, seen: u64, pending: Option<Restore>, ack: Option<Value> }
pub struct Server { stop: Arc<AtomicBool>, thread: Option<JoinHandle<()>>, root: PathBuf, endpoint: Endpoint }
impl Server {
    pub fn start(root: &Path) -> Result<Self, String> {
        crate::sessions::local_absolute(root)?; fs::create_dir_all(root).map_err(|e| e.to_string())?;
        if root.join(ENDPOINT).is_file() {
            let existing: Endpoint = bounded_json(&root.join(ENDPOINT))?;
            let alive = unsafe {
                use windows_sys::Win32::System::Threading::{OpenProcess, GetExitCodeProcess, PROCESS_QUERY_LIMITED_INFORMATION};
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, existing.pid);
                if process == 0 { windows_sys::Win32::Foundation::GetLastError() == 5 }
                else { let mut code = 0; let ok = GetExitCodeProcess(process, &mut code) != 0;
                    windows_sys::Win32::Foundation::CloseHandle(process); !ok || code == 259 }
            };
            if alive { return Err("此Dock配置已有浏览器会话服务".into()); }
        }
        let registry: Registry = if root.join(REGISTRY).is_file() { bounded_json(&root.join(REGISTRY))? } else { Registry { version: 1, links: Vec::new() } };
        if registry.version != 1 || registry.links.len() > 32 { return Err("浏览器连接版本或数量无效".into()); }
        for link in &registry.links { link.binding.validate()?; if link.token.len() != 32 { return Err("浏览器连接令牌无效".into()); } }
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let endpoint = Endpoint { version: 1, port: listener.local_addr().map_err(|e| e.to_string())?.port(), secret: token()?, pid: std::process::id(), generation: token()? };
        atomic(&root.join(ENDPOINT), &serde_json::to_vec(&endpoint).map_err(|e| e.to_string())?)?;
        let stop = Arc::new(AtomicBool::new(false)); let stop_worker = stop.clone(); let path = root.to_owned(); let ep = endpoint.clone();
        let worker = thread::Builder::new().name("browser-session-loopback".into()).spawn(move || {
            let mut registry = registry; let mut live = BTreeMap::<String, Live>::new();
            while !stop_worker.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, peer)) if peer.ip().is_loopback() => { let _ = serve(stream, &path, &ep, &mut registry, &mut live); }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(20)),
                    Err(_) => break,
                }
            }
        }).map_err(|e| e.to_string())?;
        Ok(Self { stop, thread: Some(worker), root: root.into(), endpoint })
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(("127.0.0.1", self.endpoint.port));
        if let Some(worker) = self.thread.take() { let _ = worker.join(); }
        if let Ok(ep) = bounded_json::<Endpoint>(&self.root.join(ENDPOINT)) {
            if ep.pid == self.endpoint.pid && ep.generation == self.endpoint.generation { let _ = fs::remove_file(self.root.join(ENDPOINT)); }
        }
    }
}

struct Request { path: String, token: String, origin: String, body: Value, method: String }
fn read_request(stream: &mut TcpStream) -> Result<Request, String> {
    // Winsock accepts inherit the nonblocking listener mode. Restore bounded
    // blocking reads so split HTTP headers/bodies do not become WSAEWOULDBLOCK.
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(Duration::from_secs(2))).map_err(|e| e.to_string())?;
    let start = Instant::now(); let mut data = Vec::new(); let header_end;
    loop {
        let mut buffer = [0; 4096]; let count = stream.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 { return Err("HTTP请求头被截断".into()); } data.extend_from_slice(&buffer[..count]);
        if let Some(index) = data.windows(4).position(|v| v == b"\r\n\r\n") { header_end = index + 4; break; }
        if data.len() > 16384 || start.elapsed() > Duration::from_secs(3) { return Err("HTTP请求头超限".into()); }
    }
    let header = std::str::from_utf8(&data[..header_end]).map_err(|_| "HTTP头不是UTF-8")?;
    let mut lines = header.lines(); let first = lines.next().ok_or("缺少HTTP请求行")?; let fields: Vec<_> = first.split_whitespace().collect();
    if fields.len() != 3 || fields[2] != "HTTP/1.1" || !fields[1].starts_with('/') || fields[1].contains("..") { return Err("HTTP请求行无效".into()); }
    let method = fields[0].to_owned(); let path = fields[1].to_owned(); let mut headers = BTreeMap::new();
    for line in lines.filter(|v| !v.is_empty()) { let (name, value) = line.split_once(':').ok_or("HTTP字段无效")?;
        if headers.insert(name.to_ascii_lowercase(), value.trim().to_owned()).is_some() { return Err("HTTP重复字段".into()); } }
    if headers.contains_key("transfer-encoding") { return Err("HTTP传输编码不支持".into()); }
    let length = headers.get("content-length").map(|v| v.parse::<usize>().map_err(|_| "HTTP长度无效")).transpose()?.unwrap_or(0);
    if length > MAX_BODY || header_end > 16384 { return Err("HTTP请求体超限".into()); }
    while data.len() < header_end + length { let mut buffer = [0; 4096]; let count = stream.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 || start.elapsed() > Duration::from_secs(3) { return Err("HTTP请求体被截断".into()); } data.extend(&buffer[..count]); }
    let body = if length == 0 { Value::Null } else { serde_json::from_slice(&data[header_end..header_end + length]).map_err(|e| e.to_string())? };
    Ok(Request { method, path, token: headers.get("x-harbor-token").cloned().unwrap_or_default(), origin: headers.get("origin").cloned().unwrap_or_default(), body })
}
fn reply(stream: &mut TcpStream, code: u16, origin: &str, body: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let cors = if origin.is_empty() { String::new() } else { format!("Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Headers: Content-Type, X-Harbor-Token\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nVary: Origin\r\n") };
    let header = format!("HTTP/1.1 {code} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n{cors}\r\n", bytes.len());
    stream.write_all(header.as_bytes()).and_then(|_| stream.write_all(&bytes)).map_err(|e| e.to_string())
}
fn serve(mut stream: TcpStream, root: &Path, endpoint: &Endpoint, registry: &mut Registry, lives: &mut BTreeMap<String, Live>) -> Result<(), String> {
    let request = match read_request(&mut stream) { Ok(v) => v, Err(e) => { let _ = reply(&mut stream, 400, "", &json!({"error":e})); return Err(e); } };
    let allowed_origin = request.origin.is_empty() || request.origin == format!("chrome-extension://{EXTENSION_ID}")
        || (request.origin.starts_with("moz-extension://") && request.origin.len() <= 80 && request.origin[16..].bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'));
    if !allowed_origin { return reply(&mut stream, 403, "", &json!({"error":"扩展来源不符"})); }
    if request.method == "OPTIONS" { return reply(&mut stream, 200, &request.origin, &json!({"ok":true})); }
    let local = request.origin.is_empty() && request.token == endpoint.secret;
    let result = (|| -> Result<Value, String> {
        if request.path == "/register" && request.method == "POST" && local {
            let binding: Binding = serde_json::from_value(request.body.clone()).map_err(|e| e.to_string())?; binding.validate()?;
            let link = if let Some(link) = registry.links.iter().find(|v| v.binding == binding) { link.clone() }
                else { if registry.links.len() >= 32 { return Err("浏览器配置连接达到32项".into()); }
                    let link = Link { token: token()?, binding }; registry.links.push(link.clone());
                    atomic(&root.join(REGISTRY), &serde_json::to_vec(registry).map_err(|e| e.to_string())?)?; link };
            return Ok(json!({"link":link,"port":endpoint.port,"extension_id":EXTENSION_ID}));
        }
        let credential = if local { request.body.get("token").and_then(Value::as_str).unwrap_or_default() } else { &request.token };
        let link = registry.links.iter().find(|v| v.token == credential).ok_or("浏览器配置连接未注册")?;
        let live = lives.entry(link.token.clone()).or_default();
        match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/publish") if !local => {
                if request.body.get("browser").and_then(Value::as_str) != Some(match link.binding.browser { Browser::Edge => "edge", Browser::Chrome => "chrome", Browser::Firefox => "firefox" }) { return Err("浏览器类型与连接不符".into()); }
                let tabs: Vec<ClosedTab> = serde_json::from_value(request.body.get("tabs").cloned().ok_or("会话快照缺少tabs")?).map_err(|e| e.to_string())?;
                if tabs.len() > MAX_CLOSED { return Err("关闭会话数量超限".into()); }
                let mut ids = BTreeMap::new(); for tab in &tabs { tab.validate()?; if ids.insert(&tab.session_id, ()).is_some() { return Err("关闭会话身份重复".into()); } }
                if live.seen == 0 || live.tabs != tabs { live.revision += 1; live.tabs = tabs; }
                live.seen = now(); Ok(json!({"ok":true,"revision":live.revision}))
            }
            ("GET", "/poll") if !local => { live.seen = now(); Ok(json!({"restore":live.pending,"generation":endpoint.generation})) }
            ("POST", "/ack") if !local => {
                let id = request.body.get("request_id").and_then(Value::as_str).ok_or("确认缺少request_id")?;
                if live.pending.as_ref().is_some_and(|v| v.request_id == id) { live.ack = Some(request.body.clone()); live.pending = None; }
                else if live.ack.as_ref().and_then(|v| v.get("request_id")).and_then(Value::as_str) != Some(id) { return Err("恢复确认身份不符".into()); }
                Ok(json!({"ok":true}))
            }
            ("POST", "/snapshot") if local => {
                let connected = live.seen != 0 && now().saturating_sub(live.seen) <= 90_000;
                Ok(serde_json::to_value(Snapshot { revision:live.revision, live:connected,
                    state: if connected { if live.tabs.is_empty() { State::Empty } else { State::Items(live.tabs.clone()) } } else { State::Unavailable("此配置的会话扩展尚未连接".into()) }, label:link.binding.label.clone() }).map_err(|e| e.to_string())?)
            }
            ("POST", "/restore") if local => {
                let revision = request.body.get("revision").and_then(Value::as_u64).ok_or("恢复缺少版本")?;
                let session_id = request.body.get("session_id").and_then(Value::as_str).ok_or("恢复缺少会话身份")?;
                if revision != live.revision || !live.tabs.iter().any(|v| v.session_id == session_id) { return Err("关闭会话已变化，请刷新后选择".into()); }
                if let Some(pending) = &live.pending {
                    if pending.revision == revision && pending.session_id == session_id {
                        return serde_json::to_value(pending).map_err(|e| e.to_string());
                    }
                    return Err("已有其他恢复请求".into());
                }
                if live.seen == 0 || now().saturating_sub(live.seen) > 90_000 { return Err("扩展未连接".into()); }
                let command = Restore { request_id:token()?, session_id:session_id.into(), revision };
                live.ack = None; live.pending = Some(command.clone()); Ok(serde_json::to_value(command).map_err(|e| e.to_string())?)
            }
            ("POST", "/result") if local => Ok(json!({"ack":live.ack})),
            _ => Err("浏览器会话请求未授权".into()),
        }
    })();
    match result { Ok(body) => reply(&mut stream, 200, &request.origin, &body), Err(error) => reply(&mut stream, 400, &request.origin, &json!({"error":error})) }
}

#[derive(Clone)]
pub struct Client { endpoint: Endpoint }
impl Client {
    pub fn open(root: &Path) -> Result<Self, String> {
        let endpoint: Endpoint = bounded_json(&root.join(ENDPOINT))?;
        if endpoint.version != 1 || endpoint.port == 0 || endpoint.secret.len() != 32 { return Err("浏览器服务身份无效".into()); }
        Ok(Self { endpoint })
    }
    pub fn register(&self, binding: &Binding) -> Result<Link, String> {
        let value = call(self.endpoint.port, &self.endpoint.secret, "POST", "/register", &serde_json::to_value(binding).map_err(|e| e.to_string())?)?;
        serde_json::from_value(value.get("link").cloned().ok_or("服务未返回配置连接")?).map_err(|e| e.to_string())
    }
    pub fn snapshot(&self, link: &Link) -> Result<Snapshot, String> {
        serde_json::from_value(call(self.endpoint.port, &self.endpoint.secret, "POST", "/snapshot", &json!({"token":link.token}))?).map_err(|e| e.to_string())
    }
    pub fn connection_url(&self, link: &Link) -> Result<String, String> {
        let value = json!({"port":self.endpoint.port,"token":link.token,"browser":link.binding.browser,"label":link.binding.label});
        let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        let fragment: String = bytes.iter().map(|v| format!("%{v:02X}")).collect();
        Ok(format!("chrome-extension://{EXTENSION_ID}/options.html#{fragment}"))
    }
    pub fn restore(&self, link: &Link, revision: u64, session: &str) -> Result<String, String> {
        let response = call(self.endpoint.port, &self.endpoint.secret, "POST", "/restore", &json!({"token":link.token,"revision":revision,"session_id":session}))?;
        let id = response.get("request_id").and_then(Value::as_str).ok_or("恢复未返回请求身份")?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let result = call(self.endpoint.port, &self.endpoint.secret, "POST", "/result", &json!({"token":link.token}))?;
            if let Some(ack) = result.get("ack").filter(|v| !v.is_null()) {
                if ack.get("request_id").and_then(Value::as_str) != Some(id) { return Err("恢复结果身份不符".into()); }
                return if ack.get("ok").and_then(Value::as_bool) == Some(true) { Ok("已由所连接配置的浏览器恢复关闭会话".into()) }
                    else { Err(ack.get("error").and_then(Value::as_str).unwrap_or("浏览器恢复失败").into()) };
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err("浏览器恢复尚未确认；请等待当前请求结果并刷新".into())
    }
    pub fn port(&self) -> u16 { self.endpoint.port }
}
pub fn call(port: u16, secret: &str, method: &str, path: &str, body: &Value) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        match call_once(port, secret, method, path, body, deadline.saturating_duration_since(Instant::now())) {
            Err(error) if (error.contains("10053") || error.contains("10054")) && Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            result => return result,
        }
    }
}
fn call_once(port: u16, secret: &str, method: &str, path: &str, body: &Value, budget: Duration) -> Result<Value, String> {
    if budget.is_zero() { return Err("浏览器服务传输期限".into()); }
    let mut stream = TcpStream::connect_timeout(&SocketAddr::from(([127,0,0,1],port)), budget.min(Duration::from_secs(1))).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(budget.min(Duration::from_secs(4)))).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(budget.min(Duration::from_secs(2)))).map_err(|e| e.to_string())?;
    let bytes = if method == "GET" { Vec::new() } else { serde_json::to_vec(body).map_err(|e| e.to_string())? };
    let header = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Harbor-Token: {secret}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len());
    stream.write_all(header.as_bytes()).and_then(|_| stream.write_all(&bytes)).map_err(|e| e.to_string())?;
    let mut response = Vec::new(); stream.take(MAX_BODY as u64 + 16385).read_to_end(&mut response).map_err(|e| e.to_string())?;
    let split = response.windows(4).position(|v| v == b"\r\n\r\n").ok_or("浏览器服务响应缺少HTTP头")?;
    let header = std::str::from_utf8(&response[..split]).map_err(|_| "服务响应头无效")?;
    let value: Value = serde_json::from_slice(&response[split+4..]).map_err(|e| e.to_string())?;
    if !header.starts_with("HTTP/1.1 200 ") { return Err(value.get("error").and_then(Value::as_str).unwrap_or("浏览器服务拒绝请求").into()); }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn loopback_profiles_restore_and_stale_snapshot_are_isolated() {
        let root = std::env::temp_dir().join(format!("harbor-browser-{}", token().unwrap())); fs::create_dir(&root).unwrap();
        let executable = root.join("msedge.exe"); fs::write(&executable, b"owned test fixture, never executed").unwrap();
        let _server = Server::start(&root).unwrap(); let client = Client::open(&root).unwrap();
        let binding = Binding { browser: Browser::Edge, executable, args:vec![], profile:root.join("Default"), label:"Default".into() };
        let link = client.register(&binding).unwrap(); let mut other = binding.clone(); other.args = vec!["--profile-directory=Other".into()]; other.profile = root.join("Other"); other.label = "Other".into();
        let other = client.register(&other).unwrap(); assert_ne!(link.token, other.token);
        let body = serde_json::to_vec(&json!({"token":link.token})).unwrap();
        let header = format!("POST /snapshot HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Harbor-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            client.port(), client.endpoint.secret, body.len());
        let mut split = TcpStream::connect(("127.0.0.1", client.port())).unwrap();
        split.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        split.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
        let midpoint = header.len() / 2;
        split.write_all(&header.as_bytes()[..midpoint]).unwrap();
        thread::sleep(Duration::from_millis(120));
        split.write_all(&header.as_bytes()[midpoint..]).unwrap();
        thread::sleep(Duration::from_millis(120));
        split.write_all(&body).unwrap();
        let mut response = Vec::new(); split.read_to_end(&mut response).unwrap();
        assert!(response.starts_with(b"HTTP/1.1 200 "), "split HTTP request must remain a complete bounded request");
        let end = response.windows(4).position(|v| v == b"\r\n\r\n").unwrap() + 4;
        let snapshot: Snapshot = serde_json::from_slice(&response[end..]).unwrap();
        assert!(!snapshot.live); assert_eq!(snapshot.label, "Default");
        let tab = ClosedTab { session_id:"71".into(), title:"owned".into(), url:"https://example.test/71".into(), closed_at_ms:17, window:false };
        call(client.port(), &link.token, "POST", "/publish", &json!({"browser":"edge","tabs":[tab]})).unwrap();
        let snapshot = client.snapshot(&link).unwrap(); assert!(snapshot.live); assert!(!client.snapshot(&other).unwrap().live);
        assert!(call(client.port(), &other.token, "POST", "/publish", &json!({"browser":"chrome","tabs":[]})).is_err());
        assert!(call(client.port(), "wrong", "POST", "/publish", &json!({"browser":"edge","tabs":[]})).is_err());
        assert!(call(client.port(), &client.endpoint.secret, "POST", "/restore", &json!({"token":link.token,"revision":0,"session_id":"71"})).is_err());
        let first = call(client.port(), &client.endpoint.secret, "POST", "/restore", &json!({"token":link.token,"revision":snapshot.revision,"session_id":"71"})).unwrap();
        let second = call(client.port(), &client.endpoint.secret, "POST", "/restore", &json!({"token":link.token,"revision":snapshot.revision,"session_id":"71"})).unwrap();
        assert_eq!(first["request_id"], second["request_id"]);
        let responder = client.clone(); let credential = link.token.clone();
        let worker = thread::spawn(move || { let deadline = Instant::now()+Duration::from_secs(5); loop {
            let poll=call(responder.port(), &credential,"GET","/poll",&Value::Null).unwrap();
            if let Some(command)=poll.get("restore").filter(|v| !v.is_null()) {
                assert_eq!(command["session_id"],"71"); call(responder.port(),&credential,"POST","/ack",&json!({"request_id":command["request_id"],"ok":true})).unwrap(); break;
            } assert!(Instant::now()<deadline); thread::sleep(Duration::from_millis(20)); } });
        assert!(client.restore(&link,snapshot.revision,"71").unwrap().contains("浏览器恢复")); worker.join().unwrap();
        assert!(!client.snapshot(&other).unwrap().live);
    }
}
