//! Controlled real ListView/Win32 backend, on an explicitly owned never-input desktop.
use crate::{model::*,policy::ProofStore};
use std::{path::Path,time::Duration};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::ClientToScreen,System::{LibraryLoader::GetModuleHandleW,Threading::*,SystemInformation::GetTickCount,StationsAndDesktops::*},UI::{WindowsAndMessaging::*,Controls::*,Input::Ime::ImmDisableIME}};
struct CloseOnDrop(HWND);impl Drop for CloseOnDrop{fn drop(&mut self){unsafe{if IsWindow(self.0)!=0{PostMessageW(self.0,WM_CLOSE,0,0);}}}}
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
pub fn verify_private()->Result<String,String>{unsafe{
 unsafe fn name(h:HDESK)->Result<String,String>{let mut b=[0;256];let mut n=0;if h==0||GetUserObjectInformationW(h,UOI_NAME,b.as_mut_ptr().cast(),512,&mut n)==0{return Err("qa_desktop_name".into());}let end=b.iter().position(|c|*c==0).ok_or("qa_desktop_name")?;Ok(String::from_utf16_lossy(&b[..end]))}
 let own=name(GetThreadDesktop(GetCurrentThreadId()))?;let expected=std::env::var("HARBOR_DESKTOP49_QA_DESKTOP").map_err(|_|"qa_registration")?;
 let suffix=expected.strip_prefix("HarborDesktop49-").ok_or("qa_registration")?;if suffix.len()!=32||!suffix.bytes().all(|c|c.is_ascii_hexdigit())||own!=expected{return Err("qa_registration".into());}
 let input=OpenInputDesktop(0,0,DESKTOP_READOBJECTS);if input==0{return Err("qa_input_desktop".into());}let input_name=name(input);CloseDesktop(input);if input_name?==own{return Err("qa_is_input_desktop".into());}Ok(own)
}}
const FLAGS:&str="HarborDesktop49.IconFlags";const REV:&str="HarborDesktop49.IconRevision";const INPUT:&str="HarborDesktop49.LastInput";
pub struct WindowShell{view:HWND,list:HWND,target:Target}
impl WindowShell {
 unsafe fn new(view:HWND,list:HWND)->Result<Self,String>{
  let desktop=verify_private()?;let mut pid=0;let thread=GetWindowThreadProcessId(view,&mut pid);let process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,0,pid);if process==0||thread==0{return Err("qa_peer_process".into());}
  let mut birth:FILETIME=std::mem::zeroed();let(mut a,mut b,mut c)=(birth,birth,birth);if GetProcessTimes(process,&mut birth,&mut a,&mut b,&mut c)==0{return Err("qa_process_time".into());}
  CloseHandle(process);
  Ok(Self{view,list,target:Target{session:0,desktop,explorer_pid:pid,explorer_started:((birth.dwHighDateTime as u64)<<32)|birth.dwLowDateTime as u64,shell_window:view as u64,view_window:view as u64}})
 }
}
impl ShellPort for WindowShell {
 fn snapshot(&self)->Result<Snapshot,String>{verify_private()?;unsafe{let mut pid=0;if IsWindow(self.view)==0||IsWindow(self.list)==0||GetWindowThreadProcessId(self.view,&mut pid)==0||pid!=self.target.explorer_pid{return Err("qa_window_gone".into());}Ok(Snapshot{target:self.target.clone(),flags:GetPropW(self.view,wide(FLAGS).as_ptr()) as u32,witness:GetPropW(self.view,wide(REV).as_ptr()) as u64})}}
 fn compare_set(&mut self,expected:&Snapshot,hidden:bool)->Result<Snapshot,String>{
  if self.snapshot()?!=*expected{return Err("qa_snapshot_raced".into());}unsafe{
   let r=Record{before:expected.clone(),applied:None,phase:Phase::Prepared};SetPropW(self.view,wide("HarborDesk.Desktop49.IconIntent").as_ptr(),crate::policy::token(&r) as HANDLE);
   let flags=(expected.flags&!NO_ICONS)|if hidden{NO_ICONS}else{0};if SetPropW(self.view,wide(FLAGS).as_ptr(),flags as HANDLE)==0||SetPropW(self.view,wide(REV).as_ptr(),(expected.witness+1) as HANDLE)==0{return Err("qa_property_set".into());}
   ShowWindow(self.list,if hidden{SW_HIDE}else{SW_SHOWNOACTIVATE});
   if (IsWindowVisible(self.list)==0)!=hidden{return Err("qa_ShowWindow_readback".into());}
  }self.snapshot()
 }
 fn recover_intent(&mut self,r:&Record,origin:&Snapshot,prior:Option<u64>)->Result<bool,String>{
  let now=self.snapshot()?;
  if now.target!=r.before.target||origin.target!=now.target{return Ok(false);}
  let owner=unsafe{GetPropW(self.view,wide("HarborDesk.Desktop49.IconIntent").as_ptr()) as u64};
  if now.flags==origin.flags{return Ok(true);}
  if owner!=crate::policy::token(r)&&Some(owner)!=prior{return Ok(false);}
  if (now.flags^r.before.flags)&!NO_ICONS!=0{return Ok(false);}
  self.compare_set(&now,origin.hidden())?;Ok(true)
 }
 fn policy_observation(&self)->Result<(u32,u32,bool),String>{verify_private()?;unsafe{Ok((GetTickCount(),GetPropW(self.view,wide(INPUT).as_ptr()) as u32,false))}}
 fn policy_hit(&self,x:i32,y:i32)->Result<bool,String>{self.snapshot()?;unsafe{crate::policy_input::hit_list(self.list,x,y)}}
}
unsafe extern "system" fn view_proc(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT{
 if m==WM_LBUTTONDOWN {
  // Actual local mouse message routes through the same passive click delivery.
  let mut point=POINT{x:l as u16 as i16 as i32,y:(l as u32>>16) as i16 as i32};ClientToScreen(h,&mut point);
  let target=FindWindowW(wide(crate::window::CLASS).as_ptr(),std::ptr::null());if target!=0{let packed=point.x as u32 as u64|((point.y as u32 as u64)<<32);SendMessageW(target,crate::policy_input::CLICK,w,packed as isize);}return 0;
 }
 DefWindowProcW(h,m,w,l)
}
pub fn run(root:&Path)->Result<(),String>{
 let desktop=verify_private()?;std::fs::create_dir_all(root).map_err(|e|e.to_string())?;
 unsafe{ImmDisableIME(GetCurrentThreadId());let init=INITCOMMONCONTROLSEX{dwSize:std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,dwICC:ICC_LISTVIEW_CLASSES};if InitCommonControlsEx(&init)==0{return Err("qa_common_controls".into());}}
 let (view,list)=unsafe{
  let mut wc:WNDCLASSEXW=std::mem::zeroed();wc.cbSize=std::mem::size_of_val(&wc) as u32;wc.lpfnWndProc=Some(view_proc);wc.hInstance=GetModuleHandleW(std::ptr::null());let class=wide("HarborDesktop49.IconView");wc.lpszClassName=class.as_ptr();RegisterClassExW(&wc);
  let v=CreateWindowExW(0,class.as_ptr(),wide("Controlled desktop icon view").as_ptr(),WS_OVERLAPPEDWINDOW|WS_VISIBLE,20,20,700,380,0,0,wc.hInstance,std::ptr::null());
  let list=CreateWindowExW(0,wide("SysListView32").as_ptr(),wide("").as_ptr(),WS_CHILD|WS_VISIBLE|LVS_ICON,0,0,660,300,v,9001,wc.hInstance,std::ptr::null());if v==0||list==0{return Err("qa_ListView".into());}ShowWindow(v,SW_SHOWNOACTIVATE);ShowWindow(v,SW_SHOWNOACTIVATE);ShowWindow(list,SW_SHOWNOACTIVATE);
  let mut title=wide("Owned item");let mut item:LVITEMW=std::mem::zeroed();item.mask=LVIF_TEXT;item.pszText=title.as_mut_ptr();item.iItem=0;SendMessageW(list,LVM_INSERTITEMW,0,(&item as *const LVITEMW) as isize);
  SendMessageW(list,LVM_SETITEMPOSITION,0,(24u32|(24u32<<16)) as isize);
  SetPropW(v,wide(REV).as_ptr(),1);SetPropW(v,wide(INPUT).as_ptr(),GetTickCount() as HANDLE);(v,list)
 };
 let mut receipts=Vec::new();
 let shell=unsafe{WindowShell::new(view,list)?};let original=shell.snapshot()?;
 let mut session=Session::open(shell,crate::store::FileJournal::open(&root.join("transaction"))?)?;
 session.set_hidden(true)?;if !session.port.snapshot()?.hidden(){return Err("qa_hide".into());}session.close()?;if session.port.snapshot()?.hidden(){return Err("qa_restore".into());}receipts.push("real_GetProp_SetProp_ShowWindow_transaction_restore");
 drop(session);
 // MSAA actual item/blank classification, using the original Lume cross-process-safe API.
 unsafe{
  let mut r:RECT=std::mem::zeroed();r.left=LVIR_BOUNDS as i32;SendMessageW(list,LVM_GETITEMRECT,0,(&mut r as *mut RECT) as isize);
  let mut item=POINT{x:(r.left+r.right)/2,y:(r.top+r.bottom)/2};ClientToScreen(list,&mut item);
  let mut blank=POINT{x:550,y:220};ClientToScreen(list,&mut blank);
  // MSAA is an STA API; its owning thread must be initialized.
  windows::Win32::System::Com::CoInitializeEx(None,windows::Win32::System::Com::COINIT_APARTMENTTHREADED).ok().map_err(|e|e.to_string())?;
  if crate::policy_input::hit_list(list,item.x,item.y)?{return Err(format!("qa_item_classified_blank:{},{},{},{}",r.left,r.top,r.right,r.bottom));}
  if !crate::policy_input::hit_list(list,blank.x,blank.y)?{return Err("qa_blank_classified_item".into());}
  windows::Win32::System::Com::CoUninitialize();
 }
 receipts.push("real_ListView_MSAA_item_vs_blank");

 // Actual process death with the icon view hosted in this surviving process.
 let crash=root.join("parent-crash");std::fs::create_dir_all(&crash).map_err(|e|e.to_string())?;
 crate::store::atomic_write(&crash.join("peer-windows.json"),&serde_json::to_vec(&vec![view,list]).map_err(|e|e.to_string())?)?;
 unsafe{
  let exe=std::env::current_exe().map_err(|e|e.to_string())?;let mut startup:STARTUPINFOW=std::mem::zeroed();startup.cb=std::mem::size_of_val(&startup) as u32;let mut d=wide(&desktop);startup.lpDesktop=d.as_mut_ptr();startup.dwFlags=STARTF_USESHOWWINDOW;startup.wShowWindow=0;
  let mut command=wide(&format!("\"{}\" --qa-parent \"{}\"",exe.display(),crash.display()));let mut pi:PROCESS_INFORMATION=std::mem::zeroed();
  if CreateProcessW(wide(&exe.to_string_lossy()).as_ptr(),command.as_mut_ptr(),std::ptr::null(),std::ptr::null(),0,CREATE_NO_WINDOW,std::ptr::null(),std::ptr::null(),&startup,&mut pi)==0{return Err("qa_icon_parent_create".into());}CloseHandle(pi.hThread);
  let until=std::time::Instant::now()+Duration::from_secs(8);let mut success=false;
  while std::time::Instant::now()<until{
   let mut msg:MSG=std::mem::zeroed();while PeekMessageW(&mut msg,0,0,0,PM_REMOVE)!=0{TranslateMessage(&msg);DispatchMessageW(&msg);}
   let reports:Vec<_>=std::fs::read_dir(&crash).map_err(|e|e.to_string())?.filter_map(|p|p.ok()).filter(|p|p.file_name().to_string_lossy().starts_with("desktop49-guardian-")).collect();
   if !reports.is_empty(){let v:serde_json::Value=serde_json::from_slice(&std::fs::read(reports[0].path()).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;if v["restored"]!=true{return Err(format!("qa_icon_sentinel_failed:{v}"));}success=true;break;}std::thread::sleep(Duration::from_millis(10));
  }
  let mut code=0;GetExitCodeProcess(pi.hProcess,&mut code);CloseHandle(pi.hProcess);if !success||code!=77||IsWindowVisible(list)==0{return Err(format!("qa_icon_crash_restore:{success}:{code}"));}
 }
 receipts.push("cross_process_icon_parent_fault_sentinel_restore");
 for close in [WM_CLOSE,WM_SYSCOMMAND] {
  let profile=root.join(format!("ui-{close}"));std::fs::create_dir_all(&profile).map_err(|e|e.to_string())?;
  let shell=unsafe{WindowShell::new(view,list)?};
  let driver=std::thread::spawn(move||->Result<(),String>{unsafe{
   let end=std::time::Instant::now()+Duration::from_secs(8);let h=loop{let h=FindWindowW(wide(crate::window::CLASS).as_ptr(),std::ptr::null());if h!=0{break h;}if std::time::Instant::now()>end{return Err("qa_icon_ui_timeout".into());}std::thread::sleep(Duration::from_millis(20));};
   let _close=CloseOnDrop(h);std::thread::sleep(Duration::from_millis(250));
   for id in [crate::window::ENABLED,crate::window::AUTO,crate::window::INPUT,crate::window::DOUBLE]{SendMessageW(GetDlgItem(h,id),BM_SETCHECK,1,0);}
   SetWindowTextW(GetDlgItem(h,crate::window::DELAY),wide("3").as_ptr());
   SetPropW(view,wide(INPUT).as_ptr(),GetTickCount() as HANDLE);
   SendMessageW(GetDlgItem(h,crate::window::APPLY),BM_CLICK,0,0);
   // Idle time is controlled, not global input injection.
   SetPropW(view,wide(INPUT).as_ptr(),GetTickCount().wrapping_sub(4000) as HANDLE);SendMessageW(h,WM_TIMER,1,0);
   if GetPropW(view,wide(FLAGS).as_ptr()) as u32&NO_ICONS==0{return Err("qa_idle_hide".into());}
   SetPropW(view,wide(INPUT).as_ptr(),GetTickCount() as HANDLE);SendMessageW(h,WM_TIMER,1,0);
   if GetPropW(view,wide(FLAGS).as_ptr()) as u32&NO_ICONS!=0{return Err("qa_input_restore".into());}
   // Item clicks must reset double-click recognition.
   let mut r:RECT=std::mem::zeroed();r.left=LVIR_BOUNDS as i32;SendMessageW(list,LVM_GETITEMRECT,0,(&mut r as *mut RECT) as isize);
   let x=(r.left+r.right)/2;let y=(r.top+r.bottom)/2;
   let item=(x as u16 as u32|((y as u16 as u32)<<16)) as isize;
   SendMessageW(view,WM_LBUTTONDOWN,1000,item);SendMessageW(view,WM_LBUTTONDOWN,1100,item);std::thread::sleep(Duration::from_millis(80));
   if GetPropW(view,wide(FLAGS).as_ptr()) as u32&NO_ICONS!=0{return Err("qa_item_double_triggered".into());}
   let blank=(550u32|(220u32<<16)) as isize;
   SendMessageW(view,WM_LBUTTONDOWN,2000,blank);SendMessageW(view,WM_LBUTTONDOWN,2100,blank);std::thread::sleep(Duration::from_millis(100));
   if GetPropW(view,wide(FLAGS).as_ptr()) as u32&NO_ICONS==0{return Err("qa_blank_double_not_consumed".into());}
   SetPropW(view,wide(INPUT).as_ptr(),GetTickCount() as HANDLE);SendMessageW(h,WM_TIMER,1,0);
   if GetPropW(view,wide(FLAGS).as_ptr()) as u32&NO_ICONS==0{return Err("qa_manual_hidden_overwritten_by_input".into());}
   if close==WM_SYSCOMMAND{PostMessageW(h,WM_SYSCOMMAND,SC_CLOSE as usize,0);}else{PostMessageW(h,WM_CLOSE,0,0);}Ok(())
  }});
  unsafe{windows::Win32::System::Com::CoInitializeEx(None,windows::Win32::System::Com::COINIT_APARTMENTTHREADED).ok().map_err(|e|e.to_string())?;}
  crate::window::run_controlled(&profile,Box::new(shell))?;driver.join().map_err(|_|"qa_icon_driver")??;
  unsafe{windows::Win32::System::Com::CoUninitialize();if IsWindowVisible(list)==0{return Err("qa_natural_close_restore".into());}}
  receipts.push(if close==WM_CLOSE{"native_policy_buttons_idle_input_item_blank_WM_CLOSE"}else{"native_policy_buttons_idle_input_item_blank_SC_CLOSE"});
 }
 unsafe{DestroyWindow(view);}
 let report=serde_json::json!({"desktop":desktop,"backend":"controlled-Win32-ListView","original":original,"passed":receipts,"actual_explorer_writes":0,"global_input_hooks":0,"field_pending":["actual Explorer IFolderView2","actual passive mouse hook","Explorer restart","full-screen app","sleep/resume"]});
 crate::store::atomic_write(&root.join("native-receipt.json"),&serde_json::to_vec_pretty(&report).map_err(|e|e.to_string())?)?;
 println!("PASS {} controlled icon scenarios",receipts.len());Ok(())
}

fn peer(root:&Path)->Result<WindowShell,String>{
 verify_private()?;let pair:Vec<isize>=serde_json::from_slice(&std::fs::read(root.join("peer-windows.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
 if pair.len()!=2{return Err("qa_peer_windows".into());}unsafe{WindowShell::new(pair[0],pair[1])}
}
pub fn parent(args:&[String])->Result<(),String>{
 verify_private()?;if args.len()!=1{return Err("qa_icon_parent_args".into());}let root=Path::new(&args[0]);
 let _guard=crate::guardian::Guardian::start_mode(root,"desktop-icons-manager.exe",None,"--qa-sentinel")?;
 let journal=crate::store::FileJournal::open(root)?;let mut s=Session::open(peer(root)?,journal)?;s.set_hidden(true)?;
 crate::store::atomic_write(&root.join("parent-ready.json"),br#"{"hidden":true}"#)?;
 std::process::exit(77)
}
pub fn sentinel(args:&[String])->Result<(),String>{verify_private()?;crate::guardian::watch(args,|root|{
 let journal=crate::store::FileJournal::open(root)?;let proof=ProofStore::open(root)?;let mut s=Session::open(peer(root)?,journal)?;
 if proof.record.is_none()||proof.record!=s.record{return Err("qa_icon_proof_mismatch".into());}
 if let Some(r)=s.record.clone().filter(|r|r.phase==Phase::Prepared){if s.port.recover_intent(&r,proof.origin.as_ref().ok_or("qa_icon_origin")?,proof.prior_token)?{s.clear_proven_prepared()?;}else{return Err("qa_icon_prepared_uncertain".into());}}else{s.restore()?;}Ok(())
})}
