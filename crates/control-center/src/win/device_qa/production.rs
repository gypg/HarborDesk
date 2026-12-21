//! Public production window loop with an injected DeviceFacade, on an owned Desktop.
use super::*;
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
use windows_sys::Win32::UI::Input::Ime::ImmDisableIME;

struct Facade { script: Script, requests: Arc<AtomicUsize> }
unsafe extern "system" fn owned_window(h: HWND, data: LPARAM) -> BOOL {
    let mut class = [0u16; 128];
    let length = GetClassNameW(h, class.as_mut_ptr(), class.len() as i32);
    if String::from_utf16_lossy(&class[..length.max(0) as usize]) == "HarborDesk.ControlCenter.v1" {
        *(data as *mut HWND) = h;
        return 0;
    }
    1
}
impl DeviceFacade for Facade {
    fn request(&self, request: Request) -> Result<(), String> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        self.script.request(request)
    }
    fn try_results(&self) -> Vec<LoadResult> { self.script.try_results() }
}

unsafe fn click(h: HWND, id: i32) -> Result<(), String> {
    let child = GetDlgItem(h, id);
    let mut result = 0;
    check(child != 0 && SendMessageTimeoutW(child, BM_CLICK, 0, 0,
        SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, 1000, &mut result) != 0,
        "生产窗口控件点击未完成")
}
unsafe fn wait_text(h: HWND, needle: &str, seconds: u64) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let mut text = [0u16; 4096];
        let mut length = 0;
        check(SendMessageTimeoutW(GetDlgItem(h, BODY), WM_GETTEXT, text.len(), text.as_mut_ptr() as isize,
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, 1000, &mut length) != 0, "生产控件文本读取超时")?;
        let content = String::from_utf16_lossy(&text[..length.min(text.len() - 1)]);
        if content.contains(needle) { return Ok(content); }
        if Instant::now() >= deadline {
            return Err(format!("生产窗口未显示 {needle}：{content}"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn production_self_check() -> Result<String, String> {
    let name = wide(&format!("HarborD07Production-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos()));
    let desktop = unsafe { CreateDesktopW(name.as_ptr(), null(), null(), 0,
        DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS, null()) };
    check(desktop != 0, "无法创建生产复验桌面")?;
    let answer = std::thread::spawn(move || -> Result<String, String> {
        eprintln!("D07 production: window-thread-start");
        check(unsafe { SetThreadDesktop(desktop) } != 0, "生产窗口未连接独立桌面")?;
        check(unsafe { ImmDisableIME(GetCurrentThreadId()) } != 0, "生产复验线程输入法隔离失败")?;
        let requests = Arc::new(AtomicUsize::new(0));
        let observed_requests = requests.clone();
        let owner = unsafe { GetCurrentThreadId() };
        let driver = std::thread::spawn(move || -> Result<String, String> { unsafe {
            eprintln!("D07 production: driver-start");
            check(SetThreadDesktop(desktop) != 0, "生产驱动未连接独立桌面")?;
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut previous = -1;
            let h = loop {
                let mut h = 0;
                EnumThreadWindows(owner, Some(owned_window), (&mut h as *mut HWND) as LPARAM);
                if h != previous {
                    eprintln!("D07 production: owned HWND={h:#x}, visible={}, card-visible={}", IsWindowVisible(h), IsWindowVisible(GetDlgItem(h,12)));
                    previous = h;
                }
                if h != 0 && GetWindowThreadProcessId(h, std::ptr::null_mut()) == owner
                    && IsWindowVisible(h) != 0 && IsWindowVisible(GetDlgItem(h, 12)) != 0 { break h; }
                if Instant::now() >= deadline {
                    PostThreadMessageW(owner, WM_QUIT, 0, 0);
                    return Err("生产控制中心未在原3秒边界内出现".into());
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            eprintln!("D07 production: visible-window-ready");
            let result = (|| {
                let mut states = Vec::new();
                click(h, 12)?;
                eprintln!("D07 production: wifi-page");
                check(observed_requests.load(Ordering::SeqCst) == 0, "生产导航意外读取设备")?;
                for (label, needle) in [("wifi-success", "D07 注入网络"),
                    ("wifi-empty", "没有可见的 Wi-Fi 网络"), ("wifi-denied", "没有读取权限")] {
                    click(h, KICK)?;
                    wait_text(h, needle, 3)?;
                    eprintln!("D07 production: {label}");
                    states.push(format!("\"{label}\""));
                }
                click(h, KICK)?;
                // Real timer and unchanged FETCH_TIMEOUT=6 seconds. No clock injection.
                let at = Instant::now();
                wait_text(h, "6 秒", 8)?;
                eprintln!("D07 production: wifi-timeout");
                check(at.elapsed() >= FETCH_TIMEOUT, "生产超时提前于原6秒边界")?;
                states.push("\"wifi-timeout-six-seconds\"".into());
                click(h, 13)?;
                click(h, KICK)?;
                wait_text(h, "D07 注入耳机  ·  已连接", 3)?;
                eprintln!("D07 production: bluetooth-connected");
                states.push("\"classic-bluetooth-connected\"".into());
                click(h, KICK)?;
                let stale = wait_text(h, "上次成功读取", 3)?;
                check(stale.contains("D07 注入耳机"), "生产蓝牙失败丢失旧列表")?;
                states.push("\"classic-bluetooth-no-adapter-keeps-last\"".into());
                check(observed_requests.load(Ordering::SeqCst) == 6, "生产窗口显式请求数不是6")?;
                Ok(format!("{{\"production_entry\":\"run_visual_with_facade\",\"visible_on_private_desktop\":true,\"requests\":6,\"states\":[{}]}}", states.join(",")))
            })();
            eprintln!("D07 production: driver-result {result:?}");
            PostMessageW(h, WM_CLOSE, 0, 0);
            result
        }});
        let facade = Facade { requests, script: Script {
            outcomes: RefCell::new(VecDeque::from([
                Some(Outcome::Wifi(vec![WifiNetwork { ssid: "D07 注入网络".into(), signal: 87, secured: true, connected: true, known: true }])),
                Some(Outcome::Wifi(vec![])), Some(Outcome::Problem(Problem::Denied)), None,
                Some(Outcome::Bluetooth(vec![BtDevice { name: "D07 注入耳机".into(), connected: true, paired: true }])),
                Some(Outcome::Problem(Problem::NoAdapter)),
            ])), replies: RefCell::new(Vec::new()),
        }};
        eprintln!("D07 production: run-visual-with-facade");
        let window = super::super::run_visual_with_facade(None, Box::new(facade));
        eprintln!("D07 production: window-result {window:?}");
        let driven = driver.join().map_err(|_| "生产驱动线程异常".to_owned())?;
        window?;
        driven
    }).join().map_err(|_| "生产窗口线程异常".to_owned());
    let closed = unsafe { CloseDesktop(desktop) };
    check(closed != 0, "生产复验桌面未释放")?;
    answer?
}
