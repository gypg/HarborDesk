//! Hidden controls use real WM_COMMAND/WM_TIMER delivery and fake I/O ports.

use super::*;
use crate::{FetchContext, TransportError};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    System::{
        StationsAndDesktops::{
            CloseDesktop, CreateDesktopW, SetThreadDesktop, DESKTOP_CREATEWINDOW,
            DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
        },
        Threading::GetCurrentThreadId,
    },
    UI::Input::Ime::{ImmDisableIME, ImmGetDefaultIMEWnd},
};

/// A probe has no interactive text input. Disable IME on this fresh test
/// thread before creating any native control: a last-window DestroyWindow on
/// a non-input desktop can otherwise wait for MSCTF's COM monitor activation.
/// Never call this from run(), a host UI thread, or with the all-threads ID.
fn prepare_probe_thread() -> Result<(), String> {
    require(
        unsafe { ImmDisableIME(GetCurrentThreadId()) } != 0,
        "could not disable IME on the dedicated probe thread",
    )
}

fn on_private_desktop<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    static NEXT_DESKTOP: AtomicUsize = AtomicUsize::new(1);
    let (desktop, result) = thread::Builder::new()
        .name("harbor-update-private-check".to_owned())
        .spawn(move || {
            let name = wide(&format!(
                "HarborUpdateCheck-{}-{}",
                std::process::id(),
                NEXT_DESKTOP.fetch_add(1, Ordering::Relaxed)
            ));
            let desktop = unsafe {
                CreateDesktopW(
                    name.as_ptr(),
                    null(),
                    null(),
                    0,
                    DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
                    null(),
                )
            };
            if desktop == 0 {
                return Err(format!(
                    "hidden update check: create desktop failed ({})",
                    unsafe { GetLastError() }
                ));
            }
            let result = if unsafe { SetThreadDesktop(desktop) } == 0 {
                Err(format!(
                    "hidden update check: attach desktop failed ({})",
                    unsafe { GetLastError() }
                ))
            } else {
                prepare_probe_thread().and_then(|()| {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(task)).unwrap_or_else(
                        |_| Err("hidden update check: probe thread panicked".into()),
                    )
                })
            };
            Ok((desktop, result))
        })
        .map_err(|_| "hidden update check: could not start private probe thread".to_owned())?
        .join()
        .map_err(|_| "hidden update check: private probe thread panicked".to_owned())??;
    // Join first: IME/native controls can own helper windows until thread exit.
    // The caller is not attached to this desktop and can now release it.
    if unsafe { CloseDesktop(desktop) } == 0 {
        let code = unsafe { GetLastError() };
        return Err(match result {
            Ok(_) => format!("hidden update check: close desktop failed ({code})"),
            Err(reason) => format!("{reason}; close desktop failed ({code})"),
        });
    }
    result
}

fn catalog(version: &str) -> Vec<u8> {
    format!(r#"{{"schema":1,"repository":"gypg/HarborDesk","channel":"candidate","version":"{version}","artifact_commit":"0123456789abcdef0123456789abcdef01234567","portable_sha256":"{}","source_sha256":"{}"}}"#,
        "a".repeat(64), "b".repeat(64)).into_bytes()
}

struct Step {
    result: Result<Vec<u8>, TransportError>,
    gate: Option<Arc<AtomicBool>>,
    ignore_cancel: bool,
}

impl Step {
    fn reply(result: Result<Vec<u8>, TransportError>) -> Self {
        Self {
            result,
            gate: None,
            ignore_cancel: false,
        }
    }
}

struct Fixture {
    steps: Mutex<VecDeque<Step>>,
    calls: AtomicUsize,
    finished: Arc<AtomicUsize>,
}

impl Fixture {
    fn new(steps: impl IntoIterator<Item = Step>) -> Arc<Self> {
        Arc::new(Self {
            steps: Mutex::new(steps.into_iter().collect()),
            calls: AtomicUsize::new(0),
            finished: Arc::new(AtomicUsize::new(0)),
        })
    }
}

impl Transport for Fixture {
    fn fetch(&self, context: &FetchContext) -> Result<Vec<u8>, TransportError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let Some(step) = self.steps.lock().unwrap().pop_front() else {
            return Err(TransportError::InvalidResponse);
        };
        if let Some(gate) = step.gate {
            while !gate.load(Ordering::SeqCst) {
                if !step.ignore_cancel {
                    if let Err(error) = context.remaining() {
                        self.finished.fetch_add(1, Ordering::SeqCst);
                        return Err(error);
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        self.finished.fetch_add(1, Ordering::SeqCst);
        step.result
    }
}

#[derive(Default)]
struct Opener(Mutex<Vec<String>>);
impl LinkOpener for Opener {
    fn open(&self, url: &str) -> Result<(), OpenError> {
        self.0.lock().unwrap().push(url.to_owned());
        Ok(())
    }
}

struct ReleaseOnDrop(Arc<AtomicBool>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn require(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(format!("hidden update check: {message}"))
    }
}

fn click(hwnd: HWND, id: i32) {
    unsafe { SendMessageW(hwnd, WM_COMMAND, id as usize, GetDlgItem(hwnd, id)) };
}

fn text(hwnd: HWND, id: i32) -> String {
    let control = unsafe { GetDlgItem(hwnd, id) };
    let length = unsafe { GetWindowTextLengthW(control) }.max(0) as usize;
    let mut text = vec![0; length + 1];
    let copied =
        unsafe { GetWindowTextW(control, text.as_mut_ptr(), text.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&text[..copied])
}

fn pump(hwnd: HWND) -> Result<(), String> {
    let mut message: MSG = unsafe { zeroed() };
    while unsafe { PeekMessageW(&mut message, hwnd, 0, 0, PM_REMOVE) } != 0 {
        if message.message == WM_QUIT {
            unsafe { PostQuitMessage(message.wParam as i32) };
            return Err("self-check encountered unexpected WM_QUIT".to_owned());
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

fn wait(hwnd: HWND, mut predicate: impl FnMut() -> bool) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !predicate() {
        pump(hwnd)?;
        if Instant::now() >= deadline {
            return Err(
                "hidden update check: worker/timer did not complete within 3 seconds".to_owned(),
            );
        }
        thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

fn finish(window: &NativeWindow) -> Result<(), String> {
    wait(window.hwnd, || {
        unsafe { state_mut(window.hwnd) }
            .is_some_and(|s| !matches!(s.controller.state(), CheckState::Checking))
    })
}

fn geometry(hwnd: HWND) -> Result<(), String> {
    let mut client: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut client) };
    for id in [
        CURRENT,
        STATUS,
        CHECK,
        LAST_SUCCESS,
        DETAILS,
        PORTABLE,
        SOURCE,
        CHECKSUMS,
        LINK_STATUS,
        DOWNLOAD,
        CANCEL,
        INSTALL,
        REMINDER_STATUS,
        DOWNLOAD_STATUS,
    ] {
        let mut rect: RECT = unsafe { zeroed() };
        let child = unsafe { GetDlgItem(hwnd, id) };
        unsafe {
            GetWindowRect(child, &mut rect);
            MapWindowPoints(0, hwnd, (&mut rect as *mut RECT).cast(), 2);
        }
        require(
            child != 0
                && rect.left >= 0
                && rect.top >= 0
                && rect.right <= client.right
                && rect.bottom <= client.bottom
                && rect.right > rect.left
                && rect.bottom > rect.top,
            "control escaped the client area",
        )?;
    }
    Ok(())
}

fn closed(window: &NativeWindow) -> Result<(), String> {
    require(
        unsafe { IsWindow(window.hwnd) } == 0,
        "WM_CLOSE did not destroy the window",
    )?;
    require(
        !window.state().timer_active
            && matches!(window.state().controller.state(), CheckState::Closed)
            && matches!(window.state().download.state, DownloadState::Closed)
            && window.state().reminders.is_none(),
        "close did not stop timer/cancel controller",
    )
}

/// Reproduces the menu-launched process hang without a visible window. The
/// production loop blocks in GetMessageW, and another thread synchronously
/// closes its HWND. No test message/timer is posted to wake that loop.
#[cfg(test)]
pub(super) fn owned_loop_close(inflight: bool) -> Result<(), String> {
    on_private_desktop(move || owned_loop_close_on_probe_thread(inflight))
}

fn owned_loop_close_on_probe_thread(inflight: bool) -> Result<(), String> {
    let foreground = unsafe { GetForegroundWindow() };
    let gate = Arc::new(AtomicBool::new(false));
    let _release_on_error = ReleaseOnDrop(gate.clone());
    let fixture = Fixture::new([Step {
        result: Ok(catalog("0.6.0-preview.24")),
        gate: Some(gate),
        ignore_cancel: false,
    }]);
    let weak = Arc::downgrade(&fixture);
    let finished = fixture.finished.clone();
    let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
    let (done_sender, done_receiver) = mpsc::sync_channel(1);
    let ui = thread::Builder::new()
        .name("harbor-update-owned-loop-check".to_owned())
        .spawn(move || {
            let result = (|| {
                // New GUI threads inherit the private desktop, not the parent's
                // thread-specific IME setting. Prepare this one as well.
                prepare_probe_thread()?;
                let window = create_window(
                    "0.6.0-preview.23",
                    fixture.clone(),
                    Arc::new(Opener::default()),
                )?;
                if inflight {
                    click(window.hwnd, CHECK);
                    wait(window.hwnd, || fixture.calls.load(Ordering::SeqCst) == 1)?;
                    // Remove polling as a possible accidental wake source.
                    // The real close path still has to cancel the request.
                    stop_timer(window.hwnd);
                }
                pump(window.hwnd)?;
                require(
                    !window.state().timer_active,
                    "owned-loop check left a polling timer",
                )?;
                require(
                    unsafe { IsWindowVisible(window.hwnd) } == 0,
                    "owned-loop regression window became visible",
                )?;
                ready_sender
                    .send(window.hwnd)
                    .map_err(|_| "owned-loop ready receiver closed".to_owned())?;
                run_owned_loop(&window)?;
                closed(&window)?;
                require(
                    window.state().quit_posted,
                    "independent loop did not post its destroy signal",
                )?;
                let mut message: MSG = unsafe { zeroed() };
                require(
                    unsafe { PeekMessageW(&mut message, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } == 0,
                    "independent loop did not consume its own WM_QUIT",
                )?;
                Ok(())
            })();
            let _ = done_sender.send(result);
        })
        .map_err(|_| "could not start hidden owned-loop regression thread".to_owned())?;
    let hwnd = match ready_receiver.recv_timeout(Duration::from_secs(3)) {
        Ok(hwnd) => hwnd,
        Err(_) => {
            let error = done_receiver
                .try_recv()
                .ok()
                .and_then(Result::err)
                .unwrap_or_else(|| "hidden owned-loop regression did not become ready".to_owned());
            return Err(error);
        }
    };
    // Allow the queue to become idle inside the production blocking call.
    // This wait cannot wake it and asserts that the loop has not returned.
    match done_receiver.recv_timeout(Duration::from_millis(40)) {
        Err(RecvTimeoutError::Timeout) => {}
        Ok(result) => {
            return Err(format!(
                "owned GetMessage returned before cross-thread close: {result:?}"
            ))
        }
        Err(RecvTimeoutError::Disconnected) => {
            return Err("owned-loop thread disconnected before close".to_owned())
        }
    }
    let started = Instant::now();
    let mut response = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_CLOSE,
            0,
            0,
            SMTO_BLOCK | SMTO_ABORTIFHUNG,
            1500,
            &mut response,
        )
    };
    require(
        sent != 0,
        "synchronous cross-thread WM_CLOSE did not return",
    )?;
    let result = done_receiver
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| {
            "window was destroyed but its blocking GetMessage did not exit within 2 seconds"
                .to_owned()
        })?;
    ui.join()
        .map_err(|_| "hidden owned-loop regression thread panicked".to_owned())?;
    result?;
    require(
        started.elapsed() < Duration::from_secs(3),
        "owned loop close exceeded its bound",
    )?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while weak.upgrade().is_some() {
        require(
            Instant::now() < deadline,
            "closed owned loop retained its transport worker",
        )?;
        thread::sleep(Duration::from_millis(1));
    }
    require(
        finished.load(Ordering::SeqCst) == usize::from(inflight),
        "close did not release the in-flight request",
    )?;
    require(
        unsafe { GetForegroundWindow() } == foreground,
        "owned-loop regression changed foreground",
    )
}

pub(super) fn exercise() -> Result<(), String> {
    on_private_desktop(|| {
        exercise_on_probe_thread()?;
        exercise_download_on_probe_thread()
    })
}

fn exercise_download_on_probe_thread() -> Result<(), String> {
    use crate::download::Downloader;
    use std::path::PathBuf;
    struct Block {
        calls: AtomicUsize,
        finished: AtomicUsize,
    }
    impl Downloader for Block {
        fn transfer(
            &self,
            _: &crate::Offer,
            context: &FetchContext,
            _: &mut dyn FnMut(&[u8]) -> Result<(), String>,
        ) -> Result<u64, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            while context.remaining().is_ok() {
                thread::sleep(Duration::from_millis(5));
            }
            self.finished.fetch_add(1, Ordering::SeqCst);
            Err("cancelled native QA download".into())
        }
    }
    let root = std::env::temp_dir().join(format!(
        "HarborUpdateNative-{}",
        harbor_update_installer::nonce()
    ));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    struct Remove(PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _remove = Remove(root.clone());
    let port = Arc::new(Block {
        calls: AtomicUsize::new(0),
        finished: AtomicUsize::new(0),
    });
    let fixture = Fixture::new([Step::reply(Ok(catalog("0.6.0-preview.39")))]);
    let window = create_window("0.6.0-preview.38", fixture, Arc::new(Opener::default()))?;
    let hwnd = window.hwnd;
    unsafe {
        let s = &mut *window.state.get();
        s.download = DownloadController::new(port.clone());
        s.cache = Some(root.clone());
    }
    render(hwnd);
    geometry(hwnd)?;
    require(
        unsafe { IsWindowEnabled(GetDlgItem(hwnd, DOWNLOAD)) } == 0
            && unsafe { IsWindowEnabled(GetDlgItem(hwnd, INSTALL)) } == 0,
        "unverified offer enabled download/install",
    )?;
    click(hwnd, DOWNLOAD);
    require(
        port.calls.load(Ordering::SeqCst) == 0,
        "disabled download sent IO",
    )?;
    click(hwnd, CHECK);
    finish(&window)?;
    require(
        port.calls.load(Ordering::SeqCst) == 0,
        "offer automatically downloaded",
    )?;
    // Real button message route and the keyboard Enter route both require an
    // enabled native control; no global input is sent.
    unsafe {
        SendMessageW(GetDlgItem(hwnd, DOWNLOAD), BM_CLICK, 0, 0);
    }
    wait(hwnd, || port.calls.load(Ordering::SeqCst) == 1)?;
    require(
        window.state().timer_active && unsafe { IsWindowEnabled(GetDlgItem(hwnd, CANCEL)) } != 0,
        "download did not arm cancel/poll",
    )?;
    click(hwnd, DOWNLOAD);
    require(port.calls.load(Ordering::SeqCst) == 1, "duplicate download")?;
    unsafe {
        SendMessageW(GetDlgItem(hwnd, CANCEL), BM_CLICK, 0, 0);
    }
    wait(hwnd, || port.finished.load(Ordering::SeqCst) == 1)?;
    require(
        text(hwnd, DOWNLOAD_STATUS).contains("取消"),
        "native cancel status",
    )?;
    require(
        !window.state().timer_active,
        "native cancel retained polling timer",
    )?;
    let mut enter: MSG = unsafe { zeroed() };
    enter.hwnd = unsafe { GetDlgItem(hwnd, DOWNLOAD) };
    enter.message = WM_KEYDOWN;
    enter.wParam = VK_RETURN as usize;
    require(button_enter(hwnd, &enter), "download Enter route")?;
    wait(hwnd, || port.calls.load(Ordering::SeqCst) == 2)?;
    unsafe {
        (*window.state.get()).reminders = Some(Reminders::open(&root)?);
        SetTimer(hwnd, REMINDER_TIMER, 30000, None);
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    closed(&window)?;
    drop(window);
    let end = Instant::now() + Duration::from_secs(3);
    while port.finished.load(Ordering::SeqCst) != 2 || Arc::strong_count(&port) != 1 {
        if Instant::now() > end {
            return Err("closed native download worker retained".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    require(
        std::fs::read_dir(&root).map_err(|e| e.to_string())?.count() == 0,
        "cancel/close left temporary files",
    )?;
    println!("{{\"native_case\":\"explicit_download_cancel_enter_close_release\",\"passed\":true,\"workers_released\":2,\"visible\":false}}");
    Ok(())
}

fn exercise_on_probe_thread() -> Result<(), String> {
    let foreground = unsafe { GetForegroundWindow() };
    let gate = Arc::new(AtomicBool::new(false));
    let fixture = Fixture::new([
        Step {
            result: Ok(catalog("0.6.0-preview.24")),
            gate: Some(gate.clone()),
            ignore_cancel: false,
        },
        Step::reply(Ok(catalog("0.6.0-preview.23"))),
        Step::reply(Ok(catalog("0.6.0-preview.22"))),
        Step::reply(Err(TransportError::Timeout)),
        Step::reply(Ok(b"broken".to_vec())),
        Step::reply(Ok(catalog("0.6.0-preview.25"))),
    ]);
    let opener = Arc::new(Opener::default());
    let window = create_window("0.6.0-preview.23", fixture.clone(), opener.clone())?;
    let hwnd = window.hwnd;
    require(
        unsafe { IsWindowVisible(hwnd) } == 0,
        "new self-check window is visible",
    )?;
    require(
        unsafe { ImmGetDefaultIMEWnd(GetDlgItem(hwnd, DETAILS)) } == 0,
        "noninteractive probe started a default IME window",
    )?;
    require(
        fixture.calls.load(Ordering::SeqCst) == 0 && !window.state().timer_active,
        "new window started a request/timer",
    )?;
    require(
        text(hwnd, CURRENT).contains("0.6.0-preview.23") && text(hwnd, STATUS).contains("尚未检查"),
        "initial labels",
    )?;
    geometry(hwnd)?;
    unsafe {
        SetWindowPos(
            hwnd,
            0,
            0,
            0,
            px(560, dpi(hwnd)),
            px(460, dpi(hwnd)),
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        )
    };
    geometry(hwnd)?;
    click(hwnd, PORTABLE);
    require(opener.0.lock().unwrap().is_empty(), "disabled link opened")?;

    click(hwnd, CHECK);
    wait(hwnd, || fixture.calls.load(Ordering::SeqCst) == 1)?;
    require(
        window.state().timer_active && unsafe { IsWindowEnabled(GetDlgItem(hwnd, CHECK)) } == 0,
        "busy control/timer",
    )?;
    click(hwnd, CHECK);
    require(
        fixture.calls.load(Ordering::SeqCst) == 1,
        "duplicate request",
    )?;
    gate.store(true, Ordering::SeqCst);
    finish(&window)?;
    require(
        !window.state().timer_active,
        "completed request left polling active",
    )?;
    require(
        text(hwnd, STATUS).contains("0.6.0-preview.24")
            && text(hwnd, DETAILS).contains(&"a".repeat(64))
            && text(hwnd, DETAILS).contains(&"b".repeat(64)),
        "new offer metadata",
    )?;
    require(
        opener.0.lock().unwrap().is_empty(),
        "offer automatically opened a link",
    )?;
    for id in [PORTABLE, SOURCE] {
        click(hwnd, id);
    }
    let mut enter: MSG = unsafe { zeroed() };
    enter.hwnd = unsafe { GetDlgItem(hwnd, CHECKSUMS) };
    enter.message = WM_KEYDOWN;
    enter.wParam = VK_RETURN as usize;
    require(button_enter(hwnd, &enter), "button Enter was not handled")?;
    let urls = opener.0.lock().unwrap().clone();
    require(urls.len() == 3 && urls.iter().all(|url| url.starts_with("https://raw.githubusercontent.com/gypg/HarborDesk/0123456789abcdef0123456789abcdef01234567/")), "explicit fixed-commit links")?;

    for label in ["相同", "早于"] {
        click(hwnd, CHECK);
        finish(&window)?;
        require(text(hwnd, STATUS).contains(label), "same/older status")?;
        for id in [PORTABLE, SOURCE, CHECKSUMS] {
            require(
                unsafe { IsWindowEnabled(GetDlgItem(hwnd, id)) } == 0,
                "same/older enabled a download",
            )?;
            click(hwnd, id);
        }
    }
    require(
        opener.0.lock().unwrap().len() == 3,
        "same/older opened a link",
    )?;
    let last_success = text(hwnd, LAST_SUCCESS);
    for reason in ["超时", "校验失败"] {
        click(hwnd, CHECK);
        finish(&window)?;
        require(text(hwnd, STATUS).contains(reason), "failure reason")?;
        require(
            text(hwnd, LAST_SUCCESS) == last_success
                && text(hwnd, CURRENT).contains("0.6.0-preview.23"),
            "failure erased success/current version",
        )?;
        require(
            unsafe { IsWindowEnabled(GetDlgItem(hwnd, CHECK)) } != 0,
            "failure disabled retry",
        )?;
    }
    click(hwnd, CHECK);
    finish(&window)?;
    require(
        text(hwnd, STATUS).contains("0.6.0-preview.25"),
        "retry did not recover",
    )?;
    unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
    closed(&window)?;
    drop(window);

    // Keep a deliberately uncooperative fixture alive past WM_NCDESTROY and
    // create a replacement. Even if Windows reuses the numeric HWND, the old
    // worker has no HWND and its private receiver has already been dropped.
    let release = Arc::new(AtomicBool::new(false));
    let _release_on_error = ReleaseOnDrop(release.clone());
    let late = Fixture::new([Step {
        result: Ok(catalog("0.6.0-preview.99")),
        gate: Some(release.clone()),
        ignore_cancel: true,
    }]);
    let weak = Arc::downgrade(&late);
    let old = create_window("0.6.0-preview.23", late.clone(), opener.clone())?;
    click(old.hwnd, CHECK);
    wait(old.hwnd, || late.calls.load(Ordering::SeqCst) == 1)?;
    unsafe { SendMessageW(old.hwnd, WM_CLOSE, 0, 0) };
    closed(&old)?;
    drop(old);
    drop(late);
    let fresh = Fixture::new([]);
    let replacement = create_window("0.6.0-preview.23", fresh.clone(), opener)?;
    release.store(true, Ordering::SeqCst);
    wait(replacement.hwnd, || weak.upgrade().is_none())?;
    for _ in 0..5 {
        unsafe { SendMessageW(replacement.hwnd, WM_TIMER, POLL_TIMER, 0) };
        pump(replacement.hwnd)?;
    }
    require(
        matches!(
            replacement.state().controller.state(),
            CheckState::NeverChecked
        ) && fresh.calls.load(Ordering::SeqCst) == 0
            && text(replacement.hwnd, STATUS).contains("尚未检查"),
        "late result reached replacement",
    )?;
    require(
        unsafe { IsWindowVisible(replacement.hwnd) } == 0,
        "replacement became visible",
    )?;
    unsafe { SendMessageW(replacement.hwnd, WM_CLOSE, 0, 0) };
    closed(&replacement)?;
    require(
        unsafe { GetForegroundWindow() } == foreground,
        "foreground window changed",
    )?;
    let mut message: MSG = unsafe { zeroed() };
    require(
        unsafe { PeekMessageW(&mut message, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } == 0,
        "self-check posted WM_QUIT",
    )?;
    owned_loop_close_on_probe_thread(false)?;
    owned_loop_close_on_probe_thread(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_probe_roundtrips_unicode_without_starting_ime() {
        let foreground = unsafe { GetForegroundWindow() };
        on_private_desktop(|| {
            let window = create_window(
                "0.6.0-preview.26",
                Fixture::new([]),
                Arc::new(Opener::default()),
            )?;
            let value = "候选版本 · 中文路径 # %.wav";
            set_text(window.hwnd, DETAILS, value);
            require(text(window.hwnd, DETAILS) == value, "Unicode readback")?;
            require(
                unsafe { ImmGetDefaultIMEWnd(GetDlgItem(window.hwnd, DETAILS)) } == 0,
                "probe created a default IME window",
            )?;
            unsafe { SendMessageW(window.hwnd, WM_CLOSE, 0, 0) };
            closed(&window)
        })
        .unwrap();
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
    }

    #[test]
    fn private_probe_releases_desktop_after_error_and_panic() {
        assert_eq!(
            on_private_desktop::<()>(|| Err("fixture failure".into())).unwrap_err(),
            "fixture failure"
        );
        assert!(on_private_desktop::<()>(|| panic!("fixture panic"))
            .unwrap_err()
            .contains("probe thread panicked"));
        assert_eq!(on_private_desktop(|| Ok(42)).unwrap(), 42);
    }
}
