//! Opt-in QA trace of distinct animation updates completed by the normal window.
//! Values are buffered until window close; the normal path performs no file IO.
#[cfg(feature = "content-qa")]
pub(crate) mod content;
pub(crate) mod present;
use std::{
    cell::RefCell,
    fs::OpenOptions,
    io::{BufWriter, Write},
    path::PathBuf,
    time::Instant,
};
struct Trace {
    path: PathBuf,
    origin: Instant,
    start: Option<Instant>,
    phase: usize,
    width: f32,
    hot: i32,
    rows: Vec<(usize, u128, u128, &'static str, f32, i32)>,
}
thread_local! {static TRACE:RefCell<Option<Trace>>=RefCell::new(std::env::var_os("HARBORDOCK_FRAME_TRACE").map(|p|Trace{ path:p.into(),origin:Instant::now(), start:None,phase:0,width:0.,hot:-1,rows:Vec::new()}));}
pub fn phase(n: usize) {
    present::phase(n);
    #[cfg(feature = "content-qa")]
    content::phase(n);
    TRACE.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            t.phase = n;
        }
    });
}
pub fn step() {
    TRACE.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            t.start.get_or_insert_with(Instant::now);
        }
    });
}
pub fn finish(backend: &'static str) {
    TRACE.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            if let Some(s) = t.start.take() {
                let e = Instant::now();
                if t.rows.len() < 100_000 {
                    t.rows.push((
                        t.phase,
                        (e - t.origin).as_micros(),
                        (e - s).as_micros(),
                        backend,
                        t.width,
                        t.hot,
                    ));
                }
            }
        }
    });
}
pub fn save() {
    #[cfg(feature = "content-qa")]
    if let Err(error) = content::save() {
        crate::emit_debug_string(&format!("HarborDock content trace save failed: {error}"));
    }
    if let Err(err) = present::save() {
        crate::emit_debug_string(&format!("HarborDock telemetry save fallback: {err}"));
    }
    TRACE.with(|t| {
        if let Some(t) = t.borrow_mut().take() {
            if let Ok(f) = OpenOptions::new().write(true).create_new(true).open(t.path) {
                let mut w = BufWriter::new(f);
                let _ = writeln!(w, "phase,end_us,step_to_submit_us,backend,width_dip,hot");
                for (p, e, d, b, width, hot) in t.rows {
                    let _ = writeln!(w, "{p},{e},{d},{b},{width:.4},{hot}");
                }
            }
        }
    });
}

/// The replay driver supplies its own leave event; the cursor belongs to a different Win32 desktop.
pub fn track_system_cursor() -> bool {
    thread_local! {static NATIVE:bool=!(std::env::var_os("HARBORDOCK_FRAME_TRACE").is_some() && std::env::var_os("HARBORDOCK_REPLAY_INPUT").as_deref()==Some(std::ffi::OsStr::new("1")));}
    NATIVE.with(|v| *v)
}
pub fn pose(width: f32, hot: Option<usize>) {
    TRACE.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            t.width = width;
            t.hot = hot.map_or(-1, |i| i as i32);
        }
    })
}
