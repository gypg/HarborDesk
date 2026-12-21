//! D07 原问题复验：同一个隐藏控制中心使用生产 action/poll/render。
use super::*;
use crate::devices::DeviceFacade;
use harbor_radio_panel::model::{Problem, Request, FETCH_TIMEOUT};
use std::{cell::RefCell, collections::VecDeque, time::Duration};
mod observe;
pub use observe::observe_devices;
mod production;
pub use production::production_self_check;

struct Script {
    outcomes: RefCell<VecDeque<Option<Outcome>>>,
    replies: RefCell<Vec<LoadResult>>,
}
impl DeviceFacade for Script {
    fn request(&self, r: Request) -> Result<(), String> {
        if let Some(outcome) = self.outcomes.borrow_mut().pop_front().flatten() {
            self.replies.borrow_mut().push(LoadResult { page:r.page, generation:r.generation, outcome });
        }
        Ok(())
    }
    fn try_results(&self) -> Vec<LoadResult> { std::mem::take(&mut self.replies.borrow_mut()) }
}
struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0); }
        APP.with(|slot| slot.borrow_mut().take());
    }
}
fn check(value: bool, why: &str) -> Result<(), String> {
    if value { Ok(()) } else { Err(format!("D07 控制中心复验：{why}")) }
}
fn body(h: HWND) -> String {
    let mut text = [0u16; 4096];
    let length = unsafe { GetWindowTextW(GetDlgItem(h, BODY), text.as_mut_ptr(), text.len() as i32) };
    String::from_utf16_lossy(&text[..length.max(0) as usize])
}
pub fn device_self_check() -> Result<(), String> {
    let h = create_mode(true, None, true)?;
    let _window = Window(h);
    app(|a| {
        a.fixture = false;
        a.worker = Some(Box::new(Script {
            outcomes: RefCell::new(VecDeque::from([
                Some(Outcome::Wifi(vec![WifiNetwork {ssid:"D07 注入网络".into(), signal:87, secured:true, connected:true, known:true}])),
                Some(Outcome::Wifi(vec![])),
                Some(Outcome::Problem(Problem::Denied)),
                None,
                Some(Outcome::Bluetooth(vec![BtDevice { name:"D07 注入耳机".into(), connected:true, paired:true }])),
                Some(Outcome::Problem(Problem::NoAdapter)),
            ])), replies:RefCell::new(Vec::new()),
        }));
    });
    action(h, 12);
    check(app(|a| a.requests) == Some(0), "导航意外触发读取")?;
    for expected in ["D07 注入网络", "没有可见的 Wi-Fi 网络", "没有读取权限"] {
        action(h, KICK); poll(h);
        let view = app(|a| a.model.view()).unwrap();
        check(format!("{} {}", view.summary, body(h)).contains(expected), expected)?;
    }
    action(h, KICK);
    app(|a| { a.model.radio.poll_timeout(Page::Wifi, Instant::now() + FETCH_TIMEOUT); });
    render(h);
    check(body(h).contains("6 秒"), "超时没有进入现有原生文本控件")?;
    action(h, 13); action(h, KICK); poll(h);
    check(body(h).contains("D07 注入耳机  ·  已连接"), "经典蓝牙连接状态未进入控件")?;
    action(h, KICK); poll(h);
    check(body(h).contains("上次成功读取") && body(h).contains("D07 注入耳机"), "蓝牙错误丢失上次设备")?;
    check(app(|a| a.requests) == Some(6), "显式读取次数发生变化")?;
    check(unsafe { IsWindowVisible(h) } == 0, "验收窗口意外显示")?;
    Ok(())
}

/// 自有 HWND 的真实 UIA 读回经由本控制中心筛选、收藏和动作消费者。
pub fn native_device_self_check() -> Result<String, String> {
    harbor_tray_bridge::with_owned_items(|items| {
        let h = create_mode(true, None, true)?;
        let _window = Window(h);
        app(|a| {
            a.fixture = false;
            a.tray.finish_native(Ok(items));
            a.bookmarks.saved = vec![("D07 同名项目".into(), 2)];
            a.bookmarks.view = true;
        });
        action(h, 14);
        text(h, tray_page::FILTER, "同名");
        render(h);
        check(unsafe{SendMessageW(GetDlgItem(h,tray_page::LIST),LB_GETCOUNT,0,0)}==1, "常用过滤没有只保留第二项")?;
        let mut caption=[0u16;512];
        let length=unsafe{GetWindowTextW(GetDlgItem(h,tray_page::DETAIL),caption.as_mut_ptr(),512)};
        check(String::from_utf16_lossy(&caption[..length.max(0) as usize]).contains("同名第 2 项"), "过滤后同名身份降为第一项")?;
        for operation in [harbor_tray_bridge::Operation::Focus, harbor_tray_bridge::Operation::ContextMenu] {
            tray_page::native_action(h, operation);
            let deadline=Instant::now()+Duration::from_secs(3);
            while app(|a|a.tray_action.busy())==Some(true) && Instant::now()<deadline {
                poll(h); std::thread::sleep(Duration::from_millis(5));
            }
            let note=app(|a|a.note.clone()).flatten().unwrap_or_default();
            check(!app(|a|a.tray_action.busy()).unwrap_or(true), "原生消费者没有完成")?;
            check(note.contains(if operation==harbor_tray_bridge::Operation::Focus {"已聚焦"}else{"已接受"}), &note)?;
        }
        // 成功名称快照但无 live identity 的收藏项不能调用旧对象。
        app(|a|a.tray.finish(Ok(vec![])));
        render(h);
        tray_page::native_action(h, harbor_tray_bridge::Operation::ContextMenu);
        check(app(|a|!a.tray_action.busy())==Some(true), "缺失收藏项启动了原生操作")?;
        check(app(|a|a.note.as_ref().is_some_and(|s|s.contains("没有当前可操作身份")))==Some(true), "缺失身份没有明确状态")?;
        check(unsafe{IsWindowVisible(h)}==0, "原生消费者窗口意外显示")?;
        Ok(())
    })
}

/// Exercise the production message dispatcher and LISTBOX subclass on the
/// provider's never-input desktop. Each mode consumes exactly one real HMENU.
pub fn native_input_self_check() -> Result<String, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardState, SetKeyboardState, GetFocus, VK_APPS, VK_CONTROL, VK_F10, VK_SHIFT,
    };
    let mut reports = Vec::new();
    for mode in ["right-click", "menu-key", "shift-f10", "ctrl-o"] {
        let report = harbor_tray_bridge::with_owned_items(move |items| {
            let h = create_mode(true, None, true)?;
            let _window = Window(h);
            app(|a| {
                a.fixture = false;
                a.tray.finish_native(Ok(items));
                a.bookmarks.saved = vec![("D07 同名项目".into(), 2)];
                a.bookmarks.view = true;
            });
            action(h, 14);
            text(h, tray_page::FILTER, "同名");
            render(h);
            let list = unsafe { GetDlgItem(h, tray_page::LIST) };
            // Visibility and focus are real on this private Desktop; it never
            // becomes the interactive input desktop.
            unsafe { ShowWindow(h, SW_SHOWNOACTIVATE); SetFocus(list); }
            check(unsafe { GetFocus() } == list, "输入入口的列表没有真实焦点")?;
            check(unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) } == 1, "输入入口没有保留同名第二项")?;
            let mut previous = [0u8; 256];
            check(unsafe { GetKeyboardState(previous.as_mut_ptr()) } != 0, "读取测试线程按键状态失败")?;
            let mut keys = [0u8; 256];
            let key = match mode {
                "menu-key" => VK_APPS,
                "shift-f10" => { keys[VK_SHIFT as usize] = 0x80; VK_F10 },
                "ctrl-o" => { keys[VK_CONTROL as usize] = 0x80; 79 },
                _ => 0,
            };
            check(unsafe { SetKeyboardState(keys.as_ptr()) } != 0, "设置私有线程按键状态失败")?;
            let handled = unsafe {
                if mode == "right-click" {
                    let mut rect: RECT = zeroed();
                    GetWindowRect(list, &mut rect);
                    let point = (((rect.top + 12) as u16 as u32) << 16 | (rect.left + 12) as u16 as u32) as LPARAM;
                    SendMessageW(list, WM_CONTEXTMENU, list as usize, point);
                    true
                } else {
                    let message = MSG { hwnd: list,
                        message: if mode == "shift-f10" { WM_SYSKEYDOWN } else { WM_KEYDOWN },
                        wParam: key as usize, ..zeroed() };
                    tray_page::dispatch_key(h, &message)
                }
            };
            let restored = unsafe { SetKeyboardState(previous.as_ptr()) } != 0;
            check(handled && restored, "生产入口未消费或按键状态未恢复")?;
            let wait = || -> Result<(), String> {
                let deadline = Instant::now() + Duration::from_secs(3);
                while app(|a| a.tray_action.busy()) == Some(true) && Instant::now() < deadline {
                    poll(h);
                    std::thread::sleep(Duration::from_millis(5));
                }
                check(app(|a| !a.tray_action.busy()) == Some(true), "输入入口原生消费者超过原3秒边界")?;
                let note = app(|a| a.note.clone()).flatten().unwrap_or_default();
                check(note.contains("已接受") || note.contains("已聚焦"), &note)
            };
            wait()?;
            if mode == "ctrl-o" {
                check(app(|a| a.note.as_ref().is_some_and(|s| s.contains("已聚焦"))) == Some(true), "Ctrl+O没有达到生产焦点消费者")?;
                tray_page::native_action(h, harbor_tray_bridge::Operation::ContextMenu);
                wait()?;
            }
            Ok(())
        })?;
        reports.push(format!("{{\"input\":\"{mode}\",\"provider\":{report}}}"));
    }
    Ok(format!("{{\"inputs\":[{}]}}", reports.join(",")))
}

#[cfg(test)]
mod tests {
    #[test]
    fn injected_wifi_four_results_and_classic_bluetooth_use_real_controls() {
        super::super::g2_test_thread::prepare_registered().unwrap();
        super::device_self_check().unwrap();
    }
    #[test]
    fn real_owned_tray_identity_favorites_focus_and_menu_reach_consumer() {
        super::native_device_self_check().unwrap();
    }
    #[test]
    fn production_right_click_menu_key_shift_f10_and_ctrl_o_reach_original_provider() {
        super::native_input_self_check().unwrap();
    }
}
