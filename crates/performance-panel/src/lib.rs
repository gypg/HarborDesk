//! Small, read-only Windows CPU and physical-memory panel.
//!
//! CPU usage is the non-idle system processor-time delta over total system
//! processor-time delta. The first read after activation establishes a fresh
//! baseline. Physical memory reports used and total bytes from the same sample.
//! Sampling is UI-timer driven at one-second cadence only while visible and not
//! minimized. Hide/minimize/close stop the timer; resume clears the CPU baseline.

#[cfg(windows)]
mod sampler;
#[cfg(windows)]
mod win32;

mod model;

pub use model::{CpuCounters, MemoryReading, Metrics, RawSample, Sampler, SamplerState};

/// Opens the native Windows performance panel without activating it.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-performance-panel requires Windows".to_owned())
    }
}

/// Exercises the native controls hidden and validates the local OS sample.
/// It neither displays/activates a window nor modifies machine settings.
pub fn self_check() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::self_check()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}
