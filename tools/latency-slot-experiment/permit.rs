//! Experimental single-slot admission. No swap chain, timer or rendering code.
//! Requires windows-sys = 0.52.0; see permit_contract.md for features/lifetime.

use std::{
    marker::PhantomData,
    ptr::null,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetHandleInformation, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::Threading::{
        CreateEventW, GetCurrentProcessId, GetCurrentThreadId, SetEvent, WaitForMultipleObjects,
        WaitForSingleObject, INFINITE,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow, PostMessageW, WM_NCDESTROY},
    },
};

pub(crate) const READY_MSG: u32 = 0x85f2;
const WAIT_LIMIT_MS: u32 = 1000;
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);

fn next_token() -> Result<usize, String> {
    let mut current = NEXT_TOKEN.load(Ordering::Relaxed);
    loop {
        let next = current
            .checked_add(1)
            .ok_or_else(|| "permit instance tokens exhausted".to_owned())?;
        match NEXT_TOKEN.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => return Ok(current),
            Err(actual) => current = actual,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct Owned(HANDLE);
impl Owned {
    fn take(handle: HANDLE) -> Result<Self, String> {
        if handle == 0 || handle == INVALID_HANDLE_VALUE {
            return Err("latency handle is null or INVALID_HANDLE_VALUE".into());
        }
        // Take ownership before any subsequent validation or fallible operation.
        let owned = Self(handle);
        let mut flags = 0;
        if unsafe { GetHandleInformation(handle, &mut flags) } == 0 {
            return Err(Fault::last("validate owned latency handle").text());
        }
        Ok(owned)
    }
    fn event(manual: bool) -> Result<Self, String> {
        let raw = unsafe { CreateEventW(null(), manual as i32, 0, null()) };
        if raw == 0 {
            Err(Fault::last("create permit event").text())
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct Resources {
    latency: Owned,
    stop: Owned,
    request: Owned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Idle,
    Waiting,
    Reserved,
    Fault,
    Closed,
}
#[derive(Clone, Copy, Debug)]
struct Fault {
    stage: &'static str,
    code: Option<u32>,
}
impl Fault {
    fn last(stage: &'static str) -> Self {
        Self {
            stage,
            code: Some(unsafe { GetLastError() }),
        }
    }
    fn simple(stage: &'static str) -> Self {
        Self { stage, code: None }
    }
    fn text(self) -> String {
        match self.code {
            Some(code) => format!("{} (Win32 {code})", self.stage),
            None => self.stage.into(),
        }
    }
}
struct State {
    phase: Phase,
    // One fixed-size first-fault record; no log queue or backoff/retry loop.
    fault: Option<Fault>,
}
impl State {
    fn fail(&mut self, fault: Fault) {
        self.fault.get_or_insert(fault);
        if self.phase != Phase::Closed {
            self.phase = Phase::Fault;
        }
    }
    fn error(&self) -> String {
        self.fault
            .unwrap_or(Fault::simple("latency permit is closed"))
            .text()
    }
}

struct Inner {
    hwnd: isize,
    ui_thread: u32,
    token: usize,
    state: Mutex<State>,
    resources: Mutex<Option<Resources>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    attached: AtomicBool,
    #[cfg(test)]
    waits: AtomicUsize,
    #[cfg(test)]
    kicks: AtomicUsize,
}
impl Inner {
    fn target_exists(&self) -> bool {
        let mut process = 0;
        unsafe {
            IsWindow(self.hwnd) != 0
                && GetWindowThreadProcessId(self.hwnd, &mut process) == self.ui_thread
                && process == GetCurrentProcessId()
        }
    }
    fn on_ui_thread(&self) -> bool {
        unsafe { GetCurrentThreadId() == self.ui_thread }
    }
    fn post(&self, state: &mut State) {
        // The same state gate serializes posting with WM_NCDESTROY invalidation.
        // A queued old message is additionally rejected by token + phase.
        if state.phase == Phase::Closed {
            return;
        }
        if !self.target_exists() {
            state.fail(Fault::simple("permit target window was destroyed"));
        } else if unsafe { PostMessageW(self.hwnd, READY_MSG, self.token, 0) } == 0 {
            // A reserved native slot is NOT turned into a successful admission.
            state.fail(Fault::last("post latency permit READY_MSG"));
        }
    }
    fn fault_and_notify(&self, fault: Fault) {
        let mut state = lock(&self.state);
        if state.phase != Phase::Closed {
            state.fail(fault);
            self.post(&mut state);
        }
    }
    fn shutdown(&self) {
        {
            let mut state = lock(&self.state);
            state.phase = Phase::Closed;
            if let Some(resources) = lock(&self.resources).as_ref() {
                unsafe { SetEvent(resources.stop.0) };
            }
        }
        // Worker only makes kernel waits + PostMessage, with no UI calls needing
        // dispatch and no external callbacks. Join without pumping the UI queue.
        if let Some(worker) = lock(&self.worker).take() {
            if worker.join().is_err() {
                lock(&self.state).fail(Fault::simple("permit worker panicked during shutdown"));
            }
        }
        // In particular, never close a handle that a live worker is waiting on.
        lock(&self.resources).take();
    }
}

/// UI-thread-affine owner. Drop or WM_NCDESTROY cancels, joins and closes handles.
/// A successful admit authorizes exactly one frame; it never releases a slot.
pub(crate) struct Permit {
    inner: Arc<Inner>,
    _ui_only: PhantomData<Rc<()>>,
}
impl Permit {
    /// Transfers latency_handle immediately, including every Err path. The HWND
    /// must belong to this process AND the calling UI thread, so its destruction
    /// can be observed without crossing threads or racing subclass installation.
    pub(crate) fn from_owned(hwnd: isize, latency_handle: isize) -> Result<Self, String> {
        let latency = Owned::take(latency_handle)?;
        let mut process = 0;
        let ui_thread = unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
        if hwnd == 0
            || unsafe { IsWindow(hwnd) } == 0
            || process != unsafe { GetCurrentProcessId() }
        {
            return Err("permit HWND must be a live window in this process".into());
        }
        if ui_thread != unsafe { GetCurrentThreadId() } {
            return Err("construct permit on its window's UI thread".into());
        }
        let token = next_token()?;
        let resources = Resources {
            latency,
            stop: Owned::event(true)?,
            request: Owned::event(false)?,
        };
        let (stop, request, latency) = (resources.stop.0, resources.request.0, resources.latency.0);
        let inner = Arc::new(Inner {
            hwnd,
            ui_thread,
            token,
            state: Mutex::new(State {
                phase: Phase::Idle,
                fault: None,
            }),
            resources: Mutex::new(Some(resources)),
            worker: Mutex::new(None),
            attached: AtomicBool::new(false),
            #[cfg(test)]
            waits: AtomicUsize::new(0),
            #[cfg(test)]
            kicks: AtomicUsize::new(0),
        });
        let worker_inner = inner.clone();
        let worker = thread::Builder::new()
            .name("harbor-latency-permit".into())
            .spawn(move || {
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    worker_loop(&worker_inner, stop, request, latency)
                })) {
                    Ok(Ok(())) => {}
                    Ok(Err(fault)) => worker_inner.fault_and_notify(fault),
                    Err(_) => worker_inner
                        .fault_and_notify(Fault::simple("latency permit worker panicked")),
                }
            })
            .map_err(|_| "could not create latency permit worker".to_owned())?;
        *lock(&inner.worker) = Some(worker);

        // The subclass owns one Arc count until removal or WM_NCDESTROY. Thus
        // neither a stale HWND nor dropping Permit early can dangle refdata.
        let binding = Arc::into_raw(inner.clone());
        if unsafe { SetWindowSubclass(hwnd, Some(window_lifetime), token, binding as usize) } == 0 {
            let reason = Fault::last("attach permit window lifetime").text();
            unsafe { drop(Arc::from_raw(binding)) };
            inner.shutdown();
            return Err(reason);
        }
        inner.attached.store(true, Ordering::Release);
        Ok(Self {
            inner,
            _ui_only: PhantomData,
        })
    }

    /// Zero-ms try when Idle. False coalesces demand into one outstanding wait;
    /// Reserved is consumed once, Fault/Closed never authorize a frame.
    pub(crate) fn admit(&self) -> Result<bool, String> {
        if !self.inner.on_ui_thread() {
            return Err("admit must run on the permit window's UI thread".into());
        }
        let mut state = lock(&self.inner.state);
        if state.phase == Phase::Closed || state.phase == Phase::Fault {
            return Err(state.error());
        }
        if !self.inner.target_exists() {
            state.fail(Fault::simple("permit target window was destroyed"));
            return Err(state.error());
        }
        match state.phase {
            Phase::Reserved => {
                state.phase = Phase::Idle;
                Ok(true)
            }
            Phase::Waiting => Ok(false),
            Phase::Idle => {
                let resources = lock(&self.inner.resources);
                let Some(resources) = resources.as_ref() else {
                    state.fail(Fault::simple("permit resources already closed"));
                    return Err(state.error());
                };
                match unsafe { WaitForSingleObject(resources.latency.0, 0) } {
                    WAIT_OBJECT_0 => Ok(true),
                    WAIT_TIMEOUT => {
                        state.phase = Phase::Waiting;
                        #[cfg(test)]
                        self.inner.kicks.fetch_add(1, Ordering::Relaxed);
                        if unsafe { SetEvent(resources.request.0) } == 0 {
                            state.fail(Fault::last("wake latency permit worker"));
                            return Err(state.error());
                        }
                        Ok(false)
                    }
                    WAIT_FAILED => {
                        state.fail(Fault::last("zero-ms latency slot try"));
                        Err(state.error())
                    }
                    _ => {
                        state.fail(Fault::simple("unexpected zero-ms latency wait result"));
                        Err(state.error())
                    }
                }
            }
            Phase::Fault | Phase::Closed => unreachable!(),
        }
    }

    /// Non-consuming. Check READY_MSG.wParam before scheduling the normal paint.
    pub(crate) fn needs_repaint(&self, token: usize) -> bool {
        if token != self.inner.token || !self.inner.on_ui_thread() {
            return false;
        }
        let state = lock(&self.inner.state);
        matches!(state.phase, Phase::Reserved | Phase::Fault) && self.inner.target_exists()
    }

    /// First bounded diagnostic, retained through close; no handles/paths in text.
    pub(crate) fn fault_reason(&self) -> Option<String> {
        lock(&self.inner.state).fault.map(Fault::text)
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.inner.shutdown();
        if self.inner.attached.load(Ordering::Acquire)
            && unsafe {
                RemoveWindowSubclass(self.inner.hwnd, Some(window_lifetime), self.inner.token)
            } != 0
            && self.inner.attached.swap(false, Ordering::AcqRel)
        {
            unsafe { drop(Arc::from_raw(Arc::as_ptr(&self.inner))) };
        }
        // If removal unexpectedly fails, retain only the subclass's Arc until
        // its WM_NCDESTROY. Resources are already closed; never free live refdata.
    }
}

unsafe extern "system" fn window_lifetime(
    hwnd: isize,
    message: u32,
    wp: usize,
    lp: isize,
    id: usize,
    refdata: usize,
) -> isize {
    if message != WM_NCDESTROY {
        return DefSubclassProc(hwnd, message, wp, lp);
    }
    let inner = Arc::from_raw(refdata as *const Inner);
    inner.attached.store(false, Ordering::Release);
    // Mark Closed before joining: no worker may post to a later HWND generation.
    inner.shutdown();
    RemoveWindowSubclass(hwnd, Some(window_lifetime), id);
    let result = DefSubclassProc(hwnd, message, wp, lp);
    drop(inner);
    result
}

fn worker_loop(inner: &Inner, stop: HANDLE, request: HANDLE, latency: HANDLE) -> Result<(), Fault> {
    loop {
        // No latency handle in the idle wait set: no consumption or polling.
        match unsafe { WaitForMultipleObjects(2, [stop, request].as_ptr(), 0, INFINITE) } {
            WAIT_OBJECT_0 => return Ok(()),
            value if value == WAIT_OBJECT_0 + 1 => {}
            WAIT_FAILED => return Err(Fault::last("wait for permit demand")),
            _ => return Err(Fault::simple("unexpected permit demand wait result")),
        }
        if lock(&inner.state).phase != Phase::Waiting {
            continue;
        }
        #[cfg(test)]
        inner.waits.fetch_add(1, Ordering::Relaxed);
        // Stop wins if both handles are ready. Only this one waiter may reserve.
        let result =
            unsafe { WaitForMultipleObjects(2, [stop, latency].as_ptr(), 0, WAIT_LIMIT_MS) };
        match result {
            WAIT_OBJECT_0 => return Ok(()),
            value if value == WAIT_OBJECT_0 + 1 => {
                let mut state = lock(&inner.state);
                if state.phase == Phase::Closed {
                    return Ok(());
                }
                if state.phase == Phase::Waiting {
                    state.phase = Phase::Reserved;
                    inner.post(&mut state);
                    if state.phase == Phase::Fault {
                        return Ok(());
                    }
                }
            }
            WAIT_TIMEOUT => {
                return Err(Fault::simple("latency slot wait timed out after 1000 ms"));
            }
            WAIT_FAILED => return Err(Fault::last("wait for latency slot")),
            _ => return Err(Fault::simple("unexpected latency slot wait result")),
        }
    }
}

#[cfg(test)]
#[path = "permit_tests.rs"]
mod tests;
