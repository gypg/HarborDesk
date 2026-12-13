//! Standalone Win32 panel. IsDialogMessage provides ordinary Tab/Enter/Space;
//! Escape closes the panel and attempts only its owned isolated restoration.
use crate::{Backend, Controller, Error, Journal, Outcome};
use crate::{isolated::{FileBackend, OwnershipLock}, journal::FileJournal, system_read::{self, SystemState}};
use std::{path::PathBuf, sync::{Arc, Mutex}, cell::Cell};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

pub const CLASS: &str = "HarborDesk.TaskbarPreview.Development.v1";
pub const ORIGINAL: i32 = 7601;
pub const CURRENT: i32 = 7602;
pub const PREVIEW: i32 = 7603;
pub const RESTORE: i32 = 7604;
pub const REFRESH: i32 = 7605;
pub const STATUS: i32 = 7606;
pub const CLOSE: i32 = 7607;
pub const MODE: i32 = 7608;
const READ_DONE: u32 = WM_APP + 61;
/// Read-only, owned-window diagnostic: returns the focused child control ID.
/// GetGUIThreadInfo cannot inspect focus on a never-activated private desktop.
pub const FOCUS_ID: u32 = WM_APP + 62;
type Session = Controller<FileBackend, FileJournal>;
type Isolated = (FileBackend, FileJournal, OwnershipLock);

enum Mode {
    ReadOnly { querying: bool, latest: Option<Result<SystemState, Error>> },
    Isolated { controller: Session, _lock: OwnershipLock },
}

struct Panel {
    mode: Mode,
    original: Option<u32>,
    current: Option<u32>,
    error: Option<Error>,
    last_outcome: Option<Outcome>,
    message: String,
    hwnd: HWND,
    font: HFONT,
    reenter: Cell<bool>,
    controls_ready: bool,
    read_gate: Arc<Mutex<Option<HWND>>>,
    read_result: Arc<Mutex<Option<Result<SystemState, Error>>>>,
    taskbar_created: u32,
    trace_path: Option<PathBuf>,
    trace: Vec<&'static str>,
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

impl Panel {
    fn mark(&mut self, event: &'static str) {
        self.trace.push(event);
        if let Some(path) = &self.trace_path {
            let _ = crate::journal::atomic_json(path, &self.trace, "trace_write");
        }
    }
    fn refresh(&mut self) {
        match &mut self.mode {
            Mode::Isolated { controller, .. } => {
                match controller.backend.read() {
                    Ok(state) => {
                        self.current = Some(state.flags);
                        if self.original.is_none() { self.original = Some(state.flags); }
                        match controller.journal.load() {
                            Ok(Some(record)) => self.original = Some(record.original.flags),
                            Ok(None) => (),
                            Err(e) => self.error = Some(e),
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            Mode::ReadOnly { querying, .. } => {
                if *querying { return; }
                *querying = true;
                self.message = "正在读取系统任务栏；真实 setter 调用为 0。".into();
                let gate = Arc::clone(&self.read_gate);
                let result = Arc::clone(&self.read_result);
                std::thread::spawn(move || {
                    let state = system_read::read();
                    *result.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);
                    // Synchronizes destruction with posting. The worker never
                    // touches Panel memory or sends a synchronous GUI message.
                    let alive = gate.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(hwnd) = *alive { unsafe { PostMessageW(hwnd, READ_DONE, 0, 0); } }
                });
            }
        }
    }
    fn receive_read(&mut self) {
        let result = self.read_result.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(result) = result {
            if let Mode::ReadOnly { querying, latest } = &mut self.mode {
                *querying = false;
                *latest = Some(result);
            }
            match result {
                Ok(state) => {
                    self.current = Some(state.flags);
                    if self.original.is_none() { self.original = Some(state.flags); }
                    self.error = None;
                    self.message = "已验证系统 Explorer，当前为只读；预览仅在隔离后端可用。".into();
                }
                Err(e) => { self.error = Some(e); }
            }
        }
    }
    fn action(&mut self, id: i32) {
        if id == REFRESH { self.refresh(); return; }
        let result = match &mut self.mode {
            Mode::ReadOnly { .. } => Err(Error::new("read_only")),
            Mode::Isolated { controller, .. } => match id {
                PREVIEW => controller.preview(format!("native-{}-{}", std::process::id(),
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default().as_nanos())),
                RESTORE => controller.restore(),
                _ => return,
            }
        };
        match result {
            Ok(outcome) => {
                self.error = None;
                self.last_outcome = Some(outcome);
                self.message = match outcome {
                    Outcome::Previewing => "隔离预览已开启。还原或关闭窗口将只恢复自有 AUTOHIDE 位。",
                    Outcome::Restored => "自有自动隐藏位已还原；其余当前状态保持。",
                    Outcome::Unchanged => "状态无需更改；没有取得额外设置的所有权。",
                    Outcome::NoPending => "当前没有待还原的自有预览。",
                }.into();
            }
            Err(e) => self.error = Some(e),
        }
        self.refresh();
    }
    fn on_close(&mut self) {
        if matches!(self.mode, Mode::Isolated { .. }) { self.action(RESTORE); }
        *self.read_gate.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    unsafe fn render(&self) {
        if !self.controls_ready { return; }
        let flag_text = |value: Option<u32>| match value {
            Some(flags) => format!("自动隐藏：{}；完整状态 0x{flags:08X}；其他位 0x{:08X}",
                if flags & 1 != 0 { "开" } else { "关" }, flags & !1),
            None => "正在读取／不可用".into(),
        };
        set_text(self.hwnd, ORIGINAL, &format!("原状态　{}", flag_text(self.original)));
        set_text(self.hwnd, CURRENT, &format!("当前状态　{}", flag_text(self.current)));
        let mode = if matches!(self.mode, Mode::Isolated { .. }) {
            "隔离后端 · 只修改专用测试文件 · 真实系统写入 0"
        } else { "系统只读 · SHAppBarMessage(GETSTATE) · 真实系统写入 0" };
        set_text(self.hwnd, MODE, mode);
        let status = self.error.map(|e| e.to_string()).unwrap_or_else(|| self.message.clone());
        set_text(self.hwnd, STATUS, &status);
        let isolated = matches!(self.mode, Mode::Isolated { .. });
        let healthy = self.error.is_none();
        let pending = match &self.mode {
            Mode::Isolated { controller, .. } => controller.journal.path.exists(),
            _ => false,
        };
        EnableWindow(GetDlgItem(self.hwnd, PREVIEW), (isolated && healthy && !pending) as i32);
        EnableWindow(GetDlgItem(self.hwnd, RESTORE), (isolated && pending) as i32);
    }
    unsafe fn layout(&self) {
        if !self.controls_ready { return; }
        let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
        let d = |v: i32| v * dpi / 96;
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut rc);
        let width = rc.right - d(40);
        for (id, y, h) in [(MODE, 18, 32), (ORIGINAL, 62, 42), (CURRENT, 112, 42), (STATUS, 220, 90)] {
            MoveWindow(GetDlgItem(self.hwnd, id), d(20), d(y), width, d(h), 1);
        }
        for (id, x, w) in [(PREVIEW, 20, 162), (RESTORE, 194, 112), (REFRESH, 318, 98), (CLOSE, 428, 98)] {
            MoveWindow(GetDlgItem(self.hwnd, id), d(x), d(166), d(w), d(36), 1);
        }
    }
    fn report(&mut self) -> serde_json::Value {
        let (backend, pending, calls) = match &mut self.mode {
            Mode::ReadOnly { .. } => ("system_read_only", false, 0),
            Mode::Isolated { controller, .. } => ("isolated_file", controller.journal.path.exists(),
                controller.backend.state().map(|s| s.isolated_set_calls).unwrap_or(0)),
        };
        serde_json::json!({"schema":1,"backend":backend,"closed":true,
            "original_flags":self.original,"current_flags":self.current,
            "last_outcome":self.last_outcome,"error_code":self.error.map(|e|e.code),
            "wal_pending":pending,"isolated_set_calls":calls,"real_setter_calls":0,
            "class":CLASS,"control_ids":[7601,7602,7603,7604,7605,7606,7607,7608],
            "owns_message_pump":true,"idle_polling":false})
    }
}

unsafe fn set_text(hwnd: HWND, id: i32, value: &str) {
    SetWindowTextW(GetDlgItem(hwnd, id), wide(value).as_ptr());
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == FOCUS_ID {
        let focus = GetFocus();
        return if focus != 0 && GetParent(focus) == hwnd { GetDlgCtrlID(focus) as LRESULT } else { 0 };
    }
    if msg == WM_NEXTDLGCTL {
        let panel = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel;
        if !panel.is_null() && (*panel).reenter.get() { return 0; }
        let target = if lp != 0 { wp as HWND } else {
            GetNextDlgTabItem(hwnd, GetFocus(), (wp != 0) as i32)
        };
        if target != 0 && GetParent(target) == hwnd && IsWindowEnabled(target) != 0 {
            SetFocus(target);
        }
        return 0;
    }
    if msg == WM_USER { // DM_GETDEFID for IsDialogMessage on an ordinary window.
        let focus = GetFocus();
        let id = if GetParent(focus) == hwnd { GetDlgCtrlID(focus) } else { 0 };
        let default = if [PREVIEW,RESTORE,REFRESH,CLOSE].contains(&id) { id }
            else if IsWindowEnabled(GetDlgItem(hwnd,PREVIEW)) != 0 { PREVIEW } else { REFRESH };
        return (0x534b << 16) | default as LRESULT;
    }
    if msg == WM_NCCREATE {
        let create = &*(lp as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel;
    if msg == WM_NCDESTROY {
        if !ptr.is_null() { (*ptr).mark("nc_destroy_enter"); }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let result = DefWindowProcW(hwnd, msg, wp, lp);
        if !ptr.is_null() { (*ptr).mark("nc_destroy_returned"); }
        return result;
    }
    if !ptr.is_null() {
        let event = msg == WM_COMMAND || msg == WM_CLOSE || msg == READ_DONE || msg == WM_SIZE
            || msg == WM_DISPLAYCHANGE || msg == WM_SETTINGCHANGE || msg == (*ptr).taskbar_created;
        if event && !(*ptr).reenter.replace(true) {
            let panel = &mut *ptr;
            match msg {
                WM_CLOSE => {
                    panel.mark("close_enter");
                    panel.on_close();
                    panel.mark("restore_finished");
                    // Child destruction emits focus/enable notifications. Keep
                    // the action guard until the entire destruction completes;
                    // those notifications must not re-enable dying controls.
                    DestroyWindow(hwnd);
                    (*ptr).mark("destroy_returned");
                    (*ptr).reenter.set(false);
                    return 0;
                }
                WM_COMMAND => {
                    let id = (wp & 0xffff) as i32;
                    if wp >> 16 != BN_CLICKED as usize || lp != GetDlgItem(hwnd, id)
                        || ![PREVIEW,RESTORE,REFRESH,CLOSE].contains(&id) {
                        panel.reenter.set(false);
                        return 0;
                    }
                    if id == CLOSE {
                        panel.reenter.set(false);
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        return 0;
                    }
                    // Accept genuine BN_CLICKED from this panel's own child.
                    panel.action(id);
                }
                WM_SIZE => panel.layout(),
                READ_DONE => panel.receive_read(),
                _ => if matches!(panel.mode, Mode::ReadOnly { .. }) { panel.refresh(); },
            }
            panel.render();
            panel.reenter.set(false);
            return 0;
        } else if event { return 0; }
    }
    if msg == WM_DESTROY {
        if !ptr.is_null() { (*ptr).mark("destroy_post_quit"); }
        PostQuitMessage(0);
        if !ptr.is_null() { (*ptr).mark("quit_posted"); }
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Independent process entry point. A host should spawn this process without a
/// shell. The controller and event policy are reusable without owning WM_QUIT.
pub fn run(isolated: Option<Isolated>, report: Option<PathBuf>) -> Result<serde_json::Value, Error> {
    unsafe {
        // This panel contains labels and push buttons only. Disable per-thread
        // IME ownership before creating controls; it has no text input surface.
        windows_sys::Win32::UI::Input::Ime::ImmDisableIME(
            windows_sys::Win32::System::Threading::GetCurrentThreadId());
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module,
            lpszClassName: class.as_ptr(), hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH, ..std::mem::zeroed() };
        if RegisterClassW(&wc) == 0 { return Err(Error::new("register_window")); }
        let mut panel = Box::new(Panel {
            mode: match isolated {
                Some((backend, journal, lock)) => Mode::Isolated { controller: Controller::new(backend, journal), _lock: lock },
                None => Mode::ReadOnly { querying: false, latest: None },
            }, original: None, current: None, error: None, last_outcome: None,
            message: "隔离预览仅在明确点击后开始。".into(), hwnd: 0, font: 0,
            reenter: Cell::new(false), controls_ready: false,
            read_gate: Arc::new(Mutex::new(None)), read_result: Arc::new(Mutex::new(None)),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            trace_path: report.as_ref().map(|p|p.with_extension("trace.json")), trace: Vec::new(),
        });
        let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT, class.as_ptr(), wide("HarborDock · 任务栏").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT, CW_USEDEFAULT, 590, 370, 0, 0, module, (&mut *panel as *mut Panel).cast());
        if hwnd == 0 { UnregisterClassW(class.as_ptr(), module); return Err(Error::new("create_window")); }
        panel.hwnd = hwnd;
        *panel.read_gate.lock().unwrap_or_else(|e|e.into_inner()) = Some(hwnd);
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let mut client = RECT { left:0, top:0, right:566*dpi/96, bottom:324*dpi/96 };
        AdjustWindowRectExForDpi(&mut client, WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX, 0, WS_EX_CONTROLPARENT, dpi as u32);
        SetWindowPos(hwnd, 0, 0, 0, client.right-client.left, client.bottom-client.top, SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE);
        panel.font = CreateFontW(-16*dpi/96, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32, wide("Microsoft YaHei UI").as_ptr());
        let mut failed = false;
        for (id, text, button) in [(MODE,"模式",false),(ORIGINAL,"原状态",false),(CURRENT,"当前状态",false),
            (PREVIEW,"明确预览自动隐藏(&P)",true),(RESTORE,"还原(&R)",true),(REFRESH,"刷新(&F)",true),
            (CLOSE,"关闭(&C)",true),(STATUS,"状态",false)] {
            let child = CreateWindowExW(0, wide(if button {"BUTTON"} else {"STATIC"}).as_ptr(), wide(text).as_ptr(),
                WS_CHILD|WS_VISIBLE|if button {WS_TABSTOP|if id==PREVIEW {BS_DEFPUSHBUTTON as u32} else {BS_PUSHBUTTON as u32}} else {0 /* SS_LEFT */},
                0,0,0,0,hwnd,id as HMENU,module,std::ptr::null());
            if child == 0 { failed = true; break; }
            SendMessageW(child, WM_SETFONT, panel.font as usize, 1);
        }
        if failed {
            DestroyWindow(hwnd);
            if panel.font != 0 { DeleteObject(panel.font); }
            UnregisterClassW(class.as_ptr(), module);
            return Err(Error::new("create_control"));
        }
        panel.controls_ready = true;
        panel.refresh();
        // A previous crash is recovered before another preview becomes enabled.
        if matches!(panel.mode, Mode::Isolated { .. }) { panel.action(RESTORE); }
        panel.layout(); panel.render();
        panel.mark("controls_ready");
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetFocus(GetDlgItem(hwnd, if matches!(panel.mode, Mode::Isolated{..}) {PREVIEW} else {REFRESH}));
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut msg, 0, 0, 0);
            if result <= 0 { panel.mark("message_loop_exited"); break; }
            if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
                PostMessageW(hwnd, WM_CLOSE, 0, 0); continue;
            }
            // Route only keyboard messages through dialog translation. Lifecycle
            // and worker messages belong to this ordinary window's own pump.
            if !(WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message) || IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg); DispatchMessageW(&msg);
            }
        }
        if IsWindow(hwnd) != 0 { panel.on_close(); DestroyWindow(hwnd); }
        *panel.read_gate.lock().unwrap_or_else(|e|e.into_inner()) = None;
        panel.mark("report_begin");
        let value = panel.report();
        if panel.font != 0 { DeleteObject(panel.font); }
        UnregisterClassW(class.as_ptr(), module);
        if let Some(path) = report {
            crate::journal::new_report(&path, &value)?;
        }
        Ok(value)
    }
}
