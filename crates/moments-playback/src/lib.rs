//! Coalesced, push-based image and silent video delivery. The worker owns its
//! decoder and never calls a UI or paints; the notification should just post
//! an asynchronous message that lets the UI take the latest frame.

pub use harbor_moments_media::MediaFrame;
use harbor_moments_media::{PhotoDecoder, VideoReader};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaKind {
    Photo,
    Video,
}

#[derive(Debug)]
pub enum Update {
    Frame {
        generation: u64,
        frame: Arc<MediaFrame>,
        serial: u64,
        completed_loops: u64,
    },
    Failed {
        generation: u64,
        message: String,
    },
}

/// [source x, y, width, height] for a centered, aspect-filling destination.
/// Uses integer products wide enough for every u32 input, even before decode limits.
pub fn source_crop([w, h]: [u32; 2], [dw, dh]: [u32; 2]) -> Option<[u32; 4]> {
    if [w, h, dw, dh].contains(&0) {
        return None;
    }
    let (w, h, dw, dh) = (u64::from(w), u64::from(h), u64::from(dw), u64::from(dh));
    let (cw, ch) = if w * dh > dw * h {
        ((h * dw / dh).max(1), h)
    } else {
        (w, (w * dh / dw).max(1))
    };
    Some([
        ((w - cw) / 2) as u32,
        ((h - ch) / 2) as u32,
        cw as u32,
        ch as u32,
    ])
}

#[derive(Default)]
struct Clock {
    previously_played: Duration,
    running_since: Option<Instant>,
}
impl Clock {
    fn elapsed(&self, now: Instant) -> Duration {
        self.previously_played.saturating_add(
            self.running_since
                .map_or(Duration::ZERO, |t| now.saturating_duration_since(t)),
        )
    }
    fn running(&mut self, run: bool, now: Instant) {
        if run && self.running_since.is_none() {
            self.running_since = Some(now);
        }
        if !run {
            self.previously_played = self.elapsed(now);
            self.running_since = None;
        }
    }
    fn moderate_lateness(&mut self, target: Duration, now: Instant) {
        if self.running_since.is_some()
            && self.elapsed(now).saturating_sub(target) > Duration::from_millis(250)
        {
            // If the decoder stalled or Windows resumed, start here instead of
            // decoding a backlog at full speed to catch elapsed wall time.
            self.previously_played = target;
            self.running_since = Some(now);
        }
    }
}

#[derive(Default)]
struct State {
    stop: bool,
    generation: u64,
    selection: Option<(PathBuf, MediaKind)>,
    paused: bool,
    ready: bool,
    clock: Clock,
    pending: Option<Update>,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn wait<'a>(&self, guard: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(guard).unwrap_or_else(|e| e.into_inner())
    }
    /// Return with the lock still held so pause/selection changes cannot race
    /// the publication of a due frame. No periodic wakeups during a pause.
    fn at(&self, gen: u64, deadline: Duration) -> Option<MutexGuard<'_, State>> {
        let mut s = self.lock();
        loop {
            if s.stop || s.generation != gen {
                return None;
            }
            if s.paused {
                s = self.wait(s);
                continue;
            }
            let delay = deadline.saturating_sub(s.clock.elapsed(Instant::now()));
            if delay.is_zero() {
                return Some(s);
            }
            s = self
                .changed
                .wait_timeout(s, delay.min(Duration::from_secs(60)))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    fn change_selection(&self, selected: Option<(PathBuf, MediaKind)>, paused: bool) -> u64 {
        let mut s = self.lock();
        s.generation = s.generation.wrapping_add(1);
        s.selection = selected;
        s.paused = paused;
        s.pending = None;
        s.ready = false;
        s.clock = Clock::default();
        let gen = s.generation;
        drop(s);
        self.changed.notify_one();
        gen
    }
}

/// One decoding thread, one outstanding decoded frame, and one coalesced
/// notification. Replacing a selection never waits for file I/O on the UI thread.
pub struct Controller {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}
impl Controller {
    pub fn new(notify: impl Fn() + Send + 'static) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let owner = shared.clone();
        let worker = thread::Builder::new()
            .name("Harbor media decoder".into())
            .spawn(move || run(&owner, &notify))?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }
    pub fn select(&self, path: PathBuf, kind: MediaKind, paused: bool) -> u64 {
        self.shared.change_selection(Some((path, kind)), paused)
    }
    pub fn clear(&self) -> u64 {
        self.shared.change_selection(None, false)
    }
    pub fn set_paused(&self, paused: bool) {
        let mut s = self.shared.lock();
        if s.paused == paused {
            return;
        }
        s.paused = paused;
        if s.ready {
            s.clock.running(!paused, Instant::now());
        }
        if paused && matches!(s.pending, Some(Update::Frame { serial: 2.., .. })) {
            s.pending = None;
        }
        drop(s);
        self.shared.changed.notify_one();
    }
    pub fn take_latest(&self) -> Option<Update> {
        self.shared.lock().pending.take()
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn put(mut state: MutexGuard<'_, State>, update: Update, notify: &dyn Fn()) {
    let notify_needed = state.pending.replace(update).is_none();
    drop(state);
    if notify_needed {
        notify();
    }
}

fn poster(shared: &Shared, gen: u64, frame: MediaFrame, notify: &dyn Fn()) -> bool {
    let mut s = shared.lock();
    if s.stop || s.generation != gen {
        return false;
    }
    s.ready = true;
    let running = !s.paused;
    s.clock.running(running, Instant::now());
    put(
        s,
        Update::Frame {
            generation: gen,
            frame: Arc::new(frame),
            serial: 1,
            completed_loops: 0,
        },
        notify,
    );
    true
}

fn run(shared: &Shared, notify: &dyn Fn()) {
    let mut last = 0;
    loop {
        let (gen, selection) = {
            let mut s = shared.lock();
            while !s.stop && s.generation == last {
                s = shared.wait(s);
            }
            if s.stop {
                return;
            }
            (s.generation, s.selection.clone())
        };
        last = gen;
        let Some((path, kind)) = selection else {
            continue;
        };
        let result = match kind {
            MediaKind::Photo => PhotoDecoder::decode(&path)
                .map(|frame| {
                    poster(shared, gen, frame, notify);
                })
                .map_err(|e| e.to_string()),
            MediaKind::Video => video(shared, gen, &path, notify),
        };
        if let Err(message) = result {
            let s = shared.lock();
            if !s.stop && s.generation == gen {
                put(
                    s,
                    Update::Failed {
                        generation: gen,
                        message,
                    },
                    notify,
                );
            }
        }
    }
}

const FALLBACK_STEP: Duration = Duration::from_millis(33);
fn source_delta(prev: i64, next: i64, fallback: Duration) -> Duration {
    next.checked_sub(prev)
        .filter(|&v| v > 0)
        .map_or(fallback, |v| {
            Duration::from_secs(v as u64 / 10_000_000)
                + Duration::from_nanos((v as u64 % 10_000_000) * 100)
        })
        .max(Duration::from_millis(4))
}

fn video(shared: &Shared, gen: u64, path: &Path, notify: &dyn Fn()) -> Result<(), String> {
    let mut reader = VideoReader::open(path).map_err(|e| e.to_string())?;
    let first = reader
        .read_frame()
        .map_err(|e| e.to_string())?
        .ok_or("视频没有可显示的帧")?;
    let mut pts = first.timestamp_100ns().unwrap_or(0);
    let mut duration = first.duration_100ns();
    if !poster(shared, gen, first, notify) {
        return Ok(());
    }
    let (mut serial, mut loops) = (1u64, 0u64);
    let mut deadline = Duration::ZERO;
    let mut step = FALLBACK_STEP;
    loop {
        // Includes a sleep for paused selections; no hidden decoder loop.
        let Some(gate) = shared.at(gen, Duration::ZERO) else {
            return Ok(());
        };
        drop(gate);
        let (frame, eof) = match reader.read_frame().map_err(|e| e.to_string())? {
            Some(frame) => (frame, false),
            None => {
                // Hold the last visible picture for its final frame interval.
                // Rewind on this same decoder thread; no audio stream is opened.
                reader.rewind().map_err(|e| e.to_string())?;
                let frame = reader
                    .read_frame()
                    .map_err(|e| e.to_string())?
                    .ok_or("视频回到开头后没有可显示的帧")?;
                (frame, true)
            }
        };
        let next = frame.timestamp_100ns().unwrap_or(pts);
        if eof {
            loops = loops.saturating_add(1);
            step = source_delta(0, duration.unwrap_or(0), step);
        } else {
            step = source_delta(pts, next, step);
        }
        duration = frame.duration_100ns();
        // A malformed sample timeline cannot turn into an uninterruptible wait:
        // every deadline remains interruptible by select, pause, and shutdown.
        deadline = deadline.saturating_add(step);
        let Some(mut s) = shared.at(gen, deadline) else {
            return Ok(());
        };
        s.clock.moderate_lateness(deadline, Instant::now());
        serial = serial.saturating_add(1);
        put(
            s,
            Update::Frame {
                generation: gen,
                frame: Arc::new(frame),
                serial,
                completed_loops: loops,
            },
            notify,
        );
        pts = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn center_crop_covers_both_axes_and_rejects_empty_rectangles() {
        assert_eq!(
            source_crop([1920, 1080], [100, 100]),
            Some([420, 0, 1080, 1080])
        );
        assert_eq!(source_crop([80, 101], [40, 20]), Some([0, 30, 80, 40]));
        assert_eq!(
            source_crop([1, u32::MAX], [u32::MAX, 1]),
            Some([0, 2_147_483_647, 1, 1])
        );
        assert_eq!(source_crop([0, 10], [10, 10]), None);
    }
    #[test]
    fn pause_uses_monotonic_media_time_and_does_not_accumulate_stopped_time() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut clock = Clock::default();
        clock.running(true, t);
        clock.running(false, t + ms(70));
        clock.running(false, t + ms(100));
        assert_eq!(clock.elapsed(t + ms(900)), ms(70));
        clock.running(true, t + ms(1000));
        clock.running(true, t + ms(1030));
        assert_eq!(clock.elapsed(t + ms(1085)), ms(155));
    }
    #[test]
    fn variable_rate_gaps_use_source_time_and_regressed_pts_fall_back() {
        assert_eq!(
            source_delta(77, 300_077, FALLBACK_STEP),
            Duration::from_millis(30)
        );
        assert_eq!(
            source_delta(300_077, 1_100_077, FALLBACK_STEP),
            Duration::from_millis(80)
        );
        assert_eq!(source_delta(145, 120, FALLBACK_STEP), FALLBACK_STEP);
        assert_eq!(
            source_delta(145, 146, FALLBACK_STEP),
            Duration::from_millis(4)
        );
    }
    #[test]
    fn late_decode_rebases_after_stall_but_keeps_ordinary_frame_jitter() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut clock = Clock::default();
        clock.running(true, now);
        clock.moderate_lateness(ms(30), now + ms(40));
        assert_eq!(clock.elapsed(now + ms(40)), ms(40));
        clock.moderate_lateness(ms(60), now + ms(10_000));
        assert_eq!(clock.elapsed(now + ms(10_030)), ms(90));
    }
    #[test]
    fn clearing_a_selection_discards_pending_output() {
        let shared = Shared::default();
        let gen = shared.change_selection(Some(("first.jpg".into(), MediaKind::Photo)), false);
        put(
            shared.lock(),
            Update::Failed {
                generation: gen,
                message: "old error".into(),
            },
            &|| {},
        );
        let newer = shared.change_selection(None, false);
        assert_ne!(gen, newer);
        assert!(shared.lock().pending.is_none());
        assert!(shared.at(gen, Duration::ZERO).is_none());
    }
}
