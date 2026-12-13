//! Lume ICN-01/02 policy. Decisions are separate from confirmed Shell writes.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub enabled: bool,
    pub auto_hide: bool,
    pub delay_seconds: u32,
    pub restore_on_input: bool,
    pub blank_double_click: bool,
    pub manually_hidden: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self { enabled:false, auto_hide:false, delay_seconds:5,
            restore_on_input:true, blank_double_click:false, manually_hidden:false }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<(), String> {
        if !(3..=60).contains(&self.delay_seconds) { Err("自动隐藏延时须为 3–60 秒".into()) } else { Ok(()) }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope { version:u32, revision:u64, preferences:Preferences }
pub struct Store { path:PathBuf, raw:Option<Vec<u8>>, pub value:Preferences, revision:u64, pub blocked:Option<String> }
impl Store {
    pub fn open(root:&Path) -> Self {
        let path=root.join("desktop-icons-policy-v1.json");
        let result=(|| {
            let raw=match std::fs::read(&path) { Ok(v)=>Some(v),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,Err(e)=>return Err(e.to_string()) };
            if path.symlink_metadata().is_ok_and(|m|m.file_type().is_symlink()) { return Err("偏好路径为链接".into()); }
            let (value,revision)=if let Some(bytes)=&raw {
                if bytes.len()>16384 { return Err("偏好过大".into()); }
                let e:Envelope=serde_json::from_slice(bytes).map_err(|_|"偏好损坏或字段未知，保留字节")?;
                if e.version!=1 { return Err("偏好版本未知，保留字节".into()); }
                e.preferences.validate()?;(e.preferences,e.revision)
            } else {(Preferences::default(),0)};
            Ok((raw,value,revision))
        })();
        match result {
            Ok((raw,value,revision))=>Self{path,raw,value,revision,blocked:None},
            Err(e)=>Self{path,raw:None,value:Preferences::default(),revision:0,blocked:Some(e)},
        }
    }
    pub fn save(&mut self, value:Preferences)->Result<(),String> {
        if let Some(e)=&self.blocked { return Err(e.clone()); }
        value.validate()?;
        let disk=match std::fs::read(&self.path) {Ok(v)=>Some(v),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,Err(e)=>return Err(e.to_string())};
        if disk!=self.raw { return Err("偏好被另一快照改变，拒绝旧写入".into()); }
        let revision=self.revision.checked_add(1).ok_or("偏好修订溢出")?;
        let bytes=serde_json::to_vec_pretty(&Envelope{version:1,revision,preferences:value.clone()}).map_err(|e|e.to_string())?;
        crate::store::atomic_write(&self.path,&bytes)?;
        self.raw=Some(bytes);self.revision=revision;self.value=value;Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { Hide, Restore }
#[derive(Default)]
pub struct Policy { pub auto_hidden:bool, hidden_at_input:u32, suspended:bool, clicks:Option<(u64,i32,i32,u32)> }
impl Policy {
    pub fn suspend(&mut self) { self.suspended=true;self.auto_hidden=false;self.clicks=None; }
    pub fn resume(&mut self) { self.suspended=false;self.clicks=None; }
    pub fn tick(&mut self,p:&Preferences,hidden:bool,now:u32,input:u32,fullscreen:bool)->Option<Action> {
        if !p.enabled || self.suspended {return None;}
        if !hidden { self.auto_hidden=false; }
        if hidden && self.auto_hidden && p.restore_on_input && input!=self.hidden_at_input
            && now.wrapping_sub(input)<now.wrapping_sub(self.hidden_at_input) {return Some(Action::Restore);}
        if p.auto_hide && !p.manually_hidden && !hidden && !fullscreen && now.wrapping_sub(input)>=p.delay_seconds*1000 {return Some(Action::Hide);}
        None
    }
    pub fn confirm(&mut self,a:Action,input:u32) {self.auto_hidden=a==Action::Hide;self.hidden_at_input=input;}
    pub fn press(&mut self,p:&Preferences,target:u64,blank:bool,x:i32,y:i32,time:u32,limit:u32,dx:i32,dy:i32)->bool {
        if !p.enabled || !p.blank_double_click || self.suspended || !blank || target==0 {self.clicks=None;return false;}
        let previous=self.clicks.replace((target,x,y,time));
        if previous.is_some_and(|(t,px,py,ms)|t==target && time.wrapping_sub(ms)<=limit && (x as i64-px as i64).abs()<=dx as i64 && (y as i64-py as i64).abs()<=dy as i64) {
            self.clicks=None;return true;
        }
        false
    }
}

#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {version:u32,record:Option<crate::model::Record>,origin:Option<crate::model::Snapshot>,prior_token:Option<u64>}
pub struct ProofStore{path:PathBuf,raw:Option<Vec<u8>>,pub record:Option<crate::model::Record>,pub origin:Option<crate::model::Snapshot>,pub prior_token:Option<u64>}
impl ProofStore {
 pub fn open(root:&Path)->Result<Self,String>{let path=root.join("desktop-icons-policy-ownership-v1.json");let raw=match std::fs::read(&path){Ok(v)=>Some(v),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,Err(e)=>return Err(e.to_string())};
  if path.symlink_metadata().is_ok_and(|m|m.file_type().is_symlink()){return Err("策略所有权路径为链接".into());}
  let (record,origin,prior_token)=if let Some(b)=&raw {if b.len()>16384{return Err("策略所有权过大".into());}let p:Proof=serde_json::from_slice(b).map_err(|_|"策略所有权损坏，保留原字节")?;if p.version!=1{return Err("策略所有权未来版本".into());}
  if let Some(r)=&p.record {let o=p.origin.as_ref().ok_or("策略所有权缺少原状态")?;if o.target!=r.before.target||(o.flags^r.before.flags)&!crate::model::NO_ICONS!=0{return Err("策略所有权目标冲突".into());}}
  else if p.origin.is_some(){return Err("策略所有权空记录冲突".into());}
  (p.record,p.origin,p.prior_token)}else{(None,None,None)};Ok(Self{path,raw,record,origin,prior_token})
 }
 pub fn save(&mut self,record:Option<crate::model::Record>)->Result<(),String>{let disk=match std::fs::read(&self.path){Ok(v)=>Some(v),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,Err(e)=>return Err(e.to_string())};if disk!=self.raw{return Err("策略所有权快照已过期".into());}let origin=if let Some(r)=&record {
   if r.phase==crate::model::Phase::Prepared && self.record.as_ref().is_some_and(|old|old.applied.as_ref()==Some(&r.before)) {self.origin.clone().or_else(||self.record.as_ref().map(|old|old.before.clone()))}
   else if self.record.as_ref().is_some_and(|old|old.before==r.before){self.origin.clone().or_else(||Some(r.before.clone()))}
   else{Some(r.before.clone())}
  }else{None};
  let prior_token=self.record.as_ref().map(token);
  let bytes=serde_json::to_vec_pretty(&Proof{version:1,record:record.clone(),origin:origin.clone(),prior_token}).map_err(|e|e.to_string())?;crate::store::atomic_write(&self.path,&bytes)?;self.raw=Some(bytes);self.record=record;self.origin=origin;self.prior_token=prior_token;Ok(())}
}

/// A v1 WAL byte remains unchanged. The additional policy journal records the
/// same intent BEFORE the v1 replacement, covering a parent crash at any write.
/// A wrong or stale sidecar can only prevent recovery; it never authorizes it.
pub fn token(record:&crate::model::Record)->u64 {
 let s=&record.before;
 let value=s.target.explorer_started^s.target.view_window.rotate_left(17)^s.witness.rotate_left(29)^s.flags as u64;
 (value&0x7fff_ffff_ffff_ffff).max(1)
}
