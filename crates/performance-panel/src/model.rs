//! Injectable source and deterministic sampling/lifecycle model.
use crate::metrics::{
    gpu_usage, network_rates, GpuEngine, MetricStatus, NetworkCounters, NetworkRates,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CpuCounters {
    /// Windows idle FILETIME ticks.
    pub idle: u64,
    /// Windows kernel FILETIME ticks (already includes idle time).
    pub kernel: u64,
    pub user: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(windows, derive(serde::Serialize, serde::Deserialize))]
pub struct MemoryReading {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawSample {
    pub cpu: Option<CpuCounters>,
    /// None means the system call failed or returned an unusable total.
    pub memory: Option<MemoryReading>,
    pub monotonic_ms: u64,
    pub processor_count: u32,
    pub interfaces: Option<Vec<NetworkCounters>>,
    pub engines: Option<Vec<GpuEngine>>,
    pub cpu_status: MetricStatus,
    pub memory_status: MetricStatus,
    pub network_status: MetricStatus,
    pub gpu_status: MetricStatus,
    pub cpu_freq_mhz: Option<u32>,
    pub cpu_base_freq_mhz: Option<u32>,
    pub cpu_power_watts: Option<f64>,
    pub cpu_temp_c: Option<u32>,
    pub system_power_watts: Option<f64>,
    pub gpu_freq_mhz: Option<u32>,
    pub gpu_max_freq_mhz: Option<u32>,
    pub gpu_power_watts: Option<f64>,
    pub gpu_power_limit_watts: Option<f64>,
    pub gpu_vram: Option<MemoryReading>,
    pub gpu_temp_c: Option<u32>,
    pub gpu_fan_percent: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(windows, derive(serde::Serialize, serde::Deserialize))]
pub struct Metrics {
    /// None is either a baseline or unavailable counters; `cpu_status`
    /// distinguishes baseline, API failure and invalid counter deltas.
    pub cpu_percent: Option<f64>,
    pub cpu_available: bool,
    pub memory: Option<MemoryReading>,
    pub monotonic_ms: u64,
    pub gpu_percent: Option<f64>,
    pub network: Option<NetworkRates>,
    pub cpu_status: MetricStatus,
    pub memory_status: MetricStatus,
    pub network_status: MetricStatus,
    pub gpu_status: MetricStatus,
    pub interface_count: usize,
    pub engine_count: usize,
    #[cfg_attr(windows, serde(default))]
    pub cpu_logical_cores: u32,
    #[cfg_attr(windows, serde(default))]
    pub cpu_freq_mhz: Option<u32>,
    #[cfg_attr(windows, serde(default))]
    pub cpu_base_freq_mhz: Option<u32>,
    #[cfg_attr(windows, serde(default))]
    pub cpu_power_watts: Option<f64>,
    #[cfg_attr(windows, serde(default))]
    pub cpu_temp_c: Option<u32>,
    #[cfg_attr(windows, serde(default))]
    pub system_power_watts: Option<f64>,
    #[cfg_attr(windows, serde(default))]
    pub gpu_freq_mhz: Option<u32>,
    #[cfg_attr(windows, serde(default))]
    pub gpu_max_freq_mhz: Option<u32>,
    #[cfg_attr(windows, serde(default))]
    pub gpu_power_watts: Option<f64>,
    #[cfg_attr(windows, serde(default))]
    pub gpu_power_limit_watts: Option<f64>,
    #[cfg_attr(windows, serde(default))]
    pub gpu_vram: Option<MemoryReading>,
    #[cfg_attr(windows, serde(default))]
    pub gpu_temp_c: Option<u32>,
    #[cfg_attr(windows, serde(default))]
    pub gpu_fan_percent: Option<u32>,
}

impl Metrics {
    pub fn compact_label(&self) -> String {
        let percent = |value: Option<f64>| match value.filter(|value| (0.0..=100.0).contains(value)) {
            Some(value) => format!("{value:3.0}%"),
            None => "  —%".to_string(),
        };
        format!("CPU {}  RAM {}", percent(self.cpu_percent), percent(self.memory_percent()))
    }

    pub fn cpu_active_cores(&self) -> Option<f64> {
        let pct = self.cpu_percent.filter(|v| v.is_finite())?;
        (self.cpu_logical_cores > 0)
            .then(|| (pct.clamp(0.0, 100.0) / 100.0) * f64::from(self.cpu_logical_cores))
    }

    pub fn memory_percent(&self) -> Option<f64> {
        let mem = self
            .memory
            .filter(|m| m.total_bytes > 0 && m.used_bytes <= m.total_bytes)?;
        Some((mem.used_bytes as f64 / mem.total_bytes as f64) * 100.0)
    }

    pub fn gpu_vram_percent(&self) -> Option<f64> {
        let vram = self
            .gpu_vram
            .filter(|m| m.total_bytes > 0 && m.used_bytes <= m.total_bytes)?;
        Some((vram.used_bytes as f64 / vram.total_bytes as f64) * 100.0)
    }
}

pub trait Sampler {
    fn sample(&mut self) -> RawSample;
    /// Release queries and discard rate baselines when the last consumer stops.
    fn reset(&mut self) {}
    fn resource_count(&self) -> usize {
        0
    }
}

/// An injectable sampler with an explicit hidden/active lifetime.
/// `tick` is a no-op while inactive. Resuming clears all rate baselines.
pub struct SamplerState<S> {
    source: S,
    active: bool,
    previous_cpu: Option<CpuCounters>,
    previous: Option<RawSample>,
    metrics: Metrics,
    sample_count: u64,
}

impl<S: Sampler> SamplerState<S> {
    pub fn new(source: S) -> Self {
        Self {
            source,
            active: false,
            previous_cpu: None,
            previous: None,
            metrics: Metrics::default(),
            sample_count: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn metrics(&self) -> Metrics {
        self.metrics
    }

    pub fn sample_count(&self) -> u64 {
        self.sample_count
    }

    pub fn source(&self) -> &S {
        &self.source
    }

    pub fn source_mut(&mut self) -> &mut S {
        &mut self.source
    }

    /// Change activity only on a real transition. A transition to active
    /// clears stale values and ensures the next CPU read is baseline-only.
    pub fn set_active(&mut self, active: bool) -> bool {
        if self.active == active {
            return false;
        }
        self.active = active;
        self.previous_cpu = None;
        self.previous = None;
        self.source.reset();
        self.metrics = Metrics::default();
        true
    }

    /// Acquire one sample if active. CPU deltas reject counter rollback,
    /// zero/overflowing elapsed ticks and impossible idle deltas.
    pub fn tick(&mut self) -> Option<Metrics> {
        if !self.active {
            return None;
        }
        let raw = self.source.sample();
        self.sample_count = self.sample_count.saturating_add(1);
        let mut metrics = Metrics {
            cpu_available: raw.cpu.is_some(),
            memory: raw
                .memory
                .filter(|m| m.total_bytes > 0 && m.used_bytes <= m.total_bytes),
            monotonic_ms: raw.monotonic_ms,
            cpu_status: raw.cpu_status,
            memory_status: raw.memory_status,
            gpu_status: raw.gpu_status,
            network_status: raw.network_status,
            interface_count: raw.interfaces.as_ref().map_or(0, Vec::len),
            engine_count: raw.engines.as_ref().map_or(0, Vec::len),
            cpu_logical_cores: raw.processor_count,
            cpu_freq_mhz: raw.cpu_freq_mhz.filter(|&v| v > 0),
            cpu_base_freq_mhz: raw.cpu_base_freq_mhz.filter(|&v| v > 0),
            cpu_power_watts: raw.cpu_power_watts.filter(|v| v.is_finite() && *v >= 0.0),
            cpu_temp_c: raw.cpu_temp_c.filter(|&v| v > 0 && v < 150),
            system_power_watts: raw.system_power_watts.filter(|v| v.is_finite() && *v >= 0.0),
            gpu_freq_mhz: raw.gpu_freq_mhz.filter(|&v| v > 0),
            gpu_max_freq_mhz: raw.gpu_max_freq_mhz.filter(|&v| v > 0),
            gpu_power_watts: raw.gpu_power_watts.filter(|v| v.is_finite() && *v >= 0.0),
            gpu_power_limit_watts: raw.gpu_power_limit_watts.filter(|v| v.is_finite() && *v > 0.0),
            gpu_vram: raw.gpu_vram.filter(|m| m.total_bytes > 0 && m.used_bytes <= m.total_bytes),
            gpu_temp_c: raw.gpu_temp_c.filter(|&v| v > 0 && v < 150),
            gpu_fan_percent: raw.gpu_fan_percent.filter(|&v| v <= 100),
            ..Metrics::default()
        };
        if raw.cpu.is_none()
            && matches!(
                metrics.cpu_status,
                MetricStatus::Available | MetricStatus::Inactive
            )
        {
            metrics.cpu_status = MetricStatus::Unavailable;
        }
        if raw.memory.is_none()
            && matches!(
                metrics.memory_status,
                MetricStatus::Available | MetricStatus::Inactive
            )
        {
            metrics.memory_status = MetricStatus::Unavailable;
        }
        if raw.interfaces.is_none()
            && matches!(
                metrics.network_status,
                MetricStatus::Available | MetricStatus::Inactive
            )
        {
            metrics.network_status = MetricStatus::Unavailable;
        }
        if raw.engines.is_none()
            && matches!(
                metrics.gpu_status,
                MetricStatus::Available | MetricStatus::Inactive
            )
        {
            metrics.gpu_status = MetricStatus::Unavailable;
        }
        if let Some(current) = raw.cpu {
            metrics.cpu_status = MetricStatus::WarmingUp;
            if let Some(previous) = self.previous_cpu.filter(|_| {
                self.previous
                    .as_ref()
                    .is_some_and(|p| p.processor_count == raw.processor_count)
            }) {
                let old_total = previous.kernel.checked_add(previous.user);
                let new_total = current.kernel.checked_add(current.user);
                if let (Some(old_total), Some(new_total)) = (old_total, new_total) {
                    let total_delta = new_total.checked_sub(old_total);
                    let idle_delta = current.idle.checked_sub(previous.idle);
                    if let (Some(total_delta), Some(idle_delta)) = (total_delta, idle_delta) {
                        if total_delta > 0 && idle_delta <= total_delta {
                            metrics.cpu_percent = Some(
                                ((total_delta - idle_delta) as f64 * 100.0 / total_delta as f64)
                                    .clamp(0.0, 100.0),
                            );
                        }
                    }
                }
            }
        }
        if metrics.cpu_percent.is_some() {
            metrics.cpu_status = MetricStatus::Available;
        } else if raw.cpu.is_some()
            && self.previous_cpu.is_some()
            && self
                .previous
                .as_ref()
                .is_some_and(|p| p.processor_count == raw.processor_count)
        {
            metrics.cpu_status = MetricStatus::InvalidData;
        }
        if metrics.memory.is_some() {
            metrics.memory_status = MetricStatus::Available;
        } else if raw.memory.is_some() {
            metrics.memory_status = MetricStatus::InvalidData;
        }
        if let Some(engines) = &raw.engines {
            metrics.gpu_percent = gpu_usage(engines);
            metrics.gpu_status = if metrics.gpu_percent.is_some() {
                MetricStatus::Available
            } else {
                MetricStatus::Unavailable
            };
        }
        if let Some(interfaces) = &raw.interfaces {
            metrics.network_status = if interfaces.is_empty() {
                MetricStatus::Unavailable
            } else {
                MetricStatus::WarmingUp
            };
            if let Some(previous) = &self.previous {
                if let Some(old_interfaces) = &previous.interfaces {
                    let (rates, status) = network_rates(
                        interfaces,
                        old_interfaces,
                        raw.monotonic_ms
                            .checked_sub(previous.monotonic_ms)
                            .unwrap_or(0),
                    );
                    metrics.network = rates;
                    metrics.network_status = status;
                }
            }
        }
        self.previous_cpu = raw.cpu;
        self.previous = Some(raw);
        self.metrics = metrics;
        Some(metrics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeSampler {
        samples: VecDeque<RawSample>,
        calls: usize,
    }

    impl Sampler for FakeSampler {
        fn sample(&mut self) -> RawSample {
            self.calls += 1;
            self.samples.pop_front().unwrap_or_default()
        }
    }

    fn raw(idle: u64, kernel: u64, user: u64, used: u64, total: u64) -> RawSample {
        RawSample {
            cpu: Some(CpuCounters { idle, kernel, user }),
            memory: Some(MemoryReading {
                used_bytes: used,
                total_bytes: total,
            }),
            ..RawSample::default()
        }
    }

    #[test]
    fn cpu_is_global_non_idle_delta_and_memory_uses_same_sample() {
        let source = FakeSampler {
            samples: VecDeque::from([raw(100, 300, 100, 400, 1000), raw(130, 380, 120, 550, 1000)]),
            calls: 0,
        };
        let mut state = SamplerState::new(source);
        assert!(state.set_active(true));
        let baseline = state.tick().unwrap();
        assert_eq!(baseline.cpu_percent, None);
        assert_eq!(
            baseline.memory,
            Some(MemoryReading {
                used_bytes: 400,
                total_bytes: 1000
            })
        );
        let next = state.tick().unwrap();
        // Total=100 ticks; idle=30; busy=70.
        assert_eq!(next.cpu_percent, Some(70.0));
        assert_eq!(
            next.memory,
            Some(MemoryReading {
                used_bytes: 550,
                total_bytes: 1000
            })
        );
        assert_eq!(state.sample_count(), 2);
    }

    #[test]
    fn hidden_ticks_do_not_call_source_and_resume_rebaselines_cpu() {
        let source = FakeSampler {
            samples: VecDeque::from([
                raw(10, 20, 10, 1, 2),
                raw(100, 200, 100, 1, 2), // would look idle if stale baseline survived
                raw(110, 220, 110, 1, 2), // fresh resumed baseline
                raw(114, 228, 114, 1, 2), // 4 idle ticks / 12 total = 66.7% busy
            ]),
            calls: 0,
        };
        let mut state = SamplerState::new(source);
        assert_eq!(state.tick(), None);
        assert_eq!(state.source().calls, 0);
        assert!(state.set_active(true));
        state.tick();
        state.tick();
        assert!((state.metrics().cpu_percent.unwrap() - 66.6666667).abs() < 0.0001);
        assert!(state.set_active(false));
        assert_eq!(state.tick(), None);
        assert_eq!(state.source().calls, 2);
        assert!(state.set_active(true));
        assert_eq!(state.metrics().cpu_percent, None);
        assert_eq!(state.tick().unwrap().cpu_percent, None);
        assert_eq!(state.source().calls, 3);
        assert!((state.tick().unwrap().cpu_percent.unwrap() - 66.6666667).abs() < 0.0001);
        assert_eq!(state.source().calls, 4);
    }

    #[test]
    fn counter_reset_zero_interval_and_inconsistent_values_are_unavailable() {
        let source = FakeSampler {
            samples: VecDeque::from([
                raw(50, 100, 50, 1, 4),
                raw(49, 100, 50, 4, 4), // idle rollback
                raw(49, 100, 50, 4, 4), // zero total delta
                raw(60, 100, 50, 5, 4), // invalid memory bounds
                RawSample {
                    cpu: None,
                    memory: None,
                    ..RawSample::default()
                },
            ]),
            calls: 0,
        };
        let mut state = SamplerState::new(source);
        state.set_active(true);
        assert_eq!(state.tick().unwrap().cpu_percent, None);
        assert_eq!(state.tick().unwrap().cpu_percent, None);
        assert_eq!(state.tick().unwrap().cpu_percent, None);
        assert_eq!(state.tick().unwrap().memory, None);
        let failed = state.tick().unwrap();
        assert!(!failed.cpu_available);
        assert_eq!(failed.memory, None);
    }

    #[test]
    fn cpu_counter_arithmetic_overflow_fails_closed() {
        let source = FakeSampler {
            samples: VecDeque::from([raw(0, u64::MAX, 1, 1, 1), raw(0, u64::MAX, 2, 1, 1)]),
            calls: 0,
        };
        let mut state = SamplerState::new(source);
        state.set_active(true);
        state.tick();
        assert_eq!(state.tick().unwrap().cpu_percent, None);
    }

    #[test]
    fn hiding_resets_readings_and_activity_transitions_are_idempotent() {
        let mut state = SamplerState::new(FakeSampler::default());
        assert!(!state.set_active(false));
        assert!(state.set_active(true));
        assert!(!state.set_active(true));
        assert!(state.set_active(false));
        assert_eq!(state.metrics(), Metrics::default());
    }

    fn extended(n: u64) -> RawSample {
        RawSample {
            monotonic_ms: n * 1000,
            processor_count: 8,
            cpu: Some(CpuCounters {
                idle: n,
                kernel: n * 10,
                user: n * 2,
            }),
            memory: Some(MemoryReading {
                used_bytes: 2,
                total_bytes: 8,
            }),
            interfaces: Some(vec![NetworkCounters {
                id: 7,
                received: n * 400,
                sent: n * 100,
            }]),
            engines: Some(vec![GpuEngine {
                name: "pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D".into(),
                percent: 0.0,
            }]),
            ..RawSample::default()
        }
    }
    #[test]
    fn failed_backend_clears_stale_values_and_recovery_rebaselines_network() {
        let error = MetricStatus::Error {
            api: "GetIfTable2",
            code: 5,
        };
        let gpu_error = MetricStatus::Error {
            api: "PdhCollectQueryData",
            code: 0xC0000BB8,
        };
        let bad = RawSample {
            monotonic_ms: 3000,
            network_status: error,
            gpu_status: gpu_error,
            ..RawSample::default()
        };
        let source = FakeSampler {
            samples: VecDeque::from([extended(1), extended(2), bad, extended(4), extended(5)]),
            calls: 0,
        };
        let mut state = SamplerState::new(source);
        state.set_active(true);
        state.tick();
        let valid = state.tick().unwrap();
        assert_eq!(valid.network.unwrap().download_bytes_per_sec, 400.0);
        assert_eq!(valid.gpu_percent, Some(0.0));
        let failed = state.tick().unwrap();
        assert_eq!(failed.network, None);
        assert_eq!(failed.gpu_percent, None);
        assert_eq!(failed.network_status, error);
        assert_eq!(failed.gpu_status, gpu_error);
        assert_eq!(failed.cpu_status, MetricStatus::Unavailable);
        let recovered = state.tick().unwrap();
        assert_eq!(recovered.network, None);
        assert_eq!(recovered.network_status, MetricStatus::WarmingUp);
        assert_eq!(recovered.cpu_percent, None);
        assert_eq!(
            state
                .tick()
                .unwrap()
                .network
                .unwrap()
                .download_bytes_per_sec,
            400.0
        );
    }
    #[test]
    fn processor_topology_change_and_clock_rollback_do_not_publish_bad_rates() {
        let mut changed = extended(2);
        changed.processor_count = 16;
        let mut rollback = extended(3);
        rollback.monotonic_ms = 500;
        let source = FakeSampler {
            samples: VecDeque::from([extended(1), changed, rollback]),
            calls: 0,
        };
        let mut state = SamplerState::new(source);
        state.set_active(true);
        state.tick();
        let changed = state.tick().unwrap();
        assert_eq!(changed.cpu_percent, None);
        assert_eq!(changed.cpu_status, MetricStatus::WarmingUp);
        let rollback = state.tick().unwrap();
        assert_eq!(rollback.network, None);
        assert_eq!(rollback.network_status, MetricStatus::InvalidData);
    }

    #[test]
    fn hardware_frequency_power_and_ratios_filter_invalid_values() {
        let mut first = extended(1);
        first.cpu_freq_mhz = Some(2958);
        first.cpu_base_freq_mhz = Some(2601);
        first.gpu_freq_mhz = Some(1127);
        first.gpu_max_freq_mhz = Some(1392);
        first.gpu_power_watts = Some(18.5);
        first.gpu_power_limit_watts = Some(120.0);
        first.cpu_power_watts = Some(f64::NAN);
        first.gpu_vram = Some(MemoryReading {
            used_bytes: 1_500_000_000,
            total_bytes: 2_000_000_000,
        });
        let mut second = extended(2);
        second.cpu_freq_mhz = Some(0);
        second.gpu_power_watts = Some(-3.0);
        second.gpu_vram = Some(MemoryReading {
            used_bytes: 3_000_000_000,
            total_bytes: 2_000_000_000,
        });
        let mut state = SamplerState::new(FakeSampler {
            samples: VecDeque::from([first, second]),
            calls: 0,
        });
        state.set_active(true);
        let m1 = state.tick().unwrap();
        assert_eq!(m1.cpu_logical_cores, 8);
        assert_eq!(m1.cpu_freq_mhz, Some(2958));
        assert_eq!(m1.gpu_freq_mhz, Some(1127));
        assert_eq!(m1.gpu_power_watts, Some(18.5));
        assert_eq!(m1.cpu_power_watts, None);
        assert!((m1.gpu_vram_percent().unwrap() - 75.0).abs() < 0.01);
        assert!((m1.memory_percent().unwrap() - 25.0).abs() < 0.01);
        let m2 = state.tick().unwrap();
        assert_eq!(m2.cpu_freq_mhz, None);
        assert_eq!(m2.gpu_power_watts, None);
        assert_eq!(m2.gpu_vram, None);
        assert!(m2.cpu_active_cores().unwrap() > 7.0 && m2.cpu_active_cores().unwrap() <= 8.0);
    }
}
