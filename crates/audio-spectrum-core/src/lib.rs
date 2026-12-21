//! Offline, bounded interleaved f32 PCM to calibrated display bands.
//!
//! There is no device, file, network, worker or clock access. Feed complete
//! interleaved frames; call [`Analyzer::update`] at the consumer's display rate.
//! Processing combines channel powers, not signed samples, so antiphase stereo
//! remains visible. See the crate README for frequency and lifecycle contracts.
#![forbid(unsafe_code)]

use std::f64::consts::TAU;
use std::fmt;

pub const MIN_SAMPLE_RATE: u32 = 8_000;
pub const MAX_SAMPLE_RATE: u32 = 192_000;
pub const MAX_CHANNELS: u16 = 8;
pub const MIN_FFT_SIZE: usize = 256;
pub const MAX_FFT_SIZE: usize = 8_192;
pub const MAX_BANDS: usize = 128;
/// Larger packets are rejected without changing any signal or display state.
pub const MAX_INPUT_FRAMES: usize = 65_536;
pub const DISPLAY_BANDS: usize = 24;
pub const VISUAL_BINS: usize = 32;

pub fn visual_bins(levels: &[f32; DISPLAY_BANDS]) -> [f32; VISUAL_BINS] {
    let levels = levels.map(|level| if level.is_finite() { level.clamp(0., 1.) } else { 0. });
    std::array::from_fn(|index| {
        let position = index as f32 * (DISPLAY_BANDS - 1) as f32 / (VISUAL_BINS - 1) as f32;
        let left = position.floor() as usize;
        let right = (left + 1).min(DISPLAY_BANDS - 1);
        let fraction = position - left as f32;
        levels[left] * (1. - fraction) + levels[right] * fraction
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub sample_rate: u32,
    pub channels: u16,
    /// A power of two, 256..=8192. No implicit resampling or format changes.
    pub fft_size: usize,
    pub band_count: usize,
    pub min_hz: f32,
    /// Clamped to Nyquist when building the band plan.
    pub max_hz: f32,
    /// Display noise floor in dBFS, -160..=-20.
    pub floor_db: f32,
    /// Time constants; zero disables that direction's smoothing.
    pub attack_ms: f32,
    pub release_ms: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            fft_size: 4_096,
            band_count: 24,
            min_hz: 50.0,
            max_hz: 16_000.0,
            floor_db: -80.0,
            attack_ms: 20.0,
            release_ms: 180.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    SampleRate,
    Channels,
    FftSize,
    BandCount,
    FrequencyRange,
    InsufficientBins,
    DisplayRange,
    Smoothing,
    IncompleteFrame,
    PacketTooLarge,
    Paused,
    Closed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SampleRate => "sample rate must be 8000..=192000 Hz",
            Self::Channels => "channel count must be 1..=8",
            Self::FftSize => "FFT size must be a power of two in 256..=8192",
            Self::BandCount => "band count must be 1..=128",
            Self::FrequencyRange => {
                "frequency limits must be finite and ordered, with 0 < min < Nyquist"
            }
            Self::InsufficientBins => "frequency range has fewer FFT bins than requested bands",
            Self::DisplayRange => "display floor must be finite and in -160..=-20 dBFS",
            Self::Smoothing => "smoothing times must be finite and in 0..=10000 ms",
            Self::IncompleteFrame => "input must contain complete interleaved frames",
            Self::PacketTooLarge => "input exceeds 65536 frames per call",
            Self::Paused => "analyzer is paused",
            Self::Closed => "analyzer is closed",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Running,
    Paused,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PushReport {
    pub frames: usize,
    /// Oldest complete frames replaced in the bounded rolling window.
    pub overwritten_frames: usize,
    /// Finite samples outside [-1, 1], clamped before analysis.
    pub clipped_samples: usize,
    /// NaN and either infinity, replaced by zero before analysis.
    pub non_finite_samples: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// Inclusive FFT bin index; DC (bin 0) is always excluded.
    pub first_bin: usize,
    /// Exclusive FFT bin index, at most fft_size/2 + 1 (includes Nyquist).
    pub end_bin: usize,
    /// Lowest and highest included bin centers, both inclusive.
    pub low_hz: f32,
    pub high_hz: f32,
    /// Maximum calibrated bin amplitude in this band, clipped to [0, 1].
    /// Channels contribute equal mean power. This is not broadband RMS.
    pub amplitude: f32,
    /// 20 log10(amplitude), clamped to [floor_db, 0].
    pub dbfs: f32,
    /// Smoothed display height in [0, 1]; raw amplitude/dbfs are unsmoothed.
    pub level: f32,
    /// Loudest bin center; None when at or below the configured display floor.
    pub peak_hz: Option<f32>,
}

#[derive(Clone, Copy, Default)]
struct Complex {
    re: f64,
    im: f64,
}

/// All buffers are sized once at construction. Feeding and updating allocate
/// nothing and retain at most `channels * fft_size` sanitized PCM samples.
pub struct Analyzer {
    config: Config,
    state: State,
    ring: Vec<f32>,
    head: usize,
    buffered: usize,
    pending: usize,
    dirty: bool,
    window: Vec<f64>,
    window_sum: f64,
    reversed: Vec<usize>,
    twiddles: Vec<Complex>,
    work: Vec<Complex>,
    powers: Vec<f64>,
    bands: Vec<Band>,
}

// Deliberately omit PCM/scratch values from diagnostic formatting.
impl fmt::Debug for Analyzer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Analyzer")
            .field("config", &self.config)
            .field("state", &self.state)
            .field("buffered_frames", &self.buffered)
            .finish_non_exhaustive()
    }
}

impl Analyzer {
    pub fn new(config: Config) -> Result<Self, Error> {
        let (first, end) = validate(config)?;
        let n = config.fft_size;
        let window: Vec<f64> = (0..n)
            .map(|i| 0.5 - 0.5 * (TAU * i as f64 / n as f64).cos())
            .collect();
        let window_sum = window.iter().sum();
        let reversed = (0..n)
            .map(|i| i.reverse_bits() >> (usize::BITS - n.trailing_zeros()))
            .collect();
        let twiddles = (0..n / 2)
            .map(|i| {
                let (im, re) = (-TAU * i as f64 / n as f64).sin_cos();
                Complex { re, im }
            })
            .collect();
        let step = f64::from(config.sample_rate) / n as f64;
        let high = f64::from(config.max_hz).min(f64::from(config.sample_rate) / 2.0);
        let low = f64::from(config.min_hz);
        let mut bands = Vec::with_capacity(config.band_count);
        let mut start = first;
        for i in 0..config.band_count {
            // Reserve one distinct bin for every remaining band. Low frequency
            // quantization may move an ideal log edge; bins never overlap/repeat.
            let next = if i + 1 == config.band_count {
                end
            } else {
                let hz = low * (high / low).powf((i + 1) as f64 / config.band_count as f64);
                ((hz / step).ceil() as usize).clamp(start + 1, end - (config.band_count - i - 1))
            };
            bands.push(Band {
                first_bin: start,
                end_bin: next,
                low_hz: (start as f64 * step) as f32,
                high_hz: ((next - 1) as f64 * step) as f32,
                amplitude: 0.0,
                dbfs: config.floor_db,
                level: 0.0,
                peak_hz: None,
            });
            start = next;
        }
        Ok(Self {
            config,
            state: State::Running,
            ring: vec![0.0; n * usize::from(config.channels)],
            head: 0,
            buffered: 0,
            pending: 0,
            dirty: false,
            window,
            window_sum,
            reversed,
            twiddles,
            work: vec![Complex::default(); n],
            powers: vec![0.0; n / 2 + 1],
            bands,
        })
    }

    pub fn config(&self) -> Config {
        self.config
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn buffered_frames(&self) -> usize {
        self.buffered
    }

    /// False until a complete fresh FFT window is present, including on resume.
    pub fn is_ready(&self) -> bool {
        self.state == State::Running && self.buffered == self.config.fft_size
    }

    /// Borrow the last display result without running FFT or changing smoothing.
    pub fn bands(&self) -> &[Band] {
        &self.bands
    }

    /// Accept normalized interleaved float PCM in complete frames. All format,
    /// state and packet errors leave both signal history and display unchanged.
    pub fn push_interleaved(&mut self, input: &[f32]) -> Result<PushReport, Error> {
        match self.state {
            State::Paused => return Err(Error::Paused),
            State::Closed => return Err(Error::Closed),
            State::Running => {}
        }
        let channels = usize::from(self.config.channels);
        if input.len() % channels != 0 {
            return Err(Error::IncompleteFrame);
        }
        let frames = input.len() / channels;
        if frames > MAX_INPUT_FRAMES {
            return Err(Error::PacketTooLarge);
        }
        let n = self.config.fft_size;
        let mut report = PushReport {
            frames,
            overwritten_frames: (self.buffered + frames).saturating_sub(n),
            ..PushReport::default()
        };
        for frame in input.chunks_exact(channels) {
            for (channel, &sample) in frame.iter().enumerate() {
                let clean = if !sample.is_finite() {
                    report.non_finite_samples += 1;
                    0.0
                } else if !(-1.0..=1.0).contains(&sample) {
                    report.clipped_samples += 1;
                    sample.clamp(-1.0, 1.0)
                } else {
                    sample
                };
                self.ring[self.head * channels + channel] = clean;
            }
            self.head = (self.head + 1) % n;
        }
        if frames != 0 {
            self.buffered = (self.buffered + frames).min(n);
            // Retain at most ten seconds of envelope time; an unconsumed
            // stream cannot grow this counter or create a processing backlog.
            self.pending = self
                .pending
                .saturating_add(frames)
                .min(self.config.sample_rate as usize * 10);
            self.dirty = true;
        }
        Ok(report)
    }

    /// Analyze only the newest complete window. Repeated calls without fresh
    /// frames are idempotent, including their envelope. Warm-up/pause/close
    /// return zeroed bands. No unbounded queue of old windows is processed.
    pub fn update(&mut self) -> &[Band] {
        if !self.is_ready() || !self.dirty {
            return &self.bands;
        }
        let n = self.config.fft_size;
        let channels = usize::from(self.config.channels);
        self.powers.fill(0.0);
        for channel in 0..channels {
            let mean = (0..n)
                .map(|i| f64::from(self.ring[((self.head + i) % n) * channels + channel]))
                .sum::<f64>()
                / n as f64;
            for i in 0..n {
                let sample = f64::from(self.ring[((self.head + i) % n) * channels + channel]);
                self.work[self.reversed[i]] = Complex {
                    re: (sample - mean) * self.window[i],
                    im: 0.0,
                };
            }
            let mut width = 2;
            while width <= n {
                let half = width / 2;
                for start in (0..n).step_by(width) {
                    for j in 0..half {
                        let a = self.work[start + j];
                        let b = self.work[start + j + half];
                        let twiddle = self.twiddles[j * (n / width)];
                        let re = b.re * twiddle.re - b.im * twiddle.im;
                        let im = b.re * twiddle.im + b.im * twiddle.re;
                        self.work[start + j] = Complex {
                            re: a.re + re,
                            im: a.im + im,
                        };
                        self.work[start + j + half] = Complex {
                            re: a.re - re,
                            im: a.im - im,
                        };
                    }
                }
                width *= 2;
            }
            for k in 1..=n / 2 {
                // Nyquist has no negative-frequency twin; do not double it.
                let scale = if k == n / 2 { 1.0 } else { 2.0 } / self.window_sum;
                let value = self.work[k];
                self.powers[k] +=
                    (value.re * value.re + value.im * value.im) * scale * scale / channels as f64;
            }
        }
        let seconds = self.pending as f64 / f64::from(self.config.sample_rate);
        let step = f64::from(self.config.sample_rate) / n as f64;
        for band in &mut self.bands {
            let mut power = 0.0;
            let mut peak_bin = band.first_bin;
            for k in band.first_bin..band.end_bin {
                let candidate = self.powers[k];
                // Hann at Nyquist gives an equal calibrated neighbor. Resolve
                // numerical ties toward the higher bin without changing the
                // band's maximum amplitude (relative power tolerance 1e-12).
                if candidate > 0.0 && candidate >= power * (1.0 - 1e-12) {
                    peak_bin = k;
                }
                power = power.max(candidate);
            }
            let amplitude = power.sqrt().min(1.0);
            let db = if amplitude == 0.0 {
                f64::from(self.config.floor_db)
            } else {
                (20.0 * amplitude.log10()).max(f64::from(self.config.floor_db))
            };
            let target =
                ((db - f64::from(self.config.floor_db)) / -f64::from(self.config.floor_db)) as f32;
            let tau_ms = if target > band.level {
                self.config.attack_ms
            } else {
                self.config.release_ms
            };
            let alpha = if tau_ms == 0.0 {
                1.0
            } else {
                -(-seconds * 1000.0 / f64::from(tau_ms)).exp_m1()
            };
            band.amplitude = amplitude as f32;
            band.dbfs = db as f32;
            band.level = (f64::from(band.level) + alpha * f64::from(target - band.level))
                .clamp(0.0, 1.0) as f32;
            band.peak_hz =
                (db > f64::from(self.config.floor_db)).then_some((peak_bin as f64 * step) as f32);
        }
        self.pending = 0;
        self.dirty = false;
        &self.bands
    }

    /// Clear PCM, FFT scratch and displayed levels immediately. Resume needs a
    /// completely fresh window. Pausing a closed analyzer keeps it closed.
    pub fn pause(&mut self) {
        self.clear_signal();
        if self.state != State::Closed {
            self.state = State::Paused;
        }
    }

    pub fn resume(&mut self) -> Result<(), Error> {
        if self.state == State::Closed {
            return Err(Error::Closed);
        }
        self.state = State::Running;
        Ok(())
    }

    /// Permanently close and release all audio-bearing buffers; idempotent.
    pub fn close(&mut self) {
        self.clear_signal();
        self.state = State::Closed;
        self.ring = Vec::new();
        self.work = Vec::new();
        self.powers = Vec::new();
    }

    fn clear_signal(&mut self) {
        self.ring.fill(0.0);
        self.work.fill(Complex::default());
        self.powers.fill(0.0);
        self.head = 0;
        self.buffered = 0;
        self.pending = 0;
        self.dirty = false;
        for band in &mut self.bands {
            band.amplitude = 0.0;
            band.dbfs = self.config.floor_db;
            band.level = 0.0;
            band.peak_hz = None;
        }
    }
}

impl Drop for Analyzer {
    fn drop(&mut self) {
        self.clear_signal();
    }
}

fn validate(config: Config) -> Result<(usize, usize), Error> {
    if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&config.sample_rate) {
        return Err(Error::SampleRate);
    }
    if !(1..=MAX_CHANNELS).contains(&config.channels) {
        return Err(Error::Channels);
    }
    if !(MIN_FFT_SIZE..=MAX_FFT_SIZE).contains(&config.fft_size)
        || !config.fft_size.is_power_of_two()
    {
        return Err(Error::FftSize);
    }
    if !(1..=MAX_BANDS).contains(&config.band_count) {
        return Err(Error::BandCount);
    }
    let nyquist = config.sample_rate as f64 / 2.0;
    if !config.min_hz.is_finite()
        || !config.max_hz.is_finite()
        || config.min_hz <= 0.0
        || config.min_hz >= config.max_hz
        || f64::from(config.min_hz) >= nyquist
    {
        return Err(Error::FrequencyRange);
    }
    if !config.floor_db.is_finite() || !(-160.0..=-20.0).contains(&config.floor_db) {
        return Err(Error::DisplayRange);
    }
    if [config.attack_ms, config.release_ms]
        .iter()
        .any(|v| !v.is_finite() || !(0.0..=10_000.0).contains(v))
    {
        return Err(Error::Smoothing);
    }
    let step = f64::from(config.sample_rate) / config.fft_size as f64;
    let first = (f64::from(config.min_hz) / step).ceil().max(1.0) as usize;
    let end = (f64::from(config.max_hz).min(nyquist) / step).floor() as usize + 1;
    if end.saturating_sub(first) < config.band_count {
        return Err(Error::InsufficientBins);
    }
    Ok((first, end))
}

#[cfg(test)]
mod tests;
