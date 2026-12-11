//! Real Win32 tests. Every window is hidden on a newly created private desktop.
use super::*;
use std::{
    fs,
    io::Write,
    mem::{forget, zeroed},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Barrier,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS},
    System::{
        StationsAndDesktops::{
            CloseDesktop, CreateDesktopW, OpenDesktopW, SetThreadDesktop, DESKTOP_CREATEWINDOW,
            DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
        },
        Threading::{
            CreateSemaphoreW, GetCurrentProcess, GetProcessHandleCount, ReleaseSemaphore,
            CREATE_NO_WINDOW, SEMAPHORE_MODIFY_STATE,
        },
    },
    UI::{
        Input::Ime::ImmDisableIME,
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, GetForegroundWindow, IsWindowVisible,
            PeekMessageW, SendMessageW, MSG, PM_REMOVE, WM_CLOSE, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

/// The thread is joined before closing its desktop, including assertion failures.
/// IME is disabled only on this new, hidden test thread before creating windows.
fn private<T: Send + 'static>(action: impl FnOnce() -> T + Send + 'static) -> T {
    private_desktop(None, move |_| action())
}

fn private_desktop<T: Send + 'static>(
    shared: Option<String>,
    action: impl FnOnce(String) -> T + Send + 'static,
) -> T {
    let before = unsafe { GetForegroundWindow() };
    let new_name = format!(
        "HarborPermitQA-{}-{}",
        unsafe { GetCurrentProcessId() },
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    );
    let (desktop, result) = thread::spawn(move || unsafe {
        let access = DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS;
        let name = shared.as_ref().unwrap_or(&new_name);
        let desktop = if shared.is_some() {
            assert!(name.starts_with("HarborPermitQA-"));
            OpenDesktopW(wide(name).as_ptr(), 0, 0, access)
        } else {
            CreateDesktopW(wide(name).as_ptr(), null(), null(), 0, access, null())
        };
        assert_ne!(
            desktop,
            0,
            "open/create private desktop: {}",
            GetLastError()
        );
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_ne!(SetThreadDesktop(desktop), 0, "SetThreadDesktop failed");
            assert_ne!(
                ImmDisableIME(GetCurrentThreadId()),
                0,
                "ImmDisableIME failed"
            );
            action(name.clone())
        }));
        (desktop, result)
    })
    .join()
    .expect("private test thread panicked outside its cleanup guard");
    assert_ne!(unsafe { CloseDesktop(desktop) }, 0, "CloseDesktop failed");
    let after = unsafe { GetForegroundWindow() };
    println!(
        "PERMIT_METRIC {{\"foreground_unchanged\":{}}}",
        before == after
    );
    assert_eq!(
        before, after,
        "input desktop foreground changed during private test"
    );
    match result {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

struct Window(isize);
impl Window {
    fn new() -> Self {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                wide("STATIC").as_ptr(),
                wide("HarborPermitQA hidden fixture").as_ptr(),
                WS_POPUP,
                0,
                0,
                32,
                32,
                0,
                0,
                0,
                null(),
            )
        };
        assert_ne!(hwnd, 0, "CreateWindowExW: {}", unsafe { GetLastError() });
        assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
        Self(hwnd)
    }
    fn destroy(&mut self) {
        assert_ne!(unsafe { DestroyWindow(self.0) }, 0, "DestroyWindow failed");
        self.0 = 0;
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        if self.0 != 0 {
            assert_ne!(
                unsafe { DestroyWindow(self.0) },
                0,
                "fixture cleanup failed"
            );
        }
    }
}

/// Consumer is transferred to Permit; producer is an independently owned handle.
fn semaphore(initial: i32) -> (isize, Owned) {
    let consumer = Owned(unsafe { CreateSemaphoreW(null(), initial, 1, null()) });
    assert_ne!(consumer.0, 0);
    let producer = duplicate(consumer.0, 0, DUPLICATE_SAME_ACCESS);
    let raw = consumer.0;
    forget(consumer);
    (raw, producer)
}
fn duplicate(raw: isize, access: u32, options: u32) -> Owned {
    let mut copy = 0;
    assert_ne!(
        unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                raw,
                GetCurrentProcess(),
                &mut copy,
                access,
                0,
                options,
            )
        },
        0
    );
    Owned(copy)
}
fn release(producer: &Owned) {
    assert_ne!(
        unsafe { ReleaseSemaphore(producer.0, 1, std::ptr::null_mut()) },
        0
    );
}
fn is_open(raw: isize) -> bool {
    let mut flags = 0;
    unsafe { GetHandleInformation(raw, &mut flags) != 0 }
}
fn handles(permit: &Permit) -> [isize; 3] {
    let resources = lock(&permit.inner.resources);
    let resources = resources.as_ref().expect("live resources");
    [resources.latency.0, resources.stop.0, resources.request.0]
}
fn handle_count() -> u32 {
    let mut count = 0;
    assert_ne!(
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) },
        0
    );
    count
}
fn until(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(
            start.elapsed() < Duration::from_millis(1800),
            "condition timeout"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn pop_ready(hwnd: isize) -> Option<MSG> {
    let mut message: MSG = unsafe { zeroed() };
    if unsafe { PeekMessageW(&mut message, hwnd, READY_MSG, READY_MSG, PM_REMOVE) } != 0 {
        assert_eq!(message.hwnd, hwnd);
        assert_eq!(message.message, READY_MSG);
        assert_eq!(message.lParam, 0);
        Some(message)
    } else {
        None
    }
}
fn ready(hwnd: isize) -> MSG {
    let mut message = None;
    until(|| {
        message = pop_ready(hwnd);
        message.is_some()
    });
    message.unwrap()
}
fn drain(hwnd: isize) {
    while let Some(message) = pop_ready(hwnd) {
        unsafe { DispatchMessageW(&message) };
    }
}

#[test]
fn real_semaphore_ready_busy_coalesced_wakeup_and_once_only() {
    private(|| {
        let window = Window::new();
        let (raw, producer) = semaphore(1);
        let permit = Permit::from_owned(window.0, raw).unwrap();
        let token = permit.inner.token;
        // Construction/idle must leave the producer's native slot untouched.
        thread::sleep(Duration::from_millis(30));
        assert_eq!(unsafe { WaitForSingleObject(producer.0, 0) }, WAIT_OBJECT_0);
        release(&producer);
        assert!(!permit.needs_repaint(token));
        assert!(permit.admit().unwrap());
        assert!(!permit.admit().unwrap());
        for _ in 0..10_000 {
            assert!(!permit.admit().unwrap());
        }
        until(|| permit.inner.waits.load(Ordering::Relaxed) == 1);
        assert_eq!(permit.inner.kicks.load(Ordering::Relaxed), 1);
        assert!(!permit.needs_repaint(token));
        release(&producer);
        let message = ready(window.0);
        assert_eq!(message.wParam, token);
        for _ in 0..512 {
            assert!(permit.needs_repaint(message.wParam));
        }
        assert!(
            pop_ready(window.0).is_none(),
            "one outstanding demand posts once"
        );
        // A reservation must not start taking additional slots in the background.
        release(&producer);
        thread::sleep(Duration::from_millis(30));
        assert_eq!(unsafe { WaitForSingleObject(producer.0, 0) }, WAIT_OBJECT_0);
        assert_eq!(permit.inner.waits.load(Ordering::Relaxed), 1);
        assert!(permit.admit().unwrap());
        assert!(!permit.needs_repaint(token));
        assert!(
            !permit.admit().unwrap(),
            "reservation cannot be consumed twice"
        );
        assert_eq!(permit.inner.kicks.load(Ordering::Relaxed), 2);
        println!("PERMIT_METRIC {{\"coalesced_calls\":10000,\"active_waiters\":1,\"reservation_consumptions\":1}}");
    });
}

#[test]
fn ready_fast_path_576_tries_never_wakes_the_waiter() {
    private(|| {
        let window = Window::new();
        let (raw, producer) = semaphore(1);
        let permit = Permit::from_owned(window.0, raw).unwrap();
        for i in 0..576 {
            assert!(permit.admit().unwrap());
            if i != 575 {
                release(&producer);
            }
        }
        assert_eq!(permit.inner.kicks.load(Ordering::Relaxed), 0);
        assert_eq!(permit.inner.waits.load(Ordering::Relaxed), 0);
        assert!(pop_ready(window.0).is_none());
        println!("PERMIT_METRIC {{\"ready_fast_path\":576,\"worker_requests\":0}}");
    });
}

#[test]
fn stale_queued_tokens_are_rejected_on_replacement_and_new_windows() {
    private(|| {
        let mut window = Window::new();
        let (raw, producer) = semaphore(0);
        let old = Permit::from_owned(window.0, raw).unwrap();
        let old_token = old.inner.token;
        assert!(!old.admit().unwrap());
        release(&producer);
        until(|| old.inner.state.phase() == Phase::Reserved);
        // Deliberately leave the old READY_MSG queued while replacing its owner.
        drop(old);
        let (raw, producer2) = semaphore(0);
        let replacement = Permit::from_owned(window.0, raw).unwrap();
        let new_token = replacement.inner.token;
        assert_ne!(old_token, new_token);
        assert!(!replacement.needs_repaint(old_token));
        assert!(!replacement.needs_repaint(new_token));
        let stale = ready(window.0);
        assert_eq!(stale.wParam, old_token);
        assert!(!replacement.needs_repaint(stale.wParam));
        assert!(!replacement.admit().unwrap());
        assert!(!replacement.needs_repaint(new_token));
        release(&producer2);
        let current = ready(window.0);
        assert_eq!(current.wParam, new_token);
        assert!(replacement.needs_repaint(new_token));
        assert!(!replacement.needs_repaint(old_token));
        assert!(!replacement.needs_repaint(0));
        window.destroy();
        assert!(!replacement.needs_repaint(new_token));
        assert!(replacement.admit().is_err());
        let another = Window::new();
        let (raw, _producer3) = semaphore(1);
        let newer = Permit::from_owned(another.0, raw).unwrap();
        assert!(!newer.needs_repaint(new_token));
        assert_ne!(newer.inner.token, new_token);
    });
}

#[test]
fn idle_has_no_latency_timeout_then_active_timeout_is_a_retained_fault() {
    private(|| {
        let mut window = Window::new();
        let (raw, _producer) = semaphore(0);
        let permit = Permit::from_owned(window.0, raw).unwrap();
        thread::sleep(Duration::from_millis(u64::from(WAIT_LIMIT_MS) + 50));
        assert_eq!(permit.inner.state.phase(), Phase::Idle);
        assert_eq!(permit.inner.waits.load(Ordering::Relaxed), 0);
        assert!(permit.fault_reason().is_none());
        let start = Instant::now();
        assert!(!permit.admit().unwrap());
        let message = ready(window.0);
        let elapsed_ms = start.elapsed().as_millis();
        assert!(
            elapsed_ms >= 900 && elapsed_ms < 1800,
            "active timeout {elapsed_ms} ms"
        );
        assert!(permit.needs_repaint(message.wParam));
        let reason = permit.fault_reason().unwrap();
        assert!(reason.contains("1000 ms"));
        assert!(reason.len() < 160);
        for _ in 0..128 {
            assert_eq!(permit.admit().unwrap_err(), reason);
            assert!(permit.needs_repaint(message.wParam));
        }
        assert_eq!(permit.inner.kicks.load(Ordering::Relaxed), 1);
        assert!(pop_ready(window.0).is_none());
        window.destroy();
        assert!(!permit.needs_repaint(message.wParam));
        assert_eq!(
            permit.fault_reason().unwrap(),
            reason,
            "close retains first fault"
        );
        println!(
            "PERMIT_METRIC {{\"active_timeout_ms\":{elapsed_ms},\"fault_authorized_frames\":0}}"
        );
    });
}

#[test]
fn native_wait_access_error_never_authorizes_or_retries() {
    private(|| {
        let window = Window::new();
        let (raw, _producer) = semaphore(1);
        let original = Owned(raw);
        // Valid owned semaphore handle, intentionally without SYNCHRONIZE.
        let restricted = duplicate(original.0, SEMAPHORE_MODIFY_STATE, 0);
        let restricted_raw = restricted.0;
        forget(restricted);
        let permit = Permit::from_owned(window.0, restricted_raw).unwrap();
        let error = permit.admit().unwrap_err();
        assert!(error.contains("zero-ms latency slot try"));
        assert!(error.contains("Win32 5"), "native access failure: {error}");
        assert_eq!(permit.admit().unwrap_err(), error);
        assert_eq!(permit.fault_reason().as_deref(), Some(error.as_str()));
        assert!(permit.needs_repaint(permit.inner.token));
        assert_eq!(permit.inner.kicks.load(Ordering::Relaxed), 0);
        drop(permit);
        assert!(!is_open(restricted_raw));
    });
}

#[test]
fn destroy_while_waiting_joins_and_closes_before_owner_drop() {
    private(|| {
        let mut window = Window::new();
        let (raw, _producer) = semaphore(0);
        let permit = Permit::from_owned(window.0, raw).unwrap();
        let raw_handles = handles(&permit);
        assert!(!permit.admit().unwrap());
        until(|| permit.inner.waits.load(Ordering::Relaxed) == 1);
        let start = Instant::now();
        // Real WM_CLOSE -> DestroyWindow -> subclass WM_NCDESTROY path.
        unsafe { SendMessageW(window.0, WM_CLOSE, 0, 0) };
        assert_eq!(unsafe { IsWindow(window.0) }, 0);
        window.0 = 0;
        let elapsed_us = start.elapsed().as_micros();
        assert!(elapsed_us < 500_000, "cancel/join {elapsed_us} us");
        assert_eq!(permit.inner.state.phase(), Phase::Closed);
        assert!(lock(&permit.inner.worker).is_none());
        assert!(lock(&permit.inner.resources).is_none());
        assert!(!permit.inner.attached.load(Ordering::Acquire));
        assert!(permit.admit().is_err());
        assert!(!permit.needs_repaint(permit.inner.token));
        for handle in raw_handles {
            assert!(
                !is_open(handle),
                "owned handle still open after WM_NCDESTROY"
            );
        }
        println!(
            "PERMIT_METRIC {{\"destroy_cancel_join_us\":{elapsed_us},\"closed_owned_handles\":3}}"
        );
    });
}

#[test]
fn drop_while_waiting_removes_hook_and_cannot_post_later() {
    private(|| {
        let window = Window::new();
        let (raw, producer) = semaphore(0);
        let permit = Permit::from_owned(window.0, raw).unwrap();
        let weak = Arc::downgrade(&permit.inner);
        let raw_handles = handles(&permit);
        assert!(!permit.admit().unwrap());
        until(|| permit.inner.waits.load(Ordering::Relaxed) == 1);
        let start = Instant::now();
        drop(permit);
        let elapsed_us = start.elapsed().as_micros();
        assert!(elapsed_us < 500_000);
        assert!(weak.upgrade().is_none(), "subclass/worker Arc leaked");
        for raw in raw_handles {
            assert!(!is_open(raw));
        }
        release(&producer);
        thread::sleep(Duration::from_millis(30));
        assert!(pop_ready(window.0).is_none());
        println!("PERMIT_METRIC {{\"drop_cancel_join_us\":{elapsed_us}}}");
    });
}

#[test]
fn ui_does_not_wait_for_a_worker_paused_before_its_post() {
    private(|| {
        let window = Window::new();
        let entered = Owned::event(true).unwrap();
        let resume = Owned::event(true).unwrap();
        let (raw, producer) = semaphore(0);
        let permit = Permit::from_owned(window.0, raw).unwrap();
        *lock(&permit.inner.hold_before_post) = Some((entered.0, resume.0));
        assert!(!permit.admit().unwrap());
        release(&producer);
        assert_eq!(
            unsafe { WaitForSingleObject(entered.0, 1500) },
            WAIT_OBJECT_0
        );
        // A watchdog makes a regression bounded even if someone reintroduces
        // a UI mutex spanning the worker's post. It never fires in a passing run.
        let resume_copy = duplicate(resume.0, 0, DUPLICATE_SAME_ACCESS);
        let (done, watchdog_rx) = std::sync::mpsc::channel();
        let watchdog = thread::spawn(move || {
            if watchdog_rx
                .recv_timeout(Duration::from_millis(500))
                .is_err()
            {
                unsafe { SetEvent(resume_copy.0) };
                true
            } else {
                false
            }
        });
        let start = Instant::now();
        assert!(permit.needs_repaint(permit.inner.token));
        assert!(permit.admit().unwrap(), "already acquired real slot");
        assert!(
            !permit.admit().unwrap(),
            "new demand is coalesced without waiting"
        );
        let elapsed_us = start.elapsed().as_micros();
        let _ = done.send(());
        assert!(
            !watchdog.join().unwrap(),
            "UI blocked until the watchdog resumed worker"
        );
        assert!(
            elapsed_us < 100_000,
            "nonblocking UI calls took {elapsed_us} us"
        );
        assert_eq!(permit.inner.waits.load(Ordering::Relaxed), 1);
        assert_eq!(permit.inner.kicks.load(Ordering::Relaxed), 2);
        *lock(&permit.inner.hold_before_post) = None;
        unsafe { SetEvent(resume.0) };
        let old_notice = ready(window.0);
        assert!(
            !permit.needs_repaint(old_notice.wParam),
            "phase rejects consumed notice"
        );
        until(|| permit.inner.waits.load(Ordering::Relaxed) == 2);
        release(&producer);
        let next_notice = ready(window.0);
        assert!(permit.needs_repaint(next_notice.wParam));
        assert!(permit.admit().unwrap());
        println!("PERMIT_METRIC {{\"paused_worker_ui_us\":{elapsed_us},\"watchdog_fired\":false}}");
    });
}

#[test]
fn worker_panic_notifies_a_fault_and_is_joined_without_granting() {
    private(|| {
        let window = Window::new();
        let (raw, _producer) = semaphore(0);
        let permit = Permit::from_owned(window.0, raw).unwrap();
        let raw_handles = handles(&permit);
        permit.inner.panic_on_demand.store(true, Ordering::Release);
        assert!(!permit.admit().unwrap());
        let notice = ready(window.0);
        assert!(permit.needs_repaint(notice.wParam));
        let reason = permit.admit().unwrap_err();
        assert!(reason.contains("worker panicked"));
        assert_eq!(permit.fault_reason().as_deref(), Some(reason.as_str()));
        assert_eq!(permit.inner.waits.load(Ordering::Relaxed), 0);
        assert!(pop_ready(window.0).is_none());
        drop(permit);
        for raw in raw_handles {
            assert!(!is_open(raw));
        }
        println!("PERMIT_METRIC {{\"injected_worker_panic_retained\":true,\"fault_authorized_frames\":0}}");
    });
}

#[test]
fn release_destroy_races_have_no_kernel_or_arc_handle_leak() {
    private(|| {
        fn cycle(index: usize) -> u128 {
            let mut window = Window::new();
            let (raw, producer) = semaphore(0);
            let permit = Permit::from_owned(window.0, raw).unwrap();
            let weak = Arc::downgrade(&permit.inner);
            assert!(!permit.admit().unwrap());
            let gate = Arc::new(Barrier::new(2));
            let release_gate = gate.clone();
            let releaser = thread::spawn(move || {
                release_gate.wait();
                if index % 3 == 0 {
                    thread::yield_now();
                }
                release(&producer);
            });
            gate.wait();
            if index % 3 == 1 {
                thread::yield_now();
            }
            let start = Instant::now();
            window.destroy();
            let elapsed_us = start.elapsed().as_micros();
            releaser.join().unwrap();
            assert!(
                elapsed_us < 500_000,
                "release/destroy race: {elapsed_us} us"
            );
            assert!(permit.admit().is_err());
            assert!(!permit.needs_repaint(permit.inner.token));
            assert!(lock(&permit.inner.worker).is_none());
            assert!(lock(&permit.inner.resources).is_none());
            drop(permit);
            assert!(weak.upgrade().is_none());
            elapsed_us
        }
        // Warm up the native subclass/common-control and Rust thread machinery.
        for i in 0..8 {
            cycle(i);
        }
        let before = handle_count();
        let mut max_us = 0;
        for i in 0..128 {
            max_us = max_us.max(cycle(i));
        }
        let after = handle_count();
        assert_eq!(before, after, "process handle count grew across 128 races");
        println!("PERMIT_METRIC {{\"release_destroy_races\":128,\"handles_before\":{before},\"handles_after\":{after},\"max_cancel_join_us\":{max_us}}}");
    });
}

#[test]
fn invalid_target_and_other_ui_thread_close_transferred_handles() {
    private(|| {
        let (raw, _producer) = semaphore(1);
        assert!(Permit::from_owned(0, raw).is_err());
        assert!(!is_open(raw));
        let window = Window::new();
        let hwnd = window.0;
        let (raw, _producer2) = semaphore(1);
        let error = thread::spawn(move || {
            Permit::from_owned(hwnd, raw)
                .err()
                .expect("wrong UI thread must fail")
        })
        .join()
        .unwrap();
        assert!(error.contains("UI thread"));
        assert!(!is_open(raw));
        assert!(Permit::from_owned(window.0, 0).is_err());
        assert!(Permit::from_owned(window.0, INVALID_HANDLE_VALUE).is_err());
    });
}

struct HelperChild {
    child: Child,
}
impl HelperChild {
    fn finish(&mut self) -> Result<(), String> {
        if let Some(mut stdin) = self.child.stdin.take() {
            let _ = stdin.write_all(b"close\n");
        }
        let start = Instant::now();
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(format!("owned helper exited {status}; see child.stderr"))
                    };
                }
                _ if start.elapsed() < Duration::from_secs(5) => {
                    thread::sleep(Duration::from_millis(5));
                }
                _ => {
                    // Only the exact child created by this fixture can be ended.
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return Err("owned helper did not exit within 5 seconds".into());
                }
            }
        }
    }
}
impl Drop for HelperChild {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[test]
fn foreign_process_window_is_rejected_without_touching_it() {
    private_desktop(None, |desktop_name| {
        let base = std::env::var_os("PERMIT_TEST_EVIDENCE")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("permit-foreign-{}", unsafe {
                GetCurrentProcessId()
            }));
        fs::create_dir_all(&base).unwrap();
        let ready_path = base.join("hwnd.txt");
        let _ = fs::remove_file(&ready_path);
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "tests::foreign_window_child",
                "--nocapture",
            ])
            .env("PERMIT_FOREIGN_READY", &ready_path)
            .env("PERMIT_FOREIGN_DESKTOP", desktop_name)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(
                fs::File::create(base.join("child.stdout")).unwrap(),
            ))
            .stderr(Stdio::from(
                fs::File::create(base.join("child.stderr")).unwrap(),
            ))
            .spawn()
            .unwrap();
        let mut child = HelperChild { child };
        let start = Instant::now();
        let hwnd = loop {
            if let Ok(text) = fs::read_to_string(&ready_path) {
                if let Ok(hwnd) = text.trim().parse::<isize>() {
                    break hwnd;
                }
            }
            assert!(
                child.child.try_wait().unwrap().is_none(),
                "helper exited; see child.stderr"
            );
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "foreign HWND fixture timeout"
            );
            thread::sleep(Duration::from_millis(5));
        };
        let mut actual_pid = 0;
        assert_ne!(
            unsafe { GetWindowThreadProcessId(hwnd, &mut actual_pid) },
            0
        );
        assert_eq!(actual_pid, child.child.id());
        assert_ne!(actual_pid, unsafe { GetCurrentProcessId() });
        let (raw, _producer) = semaphore(1);
        let error = Permit::from_owned(hwnd, raw)
            .err()
            .expect("foreign process must fail");
        assert!(error.contains("this process"));
        assert!(!is_open(raw));
        // Read-only ownership/liveness check; never send this foreign HWND a message.
        assert_ne!(unsafe { IsWindow(hwnd) }, 0);
        child.finish().unwrap();
        drop(child);
        println!("PERMIT_METRIC {{\"foreign_owned_child_rejected\":true}}");
    });
}

#[test]
#[ignore = "only invoked as an owned subprocess by the foreign-HWND test"]
fn foreign_window_child() {
    let path = PathBuf::from(std::env::var_os("PERMIT_FOREIGN_READY").expect("fixture only"));
    let desktop_name =
        std::env::var("PERMIT_FOREIGN_DESKTOP").expect("shared private fixture only");
    private_desktop(Some(desktop_name), move |_| {
        let window = Window::new();
        fs::write(path, window.0.to_string()).unwrap();
        let mut command = String::new();
        std::io::stdin().read_line(&mut command).unwrap();
        assert_eq!(command.trim(), "close");
        drain(window.0);
    });
}
