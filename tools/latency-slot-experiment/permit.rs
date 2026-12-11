//! Experimental single-slot admission. No swap chain, timer or rendering code.
//! Requires windows-sys = 0.52.0; see permit_contract.md for features/lifetime.

use std::{
    marker::PhantomData,
    ptr::null,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicUsize, Ordering},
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
#[repr(u8)]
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
    phase: AtomicU8,
    // One fixed-size first-fault record; no log queue or backoff/retry loop.
    // The winning immutable Box is freed only in State::drop, after all Arc
    // readers/worker have gone. Losing publishers immediately free their Box.
    fault: AtomicPtr<Fault>,
}
impl State {
    fn new() -> Self {
        Self {
            phase: AtomicU8::new(Phase::Idle as u8),
            fault: AtomicPtr::new(std::ptr::null_mut()),
        }
    }
    fn phase(&self) -> Phase {
        match self.phase.load(Ordering::Acquire) {
            0 => Phase::Idle,
            1 => Phase::Waiting,
            2 => Phase::Reserved,
            3 => Phase::Fault,
            _ => Phase::Closed,
        }
    }
    fn transition(&self, from: Phase, to: Phase) -> bool {
        self.phase
            .compare_exchange(from as u8, to as u8, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
    fn close(&self) {
        self.phase.store(Phase::Closed as u8, Ordering::Release);
    }
    fn fault(&self) -> Option<Fault> {
        let ptr = self.fault.load(Ordering::Acquire);
        // Immutable after publication, owned by this State for its full lifetime.
        unsafe { ptr.as_ref().copied() }
    }
    fn fail(&self, fault: Fault) {
        if self.fault.load(Ordering::Acquire).is_null() {
            let ptr = Box::into_raw(Box::new(fault));
            if self
                .fault
                .compare_exchange(
                    std::ptr::null_mut(),
                    ptr,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
            {
                unsafe { drop(Box::from_raw(ptr)) };
            }
        }
        loop {
            let current = self.phase();
            if matches!(current, Phase::Closed | Phase::Fault)
                || self.transition(current, Phase::Fault)
            {
                break;
            }
        }
    }
    fn error(&self) -> String {
        self.fault()
            .unwrap_or(Fault::simple("latency permit is closed"))
            .text()
    }
}
impl Drop for State {
    fn drop(&mut self) {
        let ptr = *self.fault.get_mut();
        if !ptr.is_null() {
            unsafe { drop(Box::from_raw(ptr)) };
        }
    }
}

struct Inner {
    hwnd: isize,
    ui_thread: u32,
    token: usize,
    state: State,
    // Immutable borrowed views of resources; no hot-path mutex. The UI thread
    // closes them only after Closed + join, when neither reader can use them.
    latency: HANDLE,
    request: HANDLE,
    resources: Mutex<Option<Resources>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    attached: AtomicBool,
    #[cfg(test)]
    waits: AtomicUsize,
    #[cfg(test)]
    kicks: AtomicUsize,
    #[cfg(test)]
    hold_before_post: Mutex<Option<(HANDLE, HANDLE)>>,
    #[cfg(test)]
    panic_on_demand: AtomicBool,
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
    fn post(&self) {
        // WM_NCDESTROY/Drop joins us before allowing HWND lifetime to end. Thus
        // even a post concurrent with close can only address the old window;
        // queued messages additionally require matching token + live phase.
        if self.state.phase() == Phase::Closed {
            return;
        }
        if !self.target_exists() {
            self.state
                .fail(Fault::simple("permit target window was destroyed"));
        } else if unsafe { PostMessageW(self.hwnd, READY_MSG, self.token, 0) } == 0 {
            self.state
                .fail(Fault::last("post latency permit READY_MSG"));
        }
    }
    fn fault_and_notify(&self, fault: Fault) {
        if self.state.phase() != Phase::Closed {
            self.state.fail(fault);
            self.post();
        }
    }
    fn shutdown(&self) {
        {
            self.state.close();
            if let Some(resources) = lock(&self.resources).as_ref() {
                unsafe { SetEvent(resources.stop.0) };
            }
        }
        // Worker only makes kernel waits + PostMessage, with no UI calls needing
        // dispatch and no external callbacks. Join without pumping the UI queue.
        if let Some(worker) = lock(&self.worker).take() {
            if worker.join().is_err() {
                self.state
                    .fail(Fault::simple("permit worker panicked during shutdown"));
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
            state: State::new(),
            latency,
            request,
            resources: Mutex::new(Some(resources)),
            worker: Mutex::new(None),
            attached: AtomicBool::new(false),
            #[cfg(test)]
            waits: AtomicUsize::new(0),
            #[cfg(test)]
            kicks: AtomicUsize::new(0),
            #[cfg(test)]
            hold_before_post: Mutex::new(None),
            #[cfg(test)]
            panic_on_demand: AtomicBool::new(false),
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
        let state = &self.inner.state;
        if matches!(state.phase(), Phase::Closed | Phase::Fault) {
            return Err(state.error());
        }
        if !self.inner.target_exists() {
            state.fail(Fault::simple("permit target window was destroyed"));
            return Err(state.error());
        }
        loop {
            match state.phase() {
                Phase::Reserved => {
                    if state.transition(Phase::Reserved, Phase::Idle) {
                        return Ok(true);
                    }
                    // Only a concurrently published fault can win this CAS.
                }
                Phase::Waiting => return Ok(false),
                Phase::Idle => match unsafe { WaitForSingleObject(self.inner.latency, 0) } {
                    WAIT_OBJECT_0 => {
                        return if matches!(state.phase(), Phase::Fault | Phase::Closed) {
                            Err(state.error())
                        } else {
                            Ok(true)
                        };
                    }
                    WAIT_TIMEOUT => {
                        if !state.transition(Phase::Idle, Phase::Waiting) {
                            return Err(state.error());
                        }
                        #[cfg(test)]
                        self.inner.kicks.fetch_add(1, Ordering::Relaxed);
                        if unsafe { SetEvent(self.inner.request) } == 0 {
                            state.fail(Fault::last("wake latency permit worker"));
                            return Err(state.error());
                        }
                        return Ok(false);
                    }
                    WAIT_FAILED => {
                        state.fail(Fault::last("zero-ms latency slot try"));
                        return Err(state.error());
                    }
                    _ => {
                        state.fail(Fault::simple("unexpected zero-ms latency wait result"));
                        return Err(state.error());
                    }
                },
                Phase::Fault | Phase::Closed => return Err(state.error()),
            }
        }
    }

    /// Non-consuming. Check READY_MSG.wParam before scheduling the normal paint.
    pub(crate) fn needs_repaint(&self, token: usize) -> bool {
        if token != self.inner.token || !self.inner.on_ui_thread() {
            return false;
        }
        matches!(self.inner.state.phase(), Phase::Reserved | Phase::Fault)
            && self.inner.target_exists()
    }

    /// First bounded diagnostic, retained through close; no handles/paths in text.
    pub(crate) fn fault_reason(&self) -> Option<String> {
        self.inner.state.fault().map(Fault::text)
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
        if inner.state.phase() != Phase::Waiting {
            continue;
        }
        #[cfg(test)]
        if inner.panic_on_demand.swap(false, Ordering::AcqRel) {
            panic!("injected permit-worker panic");
        }
        #[cfg(test)]
        inner.waits.fetch_add(1, Ordering::Relaxed);
        // Stop wins if both handles are ready. Only this one waiter may reserve.
        let result =
            unsafe { WaitForMultipleObjects(2, [stop, latency].as_ptr(), 0, WAIT_LIMIT_MS) };
        match result {
            WAIT_OBJECT_0 => return Ok(()),
            value if value == WAIT_OBJECT_0 + 1 => {
                if inner.state.transition(Phase::Waiting, Phase::Reserved) {
                    #[cfg(test)]
                    {
                        let hold = *lock(&inner.hold_before_post);
                        if let Some((entered, resume)) = hold {
                            unsafe { SetEvent(entered) };
                            if unsafe {
                                WaitForMultipleObjects(2, [stop, resume].as_ptr(), 0, INFINITE)
                            } != WAIT_OBJECT_0 + 1
                            {
                                return Ok(());
                            }
                        }
                    }
                    inner.post();
                    if inner.state.phase() == Phase::Fault {
                        return Ok(());
                    }
                } else if matches!(inner.state.phase(), Phase::Closed | Phase::Fault) {
                    return Ok(());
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
