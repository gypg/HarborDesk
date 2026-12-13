//! Pinned core process containment. Creating the suspended child and assigning
//! its kill-on-close Job is atomic; readiness and effect reports are separate.
use crate::policy::{Result,Mode};
use std::{path::{Path,PathBuf},time::{Duration,Instant},fs::File};
use windows_sys::Win32::{Foundation::*,Security::Cryptography::*,System::{Threading::*,JobObjects::*,SystemInformation::GetTickCount64},UI::WindowsAndMessaging::*};
#[path="payload_hashes.rs"] mod hashes;
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
fn pathwide(p:&Path)->Vec<u16>{use std::os::windows::ffi::OsStrExt;p.as_os_str().encode_wide().chain(Some(0)).collect()}
pub fn digest(bytes:&[u8])->Result<String>{unsafe{
    let mut alg=std::ptr::null_mut();let name=wide("SHA256");
    if BCryptOpenAlgorithmProvider(&mut alg,name.as_ptr(),std::ptr::null(),0)<0{return Err("sha256_open".into());}
    let mut hash=[0u8;32];let ok=BCryptHash(alg,std::ptr::null(),0,bytes.as_ptr(),bytes.len().try_into().map_err(|_|"hash_size")?,hash.as_mut_ptr(),32)>=0;
    BCryptCloseAlgorithmProvider(alg,0);
    if !ok{return Err("sha256_failed".into());}Ok(hash.iter().map(|b|format!("{b:02x}")).collect())
}}
pub fn verify(root:&Path,mode:Mode)->Result<()> {
    if !root.is_absolute(){return Err("payload_path".into());}
    let arch=if mode==Mode::Windows11Arm64 {"arm64/"}else{"x64/"};
    for (name,hash) in hashes::FILES {
        if (name.starts_with("arm64/")||name.starts_with("x64/")) && !name.starts_with(arch){continue;}
        let p=root.join(name);let _dirs=crate::paths::pin_directory(p.parent().ok_or("payload_path")?,false).map_err(|e|e.to_string())?;
        let f=crate::paths::read_regular(&p).map_err(|e|e.to_string())?;
        if f.metadata().map_err(|e|e.to_string())?.len()>32*1024*1024{return Err("payload_size".into());}
        use std::io::Read;let mut bytes=Vec::new();f.take(32*1024*1024+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if digest(&bytes)?!=*hash {return Err(format!("payload_hash:{name}"));}
    }Ok(())
}
#[derive(Debug,serde::Deserialize)]
#[serde(rename_all="camelCase")]
pub struct Report {pub schema_version:u32,pub pid:u32,pub explorer_pid:u32,pub service_ready:bool,pub registered_taskbars:u32,pub backgrounds:u32,pub applied_taskbars:u32,pub effect_status:String,pub stage:String,pub hresult:i32}
pub fn check_report(r:&Report,pid:u32,explorer:u32)->Result<bool>{
    if r.schema_version!=1 || r.pid!=pid || r.explorer_pid!=explorer || r.registered_taskbars>32 || r.backgrounds>r.registered_taskbars || r.applied_taskbars>r.backgrounds || r.stage.len()>96 || !r.stage.bytes().all(|c|c.is_ascii_alphanumeric()||b"_.:-".contains(&c)) {return Err("core_report_identity".into());}
    if r.effect_status=="failed"{return Err(format!("core_failed:{}:{:08x}",r.stage,r.hresult as u32));}
    if !matches!(r.effect_status.as_str(),"inactive"|"initializing"|"pending"|"applied"){return Err("core_report_status".into());}
    Ok(r.service_ready && r.effect_status=="applied" && r.registered_taskbars>0 && r.applied_taskbars==r.registered_taskbars)
}
pub struct Child {process:HANDLE,job:HANDLE,pub pid:u32,pub status:PathBuf,explorer:u32,_pins:Vec<File>,closing:bool}
unsafe impl Send for Child {}
impl Child {
    pub fn start(executable:&Path,args:&str,desktop:Option<&str>,status:PathBuf,explorer:u32,pins:Vec<File>)->Result<Self>{unsafe{
        let job=CreateJobObjectW(std::ptr::null(),std::ptr::null());if job==0{return Err("job_create".into());}
        let mut limits:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=std::mem::zeroed();limits.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(job,JobObjectExtendedLimitInformation,(&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),std::mem::size_of_val(&limits) as u32)==0{CloseHandle(job);return Err("job_limits".into());}
        let mut size=0;InitializeProcThreadAttributeList(std::ptr::null_mut(),1,0,&mut size);
        let mut buffer=vec![0usize;size.div_ceil(std::mem::size_of::<usize>())];let list=buffer.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(list,1,0,&mut size)==0{CloseHandle(job);return Err("job_attributes".into());}
        if UpdateProcThreadAttribute(list,0,PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,(&job as *const HANDLE).cast(),std::mem::size_of::<HANDLE>(),std::ptr::null_mut(),std::ptr::null())==0{DeleteProcThreadAttributeList(list);CloseHandle(job);return Err("job_atomic_assignment".into());}
        let mut startup:STARTUPINFOEXW=std::mem::zeroed();startup.StartupInfo.cb=std::mem::size_of_val(&startup) as u32;startup.StartupInfo.dwFlags=STARTF_USESHOWWINDOW;startup.StartupInfo.wShowWindow=SW_HIDE as u16;startup.lpAttributeList=list;
        let mut desktop_w=desktop.map(wide);if let Some(d)=&mut desktop_w {startup.StartupInfo.lpDesktop=d.as_mut_ptr();}
        let mut created:PROCESS_INFORMATION=std::mem::zeroed();
        let mut command=wide(&format!("\"{}\" {}",executable.display(),args));
        let parent=executable.parent().ok_or("core_path")?;
        let ok=CreateProcessW(pathwide(executable).as_ptr(),command.as_mut_ptr(),std::ptr::null(),std::ptr::null(),0,CREATE_SUSPENDED|CREATE_NO_WINDOW|EXTENDED_STARTUPINFO_PRESENT,std::ptr::null(),pathwide(parent).as_ptr(),&startup.StartupInfo,&mut created);
        DeleteProcThreadAttributeList(list);
        if ok==0 {CloseHandle(job);return Err(format!("core_create:{}",std::io::Error::last_os_error()));}
        let resumed=ResumeThread(created.hThread)!=u32::MAX;CloseHandle(created.hThread);
        if !resumed {CloseHandle(job);CloseHandle(created.hProcess);return Err("core_resume".into());}
        Ok(Self{process:created.hProcess,job,pid:created.dwProcessId,status,explorer,_pins:pins,closing:false})
    }}
    pub fn report(&self)->Result<Report>{
        if self.closing{return Err("core_closing".into());}
        if unsafe{WaitForSingleObject(self.process,0)}!=WAIT_TIMEOUT{return Err("core_exited".into());}
        crate::paths::reject_leaf(&self.status).map_err(|e|e.to_string())?;
        let m=std::fs::metadata(&self.status).map_err(|_|"core_report_pending")?;
        if m.len()>65536 {return Err("core_report_size".into());}
        let age=std::time::SystemTime::now().duration_since(m.modified().map_err(|_|"core_report_time")?).map_err(|_|"core_report_future")?;
        if age>Duration::from_secs(5){return Err("core_report_stale".into());}
        let r:Report=serde_json::from_slice(&std::fs::read(&self.status).map_err(|_|"core_report_read")?).map_err(|_|"core_report_invalid")?;
        check_report(&r,self.pid,self.explorer)?;Ok(r)
    }
    pub fn ready(&self)->Result<bool>{unsafe{
        let hwnd=child_window(self.pid);if hwnd==0{return Ok(false);}
        let r=self.report()?;Ok(r.service_ready)
    }}
    pub fn wait_ready(&self,timeout:Duration)->Result<()>{let end=Instant::now()+timeout;loop{
        match self.ready(){Ok(true)=>return Ok(()),Err(e) if !e.starts_with("core_report_pending") && !e.starts_with("core_report_invalid")=>return Err(e),_=>()}
        if Instant::now()>=end{return Err("core_ready_timeout".into());}std::thread::sleep(Duration::from_millis(40));
    }}
    pub fn stop(&mut self,timeout:Duration)->Result<()>{unsafe{
        if WaitForSingleObject(self.process,0)==WAIT_TIMEOUT {
            self.closing=true;let hwnd=child_window(self.pid);
            if hwnd==0||PostMessageW(hwnd,WM_CLOSE,0,0)==0{return Err("core_close_pending".into());}
            if WaitForSingleObject(self.process,timeout.as_millis().min(u32::MAX as u128) as u32)!=WAIT_OBJECT_0{return Err("core_close_timeout".into());}
        }
        let mut code=1;if GetExitCodeProcess(self.process,&mut code)==0||code!=0{return Err("core_exit_failure".into());}
        let mut accounting:JOBOBJECT_BASIC_ACCOUNTING_INFORMATION=std::mem::zeroed();
        let until=Instant::now()+timeout;
        loop{if QueryInformationJobObject(self.job,JobObjectBasicAccountingInformation,(&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),std::mem::size_of_val(&accounting) as u32,std::ptr::null_mut())==0{return Err("job_query".into());}if accounting.ActiveProcesses==0{break;}if Instant::now()>=until{return Err("job_not_empty".into());}std::thread::sleep(Duration::from_millis(20));}
        Ok(())
    }}
    pub fn job_members(&self)->Result<Vec<String>>{unsafe{
        let mut bytes=vec![0usize;130];
        if QueryInformationJobObject(self.job,JobObjectBasicProcessIdList,bytes.as_mut_ptr().cast(),(bytes.len()*std::mem::size_of::<usize>()) as u32,std::ptr::null_mut())==0{return Err("job_query_list".into());}
        let count=*((bytes.as_ptr() as *const u32).add(1));if count>128{return Err("job_query_list_size".into());}
        let mut out=Vec::new();for i in 0..count as usize {let pid=bytes[i+1] as u32;let h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);let mut name=[0u16;32768];let mut n=name.len() as u32;
            let value=if h!=0&&QueryFullProcessImageNameW(h,0,name.as_mut_ptr(),&mut n)!=0{String::from_utf16_lossy(&name[..n as usize])}else{"unavailable".into()};if h!=0{CloseHandle(h);}out.push(format!("{pid}:{value}"));}
        Ok(out)
    }}
    pub fn job_active(&self)->Result<u32>{unsafe{let mut a:JOBOBJECT_BASIC_ACCOUNTING_INFORMATION=std::mem::zeroed();if QueryInformationJobObject(self.job,JobObjectBasicAccountingInformation,(&mut a as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),std::mem::size_of_val(&a) as u32,std::ptr::null_mut())==0{return Err("job_query".into());}Ok(a.ActiveProcesses)}}
}
impl Drop for Child {fn drop(&mut self){unsafe{CloseHandle(self.job);CloseHandle(self.process);}}}
unsafe fn child_window(pid:u32)->HWND {
    struct Search{pid:u32,hwnd:HWND}let mut s=Search{pid,hwnd:0};
    unsafe extern "system" fn find(h:HWND,d:LPARAM)->BOOL{let s=&mut*(d as *mut Search);let mut p=0;GetWindowThreadProcessId(h,&mut p);let mut b=[0;64];let n=GetClassNameW(h,b.as_mut_ptr(),64);if p==s.pid && n>0 && String::from_utf16_lossy(&b[..n as usize]).eq_ignore_ascii_case("TrayWindow"){s.hwnd=h;return 0;}1}
    EnumWindows(Some(find),(&mut s as *mut Search) as LPARAM);s.hwnd
}
pub fn launch(root:&Path,cache:&Path,mode:Mode,explorer:u32)->Result<Child>{
    verify(root,mode)?;
    let arch=if mode==Mode::Windows11Arm64{"arm64/"}else{"x64/"};
    // The shipped settings live beside the executable in the private verified cache.
    let dest=cache.join(if mode==Mode::Windows11Arm64{"core-arm64"}else{"core-x64"});
    std::fs::create_dir_all(&dest).map_err(|e|e.to_string())?;
    for (name,hash) in hashes::FILES {
        let rel=if let Some(rel)=name.strip_prefix(arch){rel}else if !name.contains('/') {*name}else{continue;};
        let target=dest.join(rel);let parent=target.parent().ok_or("cache_path")?;std::fs::create_dir_all(parent).map_err(|e|e.to_string())?;
        let _guard=crate::paths::pin_directory(parent,false).map_err(|e|e.to_string())?;crate::paths::reject_leaf(&target).map_err(|e|e.to_string())?;
        let bytes=std::fs::read(root.join(name)).map_err(|e|e.to_string())?;if digest(&bytes)?!=*hash{return Err("payload_raced".into());}
        let tmp=target.with_extension(format!("stage-{}",std::process::id()));
        {use std::io::Write;let mut f=std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e|e.to_string())?;f.write_all(&bytes).and_then(|_|f.sync_all()).map_err(|e|e.to_string())?;}
        let a=pathwide(&tmp);let b=pathwide(&target);
        if unsafe{windows_sys::Win32::Storage::FileSystem::MoveFileExW(a.as_ptr(),b.as_ptr(),3)}==0{return Err("payload_stage".into());}
    }
    // Pin the staged files, then verify them against the compiled hashes again.
    let mut pins=Vec::new();use std::os::windows::fs::OpenOptionsExt;
    for (name,hash) in hashes::FILES {
        let rel=if let Some(rel)=name.strip_prefix(arch){rel}else if !name.contains('/') {*name}else{continue;};
        let f=std::fs::OpenOptions::new().read(true).share_mode(1).open(dest.join(rel)).map_err(|e|e.to_string())?;
        if digest(&std::fs::read(dest.join(rel)).map_err(|e|e.to_string())?)?!=*hash{return Err("cache_hash".into());}pins.push(f);
    }
    let status=cache.join(format!("core-status-{}-{}.json",std::process::id(),unsafe{GetTickCount64()}));
    let child=Child::start(&dest.join("LumeTaskbarCore.exe"),&format!("--lume-status-file \"{}\"",status.display()),None,status,explorer,pins)?;
    child.wait_ready(Duration::from_secs(8))?;Ok(child)
}

/// Explicit user-button framework setup. It is never called by constructing a
/// panel or reading preferences; the original signed AppX files are hash pinned.
pub fn install_frameworks(root:&Path,mode:Mode)->Result<()> {
 crate::context::require_interactive().map_err(|e|e.to_string())?;verify(root,mode)?;
 let arch=if mode==Mode::Windows11Arm64{"arm64"}else{"x64"};
 let packages=[root.join(arch).join("frameworks/VCLibs.appx"),root.join(arch).join("frameworks/Microsoft.UI.Xaml.2.8.appx")];
 use std::os::windows::{fs::OpenOptionsExt,process::CommandExt};
 let mut pins=Vec::new();for path in &packages{pins.push(std::fs::OpenOptions::new().read(true).share_mode(1).open(path).map_err(|e|e.to_string())?);}
 let script=format!("$ErrorActionPreference='Stop'; Add-AppxPackage -Path '{}'; Add-AppxPackage -Path '{}'",packages[0].to_string_lossy().replace('\'',"''"),packages[1].to_string_lossy().replace('\'',"''"));
 // Resolve the system executable, never a PATH or profile-provided helper.
 let mut dir=[0u16;32768];let n=unsafe{windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW(dir.as_mut_ptr(),dir.len() as u32)};
 if n==0||n as usize>=dir.len(){return Err("framework_system_path".into());}
 let ps=PathBuf::from(String::from_utf16_lossy(&dir[..n as usize])).join("System32/WindowsPowerShell/v1.0/powershell.exe");
 let output=std::process::Command::new(ps).args(["-NoProfile","-NonInteractive","-Command",&script]).creation_flags(CREATE_NO_WINDOW).output().map_err(|e|e.to_string())?;
 if !output.status.success(){return Err(format!("framework_install:{}:{}",output.status,String::from_utf8_lossy(&output.stderr)));}Ok(())
}
