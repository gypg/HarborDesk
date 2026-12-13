use harbor_audio_spectrum_core::Band;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const DISPLAY_BANDS: usize = 24;
const VISUAL_BINS: usize = 32;

#[derive(Clone)]
struct State {
    status: &'static str,
    error: Option<String>,
    sample_rate: Option<u32>,
    channels: Option<u16>,
    packets: u64,
    analysis: Value,
}

impl Default for State {
    fn default() -> Self {
        Self {
            status: "starting",
            error: None,
            sample_rate: None,
            channels: None,
            packets: 0,
            analysis: zero_analysis(),
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|error| error.into_inner())
}

fn zero_analysis() -> Value {
    json!({
        "energy": 0.0,
        "bins": vec![0.0; VISUAL_BINS],
        "eq24": vec![0.0; DISPLAY_BANDS],
    })
}

fn publish_bands(state: &mut State, bands: &[Band]) {
    let levels: Vec<f32> = bands
        .iter()
        .take(DISPLAY_BANDS)
        .map(|band| band.level.clamp(0.0, 1.0))
        .collect();
    if levels.len() != DISPLAY_BANDS {
        state.analysis = zero_analysis();
        return;
    }

    // GlassBoard's source renderer consumes 24 log-spaced display bands.
    // Folia's sourced stage consumes 32 normalized bins; interpolate the same
    // captured spectrum without adding a second analyzer or audio source.
    let bins: Vec<f32> = (0..VISUAL_BINS)
        .map(|index| {
            let position = index as f32 * (DISPLAY_BANDS - 1) as f32 / (VISUAL_BINS - 1) as f32;
            let left = position.floor() as usize;
            let right = (left + 1).min(DISPLAY_BANDS - 1);
            let fraction = position - left as f32;
            levels[left] * (1.0 - fraction) + levels[right] * fraction
        })
        .collect();
    let energy = bins.iter().sum::<f32>() / VISUAL_BINS as f32;
    state.analysis = json!({ "energy": energy, "bins": bins, "eq24": levels });
}

pub struct Loopback {
    state: Arc<Mutex<State>>,
    #[cfg(windows)]
    worker: Option<Worker>,
}

#[cfg(windows)]
struct Worker {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Loopback {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        #[cfg(windows)]
        let worker = {
            use std::sync::atomic::AtomicBool;
            let cancel = Arc::new(AtomicBool::new(false));
            let thread_cancel = cancel.clone();
            let thread_state = state.clone();
            let (join, spawn_error) = match std::thread::Builder::new()
                .name("HarborMusic50Loopback".into())
                .spawn(move || capture::run(thread_state, thread_cancel))
            {
                Ok(join) => (Some(join), None),
                Err(error) => (None, Some(error.to_string())),
            };
            if let Some(error) = spawn_error {
                let mut current = lock(&state);
                current.status = "failed";
                current.error = Some(error);
            }
            Some(Worker { cancel, join })
        };
        #[cfg(not(windows))]
        {
            let mut value = lock(&state);
            value.status = "unsupported-platform";
            value.error = Some("WASAPI render loopback requires Windows".into());
        }
        Self {
            state,
            #[cfg(windows)]
            worker,
        }
    }

    pub fn analysis(&self) -> Value {
        lock(&self.state).analysis.clone()
    }

    pub fn evidence(&self) -> Value {
        let state = lock(&self.state).clone();
        json!({
            "status": state.status,
            "error": state.error,
            "sample_rate": state.sample_rate,
            "channels": state.channels,
            "packets": state.packets,
            "eq_band_count": DISPLAY_BANDS,
            "visual_bin_count": VISUAL_BINS,
        })
    }

    pub fn close(&mut self) -> Value {
        #[cfg(windows)]
        let joined = if let Some(worker) = &mut self.worker {
            worker
                .cancel
                .store(true, std::sync::atomic::Ordering::Release);
            worker.join.take().map_or(true, |join| join.join().is_ok())
        } else {
            true
        };
        #[cfg(not(windows))]
        let joined = true;

        let mut state = lock(&self.state);
        if joined {
            state.status = "stopped";
        }
        json!({
            "joined": joined,
            "source_released_before_join": joined,
            "final": {
                "status": state.status,
                "error": state.error,
                "sample_rate": state.sample_rate,
                "channels": state.channels,
                "packets": state.packets,
            }
        })
    }
}

#[cfg(windows)]
mod capture {
    use super::{lock, publish_bands, State};
    use harbor_audio_spectrum_core::{Analyzer, Config};
    use std::{
        ptr,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Mutex,
        },
        thread,
        time::{Duration, Instant},
    };
    use windows::{
        core::GUID,
        Win32::{Media::Audio::*, System::Com::*},
    };

    fn message(stage: &'static str, error: windows::core::Error) -> String {
        format!("{stage}: 0x{:08X}", error.code().0 as u32)
    }

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    struct TaskMem(*mut std::ffi::c_void);
    impl Drop for TaskMem {
        fn drop(&mut self) {
            unsafe { CoTaskMemFree(Some(self.0)) };
        }
    }

    fn identity(device: &IMMDevice) -> Result<Vec<u16>, String> {
        let raw = unsafe { device.GetId() }.map_err(|error| message("GetId", error))?;
        let _memory = TaskMem(raw.0.cast());
        if raw.0.is_null() {
            return Err("audio-endpoint-id-null".into());
        }
        let mut length = 0;
        while length < 2048 && unsafe { *raw.0.add(length) } != 0 {
            length += 1;
        }
        if length == 2048 {
            return Err("audio-endpoint-id-too-long".into());
        }
        Ok(unsafe { std::slice::from_raw_parts(raw.0, length) }.to_vec())
    }

    #[derive(Clone, Copy)]
    enum Encoding {
        Float32,
        Pcm16,
        Pcm24,
        Pcm32,
    }
    impl Encoding {
        fn bytes(self) -> usize {
            match self {
                Self::Pcm16 => 2,
                Self::Pcm24 => 3,
                _ => 4,
            }
        }
        fn decode(self, bytes: &[u8], out: &mut [f32]) -> Result<(), String> {
            if bytes.len() != out.len() * self.bytes() {
                return Err("audio-packet-byte-count".into());
            }
            for (sample, raw) in out.iter_mut().zip(bytes.chunks_exact(self.bytes())) {
                *sample = match self {
                    Self::Float32 => f32::from_le_bytes(raw.try_into().unwrap()),
                    Self::Pcm16 => f32::from(i16::from_le_bytes(raw.try_into().unwrap())) / 32768.0,
                    Self::Pcm24 => {
                        let value = ((i32::from(raw[2]) << 24)
                            | (i32::from(raw[1]) << 16)
                            | (i32::from(raw[0]) << 8))
                            >> 8;
                        value as f32 / 8_388_608.0
                    }
                    Self::Pcm32 => {
                        i32::from_le_bytes(raw.try_into().unwrap()) as f32 / 2_147_483_648.0
                    }
                };
            }
            Ok(())
        }
    }

    fn format(raw: *const WAVEFORMATEX) -> Result<(u32, u16, Encoding, usize), String> {
        if raw.is_null() {
            return Err("audio-mix-format-null".into());
        }
        let wave = unsafe { ptr::read_unaligned(raw) };
        let (mut pcm, mut floating) = (wave.wFormatTag == 1, wave.wFormatTag == 3);
        if wave.wFormatTag == 0xFFFE {
            if wave.cbSize < 22 {
                return Err("audio-extensible-format-short".into());
            }
            let ext = unsafe { ptr::read_unaligned(raw.cast::<WAVEFORMATEXTENSIBLE>()) };
            let subtype = ext.SubFormat;
            pcm = subtype == GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
            floating = subtype == GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
            let valid = unsafe { ext.Samples.wValidBitsPerSample };
            if valid == 0 || valid > wave.wBitsPerSample || floating && valid != 32 {
                return Err("audio-extensible-valid-bits".into());
            }
        }
        let encoding = match (pcm, floating, wave.wBitsPerSample) {
            (_, true, 32) => Encoding::Float32,
            (true, false, 16) => Encoding::Pcm16,
            (true, false, 24) => Encoding::Pcm24,
            (true, false, 32) => Encoding::Pcm32,
            _ => return Err("audio-mix-format-unsupported".into()),
        };
        let channels = wave.nChannels;
        let sample_rate = wave.nSamplesPerSec;
        let stride = usize::from(channels) * encoding.bytes();
        if !(1..=8).contains(&channels)
            || !(8000..=192000).contains(&sample_rate)
            || usize::from(wave.nBlockAlign) != stride
            || wave.nAvgBytesPerSec != sample_rate * stride as u32
        {
            return Err("audio-mix-format-invalid".into());
        }
        Ok((sample_rate, channels, encoding, stride))
    }

    struct Source {
        capture: Option<IAudioCaptureClient>,
        client: Option<IAudioClient>,
        endpoint: Option<IMMDevice>,
        devices: Option<IMMDeviceEnumerator>,
        endpoint_id: Vec<u16>,
        apartment: Option<Apartment>,
        sample_rate: u32,
        channels: u16,
        encoding: Encoding,
        stride: usize,
        buffer_frames: u32,
        started: bool,
    }
    impl Source {
        fn open() -> Result<Self, String> {
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
                .ok()
                .map_err(|error| message("CoInitializeEx", error))?;
            let apartment = Apartment;
            let devices: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                    .map_err(|error| message("CoCreateInstance", error))?;
            // The capture is strictly eRender/eConsole WASAPI loopback. It does
            // not enumerate microphones or access the endpoint volume controls.
            let endpoint = unsafe { devices.GetDefaultAudioEndpoint(eRender, eConsole) }
                .map_err(|error| message("GetDefaultAudioEndpoint", error))?;
            let endpoint_id = identity(&endpoint)?;
            let client: IAudioClient = unsafe { endpoint.Activate(CLSCTX_ALL, None) }
                .map_err(|error| message("Activate", error))?;
            let mut source = Self {
                capture: None,
                client: Some(client),
                endpoint: Some(endpoint),
                devices: Some(devices),
                endpoint_id,
                apartment: Some(apartment),
                sample_rate: 0,
                channels: 0,
                encoding: Encoding::Float32,
                stride: 0,
                buffer_frames: 0,
                started: false,
            };
            let raw = unsafe { source.client.as_ref().unwrap().GetMixFormat() }
                .map_err(|error| message("GetMixFormat", error))?;
            let _format_memory = TaskMem(raw.cast());
            let (sample_rate, channels, encoding, stride) = format(raw)?;
            unsafe {
                source.client.as_ref().unwrap().Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_NOPERSIST,
                    1_000_000,
                    0,
                    raw,
                    None,
                )
            }
            .map_err(|error| message("Initialize", error))?;
            source.buffer_frames = unsafe { source.client.as_ref().unwrap().GetBufferSize() }
                .map_err(|error| message("GetBufferSize", error))?;
            if source.buffer_frames == 0 || source.buffer_frames > 192000 {
                return Err("audio-buffer-frames-invalid".into());
            }
            source.capture = Some(
                unsafe { source.client.as_ref().unwrap().GetService() }
                    .map_err(|error| message("GetService", error))?,
            );
            source.sample_rate = sample_rate;
            source.channels = channels;
            source.encoding = encoding;
            source.stride = stride;
            source.check_route()?;
            unsafe { source.client.as_ref().unwrap().Start() }
                .map_err(|error| message("Start", error))?;
            source.started = true;
            Ok(source)
        }

        fn check_route(&self) -> Result<(), String> {
            let active = unsafe { self.endpoint.as_ref().unwrap().GetState() }
                .map_err(|error| message("GetState", error))?;
            if active != DEVICE_STATE_ACTIVE {
                return Err("audio-endpoint-inactive".into());
            }
            let current = unsafe {
                self.devices
                    .as_ref()
                    .unwrap()
                    .GetDefaultAudioEndpoint(eRender, eConsole)
            }
            .map_err(|error| message("GetDefaultAudioEndpoint", error))?;
            if identity(&current)? != self.endpoint_id {
                return Err("audio-default-endpoint-changed".into());
            }
            Ok(())
        }

        fn read(&self, output: &mut [f32]) -> Result<Option<usize>, String> {
            let capture = self.capture.as_ref().unwrap();
            let available = unsafe { capture.GetNextPacketSize() }
                .map_err(|error| message("GetNextPacketSize", error))?;
            if available == 0 {
                return Ok(None);
            }
            let (mut data, mut frames, mut flags) = (ptr::null_mut(), 0, 0);
            unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
                .map_err(|error| message("GetBuffer", error))?;
            let result = (|| {
                if frames == 0 || frames > self.buffer_frames {
                    return Err("audio-packet-frames-invalid".into());
                }
                let retained = (frames as usize).min(output.len() / usize::from(self.channels));
                let samples = retained * usize::from(self.channels);
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    output[..samples].fill(0.0);
                } else {
                    if data.is_null() {
                        return Err("audio-packet-data-null".into());
                    }
                    let offset = (frames as usize - retained) * self.stride;
                    let bytes = unsafe {
                        std::slice::from_raw_parts(data.add(offset), retained * self.stride)
                    };
                    self.encoding.decode(bytes, &mut output[..samples])?;
                }
                Ok(samples)
            })();
            unsafe { capture.ReleaseBuffer(frames) }
                .map_err(|error| message("ReleaseBuffer", error))?;
            result.map(Some)
        }
    }

    impl Drop for Source {
        fn drop(&mut self) {
            if self.started {
                if let Some(client) = &self.client {
                    let _ = unsafe { client.Stop() };
                }
                self.started = false;
            }
            self.capture.take();
            self.client.take();
            self.endpoint.take();
            self.devices.take();
            self.endpoint_id.fill(0);
            self.apartment.take();
        }
    }

    fn wait(cancel: &AtomicBool, duration: Duration) -> bool {
        let deadline = Instant::now() + duration;
        while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(
                Duration::from_millis(10).min(deadline.saturating_duration_since(Instant::now())),
            );
        }
        cancel.load(Ordering::Acquire)
    }

    pub(super) fn run(state: Arc<Mutex<State>>, cancel: Arc<AtomicBool>) {
        let mut attempts = 0u8;
        while !cancel.load(Ordering::Acquire) {
            let source = match Source::open() {
                Ok(source) => source,
                Err(error) => {
                    let mut current = lock(&state);
                    current.status = "unavailable";
                    current.error = Some(error);
                    drop(current);
                    attempts = attempts.saturating_add(1);
                    if attempts > 10 || wait(&cancel, Duration::from_millis(600)) {
                        break;
                    }
                    continue;
                }
            };
            attempts = 0;
            let format = Config {
                sample_rate: source.sample_rate,
                channels: source.channels,
                fft_size: 1024,
                band_count: 24,
                min_hz: 50.0,
                max_hz: 16000.0,
                floor_db: -80.0,
                attack_ms: 20.0,
                release_ms: 180.0,
            };
            let mut analyzer = match Analyzer::new(format) {
                Ok(value) => value,
                Err(error) => {
                    let mut current = lock(&state);
                    current.status = "failed";
                    current.error = Some(error.to_string());
                    break;
                }
            };
            {
                let mut current = lock(&state);
                current.status = "listening";
                current.error = None;
                current.sample_rate = Some(source.sample_rate);
                current.channels = Some(source.channels);
            }
            let mut last_route_check = Instant::now();
            let mut samples = vec![0.0; 4096 * usize::from(source.channels)];
            let mut restart = false;
            while !cancel.load(Ordering::Acquire) {
                if last_route_check.elapsed() >= Duration::from_millis(500) {
                    if let Err(error) = source.check_route() {
                        let mut current = lock(&state);
                        current.status = "reconnecting";
                        current.error = Some(error);
                        restart = true;
                        break;
                    }
                    last_route_check = Instant::now();
                }
                match source.read(&mut samples) {
                    Ok(Some(count)) => {
                        if let Err(error) = analyzer.push_interleaved(&samples[..count]) {
                            let mut current = lock(&state);
                            current.status = "failed";
                            current.error = Some(error.to_string());
                            break;
                        }
                        let bands = analyzer.update();
                        let mut current = lock(&state);
                        current.packets = current.packets.saturating_add(1);
                        current.status = if bands.iter().all(|band| band.level == 0.0) {
                            "silent"
                        } else {
                            "listening"
                        };
                        publish_bands(&mut current, bands);
                    }
                    Ok(None) => {
                        if wait(&cancel, Duration::from_millis(10)) {
                            break;
                        }
                    }
                    Err(error) => {
                        let mut current = lock(&state);
                        current.status = "reconnecting";
                        current.error = Some(error);
                        restart = true;
                        break;
                    }
                }
            }
            drop(source);
            samples.fill(0.0);
            if cancel.load(Ordering::Acquire) {
                break;
            }
            attempts = attempts.saturating_add(1);
            if !restart || attempts > 10 || wait(&cancel, Duration::from_millis(600)) {
                break;
            }
        }
        if cancel.load(Ordering::Acquire) {
            let mut current = lock(&state);
            current.status = "stopped";
            current.analysis = super::zero_analysis();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_audio_spectrum_core::{Analyzer, Config};

    #[test]
    fn glassboard_24_bands_feed_the_sourced_32_bin_visual_contract() {
        let mut analyzer = Analyzer::new(Config {
            sample_rate: 48_000,
            channels: 1,
            fft_size: 1024,
            band_count: DISPLAY_BANDS,
            min_hz: 50.0,
            max_hz: 16_000.0,
            ..Config::default()
        })
        .unwrap();
        let samples: Vec<f32> = (0..8192)
            .map(|index| {
                let phase = std::f32::consts::TAU * 440.0 * index as f32 / 48_000.0;
                phase.sin() * 0.5
            })
            .collect();
        analyzer.push_interleaved(&samples).unwrap();
        let mut state = State::default();
        publish_bands(&mut state, analyzer.update());
        let bins = state.analysis["bins"].as_array().unwrap();
        let eq24 = state.analysis["eq24"].as_array().unwrap();
        assert_eq!(bins.len(), VISUAL_BINS);
        assert_eq!(eq24.len(), DISPLAY_BANDS);
        assert!(state.analysis["energy"].as_f64().unwrap() > 0.0);
        assert!(bins.iter().any(|value| value.as_f64().unwrap() > 0.0));
    }
}
