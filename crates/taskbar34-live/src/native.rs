//! Independent process panel: GUI callbacks never call Explorer synchronously.
use crate::{
    journal::{new_report, Lease},
    Controller, Error, Journal, Outcome, Phase, Shell,
};
use serde::Serialize;
use std::{
    cell::Cell,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub const CLASS: &str = "HarborDesk.TaskbarPreview.Live.v1";
pub const ORIGINAL: i32 = 7601;
pub const CURRENT: i32 = 7602;
pub const PREVIEW: i32 = 7603;
pub const RESTORE: i32 = 7604;
pub const REFRESH: i32 = 7605;
pub const STATUS: i32 = 7606;
pub const CLOSE: i32 = 7607;
pub const MODE: i32 = 7608;
const DONE: u32 = WM_APP + 61;
pub const FOCUS_ID: u32 = WM_APP + 62;
const CLOSE_TIMER: usize = 1;
enum Command {
    Refresh,
    Preview,
    Restore,
    Abandon,
    ShellRestarted,
    Close,
}
#[derive(Clone, Default, Serialize)]
struct View {
    original: Option<u32>,
    current: Option<u32>,
    phase: Option<Phase>,
    active: bool,
    outcome: Option<Outcome>,
    error_code: Option<&'static str>,
    setter_calls: u64,
    injected: bool,
    closed: bool,
}
type Mailbox = Arc<Mutex<Option<View>>>;
type Gate = Arc<Mutex<Option<HWND>>>;
fn publish(gate: &Gate, mailbox: &Mailbox, view: View) {
    *mailbox.lock().unwrap_or_else(|e| e.into_inner()) = Some(view);
    if let Some(hwnd) = *gate.lock().unwrap_or_else(|e| e.into_inner()) {
        unsafe {
            PostMessageW(hwnd, DONE, 0, 0);
        }
    }
}
fn view<S: Shell, J: Journal>(
    c: &Controller<S, J>,
    result: Result<Outcome, Error>,
    closed: bool,
) -> View {
    View {
        original: c.record().map(|r| r.original.flags),
        current: c.current.as_ref().map(|s| s.flags),
        phase: c.record().map(|r| r.phase),
        active: c.active(),
        outcome: result.ok(),
        error_code: result.err().map(|e| e.code),
        setter_calls: c.shell.setter_calls(),
        injected: c.shell.injected(),
        closed,
    }
}
fn start_worker<S: Shell, J: Journal, L: Lease>(
    c: Result<Controller<S, J>, Error>,
    mut lease: L,
    rx: mpsc::Receiver<Command>,
    gate: Gate,
    mailbox: Mailbox,
    injected: bool,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let c = lease.enter().and(c);
        let mut c = match c {
            Ok(c) => c,
            Err(e) => {
                // Invalid/future WAL and unavailable ownership remain visible.
                // This worker never constructs a write-capable controller.
                loop {
                    publish(
                        &gate,
                        &mailbox,
                        View {
                            error_code: Some(e.code),
                            injected,
                            ..View::default()
                        },
                    );
                    match rx.recv() {
                        Ok(Command::Close) | Err(_) => {
                            publish(
                                &gate,
                                &mailbox,
                                View {
                                    error_code: Some(e.code),
                                    injected,
                                    closed: true,
                                    ..View::default()
                                },
                            );
                            return;
                        }
                        _ => (),
                    }
                }
            }
        };
        let initial = c.inspect().map(|_| {
            if c.record().is_some_and(|r| r.phase == Phase::Yielded) {
                Outcome::Yielded
            } else if c.record().is_some() {
                Outcome::RecoveryPending
            } else {
                Outcome::NoPending
            }
        });
        publish(&gate, &mailbox, view(&c, initial, false));
        loop {
            let command = if c.active() {
                match rx.recv_timeout(Duration::from_millis(350)) {
                    Ok(cmd) => cmd,
                    Err(mpsc::RecvTimeoutError::Timeout) => Command::Refresh,
                    Err(_) => Command::Close,
                }
            } else {
                rx.recv().unwrap_or(Command::Close)
            };
            let closing = matches!(command, Command::Close);
            let result = match command {
                Command::Preview => c.preview(format!(
                    "live-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                )),
                Command::Restore => c.restore(true),
                Command::Abandon => c.abandon(),
                Command::Close => c.close(),
                Command::ShellRestarted => {
                    if c.active() {
                        c.yield_ownership()
                    } else {
                        Ok(Outcome::RecoveryPending)
                    }
                }
                Command::Refresh => c.inspect().map(|_| {
                    if c.active() {
                        Outcome::Previewing
                    } else if c.record().is_some_and(|r| r.phase == Phase::Yielded) {
                        Outcome::Yielded
                    } else if c.record().is_some() {
                        Outcome::RecoveryPending
                    } else {
                        Outcome::NoPending
                    }
                }),
            };
            publish(&gate, &mailbox, view(&c, result, closing));
            if closing {
                return;
            }
        }
    })
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
struct Panel {
    hwnd: HWND,
    font: HFONT,
    ready: bool,
    guard: Cell<bool>,
    busy: bool,
    closing: bool,
    view: View,
    original: Option<u32>,
    tx: mpsc::Sender<Command>,
    mailbox: Mailbox,
    gate: Gate,
    taskbar_created: u32,
    close_timed_out: bool,
}
impl Panel {
    fn send(&mut self, command: Command) {
        if self.busy && !matches!(command, Command::Close) {
            return;
        }
        self.busy = true;
        if self.tx.send(command).is_err() {
            self.view.error_code = Some("worker_stopped");
            self.busy = false;
        }
    }
    unsafe fn render(&self) {
        if !self.ready {
            return;
        }
        let flags = |v: Option<u32>| {
            v.map(|v| {
                format!(
                    "自动隐藏：{}；其他位 0x{:08X}",
                    if v & 1 != 0 { "开" } else { "关" },
                    v & !1
                )
            })
            .unwrap_or("正在读取／不可用".into())
        };
        set(
            self.hwnd,
            ORIGINAL,
            &format!("原状态　{}", flags(self.original)),
        );
        set(
            self.hwnd,
            CURRENT,
            &format!("当前状态　{}", flags(self.view.current)),
        );
        set(
            self.hwnd,
            MODE,
            if self.view.injected {
                "自有注入 Shell · 真实系统 setter 为 0"
            } else {
                "系统 AppBar · 明确开启才修改 · 只恢复自有自动隐藏位"
            },
        );
        let message = if self.closing {
            "正在条件恢复；关闭等待上限 5 秒，失败记录保留。"
        } else if self.busy {
            "正在复核 Explorer 与持久化状态…"
        } else if let Some(error) = self.view.error_code {
            error_text(error)
        } else {
            match self.view.outcome {
                Some(Outcome::Previewing) => {
                    "临时自动隐藏已开启；关闭窗口时条件恢复。用户改动后停止持有。"
                }
                Some(Outcome::AlreadyEnabled) => {
                    "原本已开启自动隐藏，本次没有修改，也不取得还原权。"
                }
                Some(Outcome::Restored | Outcome::AlreadyRestored) => {
                    "已还原自有自动隐藏位，当前其余状态保持。"
                }
                Some(Outcome::RecoveryPending) => {
                    "有中断记录。核对原状态后按还原明确恢复，或保留当前设置解除记录。重开不自动写入。"
                }
                Some(Outcome::Yielded) => {
                    "检测到外部改动／Explorer 更换，已让出；保留当前设置可解除记录。"
                }
                Some(Outcome::Acknowledged) => "已保留当前设置并解除旧记录。",
                _ => "读取完成。按“开启临时自动隐藏”才应用，刷新和重开均不自动写入。",
            }
        };
        set(self.hwnd, STATUS, message);
        let yielded = self.view.phase == Some(Phase::Yielded);
        let recovery = self.view.phase.is_some() && !self.view.active && !yielded;
        set(
            self.hwnd,
            PREVIEW,
            if recovery {
                "保留当前设置(&P)"
            } else {
                "开启临时自动隐藏(&P)"
            },
        );
        set(
            self.hwnd,
            RESTORE,
            if yielded {
                "保留当前设置(&R)"
            } else {
                "还原(&R)"
            },
        );
        EnableWindow(
            GetDlgItem(self.hwnd, PREVIEW),
            (!self.busy
                && !self.closing
                && (recovery
                    || (self.view.phase.is_none()
                        && self.view.current.is_some()
                        && self.view.error_code.is_none()))) as i32,
        );
        EnableWindow(
            GetDlgItem(self.hwnd, RESTORE),
            (!self.busy && !self.closing && self.view.phase.is_some()) as i32,
        );
        EnableWindow(
            GetDlgItem(self.hwnd, REFRESH),
            (!self.busy && !self.closing) as i32,
        );
        EnableWindow(GetDlgItem(self.hwnd, CLOSE), (!self.closing) as i32);
    }
    unsafe fn layout(&self) {
        if !self.ready {
            return;
        }
        let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
        let d = |v| v * dpi / 96;
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut rc);
        for (id, y, h) in [
            (MODE, 18, 32),
            (ORIGINAL, 62, 38),
            (CURRENT, 108, 38),
            (STATUS, 216, 100),
        ] {
            MoveWindow(
                GetDlgItem(self.hwnd, id),
                d(20),
                d(y),
                rc.right - d(40),
                d(h),
                1,
            );
        }
        for (id, x, w) in [
            (PREVIEW, 20, 190),
            (RESTORE, 220, 154),
            (REFRESH, 384, 90),
            (CLOSE, 484, 90),
        ] {
            MoveWindow(GetDlgItem(self.hwnd, id), d(x), d(163), d(w), d(38), 1);
        }
    }
    unsafe fn receive(&mut self) {
        let next = self
            .mailbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(next) = next {
            self.busy = false;
            if next.original.is_some() {
                self.original = next.original;
            } else if self.original.is_none() {
                self.original = next.current;
            }
            self.view = next;
            if self.view.closed && self.closing {
                KillTimer(self.hwnd, CLOSE_TIMER);
                DestroyWindow(self.hwnd);
            }
        }
    }
}
fn error_text(code: &str) -> &str {
    match code {
        "busy" => "另一预览进程持有锁；未写入系统。",
        "shell_unavailable" => "当前任务栏／Explorer 不可用，已停止修改；可刷新重试。",
        "explorer_changed" => "Explorer 身份已变化，已停止条件恢复。",
        "user_changed" | "state_raced" => "写前发现当前设置变化，停止本次写入。",
        "confirmation_timeout" => "未在时限内确认设置；保留恢复记录，不重试写入。",
        "journal_future" => "恢复文件版本较新，保留原文件；未写入系统。",
        "journal_invalid" | "journal_changed" => "恢复文件损坏或发生变化，保留原文件并停止写入。",
        "wal_write" => "恢复记录持久化失败，停止后续写入；请保留记录重开复核。",
        "reparse_rejected" => "事务目录或文件包含重解析点，已停止写入。",
        "storage_unavailable" | "storage_path" => "事务目录不可用，已停止写入。",
        "recovery_pending" => "请先处理待恢复记录。",
        _ => "操作未完成，恢复记录保留；请重开复核。",
    }
}
unsafe fn set(hwnd: HWND, id: i32, s: &str) {
    SetWindowTextW(GetDlgItem(hwnd, id), wide(s).as_ptr());
}
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(lp as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        // DefWindowProc performs the ordinary non-client/title initialization.
        // Returning TRUE here skips that work and can leave GetWindowText empty.
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if msg == FOCUS_ID {
        let f = GetFocus();
        return if GetParent(f) == hwnd {
            GetDlgCtrlID(f) as isize
        } else {
            0
        };
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel;
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    if !ptr.is_null() {
        // SetWindowText/EnableWindow/destruction may synchronously reenter.
        // Read only the guard's UnsafeCell until the outer state borrow ends.
        if (*ptr).guard.get() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        if msg == WM_NEXTDLGCTL {
            let f = if lp != 0 {
                wp as HWND
            } else {
                GetNextDlgTabItem(hwnd, GetFocus(), (wp != 0) as i32)
            };
            if f != 0 && GetParent(f) == hwnd && IsWindowEnabled(f) != 0 {
                SetFocus(f);
            }
            return 0;
        }
        if msg == WM_USER {
            let f = GetFocus();
            let id = if GetParent(f) == hwnd {
                GetDlgCtrlID(f)
            } else {
                0
            };
            let id = if [PREVIEW, RESTORE, REFRESH, CLOSE].contains(&id) {
                id
            } else {
                REFRESH
            };
            return (0x534b << 16) | id as isize;
        }
        let event = [
            WM_COMMAND,
            WM_CLOSE,
            WM_SIZE,
            DONE,
            WM_SETTINGCHANGE,
            WM_TIMER,
        ]
        .contains(&msg)
            || msg == (*ptr).taskbar_created;
        if event {
            if (*ptr).guard.replace(true) {
                return 0;
            }
            let p = &mut *ptr;
            match msg {
                WM_CLOSE => {
                    if !p.closing {
                        p.closing = true;
                        p.send(Command::Close);
                        SetTimer(hwnd, CLOSE_TIMER, 5000, None);
                    }
                }
                WM_TIMER if wp == CLOSE_TIMER && p.closing => {
                    p.close_timed_out = true;
                    KillTimer(hwnd, CLOSE_TIMER);
                    DestroyWindow(hwnd);
                }
                DONE => p.receive(),
                WM_SIZE => p.layout(),
                WM_COMMAND => {
                    let id = (wp & 0xffff) as i32;
                    if wp >> 16 == BN_CLICKED as usize
                        && lp == GetDlgItem(hwnd, id)
                        && IsWindowEnabled(lp) != 0
                        && !p.closing
                    {
                        match id {
                            PREVIEW => p.send(if p.view.phase.is_some() && !p.view.active {
                                Command::Abandon
                            } else {
                                Command::Preview
                            }),
                            RESTORE => p.send(Command::Restore),
                            REFRESH => p.send(Command::Refresh),
                            CLOSE => {
                                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                            }
                            _ => (),
                        }
                    }
                }
                _ => {
                    if !p.closing {
                        if msg == p.taskbar_created {
                            let _ = p.tx.send(Command::ShellRestarted);
                        } else if !p.busy {
                            p.send(Command::Refresh);
                        }
                    }
                }
            }
            if IsWindow(hwnd) != 0 {
                p.render();
            }
            p.guard.set(false);
            return 0;
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Owns this process's GUI pump. Invoke from the Dock's separate CLI process.
pub fn run<S: Shell, J: Journal, L: Lease>(
    controller: Result<Controller<S, J>, Error>,
    lease: L,
    report: Option<PathBuf>,
    injected: bool,
) -> Result<serde_json::Value, Error> {
    unsafe {
        windows_sys::Win32::UI::Input::Ime::ImmDisableIME(
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        );
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            ..std::mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(Error::new("register_window"));
        }
        let (tx, rx) = mpsc::channel();
        let gate = Arc::new(Mutex::new(None));
        let mailbox = Arc::new(Mutex::new(None));
        let mut p = Box::new(Panel {
            hwnd: 0,
            font: 0,
            ready: false,
            guard: Cell::new(false),
            busy: true,
            closing: false,
            view: View {
                injected,
                ..View::default()
            },
            original: None,
            tx,
            mailbox: mailbox.clone(),
            gate: gate.clone(),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            close_timed_out: false,
        });
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide("任务栏临时自动隐藏与还原").as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            640,
            400,
            0,
            0,
            module,
            (&mut *p as *mut Panel).cast(),
        );
        if hwnd == 0 {
            UnregisterClassW(class.as_ptr(), module);
            return Err(Error::new("create_window"));
        }
        p.hwnd = hwnd;
        *gate.lock().unwrap_or_else(|e| e.into_inner()) = Some(hwnd);
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 594 * dpi / 96,
            bottom: 330 * dpi / 96,
        };
        AdjustWindowRectExForDpi(&mut rc, style, 0, WS_EX_CONTROLPARENT, dpi as u32);
        SetWindowPos(
            hwnd,
            0,
            0,
            0,
            rc.right - rc.left,
            rc.bottom - rc.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        p.font = CreateFontW(
            -16 * dpi / 96,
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
            wide("Microsoft YaHei UI").as_ptr(),
        );
        for (id, text, button) in [
            (MODE, "模式", false),
            (ORIGINAL, "原状态", false),
            (CURRENT, "当前状态", false),
            (PREVIEW, "开启临时自动隐藏(&P)", true),
            (RESTORE, "还原(&R)", true),
            (REFRESH, "刷新(&F)", true),
            (CLOSE, "关闭(&C)", true),
            (STATUS, "正在读取…", false),
        ] {
            let child = CreateWindowExW(
                0,
                wide(if button { "BUTTON" } else { "STATIC" }).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD
                    | WS_VISIBLE
                    | if button {
                        WS_TABSTOP | BS_PUSHBUTTON as u32
                    } else {
                        0
                    },
                0,
                0,
                0,
                0,
                hwnd,
                id as HMENU,
                module,
                std::ptr::null(),
            );
            if child == 0 {
                DestroyWindow(hwnd);
                DeleteObject(p.font);
                UnregisterClassW(class.as_ptr(), module);
                return Err(Error::new("create_control"));
            }
            SendMessageW(child, WM_SETFONT, p.font as usize, 1);
        }
        p.ready = true;
        p.guard.set(true);
        p.layout();
        p.render();
        p.guard.set(false);
        let worker = start_worker(controller, lease, rx, gate.clone(), mailbox, injected);
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetFocus(GetDlgItem(hwnd, CLOSE));
        let mut msg: MSG = std::mem::zeroed();
        loop {
            if GetMessageW(&mut msg, 0, 0, 0) <= 0 {
                break;
            }
            if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                continue;
            }
            if !(WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message)
                || IsDialogMessageW(hwnd, &msg) == 0
            {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        *p.gate.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        // A stuck public Shell call is never terminated in Explorer. Leave WAL
        // intact; the independent process exits. Its worker holds the lease.
        if worker.is_finished() {
            let _ = worker.join();
        }
        DeleteObject(p.font);
        UnregisterClassW(class.as_ptr(), module);
        let value = serde_json::json!({"schema":1,"backend":if p.view.injected {"owned_injected_shell"} else {"system_appbar"},
            "closed":true,"close_timed_out":p.close_timed_out,"view":p.view,
            "real_setter_calls":if injected {Some(0)} else if p.close_timed_out {None} else {Some(p.view.setter_calls)},
            "setter_count_complete":!p.close_timed_out,
            "active_polling_ms":350,"idle_polling":false,"owns_message_pump":true,
            "class":CLASS,"control_ids":[7601,7602,7603,7604,7605,7606,7607,7608]});
        if let Some(path) = report {
            new_report(&path, &value)?;
        }
        if p.close_timed_out {
            return Err(Error::new("close_timeout"));
        }
        if let Some(code) = p.view.error_code {
            return Err(Error::new(code));
        }
        Ok(value)
    }
}
