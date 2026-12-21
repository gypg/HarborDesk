//! Explicit-start render-loopback display. No device is opened by construction,
//! tests or self_check; only run()'s Start command selects the WASAPI factory.
mod engine;
pub mod music_gate;
#[cfg(any(test, windows))]
mod pcm;
#[cfg(any(test, windows))]
mod synthetic;
#[cfg(windows)]
mod wasapi;
#[cfg(windows)]
mod win32;

pub use engine::{
    Cancellation, CaptureError, CaptureFactory, CaptureSource, Controller, Format, Read, Snapshot,
    Status, StopReason, BAND_COUNT, PACKET_FRAMES, STOP_LIMIT,
};

/// Creates a WASAPI render-loopback spectrum controller ready for explicit start().
#[cfg(windows)]
pub fn new_wasapi_controller() -> Controller {
    let mut ctrl = Controller::new(std::sync::Arc::new(wasapi::Wasapi));
    ctrl.set_music_gate_enabled(false);
    ctrl
}
pub const WINDOW_CLASS: &str = "HarborDesk.AudioSpectrumPanel.v1";
pub mod controls {
    pub const START: i32 = 4701;
    pub const STOP: i32 = 4702;
    pub const STATUS: i32 = 4703;
    pub const INFO: i32 = 4704;
    pub const GRAPH: i32 = 4705;
    pub const HELP: i32 = 4706;
    pub const PULSE: i32 = 4707;
    pub const BLOCKS: i32 = 4708;
    pub const WAVES: i32 = 4709;
    pub const PAUSE: i32 = 4710;
    pub const GATE: i32 = 4711;
}

/// Opens an idle native window. The user must click Start to open render loopback.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run()
    }
    #[cfg(not(windows))]
    {
        Err("audio-spectrum-panel requires Windows".into())
    }
}

/// Real hidden native controls and synthetic injected PCM only, on a private
/// never-activated desktop. Does not enumerate/open an audio device.
pub fn self_check() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::verification::exercise()
    }
    #[cfg(not(windows))]
    {
        Err("native spectrum self-check requires Windows".into())
    }
}
