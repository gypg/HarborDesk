//! Read-only Windows CPU, memory, GPU and network panel with shared sampling.
//!
//! CPU usage is the non-idle system processor-time delta over total system
//! processor-time delta. The first read after activation establishes a fresh
//! baseline. Physical memory reports used and total bytes from the same sample.
//! GPU is the busiest physical engine; network rates compare stable interface
//! identities over monotonic time. A shared hub coalesces active consumers at
//! one-second cadence. The last hidden/minimized consumer releases the query;
//! the first resumed read establishes fresh CPU, GPU and network baselines.

#[cfg(windows)]
mod sampler;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod visibility;
#[cfg(windows)]
mod win32;

mod metrics;
mod model;
mod shared;

pub use metrics::{gpu_usage, GpuEngine, MetricStatus, NetworkCounters, NetworkRates};
pub use model::{CpuCounters, MemoryReading, Metrics, RawSample, Sampler, SamplerState};
#[cfg(windows)]
pub use sampler::{compact_system_sampler, shared_system_sampler, WindowsSampler};
#[cfg(windows)]
pub use session::{snapshot_info, PerformanceFeed, Snapshot, SNAPSHOT_INFO, SNAPSHOT_READY};
pub use shared::{SamplingStats, SamplingSubscription, SharedSampler};

#[cfg(windows)]
pub use visibility::{session_message, SessionWatch};

/// Opens the native Windows performance panel without activating it.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run(None)
    }
    #[cfg(not(windows))]
    {
        Err("harbor-performance-panel requires Windows".to_owned())
    }
}

pub fn run_for_profile(profile: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run(Some(profile))
    }
    #[cfg(not(windows))]
    {
        let _ = profile;
        run()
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
