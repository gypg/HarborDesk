use super::super::Ui;
use crate::scene::smooth::{Readings, Zone};
use harbor_performance_panel::{
    compact_system_sampler, MetricStatus, Metrics, SamplingSubscription, WindowsSampler,
};
use harbor_weather_panel::Store;
use serde_json::Value;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::{HWND, SYSTEMTIME},
    System::SystemInformation::{GetLocalTime, GetTickCount64},
    UI::WindowsAndMessaging::{IsIconic, IsWindowVisible},
};

const WEATHER: u64 = 1;
const RESOURCES: u64 = 2;
const DEMAND: u64 = WEATHER | RESOURCES;
const LEASE_MS: u64 = 5_000;
const RESOURCE_MS: u64 = 2_000;
const WEATHER_MS: u64 = 30_000;
const WEATHER_AGE: u64 = 90 * 60;
const MISSING: &str = "--";

#[derive(Default)]
pub(crate) struct Source {
    window: HWND,
    state: u64,
    retry_at: u64,
    clock: Option<(u64, String)>,
    latest: Snapshot,
    worker: Option<Worker>,
}

#[derive(Clone, Default)]
struct Snapshot {
    state: u64,
    weather: Option<Weather>,
    resources: Option<Metrics>,
}

#[derive(Clone)]
struct Weather {
    label: String,
    received: u64,
    checked_ms: u64,
    checked_unix: u64,
}

struct Control {
    state: AtomicU64,
    heartbeat: AtomicU64,
}

struct Worker {
    control: Arc<Control>,
    wake: SyncSender<()>,
    updates: Receiver<Snapshot>,
    thread: JoinHandle<()>,
}

impl Source {
    pub(crate) fn bind(&mut self, window: HWND) {
        self.window = window;
    }

    fn refresh(&mut self, demand: u64, now: u64) {
        let previous = self.state & DEMAND;
        let changed = previous != demand;
        if changed {
            self.state = (self.state.wrapping_add(4) & !DEMAND) | demand;
            if (previous ^ demand) & WEATHER != 0 {
                self.latest.weather = None;
            }
            if (previous ^ demand) & RESOURCES != 0 {
                self.latest.resources = None;
            }
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.thread.is_finished())
        {
            self.worker = None;
        }
        if demand != 0 && self.worker.is_none() && now >= self.retry_at {
            self.worker = Worker::start(self.state, now);
            self.retry_at = now.saturating_add(LEASE_MS);
        }
        if let Some(worker) = &self.worker {
            worker.control.heartbeat.store(now, Ordering::Release);
            worker.control.state.store(self.state, Ordering::Release);
            if changed {
                let _ = worker.wake.try_send(());
            }
            if let Ok(snapshot) = worker.updates.try_recv() {
                if snapshot.state == self.state {
                    self.latest = snapshot;
                }
            }
        }
    }
}

impl Worker {
    fn start(state: u64, now: u64) -> Option<Self> {
        let control = Arc::new(Control {
            state: AtomicU64::new(state),
            heartbeat: AtomicU64::new(now),
        });
        let worker_control = Arc::clone(&control);
        let (wake, waiting) = mpsc::sync_channel(1);
        let (sending, updates) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("smooth-readings".into())
            .spawn(move || run(worker_control, waiting, sending))
            .ok()?;
        Some(Self {
            control,
            wake,
            updates,
            thread,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.control.state.store(0, Ordering::Release);
        let _ = self.wake.try_send(());
    }
}

fn uptime() -> u64 {
    unsafe { GetTickCount64() }
}

fn unix_seconds() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|time| time.as_secs())
}

fn fresh(stamp: u64, now: u64, lifetime: u64) -> bool {
    now.checked_sub(stamp).is_some_and(|age| age <= lifetime)
}

fn clock_label(hour: u16, minute: u16) -> String {
    if hour < 24 && minute < 60 {
        format!("{hour:02}:{minute:02}")
    } else {
        MISSING.into()
    }
}

fn percent(value: Option<f64>) -> String {
    value
        .filter(|value| value.is_finite() && (0.0..=100.0).contains(value))
        .map(|value| format!("{}%", value.round() as u8))
        .unwrap_or_else(|| MISSING.into())
}

fn weather_reading(data: &Value, checked_ms: u64, now: u64) -> Option<Weather> {
    let temperature = data["temperature"].as_f64()?;
    let received = data["received"].as_u64()?;
    if !temperature.is_finite()
        || !(-90.0..=60.0).contains(&temperature)
        || data["code"].as_u64()? > 999
        || !fresh(received, now, WEATHER_AGE)
    {
        return None;
    }
    Some(Weather {
        label: format!("{}°", temperature.round() as i16),
        received,
        checked_ms,
        checked_unix: now,
    })
}

fn run(control: Arc<Control>, waiting: Receiver<()>, sending: SyncSender<Snapshot>) {
    let mut snapshot = Snapshot::default();
    let mut subscription: Option<SamplingSubscription<WindowsSampler>> = None;
    let mut store = None;
    let mut next_weather = 0;
    let mut next_resources = 0;
    let mut dirty = false;
    loop {
        let now = uptime();
        let state = control.state.load(Ordering::Acquire);
        let demand = state & DEMAND;
        if demand == 0 || !fresh(control.heartbeat.load(Ordering::Acquire), now, LEASE_MS) {
            break;
        }
        let previous = snapshot.state & DEMAND;
        if state != snapshot.state {
            dirty = true;
            snapshot.state = state;
            next_weather = 0;
        }
        if demand & RESOURCES == 0 {
            subscription = None;
            snapshot.resources = None;
        } else if subscription.is_none() {
            let mut active = compact_system_sampler().subscribe();
            active.set_active(true);
            subscription = Some(active);
            next_resources = 0;
        }
        if demand & WEATHER == 0 {
            store = None;
            snapshot.weather = None;
        } else if previous & WEATHER == 0 {
            store = Store::from_env().ok();
            next_weather = 0;
        }
        if demand & RESOURCES != 0 && now >= next_resources {
            snapshot.resources = subscription.as_mut().and_then(|active| active.tick());
            next_resources = uptime().saturating_add(RESOURCE_MS);
            dirty = true;
        }
        if control.state.load(Ordering::Acquire) != state {
            continue;
        }
        if demand & WEATHER != 0 && now >= next_weather {
            snapshot.weather = unix_seconds()
                .and_then(|now| store.as_ref()?.cached_weather(now))
                .and_then(|data| weather_reading(&data, uptime(), unix_seconds()?));
            next_weather = uptime().saturating_add(WEATHER_MS);
            dirty = true;
        }
        if dirty && control.state.load(Ordering::Acquire) == state {
            match sending.try_send(snapshot.clone()) {
                Ok(()) => dirty = false,
                Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
        if matches!(
            waiting.recv_timeout(Duration::from_millis(500)),
            Err(RecvTimeoutError::Disconnected)
        ) {
            break;
        }
    }
}

fn values(
    visible: [bool; 3],
    clock: &str,
    snapshot: &Snapshot,
    now: u64,
    unix: Option<u64>,
) -> Readings {
    let mut readings = Readings::default();
    if visible[0] {
        readings.clock = clock.into();
    }
    if visible[1] {
        readings.weather = snapshot
            .weather
            .as_ref()
            .filter(|weather| {
                fresh(weather.checked_ms, now, WEATHER_MS * 2)
                    && unix.is_some_and(|unix| {
                        unix >= weather.checked_unix && fresh(weather.received, unix, WEATHER_AGE)
                    })
            })
            .map_or_else(|| MISSING.into(), |weather| weather.label.clone());
    }
    if visible[2] {
        let metrics = snapshot
            .resources
            .filter(|metrics| fresh(metrics.monotonic_ms, now, RESOURCE_MS * 3));
        readings.cpu = percent(
            metrics
                .filter(|metrics| metrics.cpu_status == MetricStatus::Available)
                .and_then(|metrics| metrics.cpu_percent),
        );
        readings.memory = percent(
            metrics
                .filter(|metrics| metrics.memory_status == MetricStatus::Available)
                .and_then(|metrics| metrics.memory_percent()),
        );
    }
    readings
}

pub(crate) fn poll(ui: &mut Ui) -> bool {
    let mut visible = [false; 3];
    let window = ui.readings.window;
    let drawable =
        super::available(ui) && unsafe { IsWindowVisible(window) != 0 && IsIconic(window) == 0 };
    if drawable {
        if let Some(areas) = ui.scene.smooth_areas() {
            for (zone, area) in areas.all() {
                if area.width <= 0.0 || area.height <= 0.0 {
                    continue;
                }
                match zone {
                    Zone::Clock => visible[0] = true,
                    Zone::Weather => visible[1] = true,
                    Zone::Resources => visible[2] = true,
                    _ => {}
                }
            }
        }
    }
    let now = uptime();
    let demand = u64::from(visible[1]) * WEATHER | u64::from(visible[2]) * RESOURCES;
    ui.readings.refresh(demand, now);
    if !visible[0] {
        ui.readings.clock = None;
    } else if !ui
        .readings
        .clock
        .as_ref()
        .is_some_and(|(stamp, _)| fresh(*stamp, now, 999))
    {
        let mut time: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut time) };
        ui.readings.clock = Some((now, clock_label(time.wHour, time.wMinute)));
    }
    let clock = ui
        .readings
        .clock
        .as_ref()
        .map_or(MISSING, |(_, clock)| clock.as_str());
    let next = values(visible, clock, &ui.readings.latest, now, unix_seconds());
    if ui.scene.readings == next {
        return false;
    }
    ui.scene.readings = next;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_performance_panel::MemoryReading;
    use serde_json::json;

    #[test]
    fn clock_and_percent_are_short_language_neutral_values() {
        assert_eq!(clock_label(0, 5), "00:05");
        assert_eq!(clock_label(23, 59), "23:59");
        assert_eq!(clock_label(24, 0), MISSING);
        assert_eq!(clock_label(1, 60), MISSING);
        assert_eq!(percent(Some(0.0)), "0%");
        assert_eq!(percent(Some(23.6)), "24%");
        for invalid in [
            None,
            Some(-1.0),
            Some(101.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            assert_eq!(percent(invalid), MISSING);
        }
    }

    #[test]
    fn weather_checks_age_range_and_negative_zero() {
        let mut data = json!({"temperature": -0.1, "received": 100, "code": 3});
        assert_eq!(weather_reading(&data, 1, 100).unwrap().label, "0°");
        assert!(weather_reading(&data, 1, 100 + WEATHER_AGE).is_some());
        assert!(weather_reading(&data, 1, 101 + WEATHER_AGE).is_none());
        assert!(weather_reading(&data, 1, 99).is_none());
        data["temperature"] = json!(61);
        assert!(weather_reading(&data, 1, 100).is_none());
        data["temperature"] = json!(-18.2);
        assert_eq!(weather_reading(&data, 1, 100).unwrap().label, "-18°");
        data["code"] = json!(1000);
        assert!(weather_reading(&data, 1, 100).is_none());
    }

    #[test]
    fn resources_keep_baseline_and_failures_independent() {
        let mut snapshot = Snapshot {
            resources: Some(Metrics {
                monotonic_ms: 100,
                cpu_status: MetricStatus::WarmingUp,
                memory_status: MetricStatus::Available,
                memory: Some(MemoryReading {
                    total_bytes: 100,
                    used_bytes: 51,
                }),
                ..Metrics::default()
            }),
            ..Snapshot::default()
        };
        let readings = values([false, false, true], MISSING, &snapshot, 100, None);
        assert_eq!(readings.cpu, MISSING);
        assert_eq!(readings.memory, "51%");
        let metrics = snapshot.resources.as_mut().unwrap();
        metrics.cpu_status = MetricStatus::Available;
        metrics.cpu_percent = Some(0.0);
        metrics.memory_status = MetricStatus::Unavailable;
        let readings = values([false, false, true], MISSING, &snapshot, 100, None);
        assert_eq!(readings.cpu, "0%");
        assert_eq!(readings.memory, MISSING);
        let readings = values([false, false, true], MISSING, &snapshot, 6_101, None);
        assert_eq!(readings.cpu, MISSING);
    }

    #[test]
    fn weather_expires_between_reads_and_on_clock_rollback() {
        let snapshot = Snapshot {
            weather: weather_reading(&json!({"temperature":18,"received":100,"code":3}), 10, 110),
            ..Snapshot::default()
        };
        assert_eq!(
            values([false, true, false], MISSING, &snapshot, 10, Some(110)).weather,
            "18°"
        );
        for (now, unix) in [
            (60_011, Some(110)),
            (10, Some(109)),
            (10, Some(5_501)),
            (10, None),
        ] {
            assert_eq!(
                values([false, true, false], MISSING, &snapshot, now, unix).weather,
                MISSING
            );
        }
    }

    #[test]
    fn hidden_modules_clear_without_starting_sources() {
        let mut source = Source::default();
        source.refresh(0, 1);
        assert!(source.worker.is_none());
        assert!(values([false; 3], "12:34", &Snapshot::default(), 1, None) == Readings::default());
        let readings = values([true; 3], "12:34", &Snapshot::default(), 1, None);
        assert_eq!(readings.clock, "12:34");
        assert_eq!(readings.weather, MISSING);
        assert_eq!(readings.cpu, MISSING);
        assert_eq!(readings.memory, MISSING);
    }

    #[test]
    fn monotonic_freshness_rejects_future_and_stalled_owners() {
        assert!(fresh(10, 10 + LEASE_MS, LEASE_MS));
        assert!(!fresh(10, 11 + LEASE_MS, LEASE_MS));
        assert!(!fresh(10, 9, LEASE_MS));
    }
}
