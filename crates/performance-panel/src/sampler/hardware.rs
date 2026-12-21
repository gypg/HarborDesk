//! Optional native hardware telemetry (CPU clock, GPU clock/power/VRAM, system power).
//! Uses only standard Windows user-mode APIs (`PowrProf.dll`, PDH, and dynamic `nvml.dll`).
//! Missing sensors or drivers fail closed to `None` without fabricating values.

use crate::MemoryReading;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA,
    PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
};

const PROCESSOR_INFORMATION_LEVEL: u32 = 11;
const SYSTEM_BATTERY_STATE_LEVEL: u32 = 5;
const NVML_SUCCESS: i32 = 0;
const NVML_CLOCK_GRAPHICS: u32 = 0;
const NVML_TEMPERATURE_GPU: u32 = 0;
const PDH_FMT_NOCAP100: u32 = 0x8000;
const MAX_PDH_ARRAY_BYTES: usize = 2 * 1024 * 1024;
const HWINFO_MAGIC: u32 = 0x5369_5748; // "HWiS"
const HWINFO_TYPE_TEMP: u32 = 1;
const HWINFO_TYPE_POWER: u32 = 5;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct HardwareReadings {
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

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorPowerInformation {
    number: u32,
    max_mhz: u32,
    current_mhz: u32,
    mhz_limit: u32,
    max_idle_state: u32,
    current_idle_state: u32,
}

#[repr(C)]
struct SystemBatteryState {
    ac_on_line: u8,
    battery_present: u8,
    charging: u8,
    discharging: u8,
    spare1: [u8; 3],
    tag: u8,
    max_capacity: u32,
    remaining_capacity: u32,
    rate: i32,
    estimated_time: u32,
    default_alert1: u32,
    default_alert2: u32,
}

type CallNtPowerInformationFn = unsafe extern "system" fn(
    information_level: u32,
    input_buffer: *const c_void,
    input_buffer_length: u32,
    output_buffer: *mut c_void,
    output_buffer_length: u32,
) -> i32;

struct PowrProf {
    module: HMODULE,
    call_nt_power_info: CallNtPowerInformationFn,
}

impl PowrProf {
    fn open() -> Option<Self> {
        let name: Vec<u16> = "PowrProf.dll\0".encode_utf16().collect();
        let module = unsafe { LoadLibraryW(name.as_ptr()) };
        if module == 0 {
            return None;
        }
        let proc = unsafe { GetProcAddress(module, b"CallNtPowerInformation\0".as_ptr()) };
        let Some(proc) = proc else {
            unsafe { FreeLibrary(module) };
            return None;
        };
        let call_nt_power_info: CallNtPowerInformationFn = unsafe { std::mem::transmute(proc) };
        Some(Self {
            module,
            call_nt_power_info,
        })
    }

    fn read_cpu_clock(&self, processor_count: u32) -> (Option<u32>, Option<u32>) {
        let count = processor_count.clamp(1, 256) as usize;
        let mut info = vec![ProcessorPowerInformation::default(); count];
        let bytes = (count * size_of::<ProcessorPowerInformation>()) as u32;
        let status = unsafe {
            (self.call_nt_power_info)(
                PROCESSOR_INFORMATION_LEVEL,
                null(),
                0,
                info.as_mut_ptr().cast(),
                bytes,
            )
        };
        if status != 0 {
            return (None, None);
        }
        let (mut sum_cur, mut sum_max, mut valid_cur, mut valid_max) = (0u64, 0u64, 0u64, 0u64);
        for item in &info {
            if item.current_mhz > 0 {
                sum_cur += u64::from(item.current_mhz);
                valid_cur += 1;
            }
            if item.max_mhz > 0 {
                sum_max += u64::from(item.max_mhz);
                valid_max += 1;
            }
        }
        let cur = (valid_cur > 0).then(|| (sum_cur / valid_cur) as u32);
        let max = (valid_max > 0).then(|| (sum_max / valid_max) as u32);
        (cur, max)
    }

    fn read_battery_discharge_watts(&self) -> Option<f64> {
        let mut state: SystemBatteryState = unsafe { zeroed() };
        let status = unsafe {
            (self.call_nt_power_info)(
                SYSTEM_BATTERY_STATE_LEVEL,
                null(),
                0,
                (&mut state as *mut SystemBatteryState).cast(),
                size_of::<SystemBatteryState>() as u32,
            )
        };
        if status != 0 || state.battery_present == 0 || state.discharging == 0 {
            return None;
        }
        if state.rate < 0 && state.rate > -500_000 {
            let watts = (-state.rate) as f64 / 1000.0;
            if watts.is_finite() && watts > 0.0 {
                return Some(watts);
            }
        }
        None
    }
}

impl Drop for PowrProf {
    fn drop(&mut self) {
        if self.module != 0 {
            unsafe { FreeLibrary(self.module) };
            self.module = 0;
        }
    }
}

#[derive(Default)]
struct CpuPdhQuery {
    query: isize,
    perf_counter: isize,
    freq_counter: isize,
    energy_counter: isize,
    power_meter_counter: isize,
    warm: bool,
    failed: bool,
}

impl CpuPdhQuery {
    fn is_open(&self) -> bool {
        self.query != 0
    }

    fn close(&mut self) {
        if self.query != 0 {
            unsafe { PdhCloseQuery(self.query) };
        }
        self.query = 0;
        self.perf_counter = 0;
        self.freq_counter = 0;
        self.energy_counter = 0;
        self.power_meter_counter = 0;
        self.warm = false;
    }

    fn reset(&mut self) {
        self.close();
        self.failed = false;
    }

    fn ensure_open(&mut self) -> bool {
        if self.query != 0 {
            return true;
        }
        if self.failed {
            return false;
        }
        let status = unsafe { PdhOpenQueryW(null(), 0, &mut self.query) };
        if status != 0 || self.query == 0 {
            self.failed = true;
            return false;
        }
        let add = |query: isize, path: &str| -> isize {
            let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
            let mut handle = 0isize;
            if unsafe { PdhAddEnglishCounterW(query, wide.as_ptr(), 0, &mut handle) } == 0 {
                handle
            } else {
                0
            }
        };
        self.perf_counter = add(
            self.query,
            "\\Processor Information(_Total)\\% Processor Performance",
        );
        self.freq_counter = add(
            self.query,
            "\\Processor Information(_Total)\\Processor Frequency",
        );
        self.energy_counter = add(self.query, "\\Energy Meter(*)\\Power");
        self.power_meter_counter = add(self.query, "\\Power Meter(_Total)\\Power");
        if self.perf_counter == 0
            && self.freq_counter == 0
            && self.energy_counter == 0
            && self.power_meter_counter == 0
        {
            self.close();
            self.failed = true;
            return false;
        }
        true
    }

    fn read(&mut self) -> (Option<f64>, Option<u32>, Option<f64>, Option<f64>) {
        if !self.ensure_open() {
            return (None, None, None, None);
        }
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            self.close();
            self.failed = true;
            return (None, None, None, None);
        }
        let base_mhz = read_pdh_scalar(self.freq_counter)
            .filter(|v| v.is_finite() && *v > 100.0 && *v < 20_000.0)
            .map(|v| v.round() as u32);
        let power_meter_w = read_pdh_scalar(self.power_meter_counter)
            .filter(|v| v.is_finite() && *v > 0.0 && *v < 2_000_000.0)
            .map(|mw| mw / 1000.0);
        if !self.warm {
            self.warm = true;
            return (None, base_mhz, None, power_meter_w);
        }
        let perf_pct = read_pdh_scalar(self.perf_counter)
            .filter(|v| v.is_finite() && *v > 1.0 && *v < 600.0);
        let cpu_power_w = read_pdh_energy_power_watts(self.energy_counter);
        (perf_pct, base_mhz, cpu_power_w, power_meter_w)
    }
}

impl Drop for CpuPdhQuery {
    fn drop(&mut self) {
        self.close();
    }
}

fn read_pdh_scalar(counter: isize) -> Option<f64> {
    if counter == 0 {
        return None;
    }
    let mut value: PDH_FMT_COUNTERVALUE = unsafe { zeroed() };
    let status = unsafe {
        PdhGetFormattedCounterValue(
            counter,
            PDH_FMT_DOUBLE | PDH_FMT_NOCAP100,
            null_mut(),
            &mut value,
        )
    };
    if status != 0 {
        return None;
    }
    if value.CStatus != PDH_CSTATUS_VALID_DATA && value.CStatus != PDH_CSTATUS_NEW_DATA {
        return None;
    }
    let raw = unsafe { value.Anonymous.doubleValue };
    raw.is_finite().then_some(raw)
}

fn read_pdh_energy_power_watts(counter: isize) -> Option<f64> {
    if counter == 0 {
        return None;
    }
    let (mut bytes, mut count) = (0u32, 0u32);
    let mut status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE | PDH_FMT_NOCAP100,
            &mut bytes,
            &mut count,
            null_mut(),
        )
    };
    if status != PDH_MORE_DATA || bytes == 0 || bytes as usize > MAX_PDH_ARRAY_BYTES {
        return None;
    }
    let slots = (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
    let mut buf: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = vec![unsafe { zeroed() }; slots];
    let capacity = slots * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    let mut supplied = capacity as u32;
    status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE | PDH_FMT_NOCAP100,
            &mut supplied,
            &mut count,
            buf.as_mut_ptr(),
        )
    };
    if status != 0 || count == 0 || supplied as usize > capacity {
        return None;
    }
    let start = buf.as_ptr() as usize;
    let end = start + supplied as usize;
    let mut best_pkg: Option<f64> = None;
    let mut fallback: Option<f64> = None;
    for item in &buf[..(count as usize).min(buf.len())] {
        if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA
            && item.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA
        {
            continue;
        }
        let val = unsafe { item.FmtValue.Anonymous.doubleValue };
        if !val.is_finite() || val <= 0.0 || val > 2_000_000.0 {
            continue;
        }
        let watts = val / 1000.0;
        let addr = item.szName as usize;
        let mut is_pkg = false;
        if addr >= start && addr < end && addr % 2 == 0 {
            let units = ((end - addr) / 2).min(256);
            let slice = unsafe { std::slice::from_raw_parts(item.szName, units) };
            if let Some(len) = slice.iter().position(|&c| c == 0) {
                if let Ok(name) = String::from_utf16(&slice[..len]) {
                    let upper = name.to_ascii_uppercase();
                    is_pkg = upper.contains("PKG")
                        || upper.contains("PACKAGE")
                        || upper.contains("CPU");
                }
            }
        }
        if is_pkg {
            best_pkg = Some(best_pkg.map_or(watts, |prev| prev.max(watts)));
        } else {
            fallback = Some(fallback.map_or(watts, |prev| prev.max(watts)));
        }
    }
    best_pkg.or(fallback)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

type NvmlInitFn = unsafe extern "C" fn() -> i32;
type NvmlShutdownFn = unsafe extern "C" fn() -> i32;
type NvmlDeviceGetCountFn = unsafe extern "C" fn(*mut u32) -> i32;
type NvmlDeviceGetHandleByIndexFn = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type NvmlDeviceGetClockInfoFn = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
type NvmlDeviceGetPowerUsageFn = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type NvmlDeviceGetPowerLimitFn = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type NvmlDeviceGetMemoryInfoFn = unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> i32;
type NvmlDeviceGetTemperatureFn = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
type NvmlDeviceGetFanSpeedFn = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;

struct NvmlSession {
    module: HMODULE,
    device: *mut c_void,
    shutdown: NvmlShutdownFn,
    get_clock: Option<NvmlDeviceGetClockInfoFn>,
    get_max_clock: Option<NvmlDeviceGetClockInfoFn>,
    get_power: Option<NvmlDeviceGetPowerUsageFn>,
    get_power_limit: Option<NvmlDeviceGetPowerLimitFn>,
    get_memory: Option<NvmlDeviceGetMemoryInfoFn>,
    get_temp: Option<NvmlDeviceGetTemperatureFn>,
    get_fan: Option<NvmlDeviceGetFanSpeedFn>,
}

unsafe impl Send for NvmlSession {}

impl NvmlSession {
    fn open() -> Option<Self> {
        let mut candidates = vec!["nvml.dll".to_string()];
        if let Ok(pf) = std::env::var("ProgramFiles") {
            candidates.push(format!("{pf}\\NVIDIA Corporation\\NVSMI\\nvml.dll"));
        }
        let mut module: HMODULE = 0;
        for path in candidates {
            let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
            module = unsafe { LoadLibraryW(wide.as_ptr()) };
            if module != 0 {
                break;
            }
        }
        if module == 0 {
            return None;
        }
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                unsafe { GetProcAddress(module, concat!($name, "\0").as_ptr()) }
                    .map(|p| unsafe { std::mem::transmute::<_, $ty>(p) })
            }};
        }
        let Some(init) = sym!("nvmlInit_v2", NvmlInitFn).or_else(|| sym!("nvmlInit", NvmlInitFn))
        else {
            unsafe { FreeLibrary(module) };
            return None;
        };
        let Some(shutdown) = sym!("nvmlShutdown", NvmlShutdownFn) else {
            unsafe { FreeLibrary(module) };
            return None;
        };
        let Some(get_count) = sym!("nvmlDeviceGetCount_v2", NvmlDeviceGetCountFn)
            .or_else(|| sym!("nvmlDeviceGetCount", NvmlDeviceGetCountFn))
        else {
            unsafe { FreeLibrary(module) };
            return None;
        };
        let Some(get_handle) = sym!("nvmlDeviceGetHandleByIndex_v2", NvmlDeviceGetHandleByIndexFn)
            .or_else(|| sym!("nvmlDeviceGetHandleByIndex", NvmlDeviceGetHandleByIndexFn))
        else {
            unsafe { FreeLibrary(module) };
            return None;
        };
        if unsafe { init() } != NVML_SUCCESS {
            unsafe { FreeLibrary(module) };
            return None;
        }
        let mut count = 0u32;
        if unsafe { get_count(&mut count) } != NVML_SUCCESS || count == 0 {
            unsafe {
                shutdown();
                FreeLibrary(module);
            }
            return None;
        }
        let get_memory = sym!("nvmlDeviceGetMemoryInfo", NvmlDeviceGetMemoryInfoFn);
        let mut chosen: *mut c_void = null_mut();
        let mut best_vram = 0u64;
        for idx in 0..count.min(8) {
            let mut handle: *mut c_void = null_mut();
            if unsafe { get_handle(idx, &mut handle) } != NVML_SUCCESS || handle.is_null() {
                continue;
            }
            if chosen.is_null() {
                chosen = handle;
            }
            if let Some(mem_fn) = get_memory {
                let mut mem = NvmlMemory::default();
                if unsafe { mem_fn(handle, &mut mem) } == NVML_SUCCESS && mem.total > best_vram {
                    best_vram = mem.total;
                    chosen = handle;
                }
            }
        }
        if chosen.is_null() {
            unsafe {
                shutdown();
                FreeLibrary(module);
            }
            return None;
        }
        Some(Self {
            module,
            device: chosen,
            shutdown,
            get_clock: sym!("nvmlDeviceGetClockInfo", NvmlDeviceGetClockInfoFn),
            get_max_clock: sym!("nvmlDeviceGetMaxClockInfo", NvmlDeviceGetClockInfoFn),
            get_power: sym!("nvmlDeviceGetPowerUsage", NvmlDeviceGetPowerUsageFn),
            get_power_limit: sym!("nvmlDeviceGetEnforcedPowerLimit", NvmlDeviceGetPowerLimitFn)
                .or_else(|| sym!("nvmlDeviceGetPowerManagementLimit", NvmlDeviceGetPowerLimitFn)),
            get_memory,
            get_temp: sym!("nvmlDeviceGetTemperature", NvmlDeviceGetTemperatureFn),
            get_fan: sym!("nvmlDeviceGetFanSpeed", NvmlDeviceGetFanSpeedFn),
        })
    }

    fn read(&self, out: &mut HardwareReadings) {
        if let Some(f) = self.get_clock {
            let mut mhz = 0u32;
            if unsafe { f(self.device, NVML_CLOCK_GRAPHICS, &mut mhz) } == NVML_SUCCESS && mhz > 0 {
                out.gpu_freq_mhz = Some(mhz);
            }
        }
        if let Some(f) = self.get_max_clock {
            let mut mhz = 0u32;
            if unsafe { f(self.device, NVML_CLOCK_GRAPHICS, &mut mhz) } == NVML_SUCCESS && mhz > 0 {
                out.gpu_max_freq_mhz = Some(mhz);
            }
        }
        if let Some(f) = self.get_power {
            let mut mw = 0u32;
            if unsafe { f(self.device, &mut mw) } == NVML_SUCCESS && mw > 0 && mw < 2_000_000 {
                out.gpu_power_watts = Some(f64::from(mw) / 1000.0);
            }
        }
        if let Some(f) = self.get_power_limit {
            let mut mw = 0u32;
            if unsafe { f(self.device, &mut mw) } == NVML_SUCCESS && mw > 0 && mw < 2_000_000 {
                out.gpu_power_limit_watts = Some(f64::from(mw) / 1000.0);
            }
        }
        if let Some(f) = self.get_memory {
            let mut mem = NvmlMemory::default();
            if unsafe { f(self.device, &mut mem) } == NVML_SUCCESS && mem.total > 0 {
                out.gpu_vram = Some(MemoryReading {
                    used_bytes: mem.used.min(mem.total),
                    total_bytes: mem.total,
                });
            }
        }
        if let Some(f) = self.get_temp {
            let mut temp = 0u32;
            if unsafe { f(self.device, NVML_TEMPERATURE_GPU, &mut temp) } == NVML_SUCCESS
                && temp > 0
                && temp < 150
            {
                out.gpu_temp_c = Some(temp);
            }
        }
        if let Some(f) = self.get_fan {
            let mut fan = 0u32;
            if unsafe { f(self.device, &mut fan) } == NVML_SUCCESS && fan <= 100 {
                out.gpu_fan_percent = Some(fan);
            }
        }
    }
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct HwInfoHeader {
    signature: u32,
    version: u32,
    revision: u32,
    poll_time: i64,
    offset_sensors: u32,
    size_sensor: u32,
    num_sensors: u32,
    offset_readings: u32,
    size_reading: u32,
    num_readings: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct HwInfoReading {
    reading_type: u32,
    sensor_index: u32,
    reading_id: u32,
    label_orig: [u8; 128],
    label_user: [u8; 128],
    unit: [u8; 16],
    value: f64,
    value_min: f64,
    value_max: f64,
    value_avg: f64,
}

/// Read-only optional integration with HWiNFO64 Shared Memory (`Global\HWiNFO_SENS_SM2`).
/// If the user has HWiNFO64 running with Shared Memory Support enabled, reads real
/// CPU Package Power (W) and CPU Package Temperature (°C) without any driver inside HarborDock.
fn read_hwinfo_cpu_sensors() -> (Option<f64>, Option<u32>) {
    let name: Vec<u16> = "Global\\HWiNFO_SENS_SM2\0".encode_utf16().collect();
    let mapping = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
    if mapping == 0 {
        return (None, None);
    }
    let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0) };
    if view.Value.is_null() {
        unsafe { CloseHandle(mapping) };
        return (None, None);
    }
    let result = unsafe { parse_hwinfo_view(view.Value.cast::<u8>()) };
    unsafe {
        UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.Value });
        CloseHandle(mapping);
    }
    result
}

unsafe fn parse_hwinfo_view(base: *const u8) -> (Option<f64>, Option<u32>) {
    let header = std::ptr::read_unaligned(base.cast::<HwInfoHeader>());
    if header.signature != HWINFO_MAGIC {
        return (None, None);
    }
    let stride = header.size_reading as usize;
    let count = (header.num_readings as usize).min(2048);
    let offset = header.offset_readings as usize;
    if stride < size_of::<HwInfoReading>() || offset < size_of::<HwInfoHeader>() || offset > 4 * 1024 * 1024 {
        return (None, None);
    }
    let mut cpu_power: Option<f64> = None;
    let mut cpu_temp: Option<u32> = None;
    for idx in 0..count {
        let ptr = base.add(offset + idx * stride).cast::<HwInfoReading>();
        let rec = std::ptr::read_unaligned(ptr);
        let rtype = rec.reading_type;
        if rtype != HWINFO_TYPE_POWER && rtype != HWINFO_TYPE_TEMP {
            continue;
        }
        let label_end = rec.label_orig.iter().position(|&b| b == 0).unwrap_or(128);
        let label = String::from_utf8_lossy(&rec.label_orig[..label_end]).to_ascii_lowercase();
        let val = rec.value;
        if !val.is_finite() {
            continue;
        }
        if rtype == HWINFO_TYPE_POWER
            && val > 0.0
            && val < 1000.0
            && label.contains("cpu")
            && (label.contains("package") || label.contains("ppt") || label.contains("power"))
        {
            if label.contains("package") || label.contains("ppt") || cpu_power.is_none() {
                cpu_power = Some(val);
            }
        } else if rtype == HWINFO_TYPE_TEMP
            && val > 5.0
            && val < 140.0
            && label.contains("cpu")
            && (label.contains("package") || label.contains("tdie") || label.contains("tctl") || label.contains("dts"))
        {
            if label.contains("package") || label.contains("tdie") || cpu_temp.is_none() {
                cpu_temp = Some(val.round() as u32);
            }
        }
    }
    (cpu_power, cpu_temp)
}

impl Drop for NvmlSession {
    fn drop(&mut self) {
        if self.module != 0 {
            unsafe {
                (self.shutdown)();
                FreeLibrary(self.module);
            }
            self.module = 0;
        }
    }
}

#[derive(Default)]
pub(super) struct HardwareProbe {
    powrprof: Option<PowrProf>,
    powrprof_attempted: bool,
    cpu_pdh: CpuPdhQuery,
    nvml: Option<NvmlSession>,
    nvml_attempted: bool,
}

impl HardwareProbe {
    pub fn sample(&mut self, processor_count: u32) -> HardwareReadings {
        let mut readings = HardwareReadings::default();

        if !self.powrprof_attempted {
            self.powrprof_attempted = true;
            self.powrprof = PowrProf::open();
        }
        let (nt_cur_mhz, nt_max_mhz) = self
            .powrprof
            .as_ref()
            .map_or((None, None), |p| p.read_cpu_clock(processor_count));
        let battery_watts = self
            .powrprof
            .as_ref()
            .and_then(PowrProf::read_battery_discharge_watts);

        let (perf_pct, pdh_base_mhz, energy_cpu_watts, acpi_power_watts) = self.cpu_pdh.read();
        let base_mhz = pdh_base_mhz.or(nt_max_mhz).or(nt_cur_mhz);
        let live_mhz = match (base_mhz, perf_pct) {
            (Some(base), Some(pct)) => {
                let effective = (f64::from(base) * pct / 100.0).round();
                if effective.is_finite() && effective >= 100.0 && effective <= 15_000.0 {
                    Some(effective as u32)
                } else {
                    nt_cur_mhz.or(Some(base))
                }
            }
            _ => nt_cur_mhz.or(base_mhz),
        };
        readings.cpu_freq_mhz = live_mhz;
        readings.cpu_base_freq_mhz = base_mhz;
        let (hwinfo_power, hwinfo_temp) = if energy_cpu_watts.is_none() {
            read_hwinfo_cpu_sensors()
        } else {
            (None, None)
        };
        readings.cpu_power_watts = energy_cpu_watts.or(hwinfo_power);
        readings.cpu_temp_c = hwinfo_temp;
        readings.system_power_watts = acpi_power_watts.or(battery_watts);

        if !self.nvml_attempted {
            self.nvml_attempted = true;
            self.nvml = NvmlSession::open();
        }
        if let Some(nvml) = &self.nvml {
            nvml.read(&mut readings);
        }

        readings
    }

    pub fn reset(&mut self) {
        self.cpu_pdh.reset();
        self.nvml = None;
        self.nvml_attempted = false;
        self.powrprof = None;
        self.powrprof_attempted = false;
    }

    pub fn resource_count(&self) -> usize {
        usize::from(self.cpu_pdh.is_open())
            + usize::from(self.nvml.is_some())
            + usize::from(self.powrprof.is_some())
    }
}
