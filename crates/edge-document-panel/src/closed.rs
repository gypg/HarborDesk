//! The live native browser sessions panel and the immutable native-file fallback.
use harbor_browser_pin::{bridge::{Client, Link, Server}, sessions::{self, Binding, ClosedTab, State}};
use std::{cell::RefCell, mem::{size_of, zeroed}, path::PathBuf, ptr::null};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::COLOR_WINDOW, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};

pub const WINDOW_CLASS: &str = "HarborDesk.BrowserClosedSessions.v1";
const LIST: i32 = 6811;
const STATUS: i32 = 6812;
const REFRESH: i32 = 6813;
const OPEN: i32 = 6814;
const CONNECT: i32 = 6815;
const CLOSE: i32 = 6816;
const LB_ADD: u32 = 0x180;
const LB_RESET: u32 = 0x184;
const LB_GET: u32 = 0x188;
const LB_SELECT: u32 = 0x186;

struct Ui {
    binding: Binding, client: Option<Client>, link: Option<Link>, _server: Option<Server>,
    list: HWND, status: HWND, tabs: Vec<ClosedTab>, revision: Option<u64>, poll: u8, looping: bool,
}
thread_local! { static UI: RefCell<Option<Ui>> = const { RefCell::new(None) }; }
fn with<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> { UI.with(|cell| cell.borrow_mut().as_mut().map(f)) }
fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() }
unsafe fn control(h: HWND, class: &str, text: &str, id: i32, style: u32, x: i32, y: i32, width: i32, height: i32) -> HWND {
    CreateWindowExW(0, wide(class).as_ptr(), wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | style,
        x,y,width,height,h,id as HMENU,GetModuleHandleW(null()),null())
}
fn status(text: &str) { if let Some(h) = with(|u| u.status) { unsafe { SetWindowTextW(h, wide(text).as_ptr()); } } }
fn refresh() -> Result<(), String> {
    let (binding, client, link) = with(|u| (u.binding.clone(), u.client.clone(), u.link.clone())).ok_or("窗口已关闭")?;
    let (state, revision, origin) = match (&client, &link) {
        (Some(client), Some(link)) => match client.snapshot(link) {
            Ok(snapshot) if snapshot.live => (snapshot.state, Some(snapshot.revision), "当前浏览器原生会话扩展"),
            _ => (sessions::read_native(&binding), None, "此配置原生会话文件"),
        },
        _ => (sessions::read_native(&binding), None, "此配置原生会话文件"),
    };
    let (tabs, message) = match state {
        State::Items(tabs) => { let message = format!("{} · {} · {}项；配置身份在打开窗口时固定", binding.label, origin, tabs.len()); (tabs, message) },
        State::Empty => (Vec::new(), format!("{} · {}：没有最近关闭项",binding.label,origin)),
        State::Busy(reason) | State::Unavailable(reason) => (Vec::new(), reason),
    };
    let list = with(|u| { u.tabs=tabs.clone();u.revision=revision;u.list }).ok_or("窗口已关闭")?;
    unsafe { SendMessageW(list,LB_RESET,0,0); }
    for tab in tabs { let text=format!("{}  ·  {}{}",tab.title,tab.url,if tab.window { "  [窗口]" } else { "" });
        if unsafe { SendMessageW(list,LB_ADD,0,wide(&text).as_ptr() as LPARAM) } < 0 { return Err("最近关闭控件添加失败".into()); } }
    status(&message);
    Ok(())
}
fn open_selected() -> Result<(), String> {
    let (binding, client, link, revision, tab) = with(|u| {
        let index=unsafe { SendMessageW(u.list,LB_GET,0,0) };
        (u.binding.clone(),u.client.clone(),u.link.clone(),u.revision,usize::try_from(index).ok().and_then(|i| u.tabs.get(i).cloned()))
    }).ok_or("窗口已关闭")?;
    let tab=tab.ok_or("请选择一个最近关闭项")?;
    if let (Some(client),Some(link),Some(revision))=(client,link,revision) {
        status("正在由此配置的浏览器恢复会话…");
        let result=client.restore(&link,revision,&tab.session_id)?;
        refresh()?;status(&result);
    } else { binding.open_url(&tab.url)?;status("已在打开此列表时绑定的配置重新打开页面"); }
    Ok(())
}
fn connect() -> Result<(), String> {
    let (binding,client,link)=with(|u|(u.binding.clone(),u.client.clone(),u.link.clone())).ok_or("窗口已关闭")?;
    let client=client.ok_or("会话服务未启动")?;let link=link.ok_or("此配置连接未注册")?;
    if binding.browser==sessions::Browser::Firefox {
        status(&format!("Firefox：打开已安装扩展的设置页，粘贴此连接JSON：{}",serde_json::json!({"port":client.port(),"token":link.token,"browser":"firefox","label":binding.label})));
    } else {
        binding.open_url(&client.connection_url(&link)?)?;
        status("已在绑定配置打开会话扩展连接页；安装扩展后即可显示当前关闭项");
    }
    Ok(())
}
unsafe extern "system" fn proc(h: HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT {
    match msg {
        WM_COMMAND => {
            let id=(w&0xffff)as i32;
            let result=match id { REFRESH=>refresh(),OPEN=>open_selected(),CONNECT=>connect(),CLOSE=>{DestroyWindow(h);Ok(())},LIST if (w>>16)as u32==LBN_DBLCLK=>open_selected(),_=>Ok(()) };
            if let Err(error)=result{status(&error);}0
        }
        WM_TIMER if w==81 => { let run=with(|u|{u.poll=(u.poll+1)%5;u.poll==0}).unwrap_or(false);if run {if let Err(error)=refresh(){status(&error);}}0 }
        WM_CLOSE=>{DestroyWindow(h);0}
        WM_DESTROY=>{KillTimer(h,81);if with(|u|u.looping).unwrap_or(false){PostQuitMessage(0);}0}
        _=>DefWindowProcW(h,msg,w,l),
    }
}
fn create(binding: Binding, root: PathBuf) -> Result<HWND,String> {
    binding.validate()?;
    let mut server=None;
    let client=match Client::open(&root) { Ok(v)=>Some(v),Err(_)=>{ server=Server::start(&root).ok();Client::open(&root).ok() } };
    let link=client.as_ref().map(|c| c.register(&binding)).transpose()?;
    UI.with(|u| *u.borrow_mut()=Some(Ui{binding:binding.clone(),client,link,_server:server,list:0,status:0,tabs:vec![],revision:None,poll:0,looping:false}));
    let instance=unsafe{GetModuleHandleW(null())};let name=wide(WINDOW_CLASS);
    let mut class:WNDCLASSEXW=unsafe{zeroed()};class.cbSize=size_of::<WNDCLASSEXW>()as u32;class.lpfnWndProc=Some(proc);class.hInstance=instance;class.lpszClassName=name.as_ptr();
    class.hbrBackground=(COLOR_WINDOW+1)as isize;class.hCursor=unsafe{LoadCursorW(0,IDC_ARROW)};
    if unsafe{RegisterClassExW(&class)}==0 && unsafe{GetLastError()}!=ERROR_CLASS_ALREADY_EXISTS{return Err("注册最近关闭窗口失败".into());}
    let title=wide(&format!("{} · {} · 最近关闭",binding.browser.name(),binding.label));
    let h=unsafe{CreateWindowExW(0,name.as_ptr(),title.as_ptr(),WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX,
        CW_USEDEFAULT,CW_USEDEFAULT,870,560,0,0,instance,null())};
    if h==0{return Err(format!("创建最近关闭窗口失败：{}",std::io::Error::last_os_error()));}
    let list=unsafe{control(h,"LISTBOX","",LIST,WS_BORDER|WS_VSCROLL|WS_TABSTOP|LBS_NOTIFY as u32,16,18,816,360)};
    let status=unsafe{control(h,"STATIC","正在读取此配置会话…",STATUS,0,16,390,816,55)};
    for(id,text,x,width)in[(REFRESH,"刷新",16,90),(OPEN,"恢复 / 重新打开",116,160),(CONNECT,"连接会话扩展",286,170),(CLOSE,"关闭",742,90)]{
        if unsafe{control(h,"BUTTON",text,id,WS_TABSTOP,x,464,width,34)}==0{unsafe{DestroyWindow(h)};return Err("创建最近关闭按钮失败".into());}}
    if list==0||status==0{unsafe{DestroyWindow(h)};return Err("创建最近关闭控件失败".into());}
    with(|u|{u.list=list;u.status=status;});
    if let Err(error)=refresh(){self::status(&error);}
    Ok(h)
}
pub fn run(binding: Binding, root: PathBuf)->Result<(),String>{
    let h=create(binding,root)?;
    with(|u|u.looping=true);
    unsafe{ShowWindow(h,SW_SHOW);SetTimer(h,81,1000,None);}
    let mut message:MSG=unsafe{zeroed()};let result=loop{let value=unsafe{GetMessageW(&mut message,0,0,0)};
        if value==0{break Ok(());}if value<0{break Err("最近关闭消息循环失败".into());}
        unsafe{TranslateMessage(&message);DispatchMessageW(&message);}};
    UI.with(|u|{u.borrow_mut().take();});result
}
/// Real hidden native controls, without a borrowed Ui across callbacks.
pub fn self_check(root: &std::path::Path)->Result<(),String>{
    if root.exists(){return Err("最近关闭自检需要新目录".into());}std::fs::create_dir_all(root).map_err(|e|e.to_string())?;
    let executable=root.join("msedge.exe");std::fs::write(&executable,b"owned fixture, not executed").map_err(|e|e.to_string())?;
    let binding=Binding{browser:sessions::Browser::Edge,executable,args:vec![],profile:root.join("Default"),label:"Owned native controls".into()};
    let h=create(binding,root.to_owned())?;let list=with(|u|u.list).ok_or("原生控件状态丢失")?;
    let tab=ClosedTab{session_id:"owned-tab".into(),title:"原生关闭项目".into(),url:"https://example.test/owned".into(),closed_at_ms:71,window:false};
    with(|u|u.tabs=vec![tab.clone()]);unsafe{SendMessageW(list,LB_ADD,0,wide(&tab.title).as_ptr()as LPARAM);SendMessageW(list,LB_SELECT,0,0);}
    if unsafe{SendMessageW(list,0x18b,0,0)}!=1||unsafe{SendMessageW(list,LB_GET,0,0)}!=0{return Err("原生最近关闭列表选择失败".into());}
    if with(|u|u.tabs[0].clone())!=Some(tab){return Err("原生最近关闭身份映射失败".into());}
    unsafe{SendMessageW(h,WM_CLOSE,0,0);}
    if unsafe{IsWindow(h)}!=0{return Err("原生最近关闭窗口未关闭".into());}
    UI.with(|u|{u.borrow_mut().take();});Ok(())
}
