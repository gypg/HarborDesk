//! Diagnostic payload, copied ONLY into a new 876345d1 source snapshot.
//! No USER32 calls, file IO, allocation, locks, or waiting in event producers.
use std::{
    cell::Cell,
    fs::{File, OpenOptions},
    io::{self, BufWriter, Write},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst},
        Mutex, OnceLock,
    },
};

pub const COMMIT: &str = "876345d1ad51e91e0d53dcca6eb12c2ecc3acede";
const CAPACITY: usize = 131_072;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Token {
    pub generation: usize,
    pub ticket: usize,
}

#[derive(Clone, Copy, Debug)]
struct Event {
    ticks: i64,
    token: Token,
    phase: usize,
    clock: bool,
    stage: &'static str,
    value: i64,
}

struct Collector {
    slots: Box<[OnceLock<Event>]>,
    reserved: AtomicUsize,
    active: AtomicUsize,
    sealed: AtomicBool,
    after_seal: AtomicUsize,
}

struct Admission<'a>(&'a Collector);
impl Drop for Admission<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, SeqCst);
    }
}

struct Snapshot {
    rows: Vec<(usize, Event)>,
    capacity: usize,
    reserved: usize,
    overflow: usize,
    unfinished_slots: usize,
    after_seal: usize,
}

impl Collector {
    fn new(capacity: usize) -> Self {
        Self {
            slots: (0..capacity).map(|_| OnceLock::new()).collect(),
            reserved: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            sealed: AtomicBool::new(false),
            after_seal: AtomicUsize::new(0),
        }
    }
    fn admit(&self) -> Option<Admission<'_>> {
        // A sealer either observes this active writer, or this writer observes
        // sealed=true and cannot touch a slot. SeqCst supplies that total order.
        self.active.fetch_add(1, SeqCst);
        let admission = Admission(self);
        if self.sealed.load(SeqCst) {
            self.after_seal.fetch_add(1, SeqCst);
            return None;
        }
        Some(admission)
    }
    fn push_admitted(&self, event: Event, _admission: &Admission<'_>) {
        let index = self.reserved.fetch_add(1, SeqCst);
        if let Some(slot) = self.slots.get(index) {
            // Exactly one writer owns each index. OnceLock provides publication
            // without unsafe memory or a contended producer mutex.
            let _ = slot.set(event);
        }
    }
    fn push(&self, event: Event) {
        if let Some(admission) = self.admit() {
            self.push_admitted(event, &admission);
        }
    }
    fn seal(&self) -> Snapshot {
        self.sealed.store(true, SeqCst);
        // Shutdown only, after joining the vblank worker. Never in the frame loop.
        while self.active.load(SeqCst) != 0 {
            std::thread::yield_now();
        }
        let reserved = self.reserved.load(SeqCst);
        let rows: Vec<_> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.get().copied().map(|row| (i, row)))
            .collect();
        Snapshot {
            capacity: self.slots.len(),
            unfinished_slots: reserved.min(self.slots.len()) - rows.len(),
            rows,
            reserved,
            overflow: reserved.saturating_sub(self.slots.len()),
            after_seal: self.after_seal.load(SeqCst),
        }
    }
}

struct Session {
    collector: Collector,
    origin: i64,
    frequency: i64,
    clock_errors: AtomicU64,
    phase: AtomicUsize,
    output: Mutex<Option<File>>,
}
static SESSION: OnceLock<Session> = OnceLock::new();
static NEXT_TICKET: AtomicUsize = AtomicUsize::new(1);
thread_local! { static CONTEXT: Cell<Token> = const { Cell::new(Token { generation: 0, ticket: 0 }) }; }

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
}

fn counter() -> i64 {
    #[cfg(windows)]
    unsafe {
        let mut value = 0;
        if QueryPerformanceCounter(&mut value) != 0 {
            return value;
        }
    }
    0
}

/// Allocate/reserve output before entering any window or animation loop.
/// The empty file on a crash is deliberately NOT a valid completed trace.
pub fn init() -> Result<(), String> {
    let Some(path) = std::env::var_os("HARBORDOCK_STAGE_TRACE").filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    let mut frequency = 0;
    #[cfg(windows)]
    unsafe {
        QueryPerformanceFrequency(&mut frequency);
    }
    let origin = counter();
    if frequency <= 0 || origin <= 0 {
        return Err("frame-stage-probe: QPC unavailable".into());
    }
    let output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            format!(
                "frame-stage-probe: output reservation failed ({:?})",
                e.kind()
            )
        })?;
    SESSION
        .set(Session {
            collector: Collector::new(CAPACITY),
            origin,
            frequency,
            clock_errors: AtomicU64::new(0),
            phase: AtomicUsize::new(0),
            output: Mutex::new(Some(output)),
        })
        .map_err(|_| "frame-stage-probe: already initialized")?;
    mark("probe_begin", 0);
    Ok(())
}

pub fn token(generation: usize) -> Token {
    Token {
        generation,
        ticket: NEXT_TICKET.fetch_add(1, SeqCst),
    }
}

pub fn current() -> Token {
    CONTEXT.with(Cell::get)
}

fn emit(token: Token, clock: bool, stage: &'static str, value: i64) {
    if let Some(s) = SESSION.get() {
        let ticks = counter() - s.origin;
        if ticks < 0 {
            s.clock_errors.fetch_add(1, SeqCst);
        }
        s.collector.push(Event {
            ticks,
            token,
            phase: s.phase.load(SeqCst),
            clock,
            stage,
            value,
        });
    }
}

pub fn mark(stage: &'static str, value: i64) {
    emit(current(), false, stage, value);
}
pub fn clock(token: Token, stage: &'static str, value: i64) {
    emit(token, true, stage, value);
}
pub fn ui(token: Token, stage: &'static str, value: i64) {
    emit(token, false, stage, value);
}
pub fn phase(value: usize) {
    if let Some(s) = SESSION.get() {
        s.phase.store(value, SeqCst);
    }
    mark("phase", value as i64);
}

pub struct Scope {
    previous: Token,
    token: Token,
    end: &'static str,
}
pub fn scope(token: Token, begin: &'static str, end: &'static str, value: i64) -> Scope {
    let previous = CONTEXT.with(|c| c.replace(token));
    mark(begin, value);
    Scope {
        previous,
        token,
        end,
    }
}
pub fn paint_scope() -> Scope {
    let previous = current();
    let orphan = previous.ticket == 0;
    scope(
        if orphan { token(0) } else { previous },
        "paint_begin",
        "paint_end",
        orphan as i64,
    )
}
impl Drop for Scope {
    fn drop(&mut self) {
        ui(self.token, self.end, 0);
        CONTEXT.with(|c| c.set(self.previous));
    }
}

pub struct Span {
    token: Token,
    end: &'static str,
    value: i64,
}
pub fn span(begin: &'static str, end: &'static str) -> Span {
    mark(begin, 0);
    Span {
        token: current(),
        end,
        value: 0,
    }
}
impl Span {
    pub fn end(mut self, value: i64) {
        self.value = value;
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        ui(self.token, self.end, self.value);
    }
}

impl Snapshot {
    fn write(
        &self,
        out: impl Write,
        frequency: i64,
        clock_errors: u64,
        ok: bool,
    ) -> io::Result<()> {
        let mut out = BufWriter::new(out);
        writeln!(out, "{{\"type\":\"header\",\"schema\":1,\"diagnostic\":true,\"source_commit\":\"{COMMIT}\",\"qpc_frequency_hz\":{frequency},\"capacity\":{}}}", self.capacity)?;
        for (seq, r) in &self.rows {
            writeln!(out, "{{\"type\":\"event\",\"seq\":{seq},\"ticks\":{},\"generation\":{},\"ticket\":{},\"phase\":{},\"lane\":\"{}\",\"stage\":\"{}\",\"value\":{}}}",
                r.ticks, r.token.generation, r.token.ticket, r.phase,
                if r.clock { "clock" } else { "ui" }, r.stage, r.value)?;
        }
        let count = |stage| self.rows.iter().filter(|(_, r)| r.stage == stage).count();
        let interactive = count("interactive_begin") > 0;
        let joined = count("clock_create") == count("clock_join_end")
            && !self
                .rows
                .iter()
                .any(|(_, r)| r.stage == "clock_join_end" && r.value != 0);
        let normal = ok && (!interactive || (count("window_destroy") > 0 && joined));
        writeln!(out, "{{\"type\":\"footer\",\"normal_shutdown\":{normal},\"run_ok\":{ok},\"worker_joined\":{joined},\"reserved\":{},\"written\":{},\"overflow\":{},\"unfinished_slots\":{},\"after_seal\":{},\"clock_errors\":{clock_errors}}}",
            self.reserved, self.rows.len(), self.overflow, self.unfinished_slots, self.after_seal)?;
        out.flush()
    }
}

/// Invoked once after run() returns; the window and its frame worker are gone.
pub fn finish(ok: bool) -> Result<(), String> {
    let Some(s) = SESSION.get() else {
        return Ok(());
    };
    mark("run_exit", ok as i64);
    let snapshot = s.collector.seal();
    let mut output = s
        .output
        .lock()
        .map_err(|_| "frame-stage-probe: output lock poisoned")?;
    let file = output
        .take()
        .ok_or("frame-stage-probe: output already finalized")?;
    snapshot
        .write(file, s.frequency, s.clock_errors.load(SeqCst), ok)
        .map_err(|e| format!("frame-stage-probe: output failed ({:?})", e.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc, Barrier};

    fn event(ticket: usize, ticks: i64) -> Event {
        Event {
            ticks,
            token: Token {
                generation: 4,
                ticket,
            },
            phase: 2,
            clock: true,
            stage: "post_begin",
            value: 0,
        }
    }
    #[test]
    fn capacity_is_bounded_and_loss_is_reported() {
        let c = Collector::new(2);
        for i in 0..5 {
            c.push(event(i + 1, i as i64));
        }
        let s = c.seal();
        assert_eq!(
            (s.rows.len(), s.reserved, s.overflow, s.unfinished_slots),
            (2, 5, 3, 0)
        );
        c.push(event(9, 9));
        assert_eq!(c.seal().after_seal, 1);
    }
    #[test]
    fn timestamps_need_not_follow_slot_reservation_order() {
        let c = Collector::new(3);
        c.push(event(1, 20));
        c.push(event(1, 10));
        let s = c.seal();
        assert_eq!(s.rows[0].1.ticks, 20);
        assert_eq!(s.rows[1].1.ticks, 10);
    }
    #[test]
    fn concurrently_handed_off_events_have_unique_committed_slots() {
        let c = Arc::new(Collector::new(16_000));
        let start = Arc::new(Barrier::new(9));
        let workers: Vec<_> = (0..8)
            .map(|lane| {
                let (c, start) = (c.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    for i in 0..2_000 {
                        c.push(event(lane * 2_000 + i + 1, i as i64));
                    }
                })
            })
            .collect();
        start.wait();
        for worker in workers {
            worker.join().unwrap();
        }
        let s = c.seal();
        let ids: std::collections::HashSet<_> =
            s.rows.iter().map(|(_, r)| r.token.ticket).collect();
        assert_eq!(ids.len(), 16_000);
        assert_eq!((s.reserved, s.overflow, s.unfinished_slots), (16_000, 0, 0));
    }
    #[test]
    fn clock_and_ui_ticket_allocators_never_alias_in_one_generation() {
        let workers: Vec<_> = (0..8)
            .map(|_| std::thread::spawn(|| (0..1_000).map(|_| token(7)).collect::<Vec<_>>()))
            .collect();
        let tokens: Vec<_> = workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect();
        assert!(tokens.iter().all(|t| t.generation == 7 && t.ticket != 0));
        let ids: std::collections::HashSet<_> = tokens.iter().map(|t| t.ticket).collect();
        assert_eq!(ids.len(), 8_000);
    }
    #[test]
    fn shutdown_waits_for_admitted_writer_and_refuses_late_writer() {
        let c = Arc::new(Collector::new(8));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let writer = {
            let c = c.clone();
            std::thread::spawn(move || {
                let permit = c.admit().unwrap();
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                c.push_admitted(event(1, 1), &permit);
            })
        };
        entered_rx.recv().unwrap();
        let sealer = {
            let c = c.clone();
            std::thread::spawn(move || c.seal())
        };
        while !c.sealed.load(SeqCst) {
            std::thread::yield_now();
        }
        c.push(event(2, 2));
        release_tx.send(()).unwrap();
        writer.join().unwrap();
        let s = sealer.join().unwrap();
        assert_eq!(
            (s.rows.len(), s.rows[0].1.token.ticket, s.after_seal),
            (1, 1, 1)
        );
    }
    #[test]
    fn incomplete_reservation_is_not_hidden() {
        let c = Collector::new(3);
        c.reserved.store(1, SeqCst);
        assert_eq!(c.seal().unfinished_slots, 1);
    }
    #[test]
    fn nested_paint_restores_outer_ticket() {
        let outer = token(8);
        {
            let _frame = scope(outer, "frame_enter", "frame_exit", 0);
            {
                let _paint = paint_scope();
                assert_eq!(current(), outer);
            }
            assert_eq!(current(), outer);
        }
        assert_eq!(current(), Token::default());
        let _paint = paint_scope();
        assert_ne!(current().ticket, 0);
        assert_eq!(current().generation, 0);
    }
    #[test]
    fn footer_requires_worker_join_and_window_destroy() {
        let c = Collector::new(16);
        for stage in ["interactive_begin", "clock_create", "window_destroy"] {
            let mut e = event(0, 0);
            e.stage = stage;
            c.push(e);
        }
        let s = c.seal();
        let mut out = Vec::new();
        s.write(&mut out, 10_000_000, 0, true).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("\"normal_shutdown\":false"));
        assert!(text.contains("\"worker_joined\":false"));
        assert!(!text.contains("Users"));
    }
    #[test]
    fn complete_footer_and_call_result_survive_serialization() {
        let c = Collector::new(16);
        for stage in [
            "interactive_begin",
            "clock_create",
            "clock_join_end",
            "window_destroy",
        ] {
            let mut e = event(0, 10);
            e.stage = stage;
            c.push(e);
        }
        let mut out = Vec::new();
        c.seal().write(&mut out, 10_000_000, 0, true).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("\"normal_shutdown\":true"));
        assert!(text.contains(COMMIT));
    }
    #[cfg(windows)]
    #[test]
    fn native_qpc_is_monotonic_without_a_window() {
        let mut previous = counter();
        assert!(previous > 0);
        for _ in 0..10_000 {
            let next = counter();
            assert!(next >= previous);
            previous = next;
        }
    }
}
