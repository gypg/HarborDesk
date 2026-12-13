//! Optional third-party visual runtime. Exact Folia/Mineradio assets retain their
//! licenses; audio, platform credentials and queue state remain in Rust.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
mod audio;
#[cfg(windows)]
mod process;
pub const MODES: [&str; 15] = [
    "mineradio",
    "classic",
    "cadenza",
    "partita",
    "fume",
    "tilt",
    "monet",
    "sonnet",
    "cappella",
    "diorama",
    "pendolo",
    "tempera",
    "nebbia",
    "hanabi",
    "machi",
];

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub browser: PathBuf,
    pub assets: PathBuf,
    pub mode: String,
    #[serde(default)]
    pub headless: bool,
}
#[derive(Deserialize)]
struct Manifest {
    version: u32,
    files: BTreeMap<String, String>,
}
pub fn verify(config: &Config) -> Result<BTreeMap<String, PathBuf>, String> {
    if config.version != 1 {
        return Err("visual-config-version".into());
    }
    if !MODES.contains(&config.mode.as_str())
        || !config.browser.is_absolute()
        || !config.browser.is_file()
        || !config.assets.is_absolute()
    {
        return Err("visual-config-fields".into());
    }
    let root = fs::canonicalize(&config.assets).map_err(|e| e.to_string())?;
    let manifest_path = root.join("manifest50.json");
    let data = fs::read(&manifest_path).map_err(|e| e.to_string())?;
    if data.len() > 256 * 1024 {
        return Err("visual-manifest-size".into());
    }
    let m: Manifest = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    if m.version != 1 || m.files.is_empty() || m.files.len() > 1024 {
        return Err("visual-manifest-version".into());
    }
    let mut files = BTreeMap::new();
    for (name, hash) in m.files {
        let p = Path::new(&name);
        if p.is_absolute()
            || p.components()
                .any(|p| !matches!(p, std::path::Component::Normal(_)))
            || name.contains(['\\', ':'])
        {
            return Err("visual-asset-path".into());
        }
        let path = fs::canonicalize(root.join(p)).map_err(|e| e.to_string())?;
        if !path.starts_with(&root)
            || fs::metadata(&path).map_err(|e| e.to_string())?.len() > 32 * 1024 * 1024
        {
            return Err("visual-asset-bound".into());
        }
        if format!(
            "{:x}",
            Sha256::digest(fs::read(&path).map_err(|e| e.to_string())?)
        ) != hash
        {
            return Err(format!("visual-asset-hash: {name}"));
        }
        files.insert(name, path);
    }
    for name in ["index50.html", "host50.js"] {
        let path = root.join(name);
        if !path.is_file() {
            return Err(format!("visual-host-missing: {name}"));
        }
        files.insert(name.into(), path);
    }
    Ok(files)
}
struct Shared {
    state: Mutex<Value>,
    events: Mutex<Vec<Value>>,
    disposed: AtomicBool,
    stop: AtomicBool,
}
pub struct Runtime {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    root: PathBuf,
    audio: Option<audio::Loopback>,
    audio_shutdown: Option<Value>,
    #[cfg(windows)]
    child: Option<process::Child>,
}
impl Runtime {
    pub fn start(config: &Config, profile: &Path) -> Result<Self, String> {
        let files = verify(config)?;
        fs::create_dir_all(profile).map_err(|e| e.to_string())?;
        let root = fs::canonicalize(profile).map_err(|e| e.to_string())?;
        let shared = Arc::new(Shared {
            state: Mutex::new(
                json!({"revision":0,"lines":[],"activeLineIndex":-1,"currentTime":0,"duration":0,"playing":false,"visible":true}),
            ),
            events: Mutex::new(vec![]),
            disposed: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let server = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        server.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = server.local_addr().map_err(|e| e.to_string())?.port();
        let token = format!(
            "{:x}",
            Sha256::digest(
                format!(
                    "{}|{}|{:?}",
                    root.display(),
                    std::process::id(),
                    std::time::SystemTime::now()
                )
                .as_bytes()
            )
        );
        let server_token = token.clone();
        let state = shared.clone();
        let worker = thread::Builder::new()
            .name("HarborMusic50VisualHTTP".into())
            .spawn(move || {
                let files = Arc::new(files);
                let mut clients: Vec<JoinHandle<()>> = Vec::new();
                while !state.stop.load(Ordering::Acquire) {
                    let mut i = 0;
                    while i < clients.len() {
                        if clients[i].is_finished() {
                            let t = clients.swap_remove(i);
                            let _ = t.join();
                        } else {
                            i += 1;
                        }
                    }
                    match server.accept() {
                        Ok((mut socket, _)) if clients.len() < 128 => {
                            let state = state.clone();
                            let token = server_token.clone();
                            let files = files.clone();
                            if let Ok(t) = thread::Builder::new()
                                .name("Music50VisualRequest".into())
                                .spawn(move || {
                                    // Accepted Windows sockets inherit the listener's nonblocking mode.
                                    // Per-request blocking deadlines must govern module reads/writes.
                                    let _ = socket.set_nonblocking(false);
                                    if let Err(detail) = serve(&mut socket, &token, &files, &state)
                                    {
                                        let mut events =
                                            state.events.lock().unwrap_or_else(|e| e.into_inner());
                                        if events.len() < 4096 {
                                            events.push(
                                                json!({"event":"http-error","message":detail}),
                                            );
                                        }
                                    }
                                })
                            {
                                clients.push(t);
                            }
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10))
                        }
                        Err(_) => break,
                    }
                }
                for t in clients {
                    let _ = t.join();
                }
            })
            .map_err(|e| e.to_string())?;
        let url = format!(
            "http://127.0.0.1:{port}/{token}/index50.html#{}",
            config.mode
        );
        #[cfg(windows)]
        let child = match process::Child::start(config, &root, &url) {
            Ok(c) => Some(c),
            Err(e) => {
                shared.stop.store(true, Ordering::Release);
                let _ = worker.join();
                return Err(e);
            }
        };
        let audio = audio::Loopback::start();
        Ok(Self {
            shared,
            worker: Some(worker),
            root,
            audio: Some(audio),
            audio_shutdown: None,
            #[cfg(windows)]
            child,
        })
    }
    pub fn audio_analysis(&self) -> Value {
        self.audio
            .as_ref()
            .map(audio::Loopback::analysis)
            .unwrap_or_else(|| json!({"energy":0.0,"bins":vec![0.0;32],"eq24":vec![0.0;24]}))
    }
    pub fn publish(&self, mut state: Value) -> Result<(), String> {
        if !state.is_object() {
            return Err("visual-state-object".into());
        }
        let bytes = serde_json::to_vec(&state).map_err(|e| e.to_string())?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err("visual-state-size".into());
        }
        let mut old = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state["revision"] = json!(old["revision"].as_u64().unwrap_or(0).wrapping_add(1));
        *old = state;
        Ok(())
    }
    pub fn evidence(&self) -> Value {
        json!({"events":self.shared.events.lock().unwrap_or_else(|e|e.into_inner()).clone(),"disposed":self.shared.disposed.load(Ordering::Acquire),"audio":self.audio.as_ref().map(audio::Loopback::evidence),"audio_shutdown":self.audio_shutdown})
    }
    pub fn shutdown(&mut self) -> Value {
        if self.worker.is_none() {
            return self.evidence();
        }
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner())["close"] = json!(true);
        let start = Instant::now();
        self.audio_shutdown = self.audio.take().map(|mut audio| audio.close());
        while !self.shared.disposed.load(Ordering::Acquire)
            && start.elapsed() < Duration::from_secs(8)
        {
            thread::sleep(Duration::from_millis(20));
        }
        #[cfg(windows)]
        let child = self
            .child
            .take()
            .map(|mut c| c.close(Duration::from_secs(8)));
        #[cfg(not(windows))]
        let child: Option<Value> = None;
        self.shared.stop.store(true, Ordering::Release);
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
        let value = json!({"renderer":self.evidence(),"process":child,"audio_shutdown":self.audio_shutdown,"shutdown_ms":start.elapsed().as_millis()});
        let temp = self.root.join("visual-shutdown.new");
        let _ = fs::write(&temp, serde_json::to_vec_pretty(&value).unwrap());
        let _ = fs::rename(temp, self.root.join("visual-shutdown.json"));
        value
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
    }
}
pub fn lyric_state(
    doc: Option<&harbor_music_lyrics::timed::Document>,
    position: u64,
    playing: bool,
    visible: bool,
    title: &str,
    analysis: Value,
) -> Value {
    let lines=doc.map(|d|d.lines.iter().map(|l|json!({"fullText":l.text,"startTime":l.start_ms as f64/1000.0,"endTime":l.end_ms as f64/1000.0,"words":l.words.iter().map(|w|json!({"text":w.text,"startTime":w.start_ms as f64/1000.0,"endTime":w.end_ms as f64/1000.0})).collect::<Vec<_>>(),"translation":l.translation,"romanization":l.romanization})).collect::<Vec<_>>()).unwrap_or_default();
    let active = doc
        .and_then(|d| {
            d.lines
                .iter()
                .enumerate()
                .rev()
                .find(|(_, l)| l.start_ms <= position && position < l.end_ms)
                .map(|(i, _)| i as i64)
        })
        .unwrap_or(-1);
    json!({"lines":lines,"activeLineIndex":active,"currentTime":position as f64/1000.0,"duration":doc.and_then(|d|d.lines.last()).map(|l|l.end_ms as f64/1000.0).unwrap_or(0.0),"playing":playing,"visible":visible,"analysis":analysis,"current":{"title":title,"artist":""}})
}
fn serve(
    socket: &mut TcpStream,
    token: &str,
    files: &BTreeMap<String, PathBuf>,
    shared: &Shared,
) -> Result<(), String> {
    socket
        .set_read_timeout(Some(Duration::from_millis(700)))
        .map_err(|e| e.to_string())?;
    socket
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    let end;
    loop {
        let mut chunk = [0u8; 2048];
        let n = socket.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("visual-http-empty".into());
        }
        bytes.extend_from_slice(&chunk[..n]);
        if bytes.len() > 65536 {
            return Err("visual-http-header-size".into());
        }
        if let Some(p) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
            end = p + 4;
            break;
        }
    }
    let head = std::str::from_utf8(&bytes[..end]).map_err(|e| e.to_string())?;
    let mut first = head.lines().next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("");
    let target = first.next().unwrap_or("");
    let Some(name) = target.strip_prefix(&format!("/{token}/")) else {
        return response(socket, 404, "text/plain", b"not found");
    };
    if name == "state" && method == "GET" {
        return response(
            socket,
            200,
            "application/json",
            &serde_json::to_vec(&*shared.state.lock().unwrap_or_else(|e| e.into_inner())).unwrap(),
        );
    }
    if name == "report" && method == "POST" {
        let length = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(str::trim)
                    .and_then(|s| s.parse::<usize>().ok())
            })
            .ok_or("visual-http-length")?;
        if length > 4096 {
            return Err("visual-report-size".into());
        }
        let mut body = bytes[end..].to_vec();
        while body.len() < length {
            let mut chunk = [0u8; 1024];
            let n = socket.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("visual-report-truncated".into());
            }
            body.extend_from_slice(&chunk[..n]);
        }
        let v: Value = serde_json::from_slice(&body[..length]).map_err(|e| e.to_string())?;
        if v["event"] == "disposed" {
            shared.disposed.store(true, Ordering::Release);
        }
        let mut events = shared.events.lock().unwrap_or_else(|e| e.into_inner());
        if events.len() < 4096 {
            events.push(v);
        }
        return response(socket, 200, "application/json", b"{\"ok\":true}");
    }
    if method != "GET" {
        return response(socket, 405, "text/plain", b"method");
    }
    if let Some(path) = files.get(name) {
        let kind = match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
            "html" => "text/html; charset=utf-8",
            "js" => "text/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "json" => "application/json",
            "png" => "image/png",
            "woff2" => "font/woff2",
            _ => "application/octet-stream",
        };
        return response(
            socket,
            200,
            kind,
            &fs::read(path).map_err(|e| e.to_string())?,
        );
    }
    response(socket, 404, "text/plain", b"not found")
}
fn response(s: &mut TcpStream, status: u16, kind: &str, bytes: &[u8]) -> Result<(), String> {
    write!(s,"HTTP/1.1 {status} OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\r\n",bytes.len()).map_err(|e|e.to_string())?;
    s.write_all(bytes).map_err(|e| e.to_string())
}
