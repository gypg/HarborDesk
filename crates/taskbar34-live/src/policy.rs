//! TSK-01/02: default-off preferences and per-target write-ahead transactions.
//! Old live-autohide-wal-v1.json is never rewritten by this module.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use crate::Identity;
pub type Result<T> = std::result::Result<T,String>;
pub const APPBAR_LAYOUT_SETTLE_MS:u64=400;
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Hide { None, AutoHide, FullyHidden }
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Mode { Classic, Windows11X64, Windows11Arm64 }
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences { pub enabled:bool, pub transparent:bool, pub hide:Hide }
impl Default for Preferences {fn default()->Self{Self{enabled:false,transparent:true,hide:Hide::None}}}
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accent {pub state:u32,pub flags:u32,pub color:u32,pub animation:u32}
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bar {
    pub identity:Identity, pub class:String, pub monitor:i64,
    pub style:u32,pub visible:bool,pub color_key:u32,pub alpha:u8,pub layered_flags:u32,
    pub accent:Option<Accent>,
    /// False means the OS rejected Accent readback (Win32 error 87). Writes
    /// remain tracked, while comparisons continue to cover every other field.
    #[serde(default="accent_readable_default")] pub accent_readable:bool,
    pub owner:u64,
}
fn accent_readable_default()->bool{true}
/// Compare the complete taskbar state. Accent is omitted only when either
/// snapshot explicitly says the OS cannot read it back.
pub fn same_state(a:&Bar,b:&Bar)->bool {
    if a.accent_readable && b.accent_readable {return a==b;}
    let mut left=a.clone();let mut right=b.clone();
    left.accent=None;right.accent=None;left.accent_readable=true;right.accent_readable=true;
    left==right
}
impl Bar {
    pub fn desired(&self,p:&Preferences,token:u64)->Self {
        let mut v=self.clone();v.owner=token;
        if p.hide==Hide::FullyHidden {v.style|=0x80000|0x20;v.alpha=0;v.color_key=0;v.layered_flags=2;v.visible=false;}
        if p.transparent && v.accent.is_some(){v.accent=Some(Accent{state:2,flags:2,color:0,animation:0});}
        v
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Phase { Prepared, Applied, Yielded }
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {pub before:Bar,pub desired:Bar,pub phase:Phase}
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Auto {pub identity:Identity,pub before:u32,pub desired:u32,pub phase:Phase}
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recovery {pub entries:Vec<Entry>,pub auto:Option<Auto>,pub core:bool,pub core_explorer:Option<Identity>}
impl Default for Recovery {fn default()->Self{Self{entries:Vec::new(),auto:None,core:false,core_explorer:None}}}
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {version:u32,protocol:String,revision:u64,preferences:Preferences,recovery:Recovery}
/// Backends compare identity and the complete expected state immediately before
/// each write, verify the result, and report uncertain effects as an error.
pub trait Port {
    fn mode(&mut self)->Result<Mode>;
    fn bars(&mut self,appearance:bool)->Result<Vec<Bar>>;
    fn put(&mut self,before:&Bar,after:&Bar)->Result<()>;
    fn release(&mut self,owned:&Bar)->Result<()>;
    fn auto(&mut self)->Result<(Identity,u32)>;
    fn put_auto(&mut self,id:&Identity,before:u32,after:u32)->Result<()>;
    fn start_core(&mut self)->Result<()>;
    fn stop_core(&mut self,recover:bool)->Result<()>;
    fn core_status(&mut self)->Result<String>;
    /// Let Explorer/DWM settle an AppBar work-area transition before changing
    /// taskbar-window visibility. Controlled QA ports may keep this a no-op.
    fn settle_shell_layout(&mut self)->Result<()>{Ok(())}
}
pub trait Storage {fn load(&self)->Result<Option<Vec<u8>>>;fn replace(&mut self,expected:&Option<Vec<u8>>,next:&[u8])->Result<()>;}
pub struct FileStorage {pub path:PathBuf}
impl FileStorage {pub fn new(root:&Path)->Self{Self{path:root.join("taskbar-policy-v1.json")}}}
impl Storage for FileStorage {
    fn load(&self)->Result<Option<Vec<u8>>>{
        crate::paths::reject_leaf(&self.path).map_err(|e|e.to_string())?;
        match std::fs::read(&self.path){Ok(b) if b.len()<=65536=>Ok(Some(b)),Ok(_)=>Err("policy_oversize".into()),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),Err(e)=>Err(e.to_string())}
    }
    fn replace(&mut self,expected:&Option<Vec<u8>>,next:&[u8])->Result<()>{
        if &self.load()?!=expected{return Err("policy_changed: 拒绝旧快照".into());}
        // Atomic writer pins every path component and rejects reparse points.
        let v:serde_json::Value=serde_json::from_slice(next).map_err(|e|e.to_string())?;
        crate::journal::atomic_json(&self.path,&v).map_err(|e|e.to_string())
    }
}
pub struct Engine<P,S> {pub port:P,store:S,raw:Option<Vec<u8>>,state:Envelope,pub blocked:Option<String>,pub notice:String,live:bool,pub suspended:bool}
impl<P:Port,S:Storage> Engine<P,S> {
    pub fn open(port:P,store:S)->Self {
        let mut blocked=None;
        let raw=match store.load(){Ok(v)=>v,Err(e)=>{blocked=Some(e);None}};
        let empty=Envelope{version:1,protocol:"harbor-desktop49-taskbar".into(),revision:0,preferences:Preferences::default(),recovery:Recovery::default()};
        let state=if let Some(b)=&raw {
            match serde_json::from_slice::<Envelope>(b).map_err(|_|"policy_invalid".to_string()).and_then(|e|{validate(&e)?;Ok(e)}) {
                Ok(e)=>e,Err(e)=>{blocked=Some(e);empty}
            }
        }else{empty};
        Self{port,store,raw,state,blocked,notice:"默认关闭；选择并应用才修改系统".into(),live:false,suspended:false}
    }
    pub fn preferences(&self)->&Preferences{&self.state.preferences}
    pub fn recovery(&self)->&Recovery{&self.state.recovery}
    fn commit(&mut self,p:Preferences,r:Recovery)->Result<()> {
        if let Some(e)=&self.blocked{return Err(e.clone());}
        let next=Envelope{version:1,protocol:self.state.protocol.clone(),revision:self.state.revision.checked_add(1).ok_or("revision_overflow")?,preferences:p,recovery:r};
        validate(&next)?;
        let bytes=serde_json::to_vec_pretty(&next).map_err(|e|e.to_string())?;
        if let Err(error)=self.store.replace(&self.raw,&bytes){self.suspended=true;return Err(error);}
        // Storage may normalize JSON formatting. Keep the actual committed bytes.
        self.raw=self.store.load()?;self.state=next;Ok(())
    }
    pub fn pending(&self)->bool{self.state.recovery!=Recovery::default()}
    pub fn startup(&mut self)->Result<()> {
        if self.blocked.is_some(){return Err(self.blocked.clone().unwrap());}
        if self.preferences().enabled {
            // Saved enabled policy is authorization to recover its own journal.
            self.restore()?;
            let p=self.preferences().clone();self.apply(p)
        }else{Ok(())}
    }
    pub fn apply(&mut self,p:Preferences)->Result<()> {
        if let Some(e)=&self.blocked{return Err(e.clone());}
        let previous_hide=self.preferences().hide;
        let shell_layout_transition=matches!((previous_hide,p.hide),(Hide::AutoHide,Hide::FullyHidden)|(Hide::FullyHidden,Hide::AutoHide));
        self.restore()?;
        if shell_layout_transition{self.port.settle_shell_layout()?;}
        if self.pending(){return Err("recovery_pending".into());}
        self.commit(p.clone(),Recovery::default())?;
        self.suspended=false;
        if !p.enabled {self.live=false;self.notice="已关闭并按所有权条件还原".into();return Ok(());}
        self.live=true;
        self.enroll()
    }
    fn enroll(&mut self)->Result<()> {
        let p=self.preferences().clone();
        if !p.enabled || self.suspended{return Ok(());}
        let mode=self.port.mode()?;
        let classic=mode==Mode::Classic && p.transparent;
        // Always enumerate primary and secondary bars together; a denied bar fails.
        let bars=self.port.bars(classic)?;
        if bars.is_empty() || bars.len()>32{return Err("taskbar_discovery".into());}
        if p.hide==Hide::AutoHide && self.recovery().auto.is_none(){
            let (id,flags)=self.port.auto()?;
            if flags&1==0 {
                let mut r=self.recovery().clone();r.auto=Some(Auto{identity:id.clone(),before:flags,desired:flags|1,phase:Phase::Prepared});self.commit(p.clone(),r)?;
                self.port.put_auto(&id,flags,flags|1)?;
                let mut r=self.recovery().clone();r.auto.as_mut().unwrap().phase=Phase::Applied;self.commit(p.clone(),r)?;
            }
        }
        for b in bars.iter(){
            if self.recovery().entries.iter().any(|e|e.before.identity==b.identity){continue;}
            if p.hide!=Hide::FullyHidden && !classic {continue;}
            if b.owner!=0{return Err("foreign_window_owner".into());}
            let token=(std::process::id() as u64)<<32 | (self.state.revision as u32 as u64).max(1);
            let desired=b.desired(&p,token);
            let mut r=self.recovery().clone();r.entries.push(Entry{before:b.clone(),desired:desired.clone(),phase:Phase::Prepared});self.commit(p.clone(),r)?;
            self.port.put(b,&desired)?;
            let mut r=self.recovery().clone();r.entries.last_mut().unwrap().phase=Phase::Applied;self.commit(p.clone(),r)?;
        }
        if p.transparent && mode!=Mode::Classic && !self.recovery().core {
            let mut r=self.recovery().clone();r.core=true;r.core_explorer=Some(bars[0].identity.clone());self.commit(p.clone(),r)?;
            self.port.start_core()?;
        }
        self.notice=if p.transparent && mode!=Mode::Classic {self.port.core_status()?}else{"已应用，所有任务栏均有独立恢复记录".into()};
        if self.recovery().entries.iter().any(|e|e.before.accent.is_some()&&!e.before.accent_readable){self.notice.push_str("；Accent Getter 返回 87，Setter 接受后视觉效果无法回读确认");}
        Ok(())
    }
    /// External edits yield the whole enabled policy until an explicit apply.
    /// New/replaced HWNDs after Explorer restart are enrolled only after old
    /// identities have been retired, never restored using a reused handle.
    pub fn refresh(&mut self)->Result<()> {
        if !self.live || self.suspended{return Ok(());}
        let appearance=self.port.mode()?==Mode::Classic && self.preferences().transparent;
        let bars=self.port.bars(appearance)?;
        let mut r=self.recovery().clone();let mut external=false;let mut replaced=false;
        r.entries.retain(|e|{
            if let Some(now)=bars.iter().find(|b|b.identity==e.before.identity) {
                let mut planned=e.desired.clone();planned.monitor=now.monitor;
                if !same_state(now,&planned) {external=true;}
                true
            }else{replaced=true;false}
        });
        for e in &mut r.entries {if let Some(now)=bars.iter().find(|b|b.identity==e.before.identity){e.before.monitor=now.monitor;e.desired.monitor=now.monitor;}}
        if let Some(a)=&r.auto {let (id,f)=self.port.auto()?;
            if id!=a.identity {r.auto=None;replaced=true;}else if f!=a.desired {external=true;}}
        if r.core && r.core_explorer.as_ref().is_some_and(|id|!bars.iter().any(|b|&b.identity==id)) {
            // Stop the old core normally before a new one can be launched.
            self.port.stop_core(false)?;r.core=false;r.core_explorer=None;replaced=true;
        }
        if external {
            for e in &mut r.entries {if bars.iter().any(|b|b.identity==e.before.identity && *b!=e.desired){e.phase=Phase::Yielded;}}
            if let Some(a)=&mut r.auto {let (_,f)=self.port.auto()?;if f!=a.desired {a.phase=Phase::Yielded;}}
            self.suspended=true;self.notice="外部改变优先；策略已暂停，需明确重新应用".into();
        }
        if r!=*self.recovery() || external {let mut p=self.preferences().clone();if external{p.enabled=false;}self.commit(p,r)?;}
        if external {return Ok(());}
        if replaced {self.notice="Explorer/任务栏身份已替换，旧身份已退役".into();}
        self.enroll()
    }
    pub fn restore(&mut self)->Result<()> {
        if let Some(e)=&self.blocked{return Err(e.clone());}
        if !self.pending(){return Ok(());}
        let p=self.preferences().clone();let mut errors=Vec::new();
        let appearance=self.recovery().entries.iter().any(|e|e.before.accent.is_some());
        let accent_unreadable=self.recovery().entries.iter().any(|e|e.before.accent.is_some()&&!e.before.accent_readable);
        let (bars,discovered)=match self.port.bars(appearance){Ok(v)=>(v,true),Err(e)=>{errors.push(e);(Vec::new(),false)}};
        let entries=if discovered{self.recovery().entries.clone()}else{Vec::new()};let mut accent_restore_accepted=false;
        for e in entries {
            let mut remove=false;
            if let Some(now)=bars.iter().find(|b|b.identity==e.before.identity) {
                let mut original=e.before.clone();original.monitor=now.monitor;
                let mut planned=e.desired.clone();planned.monitor=now.monitor;
                let matches_planned=same_state(now,&planned);let matches_original=same_state(now,&original);
                let accent_restore=(e.before.accent.is_some()||e.desired.accent.is_some())
                    &&(!now.accent_readable||!e.before.accent_readable||!e.desired.accent_readable)
                    &&e.before.accent!=e.desired.accent;
                if e.phase==Phase::Prepared && !matches_planned && !matches_original && now.owner==e.desired.owner {errors.push("prepared_uncertain_window_state".into());}
                else if e.phase==Phase::Yielded || (!matches_planned && !matches_original) {match self.port.release(&e.desired){Ok(())=>remove=true,Err(err)=>errors.push(err)}self.notice="外部任务栏状态保留，放弃本项恢复".into();}
                else if matches_original && !accent_restore {remove=true;}
                else {match self.port.put(now,&original){Ok(())=>{remove=true;if accent_restore{accent_restore_accepted=true;}},Err(err)=>errors.push(err)}}
            }else{remove=true;}
            if remove {let mut r=self.recovery().clone();r.entries.retain(|x|x.before.identity!=e.before.identity);if let Err(err)=self.commit(p.clone(),r){errors.push(err);break;}}
        }
        if let Some(a)=self.recovery().auto.clone(){
            match self.port.auto(){
                Ok((id,f))=>{let ok=if id!=a.identity || a.phase==Phase::Yielded || f==a.before || f!=a.desired {Ok(())}else{self.port.put_auto(&id,f,a.before)};
                    match ok {Ok(())=>{let mut r=self.recovery().clone();r.auto=None;if let Err(err)=self.commit(p.clone(),r){errors.push(err);}},Err(e)=>errors.push(e)}}
                Err(e)=>errors.push(e),
            }
        }
        // Visibility restoration is attempted even when the transparency child fails.
        if self.recovery().core && discovered {let same=self.recovery().core_explorer.as_ref().is_some_and(|id|bars.iter().any(|b|&b.identity==id));match self.port.stop_core(same){Ok(())=>{let mut r=self.recovery().clone();r.core=false;r.core_explorer=None;if let Err(e)=self.commit(p,r){errors.push(e);}},Err(e)=>errors.push(e)}}
        self.live=false;
        if errors.is_empty(){if accent_restore_accepted{self.notice="恢复流程已完成；Win10 Accent Getter 返回 87，恢复 Setter 已接受但视觉效果无法回读确认".into();}else if accent_unreadable{self.notice="恢复流程已完成；存在 Win10 Accent Getter 返回 87 的记录，视觉效果无法回读确认".into();}Ok(())}else{Err(errors.join("; "))}
    }
    pub fn disable(&mut self)->Result<()>{let mut p=self.preferences().clone();p.enabled=false;self.commit(p, self.recovery().clone())?;self.restore()}
    pub fn close(&mut self)->Result<()>{if self.live {self.restore()}else{Ok(())}}
}
fn validate(e:&Envelope)->Result<()> {
    if e.version!=1 || e.protocol!="harbor-desktop49-taskbar" {return Err("policy_version: 保留未知版本".into());}
    if e.recovery.entries.len()>32 || e.recovery.core!=e.recovery.core_explorer.is_some(){return Err("policy_invalid".into());}
    let mut ids=std::collections::BTreeSet::new();
    for x in &e.recovery.entries {
        let b=&x.before;let d=&x.desired;
        if b.identity!=d.identity || b.class!=d.class || b.monitor!=d.monitor || b.identity.pid==0 || b.identity.created==0 || b.identity.hwnd==0 || b.owner!=0 || d.owner==0 || !ids.insert((b.identity.hwnd,b.identity.pid,b.identity.created))
            || !matches!(b.class.as_str(),"Shell_TrayWnd"|"Shell_SecondaryTrayWnd"|"HarborDesktop49.Primary"|"HarborDesktop49.Secondary")
            || ((b.style^d.style)&!(0x80000|0x20))!=0 || b.desired(&e.preferences,d.owner)!=*d {return Err("policy_invalid_target".into());}
    }
    if let Some(a)=&e.recovery.auto {if a.before&1!=0 || a.desired!=a.before|1 || a.identity.hwnd==0 || a.identity.pid==0 || a.identity.created==0 {return Err("policy_invalid_auto".into());}}
    Ok(())
}
