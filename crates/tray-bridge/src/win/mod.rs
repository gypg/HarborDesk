use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows::core::Interface;
use windows::Win32::{
    Foundation::HWND as ComHwnd,
    System::{
        Com::IDispatch,
        Variant::{VARIANT, VT_DISPATCH, VT_I4},
    },
    UI::Accessibility::*,
};
use windows_sys::Win32::{
    Foundation::{HWND, RPC_E_CHANGED_MODE},
    System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
    UI::{Controls::TB_BUTTONCOUNT, WindowsAndMessaging::*},
};
mod fixture;
pub(crate) mod native;
#[cfg(any(test, feature = "d07-qa"))]
pub(crate) mod native_qa;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
struct Apartment(bool);
impl Apartment {
    fn enter() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
        if hr >= 0 {
            Ok(Self(true))
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self(false))
        } else {
            Err(format!("初始化可访问性接口失败：{hr:#x}"))
        }
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

// Only documented accessibility properties are read; no cross-process pointers,
// icon payloads, callbacks, clicks or invocation patterns are requested.
fn read_toolbar(bar: HWND) -> Result<Vec<String>, String> {
    unsafe {
        let mut count = 0usize;
        if SendMessageTimeoutW(
            bar,
            TB_BUTTONCOUNT,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            500,
            &mut count,
        ) == 0
            || count > 4096
        {
            return Err("经典通知区域未响应有效的项目数量。".into());
        }
        if count == 0 {
            return Ok(Vec::new());
        }
        let _apt = Apartment::enter()?;
        let mut raw: *mut c_void = null_mut();
        AccessibleObjectFromWindow(
            ComHwnd(bar as *mut c_void),
            OBJID_CLIENT as u32,
            &IAccessible::IID,
            &mut raw,
        )
        .map_err(|e| format!("此通知区域未提供可访问名称：{e}"))?;
        if raw.is_null() {
            return Err("未取得通知区域的可访问接口。".into());
        }
        let acc = IAccessible::from_raw(raw);
        let size = acc
            .accChildCount()
            .map_err(|e| format!("无法读取通知区域的子项：{e}"))?;
        if !(1..=4096).contains(&size) {
            return Err("通知区域有图标，但系统没有公开可列出的子项。".into());
        }
        let mut items: Vec<VARIANT> = (0..size.min(256)).map(|_| VARIANT::default()).collect();
        let mut n = 0;
        AccessibleChildren(&acc, 0, &mut items, &mut n)
            .map_err(|e| format!("读取通知区域名称失败：{e}"))?;
        if !(0..=items.len() as i32).contains(&n) {
            return Err("通知区域返回无效子项数。".into());
        }
        let mut result = Vec::new();
        for item in &items[..n as usize] {
            let child;
            let self_id = VARIANT::from(0i32);
            let (owner, id) = match item.vt() {
                VT_I4 => (&acc, item),
                VT_DISPATCH => {
                    let Ok(c) = IDispatch::try_from(item).and_then(|d| d.cast::<IAccessible>())
                    else {
                        continue;
                    };
                    child = c;
                    (&child, &self_id)
                }
                _ => continue,
            };
            let role = owner
                .get_accRole(id)
                .ok()
                .and_then(|v| i32::try_from(&v).ok())
                .unwrap_or(0) as u32;
            if !matches!(
                role,
                ROLE_SYSTEM_PUSHBUTTON
                    | ROLE_SYSTEM_BUTTONDROPDOWN
                    | ROLE_SYSTEM_SPLITBUTTON
                    | ROLE_SYSTEM_MENUITEM
                    | ROLE_SYSTEM_BUTTONMENU
                    | ROLE_SYSTEM_CHECKBUTTON
            ) {
                continue;
            }
            if let Ok(s) = owner.get_accName(id) {
                let name = s.to_string();
                let name = name.trim();
                if !name.is_empty() {
                    result.push(name.chars().take(256).collect());
                }
            }
            if result.len() == 64 {
                break;
            }
        }
        if result.is_empty() {
            Err("通知区域有图标，但没有公开受支持的操作项名称。".into())
        } else {
            Ok(result)
        }
    }
}

pub fn read_names() -> Result<Vec<String>, crate::TrayIssue> {
    use crate::TrayIssue::{Failed, Unavailable};
    unsafe {
        let shell = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if shell == 0 {
            return Err(Unavailable("未找到 Windows 任务栏。".into()));
        }
        let child = |h: HWND, c: &str| {
            if h == 0 {
                0
            } else {
                FindWindowExW(h, 0, wide(c).as_ptr(), null())
            }
        };
        let notify = child(shell, "TrayNotifyWnd");
        let pager = child(notify, "SysPager");
        let mut bar = child(pager, "ToolbarWindow32");
        if bar == 0 {
            bar = child(notify, "ToolbarWindow32")
        }
        if bar == 0 {
            return Err(Unavailable(
                "此 Windows 任务栏未公开经典通知区域控件，可转到系统托盘。".into(),
            ));
        }
        read_toolbar(bar).map_err(Failed)
    }
}
pub fn self_check() -> Result<(), String> {
    fixture::check()
}
