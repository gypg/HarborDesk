//! One source/query per hub, with independently pausable consumers.
//! No background thread or timer is owned here. Active clients poll the hub;
//! the first poll due at the configured cadence updates one cached snapshot.
use crate::{Metrics, Sampler, SamplerState};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SamplingStats {
    pub active_consumers: usize,
    pub sample_count: u64,
    pub generation: u64,
    pub backend_resources: usize,
}

struct Inner<S> {
    state: SamplerState<S>,
    consumers: usize,
    generation: u64,
    next: Option<Instant>,
    interval: Duration,
}

pub struct SharedSampler<S> {
    inner: Arc<Mutex<Inner<S>>>,
}
impl<S> Clone for SharedSampler<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<S: Sampler> SharedSampler<S> {
    pub fn new(source: S, interval: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                state: SamplerState::new(source),
                consumers: 0,
                generation: 0,
                next: None,
                interval: interval.max(Duration::from_millis(1)),
            })),
        }
    }
    fn lock(&self) -> MutexGuard<'_, Inner<S>> {
        // A poisoned source must not publish a fabricated successful snapshot.
        // Recovery only releases its resources and forces a new baseline.
        self.inner.lock().unwrap_or_else(|poison| {
            let mut inner = poison.into_inner();
            inner.state.set_active(false);
            if inner.consumers > 0 {
                inner.state.set_active(true);
            }
            inner.next = None;
            inner.generation = inner.generation.saturating_add(1);
            self.inner.clear_poison();
            inner
        })
    }
    pub fn subscribe(&self) -> SamplingSubscription<S> {
        SamplingSubscription {
            hub: self.clone(),
            active: false,
            metrics: Metrics::default(),
        }
    }
    pub fn set_interval(&self, interval: Duration) {
        let mut inner = self.lock();
        inner.interval = interval.max(Duration::from_millis(1));
    }
    pub fn interval(&self) -> Duration {
        self.lock().interval
    }
    pub fn stats(&self) -> SamplingStats {
        let inner = self.lock();
        SamplingStats {
            active_consumers: inner.consumers,
            sample_count: inner.state.sample_count(),
            generation: inner.generation,
            backend_resources: inner.state.source().resource_count(),
        }
    }
}

pub struct SamplingSubscription<S: Sampler> {
    hub: SharedSampler<S>,
    active: bool,
    metrics: Metrics,
}
impl<S: Sampler> SamplingSubscription<S> {
    pub fn is_active(&self) -> bool {
        self.active
    }
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }
    /// Counts actual hub reads, so mirrored subscribers do not multiply it.
    pub fn sample_count(&self) -> u64 {
        self.hub.stats().sample_count
    }
    pub fn stats(&self) -> SamplingStats {
        self.hub.stats()
    }
    pub fn set_interval(&self, interval: Duration) {
        self.hub.set_interval(interval);
    }
    pub fn set_active(&mut self, active: bool) -> bool {
        if self.active == active {
            return false;
        }
        let mut inner = self.hub.lock();
        if active {
            if inner.consumers == 0 {
                inner.state.set_active(true);
                inner.next = None;
                inner.generation = inner.generation.saturating_add(1);
            }
            inner.consumers += 1;
        } else {
            inner.consumers = inner.consumers.saturating_sub(1);
            if inner.consumers == 0 {
                inner.state.set_active(false);
                inner.next = None;
            }
        }
        self.active = active;
        self.metrics = Metrics::default();
        true
    }
    pub fn tick(&mut self) -> Option<Metrics> {
        self.tick_at(Instant::now())
    }
    fn tick_at(&mut self, now: Instant) -> Option<Metrics> {
        if !self.active {
            return None;
        }
        let mut inner = self.hub.lock();
        if inner.next.is_none_or(|next| now >= next) {
            inner.state.tick();
            // Use completion time too: a slow device read must not cause a
            // second subscriber to immediately issue another expensive read.
            inner.next = Some(now.max(Instant::now()) + inner.interval);
        }
        self.metrics = inner.state.metrics();
        Some(self.metrics)
    }
}
impl<S: Sampler> Drop for SamplingSubscription<S> {
    fn drop(&mut self) {
        self.set_active(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CpuCounters, MetricStatus, NetworkCounters, RawSample};
    #[derive(Default)]
    struct CountingSource {
        calls: u64,
        resources: usize,
    }
    impl Sampler for CountingSource {
        fn sample(&mut self) -> RawSample {
            self.calls += 1;
            self.resources = 1;
            RawSample {
                monotonic_ms: self.calls * 1000,
                cpu: Some(CpuCounters {
                    idle: self.calls,
                    kernel: self.calls * 10,
                    user: 0,
                }),
                interfaces: Some(vec![NetworkCounters {
                    id: 1,
                    received: self.calls * 100,
                    sent: self.calls * 10,
                }]),
                network_status: MetricStatus::Available,
                ..RawSample::default()
            }
        }
        fn reset(&mut self) {
            self.resources = 0;
        }
        fn resource_count(&self) -> usize {
            self.resources
        }
    }
    #[test]
    fn subscribers_share_reads_and_last_hide_releases_resources() {
        let hub = SharedSampler::new(CountingSource::default(), Duration::from_secs(1));
        let (mut a, mut b) = (hub.subscribe(), hub.subscribe());
        assert_eq!(a.tick(), None);
        a.set_active(true);
        b.set_active(true);
        let now = Instant::now();
        assert_eq!(a.tick_at(now), b.tick_at(now));
        assert_eq!(hub.stats().sample_count, 1);
        assert_eq!(hub.stats().active_consumers, 2);
        let after = now + Duration::from_secs(2);
        assert!(b.tick_at(after).unwrap().network.is_some());
        assert_eq!(a.tick_at(after), b.tick_at(after));
        assert_eq!(hub.stats().sample_count, 2);
        a.set_active(false);
        assert_eq!(hub.stats().backend_resources, 1);
        assert_eq!(a.tick(), None);
        b.set_active(false);
        assert_eq!(hub.stats().backend_resources, 0);
        assert_eq!(hub.stats().active_consumers, 0);
        a.set_active(true);
        let baseline = a.tick_at(after + Duration::from_secs(10)).unwrap();
        assert_eq!(baseline.cpu_percent, None);
        assert_eq!(baseline.network, None);
        assert_eq!(baseline.network_status, MetricStatus::WarmingUp);
    }
    #[test]
    fn drop_releases_only_its_subscription_and_inactive_does_not_advance() {
        let hub = SharedSampler::new(CountingSource::default(), Duration::from_secs(1));
        let mut a = hub.subscribe();
        a.set_active(true);
        a.tick();
        let mut b = hub.subscribe();
        b.set_active(true);
        drop(a);
        assert_eq!(hub.stats().active_consumers, 1);
        b.tick();
        assert_eq!(hub.stats().sample_count, 1);
        drop(b);
        assert_eq!(hub.stats().backend_resources, 0);
        assert_eq!(hub.stats().sample_count, 1);
    }
    #[test]
    fn joining_existing_active_hub_does_not_reset_other_consumers() {
        let hub = SharedSampler::new(CountingSource::default(), Duration::from_secs(1));
        let mut a = hub.subscribe();
        a.set_active(true);
        let now = Instant::now();
        a.tick_at(now);
        let next = a.tick_at(now + Duration::from_secs(2)).unwrap();
        let mut b = hub.subscribe();
        b.set_active(true);
        assert_eq!(b.tick_at(now + Duration::from_secs(2)), Some(next));
        assert_eq!(hub.stats().generation, 1);
        assert_eq!(hub.stats().sample_count, 2);
    }
    #[test]
    fn simultaneous_subscribers_serialize_into_one_backend_read() {
        let hub = SharedSampler::new(CountingSource::default(), Duration::from_secs(1));
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let mut threads = Vec::new();
        for _ in 0..2 {
            let mut client = hub.subscribe();
            client.set_active(true);
            let barrier = barrier.clone();
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                client.tick();
                barrier.wait();
            }));
        }
        barrier.wait();
        barrier.wait();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(hub.stats().sample_count, 1);
        assert_eq!(hub.stats().active_consumers, 0);
        assert_eq!(hub.stats().backend_resources, 0);
    }

    #[test]
    fn source_panic_releases_resource_before_next_real_baseline() {
        struct PanicOnce {
            panic: bool,
            resources: usize,
        }
        impl Sampler for PanicOnce {
            fn sample(&mut self) -> RawSample {
                self.resources = 1;
                if self.panic {
                    self.panic = false;
                    panic!("fixture backend panic");
                }
                RawSample::default()
            }
            fn reset(&mut self) {
                self.resources = 0;
            }
            fn resource_count(&self) -> usize {
                self.resources
            }
        }
        let hub = SharedSampler::new(
            PanicOnce {
                panic: true,
                resources: 0,
            },
            Duration::from_secs(1),
        );
        let mut client = hub.subscribe();
        client.set_active(true);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| client.tick())).is_err());
        assert_eq!(hub.stats().backend_resources, 0);
        let metrics = client.tick().unwrap();
        assert_eq!(metrics.cpu_percent, None);
        assert_eq!(metrics.gpu_percent, None);
        drop(client);
        assert_eq!(hub.stats().backend_resources, 0);
    }
}
