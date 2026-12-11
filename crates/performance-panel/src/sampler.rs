//! Thin Win32 source. Every failed API call maps to an unavailable metric.

use crate::model::{CpuCounters, MemoryReading, RawSample, Sampler};
use std::mem::zeroed;
use windows_sys::Win32::System::{
    SystemInformation::{GlobalMemoryStatusEx, GROUP_AFFINITY, MEMORYSTATUSEX},
    Threading::{
        GetActiveProcessorCount, GetActiveProcessorGroupCount, GetCurrentThread, GetSystemTimes,
        GetThreadGroupAffinity, SetThreadGroupAffinity,
    },
};

fn ticks(value: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
}

#[derive(Default)]
pub(crate) struct WindowsSampler;

impl Sampler for WindowsSampler {
    fn sample(&mut self) -> RawSample {
        let cpu = read_cpu();
        let memory = unsafe {
            let mut status: MEMORYSTATUSEX = zeroed();
            status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&mut status) != 0 && status.ullTotalPhys > 0).then_some(
                MemoryReading {
                    total_bytes: status.ullTotalPhys,
                    used_bytes: status.ullTotalPhys.saturating_sub(status.ullAvailPhys),
                },
            )
        };
        RawSample { cpu, memory }
    }
}

/// `GetSystemTimes` is processor-group scoped on large Windows systems. Visit
/// each active group and restore this UI thread's original affinity on every
/// success and error path so CPU utilization remains system-wide.
fn read_cpu() -> Option<CpuCounters> {
    unsafe {
        let thread = GetCurrentThread();
        let mut original: GROUP_AFFINITY = zeroed();
        if GetThreadGroupAffinity(thread, &mut original) == 0 {
            return None;
        }
        let groups = GetActiveProcessorGroupCount();
        if groups == 0 {
            return None;
        }
        let mut result = CpuCounters::default();
        let mut valid = true;
        for group in 0..groups {
            let selected = GROUP_AFFINITY {
                Mask: 1,
                Group: group,
                Reserved: [0; 3],
            };
            if groups > 1 && SetThreadGroupAffinity(thread, &selected, std::ptr::null_mut()) == 0 {
                valid = false;
                break;
            }
            let (mut idle, mut kernel, mut user) = (zeroed(), zeroed(), zeroed());
            let sampled = GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0;
            if !sampled {
                valid = false;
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
            if GetActiveProcessorCount(group) == 0 {
                valid = false;
                break;
            }
        }
        let restored =
            groups == 1 || SetThreadGroupAffinity(thread, &original, std::ptr::null_mut()) != 0;
        (valid && restored).then_some(result)
    }
}
