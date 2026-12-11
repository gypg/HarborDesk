//! Injectable source and deterministic sampling/lifecycle model.

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CpuCounters {
    /// Windows idle FILETIME ticks.
    pub idle: u64,
    /// Windows kernel FILETIME ticks (already includes idle time).
    pub kernel: u64,
    pub user: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MemoryReading {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RawSample {
    pub cpu: Option<CpuCounters>,
    /// None means the system call failed or returned an unusable total.
    pub memory: Option<MemoryReading>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    /// None is either the first baseline sample or unavailable CPU counters;
    /// see [`SamplerState::cpu_available`] to distinguish the two.
    pub cpu_percent: Option<f64>,
    pub cpu_available: bool,
    pub memory: Option<MemoryReading>,
}

pub trait Sampler {
    fn sample(&mut self) -> RawSample;
}

/// A UI-thread sampler with an explicit hidden/active lifetime.
/// `tick` is a no-op while inactive. Resuming starts with a CPU baseline only.
pub struct SamplerState<S> {
    source: S,
    active: bool,
    previous_cpu: Option<CpuCounters>,
    metrics: Metrics,
    sample_count: u64,
}

impl<S: Sampler> SamplerState<S> {
    pub fn new(source: S) -> Self {
        Self {
            source,
            active: false,
            previous_cpu: None,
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
            ..Metrics::default()
        };
        if let Some(current) = raw.cpu {
            if let Some(previous) = self.previous_cpu {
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
        self.previous_cpu = raw.cpu;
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
}
