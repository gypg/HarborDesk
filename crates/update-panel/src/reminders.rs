//! No detached timer or UI callbacks: the owner ticks the session and reports
//! actual presentation. Closing the owner stops all work through Controller.
use crate::{Assessment, CheckState, Controller};
use harbor_update_installer::{atomic_json, read_json, safe_directory};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
pub const REMINDER_COOLDOWN: u64 = 6 * 60 * 60;
pub const RETRY_SECONDS: u64 = 15 * 60;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema: u32,
    checked_for: String,
    checked_at: u64,
    notified_at: u64,
    notified_version: String,
}

pub struct Reminders {
    local: PathBuf,
    path: PathBuf,
    ledger: Ledger,
    automatic: bool,
    manual: bool,
    pending: Option<String>,
    retry_at: u64,
    enabled: bool,
    pub status: String,
}
impl Reminders {
    pub fn open(local: &Path) -> Result<Self, String> {
        if !local.is_absolute() {
            return Err("LOCALAPPDATA must be absolute".into());
        }
        safe_directory(local)?;
        let path = local.join("HarborDesk/Updates/reminders.json");
        let ledger = if path.exists() {
            if fs::metadata(&path).map_err(|e| e.to_string())?.len() > 4096 {
                return Err("reminder ledger exceeds 4096 bytes".into());
            }
            let ledger: Ledger = read_json(&path)?;
            if ledger.schema != 1 {
                return Err("unknown reminder ledger version; preserved".into());
            }
            if !ledger.checked_for.is_empty() {
                harbor_update_catalog::Version::parse(&ledger.checked_for)
                    .map_err(|e| e.to_string())?;
            }
            if !ledger.notified_version.is_empty() {
                harbor_update_catalog::Version::parse(&ledger.notified_version)
                    .map_err(|e| e.to_string())?;
            }
            ledger
        } else {
            Ledger {
                schema: 1,
                ..Default::default()
            }
        };
        let mut value = Self {
            local: local.into(),
            path,
            ledger,
            automatic: false,
            manual: false,
            pending: None,
            retry_at: 0,
            enabled: false,
            status: String::new(),
        };
        value.refresh_preferences()?;
        Ok(value)
    }
    fn refresh_preferences(&mut self) -> Result<(), String> {
        self.enabled = harbor_app_preferences::Store::open_in(&self.local)?
            .preferences()
            .update_reminders;
        self.status = if self.enabled {
            "自动提醒已启用；每日检查，提醒间隔至少 6 小时"
        } else {
            "自动提醒已关闭；手动检查仍可用"
        }
        .into();
        if !self.enabled {
            self.pending = None;
        }
        Ok(())
    }
    /// Manual checks use the same Controller, but cannot turn on automatic
    /// downloading or consume the automatic notification cooldown.
    pub fn tick(&mut self, controller: &mut Controller, now: u64) -> bool {
        if matches!(controller.state(), CheckState::Closed) {
            self.pending = None;
            return false;
        }
        if let Err(e) = self.refresh_preferences() {
            self.enabled = false;
            self.pending = None;
            self.status = format!("自动提醒偏好读取失败：{e}");
            return false;
        }
        if (self.automatic || self.manual) && !matches!(controller.state(), CheckState::Checking) {
            let automatic = self.automatic;
            self.automatic = false;
            self.manual = false;
            match controller.state() {
                CheckState::Complete(assessment) => {
                    self.ledger.checked_for = controller.current_version().into();
                    self.ledger.checked_at = self.ledger.checked_at.max(now);
                    if automatic {
                        if let Assessment::Newer(offer) = assessment {
                            self.pending = Some(offer.version().to_string());
                        }
                    }
                    if let Err(e) = self.flush() {
                        self.status = format!("提醒记录保存失败：{e}");
                    }
                }
                CheckState::Failed(e) => {
                    self.status = format!("自动检查失败：{e}；15 分钟后重试");
                    self.retry_at = now.saturating_add(RETRY_SECONDS);
                }
                _ => {}
            }
        }
        if self.pending.is_some() && self.pending(now).is_none() {
            self.pending = None;
        }
        if !self.enabled
            || self.pending.is_some()
            || now < self.retry_at
            || matches!(controller.state(), CheckState::Checking)
        {
            return false;
        }
        let version_changed = self.ledger.checked_for != controller.current_version();
        let due = version_changed
            || now >= self.ledger.checked_at
                && (now / 86400 > self.ledger.checked_at / 86400
                    || !self.ledger.notified_version.is_empty()
                        && now.saturating_sub(self.ledger.checked_at) >= REMINDER_COOLDOWN);
        if due && controller.start_check() {
            self.automatic = true;
            true
        } else {
            false
        }
    }
    pub fn pending(&self, now: u64) -> Option<&str> {
        (self.enabled
            && (self.ledger.notified_at == 0
                || now >= self.ledger.notified_at
                    && now - self.ledger.notified_at >= REMINDER_COOLDOWN))
            .then_some(self.pending.as_deref())
            .flatten()
    }
    pub fn presented(&mut self, now: u64) -> Result<(), String> {
        if self.pending(now).is_none() {
            return Err("no eligible reminder presentation".into());
        }
        self.ledger.notified_version = self.pending.take().unwrap();
        self.ledger.notified_at = now;
        // Memory cooldown is committed even if persistence fails, matching a
        // notification that was already seen during this process lifetime.
        self.flush()
    }
    pub fn dismiss_pending(&mut self) {
        self.pending = None;
    }
    pub fn manual_started(&mut self) {
        self.manual = true;
        self.automatic = false;
        self.pending = None;
    }
    fn flush(&self) -> Result<(), String> {
        let mut dir = self.local.clone();
        for name in ["HarborDesk", "Updates"] {
            dir.push(name);
            if !dir.exists() {
                fs::create_dir(&dir).map_err(|e| e.to_string())?;
            }
            safe_directory(&dir)?;
        }
        atomic_json(&self.path, &self.ledger)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FetchContext, LinkOpener, OpenError, Transport, TransportError};
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    struct Reply;
    impl Transport for Reply {
        fn fetch(&self, _: &FetchContext) -> Result<Vec<u8>, TransportError> {
            Ok(format!(r#"{{"schema":1,"repository":"gypg/HarborDesk","channel":"candidate","version":"0.6.0-preview.39","artifact_commit":"{}","portable_sha256":"{}","source_sha256":"{}"}}"#,"a".repeat(40),"b".repeat(64),"c".repeat(64)).into_bytes())
        }
    }
    struct Open;
    impl LinkOpener for Open {
        fn open(&self, _: &str) -> Result<(), OpenError> {
            panic!("automatic reminders must not open URLs")
        }
    }
    fn setup() -> (PathBuf, Reminders, Controller) {
        let root = std::env::temp_dir().join(format!(
            "HarborReminder-{}",
            harbor_update_installer::nonce()
        ));
        fs::create_dir(&root).unwrap();
        let r = Reminders::open(&root).unwrap();
        let c = Controller::new("0.6.0-preview.38", Arc::new(Reply), Arc::new(Open)).unwrap();
        (root, r, c)
    }
    fn finish(c: &mut Controller) {
        let end = Instant::now() + Duration::from_secs(2);
        while matches!(c.state(), CheckState::Checking) {
            c.poll();
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    #[test]
    fn records_only_actual_presentation_and_survives_restart() {
        let (root, mut r, mut c) = setup();
        assert!(r.tick(&mut c, 200000));
        finish(&mut c);
        r.tick(&mut c, 200001);
        assert_eq!(r.pending(200001), Some("0.6.0-preview.39"));
        let fresh = Reminders::open(&root).unwrap();
        assert_eq!(fresh.ledger.notified_at, 0);
        r.presented(200002).unwrap();
        let fresh = Reminders::open(&root).unwrap();
        assert_eq!(fresh.ledger.notified_at, 200002);
        assert!(fresh.pending(200003).is_none());
        c.close();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn disabled_preferences_prevent_automatic_request() {
        let (root, mut r, mut c) = setup();
        let store = harbor_app_preferences::Store::open_in(&root).unwrap();
        let mut p = store.preferences().clone();
        p.update_reminders = false;
        store.prepare(&p).unwrap().commit().unwrap();
        assert!(!r.tick(&mut c, 200000));
        assert_eq!(*c.state(), CheckState::NeverChecked);
        assert!(c.start_check());
        finish(&mut c);
        c.close();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cooldown_and_clock_reversal_do_not_duplicate() {
        let (root, mut r, mut c) = setup();
        r.pending = Some("0.6.0-preview.39".into());
        r.presented(200000).unwrap();
        r.pending = Some("0.6.0-preview.39".into());
        assert!(r.pending(199999).is_none());
        assert!(r.pending(221599).is_none());
        assert!(r.pending(221600).is_some());
        c.close();
        assert!(!r.tick(&mut c, 300000));
        assert!(r.pending(300000).is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_future_ledger_is_preserved() {
        let (root, r, mut c) = setup();
        fs::create_dir_all(r.path.parent().unwrap()).unwrap();
        fs::write(&r.path, b"{\"schema\":99}").unwrap();
        let before = fs::read(&r.path).unwrap();
        assert!(Reminders::open(&root).is_err());
        assert_eq!(before, fs::read(&r.path).unwrap());
        c.close();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manual_success_updates_check_day_without_automatic_duplicate_or_notice() {
        let (root, mut r, mut c) = setup();
        assert!(c.start_check());
        r.manual_started();
        finish(&mut c);
        assert!(!r.tick(&mut c, 200000));
        assert!(r.pending(200000).is_none());
        assert_eq!(r.ledger.checked_at, 200000);
        assert_eq!(r.ledger.notified_at, 0);
        assert!(!r.tick(&mut c, 200001));
        c.close();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn malformed_preferences_report_error_and_do_not_default_to_enabled() {
        let (root, mut r, mut c) = setup();
        let path = harbor_app_preferences::Store::open_in(&root)
            .unwrap()
            .path()
            .to_path_buf();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"broken preferences").unwrap();
        assert!(!r.tick(&mut c, 200000));
        assert!(r.status.contains("读取失败"));
        assert!(matches!(c.state(), CheckState::NeverChecked));
        assert_eq!(fs::read(&path).unwrap(), b"broken preferences");
        c.close();
        fs::remove_dir_all(root).unwrap();
    }
}
