//! Render/eConsole shared-mode loopback only. All COM and packet access stays
//! on the capture worker; neither this module nor a callback knows a HWND.
use crate::{
    music_gate::{probe_active_sessions, GateDecision},
    pcm::{decode, Encoding},
    Cancellation, CaptureError, CaptureFactory, CaptureSource, Format, Read, PACKET_FRAMES,
};
use std::ptr;
use windows::{
    core::GUID,
    Win32::{Media::Audio::*, System::Com::*},
};

pub(crate) struct Wasapi;
fn error(stage: &'static str, e: windows::core::Error) -> CaptureError {
    let code = e.code();
    if code == AUDCLNT_E_DEVICE_INVALIDATED
        || code == AUDCLNT_E_RESOURCES_INVALIDATED
        || code == AUDCLNT_E_SERVICE_NOT_RUNNING
    {
        CaptureError::DeviceChanged
    } else {
        CaptureError::System {
            stage,
            code: code.0,
        }
    }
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

fn identity(device: &IMMDevice) -> Result<Vec<u16>, CaptureError> {
    let raw = unsafe { device.GetId() }.map_err(|e| error("读取播放设备标识", e))?;
    let _memory = TaskMem(raw.0.cast());
    if raw.0.is_null() {
        return Err(CaptureError::NoDevice);
    }
    // MMDevice allocates a null-terminated UTF-16 endpoint ID. Keep only the
    // local bounded identity; never show or log names or endpoint strings.
    let mut len = 0;
    while len < 2048 && unsafe { *raw.0.add(len) } != 0 {
        len += 1;
    }
    if len == 2048 {
        return Err(CaptureError::InvalidPacket);
    }
    Ok(unsafe { std::slice::from_raw_parts(raw.0, len) }.to_vec())
}

fn parse_format(raw: *const WAVEFORMATEX) -> Result<(Format, Encoding, usize), CaptureError> {
    if raw.is_null() {
        return Err(CaptureError::UnsupportedFormat);
    }
    // WAVEFORMATEX is packed; copy fields before comparing to avoid unaligned refs.
    let wave = unsafe { ptr::read_unaligned(raw) };
    let tag = wave.wFormatTag;
    let bits = wave.wBitsPerSample;
    let channels = wave.nChannels;
    let rate = wave.nSamplesPerSec;
    let mut pcm = tag == 1;
    let mut floating = tag == 3;
    if tag == 0xFFFE {
        if wave.cbSize < 22 {
            return Err(CaptureError::UnsupportedFormat);
        }
        let ext = unsafe { ptr::read_unaligned(raw.cast::<WAVEFORMATEXTENSIBLE>()) };
        let subtype = ext.SubFormat;
        pcm = subtype == GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
        floating = subtype == GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
        let valid = unsafe { ext.Samples.wValidBitsPerSample };
        if valid == 0 || valid > bits || floating && valid != 32 {
            return Err(CaptureError::UnsupportedFormat);
        }
    }
    let encoding = match (pcm, floating, bits) {
        (_, true, 32) => Encoding::Float32,
        (true, false, 16) => Encoding::Pcm16,
        (true, false, 24) => Encoding::Pcm24,
        (true, false, 32) => Encoding::Pcm32,
        _ => return Err(CaptureError::UnsupportedFormat),
    };
    let stride = usize::from(channels) * encoding.bytes();
    if !(1..=8).contains(&channels)
        || !(8000..=192000).contains(&rate)
        || usize::from(wave.nBlockAlign) != stride
        || wave.nAvgBytesPerSec != rate * stride as u32
    {
        return Err(CaptureError::UnsupportedFormat);
    }
    Ok((
        Format {
            sample_rate: rate,
            channels,
        },
        encoding,
        stride,
    ))
}

struct Stream {
    // Explicit Drop takes these before dropping the apartment last.
    capture: Option<IAudioCaptureClient>,
    client: Option<IAudioClient>,
    sessions: Option<IAudioSessionManager2>,
    endpoint: Option<IMMDevice>,
    devices: Option<IMMDeviceEnumerator>,
    _apartment: Apartment,
    id: Vec<u16>,
    format: Format,
    encoding: Encoding,
    stride: usize,
    buffer_frames: u32,
    started: bool,
}
impl Drop for Stream {
    fn drop(&mut self) {
        if self.started {
            if let Some(client) = &self.client {
                let _ = unsafe { client.Stop() };
            }
        }
        self.capture.take();
        self.client.take();
        self.sessions.take();
        self.endpoint.take();
        self.devices.take();
        self.id.fill(0);
    }
}

impl CaptureFactory for Wasapi {
    fn open(&self, cancel: &Cancellation) -> Result<Box<dyn CaptureSource>, CaptureError> {
        cancel.check()?;
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|e| error("初始化音频 COM", e))?;
        let apartment = Apartment;
        let devices: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|e| error("打开播放设备枚举器", e))?;
        cancel.check()?;
        // Deliberately no eCapture, microphone enumeration or audio endpoint
        // volume interface. Select the current eRender/eConsole device once.
        let endpoint =
            unsafe { devices.GetDefaultAudioEndpoint(eRender, eConsole) }.map_err(|e| {
                if e.code().0 as u32 == 0x80070490 {
                    CaptureError::NoDevice
                } else {
                    error("读取默认播放设备", e)
                }
            })?;
        let id = identity(&endpoint)?;
        cancel.check()?;
        let client: IAudioClient =
            unsafe { endpoint.Activate(CLSCTX_ALL, None) }.map_err(|e| error("激活播放环回", e))?;
        let mut stream = Stream {
            capture: None,
            client: Some(client),
            sessions: None,
            endpoint: Some(endpoint),
            devices: Some(devices),
            _apartment: apartment,
            id,
            format: Format {
                sample_rate: 0,
                channels: 0,
            },
            encoding: Encoding::Float32,
            stride: 0,
            buffer_frames: 0,
            started: false,
        };
        let client = stream.client.as_ref().unwrap();
        let raw = unsafe { client.GetMixFormat() }.map_err(|e| error("读取播放混音格式", e))?;
        let _format_memory = TaskMem(raw.cast());
        let (format, encoding, stride) = parse_format(raw)?;
        cancel.check()?;
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_NOPERSIST,
                1_000_000,
                0,
                raw,
                None,
            )
        }
        .map_err(|e| error("初始化播放环回", e))?;
        cancel.check()?;
        stream.buffer_frames =
            unsafe { client.GetBufferSize() }.map_err(|e| error("读取环回缓冲大小", e))?;
        if stream.buffer_frames == 0 || stream.buffer_frames > 192000 {
            return Err(CaptureError::UnsupportedFormat);
        }
        stream.capture =
            Some(unsafe { client.GetService() }.map_err(|e| error("获取环回采样服务", e))?);
        stream.sessions = stream
            .endpoint
            .as_ref()
            .and_then(|endpoint| unsafe { endpoint.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }.ok());
        stream.format = format;
        stream.encoding = encoding;
        stream.stride = stride;
        stream.check_route(cancel)?;
        cancel.check()?;
        unsafe { stream.client.as_ref().unwrap().Start() }.map_err(|e| error("启动播放环回", e))?;
        stream.started = true;
        cancel.check()?; // A late cancel drops/stops this source before publication.
        Ok(Box::new(stream))
    }
}

impl CaptureSource for Stream {
    fn format(&self) -> Format {
        self.format
    }
    fn check_route(&mut self, cancel: &Cancellation) -> Result<(), CaptureError> {
        cancel.check()?;
        let active = unsafe { self.endpoint.as_ref().unwrap().GetState() }.map_err(|e| {
            if e.code().0 as u32 == 0x80070490 {
                CaptureError::DeviceChanged
            } else {
                error("检查播放设备状态", e)
            }
        })?;
        if active != DEVICE_STATE_ACTIVE {
            return Err(CaptureError::DeviceChanged);
        }
        let current = unsafe {
            self.devices
                .as_ref()
                .unwrap()
                .GetDefaultAudioEndpoint(eRender, eConsole)
        }
        .map_err(|_| CaptureError::DeviceChanged)?;
        if identity(&current)? != self.id {
            return Err(CaptureError::DeviceChanged);
        }
        cancel.check()
    }
    fn check_music_gate(&mut self, gate_enabled: bool) -> Option<GateDecision> {
        if !gate_enabled {
            return Some(GateDecision::Pass);
        }
        let manager = self.sessions.as_ref()?;
        probe_active_sessions(manager)
    }
    fn read(&mut self, output: &mut [f32], cancel: &Cancellation) -> Result<Read, CaptureError> {
        cancel.check()?;
        let capture = self.capture.as_ref().unwrap();
        let available =
            unsafe { capture.GetNextPacketSize() }.map_err(|e| error("轮询播放环回", e))?;
        if available == 0 {
            return Ok(Read::Idle);
        }
        let (mut data, mut frames, mut flags) = (ptr::null_mut(), 0, 0);
        unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
            .map_err(|e| error("读取播放环回", e))?;
        let result = (|| {
            cancel.check()?;
            if frames == 0 || frames > self.buffer_frames {
                return Err(CaptureError::InvalidPacket);
            }
            let retained = (frames as usize).min(PACKET_FRAMES);
            let samples = retained * usize::from(self.format.channels);
            if samples > output.len() {
                return Err(CaptureError::InvalidPacket);
            }
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                output[..samples].fill(0.0);
            } else {
                if data.is_null() {
                    return Err(CaptureError::InvalidPacket);
                }
                let offset = (frames as usize - retained) * self.stride;
                let bytes =
                    unsafe { std::slice::from_raw_parts(data.add(offset), retained * self.stride) };
                decode(bytes, &mut output[..samples], self.encoding)?;
            }
            Ok(Read::Frames {
                frames: retained,
                discontinuity: flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0,
            })
        })();
        // Release the entire OS packet even when retaining only its latest tail.
        unsafe { capture.ReleaseBuffer(frames) }.map_err(|e| error("归还播放环回缓冲", e))?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn valid_and_malformed_mix_formats_parse_without_opening_any_device() {
        let mut wave: WAVEFORMATEX = unsafe { std::mem::zeroed() };
        wave.wFormatTag = 3;
        wave.nChannels = 2;
        wave.nSamplesPerSec = 48000;
        wave.wBitsPerSample = 32;
        wave.nBlockAlign = 8;
        wave.nAvgBytesPerSec = 384000;
        let (format, encoding, stride) = parse_format(&wave).unwrap();
        assert_eq!(
            (format.sample_rate, format.channels, encoding, stride),
            (48000, 2, Encoding::Float32, 8)
        );
        wave.nBlockAlign = 4;
        assert!(matches!(
            parse_format(&wave),
            Err(CaptureError::UnsupportedFormat)
        ));
        wave.wFormatTag = 0xFFFE;
        wave.cbSize = 0;
        assert!(matches!(
            parse_format(&wave),
            Err(CaptureError::UnsupportedFormat)
        ));
        assert!(parse_format(ptr::null()).is_err());
    }
    #[test]
    fn cancelled_factory_never_initializes_com_or_an_audio_device() {
        let cancel = Cancellation::default();
        cancel.cancel();
        assert!(matches!(Wasapi.open(&cancel), Err(CaptureError::Cancelled)));
    }
    #[test]
    fn extensible_pcm24_in_32_and_float_formats_validate_without_com() {
        let mut ext = WAVEFORMATEXTENSIBLE::default();
        ext.Format.wFormatTag = 0xFFFE;
        ext.Format.cbSize = 22;
        ext.Format.nChannels = 6;
        ext.Format.nSamplesPerSec = 96000;
        ext.Format.wBitsPerSample = 32;
        ext.Format.nBlockAlign = 24;
        ext.Format.nAvgBytesPerSec = 2_304_000;
        ext.Samples.wValidBitsPerSample = 24;
        ext.SubFormat = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
        assert_eq!(parse_format(&ext.Format).unwrap().1, Encoding::Pcm32);
        ext.SubFormat = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
        assert!(parse_format(&ext.Format).is_err());
        ext.Samples.wValidBitsPerSample = 32;
        assert_eq!(parse_format(&ext.Format).unwrap().1, Encoding::Float32);
        ext.SubFormat = GUID::from_u128(0x00000055_0000_0010_8000_00aa00389b71);
        assert!(parse_format(&ext.Format).is_err());
    }
}
