//! Native online provider adapters, protected sessions, immutable prefetch and HTTP range streaming.
mod http;
pub mod credentials;
mod providers;
pub mod stream;
pub mod settings;
use harbor_music_lyrics::timed::{Document, Format};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum Code {
    Config,
    Version,
    Provider,
    Network,
    Timeout,
    Cancelled,
    Http,
    Unauthorized,
    Entitlement,
    RateLimited,
    Unavailable,
    PreviewOnly,
    Expired,
    Contract,
    TooLarge,
    Lyrics,
    Io,
    Busy,
}
#[derive(Clone, Debug, Serialize)]
pub struct Error {
    pub code: Code,
    pub stage: &'static str,
    pub status: Option<u32>,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "online-{:?} [{}]", self.code, self.stage)?;
        if let Some(s) = self.status {
            write!(f, " status={s}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Error {}
pub(crate) fn error(code: Code, stage: &'static str) -> Error {
    Error {
        code,
        stage,
        status: None,
    }
}
fn io(_: std::io::Error) -> Error {
    error(Code::Io, "cache")
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub provider: String,
    pub gateway_url: String,
    pub media_hosts: Vec<String>,
    #[serde(default)]
    pub allow_loopback_http: bool,
    /// Explicitly named environment variable only. Never discover browser/app tokens.
    #[serde(default)]
    pub cookie_env: Option<String>,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u32,
    #[serde(default = "default_media_limit")]
    pub max_media_bytes: usize,
    #[serde(default)]
    pub credential_store: Option<PathBuf>,
    #[serde(default)]
    pub allow_quality_fallback: bool,
}
fn default_timeout() -> u32 {
    30_000
}
fn default_media_limit() -> usize {
    128 * 1024 * 1024
}
impl Config {
    pub fn load(path: &Path) -> Result<Self, Error> {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(io)?
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(io)?;
        if bytes.len() > 65536 {
            return Err(error(Code::TooLarge, "config"));
        }
        let v: Value =
            serde_json::from_slice(&bytes).map_err(|_| error(Code::Config, "config-json"))?;
        if v["version"].as_u64() != Some(1) {
            return Err(error(Code::Version, "config"));
        }
        let c: Self =
            serde_json::from_value(v).map_err(|_| error(Code::Config, "config-fields"))?;
        c.validate()?;
        Ok(c)
    }
    pub fn validate(&self) -> Result<(), Error> {
        if self.version != 1 {
            return Err(error(Code::Version, "config"));
        }
        if !matches!(self.provider.as_str(), "netease-gateway" | "qq-native" | "kugou-native") {
            return Err(error(Code::Provider, "config"));
        }
        if self.credential_store.as_ref().is_some_and(|p| !p.is_absolute()) { return Err(error(Code::Config,"credential-root")); }
        let url = Url::parse(&self.gateway_url).map_err(|_| error(Code::Config, "gateway-url"))?;
        validate_url(&url, self.allow_loopback_http)?;
        if url.query().is_some()
            || url.fragment().is_some()
            || self.media_hosts.is_empty()
            || self.media_hosts.len() > 32
            || !(100..=120000).contains(&self.timeout_ms)
            || !(1024..=512 * 1024 * 1024).contains(&self.max_media_bytes)
        {
            return Err(error(Code::Config, "bounds"));
        }
        for host in &self.media_hosts {
            if host.is_empty()
                || host.len() > 253
                || host != &host.to_ascii_lowercase()
                || host
                    .chars()
                    .any(|c| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-' | ':'))
            {
                return Err(error(Code::Config, "media-hosts"));
            }
        }
        if self.cookie_env.as_ref().is_some_and(|s| {
            !(s.starts_with("HARBOR_MEDIA47_") || s.starts_with("HARBOR_MUSIC50_"))
                || s.len() > 128
                || s.chars().any(|c| !c.is_ascii_alphanumeric() && c != '_')
        }) {
            return Err(error(Code::Config, "cookie-env"));
        }
        Ok(())
    }
    fn media_url(&self, text: &str) -> Result<Url, Error> {
        let url = Url::parse(text).map_err(|_| error(Code::Contract, "media-url"))?;
        validate_url(&url, self.allow_loopback_http)
            .map_err(|_| error(Code::Contract, "media-url-policy"))?;
        let host = url.host_str().unwrap_or("");
        if !self.media_hosts.iter().any(|h| h == host) {
            return Err(error(Code::Contract, "media-origin"));
        }
        Ok(url)
    }
}
fn validate_url(url: &Url, loopback: bool) -> Result<(), Error> {
    let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https" || loopback && local && url.scheme() == "http")
    {
        return Err(error(Code::Config, "url-policy"));
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Standard,
    High,
    Lossless,
    Hires,
    Jyeffect,
    Sky,
    Jymaster,
}
const NETEASE_QUALITY_OPTIONS:[Quality;7]=[
    Quality::Standard,Quality::High,Quality::Lossless,Quality::Hires,
    Quality::Jyeffect,Quality::Sky,Quality::Jymaster,
];
const NATIVE_QUALITY_OPTIONS:[Quality;4]=[
    Quality::Standard,Quality::High,Quality::Lossless,Quality::Hires,
];
impl Quality {
    pub const ALL: [Self; 7] = NETEASE_QUALITY_OPTIONS;
    /// Return the selectable quality contract for a configured provider.
    pub fn for_provider(provider:&str)->Result<&'static [Self],Error>{
        match provider{
            "netease-gateway"=>Ok(&NETEASE_QUALITY_OPTIONS),
            "qq-native"|"kugou-native"=>Ok(&NATIVE_QUALITY_OPTIONS),
            _=>Err(error(Code::Provider,"provider-quality")),
        }
    }
    pub fn wire(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::High => "exhigh",
            Self::Lossless => "lossless",
            Self::Hires => "hires",
            Self::Jyeffect => "jyeffect",
            Self::Sky => "sky",
            Self::Jymaster => "jymaster",
        }
    }
    pub fn parse(s: &str) -> Result<Self, Error> {
        Self::ALL
            .into_iter()
            .find(|q| q.wire() == s || *q == Self::High && s == "high")
            .ok_or(error(Code::Config, "quality"))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artists: String,
    pub album: String,
    pub duration_ms: u64,
}
#[derive(Clone, Debug, Serialize)]
pub struct Search {
    pub tracks: Vec<Track>,
    pub total: u64,
    pub offset: u32,
}
pub struct Resolved {
    url: Url,
    pub requested: Quality,
    pub actual: Quality,
    pub expires_at: u64,
    pub extension: &'static str,
    pub size: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cached {
    pub version: u32,
    pub provider: String,
    pub track: Track,
    pub requested: Quality,
    pub actual: Quality,
    pub media_path: PathBuf,
    pub sha256: String,
    pub bytes: usize,
    pub lyrics_path: Option<PathBuf>,
    pub lyric_warning: Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub account_scope: Option<String>,
}
impl Cached {
    pub fn load(path:&Path)->Result<Self,Error>{
        let bytes=harbor_account_core::storage::read_bounded(path,16384).map_err(|_|error(Code::Contract,"prefetch-index-read"))?;
        let v=harbor_account_core::strict_json::parse(&bytes,16384).map_err(|_|error(Code::Contract,"prefetch-index-json"))?;
        if v["version"].as_u64()!=Some(1){return Err(error(Code::Version,"prefetch-index"));}
        serde_json::from_value(v).map_err(|_|error(Code::Contract,"prefetch-index-fields"))
    }
}
#[derive(Default)]
struct Cancellation {
    stopped: AtomicBool,
    active: std::sync::Mutex<Vec<std::sync::Weak<http::Active>>>,
}
#[derive(Clone, Default)]
pub struct Cancel(Arc<Cancellation>);
impl Cancel {
    pub(crate) fn register(&self,a:&Arc<http::Active>)->Result<(),Error> {
        let mut active=self.0.active.lock().unwrap_or_else(|e|e.into_inner());
        if self.0.stopped.load(Ordering::Acquire) { a.close(); return Err(error(Code::Cancelled,"request")); }
        active.retain(|a|a.strong_count()>0);active.push(Arc::downgrade(a));Ok(())
    }
    pub fn cancel(&self) {
        self.0.stopped.store(true, Ordering::Release);
        let mut active=self.0.active.lock().unwrap_or_else(|e|e.into_inner());
        for a in active.drain(..).filter_map(|a|a.upgrade()) { a.close(); }
    }
    pub fn check(&self) -> Result<(), Error> {
        if self.0.stopped.load(Ordering::Acquire) {
            Err(error(Code::Cancelled, "cancel"))
        } else {
            Ok(())
        }
    }
}
#[derive(Clone)]
pub struct Client {
    config: Config,
}
impl Client {
    pub fn verify_cached(&self,cached:&Cached,path:&Path)->Result<(),Error>{
        if cached.provider!=self.config.provider{return Err(error(Code::Provider,"prefetch-provider"));}
        if cached.account_scope.as_deref()!=Some(self.cache_scope()?.as_str()) {
            // Legacy .47 anonymous bundles retain their local playback contract.
            if cached.account_scope.is_some()||self.config.credential_store.is_some()||self.config.cookie_env.is_some(){return Err(error(Code::Unauthorized,"prefetch-account-generation"));}
        }
        if cached.bytes>self.config.max_media_bytes||cached.sha256.len()!=64||fs::canonicalize(&cached.media_path).map_err(io)?!=fs::canonicalize(path).map_err(io)?{return Err(error(Code::Contract,"prefetch-cache-origin"));}
        let mut f=fs::File::open(path).map_err(io)?;
        if f.metadata().map_err(io)?.len()!=cached.bytes as u64{return Err(error(Code::Contract,"prefetch-cache-size"));}
        let mut hash=Sha256::new();let mut bytes=[0u8;32768];loop{let n=f.read(&mut bytes).map_err(io)?;if n==0{break;}hash.update(&bytes[..n]);}
        if format!("{:x}",hash.finalize())!=cached.sha256{return Err(error(Code::Contract,"prefetch-cache-hash"));}Ok(())
    }
    pub fn new(config: Config) -> Result<Self, Error> {
        config.validate()?;
        Ok(Self { config })
    }
    fn json(
        &self,
        route: &'static str,
        params: &[(&str, String)],
        cancel: &Cancel,
    ) -> Result<Value, Error> {
        let mut url =
            Url::parse(&(self.config.gateway_url.trim_end_matches('/').to_owned() + route))
                .map_err(|_| error(Code::Config, "gateway-url"))?;
        {
            let mut q = url.query_pairs_mut();
            for (k, v) in params {
                q.append_pair(k, v);
            }
            if let Some(root)=&self.config.credential_store {
                let (_,session)=credentials::Vault::open(root)?.load(&self.config.provider)?;
                q.append_pair("cookie",&session.secret);
            }
            if let Some(name) = &self.config.cookie_env {
                let cookie = std::env::var(name)
                    .map_err(|_| error(Code::Unauthorized, "configured-cookie-missing"))?;
                if cookie.len() > 16384 || cookie.chars().any(|c| c.is_control()) {
                    return Err(error(Code::Config, "cookie-value"));
                }
                q.append_pair("cookie", &cookie);
            }
        }
        let response = http::get(&url, 1024 * 1024, self.config.timeout_ms, cancel)?;
        status(response.status, route)?;
        let v: Value =
            serde_json::from_slice(&response.bytes).map_err(|_| error(Code::Contract, "json"))?;
        let code = v["code"]
            .as_i64()
            .ok_or(error(Code::Contract, "service-code"))?;
        if code != 200 {
            return Err(service_error(code, route));
        }
        Ok(v)
    }
    pub fn search(
        &self,
        query: &str,
        offset: u32,
        limit: u32,
        cancel: &Cancel,
    ) -> Result<Search, Error> {
        if query.trim().is_empty()
            || query.len() > 512
            || query.chars().any(|c| c.is_control())
            || limit == 0
            || limit > 100
            || offset > 10000
        {
            return Err(error(Code::Config, "search-bounds"));
        }
        if self.config.provider != "netease-gateway" { return providers::search(self,query,offset,limit,cancel); }
        let v = self.json(
            "/cloudsearch",
            &[
                ("keywords", query.trim().into()),
                ("type", "1".into()),
                ("limit", limit.to_string()),
                ("offset", offset.to_string()),
            ],
            cancel,
        )?;
        let result = &v["result"];
        let total = result["songCount"]
            .as_u64()
            .ok_or(error(Code::Contract, "search-count"))?;
        let songs = if total == 0 && result["songs"].is_null() {
            vec![]
        } else {
            result["songs"]
                .as_array()
                .ok_or(error(Code::Contract, "search-songs"))?
                .clone()
        };
        if songs.len() > limit as usize {
            return Err(error(Code::Contract, "search-limit"));
        }
        let mut tracks = Vec::new();
        let mut ids = std::collections::HashSet::new();
        for s in songs {
            let id = s["id"]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or(error(Code::Contract, "song-id"))?
                .to_string();
            if !ids.insert(id.clone()) {
                return Err(error(Code::Contract, "duplicate-id"));
            }
            let title = bounded_text(&s["name"])?;
            let artists = s
                .get("ar")
                .or_else(|| s.get("artists"))
                .and_then(|v| v.as_array())
                .ok_or(error(Code::Contract, "artists"))?;
            if artists.len() > 32 {
                return Err(error(Code::Contract, "artists-limit"));
            }
            let artists = artists
                .iter()
                .map(|a| bounded_text(&a["name"]))
                .collect::<Result<Vec<_>, _>>()?
                .join(" / ");
            let album = bounded_text(
                s.get("al")
                    .or_else(|| s.get("album"))
                    .and_then(|a| a.get("name"))
                    .unwrap_or(&Value::Null),
            )?;
            let duration_ms = s
                .get("dt")
                .or_else(|| s.get("duration"))
                .and_then(|v| v.as_u64())
                .filter(|v| *v <= 86400000)
                .ok_or(error(Code::Contract, "duration"))?;
            tracks.push(Track {
                id,
                title,
                artists,
                album,
                duration_ms,
            });
        }
        Ok(Search {
            tracks,
            total,
            offset,
        })
    }
    pub fn resolve(&self, id: &str, quality: Quality, cancel: &Cancel) -> Result<Resolved, Error> {
        if self.config.provider != "netease-gateway" { return providers::resolve(self,id,quality,cancel); }
        valid_id(id)?;
        let v = self.json(
            "/song/url/v1",
            &[
                ("id", id.into()),
                ("level", quality.wire().into()),
                ("randomCNIP", "true".into()),
                ("https", "true".into()),
            ],
            cancel,
        )?;
        let rows = v["data"]
            .as_array()
            .ok_or(error(Code::Contract, "resolve-data"))?;
        if rows.len() != 1 {
            return Err(error(Code::Contract, "resolve-count"));
        }
        let d = &rows[0];
        if d["id"].as_u64().map(|n| n.to_string()).as_deref() != Some(id) {
            return Err(error(Code::Contract, "resolve-id"));
        }
        let code = d["code"]
            .as_i64()
            .ok_or(error(Code::Contract, "resolve-code"))?;
        if code != 200 {
            return Err(service_error(code, "resolve"));
        }
        if d.get("freeTrialInfo").is_some_and(|v| !v.is_null()) {
            return Err(error(Code::PreviewOnly, "resolve"));
        }
        let raw = d["url"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(error(Code::Unavailable, "resolve-url"))?;
        let url = self.config.media_url(raw)?;
        let actual = Quality::parse(
            d["level"]
                .as_str()
                .ok_or(error(Code::Contract, "resolve-quality"))?,
        )
        .map_err(|_| error(Code::Contract, "resolve-quality"))?;
        let expiry = d["expi"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= 604800)
            .ok_or(error(Code::Expired, "resolve-expiry"))?;
        let extension = match d["type"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "mp3" => "mp3",
            "flac" => "flac",
            "m4a" | "aac" => "m4a",
            "wav" => "wav",
            "ogg" => "ogg",
            _ => return Err(error(Code::Contract, "media-type")),
        };
        Ok(Resolved {
            url,
            requested: quality,
            actual,
            expires_at: now() + expiry,
            extension,
            size: d["size"].as_u64(),
        })
    }
    pub fn lyrics(&self, id: &str, cancel: &Cancel) -> Result<Option<Document>, Error> {
        if self.config.provider != "netease-gateway" { return providers::lyrics(self,id,cancel); }
        valid_id(id)?;
        let v = self.json("/lyric/new", &[("id", id.into())], cancel)?;
        if v["pureMusic"].as_bool() == Some(true) || v["nolyric"].as_bool() == Some(true) {
            return Ok(None);
        }
        let (format, text) = if let Some(yrc) = v["yrc"]["lyric"].as_str().filter(|s| !s.is_empty())
        {
            (Format::Yrc, yrc)
        } else if let Some(lrc) = v["lrc"]["lyric"].as_str().filter(|s| !s.is_empty()) {
            (Format::Lrc, lrc)
        } else {
            return Err(error(Code::Contract, "lyrics-shape"));
        };
        let mut doc = Document::parse(format, text.as_bytes())
            .map_err(|_| error(Code::Lyrics, "lyrics-parse"))?;
        for (field, roman) in [
            ("ytlrc", false),
            ("tlyric", false),
            ("yromalrc", true),
            ("romalrc", true),
        ] {
            if let Some(text) = v[field]["lyric"].as_str().filter(|s| !s.is_empty()) {
                let lrc = harbor_music_lyrics::Lyrics::parse(text.as_bytes())
                    .map_err(|_| error(Code::Lyrics, "translation-parse"))?;
                for line in &mut doc.lines {
                    let rows = lrc
                        .cues()
                        .iter()
                        .filter(|c| c.start_ms().max(0) as u64 == line.start_ms)
                        .map(|c| c.text())
                        .collect::<Vec<_>>();
                    if !rows.is_empty() {
                        if roman {
                            if line.romanization.is_none() {
                                line.romanization = Some(rows.join(" "));
                            }
                        } else if line.translation.is_none() {
                            line.translation = Some(rows.join(" "));
                        }
                    }
                }
            }
        }
        doc.validate()
            .map_err(|_| error(Code::Lyrics, "lyrics-validate"))?;
        Ok(Some(doc))
    }
    pub fn prepare(
        &self,
        track: &Track,
        quality: Quality,
        cache: &Path,
        cancel: &Cancel,
    ) -> Result<Cached, Error> {
        cancel.check()?;
        let scope=self.cache_scope()?;
        let resolved = self.resolve(&track.id, quality, cancel)?;
        if now() >= resolved.expires_at {
            return Err(error(Code::Expired, "before-download"));
        }
        if resolved
            .size
            .is_some_and(|s| s > self.config.max_media_bytes as u64)
        {
            return Err(error(Code::TooLarge, "media-size"));
        }
        let response = http::get(
            &resolved.url,
            self.config.max_media_bytes,
            self.config.timeout_ms,
            cancel,
        )?;
        if matches!(response.status, 401 | 403) {
            return Err(error(Code::Expired, "signed-media-url"));
        }
        status(response.status, "media")?;
        if resolved
            .size
            .is_some_and(|s| s != response.bytes.len() as u64)
        {
            return Err(error(Code::Contract, "media-length"));
        }
        validate_media(&response.bytes, resolved.extension)?;
        cancel.check()?;
        let hash = format!("{:x}", Sha256::digest(&response.bytes));
        let title = track
            .title
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .take(50)
            .collect::<String>();
        fs::create_dir_all(cache).map_err(io)?;
        let cache = fs::canonicalize(cache).map_err(io)?;
        // Fetch lyric errors are exposed while playable media remains usable.
        let (lyrics, lyric_warning) = match self.lyrics(&track.id, cancel) {
            Ok(d) => (d, None),
            Err(e) if e.code == Code::Cancelled => return Err(e),
            Err(e) => (None, Some(e.to_string())),
        };
        cancel.check()?;
        let lyric_bytes = lyrics
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| error(Code::Lyrics, "serialize"))?;
        let mut fingerprint = Sha256::new();
        fingerprint.update(hash.as_bytes());
        fingerprint.update(quality.wire());
        fingerprint.update(resolved.actual.wire());
        fingerprint.update(scope.as_bytes());
        fingerprint.update(
            serde_json::to_vec(track).map_err(|_| error(Code::Contract, "track-metadata"))?,
        );
        if let Some(bytes) = &lyric_bytes {
            fingerprint.update(bytes);
        }
        if let Some(warning) = &lyric_warning {
            fingerprint.update(warning);
        }
        let key = format!("{:x}", fingerprint.finalize());
        let lrc = lyrics.as_ref().map(Document::to_lrc);
        for recovery in 0..3 {
            cancel.check()?;
            let suffix = if recovery == 0 {
                String::new()
            } else {
                format!(
                    "-recovered-{}-{}",
                    std::process::id(),
                    TEMP_ID.fetch_add(1, Ordering::Relaxed)
                )
            };
            let path = cache.join(format!(
                "{}-{}-{}-{}{}.{}",
                title,
                track.id.replace(':',"_"),
                quality.wire(),
                &key[..20],
                suffix,
                resolved.extension
            ));
            let lyrics_path = lyric_bytes
                .as_ref()
                .map(|_| path.with_extension("lyrics-v1.json"));
            let cached = Cached {
                version: 1,
                provider: self.config.provider.clone(),
                track: track.clone(),
                requested: quality,
                actual: resolved.actual,
                media_path: path.clone(),
                sha256: hash.clone(),
                bytes: response.bytes.len(),
                lyrics_path: lyrics_path.clone(),
                lyric_warning: lyric_warning.clone(),
                account_scope: Some(scope.clone()),
            };
            let result = (|| {
                atomic_write(&path, &response.bytes)?;
                if let (Some(file), Some(bytes), Some(lrc)) = (&lyrics_path, &lyric_bytes, &lrc) {
                    atomic_write(file, bytes)?;
                    atomic_write(&path.with_extension("lrc"), lrc.as_bytes())?;
                }
                atomic_write(
                    &path.with_extension("online-v1.json"),
                    &serde_json::to_vec_pretty(&cached)
                        .map_err(|_| error(Code::Contract, "metadata"))?,
                )
            })();
            match result {
                Ok(()) => return Ok(cached),
                Err(e) if e.code == Code::Busy => continue, // preserve damaged/future evidence; publish a fresh bundle
                Err(e) => return Err(e),
            }
        }
        Err(error(Code::Busy, "cache-recovery-limit"))
    }
}
fn valid_id(id: &str) -> Result<(), Error> {
    if id.is_empty()
        || id.len() > 20
        || !id.bytes().all(|b| b.is_ascii_digit())
        || id.parse::<u64>().ok().filter(|n| *n > 0).is_none()
    {
        Err(error(Code::Config, "id"))
    } else {
        Ok(())
    }
}
fn bounded_text(v: &Value) -> Result<String, Error> {
    v.as_str()
        .filter(|s| s.len() <= 2048 && !s.chars().any(|c| c.is_control()))
        .map(str::to_owned)
        .ok_or(error(Code::Contract, "text"))
}
fn service_error(code: i64, stage: &'static str) -> Error {
    let kind = match code {
        301 | 401 => Code::Unauthorized,
        403 => Code::Entitlement,
        404 | -200 => Code::Unavailable,
        429 => Code::RateLimited,
        _ => Code::Contract,
    };
    Error {
        code: kind,
        stage,
        status: u32::try_from(code).ok(),
    }
}
pub(crate) fn status(status: u32, stage: &'static str) -> Result<(), Error> {
    if status == 200 {
        Ok(())
    } else {
        let code = match status {
            401 => Code::Unauthorized,
            403 => Code::Entitlement,
            404 => Code::Unavailable,
            429 => Code::RateLimited,
            _ => Code::Http,
        };
        Err(Error {
            code,
            stage,
            status: Some(status),
        })
    }
}
pub(crate) fn deadline(start: Instant, timeout: u32, cancel: &Cancel) -> Result<(), Error> {
    cancel.check()?;
    if start.elapsed() > Duration::from_millis(timeout as u64) {
        return Err(error(Code::Timeout, "deadline"));
    }
    Ok(())
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn validate_media(b: &[u8], ext: &str) -> Result<(), Error> {
    let good = match ext {
        "wav" => b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WAVE"),
        "flac" => b.starts_with(b"fLaC"),
        "ogg" => b.starts_with(b"OggS"),
        "m4a" => b.get(4..8) == Some(b"ftyp"),
        "mp3" => b.starts_with(b"ID3") || b.len() > 2 && b[0] == 255 && b[1] & 224 == 224,
        _ => false,
    };
    if good {
        Ok(())
    } else {
        Err(error(Code::Contract, "media-signature"))
    }
}
static TEMP_ID: AtomicU64 = AtomicU64::new(1);
fn same_file(path: &Path, bytes: &[u8]) -> Result<bool, Error> {
    let file = fs::File::open(path).map_err(io)?;
    if file.metadata().map_err(io)?.len() != bytes.len() as u64 {
        return Ok(false);
    }
    let mut existing = Vec::new();
    file.take(bytes.len() as u64 + 1)
        .read_to_end(&mut existing)
        .map_err(io)?;
    Ok(existing == bytes)
}
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    if path.exists() {
        return if same_file(path, bytes)? {
            Ok(())
        } else {
            Err(error(Code::Busy, "immutable-cache-collision"))
        };
    }
    let temp = path.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        TEMP_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(io)?;
        f.write_all(bytes).map_err(io)?;
        f.sync_all().map_err(io)?;
        drop(f);
        match fs::rename(&temp, path) {
            Ok(()) => Ok(()),
            Err(_) if path.exists() => {
                if same_file(path, bytes)? {
                    Ok(())
                } else {
                    Err(error(Code::Busy, "immutable-cache-concurrent-collision"))
                }
            }
            Err(e) => Err(io(e)),
        }
    })();
    let _ = fs::remove_file(&temp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> Config {
        Config {
            version: 1,
            provider: "netease-gateway".into(),
            gateway_url: "https://gateway.example/netease".into(),
            media_hosts: vec!["m801.music.126.net".into()],
            allow_loopback_http: false,
            cookie_env: None,
            timeout_ms: 5000,
            max_media_bytes: 4096,
            credential_store: None,
            allow_quality_fallback: false,
        }
    }
    #[test]
    fn config_versions_origins_and_explicit_credentials() {
        let mut c = config();
        c.validate().unwrap();
        assert!(c.media_url("https://m801.music.126.net/a?sig=abc").is_ok());
        assert!(c.media_url("https://m801.music.126.net.bad/a").is_err());
        c.gateway_url = "http://127.0.0.1:1234".into();
        assert!(c.validate().is_err());
        c.allow_loopback_http = true;
        c.validate().unwrap();
        c.gateway_url = "http://localhost:1234".into();
        assert!(c.validate().is_err());
        c.gateway_url = "https://u:secret@example.com".into();
        assert!(c.validate().is_err());
        c = config();
        c.cookie_env = Some("EXISTING_COOKIE".into());
        assert!(c.validate().is_err());
        c = config();
        c.version = 2;
        assert_eq!(c.validate().unwrap_err().code, Code::Version);
    }
    #[test]
    fn qualities_cancellation_ids_and_service_semantics() {
        for q in Quality::ALL {
            assert_eq!(Quality::parse(q.wire()).unwrap(), q);
        }
        assert_eq!(Quality::for_provider("netease-gateway").unwrap(),&Quality::ALL);
        assert_eq!(Quality::for_provider("qq-native").unwrap(),&[Quality::Standard,Quality::High,Quality::Lossless,Quality::Hires]);
        assert_eq!(Quality::for_provider("kugou-native").unwrap(),&[Quality::Standard,Quality::High,Quality::Lossless,Quality::Hires]);
        assert_eq!(Quality::for_provider("unknown").unwrap_err().code,Code::Provider);
        assert_eq!(service_error(301, "x").code, Code::Unauthorized);
        assert_eq!(service_error(403, "x").code, Code::Entitlement);
        assert_eq!(service_error(429, "x").code, Code::RateLimited);
        assert!(valid_id("../track").is_err());
        assert!(valid_id("18446744073709551616").is_err());
        let c = Cancel::default();
        c.cancel();
        assert_eq!(c.check().unwrap_err().code, Code::Cancelled);
    }
}
