use crate::{strict_json, Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Platform,
    QaLoopback,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub mode: Mode,
    pub issuer: String,
    pub account_origin: String,
    pub static_origin: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub scope: String,
    pub timeout_ms: u32,
    pub transaction_seconds: i64,
    pub guest_total_limit: u32,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            mode: Mode::Platform,
            issuer: "https://auth.lumedesktop.com".into(),
            account_origin: "https://account.lumedesktop.com".into(),
            static_origin: "https://static.lumedesktop.com".into(),
            client_id: "0530ff0ec79045ccac38".into(),
            redirect_uri: "lume://login".into(),
            scope: "openid profile email phone offline_access".into(),
            timeout_ms: 15000,
            transaction_seconds: 1800,
            guest_total_limit: 10,
        }
    }
}
pub const PRODUCTION_CONFIG_FILE: &str = "account-config.json";

impl Config {
    /// HarborDock production default using the registered `harbordock://login` protocol.
    pub fn harbordock_default() -> Self {
        Self {
            redirect_uri: "harbordock://login".into(),
            ..Self::default()
        }
    }
    /// Load a user-provided production config from `<storage_root>/account-config.json`
    /// (with backup/future-version protection), or fall back to `harbordock_default()`
    /// when neither primary nor backup exists.
    pub fn load_from_storage_or_default(storage_root: &Path) -> Result<LoadedConfig> {
        let path = storage_root.join(PRODUCTION_CONFIG_FILE);
        let store = ConfigStore::open(&path)?;
        let loaded = store.load()?;
        if loaded.source == "default" {
            Ok(LoadedConfig {
                config: Self::harbordock_default(),
                source: "harbordock-default".into(),
                warning: None,
            })
        } else {
            Ok(loaded)
        }
    }
    pub fn load(path: &Path) -> Result<Self> {
        let v = strict_json::parse(&crate::storage::read_bounded(path, 32768)?, 32768)
            .map_err(|_| Error::InvalidConfig)?;
        if v["version"].as_u64().unwrap_or(0) > 1 {
            return Err(Error::FutureVersion);
        }
        let c: Self = serde_json::from_value(v).map_err(|_| Error::InvalidConfig)?;
        c.validate()?;
        Ok(c)
    }
    pub fn validate(&self) -> Result<()> {
        if self.version > 1 {
            return Err(Error::FutureVersion);
        }
        if self.version != 1
            || !(100..=30000).contains(&self.timeout_ms)
            || !(60..=1800).contains(&self.transaction_seconds)
            || !(1..=100).contains(&self.guest_total_limit)
            || !safe(&self.client_id, 256)
            || !safe(&self.scope, 512)
            || !valid_callback(&self.redirect_uri, &self.mode)
        {
            return Err(Error::InvalidConfig);
        }
        for o in [&self.issuer, &self.account_origin, &self.static_origin] {
            let u = Url::parse(o).map_err(|_| Error::InvalidConfig)?;
            if u.path != "/"
                || o.ends_with('/')
                || (u.scheme != "https" && !(self.mode == Mode::QaLoopback && u.loopback()))
            {
                return Err(Error::InvalidConfig);
            }
        }
        if self.mode == Mode::QaLoopback
            && [&self.issuer, &self.account_origin, &self.static_origin]
                .iter()
                .any(|o| !Url::parse(o).is_ok_and(|u| u.loopback()))
        {
            return Err(Error::InvalidConfig);
        }
        Ok(())
    }
}
pub fn safe(s: &str, cap: usize) -> bool {
    !s.is_empty() && s.len() <= cap && !s.chars().any(char::is_control)
}
fn valid_callback(s: &str, mode: &Mode) -> bool {
    if s == "lume://login" || s == "harbordock://login" {
        return true;
    }
    if let Ok(u) = Url::parse(s) {
        return u.scheme == "http"
            && u.loopback()
            && u.path == "/callback"
            && (*mode == Mode::QaLoopback || u.port != 0);
    }
    false
}
#[derive(Clone, Debug)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}
impl Url {
    pub fn parse(s: &str) -> Result<Self> {
        if s.len() > 8192
            || s.bytes()
                .any(|c| c <= 32 || c >= 127 || matches!(c, b'\\' | b'#'))
        {
            return Err(Error::InvalidTarget);
        }
        let (scheme, rest) = s.split_once("://").ok_or(Error::InvalidTarget)?;
        if scheme != "https" && scheme != "http" {
            return Err(Error::InvalidTarget);
        }
        let (authority, path) = rest
            .split_once('/')
            .map(|(a, p)| (a, format!("/{p}")))
            .unwrap_or((rest, "/".into()));
        let (host, port) = match authority.split_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().map_err(|_| Error::InvalidTarget)?),
            None => (authority, if scheme == "https" { 443 } else { 80 }),
        };
        if host.is_empty()
            || host.starts_with('.')
            || host.ends_with('.')
            || !host
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.' || c == b'-')
            || port == 0
            || path.split('?').next().unwrap().contains("..")
        {
            return Err(Error::InvalidTarget);
        }
        Ok(Self {
            scheme: scheme.into(),
            host: host.into(),
            port,
            path,
        })
    }
    pub fn loopback(&self) -> bool {
        self.host == "127.0.0.1"
    }
    pub fn origin(&self) -> String {
        let default = if self.scheme == "https" { 443 } else { 80 };
        format!(
            "{}://{}{}",
            self.scheme,
            self.host,
            if self.port == default {
                String::new()
            } else {
                format!(":{}", self.port)
            }
        )
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct LoadedConfig {
    pub config: Config,
    pub source: String,
    pub warning: Option<Error>,
}
pub struct ConfigStore {
    path: PathBuf,
    backup: PathBuf,
    lock: crate::Store,
}
impl ConfigStore {
    pub fn open(path: &Path) -> Result<Self> {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()?.join(path)
        };
        let parent = path.parent().ok_or(Error::InvalidConfig)?;
        let lock = crate::Store::open(parent)?;
        Ok(Self {
            backup: path.with_extension("backup.json"),
            path,
            lock,
        })
    }
    pub fn load(&self) -> Result<LoadedConfig> {
        let _lease = self.lock.lock()?;
        if !self.path.try_exists()? && !self.backup.try_exists()? {
            return Ok(LoadedConfig {
                config: Config::default(),
                source: "default".into(),
                warning: None,
            });
        }
        match Config::load(&self.path) {
            Ok(config) => Ok(LoadedConfig {
                config,
                source: "primary".into(),
                warning: None,
            }),
            Err(Error::FutureVersion) => Err(Error::FutureVersion),
            Err(primary) => match Config::load(&self.backup) {
                Ok(config) => Ok(LoadedConfig {
                    config,
                    source: "backup".into(),
                    warning: Some(primary),
                }),
                Err(Error::FutureVersion) => Err(Error::FutureVersion),
                Err(_) => Err(primary),
            },
        }
    }
    pub fn save(&self, c: &Config) -> Result<()> {
        c.validate()?;
        let _lease = self.lock.lock()?;
        for path in [&self.path, &self.backup] {
            if path.try_exists()? && matches!(Config::load(path), Err(Error::FutureVersion)) {
                return Err(Error::FutureVersion);
            }
        }
        let bytes = serde_json::to_vec_pretty(c).map_err(|_| Error::InvalidConfig)?;
        crate::storage::atomic_write(&self.backup, &bytes)?;
        crate::storage::atomic_write(&self.path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configuration_is_explicit_and_bounded() {
        assert!(Config::default().validate().is_ok());
        let mut c = Config::default();
        c.issuer = "http://example.com".into();
        assert_eq!(c.validate(), Err(Error::InvalidConfig));
        c.issuer = "https://user@auth.lumedesktop.com".into();
        assert!(c.validate().is_err());
        c = Config::default();
        c.version = 99;
        assert_eq!(c.validate(), Err(Error::FutureVersion));
        c = Config::default();
        c.mode = Mode::QaLoopback;
        assert!(c.validate().is_err());
    }
    #[test]
    fn config_corrupt_backup_future_and_concurrent_atomic_write() {
        let root = crate::test_root::root("config");
        let path = root.join("account.json");
        let store = ConfigStore::open(&path).unwrap();
        assert_eq!(store.load().unwrap().source, "default");
        store.save(&Config::default()).unwrap();
        crate::storage::atomic_write(&path, b"{broken").unwrap();
        assert_eq!(store.load().unwrap().source, "backup");
        std::thread::scope(|scope| {
            for i in 0..4 {
                let path = path.clone();
                scope.spawn(move || {
                    let store = ConfigStore::open(&path).unwrap();
                    let c = Config {
                        client_id: format!("owned-qa-client-{i}"),
                        ..Config::default()
                    };
                    store.save(&c).unwrap();
                });
            }
        });
        let c = store.load().unwrap();
        assert_eq!(c.source, "primary");
        assert_eq!(
            Config::load(&store.backup).unwrap().client_id,
            c.config.client_id
        );
        crate::storage::atomic_write(&path, br#"{"version":99,"future":"preserve"}"#).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(store.load().err(), Some(Error::FutureVersion));
        assert_eq!(store.save(&Config::default()), Err(Error::FutureVersion));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    #[test]
    fn storage_config_defaults_to_harbordock_protocol_and_honors_override() {
        let root = crate::test_root::root("config-prod-default");
        let loaded = Config::load_from_storage_or_default(&root).unwrap();
        assert_eq!(loaded.source, "harbordock-default");
        assert_eq!(loaded.config.redirect_uri, "harbordock://login");
        let custom = Config {
            client_id: "harbordock-prod-client-qa".into(),
            ..Config::harbordock_default()
        };
        ConfigStore::open(&root.join(PRODUCTION_CONFIG_FILE))
            .unwrap()
            .save(&custom)
            .unwrap();
        let reloaded = Config::load_from_storage_or_default(&root).unwrap();
        assert_eq!(reloaded.source, "primary");
        assert_eq!(reloaded.config.client_id, "harbordock-prod-client-qa");
        assert_eq!(reloaded.config.redirect_uri, "harbordock://login");
    }
}
