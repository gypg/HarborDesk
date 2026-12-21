//! Test-only owned loopback service. Included by integration tests, never by production binaries.
#![allow(dead_code)]
use harbor_account_core::{
    config::{Config, Mode},
    crypto, protocol, strict_json,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};
use windows_sys::Win32::Security::Cryptography::*;

pub const USER: &str = "account44-owned-qa-user-20261212";
pub fn png() -> Vec<u8> {
    crypto::unb64("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8_x8AAwMCAO-aXx8AAAAASUVORK5CYII").unwrap()
}
pub struct Signer {
    algorithm: BCRYPT_ALG_HANDLE,
    key: BCRYPT_KEY_HANDLE,
    pub jwks: Value,
}
impl Signer {
    pub fn new() -> Self {
        unsafe {
            let mut algorithm = std::ptr::null_mut();
            let mut key = std::ptr::null_mut();
            assert!(
                BCryptOpenAlgorithmProvider(
                    &mut algorithm,
                    BCRYPT_RSA_ALGORITHM,
                    std::ptr::null(),
                    0
                ) >= 0
            );
            assert!(BCryptGenerateKeyPair(algorithm, &mut key, 2048, 0) >= 0);
            assert!(BCryptFinalizeKeyPair(key, 0) >= 0);
            let mut size = 0;
            assert!(
                BCryptExportKey(
                    key,
                    std::ptr::null_mut(),
                    BCRYPT_RSAPUBLIC_BLOB,
                    std::ptr::null_mut(),
                    0,
                    &mut size,
                    0
                ) >= 0
            );
            let mut blob = vec![0; size as usize];
            assert!(
                BCryptExportKey(
                    key,
                    std::ptr::null_mut(),
                    BCRYPT_RSAPUBLIC_BLOB,
                    blob.as_mut_ptr(),
                    size,
                    &mut size,
                    0
                ) >= 0
            );
            let e = u32::from_le_bytes(blob[8..12].try_into().unwrap()) as usize;
            let n = u32::from_le_bytes(blob[12..16].try_into().unwrap()) as usize;
            let jwks = json!({"keys":[{"kty":"RSA","kid":"account44-owned-key","use":"sig","key_ops":["verify"],"n":crypto::b64(&blob[24+e..24+e+n]),"e":crypto::b64(&blob[24..24+e])}]});
            Self {
                algorithm,
                key,
                jwks,
            }
        }
    }
    pub fn sign(&self, claims: &Value, alg: &str) -> String {
        let message = format!(
            "{}.{}",
            crypto::b64(
                serde_json::to_string(&json!({"alg":alg,"typ":"JWT","kid":"account44-owned-key"}))
                    .unwrap()
                    .as_bytes()
            ),
            crypto::b64(serde_json::to_vec(claims).unwrap().as_slice())
        );
        let hash = crypto::digest(message.as_bytes(), alg == "RS512");
        let mut size = 0;
        let pad = BCRYPT_PKCS1_PADDING_INFO {
            pszAlgId: if alg == "RS512" {
                BCRYPT_SHA512_ALGORITHM
            } else {
                BCRYPT_SHA256_ALGORITHM
            },
        };
        unsafe {
            assert!(
                BCryptSignHash(
                    self.key,
                    &pad as *const _ as _,
                    hash.as_ptr(),
                    hash.len() as u32,
                    std::ptr::null_mut(),
                    0,
                    &mut size,
                    BCRYPT_PAD_PKCS1
                ) >= 0
            );
            let mut sig = vec![0; size as usize];
            assert!(
                BCryptSignHash(
                    self.key,
                    &pad as *const _ as _,
                    hash.as_ptr(),
                    hash.len() as u32,
                    sig.as_mut_ptr(),
                    size,
                    &mut size,
                    BCRYPT_PAD_PKCS1
                ) >= 0
            );
            format!("{message}.{}", crypto::b64(&sig))
        }
    }
}
impl Drop for Signer {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyKey(self.key);
            BCryptCloseAlgorithmProvider(self.algorithm, 0);
        }
    }
}
pub struct Controls {
    pub fail: BTreeMap<String, u32>,
    pub inactive: bool,
    pub omit_refresh_id: bool,
    pub bad_refresh_subject: bool,
    pub wrong_userinfo: bool,
    pub token_delay_ms: u64,
    pub rotate_then_profile_failure: bool,
    pub token_requests: u32,
    pub rejected_reuse: u32,
    pub rotations: u32,
    pub events: Vec<Value>,
    pub transport_events: Vec<Value>,
    pub grants: u32,
    pub quota_limit: u32,
    pub avatar_put_status: u32,
    pub access_expiry_seconds: i64,
    pub duplicate_token_json: bool,
    pub emit_date_header: bool,
    pub server_time_offset_seconds: i64,
    pub once: BTreeMap<String, u32>,
    registered: BTreeSet<String>,
    codes: BTreeMap<String, (String, String)>,
    refresh: String,
    access: String,
    display_name: String,
    avatar: String,
    liked: bool,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            fail: BTreeMap::new(),
            inactive: false,
            omit_refresh_id: false,
            bad_refresh_subject: false,
            wrong_userinfo: false,
            token_delay_ms: 0,
            rotate_then_profile_failure: false,
            token_requests: 0,
            rejected_reuse: 0,
            rotations: 0,
            events: Vec::new(),
            transport_events: Vec::new(),
            grants: 0,
            quota_limit: 10,
            avatar_put_status: 200,
            access_expiry_seconds: 3600,
            duplicate_token_json: false,
            emit_date_header: false,
            server_time_offset_seconds: 0,
            once: BTreeMap::new(),
            registered: BTreeSet::new(),
            codes: BTreeMap::new(),
            refresh: String::new(),
            access: String::new(),
            display_name: "Owned QA User".into(),
            avatar: String::new(),
            liked: false,
        }
    }
}
pub struct OwnedServer {
    pub origin: String,
    pub config: Config,
    pub control: Arc<Mutex<Controls>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}
impl OwnedServer {
    pub fn start() -> Self {
        Self::start_with_redirect("harbordock://login".into())
    }
    pub fn start_with_redirect(redirect_uri: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let origin = format!("http://127.0.0.1:{}", addr.port());
        let config = Config {
            mode: Mode::QaLoopback,
            issuer: origin.clone(),
            account_origin: origin.clone(),
            static_origin: origin.clone(),
            client_id: "account44-owned-loopback-client".into(),
            redirect_uri,
            timeout_ms: 2000,
            ..Config::default()
        };
        let control = Arc::new(Mutex::new(Controls::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (ctl, end, c) = (control.clone(), stop.clone(), config.clone());
        let worker = thread::spawn(move || {
            let signer = Signer::new();
            let (requests, incoming) =
                mpsc::channel::<(TcpStream, std::result::Result<Incoming, String>)>();
            let mut readers: Vec<thread::JoinHandle<()>> = Vec::new();
            while !end.load(Ordering::SeqCst) {
                // WinHTTP can pre-open an idle TCP connection. Read each accepted socket independently
                // so that an idle connection never blocks a later request behind its receive timeout.
                loop {
                    match listener.accept() {
                        Ok((mut socket, peer)) => {
                            assert!(peer.ip().is_loopback());
                            socket
                                .set_read_timeout(Some(Duration::from_secs(2)))
                                .unwrap();
                            socket
                                .set_write_timeout(Some(Duration::from_secs(2)))
                                .unwrap();
                            let requests = requests.clone();
                            readers.push(thread::spawn(move || {
                                let request = read_request(&mut socket);
                                let _ = requests.send((socket, request));
                            }));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => return,
                    }
                }
                while let Ok((mut socket, request)) = incoming.try_recv() {
                    let r = match request {
                        Ok(r) => r,
                        Err(error) => {
                            ctl.lock()
                                .unwrap()
                                .transport_events
                                .push(json!({"connection_read":error,"request_routed":false}));
                            continue;
                        }
                    };
                    let (status, body, location, delay, date_header) = {
                        let mut s = ctl.lock().unwrap();
                        let response = route(&c, &signer, &mut s, &r);
                        let delay = if r.path.starts_with("/api/login/oauth/access_token") {
                            s.token_delay_ms
                        } else {
                            0
                        };
                        let date_header = if s.emit_date_header {
                            Some(format_http_date(
                                harbor_account_core::now() + s.server_time_offset_seconds,
                            ))
                        } else {
                            None
                        };
                        s.events.push(json!({"method":r.method,"path":r.path.split('?').next().unwrap(),"bearer":r.headers.contains_key("authorization"),"device":r.headers.contains_key("x-lume-device-id"),"status":response.0}));
                        (response.0, response.1, response.2, delay, date_header)
                    };
                    if delay > 0 {
                        thread::sleep(Duration::from_millis(delay));
                    }
                    let mut extra = location
                        .map(|s| format!("Location: {s}\r\n"))
                        .unwrap_or_default();
                    if let Some(date) = date_header {
                        extra.push_str(&format!("Date: {date}\r\n"));
                    }
                    let reason = match status {
                        200 => "OK",
                        201 => "Created",
                        302 => "Found",
                        400 => "Bad Request",
                        401 => "Unauthorized",
                        403 => "Forbidden",
                        404 => "Not Found",
                        429 => "Too Many Requests",
                        _ => "Service Unavailable",
                    };
                    let header = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n", body.len());
                    let mut response = header.into_bytes();
                    response.extend(body);
                    let result = socket.write_all(&response).and_then(|_| socket.flush());
                    if let Err(error) = result {
                        ctl.lock()
                            .unwrap()
                            .transport_events
                            .push(json!({"response_write_error":format!("{:?}",error.kind())}));
                    }
                    // Drain in its own reader so the signing/accept loop never stalls on a closing peer.
                    let _ = socket.shutdown(std::net::Shutdown::Write);
                    let _ = socket.set_read_timeout(Some(Duration::from_millis(100)));
                    readers.push(thread::spawn(move || {
                        let _ = std::io::copy(&mut socket, &mut std::io::sink());
                    }));
                }
                readers.retain(|r| !r.is_finished());
                thread::sleep(Duration::from_millis(3));
            }
            drop(incoming);
            for reader in readers {
                let _ = reader.join();
            }
        });
        let server = Self {
            origin,
            config,
            control,
            stop,
            thread: Some(worker),
        };
        let register = server.request(
            "POST",
            "/qa/register",
            serde_json::to_vec(
                &json!({"id":USER,"owner":"account44-qa","purpose":"owned contract test"}),
            )
            .unwrap(),
        );
        assert_eq!(register.0, 201);
        server
    }
    pub fn request(
        &self,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> (u32, Value, BTreeMap<String, String>) {
        raw(&self.origin, method, path, body)
    }
    pub fn authorize(&self, url: &str) -> String {
        let path = url.strip_prefix(&self.origin).unwrap();
        let reply = self.request("GET", path, Vec::new());
        assert_eq!(reply.0, 302);
        reply.2["location"].clone()
    }
    pub fn dump(&self, name: &str) {
        let p = test_root::root("contracts");
        std::fs::create_dir_all(&p).unwrap();
        let control = self.control.lock().unwrap();
        let events = &control.events;
        let transport_events = &control.transport_events;
        std::fs::write(p.join(format!("{name}.json")),serde_json::to_vec_pretty(&json!({"qualification":"owned-loopback-contract","registered_user":USER,"external_login":"pending","events":events,"transport_events":transport_events})).unwrap()).unwrap();
    }
}
impl Drop for OwnedServer {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.dump(&format!(
                "failed-{}",
                self.origin.rsplit(':').next().unwrap()
            ));
        }
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}
struct Incoming {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}
fn read_request(s: &mut TcpStream) -> std::result::Result<Incoming, String> {
    let mut bytes = Vec::new();
    let mut buf = [0; 8192];
    let (header_end, header) = loop {
        let n = s
            .read(&mut buf)
            .map_err(|e| format!("header read: {:?}, {} bytes", e.kind(), bytes.len()))?;
        if n == 0 {
            return Err(format!("header EOF: {} bytes", bytes.len()));
        }
        bytes.extend_from_slice(&buf[..n]);
        if bytes.len() > 3 * 1024 * 1024 {
            return Err("header exceeds cap".into());
        }
        if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break (
                i + 4,
                String::from_utf8(bytes[..i].to_vec()).map_err(|_| "header not UTF-8")?,
            );
        }
    };
    let mut lines = header.split("\r\n");
    let first: Vec<_> = lines
        .next()
        .ok_or("missing request line")?
        .split(' ')
        .collect();
    if first.len() != 3 {
        return Err(format!("request line has {} fields", first.len()));
    }
    let mut headers = BTreeMap::new();
    for l in lines {
        let (k, v) = l
            .split_once(':')
            .ok_or_else(|| format!("header without colon ({} bytes)", l.len()))?;
        headers.insert(k.to_ascii_lowercase(), v.trim().into());
    }
    let length: usize = headers
        .get("content-length")
        .and_then(|v: &String| v.parse().ok())
        .unwrap_or(0);
    if length > 3 * 1024 * 1024 {
        return Err("body exceeds cap".into());
    }
    if headers.contains_key("transfer-encoding") {
        return Err("unexpected chunked request".into());
    }
    if headers
        .get("expect")
        .is_some_and(|v| v.eq_ignore_ascii_case("100-continue"))
    {
        s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .map_err(|e| format!("100 continue write: {:?}", e.kind()))?;
    }
    while bytes.len() < header_end + length {
        let n = s.read(&mut buf).map_err(|e| {
            format!(
                "body read: {:?}, {} of {} bytes",
                e.kind(),
                bytes.len() - header_end,
                length
            )
        })?;
        if n == 0 {
            return Err(format!(
                "body EOF: {} of {} bytes",
                bytes.len() - header_end,
                length
            ));
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    Ok(Incoming {
        method: first[0].into(),
        path: first[1].into(),
        headers,
        body: bytes[header_end..header_end + length].to_vec(),
    })
}
fn reply(status: u32, v: Value) -> (u32, Vec<u8>, Option<String>) {
    (status, serde_json::to_vec(&v).unwrap(), None)
}
fn route(
    c: &Config,
    signer: &Signer,
    s: &mut Controls,
    r: &Incoming,
) -> (u32, Vec<u8>, Option<String>) {
    let path = r.path.split('?').next().unwrap();
    if let Some(status) = s.once.remove(path) {
        return reply(status, json!({"error":"owned_qa_once"}));
    }
    if let Some(status) = s.fail.get(path) {
        return reply(*status, json!({"error":"owned_qa_fault"}));
    }
    if path == "/qa/register" && r.method == "POST" {
        let v = strict_json::parse(&r.body, 8192).unwrap();
        if v["id"] != USER {
            return reply(403, json!({"error":"not_owned_qa_user"}));
        }
        s.registered.insert(USER.into());
        return reply(201, json!({"ok":true,"id":USER}));
    }
    if path == "/.well-known/openid-configuration" {
        return reply(
            200,
            json!({"issuer":c.issuer,"authorization_endpoint":format!("{}/login/oauth/authorize",c.issuer),"token_endpoint":format!("{}/api/login/oauth/access_token",c.issuer),"jwks_uri":format!("{}/.well-known/jwks",c.issuer),"userinfo_endpoint":format!("{}/api/userinfo",c.issuer)}),
        );
    }
    if path == "/.well-known/jwks" {
        return reply(200, signer.jwks.clone());
    }
    if path == "/login/oauth/authorize" {
        let p = protocol::parameters(r.path.split_once('?').unwrap().1).unwrap();
        if !s.registered.contains(USER)
            || p["client_id"] != c.client_id
            || p["code_challenge_method"] != "S256"
            || p["redirect_uri"] != c.redirect_uri
        {
            return reply(400, json!({"error":"invalid_request"}));
        }
        let code = crypto::b64(&crypto::random(18).unwrap());
        s.codes.insert(
            code.clone(),
            (p["nonce"].clone(), p["code_challenge"].clone()),
        );
        return (
            302,
            Vec::new(),
            Some(format!(
                "{}?code={}&state={}&iss={}",
                c.redirect_uri,
                code,
                p["state"],
                protocol::encode(&c.issuer)
            )),
        );
    }
    if path == "/api/login/oauth/access_token" {
        s.token_requests += 1;
        let p = protocol::parameters(std::str::from_utf8(&r.body).unwrap()).unwrap();
        if p["client_id"] != c.client_id {
            return reply(400, json!({"error":"invalid_client"}));
        }
        let refresh = p["grant_type"] == "refresh_token";
        let nonce = if refresh {
            if s.refresh.is_empty() || p["refresh_token"] != s.refresh {
                s.rejected_reuse += 1;
                return reply(400, json!({"error":"invalid_grant"}));
            }
            s.rotations += 1;
            None
        } else {
            let Some((nonce, challenge)) = s.codes.remove(&p["code"]) else {
                return reply(400, json!({"error":"invalid_grant"}));
            };
            if p["redirect_uri"] != c.redirect_uri
                || crypto::challenge(&p["code_verifier"]) != challenge
            {
                return reply(400, json!({"error":"invalid_grant"}));
            }
            Some(nonce)
        };
        s.refresh = format!(
            "owned-qa-refresh-{}-{}",
            s.rotations,
            crypto::b64(&crypto::random(16).unwrap())
        );
        s.access = format!(
            "owned-qa-access-{}",
            crypto::b64(&crypto::random(16).unwrap())
        );
        let now = harbor_account_core::now() + s.server_time_offset_seconds;
        let mut claims = json!({"iss":c.issuer,"aud":c.client_id,"sub":if refresh && s.bad_refresh_subject{"foreign-qa-user"}else{USER},"iat":now,"exp":now+s.access_expiry_seconds,"at_hash":crypto::b64(&crypto::digest(s.access.as_bytes(),false)[..16])});
        if let Some(nonce) = nonce {
            claims["nonce"] = nonce.into();
            claims["c_hash"] =
                crypto::b64(&crypto::digest(p["code"].as_bytes(), false)[..16]).into();
        }
        let mut j = json!({"access_token":s.access,"refresh_token":s.refresh,"token_type":"Bearer","expires_in":s.access_expiry_seconds});
        if !refresh || !s.omit_refresh_id {
            j["id_token"] = signer.sign(&claims, "RS256").into();
        }
        if refresh && s.rotate_then_profile_failure {
            s.fail.insert("/api/userinfo".into(), 503);
        }
        if s.duplicate_token_json {
            return (
                200,
                b"{\"access_token\":\"x\",\"access_token\":\"y\"}".to_vec(),
                None,
            );
        }
        return reply(200, j);
    }
    if path.starts_with("/qa-avatar/") && r.method == "PUT" {
        assert!(!r.headers.contains_key("authorization"));
        assert_eq!(r.body, png());
        return reply(s.avatar_put_status, json!({"ok":true}));
    }
    if path == "/qa-avatar/current.png" && r.method == "GET" {
        assert!(!r.headers.contains_key("authorization"));
        return (200, png(), None);
    }
    if path.starts_with("/api/wallpapers/download/") {
        assert!(!r.headers.contains_key("authorization"));
        return (
            302,
            Vec::new(),
            Some(format!(
                "{}/lume/wallpapers/official/images/qa.png",
                c.static_origin
            )),
        );
    }
    let auth = r
        .headers
        .get("authorization")
        .is_some_and(|v| v == &format!("Bearer {}", s.access));
    if !auth && !matches!(path, "/api/wallpapers/stats" | "/api/wallpapers/grant") {
        return reply(401, json!({"error":"invalid_token"}));
    }
    match path {
        "/api/userinfo" => reply(
            200,
            json!({"sub":if s.wrong_userinfo{"wrong-qa-user"}else{USER}}),
        ),
        "/api/devices/session" => {
            assert!(r.headers.contains_key("x-lume-device-id"));
            reply(200, json!({"ok":true,"active":!s.inactive}))
        }
        "/api/get-account" => reply(
            200,
            json!({"status":"ok","data":{"id":USER,"owner":"account44-qa","name":"qa-user","displayName":s.display_name,"avatar":s.avatar,"properties":{"lume_vip":true,"lume_vip_expires_at":"2099-01-01T00:00:00.000Z"}}}),
        ),
        "/api/update-user" => {
            let v = strict_json::parse(&r.body, 262144).unwrap();
            assert_eq!(v["id"], USER);
            if let Some(n) = v["displayName"].as_str() {
                s.display_name = n.into()
            }
            if let Some(a) = v["avatar"].as_str() {
                s.avatar = a.into()
            }
            reply(200, json!({"status":"ok"}))
        }
        "/api/avatar/upload-url" => {
            let v = strict_json::parse(&r.body, 4096).unwrap();
            assert_eq!(v["mimeType"], "image/png");
            assert_eq!(v["size"], png().len());
            reply(
                200,
                json!({"ok":true,"uploadUrl":format!("{}/qa-avatar/upload?signature=owned-qa",c.account_origin),"avatarUrl":format!("{}/qa-avatar/current.png",c.static_origin)}),
            )
        }
        "/api/wallpapers/stats" => reply(
            200,
            json!({"ok":true,"likes":if s.liked{1}else{0},"downloads":s.grants,"liked":auth && s.liked}),
        ),
        "/api/wallpapers/like" => {
            let v = strict_json::parse(&r.body, 4096).unwrap();
            s.liked = v["liked"].as_bool().unwrap();
            reply(
                200,
                json!({"ok":true,"likes":if s.liked{1}else{0},"downloads":s.grants,"liked":s.liked}),
            )
        }
        "/api/wallpapers/grant" => {
            assert!(r.headers.contains_key("x-lume-device-id"));
            if s.grants >= s.quota_limit {
                return reply(429, json!({"error":"wallpaper-download-quota"}));
            }
            s.grants += 1;
            reply(
                200,
                json!({"ok":true,"downloadUrl":format!("{}/api/wallpapers/download/owned_qa_ticket_0123456789",c.account_origin)}),
            )
        }
        _ => reply(404, json!({"error":"unknown_qa_route"})),
    }
}
fn format_http_date(unix: i64) -> String {
    let days = unix.div_euclid(86400);
    let secs = unix.rem_euclid(86400);
    let hour = secs / 3600;
    let min = (secs % 3600) / 60;
    let sec = secs % 60;
    let wday = ((days + 4).rem_euclid(7)) as usize;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    const WDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        WDAYS[wday],
        d,
        MONTHS[(m - 1) as usize],
        year,
        hour,
        min,
        sec
    )
}

pub fn raw(
    origin: &str,
    method: &str,
    path: &str,
    body: Vec<u8>,
) -> (u32, Value, BTreeMap<String, String>) {
    let endpoint = origin.strip_prefix("http://").unwrap();
    let mut s = TcpStream::connect(endpoint).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let header=format!("{method} {path} HTTP/1.1\r\nHost: {endpoint}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len());
    s.write_all(header.as_bytes()).unwrap();
    s.write_all(&body).unwrap();
    let mut response = Vec::new();
    s.read_to_end(&mut response).unwrap();
    let i = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let h = std::str::from_utf8(&response[..i]).unwrap();
    let mut lines = h.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut headers = BTreeMap::new();
    for l in lines {
        let (k, v) = l.split_once(':').unwrap();
        headers.insert(k.to_ascii_lowercase(), v.trim().into());
    }
    (
        status,
        serde_json::from_slice(&response[i + 4..]).unwrap_or(Value::Null),
        headers,
    )
}

#[path = "test_root.rs"]
mod test_root;
