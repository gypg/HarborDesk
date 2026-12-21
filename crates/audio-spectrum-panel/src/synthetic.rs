//! Injectable in-memory fixture. No native audio APIs and no file I/O.
use crate::{Cancellation, CaptureError, CaptureFactory, CaptureSource, Format, Read};
use std::{
    f64::consts::TAU,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread::{self, ThreadId},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Fixture {
    pub calls: AtomicUsize,
    pub live: AtomicUsize,
    pub dropped: AtomicUsize,
    pub reads: AtomicUsize,
    pub route_lost: AtomicBool,
    pub idle: AtomicBool,
    pub silence: AtomicBool,
    pub low_gain: AtomicBool,
    pub fail_open: AtomicBool,
    pub slow_open: AtomicBool,
    pub block_read: AtomicBool,
    pub invalid_packet: AtomicBool,
    pub wrong_drop_thread: AtomicBool,
}
impl CaptureFactory for Arc<Fixture> {
    fn open(&self, cancel: &Cancellation) -> Result<Box<dyn CaptureSource>, CaptureError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.slow_open.load(Ordering::SeqCst) {
            cancel.wait(Duration::from_secs(10));
        }
        cancel.check()?;
        if self.fail_open.load(Ordering::SeqCst) {
            return Err(CaptureError::NoDevice);
        }
        self.live.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Source {
            fixture: self.clone(),
            next: Instant::now(),
            index: 0,
            owner: thread::current().id(),
        }))
    }
}
struct Source {
    fixture: Arc<Fixture>,
    next: Instant,
    index: usize,
    owner: ThreadId,
}
impl CaptureSource for Source {
    fn format(&self) -> Format {
        Format {
            sample_rate: 48000,
            channels: 2,
        }
    }
    fn read(&mut self, out: &mut [f32], cancel: &Cancellation) -> Result<Read, CaptureError> {
        cancel.check()?;
        self.fixture.reads.fetch_add(1, Ordering::SeqCst);
        if self.fixture.block_read.load(Ordering::SeqCst) {
            cancel.wait(Duration::from_secs(10));
            cancel.check()?;
        }
        if self.fixture.invalid_packet.load(Ordering::SeqCst) {
            return Ok(Read::Frames {
                frames: usize::MAX,
                discontinuity: false,
            });
        }
        if self.fixture.idle.load(Ordering::SeqCst) || Instant::now() < self.next {
            return Ok(Read::Idle);
        }
        self.next = Instant::now() + Duration::from_millis(12);
        let gain = if self.fixture.silence.load(Ordering::SeqCst) {
            0.0
        } else if self.fixture.low_gain.load(Ordering::SeqCst) {
            0.25
        } else {
            1.0
        };
        for frame in out.chunks_exact_mut(2) {
            let t = self.index as f64 / 48000.0;
            let value =
                gain * (0.5 * (TAU * 750.0 * t).sin() + 0.25 * (TAU * 3000.0 * t).sin()) as f32;
            frame[0] = value;
            frame[1] = -value;
            self.index = (self.index + 1) % 48000;
        }
        Ok(Read::Frames {
            frames: out.len() / 2,
            discontinuity: false,
        })
    }
    fn check_route(&mut self, cancel: &Cancellation) -> Result<(), CaptureError> {
        cancel.check()?;
        if self.fixture.route_lost.load(Ordering::SeqCst) {
            Err(CaptureError::DeviceChanged)
        } else {
            Ok(())
        }
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        if self.owner != thread::current().id() {
            self.fixture.wrong_drop_thread.store(true, Ordering::SeqCst);
        }
        self.fixture.live.fetch_sub(1, Ordering::SeqCst);
        self.fixture.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

pub(crate) fn factory(fixture: &Arc<Fixture>) -> Arc<dyn CaptureFactory> {
    Arc::new(fixture.clone())
}
