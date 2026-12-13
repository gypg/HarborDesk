use super::*;
use windows_sys::Win32::{
    Foundation::*,
    System::{JobObjects::*, Threading::*},
    UI::WindowsAndMessaging::*,
};
pub(super) struct Child {
    job: HANDLE,
    process: HANDLE,
    profile: PathBuf,
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn quote(s: &str) -> String {
    // CommandLineToArgvW quoting, including trailing backslashes.
    let mut out = String::from("\"");
    let mut slash = 0;
    for c in s.chars() {
        if c == '\\' {
            slash += 1;
            continue;
        }
        if c == '"' {
            out.push_str(&"\\".repeat(slash * 2 + 1));
            out.push('"');
        } else {
            out.push_str(&"\\".repeat(slash));
            out.push(c);
        }
        slash = 0;
    }
    out.push_str(&"\\".repeat(slash * 2));
    out.push('"');
    out
}
impl Child {
    pub fn start(c: &Config, profile: &Path, url: &str) -> Result<Self, String> {
        let mut args = vec![
            c.browser.to_string_lossy().into_owned(),
            format!(
                "--user-data-dir={}",
                profile.join("browser-owned").display()
            ),
            "--no-first-run".into(),
            "--no-default-browser-check".into(),
            "--disable-sync".into(),
            "--disable-background-networking".into(),
            "--disable-component-update".into(),
            "--disable-breakpad".into(),
            "--disable-background-timer-throttling".into(),
            "--disable-renderer-backgrounding".into(),
            "--disable-backgrounding-occluded-windows".into(),
            "--disable-crash-reporter".into(),
            "--remote-debugging-port=0".into(),
            "--remote-debugging-address=127.0.0.1".into(),
            "--disable-features=msEdgeSidebarV2,msUndersideButton".into(),
            format!("--app={url}"),
        ];
        if c.headless {
            args.extend([
                "--headless=new".into(),
                "--enable-unsafe-swiftshader".into(),
            ]);
        }
        let mut command = wide(&args.iter().map(|s| quote(s)).collect::<Vec<_>>().join(" "));
        let app = wide(&c.browser.to_string_lossy());
        let cwd = wide(&profile.to_string_lossy());
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job == 0 {
                return Err("visual-job-create".into());
            }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const std::ffi::c_void,
                std::mem::size_of_val(&limits) as u32,
            ) == 0
            {
                CloseHandle(job);
                return Err("visual-job-limits".into());
            }
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of_val(&si) as u32;
            si.dwFlags = STARTF_USESHOWWINDOW;
            si.wShowWindow = SW_HIDE as u16;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            if CreateProcessW(
                app.as_ptr(),
                command.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                std::ptr::null(),
                cwd.as_ptr(),
                &si,
                &mut pi,
            ) == 0
            {
                CloseHandle(job);
                return Err(format!("visual-process-create: {}", GetLastError()));
            }
            if AssignProcessToJobObject(job, pi.hProcess) == 0 {
                TerminateProcess(pi.hProcess, 97);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                CloseHandle(job);
                return Err("visual-job-assign".into());
            }
            if ResumeThread(pi.hThread) == u32::MAX {
                TerminateJobObject(job, 97);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                CloseHandle(job);
                return Err("visual-process-resume".into());
            }
            CloseHandle(pi.hThread);
            Ok(Self {
                job,
                process: pi.hProcess,
                profile: profile.join("browser-owned"),
            })
        }
    }
    fn active(&self) -> u32 {
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            if QueryInformationJobObject(
                self.job,
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                std::mem::size_of_val(&info) as u32,
                std::ptr::null_mut(),
            ) == 0
            {
                return u32::MAX;
            }
            info.ActiveProcesses
        }
    }
    pub fn close(&mut self, budget: Duration) -> Value {
        if self.job == 0 {
            return json!({"already_closed":true});
        }
        let start = Instant::now();
        // Private, ephemeral DevTools endpoint from this explicitly owned browser profile.
        // Browser.close releases headless utility processes that have no top-level HWND.
        let (browser_close, browser_close_ack) = self.browser_close();
        // App windows receive a real external WM_CLOSE before any bounded fallback.
        unsafe extern "system" fn close_window(hwnd: HWND, job: isize) -> i32 {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process != 0 {
                let mut member = 0;
                if IsProcessInJob(process, job, &mut member) != 0 && member != 0 {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
                CloseHandle(process);
            }
            1
        }
        unsafe {
            EnumWindows(Some(close_window), self.job);
        }
        while self.active() != 0 && start.elapsed() < budget {
            thread::sleep(Duration::from_millis(30));
        }
        let natural = self.active() == 0;
        let remaining_before_fallback = if natural { json!([]) } else { self.remaining() };
        unsafe {
            if !natural {
                TerminateJobObject(self.job, 98);
                WaitForSingleObject(self.process, 2000);
            }
        }
        let end = Instant::now();
        while self.active() != 0 && end.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(20));
        }
        let active = self.active();
        let mut code = 0;
        unsafe {
            GetExitCodeProcess(self.process, &mut code);
            CloseHandle(self.process);
            CloseHandle(self.job);
        }
        self.process = 0;
        self.job = 0;
        json!({"natural":natural,"exit_code":code,"job_active_processes":active,"close_ms":start.elapsed().as_millis(),"browser_close_sent":browser_close,"browser_close_ack":browser_close_ack,"remaining_before_fallback":remaining_before_fallback})
    }
    fn remaining(&self) -> Value {
        unsafe {
            let mut buf = vec![0usize; 258];
            let mut rows = Vec::new();
            if QueryInformationJobObject(
                self.job,
                JobObjectBasicProcessIdList,
                buf.as_mut_ptr().cast(),
                (buf.len() * std::mem::size_of::<usize>()) as u32,
                std::ptr::null_mut(),
            ) != 0
            {
                let count = *((buf.as_ptr().cast::<u32>()).add(1)) as usize;
                for pid in buf.iter().skip(1).take(count.min(256)) {
                    let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, *pid as u32);
                    let mut name = vec![0u16; 32768];
                    let mut size = name.len() as u32;
                    let mut exit = 0;
                    let mut path = String::new();
                    if p != 0 {
                        QueryFullProcessImageNameW(p, 0, name.as_mut_ptr(), &mut size);
                        path = String::from_utf16_lossy(&name[..size as usize]);
                        GetExitCodeProcess(p, &mut exit);
                        CloseHandle(p);
                    }
                    rows.push(json!({"pid":pid,"image":path,"exit_code":exit}));
                }
            }
            json!(rows)
        }
    }
    fn browser_close(&self) -> (bool, Value) {
        use windows_sys::Win32::Networking::WinHttp::*;
        let Ok(meta) = fs::metadata(self.profile.join("DevToolsActivePort")) else {
            return (false, json!({"confirmed":false,"reason":"owned-CDP-unavailable"}));
        };
        if meta.len() > 4096 {
            return (false, json!({"confirmed":false,"reason":"owned-CDP-unavailable"}));
        }
        let Ok(text) = fs::read_to_string(self.profile.join("DevToolsActivePort")) else {
            return (false, json!({"confirmed":false,"reason":"owned-CDP-unavailable"}));
        };
        let mut lines = text.lines();
        let Some(port) = lines
            .next()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|p| *p > 0)
        else {
            return (false, json!({"confirmed":false,"reason":"owned-CDP-unavailable"}));
        };
        let Some(path) = lines.next().filter(|s| {
            s.starts_with("/devtools/browser/")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-'))
        }) else {
            return (false, json!({"confirmed":false,"reason":"owned-CDP-unavailable"}));
        };
        unsafe {
            let agent = wide("HarborMusic50Visual/1");
            let host = wide("127.0.0.1");
            let method = wide("GET");
            let path = wide(path);
            let session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            );
            if session.is_null() {
                return (false, json!({"confirmed":false,"reason":"owned-CDP-unavailable"}));
            }
            WinHttpSetTimeouts(session, 500, 500, 500, 500);
            let conn = WinHttpConnect(session, host.as_ptr(), port, 0);
            if conn.is_null() {
                WinHttpCloseHandle(session);
                return (false, json!({"confirmed":false,"reason":"owned-CDP-unavailable"}));
            }
            let request = WinHttpOpenRequest(
                conn,
                method.as_ptr(),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
            );
            let mut good = false;
            let mut acknowledgement = json!({"confirmed":false,"reason":"send-not-completed"});
            if !request.is_null() {
                if WinHttpSetOption(
                    request,
                    WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET,
                    std::ptr::null(),
                    0,
                ) != 0
                    && WinHttpSendRequest(request, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0)
                        != 0
                    && WinHttpReceiveResponse(request, std::ptr::null_mut()) != 0
                {
                    let ws = WinHttpWebSocketCompleteUpgrade(request, 0);
                    if !ws.is_null() {
                        let message = br#"{"id":1,"method":"Browser.close"}"#;
                        good = WinHttpWebSocketSend(
                            ws,
                            WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE,
                            message.as_ptr().cast(),
                            message.len() as u32,
                        ) == 0;
                        if good {
                            // Send completion only means WinHTTP accepted the frame. Closing
                            // the websocket immediately can discard Browser.close before the
                            // headless browser consumes it. Keep it open for the bounded reply.
                            let mut buffer = [0u8; 4096];
                            let mut received = 0;
                            let mut kind = WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE;
                            let status = WinHttpWebSocketReceive(ws, buffer.as_mut_ptr().cast(),
                                buffer.len() as u32, &mut received, &mut kind);
                            let response = &buffer[..(received as usize).min(buffer.len())];
                            let reply = serde_json::from_slice::<Value>(response).ok();
                            let confirmed = status == 0 && (kind == WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE
                                || reply.as_ref().is_some_and(|value| value["id"] == 1 && value["result"].is_object()));
                            acknowledgement = json!({"confirmed":confirmed,"status":status,"buffer_type":kind,
                                "bytes":received,"response":String::from_utf8_lossy(response)});
                        }
                        WinHttpCloseHandle(ws);
                    }
                }
                WinHttpCloseHandle(request);
            }
            WinHttpCloseHandle(conn);
            WinHttpCloseHandle(session);
            (good, acknowledgement)
        }
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        if self.job != 0 {
            self.close(Duration::from_secs(1));
        }
    }
}
