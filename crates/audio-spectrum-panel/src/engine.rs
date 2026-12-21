use crate::music_gate::GateDecision;
use harbor_audio_spectrum_core::{Analyzer, Config};
use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub use harbor_audio_spectrum_core::DISPLAY_BANDS as BAND_COUNT;
pub const PACKET_FRAMES: usize = 4096;
pub const STOP_LIMIT: Duration = Duration::from_millis(1500);
const STEP: Duration = Duration::from_millis(10);
const ROUTE_CHECK: Duration = Duration::from_millis(200);
const GATE_CHECK: Duration = Duration::from_millis(1000);
const SILENCE: Duration = Duration::from_millis(150);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureError {
    Cancelled,
    NoDevice,
    DeviceChanged,
    UnsupportedFormat,
    InvalidPacket,
    System { stage: &'static str, code: i32 },
    WorkerPanicked,
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("已取消"),
            Self::NoDevice => f.write_str("没有可用的默认播放设备"),
            Self::DeviceChanged => f.write_str("播放设备已变化或断开；重新点击开始"),
            Self::UnsupportedFormat => {
                f.write_str("播放设备格式不支持（8–192 kHz，1–8 声道，float32/PCM16/24/32）")
            }
            Self::InvalidPacket => f.write_str("音频包无效；已停止"),
            Self::System { stage, code } => write!(f, "{stage} 失败（0x{:08X}）", *code as u32),
            Self::WorkerPanicked => f.write_str("采样线程异常；已释放并停止"),
        }
    }
}
impl std::error::Error for CaptureError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Read {
    Idle,
    Frames { frames: usize, discontinuity: bool },
}

/// Construct sources on the worker; COM interfaces never cross thread boundaries.
/// All operations must check cancellation and return promptly. No HWND callbacks.
pub trait CaptureFactory: Send + Sync + 'static {
    fn open(&self, cancellation: &Cancellation) -> Result<Box<dyn CaptureSource>, CaptureError>;
}
pub trait CaptureSource {
    fn format(&self) -> Format;
    /// Poll at most one packet, never block waiting for sound. Output is reusable
    /// interleaved f32 storage; no reference to it may escape this call.
    fn read(
        &mut self,
        output: &mut [f32],
        cancellation: &Cancellation,
    ) -> Result<Read, CaptureError>;
    fn check_route(&mut self, cancellation: &Cancellation) -> Result<(), CaptureError>;
    fn check_music_gate(&mut self, _gate_enabled: bool) -> Option<GateDecision> {
        None
    }
    // Stop/release in Drop, on the same worker that created the source.
}

#[derive(Default)]
struct Signal {
    cancelled: AtomicBool,
    gate: Mutex<()>,
    wake: Condvar,
}
#[derive(Clone, Default)]
pub struct Cancellation(Arc<Signal>);
impl Cancellation {
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<(), CaptureError> {
        if self.is_cancelled() {
            Err(CaptureError::Cancelled)
        } else {
            Ok(())
        }
    }
    /// Interruptible wait for injected/native sources, bounded by the caller.
    pub fn wait(&self, duration: Duration) -> bool {
        let guard = lock(&self.0.gate);
        if !self.is_cancelled() {
            drop(
                self.0
                    .wake
                    .wait_timeout_while(guard, duration, |_| !self.is_cancelled())
                    .unwrap_or_else(|e| e.into_inner()),
            );
        }
        self.is_cancelled()
    }
    pub(crate) fn cancel(&self) {
        let _guard = lock(&self.0.gate);
        self.0.cancelled.store(true, Ordering::Release);
        self.0.wake.notify_all();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopReason {
    User,
    Paused,
    Hidden,
    Minimized,
    Closing,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Idle,
    Starting,
    Listening,
    Gated,
    Silent,
    Stopped(StopReason),
    Failed(CaptureError),
    /// Native runtime did not finish teardown within STOP_LIMIT. A second
    /// worker cannot start; the owner keeps this handle and reaps on completion.
    Releasing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub status: Status,
    pub levels: [f32; BAND_COUNT],
    pub format: Option<Format>,
    pub low_hz: f32,
    pub high_hz: f32,
    pub generation: u64,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            status: Status::Idle,
            levels: [0.0; BAND_COUNT],
            format: None,
            low_hz: 0.0,
            high_hz: 0.0,
            generation: 0,
        }
    }
}

struct Shared {
    value: Mutex<Snapshot>,
    done: Mutex<bool>,
    finished: Condvar,
    music_gate: AtomicBool,
}
struct Job {
    cancel: Cancellation,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}
impl Job {
    fn wait(&mut self, budget: Duration) -> bool {
        let done = lock(&self.shared.done);
        let (done, _) = self
            .shared
            .finished
            .wait_timeout_while(done, budget, |v| !*v)
            .unwrap_or_else(|e| e.into_inner());
        if !*done {
            return false;
        }
        drop(done);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        true
    }
}

pub struct Controller {
    factory: Arc<dyn CaptureFactory>,
    job: Option<Job>,
    snapshot: Snapshot,
    stop_reason: StopReason,
    closed: bool,
    music_gate_enabled: bool,
}
impl Controller {
    pub fn new(factory: Arc<dyn CaptureFactory>) -> Self {
        Self {
            factory,
            job: None,
            snapshot: Snapshot::default(),
            stop_reason: StopReason::User,
            closed: false,
            music_gate_enabled: true,
        }
    }
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    pub fn has_worker(&self) -> bool {
        self.job.is_some()
    }
    pub fn music_gate_enabled(&self) -> bool {
        self.music_gate_enabled
    }
    pub fn set_music_gate_enabled(&mut self, enabled: bool) {
        self.music_gate_enabled = enabled;
        if let Some(job) = &self.job {
            job.shared.music_gate.store(enabled, Ordering::Release);
        }
    }

    /// An explicit UI action is the sole caller; construction/show never starts.
    pub fn start(&mut self) -> Result<(), String> {
        self.poll();
        if self.closed {
            return Err("频谱面板已关闭".into());
        }
        if self.job.is_some() {
            return Err("已有采样或释放线程；请等待停止完成".into());
        }
        let generation = self.snapshot.generation.wrapping_add(1);
        self.snapshot = Snapshot {
            status: Status::Starting,
            generation,
            ..Snapshot::default()
        };
        let shared = Arc::new(Shared {
            value: Mutex::new(self.snapshot.clone()),
            done: Mutex::new(false),
            finished: Condvar::new(),
            music_gate: AtomicBool::new(self.music_gate_enabled),
        });
        let cancellation = Cancellation::default();
        let (factory, state, cancel) = (self.factory.clone(), shared.clone(), cancellation.clone());
        let thread = thread::Builder::new()
            .name("harbor-render-spectrum".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    process(factory, &cancel, &state)
                }));
                let error = match result {
                    Ok(Err(error)) => Some(error),
                    Err(_) => Some(CaptureError::WorkerPanicked),
                    _ => None,
                };
                if let Some(error) = error {
                    if !cancel.is_cancelled() {
                        let mut snapshot = lock(&state.value);
                        snapshot.status = Status::Failed(error);
                        snapshot.levels.fill(0.0);
                    }
                }
                *lock(&state.done) = true;
                state.finished.notify_all();
            })
            .map_err(|_| {
                self.snapshot.status = Status::Failed(CaptureError::System {
                    stage: "创建采样线程",
                    code: 0,
                });
                "创建采样线程失败".to_owned()
            })?;
        self.job = Some(Job {
            cancel: cancellation,
            shared,
            thread: Some(thread),
        });
        Ok(())
    }

    pub fn poll(&mut self) {
        if let Some(job) = &mut self.job {
            if !job.cancel.is_cancelled() {
                self.snapshot = lock(&job.shared.value).clone();
            }
            if job.wait(Duration::ZERO) {
                if job.cancel.is_cancelled() {
                    self.snapshot.status = Status::Stopped(self.stop_reason);
                }
                self.job = None;
            }
        }
    }

    pub fn stop(&mut self, reason: StopReason) -> Result<(), String> {
        self.stop_reason = reason;
        self.snapshot.levels.fill(0.0);
        self.snapshot.status = Status::Stopped(reason);
        if let Some(job) = &mut self.job {
            job.cancel.cancel();
            // Invalidate queued results before waiting for any external cleanup.
            lock(&job.shared.value).levels.fill(0.0);
            if !job.wait(STOP_LIMIT) {
                self.snapshot.status = Status::Releasing;
                return Err(
                    "音频资源仍在释放（超过 1500 ms）；保持停止并等待，不会启动第二个采样线程"
                        .into(),
                );
            }
        }
        self.job = None;
        Ok(())
    }

    pub fn close(&mut self) -> Result<(), String> {
        self.closed = true;
        self.stop(StopReason::Closing)
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        // Owners retain a Releasing controller until poll has joined it. The
        // normal UI close path enforces that; never force-terminate COM threads.
        if let Some(job) = &mut self.job {
            job.cancel.cancel();
            let _ = job.wait(STOP_LIMIT);
        }
    }
}

fn process(
    factory: Arc<dyn CaptureFactory>,
    cancel: &Cancellation,
    shared: &Shared,
) -> Result<(), CaptureError> {
    cancel.check()?;
    let mut source = factory.open(cancel)?;
    cancel.check()?;
    let format = source.format();
    let mut analyzer = Analyzer::new(Config {
        sample_rate: format.sample_rate,
        channels: format.channels,
        ..Config::default()
    })
    .map_err(|_| CaptureError::UnsupportedFormat)?;
    struct Pcm(Vec<f32>);
    impl Drop for Pcm {
        fn drop(&mut self) {
            self.0.fill(0.0);
        }
    }
    let mut storage = Pcm(vec![0.0; PACKET_FRAMES * usize::from(format.channels)]);
    let pcm = &mut storage.0;
    let mut route_at = Instant::now();
    let mut gate_at = Instant::now();
    let mut last_gate_enabled = shared.music_gate.load(Ordering::Acquire);
    let mut gated = false;
    let mut heard = Instant::now();
    loop {
        cancel.check()?;
        if Instant::now() >= route_at {
            source.check_route(cancel)?;
            route_at = Instant::now() + ROUTE_CHECK;
        }
        let gate_enabled = shared.music_gate.load(Ordering::Acquire);
        if !gate_enabled {
            gated = false;
            last_gate_enabled = false;
        } else if gate_enabled != last_gate_enabled || Instant::now() >= gate_at {
            last_gate_enabled = gate_enabled;
            gated = matches!(
                source.check_music_gate(gate_enabled),
                Some(GateDecision::Blocked)
            );
            gate_at = Instant::now() + GATE_CHECK;
        }
        let mut received = false;
        for _ in 0..8 {
            cancel.check()?;
            match source.read(pcm, cancel)? {
                Read::Idle => break,
                Read::Frames {
                    frames,
                    discontinuity,
                } => {
                    if frames == 0 || frames > PACKET_FRAMES {
                        return Err(CaptureError::InvalidPacket);
                    }
                    if gated {
                        pcm[..frames * usize::from(format.channels)].fill(0.0);
                        continue;
                    }
                    if discontinuity {
                        analyzer.pause();
                        analyzer.resume().map_err(|_| CaptureError::InvalidPacket)?;
                    }
                    analyzer
                        .push_interleaved(&pcm[..frames * usize::from(format.channels)])
                        .map_err(|_| CaptureError::InvalidPacket)?;
                    received = true;
                }
            }
        }
        if received {
            heard = Instant::now();
        }
        let silent = heard.elapsed() >= SILENCE;
        if gated || silent {
            analyzer.pause();
            analyzer.resume().map_err(|_| CaptureError::InvalidPacket)?;
        }
        let bands = analyzer.update();
        {
            let mut snapshot = lock(&shared.value);
            if cancel.is_cancelled() {
                break;
            }
            snapshot.status = if gated {
                Status::Gated
            } else if silent {
                Status::Silent
            } else {
                Status::Listening
            };
            snapshot.format = Some(format);
            snapshot.low_hz = bands.first().map_or(0.0, |b| b.low_hz);
            snapshot.high_hz = bands.last().map_or(0.0, |b| b.high_hz);
            for (level, band) in snapshot.levels.iter_mut().zip(bands) {
                *level = if gated { 0.0 } else { band.level };
            }
        }
        pcm.fill(0.0);
        if cancel.wait(STEP) {
            break;
        }
    }
    analyzer.close();
    pcm.fill(0.0);
    Ok(()) // source drops (Stop/release) before the worker signals done
}

#[cfg(test)]
mod tests;
