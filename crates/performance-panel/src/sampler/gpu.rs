//! Bounded, aligned PDH wildcard array reads; one RAII query per shared source.
use crate::{GpuEngine, MetricStatus};
use std::{
    mem::{size_of, zeroed},
    ptr::null,
};
use windows_sys::Win32::System::Performance::*;

const MAX_BUFFER: usize = 16 * 1024 * 1024;
const RETRY_MS: u64 = 30_000;
const FORMAT: u32 = PDH_FMT_DOUBLE | 0x8000; // PDH_FMT_NOCAP100

#[derive(Default)]
pub(super) struct GpuQuery {
    query: isize,
    counter: isize,
    warm: bool,
    retry_at: u64,
    failure: MetricStatus,
}
impl GpuQuery {
    pub fn is_open(&self) -> bool {
        self.query != 0
    }
    fn close(&mut self) {
        if self.query != 0 {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
        self.query = 0;
        self.counter = 0;
        self.warm = false;
    }
    pub fn reset(&mut self) {
        self.close();
        self.retry_at = 0;
        self.failure = MetricStatus::Inactive;
    }
    fn fail(
        &mut self,
        now: u64,
        api: &'static str,
        code: u32,
    ) -> (Option<Vec<GpuEngine>>, MetricStatus) {
        self.close();
        self.retry_at = now.saturating_add(RETRY_MS);
        self.failure = MetricStatus::Error { api, code };
        (None, self.failure)
    }
    pub fn read(&mut self, now: u64) -> (Option<Vec<GpuEngine>>, MetricStatus) {
        if self.query == 0 {
            if now < self.retry_at {
                return (None, self.failure);
            }
            let status = unsafe { PdhOpenQueryW(null(), 0, &mut self.query) };
            if status != 0 {
                return self.fail(now, "PdhOpenQueryW", status);
            }
            let path: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage"
                .encode_utf16()
                .chain([0])
                .collect();
            let status =
                unsafe { PdhAddEnglishCounterW(self.query, path.as_ptr(), 0, &mut self.counter) };
            if status != 0 {
                return self.fail(now, "PdhAddEnglishCounterW", status);
            }
        }
        let status = unsafe { PdhCollectQueryData(self.query) };
        if status != 0 {
            return self.fail(now, "PdhCollectQueryData", status);
        }
        if !self.warm {
            self.warm = true;
            return (None, MetricStatus::WarmingUp);
        }
        match read_array(self.counter) {
            Ok(values) => {
                let status = if values.is_empty() {
                    MetricStatus::Unavailable
                } else {
                    MetricStatus::Available
                };
                (Some(values), status)
            }
            Err(MetricStatus::Error { api, code }) => self.fail(now, api, code),
            Err(status) => (None, status),
        }
    }
}
impl Drop for GpuQuery {
    fn drop(&mut self) {
        self.close();
    }
}

fn read_array(counter: isize) -> Result<Vec<GpuEngine>, MetricStatus> {
    let (mut bytes, mut count) = (0u32, 0u32);
    let mut status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            FORMAT,
            &mut bytes,
            &mut count,
            std::ptr::null_mut(),
        )
    };
    if status == 0 && count == 0 {
        return Ok(Vec::new());
    }
    for _ in 0..3 {
        if status != PDH_MORE_DATA {
            return Err(MetricStatus::Error {
                api: "PdhGetFormattedCounterArrayW",
                code: status,
            });
        }
        if bytes == 0 || bytes as usize > MAX_BUFFER {
            return Err(MetricStatus::InvalidData);
        }
        // Elements guarantee alignment for PDH structs; trailing storage holds strings.
        let slots = (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
        let mut buffer: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = vec![unsafe { zeroed() }; slots];
        let capacity = slots * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut supplied = capacity as u32;
        status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                FORMAT,
                &mut supplied,
                &mut count,
                buffer.as_mut_ptr(),
            )
        };
        if status == PDH_MORE_DATA {
            bytes = supplied;
            continue;
        }
        if status != 0 {
            return Err(MetricStatus::Error {
                api: "PdhGetFormattedCounterArrayW",
                code: status,
            });
        }
        if supplied as usize > capacity
            || count as usize > supplied as usize / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
        {
            return Err(MetricStatus::InvalidData);
        }
        let start = buffer.as_ptr() as usize;
        let end = start + supplied as usize;
        let mut values = Vec::with_capacity(count as usize);
        for item in &buffer[..count as usize] {
            if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA
                && item.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA
            {
                continue;
            }
            let address = item.szName as usize;
            if address < start || address >= end || address % 2 != 0 {
                continue;
            }
            let units = ((end - address) / 2).min(1025);
            let name = unsafe { std::slice::from_raw_parts(item.szName, units) };
            let Some(length) = name.iter().position(|&ch| ch == 0) else {
                continue;
            };
            let Ok(name) = String::from_utf16(&name[..length]) else {
                continue;
            };
            values.push(GpuEngine {
                name,
                percent: unsafe { item.FmtValue.Anonymous.doubleValue },
            });
        }
        return Ok(values);
    }
    Err(MetricStatus::Error {
        api: "PdhGetFormattedCounterArrayW(resize)",
        code: PDH_MORE_DATA,
    })
}
