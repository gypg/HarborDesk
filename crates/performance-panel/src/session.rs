use crate::{Metrics, SamplerState, WindowsSampler};
use serde::{Deserialize, Serialize};
use std::{
    mem::{size_of, zeroed},
    ptr::{null, NonNull},
    sync::{
        atomic::{fence, AtomicU32, AtomicU8, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, SystemInformation::GetTickCount64, Threading::*},
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

pub const SNAPSHOT_READY: u32 = WM_APP + 0x4d1;
pub const SNAPSHOT_INFO: u32 = WM_APP + 0x4d2;
const INTERVAL: u32 = 1000;
const CAPACITY: usize = 2048;

pub(crate) fn api_name<'de, Decoder: serde::Deserializer<'de>>(
    decoder: Decoder,
) -> Result<&'static str, Decoder::Error> {
    let name = String::deserialize(decoder)?;
    [
        "GetThreadGroupAffinity",
        "SetThreadGroupAffinity",
        "SetThreadGroupAffinity(restore)",
        "GetSystemTimes",
        "GetActiveProcessorCount",
        "GlobalMemoryStatusEx",
        "GetIfTable2",
        "PdhOpenQueryW",
        "PdhAddEnglishCounterW",
        "PdhCollectQueryData",
        "PdhGetFormattedCounterArrayW",
        "PdhGetFormattedCounterArrayW(resize)",
    ]
    .into_iter()
    .find(|known| *known == name)
    .ok_or_else(|| serde::de::Error::custom("unknown counter API"))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub process_id: u32,
    pub created: u64,
    pub generation: u64,
    pub sequence: u64,
    pub metrics: Metrics,
}

pub fn snapshot_info(snapshot: Option<Snapshot>, field: usize) -> isize {
    snapshot.map_or(0, |frame| match field {
        0 => frame.process_id as isize,
        1 => frame.created as isize,
        2 => frame.generation as isize,
        3 => frame.sequence as isize,
        4 => frame.metrics.monotonic_ms as isize,
        _ => 0,
    })
}

fn created(process: HANDLE) -> Option<u64> {
    let (mut birth, mut exit, mut kernel, mut user) = unsafe { (zeroed(), zeroed(), zeroed(), zeroed()) };
    (unsafe { GetProcessTimes(process, &mut birth, &mut exit, &mut kernel, &mut user) } != 0)
        .then_some((u64::from(birth.dwHighDateTime) << 32) | u64::from(birth.dwLowDateTime))
}

impl Snapshot {
    fn current(&self, now: u64) -> bool {
        let metrics = self.metrics;
        if self.sequence == 0
            || self.generation > metrics.monotonic_ms
            || !matches!(now.checked_sub(metrics.monotonic_ms), Some(0..=2500))
            || [metrics.cpu_percent, metrics.gpu_percent]
                .into_iter().flatten().any(|value| !(0.0..=100.0).contains(&value))
            || metrics.memory.is_some_and(|memory| memory.total_bytes == 0 || memory.used_bytes > memory.total_bytes)
            || metrics.gpu_vram.is_some_and(|vram| vram.total_bytes == 0 || vram.used_bytes > vram.total_bytes)
            || [
                metrics.cpu_power_watts,
                metrics.system_power_watts,
                metrics.gpu_power_watts,
                metrics.gpu_power_limit_watts,
            ]
            .into_iter()
            .flatten()
            .any(|watts| !watts.is_finite() || watts < 0.0)
            || metrics.network.is_some_and(|rates| {
                [rates.download_bytes_per_sec, rates.upload_bytes_per_sec]
                    .into_iter().any(|value| !value.is_finite() || value < 0.)
            })
        {
            return false;
        }
        let process = Handle(unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, self.process_id)
        });
        process.0 != 0
            && created(process.0) == Some(self.created)
            && unsafe { WaitForSingleObject(process.0, 0) } == WAIT_TIMEOUT
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[repr(C)]
struct Slot {
    revision: AtomicU32,
    length: AtomicU32,
    bytes: [AtomicU8; CAPACITY],
}

impl Slot {
    fn write(&self, snapshot: &Snapshot) -> Result<(), ()> {
        let bytes = serde_json::to_vec(snapshot).map_err(|_| ())?;
        if bytes.len() > CAPACITY {
            return Err(());
        }
        let revision = self.revision.load(Ordering::Relaxed) | 1;
        self.revision.store(revision, Ordering::SeqCst);
        for (cell, byte) in self.bytes.iter().zip(&bytes) {
            cell.store(*byte, Ordering::Relaxed);
        }
        self.length.store(bytes.len() as u32, Ordering::Relaxed);
        self.revision.store(revision.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    fn read(&self) -> Option<Snapshot> {
        let revision = self.revision.load(Ordering::Acquire);
        let length = self.length.load(Ordering::Relaxed) as usize;
        if revision & 1 != 0 || !(1..=CAPACITY).contains(&length) {
            return None;
        }
        let mut bytes = [0; CAPACITY];
        for (byte, cell) in bytes.iter_mut().zip(&self.bytes[..length]) {
            *byte = cell.load(Ordering::Relaxed);
        }
        fence(Ordering::SeqCst);
        if revision != self.revision.load(Ordering::Acquire) {
            return None;
        }
        serde_json::from_slice(&bytes[..length]).ok()
    }
}

struct Channel {
    owner: Handle,
    _mapping: Handle,
    view: NonNull<Slot>,
}

impl Channel {
    fn open(profile: &str) -> Result<Self, String> {
        if profile.len() != 64 || !profile.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("无效的性能订阅配置".into());
        }
        let name = |suffix: &str| {
            format!("Local\\HarborDesk.Performance.v1.{profile}.{suffix}\0")
                .encode_utf16().collect::<Vec<_>>()
        };
        let owner = Handle(unsafe { CreateMutexW(null(), 0, name("owner").as_ptr()) });
        let mapping = Handle(unsafe {
            CreateFileMappingW(INVALID_HANDLE_VALUE, null(), PAGE_READWRITE, 0,
                               size_of::<Slot>() as u32, name("metrics").as_ptr())
        });
        if owner.0 == 0 || mapping.0 == 0 {
            return Err("性能共享通道不可用".into());
        }
        let address = unsafe { MapViewOfFile(mapping.0, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size_of::<Slot>()) };
        let view = NonNull::new(address.Value.cast()).ok_or("无法映射性能快照")?;
        Ok(Self { owner, _mapping: mapping, view })
    }

    fn run(&self, stop: HANDLE, mut notify: impl FnMut(Option<Snapshot>)) -> Result<(), ()> {
        let handles = [stop, self.owner.0];
        let slot = unsafe { self.view.as_ref() };
        let mut delay = 0;
        loop {
            let result = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, delay) };
            if result == WAIT_OBJECT_0 {
                return Ok(());
            }
            if result == WAIT_OBJECT_0 + 1 || result == WAIT_ABANDONED_0 + 1 {
                slot.length.store(0, Ordering::Release);
                let outcome = publish(slot, stop, notify);
                slot.length.store(0, Ordering::Release);
                unsafe { ReleaseMutex(self.owner.0) };
                return outcome;
            }
            if result != WAIT_TIMEOUT {
                return Err(());
            }
            let now = unsafe { GetTickCount64() };
            let snapshot = slot.read().filter(|snapshot| snapshot.current(now));
            delay = snapshot.map_or(150, |frame| {
                (INTERVAL + 50).saturating_sub((now - frame.metrics.monotonic_ms) as u32).max(100)
            });
            notify(snapshot);
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view.as_ptr().cast() }) };
    }
}

fn publish(slot: &Slot, stop: HANDLE, mut notify: impl FnMut(Option<Snapshot>)) -> Result<(), ()> {
    let process_id = unsafe { GetCurrentProcessId() };
    let created = created(unsafe { GetCurrentProcess() }).ok_or(())?;
    let generation = unsafe { GetTickCount64() };
    let mut sampler = SamplerState::new(WindowsSampler::default());
    sampler.set_active(true);
    let mut delay = 0;
    while unsafe { WaitForSingleObject(stop, delay) } == WAIT_TIMEOUT {
        let metrics = sampler.tick().ok_or(())?;
        let frame = Snapshot { process_id, created, generation, sequence: sampler.sample_count(), metrics };
        slot.write(&frame)?;
        notify(Some(frame));
        let elapsed = unsafe { GetTickCount64() }.saturating_sub(metrics.monotonic_ms);
        delay = u64::from(INTERVAL).saturating_sub(elapsed).max(100) as u32;
    }
    Ok(())
}

pub struct PerformanceFeed {
    stop: Arc<Handle>,
    thread: Option<JoinHandle<()>>,
    latest: Arc<Mutex<Option<Snapshot>>>,
}

impl PerformanceFeed {
    pub fn start(window: HWND, profile: &str) -> Result<Self, String> {
        let stop = Arc::new(Handle(unsafe { CreateEventW(null(), 1, 0, null()) }));
        if stop.0 == 0 {
            return Err("无法创建性能订阅".into());
        }
        let latest = Arc::new(Mutex::new(None));
        let target = latest.clone();
        let cancel = stop.clone();
        let profile = profile.to_owned();
        let thread = thread::Builder::new().name("harbor-performance".into()).spawn(move || {
            let notify = |snapshot| {
                let mut current = target.lock().unwrap_or_else(|error| error.into_inner());
                if *current != snapshot {
                    *current = snapshot;
                    drop(current);
                    unsafe { PostMessageW(window, SNAPSHOT_READY, 0, 0) };
                }
            };
            if Channel::open(&profile).map_err(|_| ()).and_then(|channel| channel.run(cancel.0, notify)).is_err() {
                notify(None);
                unsafe { PostMessageW(window, SNAPSHOT_READY, 0, 0) };
            }
        }).map_err(|error| error.to_string())?;
        Ok(Self { stop, thread: Some(thread), latest })
    }

    pub fn latest(&self) -> Option<Snapshot> {
        *self.latest.lock().unwrap_or_else(|error| error.into_inner())
    }
}

impl Drop for PerformanceFeed {
    fn drop(&mut self) {
        unsafe { SetEvent(self.stop.0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MemoryReading, MetricStatus, NetworkRates};
    use std::time::{Duration, Instant};

    fn frame() -> Snapshot {
        Snapshot {
            process_id: unsafe { GetCurrentProcessId() },
            created: created(unsafe { GetCurrentProcess() }).unwrap(),
            generation: 1000,
            sequence: 1,
            metrics: Metrics {
                monotonic_ms: 2000,
                cpu_percent: Some(0.),
                cpu_status: MetricStatus::Available,
                memory: Some(MemoryReading { used_bytes: 0, total_bytes: 2048 }),
                memory_status: MetricStatus::Available,
                gpu_status: MetricStatus::WarmingUp,
                network_status: MetricStatus::Error { api: "GetIfTable2", code: 5 },
                cpu_logical_cores: 16,
                cpu_freq_mhz: Some(2958),
                cpu_base_freq_mhz: Some(2601),
                cpu_power_watts: Some(42.5),
                system_power_watts: Some(68.2),
                gpu_freq_mhz: Some(1127),
                gpu_max_freq_mhz: Some(1392),
                gpu_power_watts: Some(18.4),
                gpu_power_limit_watts: Some(120.0),
                gpu_vram: Some(MemoryReading { used_bytes: 1_500_000_000, total_bytes: 2_147_483_648 }),
                ..Metrics::default()
            },
        }
    }

    #[test]
    fn snapshot_preserves_api_error_warmup_and_idle() {
        let slot: Slot = unsafe { zeroed() };
        let mut snapshot = frame();
        slot.write(&snapshot).unwrap();
        assert_eq!(slot.read(), Some(snapshot));
        let [usage, rates] = snapshot.metrics.compact_lines();
        assert!(usage.contains("CPU · 0%") && usage.contains("内存 · 0%") && usage.contains("GPU · 采样中"));
        assert!(rates.contains("不可用"));
        snapshot.metrics.network = Some(NetworkRates::default());
        snapshot.metrics.network_status = MetricStatus::Available;
        slot.write(&snapshot).unwrap();
        assert_eq!(slot.read(), Some(snapshot));
        assert_eq!(snapshot.metrics.compact_lines()[1].matches("0.0 B/s").count(), 2);
    }

    #[test]
    fn stale_future_recycled_and_out_of_range_are_rejected() {
        let original = frame();
        assert!(original.current(2100));
        assert!(!original.current(4501));
        assert!(!original.current(1999));
        assert!(!Snapshot { created: original.created + 1, ..original }.current(2100));
        let mut invalid = original;
        invalid.metrics.cpu_percent = Some(101.);
        assert!(!invalid.current(2100));
    }

    #[test]
    fn reader_ignores_partial_and_oversized_writes() {
        let slot: Slot = unsafe { zeroed() };
        assert_eq!(slot.read(), None);
        slot.write(&frame()).unwrap();
        slot.revision.store(3, Ordering::Release);
        assert_eq!(slot.read(), None);
        slot.write(&frame()).unwrap();
        assert!(slot.read().is_some());
        slot.length.store(CAPACITY as u32 + 1, Ordering::Release);
        assert_eq!(slot.read(), None);
    }

    fn until(mut predicate: impl FnMut() -> bool) {
        let started = Instant::now();
        while !predicate() {
            assert!(started.elapsed() < Duration::from_secs(10), "feed did not advance");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn native_feed_elects_one_owner_releases_and_resets_baselines() {
        let profile = format!("{:064x}", std::process::id());
        let monitor = Channel::open(&profile).unwrap();
        let first = PerformanceFeed::start(0, &profile).unwrap();
        until(|| first.latest().is_some());
        let second = PerformanceFeed::start(0, &profile).unwrap();
        until(|| second.latest().is_some() && first.latest() == second.latest());
        let generation = first.latest().unwrap().generation;
        until(|| second.latest().is_some_and(|frame| frame.sequence > 1));
        drop(first);
        until(|| second.latest().is_some_and(|frame| frame.generation > generation));
        let fresh = second.latest().unwrap();
        assert_eq!(fresh.sequence, 1);
        assert_eq!(fresh.metrics.cpu_percent, None);
        assert_eq!(fresh.metrics.network, None);
        assert_eq!(fresh.metrics.gpu_percent, None);
        drop(second);
        assert!(unsafe { monitor.view.as_ref() }.read().is_none());
        assert_eq!(unsafe { WaitForSingleObject(monitor.owner.0, 0) }, WAIT_OBJECT_0);
        unsafe { ReleaseMutex(monitor.owner.0) };
    }
}
