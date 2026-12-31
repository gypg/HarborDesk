//! Production Dock/child bridge. One ticket binds Child, PID, launch token and identities.
use harbor_settings_panel::{host::{self, Endpoint, Frame, Operation, Reply, Request, Window, PROTOCOL}, Component, Profile};
use harbor_widget_style::{runtime::Identity, native::{self, runtime}};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, ffi::OsString, fs, io, net::{TcpListener,TcpStream}, path::{Path,PathBuf}, process::{Child,Command}, sync::{Arc,Mutex,OnceLock,atomic::{AtomicBool,Ordering}}, thread, time::{Duration,Instant}};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

const BOUND:Duration=Duration::from_secs(10);
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
pub struct Spec { pub component:String, pub target:String, pub restore:bool }
impl Spec {
    pub fn new(component:&str,target:&str)->Self {Self{component:component.into(),target:target.into(),restore:false}}
    pub fn identity(&self,local:&Path)->Result<Identity,String> {
        let c=match self.component.as_str(){
            "clock"=>Component::Clock,"pomodoro"=>Component::Pomodoro,"todo"=>Component::TodoAll,
            "todo-today"=>Component::TodoToday,"todo-date"=>Component::TodoDate,"almanac"=>Component::Almanac,
            "almanac-date"=>Component::AlmanacDate,"recurring"=>Component::TaskSeries,"moments"=>Component::Moments,
            "subtasks"=>Component::Subtasks,_=>return Err("不支持的统一组件启动类型".into())};
        Profile::new(local)?.style_identity(c,&self.target)?.ok_or("此组件使用原有样式宿主".into())
    }
}
#[derive(Serialize,Deserialize)]
struct Hello { protocol:u32,pid:u32,parent_pid:u32,token:String }
#[derive(Serialize,Deserialize)]
struct Launch { endpoint:Endpoint, spec:Spec, local:PathBuf }
#[derive(Serialize,Deserialize)]
struct ChildRequest { protocol:u32,token:String,identity:Option<Identity>,operation:Operation }
#[derive(Serialize,Deserialize)]
struct ChildReply { protocol:u32,pid:u32,token:String,frames:Vec<Frame>,error:Option<String> }

struct Ticket { child:Child, stream:TcpStream, token:String, spec:Spec, local:PathBuf }
impl Drop for Ticket {
    fn drop(&mut self) {
        let _=self.stream.shutdown(std::net::Shutdown::Both);
        let until=Instant::now()+BOUND;
        while self.child.try_wait().ok().flatten().is_none() && Instant::now()<until {thread::sleep(Duration::from_millis(5));}
    }
}
pub(crate) fn parent_pid(pid:u32)->Result<u32,String>{
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    unsafe{
        let handle=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);
        if handle==INVALID_HANDLE_VALUE{return Err(io::Error::last_os_error().to_string())}
        let mut row:PROCESSENTRY32W=std::mem::zeroed();row.dwSize=std::mem::size_of_val(&row) as u32;
        let mut more=Process32FirstW(handle,&mut row);let mut found=None;
        while more!=0{if row.th32ProcessID==pid{found=Some(row.th32ParentProcessID);break}more=Process32NextW(handle,&mut row)}
        CloseHandle(handle);found.ok_or("Child进程树中没有此PID".into())
    }
}
impl Ticket {
    fn alive(&mut self)->Result<bool,String>{self.child.try_wait().map(|x|x.is_none()).map_err(|e|e.to_string())}
    fn accepts(&self,identity:&Identity)->Result<bool,String>{
        let primary=self.spec.identity(&self.local)?;
        if identity==&primary{return Ok(true)}
        if self.spec.component!="clock" || identity.kind()!=harbor_widget_style::Kind::Clock || identity.key()!="primary" {return Ok(false)}
        // Dynamic clock instances are exactly the current registry's 16 slots/generations.
        let root=harbor_app_preferences::resolve_data_root(&self.local).join("Clock");
        let bytes=fs::read(root.join("clock-instances-v1.json")).map_err(|e|e.to_string())?;
        let registry:harbor_clock_widget::instances::Registry=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
        if registry.version!=1 || registry.slots[0].generation!=0{return Err("时钟实例目录无效".into())}
        Ok((1..16).any(|i|registry.slots[i].generation>0 && registry.slots[i].life!=harbor_clock_widget::instances::Life::Closed && registry.directory(&root,i)==identity.directory()))
    }
    fn exchange(&mut self,identity:Option<&Identity>,operation:Operation)->Result<Vec<Frame>,String>{
        if !self.alive()? {return Err("组件子进程已自然退出".into())}
        let retired_ok=matches!(operation,Operation::Snapshot|Operation::Shutdown)
            || matches!(operation,Operation::Reload) && identity.is_some_and(|id|id.open().is_ok_and(|s|!s.preferences().enabled));
        let received=(||{
            host::write_packet(&mut self.stream,&ChildRequest{protocol:PROTOCOL,token:self.token.clone(),identity:identity.cloned(),operation})?;
            host::read_packet::<ChildReply>(&mut self.stream)
        })();
        let reply=match received {Ok(r)=>r,Err(error)=>{
            // A disabled last HWND can end the production loop between the
            // parent's liveness check and Snapshot. Accept only a real exit 0.
            if retired_ok {let until=Instant::now()+Duration::from_millis(250);loop{
                if let Some(status)=self.child.try_wait().map_err(|e|e.to_string())?{if status.success(){return Ok(Vec::new())}return Err(format!("组件自然退出失败：{status}"))}
                if Instant::now()>=until{break}thread::sleep(Duration::from_millis(5));
            }}
            return Err(format!("Child {} {}应答：{error}",self.child.id(),self.spec.component))
        }};
        if reply.protocol!=PROTOCOL || reply.pid!=self.child.id() || reply.token!=self.token{return Err("组件Child/PID/token回复不符".into())}
        if let Some(error)=reply.error{return Err(error)}
        for frame in &reply.frames {self.validate(frame)?;}
        Ok(reply.frames)
    }
    fn validate(&self,f:&Frame)->Result<(),String>{
        Identity::new(f.monitor.identity.directory(),f.monitor.identity.kind(),f.monitor.identity.key())?;
        if f.pid!=self.child.id() || f.token!=self.token || !self.accepts(&f.monitor.identity)? {return Err("组件Child/token/Identity不符".into())}
        let mut pid=0;unsafe{GetWindowThreadProcessId(f.hwnd,&mut pid);}
        if pid!=f.pid || unsafe{IsWindow(f.hwnd)}==0{return Err("组件HWND所属PID不符或已经退休".into())}
        if f.monitor.applied.kind!=f.monitor.identity.kind(){return Err("组件monitor类型不符".into())}
        Ok(())
    }
}
struct Bridge { tickets:Arc<Mutex<HashMap<String,Ticket>>>, _owner:std::fs::File }
static BRIDGE:OnceLock<Result<Bridge,String>>=OnceLock::new();
fn local()->Result<PathBuf,String>{harbor_app_preferences::local_app_data_from_env().ok_or("LOCALAPPDATA必须为绝对路径".into())}
fn random_token()->Result<String,String>{
    #[link(name="advapi32")] extern "system"{fn SystemFunction036(buffer:*mut u8,length:u32)->u8;}
    let mut bytes=[0u8;32];if unsafe{SystemFunction036(bytes.as_mut_ptr(),32)}==0{return Err("生成组件launch token失败".into())}
    Ok(bytes.iter().map(|b|format!("{b:02x}")).collect())
}
fn bounded(stream:&TcpStream)->Result<(),String>{stream.set_nonblocking(false).and_then(|()|stream.set_read_timeout(Some(BOUND))).and_then(|()|stream.set_write_timeout(Some(BOUND))).map_err(|e|e.to_string())}
fn bridge()->Result<&'static Bridge,String>{BRIDGE.get_or_init(start).as_ref().map_err(Clone::clone)}
fn start()->Result<Bridge,String>{
    use std::os::windows::fs::OpenOptionsExt;
    let local=local()?;let path=host::endpoint_path(&local);fs::create_dir_all(path.parent().unwrap()).map_err(|e|e.to_string())?;
    let owner=fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).share_mode(0).open(path.with_extension("lock")).map_err(|e|format!("Dock监控宿主已存在或不可用：{e}"))?;
    let listener=TcpListener::bind((std::net::Ipv4Addr::LOCALHOST,0)).map_err(|e|e.to_string())?;
    let endpoint=Endpoint{protocol:PROTOCOL,address:listener.local_addr().map_err(|e|e.to_string())?,token:random_token()?,pid:std::process::id()};
    let bytes=serde_json::to_vec_pretty(&endpoint).map_err(|e|e.to_string())?;
    let tmp=path.with_extension(format!("{}-tmp",std::process::id()));fs::write(&tmp,&bytes).map_err(|e|e.to_string())?;
    // std rename cannot overwrite on every Windows version; MoveFileEx is atomic.
    #[link(name="kernel32")] extern "system"{fn MoveFileExW(a:*const u16,b:*const u16,flags:u32)->i32;}
    use std::os::windows::ffi::OsStrExt;
    let a:Vec<_>=tmp.as_os_str().encode_wide().chain([0]).collect();let b:Vec<_>=path.as_os_str().encode_wide().chain([0]).collect();
    if unsafe{MoveFileExW(a.as_ptr(),b.as_ptr(),1|8)}==0{return Err(io::Error::last_os_error().to_string())}
    let tickets=Arc::new(Mutex::new(HashMap::<String,Ticket>::new()));let registry=tickets.clone();let server_endpoint=endpoint.clone();
    thread::spawn(move||{
        for connection in listener.incoming(){
            let Ok(mut stream)=connection else{break};let registry=registry.clone();let endpoint=server_endpoint.clone();
            thread::spawn(move||{
                let result=(||{
                    bounded(&stream)?;let req:Request=host::read_packet(&mut stream)?;
                    if req.protocol!=PROTOCOL || req.token!=endpoint.token{return Err("Dock监控请求token不符".to_owned())}
                    Identity::new(req.identity.directory(),req.identity.kind(),req.identity.key())?;
                    let mut tickets=registry.lock().map_err(|e|e.to_string())?;
                    tickets.retain(|_,t|t.alive().unwrap_or(false));
                    for ticket in tickets.values_mut(){
                        if ticket.accepts(&req.identity)? {
                            let frames=ticket.exchange(Some(&req.identity),req.operation.clone())?;
                            return Ok(frames.into_iter().find(|f|f.monitor.identity==req.identity));
                        }
                    }
                    Ok(None)
                })();
                let (frame,error)=match result{Ok(f)=>(f,None),Err(e)=>(None,Some(e))};
                let _=host::write_packet(&mut stream,&Reply{protocol:PROTOCOL,pid:endpoint.pid,token:endpoint.token,frame,error});
            });
        }
    });
    Ok(Bridge{tickets,_owner:owner})
}
pub fn launch(spec:Spec)->Result<(),String>{
    let bridge=bridge()?;let local=local()?;spec.identity(&local)?;
    let key=format!("{}:{}",spec.component,spec.target);
    let mut tickets=bridge.tickets.lock().map_err(|e|e.to_string())?;
    if let Some(t)=tickets.get_mut(&key){if t.alive()?{return Ok(())}}
    tickets.remove(&key);
    let listener=TcpListener::bind((std::net::Ipv4Addr::LOCALHOST,0)).map_err(|e|e.to_string())?;
    listener.set_nonblocking(true).map_err(|e|e.to_string())?;
    let token=random_token()?;
    let endpoint=Endpoint{protocol:PROTOCOL,address:listener.local_addr().map_err(|e|e.to_string())?,token:token.clone(),pid:std::process::id()};
    let launch=Launch{endpoint,spec:spec.clone(),local:local.clone()};
    let encoded=serde_json::to_string(&launch).map_err(|e|e.to_string())?;
    let mut child=harbor_app_preferences::trial::inherit(&mut Command::new(std::env::current_exe().map_err(|e|e.to_string())?)).arg("--widget-host-child").env("HARBOR_WIDGET_LAUNCH",encoded).spawn().map_err(|e|e.to_string())?;
    let until=Instant::now()+BOUND;
    let mut stream=loop{
        if let Some(code)=child.try_wait().map_err(|e|e.to_string())?{return Err(format!("组件启动提前退出：{code}"))}
        match listener.accept(){Ok((s,_))=>break s,Err(e)if e.kind()==io::ErrorKind::WouldBlock=>{},Err(e)=>return Err(e.to_string())}
        if Instant::now()>=until{return Err("组件Child连接超时(10秒)".into())}thread::sleep(Duration::from_millis(5));
    };
    bounded(&stream)?;let hello:Hello=host::read_packet(&mut stream).map_err(|e|format!("Child握手：{e}"))?;
    if hello.protocol!=PROTOCOL || hello.pid!=child.id() || hello.parent_pid!=std::process::id() || parent_pid(child.id())?!=std::process::id() || hello.token!=token{return Err("组件Child握手PID/token不符".into())}
    let mut ticket=Ticket{child,stream,token,spec,local};
    loop{
        let frames=ticket.exchange(None,Operation::Snapshot)?;
        if !frames.is_empty() && frames.iter().all(|f|f.monitor.visible && f.monitor.applied.enabled && f.monitor.persisted.as_ref()==Some(&f.monitor.applied) && f.monitor.storage_error.is_none()){break}
        if Instant::now()>=until{return Err("组件实际窗口就绪超时(10秒)".into())}thread::sleep(Duration::from_millis(5));
    }
    tickets.insert(key,ticket);Ok(())
}
fn frames(token:&str)->Result<Vec<Frame>,String>{runtime::owned_windows().into_iter().map(|(hwnd,m)|{
    let value=serde_json::to_value(m).map_err(|e|e.to_string())?;
    let monitor:Window=serde_json::from_value(value).map_err(|e|e.to_string())?;
    Ok(Frame{pid:std::process::id(),hwnd,token:token.into(),monitor})
}).collect()}
// A timed-out terminal message may already have retired its HWND. Never
// accept a live/re-registered window, an enabled reload, or another Win32 error.
fn retired_terminal(operation:&Operation,disabled_reload:bool,error:u32,window_exists:bool,identity_exists:bool)->bool{
    error==ERROR_TIMEOUT && !window_exists && !identity_exists &&
        (matches!(operation,Operation::Shutdown|Operation::Close) ||
            matches!(operation,Operation::Reload) && disabled_reload)
}
fn child_command(token:&str,req:ChildRequest)->Result<Vec<Frame>,String>{
    if req.protocol!=PROTOCOL || req.token!=token{return Err("组件请求token不符".into())}
    let before=frames(token)?;
    if let Some(identity)=req.identity {
        let frame=before.into_iter().find(|f|f.monitor.identity==identity).ok_or("此Identity没有活动窗口")?;
        let message=match req.operation{Operation::Snapshot=>return Ok(vec![frame]),Operation::Reload=>WM_COMMAND,Operation::Shutdown=>native::SHUTDOWN_MESSAGE,Operation::Close=>WM_CLOSE};
        let w=if message==WM_COMMAND{runtime::RELOAD as usize}else{0};
        let mut result=0usize;
        unsafe{SetLastError(0);}
        let sent=unsafe{SendMessageTimeoutW(frame.hwnd,message,w,0,SMTO_ABORTIFHUNG|SMTO_BLOCK,1000,&mut result)};
        let error=unsafe{GetLastError()};
        let after=frames(token)?;
        let expected=if matches!(req.operation,Operation::Reload){Some(identity.open()?.preferences().clone())}else{None};
        if sent==0{
            let window_exists=unsafe{IsWindow(frame.hwnd)}!=0;
            let identity_exists=after.iter().any(|f|f.monitor.identity==identity);
            let disabled_reload=expected.as_ref().is_some_and(|p|!p.enabled);
            if !retired_terminal(&req.operation,disabled_reload,error,window_exists,identity_exists){
                return Err(format!("组件UI reload/退出应答超时(1秒)：Win32={error}, HWND存在={window_exists}, Identity登记={identity_exists}"))
            }
        }
        if let Some(expected)=expected{
            if let Some(actual)=after.iter().find(|f|f.monitor.identity==identity){
                if actual.monitor.applied!=expected || actual.monitor.persisted.as_ref()!=Some(&expected){return Err("reload实际applied/persisted与同Identity磁盘不符".into())}
            }else if expected.enabled{return Err("reload后启用窗口意外退休".into())}
        }
        return Ok(after)
    }
    Ok(before)
}
pub fn child_entry()->Result<(),String>{
    let launch:Launch=serde_json::from_str(&std::env::var("HARBOR_WIDGET_LAUNCH").map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    if launch.endpoint.protocol!=PROTOCOL || !launch.endpoint.address.ip().is_loopback() || local()?!=launch.local || parent_pid(std::process::id())?!=launch.endpoint.pid{return Err("组件launch端点/profile/父PID不符".into())}
    launch.spec.identity(&launch.local)?;
    let mut stream=TcpStream::connect_timeout(&launch.endpoint.address,BOUND).map_err(|e|e.to_string())?;bounded(&stream)?;
    host::write_packet(&mut stream,&Hello{protocol:PROTOCOL,pid:std::process::id(),parent_pid:launch.endpoint.pid,token:launch.endpoint.token.clone()})?;
    stream.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e|e.to_string())?;
    let stop=Arc::new(AtomicBool::new(false));let stopping=stop.clone();let token=launch.endpoint.token;
    let busy=Arc::new(AtomicBool::new(false));let serving=busy.clone();
    let service=thread::spawn(move||{
        while !stopping.load(Ordering::Acquire){
            let req:ChildRequest=match host::read_packet(&mut stream){Ok(r)=>r,Err(e)if e=="widget-monitor-idle"=>continue,Err(_)=>{
                while !stopping.load(Ordering::Acquire){
                    for (hwnd,_) in runtime::owned_windows(){unsafe{PostMessageW(hwnd,native::SHUTDOWN_MESSAGE,0,0);}}
                    thread::sleep(Duration::from_millis(10));
                }
                break
            }};
            serving.store(true,Ordering::Release);
            let result=child_command(&token,req);let (frames,error)=match result{Ok(f)=>(f,None),Err(e)=>(Vec::new(),Some(e))};
            let sent=host::write_packet(&mut stream,&ChildReply{protocol:PROTOCOL,pid:std::process::id(),token:token.clone(),frames,error});
            serving.store(false,Ordering::Release);if sent.is_err(){break}
        }
    });
    let result=run_production(&launch.spec);
    let prod_log=crate::write_stderr_line(&format!("widget Child {} {} production returned: {result:?}",std::process::id(),launch.spec.component));
    stop.store(true,Ordering::Release);
    let until=Instant::now()+BOUND;while busy.load(Ordering::Acquire) && Instant::now()<until{thread::sleep(Duration::from_millis(1));}
    service.join().map_err(|_|"组件监控线程异常")?;
    let join_log=crate::write_stderr_line(&format!("widget Child {} monitor joined",std::process::id()));
    result.and(prod_log).and(join_log)
}
fn run_production(spec:&Spec)->Result<(),String>{match spec.component.as_str(){
    "clock"=>if spec.restore{harbor_clock_widget::run_restored()}else{harbor_clock_widget::run()},"pomodoro"=>harbor_pomodoro_widget::run(),"todo"=>harbor_todo_widget::run_all(),"todo-today"=>harbor_todo_widget::run_today(),"todo-date"=>harbor_todo_widget::run_date(&spec.target),
    "subtasks"=>harbor_subtasks_widget::run_for(&spec.target),"almanac"=>harbor_almanac_widget::run(),"almanac-date"=>harbor_almanac_widget::run_date(&spec.target),
    "recurring"=>harbor_series_widget::run_date(&spec.target),"moments"=>harbor_moments_widget::run(),_=>Err("组件入口无效".into())}}

#[allow(dead_code)]
pub fn snapshot()->Result<Vec<Frame>,String>{
    let b=bridge()?;let mut tickets=b.tickets.lock().map_err(|e|e.to_string())?;tickets.retain(|_,t|t.alive().unwrap_or(false));
    let mut result=Vec::new();for t in tickets.values_mut(){result.extend(t.exchange(None,Operation::Snapshot)?)}Ok(result)
}
/// Revalidates a previously received frame against the still-owned Child and
/// the current HWND owner. Cached or deserialized frames never gain authority.
#[allow(dead_code)]
pub fn validate_frame(frame:&Frame)->Result<(),String>{
    let b=bridge()?;let tickets=b.tickets.lock().map_err(|e|e.to_string())?;
    let ticket=tickets.values().find(|t|t.child.id()==frame.pid).ok_or("此PID不是Dock自有Child")?;
    ticket.validate(frame)
}
pub fn shutdown()->Result<(),String>{
    let b=bridge()?;let mut tickets=b.tickets.lock().map_err(|e|e.to_string())?;
    for t in tickets.values_mut(){
        if !t.alive()?{continue}
        for f in t.exchange(None,Operation::Snapshot)? {let _=t.exchange(Some(&f.monitor.identity),Operation::Shutdown)?;}
        let until=Instant::now()+BOUND;while t.alive()? {if Instant::now()>=until{return Err(format!("组件 {} Child {} SHUTDOWN自然退出超时(10秒)",t.spec.component,t.child.id()))}thread::sleep(Duration::from_millis(5));}
    }
    tickets.clear();Ok(())
}
pub fn restore_enabled()->Result<usize,String>{
    let _=bridge()?;let local=local()?;let root=harbor_app_preferences::resolve_data_root(&local);let mut specs=vec![Spec::new("pomodoro",""),Spec::new("almanac",""),Spec::new("moments","")];
    let mut restored=0;let clockroot=root.join("Clock");
    let registry=match fs::read(clockroot.join("clock-instances-v1.json")){
        Ok(bytes)=>{let r:harbor_clock_widget::instances::Registry=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
            if r.version!=1 || r.slots[0].generation!=0 || r.slots.iter().enumerate().any(|(i,s)|i>0 && s.life!=harbor_clock_widget::instances::Life::Closed && s.generation==0){return Err("时钟实例目录无效，保留原文件".into())}r},
        Err(e)if e.kind()==io::ErrorKind::NotFound=>harbor_clock_widget::instances::Registry::default(),Err(e)=>return Err(e.to_string())};
    for i in 0..harbor_clock_widget::instances::LIMIT {
        if registry.slots[i].life==harbor_clock_widget::instances::Life::Closed{continue}
        let identity=Identity::new(&registry.directory(&clockroot,i),harbor_widget_style::Kind::Clock,"primary")?;
        if runtime::should_restore(&identity)?{let mut spec=Spec::new("clock","");spec.restore=true;launch(spec)?;restored+=1;break}
    }
    for (directory,component) in [(root.join("Almanac/DateInstances"),"almanac-date"),(root.join("TaskSeries/Date"),"recurring")] {
        if directory.exists(){for entry in fs::read_dir(directory).map_err(|e|e.to_string())?{let entry=entry.map_err(|e|e.to_string())?;if entry.file_type().map_err(|e|e.to_string())?.is_dir(){specs.push(Spec::new(component,&entry.file_name().to_string_lossy()))}}}
    }
    for (directory,component) in [(root.join("Todo/WidgetStyles/TodoAll"),"todo"),(root.join("Todo/WidgetStyles/TodoToday"),"todo-today"),(root.join("Todo/WidgetStyles/TodoDate"),"todo-date"),(root.join("Todo/WidgetStyles/Subtasks"),"subtasks")] {
        if directory.exists(){for entry in fs::read_dir(directory).map_err(|e|e.to_string())?{let entry=entry.map_err(|e|e.to_string())?;if !entry.file_type().map_err(|e|e.to_string())?.is_dir(){continue}let key=entry.file_name().to_string_lossy().to_string();let target=if component=="todo-date"{key.strip_prefix("date-").ok_or("日期待办样式身份无效")?.to_owned()}else if component=="subtasks"{key}else{if key!=if component=="todo"{"all"}else{"today"}{continue}String::new()};specs.push(Spec::new(component,&target))}}
    }
    for mut spec in specs {let identity=spec.identity(&local)?;if harbor_widget_style::runtime::should_restore(&identity)?{spec.restore=true;launch(spec)?;restored+=1}}Ok(restored)
}
pub fn default_run(run:impl FnOnce()->Result<(),String>)->Result<(),String>{
    if let Err(error) = restore_enabled() {
        harbor_app_preferences::runtime_log::warn("widget-monitor", format!("组件恢复失败，继续启动 Dock：{error}"));
    }
    let result=run();let stopped=shutdown();result.and(stopped)
}
pub fn entry(args:&[OsString])->Option<Result<(),String>>{
    if args==[OsString::from("--widget-host-child")]{Some(child_entry())}else{None}
}

#[cfg(test)]
mod terminal_retirement_tests {
    use super::*;
    #[test]
    fn terminal_timeout_accepts_only_the_retired_original_window(){
        for op in [Operation::Shutdown,Operation::Close]{
            assert!(retired_terminal(&op,false,ERROR_TIMEOUT,false,false));
            assert!(!retired_terminal(&op,false,ERROR_TIMEOUT,true,false));
            assert!(!retired_terminal(&op,false,ERROR_TIMEOUT,false,true));
        }
    }
    #[test]
    fn disabled_reload_requires_both_retirement_observations(){
        assert!(retired_terminal(&Operation::Reload,true,ERROR_TIMEOUT,false,false));
        assert!(!retired_terminal(&Operation::Reload,true,ERROR_TIMEOUT,true,false));
        assert!(!retired_terminal(&Operation::Reload,true,ERROR_TIMEOUT,false,true));
    }
    #[test]
    fn enabled_or_hung_reload_keeps_the_original_rejection(){
        for window in [false,true]{for registered in [false,true]{
            assert!(!retired_terminal(&Operation::Reload,false,ERROR_TIMEOUT,window,registered));
        }}
    }
    #[test]
    fn snapshot_cannot_gain_terminal_authority(){
        assert!(!retired_terminal(&Operation::Snapshot,true,ERROR_TIMEOUT,false,false));
    }
    #[test]
    fn other_errors_are_never_reclassified_as_retirement(){
        for op in [Operation::Shutdown,Operation::Close,Operation::Reload]{
            for error in [0,ERROR_ACCESS_DENIED,ERROR_INVALID_WINDOW_HANDLE]{
                assert!(!retired_terminal(&op,true,error,false,false));
            }
        }
    }
}
