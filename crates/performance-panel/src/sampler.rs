//! Thin Win32 source. Every failed API call maps to an unavailable metric.

use crate::{
    CpuCounters, MemoryReading, MetricStatus, NetworkCounters, RawSample, Sampler, SharedSampler,
};
use std::mem::zeroed;
use std::sync::OnceLock;
use std::time::Duration;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::NetworkManagement::{
    IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2},
    Ndis::IfOperStatusUp,
};
use windows_sys::Win32::System::{
    SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, GROUP_AFFINITY, MEMORYSTATUSEX},
    Threading::{
        GetActiveProcessorCount, GetActiveProcessorGroupCount, GetCurrentThread, GetSystemTimes,
        GetThreadGroupAffinity, SetThreadGroupAffinity,
    },
};
mod gpu;
mod hardware;

fn ticks(value: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
}

#[derive(Default)]
pub struct WindowsSampler {
    compact: bool,
    gpu: gpu::GpuQuery,
    hw: hardware::HardwareProbe,
}

/// Process-local hub shared by the panel and future consumers in this crate's API.
/// Dormant hubs own no PDH query; the last inactive subscription releases it.
pub fn shared_system_sampler() -> SharedSampler<WindowsSampler> {
    static HUB: OnceLock<SharedSampler<WindowsSampler>> = OnceLock::new();
    HUB.get_or_init(|| SharedSampler::new(WindowsSampler::default(), Duration::from_secs(1)))
        .clone()
}

pub fn compact_system_sampler() -> SharedSampler<WindowsSampler> {
    static HUB: OnceLock<SharedSampler<WindowsSampler>> = OnceLock::new();
    HUB.get_or_init(|| SharedSampler::new(
        WindowsSampler { compact: true, ..WindowsSampler::default() }, Duration::from_secs(2),
    )).clone()
}

fn error(api: &'static str) -> MetricStatus {
    MetricStatus::Error {
        api,
        code: unsafe { GetLastError() },
    }
}

impl Sampler for WindowsSampler {
    fn sample(&mut self) -> RawSample {
        let monotonic_ms = unsafe { GetTickCount64() };
        let (cpu, processor_count, cpu_status) = match read_cpu() {
            Ok((cpu, count)) => (Some(cpu), count, MetricStatus::Available),
            Err(status) => (None, 0, status),
        };
        let (memory, memory_status) = unsafe {
            let mut status: MEMORYSTATUSEX = zeroed();
            status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut status) == 0 {
                (None, error("GlobalMemoryStatusEx"))
            } else if status.ullTotalPhys == 0 || status.ullAvailPhys > status.ullTotalPhys {
                (None, MetricStatus::InvalidData)
            } else {
                (
                    Some(MemoryReading {
                        total_bytes: status.ullTotalPhys,
                        used_bytes: status.ullTotalPhys - status.ullAvailPhys,
                    }),
                    MetricStatus::Available,
                )
            }
        };
        if self.compact {
            return RawSample {
                cpu, memory, processor_count, monotonic_ms, cpu_status, memory_status,
                ..RawSample::default()
            };
        }
        let (interfaces, network_status) = match read_network() {
            Ok(rows) => {
                let status = if rows.is_empty() {
                    MetricStatus::Unavailable
                } else {
                    MetricStatus::Available
                };
                (Some(rows), status)
            }
            Err(status) => (None, status),
        };
        let (engines, gpu_status) = self.gpu.read(monotonic_ms);
        let hw = self.hw.sample(processor_count);
        RawSample {
            cpu,
            memory,
            monotonic_ms,
            processor_count,
            interfaces,
            engines,
            cpu_status,
            memory_status,
            network_status,
            gpu_status,
            cpu_freq_mhz: hw.cpu_freq_mhz,
            cpu_base_freq_mhz: hw.cpu_base_freq_mhz,
            cpu_power_watts: hw.cpu_power_watts,
            cpu_temp_c: hw.cpu_temp_c,
            system_power_watts: hw.system_power_watts,
            gpu_freq_mhz: hw.gpu_freq_mhz,
            gpu_max_freq_mhz: hw.gpu_max_freq_mhz,
            gpu_power_watts: hw.gpu_power_watts,
            gpu_power_limit_watts: hw.gpu_power_limit_watts,
            gpu_vram: hw.gpu_vram,
            gpu_temp_c: hw.gpu_temp_c,
            gpu_fan_percent: hw.gpu_fan_percent,
        }
    }
    fn reset(&mut self) {
        self.gpu.reset();
        self.hw.reset();
    }
    fn resource_count(&self) -> usize {
        usize::from(self.gpu.is_open()) + self.hw.resource_count()
    }
}

#[test]
fn compact_consumers_share_a_read_without_opening_hardware_or_network_probes() {
    let hub = compact_system_sampler();
    let mut island = hub.subscribe();
    let mut bar = hub.subscribe();
    let before = hub.stats().sample_count;
    assert!(bar.tick().is_none());
    island.set_active(true);
    bar.set_active(true);
    let metrics = island.tick().unwrap();
    assert_eq!(bar.tick(), Some(metrics));
    assert_eq!(hub.stats().sample_count, before + 1);
    assert_eq!(hub.stats().backend_resources, 0);
    assert!(metrics.gpu_percent.is_none() && metrics.network.is_none());
    assert!(metrics.memory_percent().is_some());
    bar.set_active(false);
    island.set_active(false);
    assert_eq!(hub.stats().active_consumers, 0);
    assert!(island.tick().is_none());
    assert_eq!(hub.stats().sample_count, before + 1);
}

struct InterfaceTable(*mut MIB_IF_TABLE2);
impl Drop for InterfaceTable {
    fn drop(&mut self) {
        unsafe {
            FreeMibTable(self.0.cast());
        }
    }
}

fn read_network() -> Result<Vec<NetworkCounters>, MetricStatus> {
    unsafe {
        let mut table = std::ptr::null_mut();
        let code = GetIfTable2(&mut table);
        if code != 0 {
            return Err(MetricStatus::Error {
                api: "GetIfTable2",
                code,
            });
        }
        if table.is_null() {
            return Err(MetricStatus::InvalidData);
        }
        let table = InterfaceTable(table);
        let count = (*table.0).NumEntries as usize;
        if count > 4096 {
            return Err(MetricStatus::InvalidData);
        }
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table.0).Table)
                .cast::<windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2>(),
            count,
        );
        Ok(rows
            .iter()
            .filter(|r| {
                r.OperStatus == IfOperStatusUp
                    && r.InterfaceAndOperStatusFlags._bitfield & 1 != 0
                    && r.Type != 24
                    && r.Type != 131
            })
            .map(|r| NetworkCounters {
                id: r.InterfaceLuid.Value,
                received: r.InOctets,
                sent: r.OutOctets,
            })
            .collect())
    }
}

/// `GetSystemTimes` is processor-group scoped on large Windows systems. Visit
/// each active group and restore this UI thread's original affinity on every
/// success and error path so CPU utilization remains system-wide.
fn read_cpu() -> Result<(CpuCounters, u32), MetricStatus> {
    unsafe {
        let thread = GetCurrentThread();
        let mut original: GROUP_AFFINITY = zeroed();
        if GetThreadGroupAffinity(thread, &mut original) == 0 {
            return Err(error("GetThreadGroupAffinity"));
        }
        let groups = GetActiveProcessorGroupCount();
        if groups == 0 {
            return Err(MetricStatus::Unavailable);
        }
        let mut result = CpuCounters::default();
        let mut count = 0u32;
        let mut failure = MetricStatus::InvalidData;
        let mut valid = true;
        for group in 0..groups {
            let selected = GROUP_AFFINITY {
                Mask: 1,
                Group: group,
                Reserved: [0; 3],
            };
            if groups > 1 && SetThreadGroupAffinity(thread, &selected, std::ptr::null_mut()) == 0 {
                valid = false;
                failure = error("SetThreadGroupAffinity");
                break;
            }
            let (mut idle, mut kernel, mut user) = (zeroed(), zeroed(), zeroed());
            let sampled = GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0;
            if !sampled {
                valid = false;
                failure = error("GetSystemTimes");
                break;
            }
            let Some(next_idle) = result.idle.checked_add(ticks(idle)) else {
                valid = false;
                break;
            };
            let Some(next_kernel) = result.kernel.checked_add(ticks(kernel)) else {
                valid = false;
                break;
            };
            let Some(next_user) = result.user.checked_add(ticks(user)) else {
                valid = false;
                break;
            };
            result.idle = next_idle;
            result.kernel = next_kernel;
            result.user = next_user;
            let processors = GetActiveProcessorCount(group);
            if processors == 0 || processors == u32::MAX {
                valid = false;
                failure = error("GetActiveProcessorCount");
                break;
            }
            count = count.saturating_add(processors);
        }
        let restored =
            groups == 1 || SetThreadGroupAffinity(thread, &original, std::ptr::null_mut()) != 0;
        if !restored {
            return Err(error("SetThreadGroupAffinity(restore)"));
        }
        if valid {
            Ok((result, count))
        } else {
            Err(failure)
        }
    }
}
