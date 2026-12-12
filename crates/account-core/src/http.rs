use crate::{
    config::{Config, Mode, Url},
    crypto, strict_json, Error, Result,
};
use std::{collections::BTreeMap, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Discovery,
    Jwks,
    Token,
    Userinfo,
    ProfileRead,
    ProfileWrite,
    Device,
    AvatarTicket,
    AvatarPut,
    AvatarGet,
    Stats,
    Like,
    Grant,
    Ticket,
}
pub struct Request {
    pub target: Target,
    pub method: &'static str,
    pub url: String,
    pub bearer: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub cap: usize,
}
impl Request {
    pub fn new(target: Target, method: &'static str, url: String) -> Self {
        Self {
            target,
            method,
            url,
            bearer: String::new(),
            headers: BTreeMap::new(),
            body: Vec::new(),
            cap: 262144,
        }
    }
    pub fn auth(mut self, token: &str) -> Self {
        self.bearer = token.into();
        self
    }
    pub fn body(mut self, body: Vec<u8>, mime: &str) -> Self {
        self.body = body;
        self.headers.insert("content-type".into(), mime.into());
        self
    }
    pub fn device(mut self, id: String) -> Self {
        self.headers.insert("x-lume-device-id".into(), id);
        self
    }
}
impl Drop for Request {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.bearer.zeroize();
        self.body.zeroize();
    }
}
pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
}
pub fn cos_host(host: &str) -> bool {
    if !host.ends_with(".myqcloud.com") {
        return false;
    }
    let Some((bucket, region)) = host.trim_end_matches(".myqcloud.com").split_once(".cos.") else {
        return false;
    };
    !bucket.is_empty() && !region.is_empty() && !bucket.contains('.') && !region.contains('.')
}
pub fn validate(c: &Config, r: &Request) -> Result<Url> {
    let u = Url::parse(&r.url)?;
    let origin = u.origin();
    if u.scheme != "https" && !(c.mode == Mode::QaLoopback && u.loopback()) {
        return Err(Error::InvalidTarget);
    }
    if r.body.len() > 2097152 || r.bearer.len() > 16384 || r.bearer.chars().any(char::is_control) {
        return Err(Error::InvalidTarget);
    }
    if r.headers.iter().any(|(k, v)| {
        !matches!(k.as_str(), "content-type" | "x-lume-device-id")
            || v.len() > 256
            || v.chars().any(char::is_control)
    }) {
        return Err(Error::InvalidTarget);
    }
    let auth = origin == c.issuer;
    let account = origin == c.account_origin;
    let is_get = r.method == "GET";
    let post = r.method == "POST";
    let (path, query) = u.path.split_once('?').unwrap_or((&u.path, ""));
    if path.contains('%') || path.contains("//") {
        return Err(Error::InvalidTarget);
    }
    let ok = match r.target {
        Target::Discovery => {
            auth && is_get && path == "/.well-known/openid-configuration" && query.is_empty()
        }
        Target::Jwks => auth && is_get && path == "/.well-known/jwks" && query.is_empty(),
        Target::Token => {
            auth && post && path == "/api/login/oauth/access_token" && query.is_empty()
        }
        Target::Userinfo => auth && is_get && path == "/api/userinfo" && query.is_empty(),
        Target::ProfileRead => auth && is_get && path == "/api/get-account" && query.is_empty(),
        Target::ProfileWrite => {
            auth && post
                && path == "/api/update-user"
                && crate::protocol::parameters(query).is_ok_and(|p| {
                    p.len() == 3
                        && p.contains_key("userId")
                        && p.contains_key("owner")
                        && p.get("columns")
                            .is_some_and(|v| v == "displayName" || v == "avatar")
                })
        }
        Target::Device => {
            account && (is_get || post) && path == "/api/devices/session" && query.is_empty()
        }
        Target::AvatarTicket => {
            account && post && path == "/api/avatar/upload-url" && query.is_empty()
        }
        Target::AvatarPut => {
            r.method == "PUT"
                && (cos_host(&u.host)
                    || (c.mode == Mode::QaLoopback && account && path.starts_with("/qa-avatar/")))
        }
        Target::AvatarGet => {
            is_get && (origin == c.static_origin || auth || account || cos_host(&u.host))
        }
        Target::Stats => {
            account
                && is_get
                && path == "/api/wallpapers/stats"
                && crate::protocol::parameters(query)
                    .is_ok_and(|p| p.len() == 1 && p.contains_key("id"))
        }
        Target::Like => account && post && path == "/api/wallpapers/like" && query.is_empty(),
        Target::Grant => account && post && path == "/api/wallpapers/grant" && query.is_empty(),
        Target::Ticket => {
            account
                && is_get
                && query.is_empty()
                && path
                    .strip_prefix("/api/wallpapers/download/")
                    .is_some_and(|s| {
                        (20..=256).contains(&s.len())
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    })
        }
    };
    let public = matches!(
        r.target,
        Target::Discovery
            | Target::Jwks
            | Target::Token
            | Target::AvatarPut
            | Target::AvatarGet
            | Target::Ticket
    );
    if !ok || (!r.bearer.is_empty() && (public || (!auth && !account))) {
        return Err(Error::InvalidTarget);
    }
    Ok(u)
}
pub fn map_status(r: &Request, status: u32, body: &[u8]) -> Result<()> {
    if (200..300).contains(&status) || (r.target == Target::Ticket && status == 302) {
        return Ok(());
    }
    if r.target == Target::AvatarPut {
        return Err(Error::AvatarUploadFailed);
    }
    if matches!(r.target, Target::Grant | Target::Ticket) && status == 429 {
        return Err(Error::WallpaperDownloadQuota);
    }
    if matches!(r.target, Target::Discovery | Target::Jwks | Target::Ticket) {
        return Err(Error::ServiceUnavailable);
    }
    if status == 403 && r.target != Target::Token {
        return Err(Error::ServiceUnavailable);
    }
    if status == 401
        || status == 403
        || (status == 400
            && strict_json::parse(body, 262144).is_ok_and(|v| v["error"] == "invalid_grant"))
    {
        return Err(Error::AuthRequired);
    }
    Err(Error::ServiceUnavailable)
}
pub fn send(c: &Config, r: &Request) -> Result<Response> {
    let u = validate(c, r)?;
    #[cfg(windows)]
    {
        let first = native_send(c, r, &u, false);
        // Only idempotent GETs can be repeated after a lost connection. Grants and PUTs are never replayed.
        if r.method == "GET"
            && r.target != Target::Ticket
            && matches!(first, Err(Error::NetworkUnavailable))
        {
            native_send(c, r, &u, true)
        } else {
            first
        }
    }
    #[cfg(not(windows))]
    {
        let _ = u;
        Err(Error::NetworkUnavailable)
    }
}

#[cfg(windows)]
fn native_send(c: &Config, r: &Request, u: &Url, direct: bool) -> Result<Response> {
    use windows_sys::Win32::{Foundation::GetLastError, Networking::WinHttp::*};
    struct Internet(*mut std::ffi::c_void);
    impl Drop for Internet {
        fn drop(&mut self) {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
    let err = || {
        if c.mode == Mode::QaLoopback {
            eprintln!(
                "account44 WinHTTP {:?}: native-error={}",
                r.target,
                unsafe { GetLastError() }
            );
        }
        Error::NetworkUnavailable
    };
    unsafe {
        let started = Instant::now();
        let check_time = || {
            if started.elapsed().as_millis() >= c.timeout_ms as u128 {
                Err(Error::NetworkUnavailable)
            } else {
                Ok(())
            }
        };
        let session = Internet(WinHttpOpen(
            crypto::wide("HarborDockAccount44/0.1").as_ptr(),
            if u.loopback() || direct {
                WINHTTP_ACCESS_TYPE_NO_PROXY
            } else {
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
            },
            std::ptr::null(),
            std::ptr::null(),
            0,
        ));
        if session.0.is_null() {
            return Err(err());
        }
        let timeout = c.timeout_ms.min(3000) as i32;
        if WinHttpSetTimeouts(session.0, timeout, timeout, timeout, timeout) == 0 {
            return Err(err());
        }
        let protocols = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
        if WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            &protocols as *const _ as _,
            4,
        ) == 0
        {
            return Err(err());
        }
        let retries = 0u32;
        WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_CONNECT_RETRIES,
            &retries as *const _ as _,
            4,
        );
        let connection = Internet(WinHttpConnect(
            session.0,
            crypto::wide(&u.host).as_ptr(),
            u.port,
            0,
        ));
        if connection.0.is_null() {
            return Err(err());
        }
        let request = Internet(WinHttpOpenRequest(
            connection.0,
            crypto::wide(r.method).as_ptr(),
            crypto::wide(&u.path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            if u.scheme == "https" {
                WINHTTP_FLAG_SECURE
            } else {
                0
            },
        ));
        if request.0.is_null() {
            return Err(err());
        }
        let disable = WINHTTP_DISABLE_REDIRECTS
            | WINHTTP_DISABLE_COOKIES
            | WINHTTP_DISABLE_AUTHENTICATION
            | WINHTTP_DISABLE_KEEP_ALIVE;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            &disable as *const _ as _,
            4,
        ) == 0
        {
            return Err(err());
        }
        let redirects = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            &redirects as *const _ as _,
            4,
        ) == 0
        {
            return Err(err());
        }
        let mut headers = String::from("Accept: application/json\r\nConnection: close\r\n");
        if !r.bearer.is_empty() {
            headers.push_str(&format!("Authorization: Bearer {}\r\n", r.bearer))
        }
        for (k, v) in &r.headers {
            headers.push_str(&format!("{k}: {v}\r\n"));
        }
        let headers = crypto::wide(&headers);
        check_time()?;
        if WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            if r.body.is_empty() {
                std::ptr::null()
            } else {
                r.body.as_ptr() as _
            },
            r.body.len() as u32,
            r.body.len() as u32,
            0,
        ) == 0
        {
            let _ = GetLastError();
            return Err(err());
        }
        check_time()?;
        if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
            return Err(err());
        }
        check_time()?;
        let mut status = 0u32;
        let mut len = 4u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut _ as _,
            &mut len,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(err());
        }
        let mut body = Vec::new();
        let mut chunk = [0u8; 16384];
        loop {
            check_time()?;
            let mut read = 0u32;
            if WinHttpReadData(
                request.0,
                chunk.as_mut_ptr() as _,
                chunk.len() as u32,
                &mut read,
            ) == 0
            {
                return Err(err());
            }
            if read == 0 {
                break;
            }
            if body.len() + read as usize > r.cap {
                return Err(Error::InvalidResponse);
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
        Ok(Response { status, body })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_and_error_semantics() {
        let c = Config::default();
        let r = Request::new(
            Target::Jwks,
            "GET",
            format!("{}/.well-known/jwks", c.issuer),
        );
        assert_eq!(map_status(&r, 401, b"{}"), Err(Error::ServiceUnavailable));
        assert!(validate(&c, &r).is_ok());
        assert!(validate(&c, &r.auth("secret-qa")).is_err());
        let r = Request::new(
            Target::Device,
            "GET",
            format!("{}/api/devices/session", c.account_origin),
        )
        .auth("qa");
        assert_eq!(map_status(&r, 403, b"{}"), Err(Error::ServiceUnavailable));
        assert_eq!(map_status(&r, 401, b"{}"), Err(Error::AuthRequired));
        let r = Request::new(
            Target::AvatarPut,
            "PUT",
            "https://bucket.cos.ap-shanghai.myqcloud.com/a?sig=qa".into(),
        )
        .auth("qa");
        assert!(validate(&c, &r).is_err());
        assert_eq!(map_status(&r, 403, b"{}"), Err(Error::AvatarUploadFailed));
        let r = Request::new(
            Target::Userinfo,
            "GET",
            "https://auth.lumedesktop.com.evil.invalid/api/userinfo".into(),
        );
        assert!(validate(&c, &r).is_err());
    }
}
