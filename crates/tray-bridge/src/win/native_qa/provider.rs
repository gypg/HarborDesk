//! 自有 HWND 的公开 UIA 提供者，焦点与菜单由 HWND 所属线程实际消费。
#![allow(non_snake_case)]
use super::*;
use windows_sys::Win32::Foundation::RECT;
use windows::{core::{implement, ComObject, IUnknown, Result}, Win32::{
    Foundation::{E_NOTIMPL, E_FAIL},
    System::Com::SAFEARRAY,
}};
const FOCUS: u32 = WM_APP + 701;

#[implement(IRawElementProviderSimple, IRawElementProviderSimple2, IRawElementProviderFragment)]
struct Provider { hwnd: isize }

impl IRawElementProviderSimple_Impl for Provider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_ProviderOwnsSetFocus)
    }
    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> { Err(E_NOTIMPL.into()) }
    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        unsafe {
            Ok(if property == UIA_ControlTypePropertyId { VARIANT::from(UIA_ButtonControlTypeId.0) }
            else if property == UIA_NamePropertyId { VARIANT::from("D07 同名项目") }
            else if property == UIA_IsControlElementPropertyId || property == UIA_IsContentElementPropertyId
                || property == UIA_IsKeyboardFocusablePropertyId || property == UIA_IsEnabledPropertyId { VARIANT::from(true) }
            else if property == UIA_HasKeyboardFocusPropertyId {
                let mut info:GUITHREADINFO=zeroed(); info.cbSize=std::mem::size_of::<GUITHREADINFO>() as u32;
                let thread=GetWindowThreadProcessId(self.hwnd,std::ptr::null_mut());
                VARIANT::from(GetGUIThreadInfo(thread,&mut info)!=0 && info.hwndFocus==self.hwnd)
            } else { VARIANT::default() })
        }
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(ComHwnd(self.hwnd as *mut c_void)) }
    }
}
impl IRawElementProviderSimple2_Impl for Provider_Impl {
    fn ShowContextMenu(&self) -> Result<()> {
        unsafe { SendMessageW(self.hwnd, WM_CONTEXTMENU, self.hwnd as usize, -1); }
        Ok(())
    }
}
impl IRawElementProviderFragment_Impl for Provider_Impl {
    fn Navigate(&self, _: NavigateDirection) -> Result<IRawElementProviderFragment> { Err(E_NOTIMPL.into()) }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> { Ok(std::ptr::null_mut()) }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let mut rect:RECT=unsafe{zeroed()};
        unsafe { GetWindowRect(self.hwnd,&mut rect); }
        Ok(UiaRect{left:rect.left as f64, top:rect.top as f64,
            width:(rect.right-rect.left)as f64,height:(rect.bottom-rect.top)as f64})
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> { Ok(std::ptr::null_mut()) }
    fn SetFocus(&self) -> Result<()> {
        let result=unsafe { SendMessageW(self.hwnd, FOCUS, 0, 0) };
        if result==1 {Ok(())}else{Err(E_FAIL.into())}
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> { Err(E_NOTIMPL.into()) }
}

pub(super) unsafe fn get_object(h:HWND,w:WPARAM,l:LPARAM)->LRESULT {
    let provider:IRawElementProviderSimple2=ComObject::new(Provider{hwnd:h}).to_interface();
    UiaReturnRawElementProvider(ComHwnd(h as *mut c_void), windows::Win32::Foundation::WPARAM(w),
        windows::Win32::Foundation::LPARAM(l), &provider).0
}
pub(super) unsafe fn handle_focus(h:HWND,m:u32)->Option<LRESULT> {
    if m!=FOCUS{return None;}
    SetActiveWindow(GetParent(h)); SetFocus(h);
    Some((windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus()==h) as LRESULT)
}
