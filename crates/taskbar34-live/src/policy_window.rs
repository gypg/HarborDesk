//! Native controls consume the saved policy; Win32 calls run on a worker.
use crate::{policy::*,policy_native::WinPort,journal::Lease};
use std::{cell::RefCell,path::{Path,PathBuf},sync::mpsc,time::Duration};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,System::LibraryLoader::GetModuleHandleW,UI::{WindowsAndMessaging::*,Input::KeyboardAndMouse::*,HiDpi::GetDpiForWindow}};
pub const CLASS:&str="HarborDesk.Desktop49.Taskbar";
pub const ENABLE:i32=0x7901;pub const TRANSPARENT:i32=0x7902;pub const HIDE:i32=0x7903;pub const APPLY:i32=0x7904;pub const DISABLE:i32=0x7905;pub const RESTORE:i32=0x7906;pub const STATUS:i32=0x7907;pub const CLOSE:i32=0x7908;pub const LEGACY:i32=0x7909;pub const FRAMEWORKS:i32=0x790a;
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
enum Command {Apply(Preferences),Disable,Restore,Refresh,Frameworks,Close}
struct Update{p:Preferences,text:String,closed:bool,error:Option<String>}
struct Panel{tx:mpsc::Sender<Command>,rx:mpsc::Receiver<Update>,font:HFONT,closing:bool,error:Option<String>,loaded:bool,legacy:bool,payload:PathBuf}
impl Panel {
 unsafe fn layout(&mut self,h:HWND,rebuild:bool){let dpi=GetDpiForWindow(h).max(96) as i32;let scale=|n|n*dpi/96;let mut r:RECT=std::mem::zeroed();GetClientRect(h,&mut r);let w=(r.right-scale(28)).max(50);
  for (id,y,ht) in [(ENABLE,16,28),(TRANSPARENT,54,28),(HIDE,92,30),(APPLY,138,34),(DISABLE,182,34),(RESTORE,226,34),(LEGACY,270,34),(FRAMEWORKS,314,34),(STATUS,362,150),(CLOSE,526,34)] {MoveWindow(GetDlgItem(h,id),scale(14),scale(y),w,scale(ht),1);}
  if rebuild{let f=CreateFontW(-scale(16),0,0,0,400,0,0,0,1,0,0,5,0,wide("Segoe UI").as_ptr());if f!=0{for id in [ENABLE,TRANSPARENT,HIDE,APPLY,DISABLE,RESTORE,STATUS,CLOSE,LEGACY,FRAMEWORKS]{SendMessageW(GetDlgItem(h,id),WM_SETFONT,f as usize,1);}if self.font!=0{DeleteObject(self.font);}self.font=f;}}
 }
 unsafe fn update(&mut self,h:HWND)->bool{while let Ok(u)=self.rx.try_recv(){if !self.loaded{SendMessageW(GetDlgItem(h,ENABLE),BM_SETCHECK,u.p.enabled as usize,0);SendMessageW(GetDlgItem(h,TRANSPARENT),BM_SETCHECK,u.p.transparent as usize,0);SendMessageW(GetDlgItem(h,HIDE),CB_SETCURSEL,match u.p.hide{Hide::None=>0,Hide::AutoHide=>1,Hide::FullyHidden=>2},0);self.loaded=true;}
   SetWindowTextW(GetDlgItem(h,STATUS),wide(&u.text).as_ptr());if u.closed{self.error=u.error;KillTimer(h,1);return true;}
  }false}
}
unsafe extern "system" fn procedure(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT {
 if m==WM_NCCREATE{SetWindowLongPtrW(h,GWLP_USERDATA,(*(l as *const CREATESTRUCTW)).lpCreateParams as isize);}
 if m==WM_NCDESTROY{SetWindowLongPtrW(h,GWLP_USERDATA,0);return DefWindowProcW(h,m,w,l);}
 if m==WM_DESTROY{PostQuitMessage(0);return 0;}
 // Only handled messages access Panel. DefWindowProc may synchronously reenter.
 if !matches!(m,WM_CREATE|WM_COMMAND|WM_TIMER|WM_SIZE|WM_DPICHANGED|WM_CLOSE|WM_SETTINGCHANGE|WM_DISPLAYCHANGE){return DefWindowProcW(h,m,w,l);}
 let ptr=GetWindowLongPtrW(h,GWLP_USERDATA) as *const RefCell<Panel>;if ptr.is_null(){return DefWindowProcW(h,m,w,l);}
 let Ok(mut p)=(&*ptr).try_borrow_mut() else {if m==WM_CLOSE{PostMessageW(h,WM_CLOSE,0,0);}return 0;};
 match m {
  WM_CREATE=>{
   for (id,text,kind) in [(ENABLE,"启用并保存任务栏策略",1),(TRANSPARENT,"透明任务栏（按系统选择 Classic / Win11 核心）",1),(HIDE,"",2),(APPLY,"保存并应用 / 显式切换模式",0),(DISABLE,"停用并按所有权还原",0),(RESTORE,"恢复本策略遗留事务",0),(LEGACY,"原自动隐藏临时预览…",0),(FRAMEWORKS,"安装已校验 Win11 框架依赖…",0),(STATUS,"正在加载偏好；默认不修改系统",3),(CLOSE,"关闭并恢复",0)]{
    let class=if kind==2{"COMBOBOX"}else if kind==3{"STATIC"}else{"BUTTON"};
    let style=WS_CHILD|WS_VISIBLE|if kind==2{WS_TABSTOP|CBS_DROPDOWNLIST as u32}else if kind==1{WS_TABSTOP|BS_AUTOCHECKBOX as u32}else if kind==0{WS_TABSTOP}else{0};
    let child=CreateWindowExW(0,wide(class).as_ptr(),wide(text).as_ptr(),style,0,0,10,if kind==2{200}else{10},h,id as isize,GetModuleHandleW(std::ptr::null()),std::ptr::null());if child==0{return -1;}
    if kind==2{for text in ["保持可见（不改自动隐藏位）","自动隐藏（AppBar事务）","完全隐藏（所有主/副任务栏）"]{SendMessageW(child,CB_ADDSTRING,0,wide(text).as_ptr() as isize);}}
   }p.layout(h,true);SetTimer(h,1,100,None);return 0;
  }
  WM_COMMAND=>{
   let id=(w&0xffff) as i32;let child=GetDlgItem(h,id);
   if l!=child||child==0||IsWindowEnabled(child)==0{return 0;}
   if w>>16!=BN_CLICKED as usize{return 0;}
   match id {
    APPLY=>{let enabled=SendMessageW(GetDlgItem(h,ENABLE),BM_GETCHECK,0,0)==1isize;let transparent=SendMessageW(GetDlgItem(h,TRANSPARENT),BM_GETCHECK,0,0)==1isize;let hide=match SendMessageW(GetDlgItem(h,HIDE),CB_GETCURSEL,0,0){1=>Hide::AutoHide,2=>Hide::FullyHidden,_=>Hide::None};let _=p.tx.send(Command::Apply(Preferences{enabled,transparent,hide}));}
    DISABLE=>{SendMessageW(GetDlgItem(h,ENABLE),BM_SETCHECK,0,0);let _=p.tx.send(Command::Disable);}
    RESTORE=>{let _=p.tx.send(Command::Restore);}
    CLOSE|LEGACY=>{p.legacy=id==LEGACY;PostMessageW(h,WM_CLOSE,0,0);}
    FRAMEWORKS=>{let text=format!("为当前用户安装原版 Microsoft.VCLibs.140.00 与 Microsoft.UI.Xaml.2.8？\r\n载荷：{}\r\n完成后可明确重新应用透明策略。",p.payload.display());if MessageBoxW(h,wide(&text).as_ptr(),wide("安装 Win11 框架依赖").as_ptr(),MB_YESNO|MB_ICONQUESTION)==IDYES{let _=p.tx.send(Command::Frameworks);}}
    _=>()
   }return 0;
  }
  WM_TIMER=>{let close=p.update(h);drop(p);if close{DestroyWindow(h);}return 0;}
  WM_CLOSE=>{if !p.closing{p.closing=true;for id in [APPLY,DISABLE,RESTORE,LEGACY,CLOSE]{EnableWindow(GetDlgItem(h,id),0);}let _=p.tx.send(Command::Close);}return 0;}
  WM_SIZE=>{p.layout(h,false);return 0;}
  WM_DPICHANGED=>{if l!=0{let r=*(l as *const RECT);SetWindowPos(h,0,r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);}p.layout(h,true);return 0;}
  WM_DISPLAYCHANGE|WM_SETTINGCHANGE=>{let _=p.tx.send(Command::Refresh);return 0;}
  _=>()
 }0
}
pub fn run_product()->std::result::Result<(),String>{
 crate::context::require_interactive().map_err(|e|e.to_string())?;
 let root=crate::system::profile_root().map_err(|e|e.to_string())?.join("Policy49");let exe=std::env::current_exe().map_err(|e|e.to_string())?;let payload=exe.parent().ok_or("executable_path")?.join("taskbar-core/2026.1");
 run(&root,&payload,None)
}
pub fn run(root:&Path,payload:&Path,controlled:Option<WinPort>)->std::result::Result<(),String>{
 let injected=controlled.is_some();if !root.is_absolute() || (!injected && !payload.is_absolute()){return Err("profile_payload_absolute".into());}if injected{crate::policy_native::private_desktop()?;}else{crate::context::require_interactive().map_err(|e|e.to_string())?;}
 let root=root.to_path_buf();let payload=payload.to_path_buf();std::fs::create_dir_all(&root).map_err(|e|e.to_string())?;
 let (tx,commands)=mpsc::channel();let (updates,rx)=mpsc::channel();
 let worker_root=root.clone();let worker_payload=payload.clone();
 let worker=std::thread::spawn(move||{
  let result:std::result::Result<(),String>=(||{
   let name=if injected{format!("Local\\HarborDesk.Desktop49.QA.{:016x}",worker_root.to_string_lossy().bytes().fold(0xcbf29ce484222325u64,|h,b|(h^b as u64).wrapping_mul(0x100000001b3)))}else{"Local\\HarborDesk.TaskbarPreview.AutoHide.Owner.v1".into()};
   let mut lease=crate::system::lease_at(&worker_root,&name).map_err(|e|e.to_string())?;lease.enter().map_err(|e|e.to_string())?;
   if !injected {
    // A v1 preview transaction must be handled in the original recovery panel.
    let old=worker_root.parent().ok_or("profile_parent")?.join("live-autohide-wal-v1.json");
    if old.exists(){return Err("旧自动隐藏事务待处理；先使用原临时预览恢复入口".into());}
   }
   let port=controlled.unwrap_or_else(||WinPort::production(worker_payload.clone(),worker_root.clone()));
   let mut e=Engine::open(port,FileStorage::new(&worker_root));
   let mut guardian=None;
   let ensure_guard=|guardian:&mut Option<crate::guardian::Guardian>|->std::result::Result<(),String>{if !injected && guardian.is_none(){*guardian=Some(crate::guardian::Guardian::start(&worker_root,"desktop49-taskbar.exe",Some(&worker_payload))?);}Ok(())};
   let initial=if e.preferences().enabled{ensure_guard(&mut guardian).and_then(|_|e.startup())}else{e.startup()};
   let publish=|e:&Engine<WinPort,FileStorage>,r:std::result::Result<(),String>,closed|{let error=r.err();let text=format!("{}\r\n{}\r\n恢复条目={} 自动隐藏={} 核心={} Win32写入={}\r\n{}",if injected{"私有Desktop受控窗口"}else{"生产Win32后端"},e.notice,e.recovery().entries.len(),e.recovery().auto.is_some(),e.recovery().core,e.port.calls,error.as_deref().unwrap_or(""));let _=updates.send(Update{p:e.preferences().clone(),text,closed,error});};
   if initial.is_err(){e.suspended=true;}
   publish(&e,initial,false);
   loop{
    let command=if e.preferences().enabled&&!e.suspended {match commands.recv_timeout(Duration::from_millis(750)){Ok(c)=>c,Err(mpsc::RecvTimeoutError::Timeout)=>Command::Refresh,Err(_)=>Command::Close}}else{commands.recv().unwrap_or(Command::Close)};
    let closing=matches!(command,Command::Close);
    let r=match command{Command::Apply(p)=>{if p.enabled{ensure_guard(&mut guardian).and_then(|_|e.apply(p))}else{e.apply(p)}},Command::Disable=>e.disable(),Command::Restore=>ensure_guard(&mut guardian).and_then(|_|e.restore()),Command::Refresh=>e.refresh(),Command::Frameworks=>{if injected{Err("受控验证不安装系统框架".into())}else{e.port.mode().and_then(|mode|crate::core_process::install_frameworks(&worker_payload,mode))}},Command::Close=>e.close()};
    if r.is_err(){e.suspended=true;}
    if closing && r.is_err(){if let Some(g)=&mut guardian{g.handoff();}}
    publish(&e,r,closing);if closing{break;}
   }Ok(())
  })();
  if let Err(error)=result {loop{let _=updates.send(Update{p:Preferences::default(),text:error.clone(),closed:false,error:Some(error.clone())});if matches!(commands.recv(),Ok(Command::Close)|Err(_)){let _=updates.send(Update{p:Preferences::default(),text:error.clone(),closed:true,error:Some(error)});break;}}}
 });
 let panel=Box::new(RefCell::new(Panel{tx,rx,font:0,closing:false,error:None,loaded:false,legacy:false,payload}));
 unsafe{
  let instance=GetModuleHandleW(std::ptr::null());let mut wc:WNDCLASSEXW=std::mem::zeroed();wc.cbSize=std::mem::size_of_val(&wc) as u32;wc.hInstance=instance;wc.lpfnWndProc=Some(procedure);let class_name=wide(CLASS);wc.lpszClassName=class_name.as_ptr();wc.hbrBackground=(COLOR_WINDOW+1) as HBRUSH;wc.hCursor=LoadCursorW(0,IDC_ARROW);
  if RegisterClassExW(&wc)==0&&GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return Err("policy_window_class".into());}
  let h=CreateWindowExW(WS_EX_CONTROLPARENT,wide(CLASS).as_ptr(),wide("任务栏策略 · .49").as_ptr(),WS_OVERLAPPEDWINDOW,CW_USEDEFAULT,CW_USEDEFAULT,640,660,0,0,instance,(&*panel as *const RefCell<Panel>).cast());
  if h==0{let _=panel.borrow().tx.send(Command::Close);worker.join().map_err(|_|"worker_panic")?;return Err("policy_window_create".into());}
  ShowWindow(h,SW_SHOWNOACTIVATE);let mut m:MSG=std::mem::zeroed();loop{let n=GetMessageW(&mut m,0,0,0);if n==0{break;}if n<0{PostMessageW(h,WM_CLOSE,0,0);continue;}if m.message==WM_KEYDOWN&&m.wParam==VK_ESCAPE as usize{PostMessageW(h,WM_CLOSE,0,0);continue;}if IsDialogMessageW(h,&m)==0{TranslateMessage(&m);DispatchMessageW(&m);}}
  if panel.borrow().font!=0{DeleteObject(panel.borrow().font);}
 }
 worker.join().map_err(|_|"policy_worker_panic")?;
 if panel.borrow().legacy&&!injected{crate::run_legacy_product()?;}
 let error=panel.borrow_mut().error.take();if let Some(error)=error{Err(error)}else{Ok(())}
}

pub fn recover_guardian(root:&Path,payload_override:Option<&Path>)->std::result::Result<(),String>{
 crate::context::require_interactive().map_err(|e|e.to_string())?;
 let mut lease=crate::system::lease_at(root,"Local\\HarborDesk.TaskbarPreview.AutoHide.Owner.v1").map_err(|e|e.to_string())?;lease.enter().map_err(|e|e.to_string())?;
 let exe=std::env::current_exe().map_err(|e|e.to_string())?;let payload=exe.parent().ok_or("guardian_binary")?.join("taskbar-core/2026.1");
 let mut e=Engine::open(WinPort::production(payload_override.unwrap_or(&payload).to_path_buf(),root.to_path_buf()),FileStorage::new(root));e.restore()
}
