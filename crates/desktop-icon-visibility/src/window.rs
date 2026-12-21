use crate::{
    model::{Session, ShellPort},
    store::{FileJournal, TargetLease},
};
use std::{cell::RefCell, path::Path};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, SetFocus, GetDoubleClickTime, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

pub const CLASS: &str = "HarborDesk.DesktopIcons.v1";
pub const HIDE: i32 = 0x5701;
pub const SHOW: i32 = 0x5702;
pub const RESTORE: i32 = 0x5703;
pub const REFRESH: i32 = 0x5704;
pub const CLOSE: i32 = 0x5705;
pub const STATUS: i32 = 0x5706;
pub const HELP: i32 = 0x5707;
pub const ENABLED:i32=0x5710;
pub const AUTO:i32=0x5711;
pub const INPUT:i32=0x5712;
pub const DOUBLE:i32=0x5713;
pub const DELAY:i32=0x5714;
pub const APPLY:i32=0x5715;
pub const DISABLE:i32=0x5716;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

struct App {
    session: Session<Box<dyn ShellPort>, FileJournal>,
    lease: Option<TargetLease>,
    lease_scope: Option<String>,
    fixture: bool,
    controls: Vec<(i32, HWND)>,
    font: HFONT,
    error: Option<String>,
    close_error: Option<String>,
    preferences: crate::policy::Store,
    policy: crate::policy::Policy,
    observer: Option<crate::policy_input::Observer>,
    initialized: bool,
    hwnd: HWND,
    guardian:Option<crate::guardian::Guardian>,
    profile:std::path::PathBuf,

}
impl App {
    unsafe fn refresh(&mut self) {
        let snapshot = match self.session.refresh() {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.clone());
                self.text(STATUS, &format!("当前不可操作：{error}"));
                self.enable(false);
                return;
            }
        };
        if self.lease.is_none() {
            let scope = self.lease_scope.clone().unwrap_or_else(|| {
                format!(
                    "native:{}:{}",
                    snapshot.target.session, snapshot.target.desktop
                )
            });
            match TargetLease::acquire(&scope) {
                Ok(lease) => self.lease = Some(lease),
                Err(error) => {
                    self.text(STATUS, &error);
                    self.enable(false);
                    return;
                }
            }
        }
        let visibility = if snapshot.hidden() {
            "隐藏"
        } else {
            "显示"
        };
        let mode = if self.fixture {
            "隔离夹具"
        } else {
            "Windows Shell"
        };
        let reason = self
            .session
            .blocked
            .as_ref()
            .or(self.error.as_ref())
            .unwrap_or(&self.session.notice);
        self.text(
            STATUS,
            &format!("{mode}：桌面图标{visibility}。\r\n{reason}"),
        );
        self.enable(true);
    }
    unsafe fn text(&self, id: i32, value: &str) {
        if let Some((_, hwnd)) = self.controls.iter().find(|(n, _)| *n == id) {
            SetWindowTextW(*hwnd, wide(value).as_ptr());
        }
    }
    unsafe fn enable(&self, available: bool) {
        for (id, hwnd) in &self.controls {
            let enabled = match *id {
                HIDE | SHOW => available && self.session.can_set(),
                RESTORE => available && (self.session.can_restore() || self.session.record.as_ref().is_some_and(|r|r.phase==crate::model::Phase::Prepared && crate::policy::ProofStore::open(&self.profile).is_ok_and(|p|p.record.as_ref()==Some(r)))),
                _ => true,
            };
            EnableWindow(*hwnd, enabled as i32);
        }
    }
    fn ensure_guard(&mut self)->Result<(),String>{if !self.fixture&&self.guardian.is_none(){self.guardian=Some(crate::guardian::Guardian::start(&self.profile,"desktop-icons-manager.exe",None)?);}Ok(())}
    unsafe fn policy_step(&mut self) -> Result<(),String> {
        if !self.preferences.value.enabled || self.preferences.blocked.is_some() {return Ok(());}
        self.ensure_guard()?;
        if self.session.blocked.is_some(){return Err(self.session.blocked.clone().unwrap());}
        if !self.initialized {
            self.initialized=true;
            let proof=crate::policy::ProofStore::open(&self.profile)?;
            if self.session.record.is_some() {
                if proof.record!=self.session.record {self.policy.suspend();return Err("旧手动事务保持原样；先点击恢复再启用策略".into());}
                if let Some(r)=self.session.record.clone().filter(|r|r.phase==crate::model::Phase::Prepared){
                    if self.session.port.recover_intent(&r,proof.origin.as_ref().ok_or("图标恢复原状态缺失")?,proof.prior_token)? {self.session.clear_proven_prepared()?;}else{return Err("准备事务的所有权证据不足".into());}
                }else{self.session.restore()?;}

            }
            if self.preferences.value.manually_hidden {self.policy_write(true,None)?;}
        }
        if self.session.record.as_ref().is_some_and(|r|r.phase==crate::model::Phase::Released) {
            self.policy.suspend();self.observer=None;
            let mut p=self.preferences.value.clone();p.enabled=false;
            self.preferences.save(p)?;self.load_preferences();
            return Err("外部图标选择/Explorer变化优先；策略暂停，需重新应用".into());
        }
        let (now,input,fullscreen)=self.session.port.policy_observation()?;
        let current=self.session.refresh()?;
        if let Some(a)=self.policy.tick(&self.preferences.value,current.hidden(),now,input,fullscreen){
            self.policy_write(a==crate::policy::Action::Hide,Some((a,input)))?;
        }
        if !self.preferences.value.blank_double_click {self.observer=None;}
        if !self.fixture && self.preferences.value.blank_double_click && self.observer.is_none(){self.observer=Some(crate::policy_input::Observer::start(self.hwnd)?);}
        Ok(())
    }
    unsafe fn policy_write(&mut self,hidden:bool,auto:Option<(crate::policy::Action,u32)>)->Result<(),String>{
        self.session.set_hidden(hidden)?;
        if let Some((a,i))=auto{self.policy.confirm(a,i);}
        Ok(())
    }
    unsafe fn load_preferences(&self){
        let p=&self.preferences.value;
        for (id,v) in [(ENABLED,p.enabled),(AUTO,p.auto_hide),(INPUT,p.restore_on_input),(DOUBLE,p.blank_double_click)] {if let Some((_,h))=self.controls.iter().find(|(n,_)|*n==id){SendMessageW(*h,BM_SETCHECK,if v{1u32}else{0u32} as usize,0);}}
        self.text(DELAY,&p.delay_seconds.to_string());
    }
    unsafe fn apply_preferences(&mut self)->Result<(),String>{
        let checked=|id|self.controls.iter().find(|(n,_)|*n==id).is_some_and(|(_,h)|SendMessageW(*h,BM_GETCHECK,0,0)==1u32 as isize);
        let mut buffer=[0u16;16];let h=self.controls.iter().find(|(n,_)|*n==DELAY).ok_or("缺少延时控件")?.1;
        let n=GetWindowTextW(h,buffer.as_mut_ptr(),16);
        let delay=String::from_utf16_lossy(&buffer[..n.max(0) as usize]).parse::<u32>().map_err(|_|"请输入 3–60 秒")?;
        let p=crate::policy::Preferences{enabled:checked(ENABLED),auto_hide:checked(AUTO),restore_on_input:checked(INPUT),blank_double_click:checked(DOUBLE),delay_seconds:delay,manually_hidden:self.preferences.value.manually_hidden};
        p.validate()?;
        // Policy proof must be readable before accepting any enabled writes.
        if p.enabled && !self.fixture {crate::policy_input::require_input()?;}
        if p.enabled{crate::policy::ProofStore::open(&self.profile)?;}
        if p.enabled && !self.fixture{self.ensure_guard()?;}
        self.preferences.save(p)?;self.policy.resume();self.initialized=false;self.observer=None;
        if !self.preferences.value.enabled {self.session.close()?;}
        self.policy_step()
    }
    unsafe fn action(&mut self, id: i32) {
        if self.lease.is_none() && matches!(id, HIDE | SHOW | RESTORE) {
            return;
        }
        if id==APPLY {self.error=self.apply_preferences().err();self.refresh();return;}
        if id==DISABLE {let mut p=self.preferences.value.clone();p.enabled=false;self.error=self.preferences.save(p).and_then(|_|self.session.close()).err();self.observer=None;self.policy.suspend();self.load_preferences();self.refresh();return;}
        if matches!(id,HIDE|SHOW|RESTORE){if let Err(e)=self.ensure_guard(){self.error=Some(e);self.refresh();return;}}
        let result = match id {
            HIDE => self.session.set_hidden(true),
            SHOW => self.session.set_hidden(false),
            RESTORE => {
                let proof=crate::policy::ProofStore::open(&self.profile);
                match (self.session.record.clone(),proof) {
                    (Some(r),Ok(p)) if r.phase==crate::model::Phase::Prepared && p.record.as_ref()==Some(&r)=> {
                        p.origin.as_ref().ok_or("图标恢复原状态缺失".into()).and_then(|o|self.session.port.recover_intent(&r,o,p.prior_token)).and_then(|proven|if proven{self.session.clear_proven_prepared()}else{Err("所有权证据不足，保留准备记录".into())})
                    }
                    _=>self.session.restore()
                }
            },
            REFRESH => Ok(()),
            _ => return,
        };
        self.error = result.err();
        if self.error.is_none() && matches!(id,HIDE|SHOW|RESTORE) {
            self.policy.resume();self.policy.auto_hidden=false;
            if self.preferences.value.enabled {
                let mut p=self.preferences.value.clone();p.manually_hidden=id==HIDE;
                self.error=self.preferences.save(p).err();
            }
        }
        self.refresh();
    }
    unsafe fn layout(&mut self, hwnd: HWND, rebuild_font: bool) {
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let scale = |n: i32| (n * dpi + 48) / 96;
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        let width = rect.right;
        let gap = scale(12);
        let full = (width - gap * 2).max(20);
        let half = (full - gap) / 2;
        for (id, child) in &self.controls {
            let (x, y, w, h) = match *id {
                HELP => (gap, gap, full, scale(54)),
                STATUS => (gap, scale(76), full, scale(80)),
                HIDE => (gap, scale(170), half, scale(34)),
                SHOW => (gap * 2 + half, scale(170), half, scale(34)),
                RESTORE => (gap, scale(216), full, scale(34)),
                REFRESH => (gap, scale(262), half, scale(34)),
                CLOSE => (gap * 2 + half, scale(262), half, scale(34)),
                ENABLED => (gap,scale(310),full,scale(28)),
                AUTO => (gap,scale(344),full,scale(28)),
                INPUT => (gap,scale(378),full,scale(28)),
                DOUBLE => (gap,scale(412),full,scale(28)),
                DELAY => (gap,scale(450),half,scale(30)),
                APPLY => (gap,scale(492),half,scale(34)),
                _ => (gap*2+half,scale(492),half,scale(34)),
            };
            MoveWindow(*child, x, y, w, h, 1);
        }
        if rebuild_font {
            let font = CreateFontW(
                -scale(16),
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32,
                wide("Segoe UI").as_ptr(),
            );
            if font != 0 {
                for (_, child) in &self.controls {
                    SendMessageW(*child, WM_SETFONT, font as usize, 1);
                }
                if self.font != 0 {
                    DeleteObject(self.font);
                }
                self.font = font;
            }
        }
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    if message == WM_DESTROY {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<App>;
        if !ptr.is_null() {
            if let Ok(mut app) = (&*ptr).try_borrow_mut() {
                app.observer = None;
            }
        }
        PostQuitMessage(0);
        return 0;
    }
    if message == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<App>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    // Shell COM may pump messages during an outgoing call. Reentrant timer or
    // command delivery must never borrow a second mutable App or start a second
    // transaction. No RefCell borrow escapes this callback.
    let Ok(mut app) = (&*ptr).try_borrow_mut() else {
        if message == WM_CLOSE {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            return 0;
        }
        if matches!(message, WM_TIMER | WM_COMMAND | WM_SIZE | WM_DPICHANGED) {
            return 0;
        }
        return DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        WM_CREATE => {
            app.hwnd=hwnd;
            for (id, text, button) in [
                (HIDE, "隐藏图标 (&H)", true), (SHOW, "显示图标 (&S)", true),
                (RESTORE, "恢复接管前状态 (&R)", true), (REFRESH, "刷新 (&F)", true), (CLOSE, "关闭 (&C)", true),
                (STATUS, "正在只读检查…", false),
                (HELP, "手动按钮立即操作；策略默认关闭，保存启用后随管理器恢复。\r\n延时 3–60 秒；外部选择优先，关闭按所有权恢复。", false),
                (ENABLED,"启用并保存策略",true),(AUTO,"空闲时自动隐藏（全屏时不触发）",true),
                (INPUT,"输入恢复自动隐藏；保留手动隐藏",true),(DOUBLE,"桌面空白双击切换；图标点击不触发",true),
                (DELAY,"5",false),(APPLY,"保存并应用策略",true),(DISABLE,"停用并恢复",true),
            ] {
                let child = CreateWindowExW(0, wide(if id==DELAY { "EDIT" } else if button { "BUTTON" } else { "STATIC" }).as_ptr(), wide(text).as_ptr(),
                    WS_CHILD | WS_VISIBLE | if matches!(id,ENABLED|AUTO|INPUT|DOUBLE) {WS_TABSTOP | BS_AUTOCHECKBOX as u32} else if button {WS_TABSTOP | BS_PUSHBUTTON as u32} else if id==DELAY {WS_BORDER|WS_TABSTOP|ES_NUMBER as u32} else {0},
                    0,0,10,10,hwnd,id as isize,GetModuleHandleW(std::ptr::null()),std::ptr::null());
                if child == 0 { return -1; }
                app.controls.push((id, child));
            }
            app.load_preferences();
            app.layout(hwnd, true);
            app.refresh();
            app.error=app.policy_step().err();
            SetTimer(hwnd, 1, 750, None);
            return 0;
        }
        WM_COMMAND if wparam >> 16 == BN_CLICKED as usize => {
            let id = (wparam & 0xffff) as i32;
            // Accept only a real, enabled child button belonging to this app.
            if app
                .controls
                .iter()
                .any(|(n, h)| *n == id && *h == lparam && IsWindowEnabled(*h) != 0)
            {
                if id == CLOSE {
                    drop(app);
                    SendMessageW(hwnd, WM_CLOSE, 0, 0);
                } else {
                    app.action(id);
                }
            }
            return 0;
        }
        crate::policy_input::CLICK => {
            if app.preferences.value.enabled {
                let x=lparam as u32 as i32;let y=((lparam as u64)>>32) as u32 as i32;
                if let Ok(s)=app.session.refresh(){
                    let blank=app.session.port.policy_hit(x,y).unwrap_or(false);
                    let p=app.preferences.value.clone();
                    if app.policy.press(&p,s.target.view_window,blank,x,y,wparam as u32,GetDoubleClickTime(),GetSystemMetrics(SM_CXDOUBLECLK)/2,GetSystemMetrics(SM_CYDOUBLECLK)/2) {
                        app.action(if s.hidden(){SHOW}else{HIDE});
                    }
                }
            }return 0;
        }
        WM_TIMER => {
            app.refresh();
            if let Err(e)=app.policy_step(){app.error=Some(e);app.refresh();}
            return 0;
        }
        WM_SIZE => {
            app.layout(hwnd, false);
            return 0;
        }
        WM_DPICHANGED => {
            if lparam != 0 {
                let r = &*(lparam as *const RECT);
                SetWindowPos(
                    hwnd,
                    0,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            app.layout(hwnd, true);
            return 0;
        }
        WM_GETMINMAXINFO if lparam != 0 => {
            let info = &mut *(lparam as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            info.ptMinTrackSize = POINT {
                x: 300 * dpi / 96,
                y: 590 * dpi / 96,
            };
            return 0;
        }
        WM_CLOSE => {
            KillTimer(hwnd, 1);
            app.observer=None;
            app.close_error = app.session.close().err();
            if app.close_error.is_some() || app.session.record.as_ref().is_some_and(|r|r.phase==crate::model::Phase::Prepared) {if let Some(g)=&mut app.guardian {g.handoff();}}
            drop(app);
            DestroyWindow(hwnd);
            return 0;
        }
        _ => {}
    }
    drop(app);
    DefWindowProcW(hwnd, message, wparam, lparam)
}

pub fn run(profile: &Path, fixture: Option<&Path>) -> Result<(), String> {
    run_inner(profile,fixture,None)
}
pub fn run_controlled(profile:&Path,port:Box<dyn ShellPort>)->Result<(),String>{
    crate::qa_native::verify_private()?;
    run_inner(profile,None,Some(port))
}
fn run_inner(profile: &Path, fixture: Option<&Path>, controlled:Option<Box<dyn ShellPort>>) -> Result<(), String> {
    let is_controlled=controlled.is_some();
    if fixture.is_some() || std::env::var_os("HARBOR_DESKTOP_ICONS_QA_DESKTOP").is_some() {
        prepare_fixture_thread()?;
    }
    let journal = FileJournal::open(profile)?;
    let port: Box<dyn ShellPort> = if let Some(port)=controlled {port} else if let Some(path) = fixture {
        #[cfg(feature = "qa-fixture")]
        {
            Box::new(crate::fixture::FileShell::open(path)?)
        }
        #[cfg(not(feature = "qa-fixture"))]
        {
            let _ = path;
            return Err("此二进制未启用夹具端口".into());
        }
    } else {
        Box::new(crate::shell::NativeShell::connect()?)
    };
    let lease_scope = fixture
        .map(|p| {
            p.canonicalize()
                .map(|p| format!("fixture:{}", p.to_string_lossy().to_lowercase()))
        })
        .transpose()
        .map_err(|e| e.to_string())?;
    let app = Box::new(RefCell::new(App {
        session: Session::open(port, journal)?,
        lease: None,
        lease_scope: if is_controlled {Some(format!("controlled49:{}",profile.display()))}else{lease_scope},
        fixture: fixture.is_some()||is_controlled,
        controls: Vec::new(),
        font: 0,
        error: None,
        close_error: None,
        preferences:crate::policy::Store::open(profile),
        policy:crate::policy::Policy::default(),observer:None,initialized:false,hwnd:0,guardian:None,profile:profile.to_path_buf(),
    }));
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of_val(&wc) as u32;
        wc.hInstance = instance;
        wc.lpfnWndProc = Some(procedure);
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(0, IDC_ARROW);
        wc.hbrBackground = (COLOR_WINDOW + 1) as HBRUSH;
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err("无法注册桌面图标管理窗口".into());
        }
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide(if fixture.is_some() {
                "桌面图标 · 隔离夹具"
            } else {
                "桌面图标"
            })
            .as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            540,
            640,
            0,
            0,
            instance,
            (&*app as *const RefCell<App>).cast(),
        );
        if hwnd == 0 {
            return Err(format!(
                "创建管理窗口失败: {}",
                std::io::Error::last_os_error()
            ));
        }
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetFocus(app.borrow().controls[3].1); // Refresh, never a destructive default action.
        let mut message: MSG = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == 0 {
                break;
            }
            if result < 0 {
                app.borrow_mut().close_error = Some("窗口消息循环失败".into());
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
                break;
            }
            if message.message == WM_KEYDOWN && message.wParam == VK_ESCAPE as usize {
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
                continue;
            }
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        // All child controls have been destroyed before releasing their font.
        if app.borrow().font != 0 {
            DeleteObject(app.borrow().font);
        }
    }
    let result = match app.borrow_mut().close_error.take() {
        Some(error) => Err(error),
        None => Ok(()),
    };
    result
}

/// Only an explicitly registered manager on its exact owned, never-input
/// desktop isolates its own IME thread, including read-only unavailable-Shell
/// tests. Unregistered launches retain ordinary IME behavior.
fn prepare_fixture_thread() -> Result<(), String> {
    use windows_sys::Win32::{
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::Input::Ime::ImmDisableIME,
    };
    let expected = std::env::var("HARBOR_DESKTOP_ICONS_QA_DESKTOP")
        .map_err(|_| "夹具端口需要显式登记自有私有桌面")?;
    if !registered_test_name(&expected)
    {
        return Err("夹具桌面登记格式无效".into());
    }
    unsafe fn name(handle: HDESK) -> Result<String, String> {
        let mut buffer = [0u16; 256];
        let mut needed = 0;
        if handle == 0
            || GetUserObjectInformationW(
                handle,
                UOI_NAME,
                buffer.as_mut_ptr().cast(),
                std::mem::size_of_val(&buffer) as u32,
                &mut needed,
            ) == 0
        {
            return Err("无法核实夹具桌面".into());
        }
        let end = buffer.iter().position(|v| *v == 0).ok_or("桌面名称过长")?;
        String::from_utf16(&buffer[..end]).map_err(|_| "桌面名称无效".into())
    }
    unsafe {
        let actual = name(GetThreadDesktop(GetCurrentThreadId()))?;
        let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if input == 0 {
            return Err("无法核实输入桌面".into());
        }
        let input_name = name(input);
        CloseDesktop(input);
        verify_test_registration(&expected, &actual, &input_name?)?;
        if ImmDisableIME(GetCurrentThreadId()) == 0 {
            return Err("无法隔离夹具线程输入法".into());
        }
    }
    Ok(())
}

fn registered_test_name(value: &str) -> bool {
    value.strip_prefix("HarborCaptureQA-").is_some_and(|suffix| {
        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn verify_test_registration(expected: &str, actual: &str, input: &str) -> Result<(), String> {
    if !registered_test_name(expected) || actual != expected || actual == input {
        return Err("拒绝在输入桌面或未登记桌面运行夹具".into());
    }
    Ok(())
}

#[cfg(test)]
mod registration_tests {
    use super::*;
    const OWN: &str = "HarborCaptureQA-0123456789abcdef0123456789abcdef";
    #[test]
    fn only_exact_owned_never_input_desktop_is_accepted() {
        assert!(verify_test_registration(OWN, OWN, "Default").is_ok());
        assert!(verify_test_registration(OWN, OWN, OWN).is_err());
        assert!(verify_test_registration(OWN, "HarborCaptureQA-ffffffffffffffffffffffffffffffff", "Default").is_err());
    }
    #[test]
    fn malformed_and_ordinary_names_are_rejected() {
        for name in ["Default", "HarborCaptureQA-", "HarborCaptureQA-0123456789abcdef0123456789abcdeg",
                     "HarborCaptureQA-0123456789abcdef0123456789abcdef0"] {
            assert!(!registered_test_name(name));
            assert!(verify_test_registration(name, name, "Default").is_err());
        }
    }
}

pub fn recover_guardian(profile:&Path)->Result<(),String>{
 unsafe{crate::policy_input::require_input()?;}
 let preferences=crate::policy::Store::open(profile);if let Some(e)=preferences.blocked{return Err(e);}
 let journal=FileJournal::open(profile)?;let proof=crate::policy::ProofStore::open(profile)?;
 let mut session=Session::open(crate::shell::NativeShell::connect()?,journal)?;
 if proof.record.is_some()&&proof.record==session.record {
   if let Some(record)=session.record.clone().filter(|r|r.phase==crate::model::Phase::Prepared) {
     if crate::shell::recover_prepared(&mut session.port,&record,proof.origin.as_ref().ok_or("图标恢复原状态缺失")?,proof.prior_token)? {
       session.clear_proven_prepared()?;
     }else{return Err("图标准备事务未满足恢复证据，保留原记录".into());}
   }else{session.restore()?;}
 }Ok(())
}
