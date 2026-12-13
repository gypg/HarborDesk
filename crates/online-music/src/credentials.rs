//! Explicit platform-session import. Harbor Account44's store is reused unchanged;
//! the caller selects a new provider-specific root, never an existing application store.
use crate::{error, Code, Error};
use harbor_account_core::{storage::{atomic_write, read_bounded}, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use zeroize::Zeroize;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub version: u32,
    pub provider: String,
    pub subject: String,
    pub expires_at: u64,
    /// QQ musicKey, KuGou token, or NetEase cookie, from an explicitly owned account.
    pub secret: String,
    #[serde(default)]
    pub device: Value,
}
#[cfg(all(test,windows))]
mod tests {
    use super::*;
    fn root(label:&str)->PathBuf {
        let base=std::env::var_os("HARBOR_MEDIA47_TEST_ROOT").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let p=base.join(format!("music50-vault-{label}-{}-{}",std::process::id(),crate::TEMP_ID.fetch_add(1,std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&p).unwrap();p
    }
    fn sample()->Session {Session{version:1,provider:"qq-native".into(),subject:"500050".into(),expires_at:crate::now()+3600,secret:"owned-only-unit-session".into(),device:serde_json::json!({"comm":{"uid":"owned-device"}})}}
    #[test] fn real_dpapi_logout_epoch_expiry_and_device_replacement(){
        let path=root("roundtrip");let v=Vault::open(&path).unwrap();
        assert_eq!(v.replace(0,Some(sample())).unwrap(),1);
        let b=std::fs::read(&v.path).unwrap();assert!(!b.windows(b"owned-only-unit-session".len()).any(|s|s==b"owned-only-unit-session"));
        let (epoch,s)=v.load("qq-native").unwrap();assert_eq!(epoch,1);assert_eq!(s.secret,"owned-only-unit-session");
        assert_eq!(v.load("kugou-native").err().unwrap().code,Code::Unauthorized);
        let mut replacement=sample();replacement.device=serde_json::json!({"comm":{"uid":"replacement-device"}});
        assert_eq!(v.replace(1,Some(replacement)).unwrap(),2);
        assert_eq!(v.load("qq-native").unwrap().1.device["comm"]["uid"],"replacement-device");
        assert_eq!(v.replace(1,Some(sample())).unwrap_err().code,Code::Busy);
        let mut expired=sample();expired.expires_at=crate::now()-1;v.replace(2,Some(expired)).unwrap();
        assert_eq!(v.load("qq-native").err().unwrap().code,Code::Expired);
        assert_eq!(v.clear().unwrap(),4);assert_eq!(v.load("qq-native").err().unwrap().code,Code::Unauthorized);
        assert_eq!(Vault::open(&path).unwrap().epoch().unwrap(),4);
    }
    #[test] fn future_and_corrupt_dpapi_preimages_are_retained(){
        let path=root("future");let v=Vault::open(&path).unwrap();
        for (plain,code) in [(br#"{"version":99,"epoch":7,"session":null}"#.as_slice(),Code::Version),(b"{broken".as_slice(),Code::Contract)] {
            let b=v.store.protect(plain).unwrap();atomic_write(&v.path,&b).unwrap();
            assert_eq!(v.epoch().unwrap_err().code,code);assert_eq!(v.replace(7,Some(sample())).unwrap_err().code,code);
            assert_eq!(v.clear().unwrap_err().code,code);assert_eq!(std::fs::read(&v.path).unwrap(),b);
        }
        let b=b"owned damaged DPAPI";atomic_write(&v.path,b).unwrap();assert_eq!(v.epoch().unwrap_err().code,Code::Contract);assert_eq!(std::fs::read(&v.path).unwrap(),b);
    }
    #[test] fn concurrent_rotation_has_one_winner_and_logout_blocks_stale_commit(){
        let v=Vault::open(&root("race")).unwrap();v.replace(0,Some(sample())).unwrap();
        let barrier=std::sync::Arc::new(std::sync::Barrier::new(3));let mut jobs=Vec::new();
        for _ in 0..2 {let v=v.clone();let b=barrier.clone();jobs.push(std::thread::spawn(move||{b.wait();v.replace(1,Some(sample()))}));}
        barrier.wait();let results=jobs.into_iter().map(|j|j.join().unwrap()).collect::<Vec<_>>();
        assert_eq!(results.iter().filter(|r|r.is_ok()).count(),1);assert_eq!(results.iter().filter_map(|r|r.as_ref().err()).next().unwrap().code,Code::Busy);
        v.clear().unwrap();assert_eq!(v.replace(2,Some(sample())).unwrap_err().code,Code::Busy);
        assert_eq!(v.load("qq-native").err().unwrap().code,Code::Unauthorized);
    }
}
impl Drop for Session {
    fn drop(&mut self) { self.secret.zeroize(); }
}
impl Session {
    pub fn validate(&self) -> Result<(), Error> {
        if self.version != 1 { return Err(error(Code::Version, "session")); }
        if !matches!(self.provider.as_str(), "qq-native" | "kugou-native" | "netease-gateway")
            || self.subject.is_empty() || self.subject.len() > 128
            || self.secret.is_empty() || self.secret.len() > 16384
            || self.secret.chars().any(|c| c.is_control())
            || self.subject.chars().any(|c| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-'))
            || self.expires_at == 0 || serde_json::to_vec(&self.device).map_or(true, |v| v.len()>16384)
        { return Err(error(Code::Contract, "session-fields")); }
        if matches!(self.provider.as_str(), "qq-native" | "kugou-native")
            && !self.subject.bytes().all(|b| b.is_ascii_digit())
        { return Err(error(Code::Contract, "session-subject")); }
        if self.provider == "qq-native" && self.secret.contains([';', ',', '"', '\\']) {
            return Err(error(Code::Contract, "session-cookie"));
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope { version:u32, epoch:u64, session:Option<Session> }
#[derive(Clone)]
pub struct Vault { store:Store, path:PathBuf }
fn storage_error(e:harbor_account_core::Error)->Error {
    use harbor_account_core::Error as A;
    error(match e { A::FutureVersion=>Code::Version,A::ConcurrentChange=>Code::Busy,_=>Code::Io },"platform-vault")
}
impl Vault {
    pub fn open(root:&Path)->Result<Self,Error> {
        let store=Store::open(root).map_err(storage_error)?;
        Ok(Self{path:store.root().join("music-session.dpapi"),store})
    }
    fn read(&self)->Result<Envelope,Error> {
        if !self.path.try_exists().map_err(crate::io)? { return Ok(Envelope{version:1,epoch:0,session:None}); }
        let encrypted=read_bounded(&self.path,65536).map_err(storage_error)?;
        let mut plain=self.store.unprotect(&encrypted).map_err(|_|error(Code::Contract,"session-dpapi"))?;
        let v=harbor_account_core::strict_json::parse(&plain,32768);
        plain.zeroize();
        let v=v.map_err(|_|error(Code::Contract,"session-json"))?;
        if v["version"].as_u64().unwrap_or(0)>1 {return Err(error(Code::Version,"session-envelope"));}
        let v:Envelope=serde_json::from_value(v).map_err(|_|error(Code::Contract,"session-envelope"))?;
        if v.version!=1 {return Err(error(Code::Contract,"session-envelope"));}
        if let Some(s)=&v.session {s.validate()?;}
        Ok(v)
    }
    pub fn load(&self,provider:&str)->Result<(u64,Session),Error> {
        let _lease=self.store.lock().map_err(storage_error)?;
        let e=self.read()?;
        let s=e.session.ok_or(error(Code::Unauthorized,"session-missing"))?;
        if s.provider!=provider {return Err(error(Code::Unauthorized,"session-provider"));}
        if s.expires_at<=crate::now(){return Err(error(Code::Expired,"platform-session"));}
        Ok((e.epoch,s))
    }
    pub fn epoch(&self)->Result<u64,Error> {
        let _lease=self.store.lock().map_err(storage_error)?;Ok(self.read()?.epoch)
    }
    /// Compare-and-replace protects rotation from overwriting a concurrent logout/import.
    pub fn replace(&self,expected:u64,session:Option<Session>)->Result<u64,Error> {
        if let Some(s)=&session {s.validate()?;}
        let _lease=self.store.lock().map_err(storage_error)?;
        let old=self.read()?;
        if old.epoch!=expected {return Err(error(Code::Busy,"session-generation"));}
        let epoch=old.epoch.checked_add(1).ok_or(error(Code::Contract,"session-generation"))?;
        let mut plain=serde_json::to_vec(&Envelope{version:1,epoch,session}).map_err(|_|error(Code::Contract,"session-json"))?;
        let encrypted=self.store.protect(&plain);plain.zeroize();
        atomic_write(&self.path,&encrypted.map_err(storage_error)?).map_err(storage_error)?;
        Ok(epoch)
    }
    pub fn clear(&self)->Result<u64,Error> { self.replace(self.epoch()?,None) }
    /// Import is explicit; future/corrupt stores are retained, never silently replaced.
    pub fn import(&self,file:&Path)->Result<u64,Error> {
        let mut bytes=read_bounded(file,32768).map_err(storage_error)?;
        let parsed=harbor_account_core::strict_json::parse(&bytes,32768);bytes.zeroize();
        let v=parsed.map_err(|_|error(Code::Contract,"import-json"))?;
        if v["version"].as_u64()!=Some(1){return Err(error(Code::Version,"import"));}
        let s:Session=serde_json::from_value(v).map_err(|_|error(Code::Contract,"import-fields"))?;
        self.replace(self.epoch()?,Some(s))
    }
}
