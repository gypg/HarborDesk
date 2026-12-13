//! Explicit QA-only controlled windows; no Explorer or system AppBar routing.
use std::{path::Path,time::Duration};
use crate::{policy::*,policy_native::{WinPort,private_desktop},core_process::Child};
use windows_sys::Win32::{Foundation::*,System::{LibraryLoader::GetModuleHandleW,SystemInformation::GetTickCount64},UI::{WindowsAndMessaging::*,Input::Ime::ImmDisableIME}};
struct CloseOnDrop(HWND);impl Drop for CloseOnDrop{fn drop(&mut self){unsafe{if IsWindow(self.0)!=0{PostMessageW(self.0,WM_CLOSE,0,0);}}}}
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
unsafe extern "system" fn basic(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT {if m==WM_CLOSE{DestroyWindow(h);return 0;}DefWindowProcW(h,m,w,l)}
unsafe fn make(class:&str,x:i32)->Result<HWND>{
 let mut wc:WNDCLASSEXW=std::mem::zeroed();wc.cbSize=std::mem::size_of_val(&wc) as u32;wc.lpfnWndProc=Some(basic);wc.hInstance=GetModuleHandleW(std::ptr::null());let name=wide(class);wc.lpszClassName=name.as_ptr();if RegisterClassExW(&wc)==0&&GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return Err("qa_class".into());}
 let h=CreateWindowExW(0,name.as_ptr(),wide(class).as_ptr(),WS_OVERLAPPEDWINDOW|WS_VISIBLE,x,30,480,100,0,0,wc.hInstance,std::ptr::null());if h==0{return Err("qa_window".into());}ShowWindow(h,SW_SHOWNOACTIVATE);ShowWindow(h,SW_SHOWNOACTIVATE);Ok(h)
}
pub fn core_child(args:&[String])->Result<()> {
 private_desktop()?;if args.len()!=2{return Err("qa_core_args".into());}let path=std::path::PathBuf::from(&args[0]);let explorer=args[1].parse::<u32>().map_err(|_|"qa_core_pid")?;
 unsafe{ImmDisableIME(windows_sys::Win32::System::Threading::GetCurrentThreadId());
  unsafe extern "system" fn core(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT{if m==WM_CLOSE{DestroyWindow(h);return 0;}if m==WM_DESTROY{PostQuitMessage(0);return 0;}DefWindowProcW(h,m,w,l)}
  let mut wc:WNDCLASSEXW=std::mem::zeroed();wc.cbSize=std::mem::size_of_val(&wc) as u32;wc.hInstance=GetModuleHandleW(std::ptr::null());wc.lpfnWndProc=Some(core);let name=wide("TrayWindow");wc.lpszClassName=name.as_ptr();RegisterClassExW(&wc);
  let h=CreateWindowExW(0,name.as_ptr(),wide("Owned QA core").as_ptr(),0,0,0,10,10,0,0,wc.hInstance,std::ptr::null());if h==0{return Err("qa_core_window".into());}
  let report=serde_json::json!({"schemaVersion":1,"pid":std::process::id(),"explorerPid":explorer,"serviceReady":true,"registeredTaskbars":2,"backgrounds":2,"appliedTaskbars":2,"effectStatus":"applied","stage":"qa-controlled-service","hresult":0});
  crate::journal::atomic_json(&path,&report).map_err(|e|e.to_string())?;SetTimer(h,1,750,None);
  let mut m:MSG=std::mem::zeroed();while GetMessageW(&mut m,0,0,0)>0 {if m.message==WM_TIMER{crate::journal::atomic_json(&path,&report).map_err(|e|e.to_string())?;}TranslateMessage(&m);DispatchMessageW(&m);}Ok(())
 }
}
pub fn run(root:&Path)->Result<()> {
 let desktop=private_desktop()?;std::fs::create_dir_all(root).map_err(|e|e.to_string())?;
 unsafe{ImmDisableIME(windows_sys::Win32::System::Threading::GetCurrentThreadId());}
 let primary=unsafe{make("HarborDesktop49.Primary",20)?};let secondary=unsafe{make("HarborDesktop49.Secondary",540)?};
 let mut receipts=Vec::new();
 let mut p=WinPort::controlled(vec![primary,secondary],root.to_path_buf())?;
 let original=p.bars(false)?;
 let mut e=Engine::open(p,FileStorage::new(root));
 if e.port.calls!=0 || e.preferences().enabled{return Err("qa_default_off".into());}receipts.push("default_off_zero_writes");
 let prefs=Preferences{enabled:true,transparent:false,hide:Hide::FullyHidden};e.apply(prefs.clone())?;
 let hidden=e.port.bars(false)?;if hidden.iter().any(|b|b.visible||b.alpha!=0||b.style&0x80020!=0x80020){return Err("qa_hidden_readback".into());}receipts.push("primary_secondary_GetSetShow_hidden");
 e.restore()?;if e.port.bars(false)?!=original{return Err("qa_restore_readback".into());}receipts.push("exact_restore_readback");
 e.apply(Preferences{enabled:true,transparent:false,hide:Hide::AutoHide})?;if e.port.auto()?.1&1==0{return Err("qa_auto".into());}
 e.apply(prefs.clone())?;if e.port.auto()?.1&1!=0{return Err("qa_mode_switch".into());}receipts.push("autohide_to_fullyhidden_switch");
 // External real Win32 edit: retain that edit, restore still-owned sibling.
 unsafe{ShowWindow(secondary,SW_SHOWNOACTIVATE);}
 e.refresh()?;if !e.suspended{return Err("qa_external_not_yielded".into());}e.restore()?;
 if unsafe{IsWindowVisible(secondary)}==0||unsafe{IsWindowVisible(primary)}==0{return Err("qa_external_visibility".into());}receipts.push("external_ShowWindow_yield_and_sibling_restore");
 // Repair fixture's external opacity explicitly, not through a stale restore.
 unsafe{SetWindowLongPtrW(secondary,GWL_EXSTYLE,original[1].style as isize);}
 e.apply(prefs.clone())?;
 unsafe{DestroyWindow(primary);}let replacement=unsafe{make("HarborDesktop49.Primary",20)?};e.port.replace_controlled(vec![replacement,secondary])?;e.refresh()?;
 if unsafe{IsWindowVisible(replacement)}!=0{return Err("qa_replacement_not_enrolled".into());}e.restore()?;if unsafe{IsWindowVisible(replacement)}==0{return Err("qa_replacement_restore".into());}receipts.push("replacement_HWND_reenroll_not_stale_restore");
 e.apply(prefs.clone())?;let calls=e.port.calls;let port=e.port; // emulate manager restart while targets survive
 let mut reopened=Engine::open(port,FileStorage::new(root));reopened.startup()?;if reopened.port.calls<=calls{return Err("qa_restart_not_consumed".into());}reopened.disable()?;receipts.push("saved_enabled_restart_restore_apply_disable");
 // Real CreateProcessW + atomic Job membership + ready HWND + normal WM_CLOSE.
 let exe=std::env::current_exe().map_err(|e|e.to_string())?;let status=root.join(format!("child-{}.json",unsafe{GetTickCount64()}));let args=format!("--qa-core \"{}\" {}",status.display(),std::process::id());
 let mut child=Child::start(&exe,&args,Some(&desktop),status,std::process::id(),Vec::new())?;child.wait_ready(Duration::from_secs(5))?;let members=child.job_members()?;crate::journal::new_report(&root.join("core-job-members.json"),&members).map_err(|e|e.to_string())?;if child.job_active()?!=1{let _=child.stop(Duration::from_secs(3));return Err(format!("qa_job_membership:{members:?}"));}child.stop(Duration::from_secs(3))?;if child.job_active()?!=0{return Err("qa_job_not_empty".into());}receipts.push("atomic_Job_ready_WM_CLOSE_exit0_empty");


 // The real Engine consumes a ready/effect report, switches transparency off,
 // restores both windows, and drains the same atomically-owned Job.
 reopened.apply(Preferences{enabled:true,transparent:true,hide:Hide::FullyHidden})?;
 if reopened.port.core_pid().is_none()||!reopened.notice.contains("effect=applied"){return Err("qa_engine_core_status".into());}
 reopened.apply(Preferences{enabled:true,transparent:false,hide:Hide::AutoHide})?;
 if reopened.port.core_pid().is_some()||reopened.port.auto()?.1&1==0||unsafe{IsWindowVisible(replacement)}==0{return Err("qa_core_mode_switch".into());}
 reopened.disable()?;receipts.push("engine_transparency_core_report_switch_stop_restore");
 // Cross-process crash: targets belong to this surviving host. Parent uses the
 // same Win32 port and profile lease; its independent sentinel recovers them.
 let crash=root.join("parent-crash");std::fs::create_dir_all(&crash).map_err(|e|e.to_string())?;
 crate::journal::new_report(&crash.join("peer-windows.json"),&vec![replacement,secondary]).map_err(|e|e.to_string())?;
 unsafe{
  let mut startup:windows_sys::Win32::System::Threading::STARTUPINFOW=std::mem::zeroed();startup.cb=std::mem::size_of_val(&startup) as u32;let mut desk=wide(&desktop);startup.lpDesktop=desk.as_mut_ptr();
  let mut command=wide(&format!("\"{}\" --qa-parent \"{}\"",exe.display(),crash.display()));let mut pi:windows_sys::Win32::System::Threading::PROCESS_INFORMATION=std::mem::zeroed();
  if windows_sys::Win32::System::Threading::CreateProcessW(wide(&exe.to_string_lossy()).as_ptr(),command.as_mut_ptr(),std::ptr::null(),std::ptr::null(),0,0,std::ptr::null(),std::ptr::null(),&startup,&mut pi)==0{return Err("qa_parent_create".into());}
  windows_sys::Win32::Foundation::CloseHandle(pi.hThread);
  let end=std::time::Instant::now()+Duration::from_secs(8);let mut success=false;
  while std::time::Instant::now()<end{
   let mut msg:MSG=std::mem::zeroed();while PeekMessageW(&mut msg,0,0,0,PM_REMOVE)!=0{TranslateMessage(&msg);DispatchMessageW(&msg);}
   let reports:Vec<_>=std::fs::read_dir(&crash).map_err(|e|e.to_string())?.filter_map(|p|p.ok()).filter(|p|p.file_name().to_string_lossy().starts_with("desktop49-guardian-")).collect();
   if !reports.is_empty(){let v:serde_json::Value=serde_json::from_slice(&std::fs::read(reports[0].path()).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;if v["restored"]!=true{return Err(format!("qa_sentinel_failed:{v}"));}success=true;break;}
   std::thread::sleep(Duration::from_millis(10));
  }
  let mut code=0;windows_sys::Win32::System::Threading::GetExitCodeProcess(pi.hProcess,&mut code);windows_sys::Win32::Foundation::CloseHandle(pi.hProcess);
  if !success||code!=77||IsWindowVisible(replacement)==0||IsWindowVisible(secondary)==0{return Err(format!("qa_crash_recovery:{success}:{code}"));}
 }
 receipts.push("cross_process_parent_fault_sentinel_exact_restore");
 // Run actual native policy UI and drive its child BUTTON/COMBOBOX messages.
 for close in [WM_CLOSE,WM_SYSCOMMAND] {
  let ui_root=root.join(format!("ui-{close}"));std::fs::create_dir_all(&ui_root).map_err(|e|e.to_string())?;
  let port=WinPort::controlled(vec![replacement,secondary],ui_root.clone())?;
  let driver=std::thread::spawn(move||->Result<()>{unsafe{
   let end=std::time::Instant::now()+Duration::from_secs(8);let h=loop{let h=FindWindowW(wide(crate::policy_window::CLASS).as_ptr(),std::ptr::null());if h!=0{break h;}if std::time::Instant::now()>end{return Err("qa_ui_timeout".into());}std::thread::sleep(Duration::from_millis(20));};
   let _close=CloseOnDrop(h);std::thread::sleep(Duration::from_millis(350));
   SendMessageW(GetDlgItem(h,crate::policy_window::ENABLE),BM_SETCHECK,1,0);SendMessageW(GetDlgItem(h,crate::policy_window::TRANSPARENT),BM_SETCHECK,0,0);SendMessageW(GetDlgItem(h,crate::policy_window::HIDE),CB_SETCURSEL,2,0);
   SendMessageW(GetDlgItem(h,crate::policy_window::APPLY),BM_CLICK,0,0);
   let until=std::time::Instant::now()+Duration::from_secs(6);
   loop{let mut text=[0u16;1024];GetWindowTextW(GetDlgItem(h,crate::policy_window::STATUS),text.as_mut_ptr(),1024);let text=String::from_utf16_lossy(&text[..text.iter().position(|v|*v==0).unwrap_or(text.len())]);if text.contains("恢复条目=2"){break;}if std::time::Instant::now()>until{return Err(format!("qa_ui_not_applied:{text}"));}std::thread::sleep(Duration::from_millis(40));}
   if close==WM_SYSCOMMAND{PostMessageW(h,WM_SYSCOMMAND,SC_CLOSE as usize,0);}else{PostMessageW(h,WM_CLOSE,0,0);}Ok(())
  }});
  crate::policy_window::run(&ui_root,Path::new(""),Some(port))?;driver.join().map_err(|_|"qa_driver_panic")??;
  if unsafe{IsWindowVisible(replacement)}==0||unsafe{IsWindowVisible(secondary)}==0{return Err("qa_ui_close_restore".into());}
 }
 receipts.push("native_BUTTON_COMBOBOX_apply_WM_CLOSE_SC_CLOSE_restore");
 unsafe{DestroyWindow(replacement);DestroyWindow(secondary);}
 crate::journal::new_report(&root.join("native-receipt.json"),&serde_json::json!({"desktop":desktop,"backend":"controlled-Win32-windows","passed":receipts,"actual_explorer_writes":0,"system_ABM_calls":0,"field_pending":["Windows10 Accent readback/effect","Windows11 x64/ARM64 core effect","real multi-monitor","Explorer restart","sleep/resume","system ABM"]})).map_err(|e|e.to_string())?;
 println!("PASS {} controlled native scenarios",receipts.len());Ok(())
}

fn peer(root:&Path)->Result<WinPort>{
 private_desktop()?;let bytes=std::fs::read(root.join("peer-windows.json")).map_err(|e|e.to_string())?;let windows:Vec<isize>=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;WinPort::controlled(windows,root.to_path_buf())
}
pub fn parent(args:&[String])->Result<()>{
 private_desktop()?;if args.len()!=1{return Err("qa_parent_args".into());}let root=Path::new(&args[0]);
 let _guard=crate::guardian::Guardian::start_mode(root,"desktop49-taskbar.exe",None,"--qa-sentinel")?;
 let _lease=crate::journal::RootLock::acquire(root).map_err(|e|e.to_string())?;
 let mut e=Engine::open(peer(root)?,FileStorage::new(root));e.apply(Preferences{enabled:true,transparent:false,hide:Hide::FullyHidden})?;
 crate::journal::new_report(&root.join("parent-ready.json"),&serde_json::json!({"pid":std::process::id(),"hidden":true})).map_err(|e|e.to_string())?;
 // Deliberate fault: skip destructors. The detached sentinel holds the parent
 // process handle, waits for kernel profile unlock, and performs own recovery.
 std::process::exit(77)
}
pub fn sentinel(args:&[String])->Result<()>{private_desktop()?;crate::guardian::watch(args,|root|{
 let _lease=crate::journal::RootLock::acquire(root).map_err(|e|e.to_string())?;
 let mut e=Engine::open(peer(root)?,FileStorage::new(root));e.restore()
})}
