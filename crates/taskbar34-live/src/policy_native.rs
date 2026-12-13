//! Production Win32 and controlled private-Desktop adapter share Get/Set/Show.
//! A controlled instance never discovers Explorer or calls SHAppBarMessage.
use crate::{policy::*,core_process::{self,Child},Identity,guarded::AppBar};
use std::path::PathBuf;
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,System::{Threading::*,RemoteDesktop::ProcessIdToSessionId,LibraryLoader::*,StationsAndDesktops::*,SystemInformation::GetTickCount64},UI::WindowsAndMessaging::*};
const OWNER:&str="HarborDesk.Desktop49.Taskbar.Owner";
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
#[repr(C)]struct Attribute {attribute:i32,data:*mut std::ffi::c_void,bytes:usize}
#[repr(C)]#[derive(Default)]struct NativeAccent {state:u32,flags:u32,color:u32,animation:u32}
type Composition=unsafe extern "system" fn(HWND,*mut Attribute)->BOOL;
unsafe fn composition(name:&[u8])->Result<Composition>{let module=GetModuleHandleW(wide("user32.dll").as_ptr());let p=GetProcAddress(module,name.as_ptr()).ok_or("composition_unavailable")?;Ok(std::mem::transmute::<unsafe extern "system" fn()->isize,Composition>(p))}
unsafe fn read_accent(hwnd:HWND)->Result<(Accent,bool)>{let get=composition(b"GetWindowCompositionAttribute\0")?;let mut a=NativeAccent::default();let mut d=Attribute{attribute:19,data:(&mut a as *mut NativeAccent).cast(),bytes:std::mem::size_of_val(&a)};SetLastError(0);if get(hwnd,&mut d)==0{let error=GetLastError();if error==87{return Ok((Accent{state:0,flags:0,color:0,animation:0},false));}return Err(format!("composition_read:{error}"));}Ok((Accent{state:a.state,flags:a.flags,color:a.color,animation:a.animation},true))}
unsafe fn set_accent(hwnd:HWND,a:&Accent)->Result<()>{let set=composition(b"SetWindowCompositionAttribute\0")?;let mut a=NativeAccent{state:a.state,flags:a.flags,color:a.color,animation:a.animation};let mut d=Attribute{attribute:19,data:(&mut a as *mut NativeAccent).cast(),bytes:std::mem::size_of_val(&a)};if set(hwnd,&mut d)==0{Err("composition_write".into())}else{Ok(())}}
pub struct WinPort {controlled:Option<Vec<HWND>>,pub calls:u64,payload:PathBuf,cache:PathBuf,child:Option<Child>,pub qa_mode:Option<Mode>,pub qa_core:bool}
unsafe impl Send for WinPort {}
impl WinPort {
    pub fn production(payload:PathBuf,cache:PathBuf)->Self{Self{controlled:None,calls:0,payload,cache,child:None,qa_mode:None,qa_core:false}}
    /// Requires the exact owned never-input Desktop and same-process windows.
    pub fn controlled(windows:Vec<HWND>,cache:PathBuf)->Result<Self>{
        private_desktop()?;
        if windows.len()<2{return Err("qa_requires_primary_secondary".into());}
        for h in &windows {unsafe{let mut pid=0;GetWindowThreadProcessId(*h,&mut pid);if !class(*h)?.starts_with("HarborDesktop49."){return Err("qa_window_owner".into());}}}
        Ok(Self{controlled:Some(windows),calls:0,payload:PathBuf::new(),cache,child:None,qa_mode:Some(Mode::Windows11X64),qa_core:true})
    }
    pub fn replace_controlled(&mut self,windows:Vec<HWND>)->Result<()>{let new=Self::controlled(windows,self.cache.clone())?;self.controlled=new.controlled;Ok(())}
    fn guard(&self)->Result<()>{if self.controlled.is_some(){private_desktop().map(|_|())}else{crate::context::require_interactive().map_err(|e|e.to_string())}}
    fn handles(&self)->Result<Vec<HWND>> {
        if let Some(v)=&self.controlled{return Ok(v.iter().copied().filter(|h|unsafe{IsWindow(*h)}!=0).collect());}
        struct Found{v:Vec<HWND>,error:bool}let mut found=Found{v:Vec::new(),error:false};
        unsafe extern "system" fn cb(h:HWND,d:LPARAM)->BOOL{let s=&mut*(d as *mut Found);let Ok(c)=class(h)else{return 1;};if c=="Shell_TrayWnd"||c=="Shell_SecondaryTrayWnd"{s.v.push(h);if s.v.len()>32{s.error=true;return 0;}}1}
        unsafe{EnumWindows(Some(cb),(&mut found as *mut Found) as LPARAM);}
        if found.error||found.v.is_empty(){return Err("taskbar_discovery".into());}Ok(found.v)
    }
    unsafe fn observe(&self,h:HWND,appearance:bool)->Result<Bar> {
        let c=class(h)?;let id=identity(h,self.controlled.is_some())?;
        if self.controlled.is_none() && !matches!(c.as_str(),"Shell_TrayWnd"|"Shell_SecondaryTrayWnd"){return Err("taskbar_class".into());}
        let mut reply=0;if SendMessageTimeoutW(h,WM_NULL,0,0,SMTO_ABORTIFHUNG|SMTO_BLOCK,300,&mut reply)==0{return Err("taskbar_hung".into());}
        let style=GetWindowLongPtrW(h,GWL_EXSTYLE) as u32;
        let(mut key,mut alpha,mut flags)=(0,255,0);
        if style&WS_EX_LAYERED!=0 && GetLayeredWindowAttributes(h,&mut key,&mut alpha,&mut flags)==0{return Err("layered_read".into());}
        let (a,accent_readable)=if appearance{let(value,readable)=read_accent(h)?;(Some(value),readable)}else{(None,true)};
        let b=Bar{identity:id.clone(),class:c,monitor:MonitorFromWindow(h,MONITOR_DEFAULTTONEAREST) as i64,style,visible:IsWindowVisible(h)!=0,color_key:key,alpha,layered_flags:flags,accent:a,accent_readable,owner:GetPropW(h,wide(OWNER).as_ptr()) as u64};
        if identity(h,self.controlled.is_some())?!=id{return Err("window_replaced".into());}Ok(b)
    }
    unsafe fn apply_fields(&self,h:HWND,b:&Bar)->Result<()> {
        SetLastError(0);let old=SetWindowLongPtrW(h,GWL_EXSTYLE,b.style as isize);if old==0&&GetLastError()!=0{return Err("style_write".into());}
        if b.style&WS_EX_LAYERED!=0 && SetLayeredWindowAttributes(h,b.color_key,b.alpha,b.layered_flags)==0{return Err("alpha_write".into());}
        if let Some(a)=&b.accent {set_accent(h,a)?;}
        if GetWindowThreadProcessId(h,std::ptr::null_mut())==GetCurrentThreadId(){ShowWindow(h,if b.visible{SW_SHOWNOACTIVATE}else{SW_HIDE});}
        else {ShowWindowAsync(h,if b.visible{SW_SHOWNOACTIVATE}else{SW_HIDE});}
        Ok(())
    }
    pub fn core_pid(&self)->Option<u32>{self.child.as_ref().map(|c|c.pid)}
}
impl Port for WinPort {
    fn mode(&mut self)->Result<Mode>{if let Some(m)=self.qa_mode{return Ok(m);}unsafe{
        #[repr(C)]struct Version{size:u32,major:u32,minor:u32,build:u32,platform:u32,csd:[u16;128]}
        let mut v:Version=std::mem::zeroed();v.size=std::mem::size_of_val(&v) as u32;
        let p=GetProcAddress(GetModuleHandleW(wide("ntdll.dll").as_ptr()),b"RtlGetVersion\0".as_ptr()).ok_or("version_unavailable")?;
        let f:unsafe extern "system" fn(*mut Version)->i32=std::mem::transmute(p);if f(&mut v)!=0||v.major<10{return Err("platform_unsupported".into());}
        if v.build<22000 {return Ok(Mode::Classic);}
        let mut s:windows_sys::Win32::System::SystemInformation::SYSTEM_INFO=std::mem::zeroed();windows_sys::Win32::System::SystemInformation::GetNativeSystemInfo(&mut s);
        match s.Anonymous.Anonymous.wProcessorArchitecture {12=>Ok(Mode::Windows11Arm64),9=>Ok(Mode::Windows11X64),_=>Err("architecture_unsupported".into())}
    }}
    fn bars(&mut self,appearance:bool)->Result<Vec<Bar>>{self.handles()?.into_iter().map(|h|unsafe{self.observe(h,appearance)}).collect()}
    fn put(&mut self,before:&Bar,after:&Bar)->Result<()> {
        self.guard()?;let h=before.identity.hwnd as HWND;
        if before.identity!=after.identity || (before.style^after.style)&!(WS_EX_LAYERED|WS_EX_TRANSPARENT)!=0 {return Err("window_write_scope".into());}
        unsafe{
            if !same_state(&self.observe(h,before.accent.is_some())?,before){return Err("window_state_raced".into());}
            if after.owner!=0 && SetPropW(h,wide(OWNER).as_ptr(),after.owner as HANDLE)==0{return Err("window_owner_mark".into());}
            self.calls+=1;
            let result=self.apply_fields(h,after).and_then(|_|{
                let end=std::time::Instant::now()+std::time::Duration::from_millis(350);
                loop {let mut now=self.observe(h,after.accent.is_some())?;now.owner=after.owner;
                    if same_state(&now,after){return Ok(());}if std::time::Instant::now()>=end{return Err("window_write_unconfirmed".into());}std::thread::sleep(std::time::Duration::from_millis(10));}
            });
            if result.is_err(){
                // Same target and our mark: best-effort rollback; WAL stays durable.
                if identity(h,self.controlled.is_some()).ok().as_ref()==Some(&before.identity) && GetPropW(h,wide(OWNER).as_ptr()) as u64==after.owner {
                    if self.apply_fields(h,before).is_ok(){if before.owner==0{RemovePropW(h,wide(OWNER).as_ptr());}else{SetPropW(h,wide(OWNER).as_ptr(),before.owner as HANDLE);}}
                }
                return result;
            }
            if after.owner==0 {RemovePropW(h,wide(OWNER).as_ptr());}
            if !same_state(&self.observe(h,after.accent.is_some())?,after){return Err("window_final_raced".into());}
        }Ok(())
    }
    fn release(&mut self,owned:&Bar)->Result<()>{
        self.guard()?;unsafe{let h=owned.identity.hwnd as HWND;
            if IsWindow(h)==0{return Ok(());}
            if identity(h,self.controlled.is_some())?!=owned.identity{return Ok(());}
            if GetPropW(h,wide(OWNER).as_ptr()) as u64==owned.owner {
                RemovePropW(h,wide(OWNER).as_ptr());self.calls+=1;
                if GetPropW(h,wide(OWNER).as_ptr()) as u64==owned.owner{return Err("owner_release_failed".into());}
            }
        }Ok(())
    }
    fn auto(&mut self)->Result<(Identity,u32)>{
        if let Some(v)=&self.controlled {let h=*v.first().ok_or("qa_primary_missing")?;unsafe{Ok((identity(h,true)?,GetPropW(h,wide("HarborDesktop49.AutoFlags").as_ptr()) as u32))}}
        else {let mut a=crate::system::NativeAppBar::new();let s=a.snapshot().map_err(|e|e.to_string())?;Ok((s.identity,s.flags))}
    }
    fn put_auto(&mut self,id:&Identity,before:u32,after:u32)->Result<()> {
        self.guard()?;if (before^after)&!1!=0 || self.auto()?!=(id.clone(),before){return Err("auto_state_raced".into());}
        if self.controlled.is_some(){unsafe{if SetPropW(id.hwnd as HWND,wide("HarborDesktop49.AutoFlags").as_ptr(),after as HANDLE)==0{return Err("qa_auto_set".into());}}}
        else {let mut a=crate::system::NativeAppBar::new();a.set_flags(&crate::Snapshot{identity:id.clone(),flags:before},after).map_err(|e|e.to_string())?;}
        self.calls+=1;let end=std::time::Instant::now()+std::time::Duration::from_millis(900);
        loop{if self.auto()?==(id.clone(),after){return Ok(());}if std::time::Instant::now()>=end{return Err("auto_unconfirmed".into());}std::thread::sleep(std::time::Duration::from_millis(30));}
    }
    fn start_core(&mut self)->Result<()> {
        self.guard()?;
        if self.controlled.is_none() && self.child.is_none(){
            struct Found(bool);let mut found=Found(false);
            unsafe extern "system" fn inspect(h:HWND,d:LPARAM)->BOOL{if class(h).is_ok_and(|v|v.eq_ignore_ascii_case("TrayWindow")){(*(d as *mut Found)).0=true;return 0;}1}
            unsafe{EnumWindows(Some(inspect),(&mut found as *mut Found) as isize);}
            if found.0{return Err("foreign_taskbar_core_conflict".into());}
        }
        if let Some(c)=&self.child {return c.ready().and_then(|r|if r{Ok(())}else{Err("core_not_ready".into())});}
        let explorer=self.handles()?.first().copied().ok_or_else(||"primary_missing".to_string()).and_then(|h|unsafe{identity(h,self.controlled.is_some()).map(|id|id.pid)})?;
        let c=if self.qa_core {
            let exe=std::env::current_exe().map_err(|e|e.to_string())?;let status=self.cache.join(format!("qa-core-{}-{}.json",std::process::id(),unsafe{GetTickCount64()}));
            let d=private_desktop()?;let args=format!("--qa-core \"{}\" {}",status.display(),explorer);
            let c=Child::start(&exe,&args,Some(&d),status,explorer,Vec::new())?;c.wait_ready(std::time::Duration::from_secs(5))?;c
        }else{let mode=self.mode()?;core_process::launch(&self.payload,&self.cache,mode,explorer)?};self.child=Some(c);Ok(())
    }
    fn stop_core(&mut self,recover:bool)->Result<()> {
        self.guard()?;
        if self.child.is_none() && recover {self.start_core()?;}
        if let Some(c)=&mut self.child {c.stop(std::time::Duration::from_secs(3))?;}
        self.child=None;Ok(())
    }
    fn core_status(&mut self)->Result<String>{if let Some(c)=&self.child {let r=c.report()?;Ok(format!("core={} ready={} effect={} {}/{} stage={}",r.pid,r.service_ready,r.effect_status,r.applied_taskbars,r.registered_taskbars,r.stage))}else{Err("core_not_started".into())}}
    fn settle_shell_layout(&mut self)->Result<()>{self.guard()?;if self.controlled.is_none(){std::thread::sleep(std::time::Duration::from_millis(APPBAR_LAYOUT_SETTLE_MS));}Ok(())}
}
unsafe fn class(h:HWND)->Result<String>{let mut b=[0;128];let n=GetClassNameW(h,b.as_mut_ptr(),128);if n<=0{return Err("window_gone".into());}Ok(String::from_utf16_lossy(&b[..n as usize]))}
unsafe fn identity(h:HWND,controlled:bool)->Result<Identity>{
    if IsWindow(h)==0{return Err("window_gone".into());}let mut pid=0;GetWindowThreadProcessId(h,&mut pid);
    if controlled {
        let thread=GetWindowThreadProcessId(h,std::ptr::null_mut());let d=GetThreadDesktop(thread);let mut name=[0u16;256];let mut needed=0;
        if GetUserObjectInformationW(d,UOI_NAME,name.as_mut_ptr().cast(),512,&mut needed)==0{return Err("qa_peer_desktop".into());}
        let end=name.iter().position(|v|*v==0).ok_or("qa_peer_desktop")?;if String::from_utf16_lossy(&name[..end])!=private_desktop()?{return Err("qa_peer_desktop".into());}
    }
    let p=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,0,pid);if p==0{return Err("process_identity".into());}
    let result=(||{let mut birth:FILETIME=std::mem::zeroed();let(mut exit,mut kernel,mut user)=(birth,birth,birth);let mut session=0;let mut ours=0;
        if GetProcessTimes(p,&mut birth,&mut exit,&mut kernel,&mut user)==0||ProcessIdToSessionId(pid,&mut session)==0||ProcessIdToSessionId(GetCurrentProcessId(),&mut ours)==0||session!=ours||WaitForSingleObject(p,0)!=WAIT_TIMEOUT{return Err("process_identity".into());}
        if !controlled {let mut name=vec![0;32768];let mut n=name.len() as u32;let mut dir=vec![0;32768];let k=windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW(dir.as_mut_ptr(),dir.len() as u32);if QueryFullProcessImageNameW(p,0,name.as_mut_ptr(),&mut n)==0||k==0||k as usize>=dir.len() || !String::from_utf16_lossy(&name[..n as usize]).eq_ignore_ascii_case(&format!("{}\\explorer.exe",String::from_utf16_lossy(&dir[..k as usize]))){return Err("explorer_identity".into());}}
        Ok(Identity{hwnd:h as u64,pid,created:((birth.dwHighDateTime as u64)<<32)|birth.dwLowDateTime as u64,session})})();CloseHandle(p);result
}
pub fn private_desktop()->Result<String>{unsafe{
    unsafe fn name(h:HDESK)->Result<String>{let mut b=[0;256];let mut needed=0;if h==0||GetUserObjectInformationW(h,UOI_NAME,b.as_mut_ptr().cast(),512,&mut needed)==0{return Err("desktop_name".into());}let n=b.iter().position(|c|*c==0).ok_or("desktop_name")?;Ok(String::from_utf16_lossy(&b[..n]))}
    let current=name(GetThreadDesktop(GetCurrentThreadId()))?;let expected=std::env::var("HARBOR_DESKTOP49_QA_DESKTOP").map_err(|_|"qa_desktop_registration")?;
    let suffix=expected.strip_prefix("HarborDesktop49-").ok_or("qa_desktop_registration")?;if suffix.len()!=32||!suffix.bytes().all(|b|b.is_ascii_hexdigit())||current!=expected{return Err("qa_desktop_registration".into());}
    let input=OpenInputDesktop(0,0,DESKTOP_READOBJECTS);if input==0{return Err("qa_input_desktop".into());}let input_name=name(input);CloseDesktop(input);if input_name?==current{return Err("qa_on_input_desktop".into());}Ok(current)
}}
