//! UIA 身份、焦点和提供者原菜单，使用公开接口。
use super::*;
use crate::{Identity, Operation, TrayIssue, TrayItem};
use windows::Win32::System::{
    Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, SAFEARRAY},
    Ole::{SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetLBound,
          SafeArrayGetUBound, SafeArrayGetVartype},
};

fn failure(stage: &str, error: windows::core::Error) -> TrayIssue {
    TrayIssue::Failed(format!("{stage}：{error}（HRESULT {:#010x}）", error.code().0 as u32))
}
struct Array(*mut SAFEARRAY);
impl Drop for Array {
    fn drop(&mut self) { unsafe { let _ = SafeArrayDestroy(self.0); } }
}
unsafe fn runtime(element: &IUIAutomationElement) -> Result<Vec<i32>, TrayIssue> {
    let array = Array(element.GetRuntimeId().map_err(|e| failure("读取托盘运行身份", e))?);
    if array.0.is_null() || SafeArrayGetDim(array.0) != 1
        || SafeArrayGetVartype(array.0).map_err(|e| failure("读取身份类型", e))? != VT_I4 {
        return Err(TrayIssue::Unavailable("托盘未提供有效运行身份。".into()));
    }
    let low = SafeArrayGetLBound(array.0, 1).map_err(|e| failure("读取身份下界", e))?;
    let high = SafeArrayGetUBound(array.0, 1).map_err(|e| failure("读取身份上界", e))?;
    let length = high.checked_sub(low).and_then(|v| v.checked_add(1)).unwrap_or(0);
    if !(1..=64).contains(&length) {
        return Err(TrayIssue::Unavailable("托盘运行身份长度无效。".into()));
    }
    let mut values = Vec::new();
    for index in low..=high {
        let mut value = 0i32;
        SafeArrayGetElement(array.0, &index, (&mut value as *mut i32).cast())
            .map_err(|e| failure("读取身份数据", e))?;
        values.push(value);
    }
    Ok(values)
}
unsafe fn automation() -> Result<IUIAutomation, TrayIssue> {
    let automation: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
        .map_err(|e| failure("创建 UIA 托盘读取器", e))?;
    let limits: IUIAutomation2 = automation.cast().map_err(|e| failure("取得 UIA 时限", e))?;
    limits.SetConnectionTimeout(500).map_err(|e| failure("设置连接时限", e))?;
    limits.SetTransactionTimeout(700).map_err(|e| failure("设置读取时限", e))?;
    Ok(automation)
}
unsafe fn elements(automation: &IUIAutomation, host: HWND) -> Result<Vec<(Vec<i32>, IUIAutomationElement)>, TrayIssue> {
    unsafe extern "system" fn descendant(window: HWND, context: isize) -> i32 {
        let windows = &mut *(context as *mut Vec<HWND>);
        windows.push(window);
        i32::from(windows.len() < 128)
    }
    let owner = process(host)?;
    let condition = automation.CreatePropertyCondition(UIA_ControlTypePropertyId,
        &VARIANT::from(UIA_ButtonControlTypeId.0)).map_err(|e| failure("创建托盘按钮条件", e))?;
    let mut buttons = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut collect = |window: HWND, scope| -> Result<usize, TrayIssue> {
        let root = automation.ElementFromHandle(ComHwnd(window as *mut c_void))
            .map_err(|error| failure("取得通知区域宿主", error))?;
        let children = root.FindAll(scope, &condition).map_err(|error| failure("读取通知区域按钮", error))?;
        let count = children.Length().map_err(|error| failure("读取托盘按钮数", error))?;
        if !(0..=4096).contains(&count) {
            return Err(TrayIssue::Failed("托盘按钮数量无效。".into()));
        }
        for index in 0..count.min(256) {
            let Ok(element) = children.GetElement(index) else { continue };
            let Ok(id) = runtime(&element) else { continue };
            if seen.insert(id.clone()) {
                buttons.push((id, element));
                if buttons.len() == 256 { break; }
            }
        }
        Ok(buttons.len())
    };
    let result = collect(host, TreeScope_Descendants);
    if IsWindowVisible(host) == 0 && !matches!(result, Ok(256)) {
        let mut children = Vec::<HWND>::new();
        EnumChildWindows(host, Some(descendant), (&mut children as *mut Vec<HWND>) as isize);
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(700);
        for child in children {
            if std::time::Instant::now() >= deadline { break; }
            if process(child) == Ok(owner) && IsChild(host, child) != 0
                && collect(child, TreeScope_Subtree) == Ok(256) { break; }
        }
    }
    if buttons.is_empty() { result?; }
    Ok(buttons)
}
unsafe fn process(host: HWND) -> Result<u32, TrayIssue> {
    let mut pid = 0;
    if IsWindow(host) == 0 || GetWindowThreadProcessId(host, &mut pid) == 0 || pid == 0 {
        return Err(TrayIssue::Unavailable("托盘宿主已经退出，请刷新列表。".into()));
    }
    Ok(pid)
}
#[cfg(any(test, feature = "d07-qa"))]
pub(super) unsafe fn read_host(host: HWND) -> Result<Vec<TrayItem>, TrayIssue> {
    let _apartment = Apartment::enter().map_err(TrayIssue::Failed)?;
    host_items(&automation()?, host, process(host)?, false)
}

unsafe fn host_items(automation: &IUIAutomation, host: HWND, pid: u32, taskbar_bridge: bool) -> Result<Vec<TrayItem>, TrayIssue> {
    let mut items = Vec::new();
    for (runtime, element) in elements(automation, host)? {
        if taskbar_bridge && !element.CurrentClassName().is_ok_and(|class| class.to_string().starts_with("SystemTray.")) {
            continue;
        }
        let Ok(name) = element.CurrentName() else { continue };
        let name = name.to_string();
        let name = name.trim();
        if name.is_empty() { continue; }
        let name: String = name.chars().take(256).collect();
        items.push(TrayItem { name: name.clone(), identity: Some(Identity {
            host: host as usize, process: pid, runtime, name,
        }) });
        if items.len() == 128 { break; }
    }
    Ok(items)
}
pub fn read_items() -> Result<Vec<TrayItem>, TrayIssue> {
    unsafe {
        let shell = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if shell == 0 { return Err(TrayIssue::Unavailable("未找到 Windows 任务栏。".into())); }
        let pid = process(shell)?;
        let _apartment = Apartment::enter().map_err(TrayIssue::Failed)?;
        let automation = automation()?;
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut available = false;
        let mut issue = TrayIssue::Unavailable("此任务栏未公开受支持的通知区域宿主。".into());
        for (parent, class, taskbar_bridge) in [
            (shell, "TrayNotifyWnd", false),
            (shell, "Windows.UI.Composition.DesktopWindowContentBridge", true),
            (0, "NotifyIconOverflowWindow", false),
            (0, "TopLevelWindowForOverflowXamlIsland", false),
        ] {
            let class = wide(class);
            let mut host = 0;
            for _ in 0..8 {
                host = FindWindowExW(parent, host, class.as_ptr(), null());
                if host == 0 { break; }
                if process(host) != Ok(pid) { continue; }
                match host_items(&automation, host, pid, taskbar_bridge) {
                    Ok(entries) => {
                        available = true;
                        for entry in entries {
                            if entry.identity.as_ref().is_some_and(|identity| seen.insert(identity.runtime.clone())) {
                                items.push(entry);
                            }
                        }
                    }
                    Err(error) => issue = error,
                }
            }
        }
        if !available { return Err(issue); }
        items.truncate(256);
        Ok(items)
    }
}
pub fn operate(identity: &Identity, operation: Operation) -> Result<(), TrayIssue> {
    operate_checked(identity, Some(operation))
}

pub fn invoke_default(identity: &Identity) -> Result<(), TrayIssue> {
    operate_checked(identity, None)
}

fn operate_checked(identity: &Identity, operation: Option<Operation>) -> Result<(), TrayIssue> {
    unsafe {
        let _apartment = Apartment::enter().map_err(TrayIssue::Failed)?;
        if process(identity.host as HWND)? != identity.process {
            return Err(TrayIssue::Unavailable("托盘宿主身份已改变，请刷新列表。".into()));
        }
        let automation = automation()?;
        for (id, element) in elements(&automation, identity.host as HWND)? {
            if id != identity.runtime { continue; }
            let current = element.CurrentName().map_err(|e| failure("核对托盘名称", e))?.to_string();
            if current.trim().chars().take(256).collect::<String>() != identity.name {
                return Err(TrayIssue::Unavailable("托盘项目已更新，请刷新后重新选择。".into()));
            }
            return match operation {
                None => {
                    if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                        pattern.Invoke().map_err(|error| failure("打开托盘项目", error))
                    } else {
                        element.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                            .and_then(|pattern| pattern.DoDefaultAction())
                            .map_err(|error| failure("执行托盘默认操作", error))
                    }
                }
                Some(Operation::Focus) => {
                    element.SetFocus().map_err(|e| failure("聚焦选中托盘项目", e))?;
                    let focused = automation.GetFocusedElement().map_err(|e| failure("确认托盘焦点", e))?;
                    if runtime(&focused)? == identity.runtime { Ok(()) }
                    else {
                        // GetFocusedElement 跟随输入桌面；原生子 HWND 还可按线程核对。
                        let window = element.CurrentNativeWindowHandle().ok().map(|v|v.0 as HWND).unwrap_or(0);
                        let mut info: GUITHREADINFO = std::mem::zeroed();
                        info.cbSize=std::mem::size_of::<GUITHREADINFO>() as u32;
                        let thread=GetWindowThreadProcessId(window, std::ptr::null_mut());
                        if window!=0 && thread!=0 && GetGUIThreadInfo(thread,&mut info)!=0 && info.hwndFocus==window { Ok(()) }
                        else if window!=0 && thread!=0 {
                            use windows_sys::Win32::{System::Threading::AttachThreadInput,UI::Input::KeyboardAndMouse::{SetActiveWindow,SetFocus}};
                            let caller=windows_sys::Win32::System::Threading::GetCurrentThreadId();
                            let attached=thread==caller || AttachThreadInput(caller,thread,1)!=0;
                            if attached {
                                SetActiveWindow(GetAncestor(window,GA_ROOT));
                                SetFocus(window);
                                if thread!=caller { AttachThreadInput(caller,thread,0); }
                            }
                            if attached && GetGUIThreadInfo(thread,&mut info)!=0 && info.hwndFocus==window {Ok(())}
                            else {Err(TrayIssue::Failed(format!("系统未将焦点交给选中项目（native={window:#x}，focus={:#x}）。",info.hwndFocus)))}
                        }
                        else { Err(TrayIssue::Failed(format!("系统未将焦点交给选中项目（native={window:#x}，focus={:#x}）。",info.hwndFocus))) }
                    }
                }
                Some(Operation::ContextMenu) => element.cast::<IUIAutomationElement3>()
                    .and_then(|provider| provider.ShowContextMenu())
                    .map_err(|e| failure("请求选中项目的原生菜单", e)),
            };
        }
        Err(TrayIssue::Unavailable("选中项目已离开通知区域，请刷新列表。".into()))
    }
}

/// Invokes the Windows 11 XAML taskbar notification-area overflow chevron button
/// via UI Automation (`SystemTray.NormalButton` with no Image descendant, leftmost).
pub fn invoke_overflow_chevron() -> bool {
    unsafe {
        let _apartment = match Apartment::enter() {
            Ok(a) => a,
            Err(_) => return false,
        };
        let shell = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if shell == 0 {
            return false;
        }
        let bridge = FindWindowExW(
            shell,
            0,
            wide("Windows.UI.Composition.DesktopWindowContentBridge").as_ptr(),
            null(),
        );
        let Ok(auto) = automation() else {
            return false;
        };
        let Ok(by_class) = auto.CreatePropertyCondition(
            UIA_ClassNamePropertyId,
            &VARIANT::from("SystemTray.NormalButton"),
        ) else {
            return false;
        };
        let Ok(img_cond) = auto.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_ImageControlTypeId.0),
        ) else {
            return false;
        };
        for host in [bridge, shell] {
            if host == 0 {
                continue;
            }
            let Ok(root) = auto.ElementFromHandle(ComHwnd(host as *mut c_void)) else {
                continue;
            };
            let Ok(buttons) = root.FindAll(TreeScope_Descendants, &by_class) else {
                continue;
            };
            let Ok(count) = buttons.Length() else {
                continue;
            };
            let mut candidates: Vec<(i32, IUIAutomationElement)> = Vec::new();
            for i in 0..count.min(64) {
                if let Ok(btn) = buttons.GetElement(i) {
                    if let Ok(rc) = btn.CurrentBoundingRectangle() {
                        if rc.right > rc.left && rc.bottom > rc.top {
                            candidates.push((rc.left, btn));
                        }
                    }
                }
            }
            candidates.sort_by_key(|(left, _)| *left);
            for (_, btn) in candidates {
                let has_img = btn.FindFirst(TreeScope_Descendants, &img_cond).is_ok();
                if has_img {
                    continue;
                }
                if let Ok(inv) = btn.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                    if inv.Invoke().is_ok() {
                        return true;
                    }
                }
            }
        }
        false
    }
}
