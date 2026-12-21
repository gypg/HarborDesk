//! 自有标准 HWND 提供者 + 真正的 HMENU，仅运行在从未激活的私有桌面。
use super::*;
mod provider;
use crate::{Operation, TrayItem};
use std::{mem::zeroed, sync::{Arc, atomic::{AtomicUsize, Ordering}}, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::{WPARAM, LPARAM, LRESULT},
    System::{LibraryLoader::GetModuleHandleW, StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::{Input::{Ime::ImmDisableIME, KeyboardAndMouse::{SetActiveWindow, SetFocus}}, Shell::DefSubclassProc},
};

unsafe extern "system" fn button(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, data: usize) -> LRESULT {
    if m==WM_GETOBJECT && l as i32==UiaRootObjectId { return provider::get_object(h,w,l); }
    if let Some(answer)=provider::handle_focus(h,m) { return answer; }
    if m == WM_CONTEXTMENU {
        let count = &*(data as *const AtomicUsize);
        count.fetch_add(1, Ordering::SeqCst);
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, 901, wide("D07 自有菜单命令").as_ptr());
        // 菜单在 HWND 所在线程生产并进入真实菜单循环；WM_TIMER 只取消本菜单。
        SetTimer(h, 21, 60, None);
        TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY, 30, 30, h, null());
        KillTimer(h, 21);
        DestroyMenu(menu);
        return 0;
    }
    if m == WM_TIMER && w == 21 {
        EndMenu(); return 0;
    }
    DefSubclassProc(h, m, w, l)
}
unsafe extern "system" fn owned_proc(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT {
    if m==WM_GETOBJECT && l as i32==UiaRootObjectId { return provider::get_object(h,w,l); }
    if let Some(answer)=provider::handle_focus(h,m) { return answer; }
    if m==WM_CONTEXTMENU || (m==WM_TIMER && w==21) {
        return button(h,m,w,l,0,GetWindowLongPtrW(h,GWLP_USERDATA) as usize);
    }
    DefWindowProcW(h,m,w,l)
}

pub fn with_owned_items(consume: impl FnOnce(Vec<TrayItem>) -> Result<(), String> + Send + 'static) -> Result<String, String> {
    let desktop_name = wide(&format!("HarborD07-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos()));
    let desktop = unsafe { CreateDesktopW(desktop_name.as_ptr(), null(), null(), 0,
        DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS, null()) };
    if desktop == 0 { return Err(format!("D07 创建私有桌面：{}",std::io::Error::last_os_error())); }
    let result = std::thread::spawn(move || -> Result<String, String> { unsafe {
        // Borrow the creation handle until both threads have joined. Opening a
        // second handle per worker leaked it while it was the current desktop.
        if SetThreadDesktop(desktop) == 0 { return Err("D07 连接自有桌面失败".into()); }
        if ImmDisableIME(GetCurrentThreadId()) == 0 { return Err("D07 提供者线程输入法隔离失败".into()); }
        let host = CreateWindowExW(WS_EX_TOOLWINDOW, wide("STATIC").as_ptr(), wide("D07 自有托盘宿主").as_ptr(),
            WS_POPUP, 0, 0, 360, 180, 0, 0, GetModuleHandleW(null()), null());
        if host == 0 { return Err("D07 创建自有宿主失败".into()); }
        let menus = Arc::new(AtomicUsize::new(0));
        let class=wide("HarborD07.OwnedNotification");
        let wc=WNDCLASSW{lpfnWndProc:Some(owned_proc),hInstance:GetModuleHandleW(null()),lpszClassName:class.as_ptr(),..zeroed()};
        if RegisterClassW(&wc)==0 && windows_sys::Win32::Foundation::GetLastError()!=1410 {
            DestroyWindow(host); return Err("D07 注册提供者窗口失败".into());
        }
        for index in 0..2 {
            let child = CreateWindowExW(0, class.as_ptr(), wide("D07 同名项目").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP, 10, 10+index*40, 260, 30, host, (100+index) as isize, GetModuleHandleW(null()), null());
            if child == 0 { DestroyWindow(host); return Err("D07 创建自有按钮失败".into()); }
            SetWindowLongPtrW(child,GWLP_USERDATA,Arc::as_ptr(&menus) as isize);
        }
        ShowWindow(host, SW_SHOWNOACTIVATE);
        SetForegroundWindow(host);
        SetActiveWindow(host);
        SetFocus(GetDlgItem(host, 100));
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = (|| {
                if SetThreadDesktop(desktop) == 0 { return Err("D07 消费线程桌面失败".to_owned()); }
                if ImmDisableIME(GetCurrentThreadId()) == 0 { return Err("D07 消费线程输入法隔离失败".into()); }
                let items = native::read_host(host).map_err(|e|e.to_string())?;
                if items.len()!=2 || items[0].identity==items[1].identity { return Err(format!("D07 同名身份未分离：{items:?}")); }
                consume(items)
            })();
            let _=tx.send(result);
        });
        let deadline=Instant::now()+Duration::from_secs(12);
        let answer=loop {
            let mut message:MSG=zeroed();
            while PeekMessageW(&mut message,0,0,0,PM_REMOVE)!=0 {
                TranslateMessage(&message); DispatchMessageW(&message);
            }
            match rx.try_recv() {
                Ok(r)=>break r,
                Err(std::sync::mpsc::TryRecvError::Disconnected)=>break Err("D07 消费者提前退出".into()),
                Err(_)=>{}
            }
            if Instant::now()>=deadline { break Err("D07 自有菜单消费者超过12秒".into()); }
            std::thread::sleep(Duration::from_millis(5));
        };
        let menu_count=menus.load(Ordering::SeqCst);
        DestroyWindow(host);
        worker.join().map_err(|_| "D07 消费者线程异常".to_owned())?;
        answer?;
        if menu_count!=1 { return Err(format!("D07 自有原菜单消费次数为{menu_count}")); }
        Ok(format!("{{\"same_name_identities\":2,\"original_menu_consumed\":{menu_count},\"private_desktop\":true,\"consumer_joined\":true}}"))
    }}).join().map_err(|_|"D07 自有提供者线程异常".to_owned())?;
    let closed = unsafe { CloseDesktop(desktop) };
    result.and_then(|report| if closed != 0 {Ok(report)} else {Err("D07 私有桌面未释放".into())})
}

pub fn native_self_check() -> Result<String, String> {
    with_owned_items(|items| {
        let first=items[0].identity.as_ref().ok_or("D07 第一项缺少身份")?;
        let second=items[1].identity.as_ref().ok_or("D07 第二项缺少身份")?;
        native::operate(second, Operation::Focus).map_err(|e|e.to_string())?;
        native::operate(second, Operation::ContextMenu).map_err(|e|e.to_string())?;
        let mut stale=first.clone(); stale.runtime.push(-999);
        if native::operate(&stale, Operation::ContextMenu).is_ok() { return Err("D07 失效身份调用成功".into()); }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_provider_identity_focus_and_original_menu() { super::native_self_check().unwrap(); }
}
