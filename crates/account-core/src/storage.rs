use crate::{crypto, strict_json, Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroize;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    pub refresh_token: String,
    pub subject: String,
    pub nonce: String,
    pub issuer: String,
    pub client_id: String,
}
impl Drop for Credentials {
    fn drop(&mut self) {
        self.refresh_token.zeroize();
        self.nonce.zeroize();
    }
}
impl Credentials {
    fn validate(&self) -> Result<()> {
        if !crate::config::safe(&self.refresh_token, 16384)
            || !crate::config::safe(&self.subject, 512)
            || !crate::config::safe(&self.nonce, 256)
            || !crate::config::safe(&self.issuer, 8192)
            || !crate::config::safe(&self.client_id, 256)
        {
            return Err(Error::CredentialCorrupt);
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    version: u32,
    epoch: u64,
    credentials: Option<Credentials>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginIndicator {
    session_modified: std::time::SystemTime,
    valid_until: Option<i64>,
}

const LOGIN_INDICATOR: &str = "login-indicator-v1.json";

pub fn login_status(root: &Path, now: i64) -> &'static str {
    let modified = match fs::metadata(root.join("session.dpapi")).and_then(|file| file.modified()) {
        Ok(modified) => modified,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return "signed-out",
        Err(_) => return "unverified",
    };
    let indicator = read_bounded(&root.join(LOGIN_INDICATOR), 512)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LoginIndicator>(&bytes).ok())
        .filter(|record| record.session_modified == modified);
    match indicator.map(|record| record.valid_until) {
        None => "unverified",
        Some(None) => "signed-out",
        Some(Some(expires)) if now >= expires => "expired",
        Some(Some(_)) => "signed-in",
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reservation {
    pub id: String,
    pub day: i64,
    pub subject: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quota {
    pub version: u32,
    pub revision: u64,
    pub day: i64,
    pub total: u32,
    pub guest: u32,
    pub accounts: BTreeMap<String, u32>,
    pub pending: BTreeMap<String, Reservation>,
}
#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    entropy: Vec<u8>,
    mutex_name: Vec<u16>,
}
impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        let root = fs::canonicalize(root)?;
        let mut p = Some(root.as_path());
        while let Some(path) = p {
            reject_reparse(path)?;
            p = path.parent();
        }
        let entropy = crypto::digest(
            format!(
                "HarborDock.Account44.v1|{}",
                root.to_string_lossy().to_lowercase()
            )
            .as_bytes(),
            false,
        );
        let mutex_name = crypto::wide(&format!(
            "Local\\HarborDock.Account44.{}",
            crypto::b64(&entropy)
        ));
        Ok(Self {
            root,
            entropy,
            mutex_name,
        })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn lock(&self) -> Result<Lease> {
        Lease::acquire(&self.mutex_name)
    }
    pub fn exchange_lock(&self) -> Result<Lease> {
        let name =
            String::from_utf16_lossy(&self.mutex_name[..self.mutex_name.len() - 1]) + ".Exchange";
        Lease::acquire(&crypto::wide(&name))
    }
    fn session(&self) -> Result<Session> {
        let path = self.root.join("session.dpapi");
        if !path.try_exists()? {
            return Ok(Session {
                version: 1,
                epoch: 0,
                credentials: None,
            });
        }
        let mut plain = self.unprotect(&read_bounded(&path, 65536)?)?;
        let parsed = strict_json::parse(&plain, 32768);
        plain.zeroize();
        let v = parsed.map_err(|_| Error::CredentialCorrupt)?;
        if v["version"].as_u64().unwrap_or(0) > 1 {
            return Err(Error::FutureVersion);
        }
        let mut v = v;
        let parsed =
            serde_json::from_value::<Session>(v.take()).map_err(|_| Error::CredentialCorrupt)?;
        if parsed.version != 1 {
            return Err(Error::CredentialCorrupt);
        }
        if let Some(c) = &parsed.credentials {
            c.validate()?
        }
        Ok(parsed)
    }
    fn write_session(&self, s: &Session) -> Result<()> {
        let mut plain = serde_json::to_vec(s).map_err(|_| Error::StorageFailed)?;
        let encrypted = self.protect(&plain);
        plain.zeroize();
        atomic_write(&self.root.join("session.dpapi"), &encrypted?)?;
        if s.credentials.is_none() {
            let _ = self.write_indicator(None);
        }
        Ok(())
    }
    fn write_indicator(&self, valid_until: Option<i64>) -> Result<()> {
        let session_modified = fs::metadata(self.root.join("session.dpapi"))?.modified()?;
        let record = LoginIndicator { session_modified, valid_until };
        let bytes = serde_json::to_vec(&record).map_err(|_| Error::StorageFailed)?;
        atomic_write(&self.root.join(LOGIN_INDICATOR), &bytes)
    }
    pub(crate) fn record_verified_login(&self, epoch: u64, valid_until: i64) -> Result<()> {
        let _lease = self.lock()?;
        let session = self.session()?;
        if session.epoch != epoch || session.credentials.is_none() {
            return Err(Error::ConcurrentChange);
        }
        self.write_indicator(Some(valid_until))
    }
    pub fn load(&self) -> Result<(u64, Option<Credentials>)> {
        let _lease = self.lock()?;
        let s = self.session()?;
        Ok((s.epoch, s.credentials))
    }
    pub fn begin(&self) -> Result<u64> {
        let _lease = self.lock()?;
        let s = self.session()?;
        let epoch = s.epoch.checked_add(1).ok_or(Error::StorageFailed)?;
        self.write_session(&Session {
            version: 1,
            epoch,
            credentials: None,
        })?;
        Ok(epoch)
    }
    pub fn commit(&self, epoch: u64, c: &Credentials) -> Result<()> {
        let _lease = self.lock()?;
        c.validate()?;
        if self.session()?.epoch != epoch {
            return Err(Error::ConcurrentChange);
        }
        self.write_session(&Session {
            version: 1,
            epoch,
            credentials: Some(c.clone()),
        })
    }
    pub fn clear(&self) -> Result<u64> {
        self.begin()
    }
    pub fn clear_if(&self, epoch: u64) -> Result<()> {
        let _lease = self.lock()?;
        if self.session()?.epoch != epoch {
            return Err(Error::ConcurrentChange);
        }
        self.begin()?;
        Ok(())
    }
    /// Explicit recovery only for this store's damaged credential file. Future schemas are preserved.
    pub fn recover_corrupt(&self) -> Result<()> {
        let _lease = self.lock()?;
        match self.session() {
            Err(Error::CredentialCorrupt) => {}
            Err(e) => return Err(e),
            Ok(_) => return Ok(()),
        }
        fs::remove_file(self.root.join("session.dpapi"))?;
        let epoch = u64::from_le_bytes(crypto::random(8)?.try_into().unwrap()) & (u64::MAX >> 1);
        self.write_session(&Session {
            version: 1,
            epoch,
            credentials: None,
        })
    }
    pub fn device_id(&self) -> Result<String> {
        let _lease = self.lock()?;
        let path = self.root.join("device.id");
        if path.try_exists()? {
            let s = String::from_utf8(read_bounded(&path, 80)?)
                .map_err(|_| Error::CredentialCorrupt)?;
            if s.len() != 36
                || !s.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')
                || ![8, 13, 18, 23].iter().all(|i| s.as_bytes()[*i] == b'-')
            {
                return Err(Error::CredentialCorrupt);
            }
            return Ok(s);
        }
        let id = crypto::uuid()?;
        atomic_write(&path, id.as_bytes())?;
        Ok(id)
    }
    pub fn quota(&self) -> Result<Quota> {
        let _lease = self.lock()?;
        let mut candidates = Vec::new();
        let mut damaged = false;
        for name in ["quota.dpapi", "quota.backup.dpapi"] {
            let p = self.root.join(name);
            if !p.try_exists()? {
                continue;
            }
            let parsed = (|| -> Result<Quota> {
                let mut plain = self.unprotect(&read_bounded(&p, 262144)?)?;
                let v = strict_json::parse(&plain, 196608);
                plain.zeroize();
                let v = v?;
                if v["version"].as_u64().unwrap_or(0) > 1 {
                    return Err(Error::FutureVersion);
                }
                let q: Quota = serde_json::from_value(v).map_err(|_| Error::CredentialCorrupt)?;
                if q.version != 1
                    || q.day < 0
                    || q.pending.len() > 1024
                    || q.accounts.len() > 1024
                    || q.accounts.values().any(|n| *n > q.total)
                    || q.accounts.keys().any(|s| !crate::config::safe(s, 512))
                {
                    return Err(Error::CredentialCorrupt);
                }
                Ok(q)
            })();
            match parsed {
                Ok(q) => candidates.push(q),
                Err(Error::FutureVersion) => return Err(Error::FutureVersion),
                Err(_) => damaged = true,
            }
        }
        candidates
            .into_iter()
            .max_by_key(|q| q.revision)
            .map(Ok)
            .unwrap_or_else(|| {
                if damaged {
                    Err(Error::CredentialCorrupt)
                } else {
                    Ok(Quota {
                        version: 1,
                        ..Default::default()
                    })
                }
            })
    }
    fn save_quota(&self, q: &mut Quota) -> Result<()> {
        q.revision = q.revision.checked_add(1).ok_or(Error::StorageFailed)?;
        let mut plain = serde_json::to_vec(q).map_err(|_| Error::StorageFailed)?;
        if plain.len() > 196608 {
            return Err(Error::StorageFailed);
        }
        let data = self.protect(&plain);
        plain.zeroize();
        let data = data?;
        // Both copies contain the newest reservation. A fallback never restores yesterday's allowance.
        atomic_write(&self.root.join("quota.backup.dpapi"), &data)?;
        atomic_write(&self.root.join("quota.dpapi"), &data)
    }
    pub fn reserve(&self, day: i64, subject: &str, guest_limit: u32) -> Result<Reservation> {
        let _lease = self.lock()?;
        if day < 0 || subject.len() > 512 {
            return Err(Error::InvalidCommand);
        }
        let mut q = self.quota()?;
        if day > q.day {
            q.day = day;
            q.total = 0;
            q.accounts.clear();
        }
        if subject.is_empty() && q.guest >= guest_limit {
            return Err(Error::WallpaperDownloadQuota);
        }
        if q.pending.len() >= 1024 {
            return Err(Error::StorageFailed);
        }
        q.total = q.total.checked_add(1).ok_or(Error::StorageFailed)?;
        if subject.is_empty() {
            q.guest = q.guest.checked_add(1).ok_or(Error::StorageFailed)?
        } else {
            *q.accounts.entry(subject.into()).or_default() += 1;
        }
        let r = Reservation {
            id: crypto::b64(&crypto::random(18)?),
            day: q.day,
            subject: subject.into(),
        };
        q.pending.insert(r.id.clone(), r.clone());
        self.save_quota(&mut q)?;
        Ok(r)
    }
    pub fn finish(&self, r: &Reservation, refund: bool) -> Result<()> {
        let _lease = self.lock()?;
        let mut q = self.quota()?;
        let stored = q.pending.remove(&r.id).ok_or(Error::ConcurrentChange)?;
        if stored.subject != r.subject || stored.day != r.day {
            return Err(Error::ConcurrentChange);
        }
        if refund {
            if r.subject.is_empty() {
                q.guest = q.guest.saturating_sub(1)
            }
            if q.day == r.day {
                q.total = q.total.saturating_sub(1);
                if let Some(n) = q.accounts.get_mut(&r.subject) {
                    *n = n.saturating_sub(1)
                }
            }
        }
        self.save_quota(&mut q)
    }
    pub fn protect(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        dpapi(bytes, &self.entropy, false)
    }
    pub fn unprotect(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        dpapi(bytes, &self.entropy, true)
    }
}
pub fn read_bounded(path: &Path, cap: usize) -> Result<Vec<u8>> {
    reject_reparse(path)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x00200000).share_mode(1);
    }
    let file = opts.open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > cap as u64 {
        return Err(Error::CredentialCorrupt);
    }
    let mut out = Vec::new();
    file.take(cap as u64 + 1).read_to_end(&mut out)?;
    if out.is_empty() || out.len() > cap {
        return Err(Error::CredentialCorrupt);
    }
    Ok(out)
}
fn reject_reparse(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(Error::StorageFailed);
        }
    }
    if m.file_type().is_symlink() {
        return Err(Error::StorageFailed);
    }
    Ok(())
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.try_exists()? {
        reject_reparse(path)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", crypto::b64(&crypto::random(12)?)));
    let result = (|| -> Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::*;
            let a: Vec<_> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
            let b: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            if unsafe {
                MoveFileExW(
                    a.as_ptr(),
                    b.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            } == 0
            {
                return Err(Error::StorageFailed);
            }
        }
        #[cfg(not(windows))]
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
#[cfg(windows)]
fn dpapi(bytes: &[u8], entropy: &[u8], decrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    if bytes.is_empty() || bytes.len() > 262144 {
        return Err(Error::CredentialCorrupt);
    }
    let source = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as _,
    };
    let ent = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_ptr() as _,
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    unsafe {
        let ok = if decrypt {
            CryptUnprotectData(
                &source,
                std::ptr::null_mut(),
                &ent,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptProtectData(
                &source,
                crypto::wide("HarborDock account44").as_ptr(),
                &ent,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(if decrypt {
                Error::CredentialCorrupt
            } else {
                Error::StorageFailed
            });
        }
        let slice = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let result = slice.to_vec();
        slice.zeroize();
        LocalFree(out.pbData as _);
        Ok(result)
    }
}
#[cfg(not(windows))]
fn dpapi(_: &[u8], _: &[u8], _: bool) -> Result<Vec<u8>> {
    Err(Error::StorageFailed)
}

#[cfg(windows)]
pub struct Lease(isize);
#[cfg(windows)]
impl Lease {
    fn acquire(name: &[u16]) -> Result<Self> {
        use windows_sys::Win32::{Foundation::*, System::Threading::*};
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if h == 0 {
                return Err(Error::StorageFailed);
            }
            let status = WaitForSingleObject(h, 30000);
            if status != WAIT_OBJECT_0 && status != WAIT_ABANDONED {
                CloseHandle(h);
                return Err(Error::ConcurrentChange);
            }
            Ok(Self(h))
        }
    }
}
#[cfg(windows)]
impl Drop for Lease {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Threading::ReleaseMutex(self.0);
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
#[cfg(not(windows))]
pub struct Lease;
#[cfg(not(windows))]
impl Lease {
    fn acquire(_: &[u16]) -> Result<Self> {
        Err(Error::StorageFailed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn own() -> Store {
        let root = crate::test_root::root("unit");
        Store::open(&root).unwrap()
    }
    #[test]
    fn real_dpapi_epoch_logout_and_wrong_directory() {
        let s = own();
        let other = own();
        assert_eq!(login_status(s.root(), 100), "signed-out");
        let epoch = s.begin().unwrap();
        let c = Credentials {
            refresh_token: "account44-owned-qa-refresh".into(),
            subject: "account44-owned-qa-user".into(),
            nonce: "qa-nonce".into(),
            issuer: "https://owned-qa.invalid".into(),
            client_id: "owned-qa".into(),
        };
        s.commit(epoch, &c).unwrap();
        assert_ne!(login_status(s.root(), 100), "signed-in");
        s.record_verified_login(epoch, 200).unwrap();
        assert_eq!(login_status(s.root(), 100), "signed-in");
        assert_eq!(login_status(s.root(), 200), "expired");
        let indicator = fs::read_to_string(s.root.join(LOGIN_INDICATOR)).unwrap();
        assert!(!indicator.contains(&c.subject) && !indicator.contains(&c.refresh_token));
        let bytes = fs::read(s.root.join("session.dpapi")).unwrap();
        assert!(!bytes
            .windows(c.refresh_token.len())
            .any(|w| w == c.refresh_token.as_bytes()));
        assert!(other.unprotect(&bytes).is_err());
        assert_eq!(s.load().unwrap().1.unwrap().subject, c.subject);
        s.clear().unwrap();
        assert_eq!(login_status(s.root(), 100), "signed-out");
        assert_eq!(s.record_verified_login(epoch, 300), Err(Error::ConcurrentChange));
        assert!(s.load().unwrap().1.is_none());
        assert_eq!(s.commit(epoch, &c), Err(Error::ConcurrentChange));
    }
    #[test]
    fn corrupt_credentials_fail_closed_future_preserved() {
        let s = own();
        s.begin().unwrap();
        atomic_write(&s.root.join("session.dpapi"), b"damaged").unwrap();
        assert!(matches!(s.load(), Err(Error::CredentialCorrupt)));
        s.recover_corrupt().unwrap();
        assert!(s.load().unwrap().1.is_none());
        let future = s
            .protect(br#"{"version":99,"epoch":7,"credentials":null}"#)
            .unwrap();
        atomic_write(&s.root.join("session.dpapi"), &future).unwrap();
        assert_eq!(s.clear(), Err(Error::FutureVersion));
        assert_eq!(fs::read(s.root.join("session.dpapi")).unwrap(), future);
    }
    #[test]
    fn quota_redundancy_concurrency_clock_rollback_and_logout() {
        let s = own();
        s.begin().unwrap();
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for _ in 0..8 {
                let s = s.clone();
                jobs.push(scope.spawn(move || s.reserve(10, "", 10).unwrap()));
            }
            for job in jobs {
                let r = job.join().unwrap();
                s.finish(&r, false).unwrap();
            }
        });
        assert_eq!(s.quota().unwrap().guest, 8);
        atomic_write(&s.root.join("quota.dpapi"), b"broken").unwrap();
        assert_eq!(s.quota().unwrap().guest, 8);
        let r = s.reserve(9, "", 10).unwrap();
        s.finish(&r, false).unwrap();
        s.clear().unwrap();
        let r = s.reserve(11, "", 10).unwrap();
        s.finish(&r, false).unwrap();
        assert_eq!(
            s.reserve(12, "", 10).err(),
            Some(Error::WallpaperDownloadQuota)
        );
        assert_eq!(s.quota().unwrap().guest, 10);
        let future = s.protect(br#"{"version":99}"#).unwrap();
        atomic_write(&s.root.join("quota.dpapi"), &future).unwrap();
        assert_eq!(s.quota().err(), Some(Error::FutureVersion));
    }
}
