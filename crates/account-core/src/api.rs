use crate::{
    avatar,
    config::{Config, Mode},
    crypto,
    http::{self, Request, Response, Target},
    protocol::{self, Grant, TokenContext},
    storage::{Credentials, Store},
    strict_json::{self, integer, text},
    Error, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, Ordering};
use zeroize::Zeroize;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlatformProbe {
    pub issuer: String,
    pub account_origin: String,
    pub redirect_uri: String,
    pub mode: Mode,
    pub discovered: bool,
    pub jwks_keys: usize,
    pub server_date: Option<i64>,
    pub clock_skew_seconds: i64,
    pub qualification: String,
}

pub struct Tokens {
    pub credentials: Credentials,
    pub access: String,
    pub expires: i64,
}
impl Drop for Tokens {
    fn drop(&mut self) {
        self.access.zeroize();
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub display_name: String,
    pub avatar_data_url: String,
    pub avatar_status: String,
    pub vip: bool,
    pub vip_expires_at: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Engagement {
    pub id: String,
    pub likes: u64,
    pub downloads: u64,
    pub liked: bool,
    pub can_like: bool,
}
struct Record {
    profile: Profile,
    owner: String,
    name: String,
    avatar: String,
}
pub struct Api {
    pub config: Config,
    discovered: bool,
    clock_skew: AtomicI64,
}
impl Api {
    /// Ignore small sub-30s network/host drift; calibrate larger HTTP Date offsets
    /// (matches reference Lume AccountBackend 30s skew deadband).
    pub const CLOCK_SKEW_DEADBAND_SECONDS: i64 = 30;

    pub fn new(config: Config) -> Result<Self> {
        config.validate()?;
        Ok(Self {
            config,
            discovered: false,
            clock_skew: AtomicI64::new(0),
        })
    }
    pub fn clock_skew(&self) -> i64 {
        self.clock_skew.load(Ordering::Acquire)
    }
    pub fn calibrate_from_date(&self, server_date: i64, local_now: i64) {
        if server_date > 0 {
            let offset = server_date.saturating_sub(local_now);
            let skew = if offset.abs() > Self::CLOCK_SKEW_DEADBAND_SECONDS {
                offset
            } else {
                0
            };
            self.clock_skew.store(skew, Ordering::Release);
        }
    }
    pub fn calibrated_now(&self, local_now: i64) -> i64 {
        local_now.saturating_add(self.clock_skew())
    }
    pub fn raw_at(&self, r: &Request, local_now: i64) -> Result<Response> {
        let response = http::send(&self.config, r)?;
        if let Some(server_date) = response.date {
            self.calibrate_from_date(server_date, local_now);
        }
        Ok(response)
    }
    pub fn raw(&self, r: &Request) -> Result<Response> {
        self.raw_at(r, crate::now())
    }
    pub fn call_at(&self, r: Request, local_now: i64) -> Result<Response> {
        let response = self.raw_at(&r, local_now)?;
        http::map_status(&r, response.status, &response.body)?;
        Ok(response)
    }
    pub fn call(&self, r: Request) -> Result<Response> {
        self.call_at(r, crate::now())
    }
    pub fn json_at(&self, r: Request, local_now: i64) -> Result<Value> {
        let response = self.call_at(r, local_now)?;
        strict_json::parse(&response.body, 262144)
    }
    pub fn json(&self, r: Request) -> Result<Value> {
        self.json_at(r, crate::now())
    }
    pub fn request(&self, t: Target, method: &'static str, path: &str, auth: &str) -> Request {
        let origin = if matches!(
            t,
            Target::Discovery
                | Target::Jwks
                | Target::Token
                | Target::Userinfo
                | Target::ProfileRead
                | Target::ProfileWrite
        ) {
            &self.config.issuer
        } else {
            &self.config.account_origin
        };
        Request::new(t, method, format!("{origin}{path}")).auth(auth)
    }
    fn discover_at(&mut self, local_now: i64) -> Result<Option<i64>> {
        if self.discovered {
            return Ok(None);
        }
        let response = self.call_at(
            self.request(
                Target::Discovery,
                "GET",
                "/.well-known/openid-configuration",
                "",
            ),
            local_now,
        )?;
        let server_date = response.date;
        let j = strict_json::parse(&response.body, 262144)?;
        for (key, path) in [
            ("issuer", ""),
            ("authorization_endpoint", "/login/oauth/authorize"),
            ("token_endpoint", "/api/login/oauth/access_token"),
            ("jwks_uri", "/.well-known/jwks"),
            ("userinfo_endpoint", "/api/userinfo"),
        ] {
            if j[key] != format!("{}{path}", self.config.issuer) {
                return Err(Error::InvalidResponse);
            }
        }
        self.discovered = true;
        Ok(server_date)
    }
    /// Read-only OIDC discovery + JWKS + HTTP Date reachability probe.
    /// Does not create, read, or mutate any local credentials or remote device sessions.
    pub fn probe_platform(&mut self, local_now: i64) -> Result<PlatformProbe> {
        self.discovered = false;
        let discovery_date = self.discover_at(local_now)?;
        let jwks_resp = self.call_at(
            self.request(Target::Jwks, "GET", "/.well-known/jwks", ""),
            local_now,
        )?;
        let server_date = jwks_resp.date.or(discovery_date);
        let jwks = strict_json::parse(&jwks_resp.body, 262144)?;
        let jwks_keys = jwks["keys"].as_array().map(|a| a.len()).unwrap_or(0);
        if jwks_keys == 0 {
            return Err(Error::InvalidResponse);
        }
        Ok(PlatformProbe {
            issuer: self.config.issuer.clone(),
            account_origin: self.config.account_origin.clone(),
            redirect_uri: self.config.redirect_uri.clone(),
            mode: self.config.mode.clone(),
            discovered: true,
            jwks_keys,
            server_date,
            clock_skew_seconds: self.clock_skew(),
            qualification: self.qualification().into(),
        })
    }
    pub fn exchange(
        &mut self,
        grant: Option<&Grant>,
        retained: Option<&Credentials>,
        now: i64,
    ) -> Result<Tokens> {
        if retained
            .is_some_and(|r| r.issuer != self.config.issuer || r.client_id != self.config.client_id)
        {
            return Err(Error::InvalidConfig);
        }
        self.discover_at(now)?;
        let jwks = self.json_at(
            self.request(Target::Jwks, "GET", "/.well-known/jwks", ""),
            now,
        )?;
        let mut body = if let Some(g) = grant {
            format!("grant_type=authorization_code&client_id={}&redirect_uri={}&code={}&code_verifier={}",protocol::encode(&self.config.client_id),protocol::encode(&self.config.redirect_uri),protocol::encode(&g.code),protocol::encode(&g.verifier))
        } else {
            let r = retained.ok_or(Error::AuthRequired)?;
            format!(
                "grant_type=refresh_token&client_id={}&refresh_token={}",
                protocol::encode(&self.config.client_id),
                protocol::encode(&r.refresh_token)
            )
        };
        let request = self
            .request(Target::Token, "POST", "/api/login/oauth/access_token", "")
            .body(
                body.as_bytes().to_vec(),
                "application/x-www-form-urlencoded",
            );
        body.zeroize();
        let mut response = self.call_at(request, now)?;
        let effective_now = self.calibrated_now(now);
        let parsed = strict_json::parse(&response.body, 262144);
        response.body.zeroize();
        let j = parsed?;
        let access = text(&j, "access_token", 16384)?;
        if !text(&j, "token_type", 32)?.eq_ignore_ascii_case("bearer") {
            return Err(Error::InvalidResponse);
        }
        let lifetime = integer(&j, "expires_in", 31536000)?;
        if lifetime == 0 {
            return Err(Error::InvalidResponse);
        }
        let refresh = match j.get("refresh_token") {
            Some(v) if v.as_str().is_some_and(|v| v.is_empty()) => retained
                .map(|r| r.refresh_token.clone())
                .ok_or(Error::InvalidResponse)?,
            Some(_) => text(&j, "refresh_token", 16384)?,
            None => retained
                .map(|r| r.refresh_token.clone())
                .ok_or(Error::InvalidResponse)?,
        };
        let nonce = grant
            .map(|g| g.nonce.as_str())
            .or_else(|| retained.map(|r| r.nonce.as_str()))
            .ok_or(Error::InvalidToken)?;
        let mut expires = effective_now + lifetime as i64;
        let id = match j.get("id_token") {
            Some(v) => v.as_str().ok_or(Error::InvalidResponse)?,
            None => "",
        };
        let subject = if id.is_empty() {
            retained
                .map(|r| r.subject.clone())
                .ok_or(Error::InvalidToken)?
        } else {
            let (sub, exp) = protocol::validate_jwt(
                id,
                &jwks,
                &self.config,
                TokenContext {
                    now: effective_now,
                    nonce,
                    subject: retained.map(|r| r.subject.as_str()),
                    access: &access,
                    code: grant.map(|g| g.code.as_str()).unwrap_or(""),
                },
            )?;
            expires = expires.min(exp);
            sub
        };
        Ok(Tokens {
            credentials: Credentials {
                refresh_token: refresh,
                subject,
                nonce: nonce.into(),
                issuer: self.config.issuer.clone(),
                client_id: self.config.client_id.clone(),
            },
            access,
            expires,
        })
    }
    pub fn identity(&self, t: &Tokens, store: &Store, registration: bool) -> Result<Profile> {
        self.identity_at(t, store, registration, crate::now())
    }
    pub fn identity_at(
        &self,
        t: &Tokens,
        store: &Store,
        registration: bool,
        now: i64,
    ) -> Result<Profile> {
        let j = self.json_at(
            self.request(Target::Userinfo, "GET", "/api/userinfo", &t.access),
            now,
        )?;
        if text(&j, "sub", 512)? != t.credentials.subject {
            return Err(Error::InvalidToken);
        }
        self.device_at(&t.access, store, registration, now)?;
        self.profile_at(&t.access, &t.credentials.subject, now)
    }
    pub fn device(&self, access: &str, store: &Store, registration: bool) -> Result<()> {
        self.device_at(access, store, registration, crate::now())
    }
    pub fn device_at(
        &self,
        access: &str,
        store: &Store,
        registration: bool,
        now: i64,
    ) -> Result<()> {
        let mut r = self
            .request(
                Target::Device,
                if registration { "POST" } else { "GET" },
                "/api/devices/session",
                access,
            )
            .device(store.device_id()?);
        if registration {
            r = r.body(b"{}".to_vec(), "application/json")
        }
        let j = self.json_at(r, now)?;
        if j["ok"] != true || !j["active"].is_boolean() {
            return Err(Error::InvalidResponse);
        }
        if j["active"] != true {
            return Err(Error::DeviceInactive);
        }
        Ok(())
    }
    fn record_at(&self, access: &str, subject: &str, now: i64) -> Result<Record> {
        let j = self.json_at(
            self.request(Target::ProfileRead, "GET", "/api/get-account", access),
            now,
        )?;
        if j["status"] != "ok" || !j["data"].is_object() {
            return Err(Error::InvalidResponse);
        }
        let d = &j["data"];
        let id = text(d, "id", 512)?;
        if id != subject {
            return Err(Error::InvalidToken);
        }
        let owner = text(d, "owner", 256)?;
        let name = text(d, "name", 256)?;
        let display = |key, cap| text(d, key, cap).unwrap_or_default();
        let mut display_name = display("displayName", 512);
        if display_name.is_empty() || display_name.encode_utf16().count() > 256 {
            let email = display("email", 320);
            display_name = email
                .split('@')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&name)
                .into();
        }
        if display_name.encode_utf16().count() > 256 {
            display_name = id.clone()
        }
        let mut avatar = display("avatar", 8192);
        if avatar.is_empty() {
            avatar = display("permanentAvatar", 8192)
        }
        let vip_tag = |s: &str| {
            s.split(|c: char| c.is_whitespace() || [',', ';', '|'].contains(&c))
                .any(|s| s.eq_ignore_ascii_case("vip"))
        };
        let props = &d["properties"];
        let mut vip = vip_tag(&display("tag", 2048))
            || d["tags"]
                .as_array()
                .is_some_and(|t| t.iter().any(|v| v.as_str().is_some_and(vip_tag)))
            || props["lume_vip"] == true
            || props["lume_vip"]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let mut vip_expires_at = None;
        if let Some(value) = props.get("lume_vip_expires_at") {
            let millis = value
                .as_i64()
                .or_else(|| value.as_str().and_then(parse_iso_millis));
            if let Some(ms) = millis.filter(|m| *m >= 0 && *m < 253402300800000) {
                vip_expires_at = Some(
                    value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| ms.to_string()),
                );
                vip &= ms > self.calibrated_now(now) * 1000;
            } else {
                vip = false;
            }
        }
        Ok(Record {
            profile: Profile {
                id,
                display_name,
                avatar_data_url: String::new(),
                avatar_status: if avatar.is_empty() { "none" } else { "loading" }.into(),
                vip,
                vip_expires_at,
            },
            owner,
            name,
            avatar,
        })
    }
    pub fn profile(&self, access: &str, subject: &str) -> Result<Profile> {
        self.profile_at(access, subject, crate::now())
    }
    pub fn profile_at(&self, access: &str, subject: &str, now: i64) -> Result<Profile> {
        let mut r = self.record_at(access, subject, now)?;
        if !r.avatar.is_empty() {
            let mut req = Request::new(Target::AvatarGet, "GET", r.avatar);
            req.cap = avatar::MAX_BYTES;
            match self.call_at(req, now).and_then(|v| avatar::validate(v.body)) {
                Ok(a) => {
                    r.profile.avatar_data_url =
                        format!("data:{};base64,{}", a.mime, crypto::b64_standard(&a.bytes));
                    r.profile.avatar_status = "ready".into()
                }
                Err(_) => r.profile.avatar_status = "unavailable".into(),
            }
        }
        Ok(r.profile)
    }
    fn update_at(&self, r: &Record, column: &str, value: &str, access: &str, now: i64) -> Result<()> {
        let path = format!(
            "/api/update-user?userId={}&owner={}&columns={column}",
            protocol::encode(&r.profile.id),
            protocol::encode(&r.owner)
        );
        let mut j = json!({"id":r.profile.id,"owner":r.owner,"name":r.name});
        j[column] = value.into();
        let j = self.json_at(
            self.request(Target::ProfileWrite, "POST", &path, access)
                .body(serde_json::to_vec(&j).unwrap(), "application/json"),
            now,
        )?;
        if j["status"] != "ok" {
            return Err(Error::ServiceUnavailable);
        }
        Ok(())
    }
    pub fn update_name(&self, t: &Tokens, name: &str) -> Result<Profile> {
        self.update_name_at(t, name, crate::now())
    }
    pub fn update_name_at(&self, t: &Tokens, name: &str, now: i64) -> Result<Profile> {
        let name = protocol::normalize_name(name)?;
        let r = self.record_at(&t.access, &t.credentials.subject, now)?;
        self.update_at(&r, "displayName", &name, &t.access, now)?;
        let p = self.profile_at(&t.access, &t.credentials.subject, now)?;
        if p.display_name != name {
            return Err(Error::InvalidResponse);
        }
        Ok(p)
    }
    pub fn upload_avatar(&self, t: &Tokens, bytes: Vec<u8>) -> Result<Profile> {
        self.upload_avatar_at(t, bytes, crate::now())
    }
    pub fn upload_avatar_at(&self, t: &Tokens, bytes: Vec<u8>, now: i64) -> Result<Profile> {
        let a = avatar::validate(bytes)?;
        let r = self.record_at(&t.access, &t.credentials.subject, now)?;
        let ticket = self.json_at(
            self.request(
                Target::AvatarTicket,
                "POST",
                "/api/avatar/upload-url",
                &t.access,
            )
            .body(
                serde_json::to_vec(&json!({"mimeType":a.mime,"size":a.bytes.len()})).unwrap(),
                "application/json",
            ),
            now,
        )?;
        if ticket["ok"] != true {
            return Err(Error::ServiceUnavailable);
        }
        let upload = text(&ticket, "uploadUrl", 8192)?;
        let remote = text(&ticket, "avatarUrl", 8192)?;
        http::validate(
            &self.config,
            &Request::new(Target::AvatarGet, "GET", remote.clone()),
        )?;
        self.call_at(
            Request::new(Target::AvatarPut, "PUT", upload).body(a.bytes, &a.mime),
            now,
        )?;
        self.update_at(&r, "avatar", &remote, &t.access, now)?;
        let check = self.record_at(&t.access, &t.credentials.subject, now)?;
        if check.avatar != remote {
            return Err(Error::InvalidResponse);
        }
        self.profile_at(&t.access, &t.credentials.subject, now)
    }
    pub fn engagement(&self, id: &str, liked: Option<bool>, access: &str) -> Result<Engagement> {
        self.engagement_at(id, liked, access, crate::now())
    }
    pub fn engagement_at(
        &self,
        id: &str,
        liked: Option<bool>,
        access: &str,
        now: i64,
    ) -> Result<Engagement> {
        check_id(id)?;
        if liked.is_some() && access.is_empty() {
            return Err(Error::AuthRequired);
        }
        let request = if let Some(liked) = liked {
            self.request(Target::Like, "POST", "/api/wallpapers/like", access)
                .body(
                    serde_json::to_vec(&json!({"id":id,"liked":liked})).unwrap(),
                    "application/json",
                )
        } else {
            self.request(
                Target::Stats,
                "GET",
                &format!("/api/wallpapers/stats?id={}", protocol::encode(id)),
                access,
            )
        };
        let j = self.json_at(request, now)?;
        let l = j["liked"].as_bool().ok_or(Error::InvalidResponse)?;
        if j["ok"] != true || liked.is_some_and(|desired| desired != l) || (access.is_empty() && l)
        {
            return Err(Error::InvalidResponse);
        }
        Ok(Engagement {
            id: id.into(),
            likes: integer(&j, "likes", 9007199254740991)?,
            downloads: integer(&j, "downloads", 9007199254740991)?,
            liked: l,
            can_like: !access.is_empty(),
        })
    }
    pub fn grant(&self, id: &str, source: &str, access: &str, store: &Store) -> Result<()> {
        self.grant_at(id, source, access, store, crate::now())
    }
    pub fn grant_at(
        &self,
        id: &str,
        source: &str,
        access: &str,
        store: &Store,
        now: i64,
    ) -> Result<()> {
        check_id(id)?;
        let path = source
            .strip_prefix(&self.config.static_origin)
            .ok_or(Error::InvalidTarget)?;
        if source.len() > 8192
            || source.contains(['?', '#', '\\', '%'])
            || path.contains("..")
            || path.contains("/./")
            || ![
                "/lume/wallpapers/official/images/",
                "/lume/wallpapers/official/videos/",
                "/lume/wallpapers/static/images/",
                "/lume/wallpapers/static/videos/",
            ]
            .iter()
            .any(|p| path.starts_with(p) && path.len() > p.len())
        {
            return Err(Error::InvalidTarget);
        }
        let j = self.json_at(
            self.request(Target::Grant, "POST", "/api/wallpapers/grant", access)
                .device(store.device_id()?)
                .body(
                    serde_json::to_vec(&json!({"id":id,"sourceUrl":source})).unwrap(),
                    "application/json",
                ),
            now,
        )?;
        if j["ok"] != true {
            return Err(Error::InvalidResponse);
        }
        let ticket = text(&j, "downloadUrl", 8192)?;
        let response = self.call_at(Request::new(Target::Ticket, "GET", ticket), now)?;
        if response.status != 302 {
            return Err(Error::InvalidResponse);
        }
        Ok(())
    }
    pub fn qualification(&self) -> &'static str {
        if self.config.mode == Mode::QaLoopback {
            "owned-loopback-contract"
        } else {
            "external-platform-pending"
        }
    }
}
pub fn check_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 256
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        || id == "."
        || id == ".."
    {
        return Err(Error::InvalidCommand);
    }
    Ok(())
}
fn parse_iso_millis(s: &str) -> Option<i64> {
    // Gregorian civil date to Unix days; only an unambiguous UTC timestamp is accepted.
    if s.len() < 20
        || !s.is_ascii()
        || !s.ends_with('Z')
        || &s[4..5] != "-"
        || &s[7..8] != "-"
        || &s[10..11] != "T"
        || &s[13..14] != ":"
        || &s[16..17] != ":"
    {
        return None;
    }
    let n = |a, b| s[a..b].parse::<i64>().ok();
    let (y, m, d, h, min, sec) = (
        n(0, 4)?,
        n(5, 7)?,
        n(8, 10)?,
        n(11, 13)?,
        n(14, 16)?,
        n(17, 19)?,
    );
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let dim = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&m)
        || d < 1
        || d > dim[(m - 1) as usize]
        || h > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    let tail = &s[19..s.len() - 1];
    if !tail.is_empty()
        && (!tail.starts_with('.')
            || tail.len() != 4
            || !tail[1..].bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yo = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let days = era * 146097 + yo * 365 + yo / 4 - yo / 100 + doy - 719468;
    Some(
        (days * 86400 + h * 3600 + min * 60 + sec) * 1000
            + if tail.is_empty() {
                0
            } else {
                tail[1..].parse().ok()?
            },
    )
}
