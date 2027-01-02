use std::{
    cell::RefCell,
    ffi::{c_void, OsStr},
    fs::{self, OpenOptions},
    io::{self, BufWriter, Write},
    marker::PhantomData,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
    rc::Rc,
};

const MAX_EVENTS: usize = 32_768;
const MAX_PENDING: usize = 16;
const REPARSE_POINT: u32 = 0x400;
const USER_OBJECT_NAME: i32 = 2;
const DESKTOP_READ_OBJECTS: u32 = 1;
const MONITOR_NEAREST: u32 = 2;

#[repr(C)]
#[derive(Default)]
struct FileTime {
    low: u32,
    high: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
    fn GetCurrentProcess() -> isize;
    fn GetCurrentThreadId() -> u32;
    fn GetProcessTimes(
        process: isize,
        created: *mut FileTime,
        exited: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    fn GetThreadDesktop(thread: u32) -> isize;
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> isize;
    fn CloseDesktop(desktop: isize) -> i32;
    fn GetUserObjectInformationW(
        object: isize,
        index: i32,
        information: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> i32;
    fn MonitorFromWindow(window: isize, flags: u32) -> isize;
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Backend {
    Layered,
    LiveBitBlt,
    GdiBitBlt,
}

impl Backend {
    fn name(self) -> &'static str {
        match self {
            Self::Layered => "layered",
            Self::LiveBitBlt => "live-bitblt",
            Self::GdiBitBlt => "gdi-bitblt",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Surface {
    monitor: isize,
    width: i32,
    height: i32,
    backend: Backend,
}

struct Event {
    surface: Surface,
    epoch: u64,
    phase: usize,
    output: u64,
    end_qpc: i64,
}

struct Capture {
    path: PathBuf,
    desktop: String,
    window: isize,
    frequency: i64,
    created: u64,
    start_qpc: i64,
    last_qpc: i64,
    epoch: u64,
    phase: usize,
    surface: Option<Surface>,
    output: u64,
    events: Vec<Event>,
    pending: usize,
    dropped: u64,
    failed: u64,
    clock_regressions: u64,
}

enum State {
    Off,
    Active(Capture),
    Closed,
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State::Off) };
}

#[must_use]
pub(crate) struct Attempt {
    event: Option<Event>,
    owner: PhantomData<Rc<()>>,
}

impl Attempt {
    #[inline]
    pub(crate) fn submit(mut self, operation: impl FnOnce() -> bool) -> bool {
        let succeeded = operation();
        let ended = if succeeded && self.event.is_some() {
            counter()
        } else {
            None
        };
        self.finish(succeeded, ended);
        succeeded
    }

    fn finish(&mut self, succeeded: bool, ended: Option<i64>) {
        let Some(event) = self.event.take() else {
            return;
        };
        STATE.with(|slot| {
            if let State::Active(capture) = &mut *slot.borrow_mut() {
                capture.finish(event, succeeded, ended);
            }
        });
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        self.finish(false, None);
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn counter() -> Option<i64> {
    let mut ticks = 0;
    (unsafe { QueryPerformanceCounter(&mut ticks) } != 0 && ticks >= 0).then_some(ticks)
}

fn desktop_name(desktop: isize) -> io::Result<String> {
    let mut buffer = [0u16; 256];
    let mut needed = 0;
    if desktop == 0
        || unsafe {
            GetUserObjectInformationW(
                desktop,
                USER_OBJECT_NAME,
                buffer.as_mut_ptr().cast(),
                std::mem::size_of_val(&buffer) as u32,
                &mut needed,
            )
        } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let length = buffer.iter().position(|value| *value == 0).unwrap_or(256);
    String::from_utf16(&buffer[..length]).map_err(|_| invalid("invalid desktop name"))
}

pub(crate) fn private_desktop() -> io::Result<String> {
    let current = desktop_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) })?;
    if !current.starts_with("HarborRecheck-") {
        return Err(invalid(
            "content probe requires an owned HarborRecheck desktop",
        ));
    }
    let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READ_OBJECTS) };
    if input == 0 {
        return Err(io::Error::last_os_error());
    }
    let input_name = desktop_name(input);
    let closed = unsafe { CloseDesktop(input) };
    if closed == 0 || current.eq_ignore_ascii_case(&input_name?) {
        return Err(invalid("content probe requires a non-input desktop"));
    }
    Ok(current)
}

fn local_plain_path(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        || path.components().any(|component| match component {
            Component::ParentDir => true,
            Component::Normal(name) => name.to_string_lossy().contains(':'),
            _ => false,
        })
    {
        return Err(invalid(
            "content probe requires a local absolute path without traversal or ADS",
        ));
    }
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_attributes() & REPARSE_POINT != 0 => {
                return Err(invalid("content probe refuses reparse paths"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn isolated_output(path: &Path) -> io::Result<()> {
    local_plain_path(path)?;
    if path.extension() != Some(OsStr::new("trace")) {
        return Err(invalid("content probe requires a fresh .trace file"));
    }
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => return Err(invalid("content probe output already exists")),
    }
    let root = path
        .parent()
        .ok_or_else(|| invalid("missing output root"))?;
    if root.parent().is_none() || !fs::metadata(root)?.is_dir() {
        return Err(invalid("content probe output root must already exist"));
    }
    for key in [
        "LOCALAPPDATA",
        "APPDATA",
        "USERPROFILE",
        "PUBLIC",
        "PROGRAMDATA",
        "TEMP",
        "TMP",
        "HARBORDOCK_FRAME_TRACE",
    ] {
        let target = PathBuf::from(std::env::var_os(key).ok_or_else(|| invalid(key))?);
        if target == root || !target.starts_with(root) || target == path {
            return Err(invalid(
                "content probe environment is outside its live root",
            ));
        }
        local_plain_path(&target)?;
    }
    Ok(())
}

pub(crate) fn active() -> bool {
    STATE.with(|slot| matches!(*slot.borrow(), State::Active(_)))
}

pub(crate) fn start(window: isize) -> io::Result<()> {
    let Some(path) = std::env::var_os("HARBORDOCK_CONTENT_TRACE").filter(|path| !path.is_empty())
    else {
        return Ok(());
    };
    if std::env::var_os("HARBORDOCK_CONTENT_PROBE").as_deref()
        != Some(OsStr::new("owned-private-v1"))
        || std::env::var_os("HARBORDOCK_REPLAY_INPUT").as_deref() != Some(OsStr::new("1"))
    {
        return Err(invalid(
            "content probe requires explicit owned-private-v1 replay authorization",
        ));
    }
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(window, &mut process) };
    if window == 0 || process != std::process::id() || thread != unsafe { GetCurrentThreadId() } {
        return Err(invalid(
            "content probe requires this thread's own Dock window",
        ));
    }
    let desktop = private_desktop()?;
    let path = PathBuf::from(path);
    isolated_output(&path)?;
    let mut frequency = 0;
    if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 || frequency <= 0 {
        return Err(invalid("content probe QPC frequency unavailable"));
    }
    let (mut created, mut exited, mut kernel, mut user) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let start_qpc = counter().ok_or_else(|| invalid("content probe QPC unavailable"))?;
    STATE.with(|slot| {
        let mut state = slot.borrow_mut();
        if !matches!(*state, State::Off) {
            return Err(invalid(
                "content probe cannot restart in the same UI thread",
            ));
        }
        *state = State::Active(Capture {
            path,
            desktop,
            window,
            frequency,
            created: (u64::from(created.high) << 32) | u64::from(created.low),
            start_qpc,
            last_qpc: start_qpc,
            epoch: 0,
            phase: 0,
            surface: None,
            output: 0,
            events: Vec::with_capacity(MAX_EVENTS),
            pending: 0,
            dropped: 0,
            failed: 0,
            clock_regressions: 0,
        });
        Ok(())
    })
}

#[inline]
pub(crate) fn begin(
    window: isize,
    width: i32,
    height: i32,
    backend: Backend,
    submit: bool,
) -> Attempt {
    let mut attempt = Attempt {
        event: None,
        owner: PhantomData,
    };
    if !submit || width <= 0 || height <= 0 {
        return attempt;
    }
    STATE.with(|slot| {
        let mut state = slot.borrow_mut();
        let State::Active(capture) = &mut *state else {
            return;
        };
        if window != capture.window {
            return;
        }
        if capture.pending == MAX_PENDING {
            capture.dropped = capture.dropped.saturating_add(1);
            return;
        }
        let monitor = unsafe { MonitorFromWindow(window, MONITOR_NEAREST) };
        if monitor == 0 {
            capture.failed = capture.failed.saturating_add(1);
            return;
        }
        let surface = Surface {
            monitor,
            width,
            height,
            backend,
        };
        if capture.surface.is_some_and(|previous| previous != surface) {
            capture.epoch = capture.epoch.saturating_add(1);
        }
        if capture
            .surface
            .is_none_or(|previous| previous.monitor != monitor)
        {
            capture.output = capture.output.saturating_add(1);
        }
        capture.surface = Some(surface);
        capture.pending += 1;
        attempt.event = Some(Event {
            surface,
            epoch: capture.epoch,
            phase: capture.phase,
            output: capture.output,
            end_qpc: 0,
        });
    });
    attempt
}

pub(crate) fn phase(phase: usize) {
    STATE.with(|slot| {
        if let State::Active(capture) = &mut *slot.borrow_mut() {
            capture.phase = phase;
        }
    });
}

pub(crate) fn new_epoch(window: isize) {
    STATE.with(|slot| {
        if let State::Active(capture) = &mut *slot.borrow_mut() {
            if window == capture.window {
                capture.epoch = capture.epoch.saturating_add(1);
            }
        }
    });
}

impl Capture {
    fn finish(&mut self, mut event: Event, succeeded: bool, ended: Option<i64>) {
        self.pending = self.pending.saturating_sub(1);
        if !succeeded || event.epoch != self.epoch {
            self.failed = self.failed.saturating_add(1);
            return;
        }
        let Some(ended) = ended.filter(|ended| *ended >= self.last_qpc) else {
            self.clock_regressions = self.clock_regressions.saturating_add(1);
            return;
        };
        self.last_qpc = ended;
        if self.events.len() == MAX_EVENTS {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        event.end_qpc = ended;
        self.events.push(event);
    }

    fn write(mut self, ended: i64) -> io::Result<()> {
        if ended < self.last_qpc {
            self.clock_regressions = self.clock_regressions.saturating_add(1);
        }
        if private_desktop()? != self.desktop {
            return Err(invalid("content probe desktop changed before seal"));
        }
        isolated_output(&self.path)?;
        let complete = self.dropped == 0
            && self.failed == 0
            && self.pending == 0
            && self.clock_regressions == 0;
        let temporary = self
            .path
            .with_extension(format!("trace.part-{}", std::process::id()));
        local_plain_path(&temporary)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let mut writer = BufWriter::new(file);
        writeln!(writer, "schema=harbordock-content-qpc-v1")?;
        writeln!(writer, "pid={}", std::process::id())?;
        writeln!(writer, "creation_filetime={}", self.created)?;
        writeln!(writer, "frequency={}", self.frequency)?;
        writeln!(writer, "start_qpc={}", self.start_qpc)?;
        writeln!(writer, "end_qpc={ended}")?;
        writeln!(writer, "complete={complete}")?;
        writeln!(writer, "event_count={}", self.events.len())?;
        writeln!(writer, "dropped={}", self.dropped)?;
        writeln!(writer, "failed={}", self.failed)?;
        writeln!(writer, "pending={}", self.pending)?;
        writeln!(writer, "duplicates=0")?;
        writeln!(writer, "clock_regressions={}", self.clock_regressions)?;
        writeln!(writer, "[events]")?;
        writeln!(
            writer,
            "sequence,end_qpc,stream,epoch,phase,backend,output,width,height,window"
        )?;
        for (index, event) in self.events.iter().enumerate() {
            writeln!(
                writer,
                "{},{},1,{},{},{},{},{},{},1",
                index + 1,
                event.end_qpc,
                event.epoch,
                event.phase,
                event.surface.backend.name(),
                event.output,
                event.surface.width,
                event.surface.height,
            )?;
        }
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);
        fs::hard_link(&temporary, &self.path)?;
        fs::remove_file(temporary)
    }
}

pub(crate) fn save() -> io::Result<()> {
    STATE.with(|slot| {
        let state = std::mem::replace(&mut *slot.borrow_mut(), State::Closed);
        if let State::Active(capture) = state {
            let ended = counter().ok_or_else(|| invalid("content probe seal QPC unavailable"))?;
            capture.write(ended)?;
        }
        Ok(())
    })
}
