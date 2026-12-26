//! Passive input observation, installed only for an explicitly enabled policy.
use crate::model::Snapshot;
use std::cell::Cell;
use windows_sys::Win32::{Foundation::*,System::{LibraryLoader::GetModuleHandleW,SystemInformation::GetTickCount,Threading::GetCurrentThreadId,StationsAndDesktops::*},UI::{WindowsAndMessaging::*,Input::KeyboardAndMouse::*,Shell::*}};
use windows::{core::Interface,Win32::{UI::Accessibility::{AccessibleObjectFromWindow,IAccessible},System::Variant::{VT_I4,VT_DISPATCH}}};
pub const CLICK:u32=WM_APP+149;
thread_local!{static DEST:Cell<HWND>=const{Cell::new(0)};}
pub struct Observer(HHOOK);
impl Observer {pub unsafe fn start(hwnd:HWND)->Result<Self,String>{
    require_input()?;DEST.with(|d|d.set(hwnd));
    let h=SetWindowsHookExW(WH_MOUSE_LL,Some(mouse),GetModuleHandleW(std::ptr::null()),0);
    if h==0{DEST.with(|d|d.set(0));return Err("空白双击输入观察安装失败".into());}Ok(Self(h))
}}
impl Drop for Observer{fn drop(&mut self){unsafe{UnhookWindowsHookEx(self.0);}DEST.with(|d|d.set(0));}}
unsafe extern "system" fn mouse(code:i32,w:WPARAM,l:LPARAM)->LRESULT{
    if code>=0 && w==WM_LBUTTONDOWN as usize && l!=0 {
        let e=&*(l as *const MSLLHOOKSTRUCT);
        // No synthetic input is generated. Injected events don't drive policy.
        if e.flags&1==0{DEST.with(|d|{if d.get()!=0{let packed=(e.pt.x as u32 as u64)|((e.pt.y as u32 as u64)<<32);PostMessageW(d.get(),CLICK,e.time as usize,packed as isize);}});}
    }CallNextHookEx(0,code,w,l)
}
pub unsafe fn require_input()->Result<(),String>{
    if std::env::var_os("HARBOR_DESKTOP_ICONS_QA_DESKTOP").is_some() || std::env::var_os("HARBOR_DESKTOP49_QA_DESKTOP").is_some(){return Err("受控桌面禁用全局输入观察".into());}
    let ours=GetThreadDesktop(GetCurrentThreadId());let input=OpenInputDesktop(0,0,DESKTOP_READOBJECTS);
    if input==0{return Err("输入桌面不可用".into());}
    unsafe fn name(h:HDESK)->Option<Vec<u16>>{let mut b=[0;256];let mut n=0;if GetUserObjectInformationW(h,UOI_NAME,b.as_mut_ptr().cast(),512,&mut n)==0{return None;}let k=b.iter().position(|c|*c==0)?;Some(b[..k].to_vec())}
    let same=name(ours).zip(name(input)).is_some_and(|(a,b)|a==b);CloseDesktop(input);
    if same{Ok(())}else{Err("当前线程不是输入桌面，暂停策略".into())}
}
pub unsafe fn observation()->Result<(u32,u32,bool),String>{
    require_input()?;let mut last:LASTINPUTINFO=std::mem::zeroed();last.cbSize=std::mem::size_of_val(&last) as u32;
    if GetLastInputInfo(&mut last)==0{return Err("输入时间不可用".into());}
    let mut state=0;let hr=SHQueryUserNotificationState(&mut state);
    Ok((GetTickCount(),last.dwTime,hr<0 || matches!(state,QUNS_NOT_PRESENT|QUNS_RUNNING_D3D_FULL_SCREEN|QUNS_BUSY)))
}
/// Same-process test ListViews can use the identical MSAA path. No pointer is
/// ever sent to an Explorer ListView in a different process.
pub unsafe fn hit(snapshot:&Snapshot,x:i32,y:i32)->Result<bool,String>{
    let view=snapshot.target.view_window as HWND;let mut list=FindWindowExW(view,0,"SysListView32\0".encode_utf16().collect::<Vec<_>>().as_ptr(),std::ptr::null());
    if list==0 {unsafe extern "system" fn find(h:HWND,d:LPARAM)->BOOL{let out=&mut*(d as *mut HWND);let mut name=[0;64];let n=GetClassNameW(h,name.as_mut_ptr(),64);if n>0 && String::from_utf16_lossy(&name[..n as usize])=="SysListView32"{*out=h;return 0;}1}EnumChildWindows(view,Some(find),(&mut list as *mut HWND) as LPARAM);}
    hit_view(view, list, x, y)
}
pub unsafe fn hit_view(view: HWND, list: HWND, left: i32, top_px: i32) -> Result<bool, String> {
    if IsWindow(view) == 0 || list == 0 || IsChild(view, list) == 0 {
        return Err("桌面命中目标不可用".into());
    }
    let point = POINT { x: left, y: top_px };
    let top = WindowFromPoint(point);
    // A hidden icon list exposes only its verified desktop view, never widgets.
    if top!=view && top!=list && IsChild(list,top)==0{return Ok(false);}
    if IsWindowVisible(list)==0 {return Ok(top==view);}
    hit_list(list, left, top_px)
}
pub unsafe fn hit_list(list:HWND,x:i32,y:i32)->Result<bool,String>{
    let mut ptr=std::ptr::null_mut();
    AccessibleObjectFromWindow(windows::Win32::Foundation::HWND(list as *mut _),OBJID_CLIENT as u32,&IAccessible::IID,&mut ptr).map_err(|e|e.to_string())?;
    let a=IAccessible::from_raw(ptr);let v=a.accHitTest(x,y).map_err(|e|e.to_string())?;
    let vt=v.Anonymous.Anonymous.vt;
    if vt==VT_I4{return Ok(v.Anonymous.Anonymous.Anonymous.lVal==0);}
    if vt==VT_DISPATCH{return Ok(false);}Err("MSAA命中结果不可识别".into())
}
