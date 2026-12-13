//! Detached recovery sentinel. It waits on the exact parent lifetime, never a PID alone.
//! Normal panel close cancels it; parent death releases profile locks before recovery.
use std::{path::Path,time::Duration};
use windows_sys::Win32::{Foundation::*,System::{Threading::*,SystemInformation::GetTickCount64}};
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
fn birth(p:HANDLE)->Result<u64,String>{unsafe{let mut t:FILETIME=std::mem::zeroed();let(mut a,mut b,mut c)=(t,t,t);if GetProcessTimes(p,&mut t,&mut a,&mut b,&mut c)==0{return Err("guardian_parent_time".into());}Ok(((t.dwHighDateTime as u64)<<32)|t.dwLowDateTime as u64)}}
pub struct Guardian{event:HANDLE,process:HANDLE,recover:HANDLE,handoff:bool}
impl Guardian {
 pub fn handoff(&mut self){self.handoff=true;unsafe{SetEvent(self.recover);}}
 pub fn start(root:&Path,filename:&str,extra:Option<&Path>)->Result<Self,String>{Self::start_mode(root,filename,extra,"--guardian")}
 pub fn start_mode(root:&Path,filename:&str,extra:Option<&Path>,mode:&str)->Result<Self,String>{unsafe{
  if !root.is_absolute(){return Err("guardian_profile_absolute".into());}
  let current=std::env::current_exe().map_err(|e|e.to_string())?;
  let executable=if current.file_name().is_some_and(|n|n.to_string_lossy().eq_ignore_ascii_case(filename)){current}else{current.parent().ok_or("guardian_binary")?.join(filename)};
  if !executable.is_file(){return Err(format!("恢复哨兵入口缺失：{}",executable.display()));}
  let pid=GetCurrentProcessId();let created=birth(GetCurrentProcess())?;
  let name=format!("Local\\HarborDesk.Desktop49.Recovery.{pid}.{created}.{}",GetTickCount64());
  let event=CreateEventW(std::ptr::null(),1,0,wide(&name).as_ptr());if event==0{return Err("guardian_event".into());}
  let recover=CreateEventW(std::ptr::null(),1,0,wide(&format!("{name}.recover")).as_ptr());if recover==0{CloseHandle(event);return Err("guardian_recover_event".into());}
  let ready_name=format!("{name}.ready");let ready=CreateEventW(std::ptr::null(),1,0,wide(&ready_name).as_ptr());if ready==0{CloseHandle(event);CloseHandle(recover);return Err("guardian_ready_event".into());}
  let extra=extra.map(|p|format!(" \"{}\"",p.display())).unwrap_or_default();
  let mut command=wide(&(format!("\"{}\" {} \"{}\" {} {} \"{}\"",executable.display(),mode,root.display(),pid,created,name)+&extra));
  let mut startup:STARTUPINFOW=std::mem::zeroed();startup.cb=std::mem::size_of_val(&startup) as u32;startup.dwFlags=STARTF_USESHOWWINDOW;startup.wShowWindow=0;
  let mut pi:PROCESS_INFORMATION=std::mem::zeroed();
  if CreateProcessW(wide(&executable.to_string_lossy()).as_ptr(),command.as_mut_ptr(),std::ptr::null(),std::ptr::null(),0,CREATE_NO_WINDOW,std::ptr::null(),std::ptr::null(),&startup,&mut pi)==0{CloseHandle(event);CloseHandle(ready);CloseHandle(recover);return Err("guardian_create".into());}
  CloseHandle(pi.hThread);let status=WaitForSingleObject(ready,3000);CloseHandle(ready);
  if status!=WAIT_OBJECT_0{SetEvent(event);WaitForSingleObject(pi.hProcess,1000);CloseHandle(event);CloseHandle(pi.hProcess);CloseHandle(recover);return Err("guardian_not_ready".into());}
  Ok(Self{event,process:pi.hProcess,recover,handoff:false})
 }}
}
impl Drop for Guardian{fn drop(&mut self){unsafe{if !self.handoff&&!std::thread::panicking(){SetEvent(self.event);WaitForSingleObject(self.process,2000);}CloseHandle(self.process);CloseHandle(self.event);CloseHandle(self.recover);}}}
pub fn watch(args:&[String],recover:impl Fn(&Path)->Result<(),String>)->Result<(),String>{
 if args.len()<4||args.len()>5{return Err("guardian_args".into());}let root=Path::new(&args[0]);if !root.is_absolute(){return Err("guardian_profile".into());}
 let pid=args[1].parse::<u32>().map_err(|_|"guardian_pid")?;let expected=args[2].parse::<u64>().map_err(|_|"guardian_birth")?;
 if !args[3].starts_with(&format!("Local\\HarborDesk.Desktop49.Recovery.{pid}.{expected}.")){return Err("guardian_registration".into());}
 unsafe{
  let event=OpenEventW(0x00100000,0,wide(&args[3]).as_ptr());if event==0{return Err("guardian_event_missing".into());}
  let recovery=OpenEventW(0x00100000,0,wide(&format!("{}.recover",args[3])).as_ptr());if recovery==0{CloseHandle(event);return Err("guardian_recovery_missing".into());}
  let parent=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,0,pid);
  // The event is already created by the parent. If the parent died before we
  // opened it, the registered startup still authorizes only journal recovery.
  if parent!=0 && birth(parent)?!=expected{CloseHandle(parent);CloseHandle(event);return Err("guardian_parent_reused".into());}
  let ready=OpenEventW(EVENT_MODIFY_STATE,0,wide(&format!("{}.ready",args[3])).as_ptr());if ready==0{if parent!=0{CloseHandle(parent);}CloseHandle(event);return Err("guardian_ready_missing".into());}SetEvent(ready);CloseHandle(ready);
  let died=if parent==0{true}else{let handles=[event,parent,recovery];let result=WaitForMultipleObjects(3,handles.as_ptr(),0,INFINITE);CloseHandle(parent);match result{WAIT_OBJECT_0=>false,r if r==WAIT_OBJECT_0+1||r==WAIT_OBJECT_0+2=>true,_=>{CloseHandle(event);return Err("guardian_wait".into());}}};
  CloseHandle(event);CloseHandle(recovery);if !died{return Ok(());}
 }
 // Profile ownership is released by the kernel. Retry only a short lock-release
 // interval; future/corrupt/foreign data is never replaced by this callback.
 let end=std::time::Instant::now()+Duration::from_secs(3);let result=loop{let r=recover_once(root,&recover);match &r{Err(e) if (e.contains("busy")||e.contains("持有"))&&std::time::Instant::now()<end=>std::thread::sleep(Duration::from_millis(50)),_=>break r}};
 let receipt=serde_json::json!({"parent_pid":pid,"parent_created":expected,"parent_died":true,"restored":result.is_ok(),"error":result.as_ref().err()});
 let path=root.join(format!("desktop49-guardian-{}-{}.json",std::process::id(),expected));
 let _=std::fs::write(path,serde_json::to_vec_pretty(&receipt).map_err(|e|e.to_string())?);result
}
fn recover_once(root:&Path,recover:&impl Fn(&Path)->Result<(),String>)->Result<(),String>{recover(root)}
