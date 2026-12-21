//! No detached timer or UI callbacks: the owner ticks the session and reports
//! actual presentation. Closing the owner stops all work through Controller.
use crate::{Assessment, CheckState, Controller};
use harbor_update_installer::{atomic_json, read_json, safe_directory};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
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

fn read_ledger(path: &Path) -> Result<Option<Ledger>, String> {
    if !path.exists() {
        return Ok(None);
    }
    if fs::metadata(path).map_err(|e| e.to_string())?.len() > 4096 {
        return Err("reminder ledger exceeds 4096 bytes".into());
    }
    let ledger: Ledger = read_json(path)?;
    if ledger.schema != 1 {
        return Err("unknown reminder ledger version; preserved".into());
    }
    if !ledger.checked_for.is_empty() {
        harbor_update_catalog::Version::parse(&ledger.checked_for).map_err(|e| e.to_string())?;
    }
    if !ledger.notified_version.is_empty() {
        harbor_update_catalog::Version::parse(&ledger.notified_version)
            .map_err(|e| e.to_string())?;
    }
    Ok(Some(ledger))
}

fn merge_ledger(target: &mut Ledger, other: &Ledger) {
    if other.checked_at > target.checked_at {
        target.checked_at = other.checked_at;
        target.checked_for = other.checked_for.clone();
    } else if other.checked_at == target.checked_at
        && target.checked_for.is_empty()
        && !other.checked_for.is_empty()
    {
        target.checked_for = other.checked_for.clone();
    }
    if other.notified_at > target.notified_at {
        target.notified_at = other.notified_at;
        target.notified_version = other.notified_version.clone();
    } else if other.notified_at == target.notified_at
        && target.notified_version.is_empty()
        && !other.notified_version.is_empty()
    {
        target.notified_version = other.notified_version.clone();
    }
}

struct LedgerLock {
    _file: File,
}

impl LedgerLock {
    fn acquire(updates_dir: &Path) -> Result<Self, String> {
        let lock_path = updates_dir.join(".reminders.lock");
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            let mut opts = OpenOptions::new();
            opts.read(true).write(true).create(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                opts.share_mode(0);
            }
            match opts.open(&lock_path) {
                Ok(file) => return Ok(Self { _file: file }),
                Err(e) if Instant::now() < deadline => {
                    let _ = e;
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(format!("reminder ledger lock busy: {e}")),
            }
        }
    }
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
    language: harbor_app_preferences::Language,
    pub status: String,
}
impl Reminders {
    pub fn open(local: &Path) -> Result<Self, String> {
        if !local.is_absolute() {
            return Err("LOCALAPPDATA must be absolute".into());
        }
        safe_directory(local)?;
        let data_root = harbor_app_preferences::resolve_data_root(local);
        let path = data_root.join("Updates").join("reminders.json");
        let ledger = read_ledger(&path)?.unwrap_or(Ledger {
            schema: 1,
            ..Default::default()
        });
        let mut value = Self {
            local: local.into(),
            path,
            ledger,
            automatic: false,
            manual: false,
            pending: None,
            retry_at: 0,
            enabled: false,
            language: harbor_app_preferences::Language::SimplifiedChinese,
            status: String::new(),
        };
        value.refresh_preferences()?;
        Ok(value)
    }
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
    pub fn language(&self) -> harbor_app_preferences::Language {
        self.language
    }
    fn sync_from_disk(&mut self) -> Result<(), String> {
        if let Some(disk) = read_ledger(&self.path)? {
            merge_ledger(&mut self.ledger, &disk);
        }
        Ok(())
    }
    fn refresh_preferences(&mut self) -> Result<(), String> {
        let prefs = harbor_app_preferences::load_for_consumer(&self.local)?;
        let data_root = harbor_app_preferences::resolve_data_root(&self.local);
        self.path = data_root.join("Updates").join("reminders.json");
        self.enabled = prefs.update_reminders;
        self.language = prefs.language;
        self.status = if self.enabled {
            harbor_app_preferences::tr(
                prefs.language,
                "自动提醒已启用；每日检查，提醒间隔至少 6 小时",
                "自動提醒已啟用；每日檢查，提醒間隔至少 6 小時",
                "Automatic reminders enabled; daily check, at least 6h cooldown",
            )
        } else {
            harbor_app_preferences::tr(
                prefs.language,
                "自动提醒已关闭；手动检查仍可用",
                "自動提醒已關閉；手動檢查仍可用",
                "Automatic reminders disabled; manual checks remain available",
            )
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
        if let Err(e) = self.sync_from_disk() {
            self.pending = None;
            self.status = format!("提醒记录读取失败（已保留原文件）：{e}");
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
        let _ = self.sync_from_disk();
        if self.pending(now).is_none() {
            return Err("no eligible reminder presentation".into());
        }
        self.ledger.notified_version = self.pending.take().unwrap();
        self.ledger.notified_at = self.ledger.notified_at.max(now);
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
    fn flush(&mut self) -> Result<(), String> {
        let data_root = harbor_app_preferences::resolve_data_root(&self.local);
        if !data_root.exists() {
            fs::create_dir_all(&data_root).map_err(|e| e.to_string())?;
        }
        safe_directory(&data_root)?;
        let updates_dir = data_root.join("Updates");
        if !updates_dir.exists() {
            fs::create_dir(&updates_dir).map_err(|e| e.to_string())?;
        }
        safe_directory(&updates_dir)?;
        let _lock = LedgerLock::acquire(&updates_dir)?;
        if let Some(disk) = read_ledger(&self.path)? {
            merge_ledger(&mut self.ledger, &disk);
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

    #[test]
    fn concurrent_sessions_merge_ledger_without_duplicate_check_or_clobbering_notified() {
        let (root, mut host, mut c_host) = setup();
        let mut panel = Reminders::open(&root).unwrap();
        let mut c_panel =
            Controller::new("0.6.0-preview.38", Arc::new(Reply), Arc::new(Open)).unwrap();

        // Host session checks and presents reminder.
        assert!(host.tick(&mut c_host, 200000));
        finish(&mut c_host);
        host.tick(&mut c_host, 200001);
        assert_eq!(host.pending(200001), Some("0.6.0-preview.39"));
        host.presented(200002).unwrap();

        // Stale panel session ticks next: must sync disk ledger and NOT start duplicate check.
        assert!(!panel.tick(&mut c_panel, 200005));
        assert_eq!(*c_panel.state(), CheckState::NeverChecked);
        assert!(panel.pending(200005).is_none());

        // Manual check in panel flushes checked_at without clobbering host's notified_at!
        assert!(c_panel.start_check());
        panel.manual_started();
        finish(&mut c_panel);
        panel.tick(&mut c_panel, 200010);

        let reread = Reminders::open(&root).unwrap();
        assert_eq!(reread.ledger.checked_at, 200010);
        assert_eq!(reread.ledger.notified_at, 200002);
        assert_eq!(reread.ledger.notified_version, "0.6.0-preview.39");

        c_host.close();
        c_panel.close();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn external_future_schema_written_after_open_is_preserved_on_tick_and_flush() {
        let (root, mut r, mut c) = setup();
        fs::create_dir_all(r.path.parent().unwrap()).unwrap();
        fs::write(&r.path, b"{\"schema\":99}").unwrap();

        assert!(!r.tick(&mut c, 200000));
        assert!(r.status.contains("已保留原文件"));
        assert_eq!(fs::read(&r.path).unwrap(), b"{\"schema\":99}");

        r.pending = Some("0.6.0-preview.39".into());
        assert!(r.presented(200001).is_err());
        assert_eq!(fs::read(&r.path).unwrap(), b"{\"schema\":99}");

        c.close();
        fs::remove_dir_all(root).unwrap();
    }
}
