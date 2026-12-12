//! The only Shell AppBar call in this module is GETSTATE. There is deliberately
//! no native setter capability or hidden command-line override in this build.
use crate::Error;
use serde::Serialize;
use windows_sys::Win32::{Foundation::*, System::{SystemInformation::GetWindowsDirectoryW,
    Threading::*}, UI::{Shell::{APPBARDATA, SHAppBarMessage, ABM_GETSTATE}, WindowsAndMessaging::*}};

#[derive(Clone, Copy, Debug, Serialize)]
pub struct SystemState {
    pub flags: u32,
    pub autohide: bool,
    pub taskbar_verified: bool,
    pub real_setter_calls: u64,
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

unsafe fn identity(hwnd: HWND) -> Result<(u32, u64), Error> {
    let mut class = [0u16; 64];
    let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
    if len <= 0 || String::from_utf16_lossy(&class[..len as usize]) != "Shell_TrayWnd" {
        return Err(Error::new("shell_missing"));
    }
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if process == 0 { return Err(Error::new("shell_missing")); }
    let result = (|| {
        let mut image = [0u16; 32768];
        let mut size = image.len() as u32;
        let mut win = [0u16; 32768];
        let n = GetWindowsDirectoryW(win.as_mut_ptr(), win.len() as u32);
        let mut birth: FILETIME = std::mem::zeroed();
        let mut exit: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        if QueryFullProcessImageNameW(process, 0, image.as_mut_ptr(), &mut size) == 0
            || n == 0 || n as usize >= win.len()
            || GetProcessTimes(process, &mut birth, &mut exit, &mut kernel, &mut user) == 0 {
            return Err(Error::new("shell_missing"));
        }
        let expected = format!("{}\\explorer.exe", String::from_utf16_lossy(&win[..n as usize]));
        if !String::from_utf16_lossy(&image[..size as usize]).eq_ignore_ascii_case(&expected) {
            return Err(Error::new("shell_missing"));
        }
        Ok((pid, ((birth.dwHighDateTime as u64) << 32) | birth.dwLowDateTime as u64))
    })();
    CloseHandle(process);
    result
}

pub fn read() -> Result<SystemState, Error> {
    unsafe {
        let class = wide("Shell_TrayWnd");
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        if hwnd == 0 { return Err(Error::new("shell_missing")); }
        let before = identity(hwnd)?;
        let mut data: APPBARDATA = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        data.hWnd = hwnd;
        let flags = SHAppBarMessage(ABM_GETSTATE, &mut data);
        if flags > u32::MAX as usize || identity(hwnd)? != before
            || FindWindowW(class.as_ptr(), std::ptr::null()) != hwnd {
            return Err(Error::new("shell_changed"));
        }
        Ok(SystemState { flags: flags as u32, autohide: flags & 1 != 0,
            taskbar_verified: true, real_setter_calls: 0 })
    }
}
