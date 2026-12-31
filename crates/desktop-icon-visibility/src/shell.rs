//! Public Shell COM only; no injection, remote buffers or Explorer messages.
use crate::model::{ShellPort, Snapshot, Target, NO_ICONS};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    core::Interface,
    Win32::{
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, IServiceProvider,
                CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
            },
            Variant::VARIANT,
        },
        UI::Shell::{
            IFolderView2, IShellBrowser, IShellWindows, SID_STopLevelBrowser, ShellWindows,
            SWC_DESKTOP, SWFO_NEEDDISPATCH,
        },
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME},
    System::{
        Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryInfoKeyW, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
        },
        RemoteDesktop::ProcessIdToSessionId,
        StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_NAME},
        Threading::{
            GetCurrentProcessId, GetCurrentThreadId, GetProcessTimes, OpenProcess,
            QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
    UI::WindowsAndMessaging::{
        GetShellWindow, GetWindowThreadProcessId, IsWindow, SendMessageTimeoutW, HWND_BROADCAST,
        SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    },
};

pub struct NativeShell {
    // COM apartment belongs to the constructing thread; never move to a worker.
    _thread: PhantomData<Rc<()>>,
}
impl NativeShell {
    pub fn connect() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|e| format!("需要 STA Shell 线程: {e}"))?;
        Ok(Self {
            _thread: PhantomData,
        })
    }
    pub fn show_desktop_icons(expected_view: u64, deadline: std::time::Instant) -> Result<bool, ViewError> {
        let shell = Self::connect().map_err(ViewError::Unavailable)?;
        let (folder, before) = shell.resolve_view(Some(expected_view)).map_err(ViewError::Unavailable)?;
        if !before.hidden() {
            return Ok(false);
        }
        if std::time::Instant::now() >= deadline {
            return Err(ViewError::NotRestored("Explorer 桌面视图响应超时".into()));
        }
        unsafe { folder.SetCurrentFolderFlags(NO_ICONS, 0) }
            .map_err(|error| ViewError::NotRestored(format!("无法清除 Explorer 的图标隐藏标记：{error}")))?;
        let (_, after) = shell.resolve_view(Some(expected_view)).map_err(ViewError::NotRestored)?;
        if after.target != before.target || after.flags != (before.flags & !NO_ICONS) {
            return Err(ViewError::NotRestored("Explorer 未确认桌面图标已恢复".into()));
        }
        Ok(true)
    }
    fn resolve(&self) -> Result<(IFolderView2, Snapshot), String> {
        self.resolve_view(None)
    }
    fn resolve_view(&self, expected_view: Option<u64>) -> Result<(IFolderView2, Snapshot), String> {
        unsafe {
            let shell = GetShellWindow();
            if shell == 0 || IsWindow(shell) == 0 {
                return Err("当前桌面没有可用的 Explorer Shell".into());
            }
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(shell, &mut pid);
            if thread == 0 || pid == 0 {
                return Err("无法识别 Explorer 生命周期".into());
            }
            let mut session = 0;
            let mut ours = 0;
            if ProcessIdToSessionId(pid, &mut session) == 0
                || ProcessIdToSessionId(GetCurrentProcessId(), &mut ours) == 0
                || ours != session
            {
                return Err("Shell 不属于当前会话".into());
            }
            let desktop = desktop_name(GetCurrentThreadId())?;
            if desktop != desktop_name(thread)? {
                return Err("Shell 不属于当前线程桌面".into());
            }
            let started = process_identity(pid)?;
            let before_witness = settings_witness()?;
            let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)
                .map_err(|e| format!("IShellWindows: {e}"))?;
            let empty = VARIANT::default();
            let mut found = 0;
            let dispatch = windows
                .FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut found, SWFO_NEEDDISPATCH)
                .map_err(|e| format!("SWC_DESKTOP: {e}"))?;
            let provider: IServiceProvider = dispatch.cast().map_err(|e| e.to_string())?;
            let browser: IShellBrowser = provider
                .QueryService(&SID_STopLevelBrowser)
                .map_err(|e| format!("SID_STopLevelBrowser: {e}"))?;
            let view = browser.QueryActiveShellView().map_err(|e| e.to_string())?;
            let hwnd = view.GetWindow().map_err(|e| e.to_string())?.0 as isize;
            let mut view_pid = 0;
            let view_thread = GetWindowThreadProcessId(hwnd, &mut view_pid);
            if hwnd == 0 || view_thread == 0 || view_pid != pid
                || expected_view.map_or(view_thread != thread, |expected| expected != hwnd as u64)
                || desktop_name(view_thread)? != desktop
            {
                return Err("桌面视图身份不匹配".into());
            }
            let folder: IFolderView2 = view
                .cast()
                .map_err(|e| format!("IFolderView2 不可用: {e}"))?;
            let flags = folder
                .GetCurrentFolderFlags()
                .map_err(|e| format!("读取 FOLDERFLAGS: {e}"))?;
            let witness = settings_witness()?;
            if before_witness != witness
                || GetShellWindow() != shell
                || process_identity(pid)? != started
            {
                return Err("探测期间 Shell 或偏好发生变化，请刷新".into());
            }
            Ok((
                folder,
                Snapshot {
                    target: Target {
                        session,
                        desktop,
                        explorer_pid: pid,
                        explorer_started: started,
                        shell_window: shell as u64,
                        view_window: hwnd as u64,
                    },
                    flags,
                    witness,
                },
            ))
        }
    }
}
pub enum ViewError {
    Unavailable(String),
    NotRestored(String),
}

impl Drop for NativeShell {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
impl ShellPort for NativeShell {
    fn recover_intent(&mut self,r:&crate::model::Record,o:&Snapshot,p:Option<u64>)->Result<bool,String>{recover_prepared(self,r,o,p)}
    fn policy_observation(&self)->Result<(u32,u32,bool),String>{unsafe{crate::policy_input::observation()}}
    fn policy_hit(&self,x:i32,y:i32)->Result<bool,String>{unsafe{crate::policy_input::hit(&self.snapshot()?,x,y)}}
    fn snapshot(&self) -> Result<Snapshot, String> {
        self.resolve().map(|(_, s)| s)
    }
    fn compare_set(&mut self, expected: &Snapshot, hidden: bool) -> Result<Snapshot, String> {
        let (view, before) = self.resolve()?;
        if &before != expected {
            return Err("Shell 状态已被外部改变，取消操作".into());
        }
        let record=crate::model::Record{before:before.clone(),applied:None,phase:crate::model::Phase::Prepared};
        let mark:Vec<_>="HarborDesk.Desktop49.IconIntent".encode_utf16().chain(Some(0)).collect();
        if unsafe{windows_sys::Win32::UI::WindowsAndMessaging::SetPropW(before.target.view_window as isize,mark.as_ptr(),crate::policy::token(&record) as isize)}==0{return Err("图标所有权标记失败".into());}
        // FWF_NOICONS = 0x1000: the view should not display icons.
        // dwMask changes only this flag; other folder preferences stay intact.
        unsafe { view.SetCurrentFolderFlags(NO_ICONS, if hidden { NO_ICONS } else { 0 }) }
            .map_err(|e| format!("设置 FWF_NOICONS 失败: {e}"))?;
        if !hidden {
            let section: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer"
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut ignored = 0usize;
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    section.as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    500,
                    &mut ignored,
                );
            }
        }
        let after = self.snapshot()?;
        if after.target != before.target
            || after.hidden() != hidden
            || (after.flags & !NO_ICONS) != (before.flags & !NO_ICONS)
        {
            return Err("Shell 未确认目标状态，事务保持待核查".into());
        }
        Ok(after)
    }
}

unsafe fn desktop_name(thread: u32) -> Result<String, String> {
    let handle = GetThreadDesktop(thread);
    let mut name = [0u16; 256];
    let mut needed = 0;
    if handle == 0
        || GetUserObjectInformationW(
            handle,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            std::mem::size_of_val(&name) as u32,
            &mut needed,
        ) == 0
    {
        return Err("无法验证当前桌面".into());
    }
    let end = name.iter().position(|x| *x == 0).ok_or("桌面名称过长")?;
    String::from_utf16(&name[..end]).map_err(|_| "桌面名称无效".into())
}
unsafe fn process_identity(pid: u32) -> Result<u64, String> {
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle == 0 {
        return Err("无法读取 Explorer 生命周期".into());
    }
    let result = (|| {
        let mut name = [0u16; 1024];
        let mut size = name.len() as u32;
        if QueryFullProcessImageNameW(handle, 0, name.as_mut_ptr(), &mut size) == 0 {
            return Err("无法确认 Shell 可执行文件".into());
        }
        let name = String::from_utf16_lossy(&name[..size as usize]);
        if !name
            .rsplit(['\\', '/'])
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("explorer.exe"))
        {
            return Err("当前 Shell 不是 Explorer，暂停修改".into());
        }
        let mut created: FILETIME = std::mem::zeroed();
        let mut exit = created;
        let mut kernel = created;
        let mut user = created;
        if GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) == 0 {
            return Err("无法确认 Explorer 启动时间".into());
        }
        Ok(((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64)
    })();
    CloseHandle(handle);
    result
}
unsafe fn settings_witness() -> Result<u64, String> {
    let key: Vec<_> = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut handle = 0;
    let status = RegOpenKeyExW(
        HKEY_CURRENT_USER,
        key.as_ptr(),
        0,
        KEY_QUERY_VALUE,
        &mut handle,
    );
    if status != 0 {
        return Err(format!("只读偏好变更标记不可用: {status}"));
    }
    let mut time: FILETIME = std::mem::zeroed();
    use std::ptr::null_mut as nil;
    let result = RegQueryInfoKeyW(
        handle,
        nil(),
        nil(),
        std::ptr::null(),
        nil(),
        nil(),
        nil(),
        nil(),
        nil(),
        nil(),
        nil(),
        &mut time,
    );
    RegCloseKey(handle);
    if result != 0 {
        return Err(format!("读取偏好变更标记失败: {result}"));
    }
    Ok(((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64)
}

/// Used only after the exact policy intent and original v1 journal agree.
/// It recovers an uncertain Prepared record only when our live view marker,
/// full target identity, all unrelated folder flags and witness still agree.
pub fn recover_prepared(port:&mut NativeShell,record:&crate::model::Record,origin:&Snapshot,prior:Option<u64>)->Result<bool,String>{
 use windows_sys::Win32::UI::WindowsAndMessaging::{GetPropW,RemovePropW};
 let now=port.snapshot()?;let before=&record.before;
 if now.target!=before.target || origin.target!=before.target || (origin.flags^before.flags)&!NO_ICONS!=0{return Ok(false);}
 let mark:Vec<_>="HarborDesk.Desktop49.IconIntent".encode_utf16().chain(Some(0)).collect();
 let owner=unsafe{GetPropW(now.target.view_window as isize,mark.as_ptr()) as u64};
 if now.flags==origin.flags && now.witness==before.witness {return Ok(true);}
 if (owner!=crate::policy::token(record) && Some(owner)!=prior) || (now.flags^before.flags)&!NO_ICONS!=0 || now.witness!=before.witness {return Ok(false);}
 port.compare_set(&now,origin.hidden())?;
 unsafe{RemovePropW(now.target.view_window as isize,mark.as_ptr());}Ok(true)
}
