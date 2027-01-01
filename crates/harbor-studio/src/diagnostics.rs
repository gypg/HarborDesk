use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentHealth {
    pub id: String,
    pub name: String,
    pub status: String,
    pub summary: String,
    pub recent_error: String,
    pub advice: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticOverview {
    pub generated_at: String,
    pub ok_count: usize,
    pub info_count: usize,
    pub warn_count: usize,
    pub error_count: usize,
    pub off_count: usize,
    pub process_count: usize,
    pub total_memory_mb: f64,
    pub log_path: String,
    pub recent_error_events: usize,
    pub components: Vec<ComponentHealth>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticExportResult {
    pub path: String,
    pub size_bytes: u64,
    pub issue_count: usize,
    pub summary: String,
    pub overview: DiagnosticOverview,
}

pub fn component_for_rpc_action(action: &str) -> &'static str {
    let low = action.to_ascii_lowercase();
    if low.contains("island") {
        "activity-island"
    } else if low.contains("menubar") {
        "menubar"
    } else if low.contains("dock") {
        "dock"
    } else if low.contains("organizer") || low.contains("desktopitem") {
        "organizer"
    } else if low.contains("taskbar") {
        "taskbar"
    } else if low.contains("desktopicon") {
        "desktop-icons"
    } else if low.contains("widget") || low.contains("moment") {
        "widgets"
    } else if low.contains("livewallpaper") || low.contains("mpv") {
        "wallpaper-live"
    } else if low.contains("online") || low.contains("download") || low.contains("cloudwallpaper") {
        "wallpaper-online"
    } else if low.contains("wallpaper") {
        "wallpaper-storage"
    } else if low.contains("brightness") {
        "brightness"
    } else if low.contains("audio") || low.contains("volume") || low.contains("media") || low.contains("spectrum") {
        "audio-music"
    } else if low.contains("wifi") || low.contains("bluetooth") || low.contains("radio") || low.contains("airplane") {
        "radio"
    } else if low.contains("weather") {
        "weather"
    } else if low.contains("update") || low.contains("release") {
        "updater"
    } else if low.contains("hotkey") {
        "hotkeys"
    } else {
        "studio"
    }
}

fn redact_user_paths(input: &str) -> String {
    let mut text = input.to_string();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            text = text.replace(&profile, "%USERPROFILE%");
        }
    }
    if let Ok(user) = std::env::var("USERNAME") {
        let trimmed = user.trim();
        if trimmed.len() >= 2 {
            let needle = format!("\\Users\\{trimmed}\\");
            text = text.replace(&needle, "\\Users\\%USER%\\");
        }
    }
    text
}

#[cfg(windows)]
fn query_windows_proxy_summary() -> Value {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };

    let subkey: Vec<u16> = OsStr::new(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut hkey: HKEY = 0;
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) } != 0 {
        return json!({ "proxyEnabled": false, "proxyConfigured": false });
    }
    let mut enabled: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let name_en: Vec<u16> = OsStr::new("ProxyEnable")
        .encode_wide()
        .chain(Some(0))
        .collect();
    unsafe {
        RegQueryValueExW(
            hkey,
            name_en.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut enabled as *mut u32 as *mut u8,
            &mut len,
        );
    }
    let mut server_buf = vec![0u16; 256];
    let mut server_bytes = (server_buf.len() * 2) as u32;
    let name_srv: Vec<u16> = OsStr::new("ProxyServer")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let has_srv = unsafe {
        RegQueryValueExW(
            hkey,
            name_srv.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            server_buf.as_mut_ptr() as *mut u8,
            &mut server_bytes,
        )
    } == 0;
    unsafe { RegCloseKey(hkey) };
    let server_str = if has_srv {
        let end = server_buf.iter().position(|&c| c == 0).unwrap_or(server_buf.len());
        String::from_utf16_lossy(&server_buf[..end]).trim().to_string()
    } else {
        String::new()
    };
    let masked = if server_str.contains('@') {
        "[redacted-proxy-with-auth]".to_string()
    } else {
        server_str
    };
    json!({
        "proxyEnabled": enabled != 0,
        "proxyConfigured": !masked.is_empty(),
        "proxyServer": masked,
    })
}

#[cfg(not(windows))]
fn query_windows_proxy_summary() -> Value {
    json!({ "proxyEnabled": false, "proxyConfigured": false })
}

#[cfg(windows)]
fn query_monitors_summary() -> Vec<Value> {
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

    unsafe extern "system" fn cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = &mut *(data as *mut Vec<Value>);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut info) != 0 {
            let r = info.rcMonitor;
            let w = r.right - r.left;
            let h = r.bottom - r.top;
            let mut dx = 96u32;
            let mut dy = 96u32;
            let dpi = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 && dx >= 48 {
                dx
            } else {
                96
            };
            let scale_pct = ((dpi as f64 / 96.0) * 100.0).round() as u32;
            let work = info.rcWork;
            list.push(json!({
                "index": list.len() + 1,
                "primary": (info.dwFlags & 1) != 0,
                "width": w,
                "height": h,
                "origin": [r.left, r.top],
                "rcMonitor": [r.left, r.top, r.right, r.bottom],
                "rcWork": [work.left, work.top, work.right, work.bottom],
                "workInsets": crate::desktop_tools::WorkInsets::from_info(&info),
                "dpi": dpi,
                "scalePercent": scale_pct,
            }));
        }
        1
    }

    let mut out: Vec<Value> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            0,
            std::ptr::null(),
            Some(cb),
            &mut out as *mut Vec<Value> as LPARAM,
        );
    }
    out
}

#[cfg(not(windows))]
fn query_monitors_summary() -> Vec<Value> {
    Vec::new()
}

pub(crate) fn classify_gpu_kind(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    const VIRTUAL_KEYS: &[&str] = &[
        "gameviewer",
        "mumu",
        "parsec",
        "virtual",
        "indirect",
        "spacedesk",
        "mirage",
        "microsoft basic display",
        "oray",
        "sunshine",
        "idd",
    ];
    if VIRTUAL_KEYS.iter().any(|k| lower.contains(k)) {
        return "virtual";
    }
    const DGPU_KEYS: &[&str] = &[
        "nvidia",
        "geforce",
        "rtx",
        "gtx",
        "quadro",
        "radeon rx",
        "radeon pro",
        "arc a",
        "arc b",
    ];
    if DGPU_KEYS.iter().any(|k| lower.contains(k)) {
        return "dgpu";
    }
    const IGPU_KEYS: &[&str] = &[
        "intel",
        "uhd graphics",
        "iris",
        "hd graphics",
        "radeon(tm) graphics",
        "amd radeon graphics",
        "vega",
    ];
    if IGPU_KEYS.iter().any(|k| lower.contains(k)) {
        return "igpu";
    }
    "other"
}

#[cfg(windows)]
fn query_gpu_preference_for_current_exe() -> String {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };
    let Ok(exe) = std::env::current_exe() else {
        return "system_default".to_string();
    };
    let subkey: Vec<u16> = OsStr::new(r"Software\Microsoft\DirectX\UserGpuPreferences")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut hkey: HKEY = 0;
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) } != 0 {
        return "system_default".to_string();
    }
    let val_name: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buf = vec![0u16; 128];
    let mut bytes = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut u8,
            &mut bytes,
        )
    } == 0;
    unsafe { RegCloseKey(hkey) };
    if !ok {
        return "system_default".to_string();
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let raw = String::from_utf16_lossy(&buf[..end]);
    if raw.contains("GpuPreference=1") {
        "power_saving".to_string()
    } else if raw.contains("GpuPreference=2") {
        "high_performance".to_string()
    } else {
        "system_default".to_string()
    }
}

#[cfg(not(windows))]
fn query_gpu_preference_for_current_exe() -> String {
    "system_default".to_string()
}

#[cfg(windows)]
pub fn set_current_exe_gpu_preference(mode: &str) -> Result<String, String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    let exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径：{e}"))?;
    let subkey: Vec<u16> = OsStr::new(r"Software\Microsoft\DirectX\UserGpuPreferences")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut hkey: HKEY = 0;
    let open_rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        )
    };
    if open_rc != 0 {
        return Err(format!("无法写入 Windows GPU 偏好注册表（错误码 {open_rc}）"));
    }
    let val_name: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let normalized = mode.trim().to_ascii_lowercase();
    let res = if normalized == "power_saving" {
        let data: Vec<u16> = OsStr::new("GpuPreference=1;")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let rc = unsafe {
            RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            )
        };
        if rc == 0 {
            Ok("已将 HarborDock 设为「核显节能」渲染偏好（下次重启生效，可显著降低双显卡笔记本掉电并减少游戏监控软件挂钩）".to_string())
        } else {
            Err(format!("写入核显偏好失败（错误码 {rc}）"))
        }
    } else {
        let _ = unsafe { RegDeleteValueW(hkey, val_name.as_ptr()) };
        Ok("已恢复为「系统默认」GPU 调度偏好（下次重启生效）".to_string())
    };
    unsafe { RegCloseKey(hkey) };
    res
}

#[cfg(not(windows))]
pub fn set_current_exe_gpu_preference(_mode: &str) -> Result<String, String> {
    Err("仅 Windows 支持 GPU 偏好配置".into())
}

#[cfg(windows)]
fn detect_overlay_tools_running() -> Vec<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut pids = vec![0u32; 1024];
    let mut bytes_returned = 0u32;
    if unsafe {
        K32EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * std::mem::size_of::<u32>()) as u32,
            &mut bytes_returned,
        )
    } == 0
    {
        return Vec::new();
    }
    let count = (bytes_returned as usize / std::mem::size_of::<u32>()).min(pids.len());
    let mut found: Vec<String> = Vec::new();
    for &pid in &pids[..count] {
        if pid == 0 {
            continue;
        }
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h == 0 {
            continue;
        }
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) };
        unsafe { CloseHandle(h) };
        if ok != 0 && len > 0 {
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            let lower = path.to_ascii_lowercase();
            for (needle, label) in [
                ("gamepp", "游戏加加 (GamePP)"),
                ("rtss.exe", "RivaTuner (RTSS)"),
            ] {
                if lower.contains(needle) && !found.iter().any(|x| x == label) {
                    found.push(label.to_string());
                }
            }
        }
    }
    found
}

#[cfg(windows)]
pub fn query_hardware_environment() -> Value {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW};
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut gpus: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut has_igpu = false;
    let mut has_dgpu = false;
    let mut has_virtual = false;
    let mut push_gpu = |name: String| {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() || seen.iter().any(|s| s.eq_ignore_ascii_case(&trimmed)) {
            return;
        }
        seen.push(trimmed.clone());
        let kind = classify_gpu_kind(&trimmed);
        match kind {
            "igpu" => has_igpu = true,
            "dgpu" => has_dgpu = true,
            "virtual" => has_virtual = true,
            _ => {}
        }
        gpus.push(json!({ "name": trimmed, "kind": kind }));
    };

    if let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
        let mut idx = 0u32;
        while idx < 16 {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(idx) }) else {
                break;
            };
            idx += 1;
            if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                    continue;
                }
                let end = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..end]);
                push_gpu(name);
            }
        }
    }

    for idx in 0..32u32 {
        let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), idx, &mut dd, 0) } == 0 {
            break;
        }
        let end = dd
            .DeviceString
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(dd.DeviceString.len());
        let name = String::from_utf16_lossy(&dd.DeviceString[..end]);
        push_gpu(name);
    }

    let mut sps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    let (has_battery, on_ac, battery_pct) = if unsafe { GetSystemPowerStatus(&mut sps) } != 0 {
        let has_bat = (sps.BatteryFlag & 128) == 0 && sps.BatteryFlag != 255;
        let ac = sps.ACLineStatus == 1;
        let pct = if has_bat && sps.BatteryLifePercent <= 100 {
            Some(sps.BatteryLifePercent)
        } else {
            None
        };
        (has_bat, ac, pct)
    } else {
        (false, true, None)
    };
    let overlay_tools = detect_overlay_tools_running();
    let gpu_pref = query_gpu_preference_for_current_exe();

    json!({
        "isLaptop": has_battery,
        "hasBattery": has_battery,
        "onAcPower": on_ac,
        "batteryPercent": battery_pct,
        "dualGpu": has_igpu && has_dgpu,
        "hasVirtualDisplay": has_virtual,
        "gpus": gpus,
        "overlayToolsRunning": overlay_tools,
        "gpuPreference": gpu_pref,
    })
}

#[cfg(not(windows))]
pub fn query_hardware_environment() -> Value {
    json!({
        "isLaptop": false,
        "hasBattery": false,
        "onAcPower": true,
        "batteryPercent": null,
        "dualGpu": false,
        "hasVirtualDisplay": false,
        "gpus": [],
        "overlayToolsRunning": [],
        "gpuPreference": "system_default",
    })
}

#[cfg(windows)]
fn current_process_memory_mb() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut pmc: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) };
    if ok != 0 {
        (pmc.WorkingSetSize as f64) / (1024.0 * 1024.0)
    } else {
        0.0
    }
}

#[cfg(not(windows))]
fn current_process_memory_mb() -> f64 {
    0.0
}

#[cfg(windows)]
fn probe_activity_island_runtime() -> Value {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsWindowVisible, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_APP,
    };
    const METRICS_MSG: u32 = WM_APP + 0x4d0;
    let cls: Vec<u16> = OsStr::new("HarborDesk.ActivityIsland.v1")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let hwnd = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
    if hwnd == 0 {
        return json!({
            "windowFound": false,
            "responsive": false,
        });
    }
    let visible = unsafe { IsWindowVisible(hwnd) != 0 };
    let mut responsive = true;
    let mut query = |slot_idx: usize| -> Option<usize> {
        let mut res: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                METRICS_MSG,
                slot_idx,
                0,
                SMTO_ABORTIFHUNG,
                120,
                &mut res,
            )
        };
        if ok == 0 {
            responsive = false;
            None
        } else {
            Some(res)
        }
    };
    let wakes = query(0);
    let samples = query(1);
    let paints = query(3);
    let expanded = query(5).map(|v| v != 0);
    let scale_pct = query(6);
    json!({
        "windowFound": true,
        "visible": visible,
        "responsive": responsive,
        "wakes": wakes,
        "samples": samples,
        "paints": paints,
        "expanded": expanded,
        "scalePercent": scale_pct,
    })
}

#[cfg(not(windows))]
fn probe_activity_island_runtime() -> Value {
    json!({ "windowFound": false, "responsive": false })
}

#[cfg(windows)]
fn collect_process_tree_snapshot() -> Value {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE || snap == 0 {
        return json!({
            "processCount": 1,
            "totalWorkingSetMB": (current_process_memory_mb() * 10.0).round() / 10.0,
            "groups": {},
            "processes": [],
        });
    }

    struct RawProc {
        pid: u32,
        ppid: u32,
        name: String,
    }
    let mut all: Vec<RawProc> = Vec::new();
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    if unsafe { Process32FirstW(snap, &mut entry) } != 0 {
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            all.push(RawProc {
                pid: entry.th32ProcessID,
                ppid: entry.th32ParentProcessID,
                name,
            });
            if unsafe { Process32NextW(snap, &mut entry) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snap) };

    let mut harbor_pids: HashSet<u32> = HashSet::new();
    let self_pid = std::process::id();
    harbor_pids.insert(self_pid);
    for p in &all {
        let low = p.name.to_ascii_lowercase();
        if low == "harbordock.exe" || low == "harbordesk.exe" {
            harbor_pids.insert(p.pid);
        }
    }
    let mut tree_pids = harbor_pids.clone();
    for _ in 0..4 {
        let mut added = false;
        for p in &all {
            if !tree_pids.contains(&p.pid) && tree_pids.contains(&p.ppid) {
                let low = p.name.to_ascii_lowercase();
                if low == "msedgewebview2.exe"
                    || low == "mpv.exe"
                    || low == "harbordock.exe"
                    || low == "harbordesk.exe"
                {
                    tree_pids.insert(p.pid);
                    added = true;
                }
            }
        }
        if !added {
            break;
        }
    }

    let read_mem_mb = |pid: u32| -> (f64, f64) {
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid) };
        let h = if h == 0 {
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }
        } else {
            h
        };
        if h == 0 {
            return (0.0, 0.0);
        }
        let mut pmc: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                h,
                (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                pmc.cb,
            )
        };
        unsafe { CloseHandle(h) };
        if ok != 0 {
            (
                pmc.WorkingSetSize as f64 / (1024.0 * 1024.0),
                pmc.PrivateUsage as f64 / (1024.0 * 1024.0),
            )
        } else {
            (0.0, 0.0)
        }
    };

    let mut shell_cnt = 0usize;
    let mut shell_ws = 0.0f64;
    let mut wv_cnt = 0usize;
    let mut wv_ws = 0.0f64;
    let mut mpv_cnt = 0usize;
    let mut mpv_ws = 0.0f64;
    let mut items: Vec<Value> = Vec::new();

    for p in &all {
        let low = p.name.to_ascii_lowercase();
        let role = if harbor_pids.contains(&p.pid) {
            "shell"
        } else if tree_pids.contains(&p.pid) && low == "msedgewebview2.exe" {
            "webview2"
        } else if (tree_pids.contains(&p.pid) || low == "mpv.exe") && low == "mpv.exe" {
            "mpv"
        } else {
            continue;
        };
        let (ws, priv_mb) = read_mem_mb(p.pid);
        match role {
            "shell" => {
                shell_cnt += 1;
                shell_ws += ws;
            }
            "webview2" => {
                wv_cnt += 1;
                wv_ws += ws;
            }
            "mpv" => {
                mpv_cnt += 1;
                mpv_ws += ws;
            }
            _ => {}
        }
        items.push(json!({
            "pid": p.pid,
            "ppid": p.ppid,
            "name": p.name,
            "role": role,
            "workingSetMB": (ws * 10.0).round() / 10.0,
            "privateMB": (priv_mb * 10.0).round() / 10.0,
        }));
    }

    let total_ws = shell_ws + wv_ws + mpv_ws;
    json!({
        "processCount": items.len(),
        "totalWorkingSetMB": (total_ws * 10.0).round() / 10.0,
        "groups": {
            "shell": { "count": shell_cnt, "workingSetMB": (shell_ws * 10.0).round() / 10.0 },
            "webview2": { "count": wv_cnt, "workingSetMB": (wv_ws * 10.0).round() / 10.0 },
            "mpv": { "count": mpv_cnt, "workingSetMB": (mpv_ws * 10.0).round() / 10.0 },
        },
        "processes": items,
    })
}

#[cfg(not(windows))]
fn collect_process_tree_snapshot() -> Value {
    json!({
        "processCount": 1,
        "totalWorkingSetMB": 0.0,
        "groups": {},
        "processes": [],
    })
}

fn inspect_config_files() -> Vec<Value> {
    let local_root = harbor_app_preferences::local_app_data_from_env()
        .map(|p| p.join("HarborDesk"));
    let data_root = harbor_app_preferences::resolve_data_root_from_env();

    let mut targets: Vec<(&str, PathBuf)> = Vec::new();
    if let Some(ref lr) = local_root {
        for name in ["shell-state.json", "Preferences/application.json", "Preferences/data-root.json",
            "island-tools.json", "InteractiveDock/dock-pins-v3.json"] {
            targets.push((name, lr.join(name)));
        }
        targets.push(("glass-widgets-state.json", crate::widget_store::widget_path(data_root.as_ref().unwrap_or(lr), lr)));
    }
    if let Some(ref dr) = data_root {
        for name in ["Wallpaper/storage_config.json", "Wallpaper/download_tasks.json",
            "Wallpaper/imported_wallpapers.json", "Wallpaper/online_favorites.json", "Wallpaper/online_names.json"] {
            targets.push((name, dr.join(name)));
        }
    }

    let mut out = Vec::new();
    for (label, path) in targets {
        match std::fs::metadata(&path) {
            Err(_) => {
                out.push(json!({
                    "name": label,
                    "exists": false,
                    "valid": true,
                    "sizeBytes": 0,
                    "error": "",
                }));
            }
            Ok(meta) => {
                let size = meta.len();
                let (valid, err) = if size > 4 * 1024 * 1024 {
                    (false, format!("文件异常过大（{size} 字节）"))
                } else {
                    match std::fs::read_to_string(&path) {
                        Ok(raw) => {
                            let clean = raw.trim_start_matches('\u{feff}');
                            match serde_json::from_str::<Value>(clean) {
                                Ok(_) => (true, String::new()),
                                Err(e) => (false, format!("JSON 解析失败：{e}")),
                            }
                        }
                        Err(e) => (false, format!("读取失败：{e}")),
                    }
                };
                out.push(json!({
                    "name": label,
                    "exists": true,
                    "valid": valid,
                    "sizeBytes": size,
                    "error": redact_user_paths(&err),
                }));
            }
        }
    }
    out
}

fn timestamp_compact() -> (String, String) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        let file_ts = format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        );
        let human_ts = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        );
        (file_ts, human_ts)
    }
    #[cfg(not(windows))]
    {
        ("20260101-000000".to_string(), "2026-01-01 00:00:00".to_string())
    }
}

fn default_export_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let desktop = PathBuf::from(profile).join("Desktop");
        if desktop.is_dir() {
            return desktop;
        }
    }
    harbor_app_preferences::resolve_data_root_from_env()
        .map(|r| r.join("Diagnostics"))
        .unwrap_or_else(std::env::temp_dir)
}

fn status_label(code: &str) -> &'static str {
    match code {
        "error" => "异常",
        "warn" => "警告",
        "info" => "提示",
        "off" => "未启用",
        _ => "正常",
    }
}

fn worst_status(a: &'static str, b: &'static str) -> &'static str {
    let rank = |s: &str| match s {
        "error" => 4,
        "warn" => 3,
        "info" => 2,
        "ok" => 1,
        _ => 0,
    };
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

fn log_summary_for(
    map: &BTreeMap<String, harbor_app_preferences::runtime_log::ComponentLogSummary>,
    keys: &[&str],
) -> (usize, usize, String) {
    let mut errs = 0usize;
    let mut warns = 0usize;
    let mut latest = String::new();
    for k in keys {
        if let Some(s) = map.get(*k) {
            errs += s.error_count + s.panic_count;
            warns += s.warn_count;
            if !s.last_message.is_empty() {
                latest = format!("[{}] {} {}", s.last_level, s.last_timestamp, s.last_message);
            }
        }
    }
    (errs, warns, latest)
}

struct DiagnosticBundle {
    markdown: String,
    issue_count: usize,
    overview: DiagnosticOverview,
}

fn build_diagnostic_bundle(state: &Value, live_probe: bool) -> DiagnosticBundle {
    let (_, human_ts) = timestamp_compact();
    let app = &state["app"];
    let wp = &state["wallpapers"];
    let storage = &wp["storage"];
    let live = &wp["liveWallpaper"];
    let online = &wp["online"];
    let downloads = &wp["downloads"];
    let scan = &wp["scan"];
    let taskbar = &state["taskbar"];
    let desktop_icons = &state["desktopIcons"];
    let dock = &state["dock"];
    let island = &state["activityIsland"];
    let menubar = &state["menuBar"];
    let audio = &state["audio"];
    let brightness = &state["brightness"];
    let radio = &state["radio"];
    let music = &state["music"];
    let weather = &state["weather"];
    let telemetry = &state["telemetry"];
    let hotkeys = &state["hotkeys"];
    let update = &state["update"];
    let widget_prefs = &state["widgetPrefs"];

    let monitors = query_monitors_summary();
    let proxy = query_windows_proxy_summary();
    let mem_mb = current_process_memory_mb();
    let hw_env = state
        .get("hardwareEnv")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(query_hardware_environment);
    let island_probe = if live_probe {
        probe_activity_island_runtime()
    } else {
        json!({ "windowFound": island["running"].as_bool().unwrap_or(false), "responsive": true })
    };
    let proc_tree = if live_probe {
        collect_process_tree_snapshot()
    } else {
        json!({
            "processCount": 1,
            "totalWorkingSetMB": (mem_mb * 10.0).round() / 10.0,
            "groups": {},
            "processes": []
        })
    };
    let config_files = if live_probe {
        inspect_config_files()
    } else {
        Vec::new()
    };
    let recent_logs = if live_probe {
        harbor_app_preferences::runtime_log::read_recent_entries(160)
    } else {
        Vec::new()
    };
    let session_logs: Vec<_> = recent_logs.iter()
        .filter(|entry| harbor_app_preferences::runtime_log::from_current_session(entry))
        .cloned().collect();
    let other_panics = recent_logs.iter().filter(|entry| entry.level == "PANIC"
        && !harbor_app_preferences::runtime_log::from_current_session(entry)).count();
    let log_by_comp = harbor_app_preferences::runtime_log::summarize_by_component(&session_logs);
    let recent_error_events = session_logs
        .iter()
        .filter(|e| matches!(e.level.as_str(), "ERROR" | "PANIC"))
        .count();

    let mut findings: Vec<(&'static str, String, String)> = Vec::new();
    let mut components: Vec<ComponentHealth> = Vec::new();

    // Global runtime / GPU checks
    let wv2 = app["webview2Version"].as_str().unwrap_or("");
    if wv2.is_empty() || wv2 == "missing" {
        findings.push((
            "异常",
            "未检测到 WebView2 Runtime".to_string(),
            "请安装 Microsoft Edge WebView2 Runtime（Evergreen）以启用主控台、桌面组件和兼容模式动态壁纸。".to_string(),
        ));
    }
    let dual_gpu = hw_env["dualGpu"].as_bool().unwrap_or(false);
    let is_laptop = hw_env["isLaptop"].as_bool().unwrap_or(false)
        || hw_env["hasBattery"].as_bool().unwrap_or(false);
    let gpu_pref = hw_env["gpuPreference"].as_str().unwrap_or("system_default");
    let overlays: Vec<&str> = hw_env["overlayToolsRunning"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if dual_gpu && !overlays.is_empty() && gpu_pref != "power_saving" {
        findings.push((
            "提示",
            format!(
                "检测到双显卡环境且后台运行 {}，当前 HarborDock 未锁定核显节能",
                overlays.join(" / ")
            ),
            "建议在「系统设置 → 性能与游戏」开启「核显节能渲染偏好」，可减少独显唤醒耗电并规避监控浮层挂钩。".to_string(),
        ));
    }

    // 1. Dock 栏
    {
        let running = dock["running"].as_bool().unwrap_or(true);
        let visible = dock["visible"].as_bool().unwrap_or(false);
        let edge = dock["edge"]
            .as_str()
            .or_else(|| dock["position"].as_str())
            .unwrap_or("bottom");
        let mat = dock["material"].as_str().unwrap_or("liquid-glass");
        let (errs, warns, latest) = log_summary_for(&log_by_comp, &["dock"]);
        let mut st = if !running {
            "warn"
        } else if !visible {
            "info"
        } else {
            "ok"
        };
        let mut advice = String::new();
        if !running {
            advice = "Dock 主进程未检测到运行，可重新启动 HarborDock.exe。".to_string();
            findings.push(("警告", "Dock 栏进程未在运行".to_string(), advice.clone()));
        } else if !visible {
            advice = "Dock 当前已隐藏，可通过托盘图标或全局热键重新显示。".to_string();
        }
        if errs > 0 {
            st = worst_status(st, "warn");
            if advice.is_empty() {
                advice = "近期日志存在 Dock 报错，请结合底部运行日志定位。".to_string();
            }
        }
        components.push(ComponentHealth {
            id: "dock".into(),
            name: "Dock 栏".into(),
            status: st.into(),
            summary: format!(
                "运行={} · 可见={} · 位置={} · 材质={} · 置顶={}{}",
                running,
                visible,
                edge,
                mat,
                dock["topmost"].as_bool().unwrap_or(false),
                if warns + errs > 0 {
                    format!(" · 日志告警/错 {warns}/{errs}")
                } else {
                    String::new()
                }
            ),
            recent_error: latest,
            advice,
        });
    }

    // 2. 顶部灵动岛
    {
        let running = island["running"].as_bool().unwrap_or(false);
        let win_found = island_probe["windowFound"].as_bool().unwrap_or(false);
        let responsive = island_probe["responsive"].as_bool().unwrap_or(true);
        let shape = island["shape"].as_str().unwrap_or("capsule");
        let mat = island["material"].as_str().unwrap_or("obsidian");
        let auto_hide = island["autoHide"].as_bool().unwrap_or(true);
        let show_bat = island["showBattery"].as_bool().unwrap_or(true);
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["activity-island"]);
        let mut st = if !running && !win_found {
            "off"
        } else if running && !win_found {
            "warn"
        } else if win_found && !responsive {
            "error"
        } else {
            "ok"
        };
        let mut advice = String::new();
        if running && !win_found {
            advice = "灵动岛已启用，尚未找到窗口，请稍后重新检查。".into();
            findings.push(("警告", "未检测到灵动岛窗口".into(), advice.clone()));
        } else if win_found && !responsive {
            advice = "灵动岛窗口无响应（120ms 探测超时），建议在 Studio 关闭并重开灵动岛，并附底部日志反馈。".to_string();
            findings.push(("异常", "顶部灵动岛窗口无响应".to_string(), advice.clone()));
        } else if is_laptop && running && auto_hide && taskbar["fullyHidden"].as_bool().unwrap_or(false) {
            st = worst_status(st, "info");
            advice = "笔记本已隐藏系统任务栏且灵动岛开启了空闲隐去，若需随时抬头看电量，建议关闭「空闲自动贴顶隐去」。".to_string();
        }
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        let paints_str = island_probe["paints"]
            .as_u64()
            .map(|p| format!(" · 重绘 {p}"))
            .unwrap_or_default();
        components.push(ComponentHealth {
            id: "activity-island".into(),
            name: "顶部灵动岛".into(),
            status: st.into(),
            summary: if running && !win_found {
                "已启用 · 未找到窗口".into()
            } else if win_found {
                format!(
                    "运行中 · 响应={} · 形态={}/{} · 缩放={}% · 自动隐去={} · 电量胶囊={}{}",
                    responsive,
                    shape,
                    mat,
                    island["scalePercent"].as_u64().unwrap_or(100),
                    auto_hide,
                    show_bat,
                    paints_str
                )
            } else {
                "未开启".into()
            },
            recent_error: latest,
            advice,
        });
    }

    // 3. 顶部菜单栏
    {
        let enabled = menubar["enabled"].as_bool().unwrap_or(false);
        let running = menubar["running"].as_bool().unwrap_or(false);
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["menubar"]);
        let (mut st, mut advice) = if enabled && !running {
            let msg = "菜单栏配置为开启但未检测到运行进程，可在「桌面美化 → 顶部菜单栏」重新开关一次。".to_string();
            findings.push(("警告", "顶部菜单栏已启用但进程未存活".to_string(), msg.clone()));
            ("warn", msg)
        } else if running {
            ("ok", String::new())
        } else {
            ("off", String::new())
        };
        if errs > 0 {
            st = worst_status(st, "warn");
            if advice.is_empty() {
                advice = "菜单栏存在近期错误日志。".to_string();
            }
        }
        components.push(ComponentHealth {
            id: "menubar".into(),
            name: "顶部菜单栏".into(),
            status: st.into(),
            summary: format!("配置开启={} · 运行中={}", enabled, running),
            recent_error: latest,
            advice,
        });
    }

    // 4. 桌面小组件
    let widgets_arr = state["widgets"].as_array().cloned().unwrap_or_default();
    let running_widgets: Vec<String> = widgets_arr
        .iter()
        .filter(|w| w["running"].as_bool() == Some(true))
        .filter_map(|w| w["title"].as_str().map(ToString::to_string))
        .collect();
    {
        let saved_open = widget_prefs["savedOpenCount"].as_u64().unwrap_or(0) as usize;
        let auto_restore = widget_prefs["autoRestore"].as_bool().unwrap_or(false);
        let (errs, _, latest) = log_summary_for(
            &log_by_comp,
            &[
                "widgets", "clock", "calendar", "weather", "todo", "almanac", "performance",
                "spectrum", "pomodoro", "moments", "countdown-days", "recurring",
            ],
        );
        let mut st = if wv2.is_empty() || wv2 == "missing" {
            "error"
        } else if running_widgets.is_empty() {
            "ok"
        } else {
            "ok"
        };
        let mut advice = String::new();
        if errs > 0 {
            st = worst_status(st, "warn");
            advice = "桌面组件近期存在错误日志，请核对底部日志中的具体组件名。".to_string();
        }
        components.push(ComponentHealth {
            id: "widgets".into(),
            name: "桌面小组件".into(),
            status: st.into(),
            summary: format!(
                "已运行 {} / {} 个{} · 启动恢复={}（已记录 {} 个）",
                running_widgets.len(),
                widgets_arr.len(),
                if running_widgets.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", running_widgets.join("、"))
                },
                auto_restore,
                saved_open
            ),
            recent_error: latest,
            advice,
        });
    }

    // 5. 桌面整理收纳盒
    {
        let boxes = state["organizerBoxes"].as_array().cloned().unwrap_or_default();
        let box_running = boxes
            .iter()
            .filter(|b| b["running"].as_bool() == Some(true))
            .count();
        let total_items: usize = boxes
            .iter()
            .map(|b| b["count"].as_u64().unwrap_or(0) as usize)
            .sum();
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["organizer"]);
        let mut st = if box_running > 0 { "ok" } else { "off" };
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        components.push(ComponentHealth {
            id: "organizer".into(),
            name: "桌面整理收纳盒".into(),
            status: st.into(),
            summary: format!(
                "收纳盒 {} 个（运行中 {} 个，收纳 {} 项）",
                boxes.len(),
                box_running,
                total_items
            ),
            recent_error: latest,
            advice: String::new(),
        });
    }

    // 6. 任务栏与桌面图标
    {
        let tb_enabled = taskbar["enabled"].as_bool().unwrap_or(false);
        let tb_hidden = taskbar["fullyHidden"].as_bool().unwrap_or(false);
        let tb_effect = taskbar["effect"].as_str().unwrap_or("default");
        let icons_hidden = desktop_icons["hidden"].as_bool().unwrap_or(false);
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["taskbar", "desktop-icons", "desktop-recovery"]);
        let mut st = "ok";
        let mut advice = String::new();
        if tb_hidden && !dock["visible"].as_bool().unwrap_or(true) {
            st = "warn";
            advice = "系统任务栏已完全隐藏且 Dock 不可见，可能导致操作不便，建议在「任务栏与桌面」恢复任务栏或显示 Dock。".to_string();
            findings.push(("警告", "任务栏已完全隐藏且 Dock 当前不可见".to_string(), advice.clone()));
        }
        if icons_hidden {
            st = worst_status(st, "info");
            let msg = match desktop_icons["managedBy"].as_str() {
                Some("manual") => "已保存手动隐藏偏好。退出时恢复，下一次启动重新隐藏。",
                Some("organizer") => "图标由收纳功能隐藏，关闭收纳浮窗或退出时恢复。",
                Some("idle") => "图标因空闲自动隐藏，恢复操作或退出时显示。",
                _ => "未找到 HarborDock 的隐藏记录。若希望显示，请在「桌面美化 → 桌面与任务栏 → 图标显隐」开启桌面图标。",
            }.to_string();
            findings.push(("信息", "桌面图标当前处于隐藏状态".to_string(), msg.clone()));
            if advice.is_empty() {
                advice = msg;
            }
        }
        if (!tb_enabled && taskbar["systemAutoHide"] == true)
            || desktop_icons["systemHidden"] == true
        {
            st = worst_status(st, "info");
            let msg = "如果开机后希望两者都可见，请在首页选择「恢复系统桌面 → 全部显示」。";
            findings.push(("信息", "Windows 自身仍有隐藏设置".to_string(), msg.to_string()));
            if advice.is_empty() {
                advice = msg.to_string();
            }
        }
        if app["autostartKnown"] == false || app["autostartDisabledByWindows"] == true {
            st = worst_status(st, "warn");
            let reason = if app["autostartKnown"] == false { "无法核实开机启动设置" } else { "Windows 已禁用开机启动" };
            findings.push(("警告", reason.into(), "在 Windows 的「设置 → 应用 → 启动」中检查 HarborDock。".into()));
        } else if app["autostartCommandMismatch"] == true {
            st = worst_status(st, "warn");
            findings.push(("警告", "开机启动命令与当前程序不一致".into(),
                "请在任务管理器的「启动应用」中核对 HarborDock，确认登录时是否运行了另一份程序。".into()));
        } else if app["autostartRequested"] == true && app["autostartRegistered"] == false {
            st = worst_status(st, "warn");
            findings.push(("警告", "已保存启动偏好，但启动项不存在".into(), "在应用设置中重新打开「开机自动启动」。".into()));
        }
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        components.push(ComponentHealth {
            id: "taskbar-desktop".into(),
            name: "任务栏与桌面图标".into(),
            status: st.into(),
            summary: format!(
                "WinBuild={} · 美化={}({}) · 完全隐藏={} · 桌面图标隐藏={}",
                taskbar["windowsBuild"].as_u64().unwrap_or(0),
                tb_enabled,
                tb_effect,
                tb_hidden,
                icons_hidden
            ),
            recent_error: latest,
            advice,
        });
    }

    // 7. 动态壁纸与本地库
    let pref_engine = storage["playbackEngine"].as_str().unwrap_or("auto");
    let mpv_avail = storage["mpvAvailable"].as_bool().unwrap_or(false);
    let free_gb = storage["freeBytes"].as_u64().unwrap_or(0) as f64 / (1024.0 * 1024.0 * 1024.0);
    {
        let live_active = live["active"].as_bool().unwrap_or(false);
        let actual_eng = live["engine"].as_str().unwrap_or("none");
        let pause_label = if live_active { live["pauseLabel"].as_str().unwrap_or("播放中") } else { "未播放" };
        let mpv_inst_stage = storage["mpvInstall"]["stage"].as_str().unwrap_or("idle");
        let mpv_inst_err = storage["mpvInstall"]["error"].as_str().unwrap_or("");
        let stale_parts = scan["stalePartFiles"].as_u64().unwrap_or(0);
        let local_label = if scan["scannedAt"].as_u64().unwrap_or(0) > 0 {
            format!("本地 {} 项", wp["localCount"].as_u64().unwrap_or(0))
        } else {
            "待打开图库".to_string()
        };
        let (errs, warns, latest) =
            log_summary_for(&log_by_comp, &["wallpaper-live", "wallpaper-storage"]);
        let mut st = "ok";
        let mut advice = String::new();
        if let Some(error) = storage["error"].as_str().filter(|error| !error.is_empty()) {
            st = "warn";
            advice = "请在壁纸中心重新选择可写的壁纸库目录。".into();
            findings.push(("警告", redact_user_paths(error), advice.clone()));
        }
        if pref_engine == "mpv" && !mpv_avail {
            st = worst_status(st, "info");
            let msg = "播放将自动回退至 WebView2（仅支持 H.264/WebM/GIF）。如需解码 H.265/MKV，请在壁纸中心点击「一键下载官方解码组件」或手动指定 mpv.exe。".to_string();
            findings.push((
                "提示",
                "动态壁纸已设为「mpv 硬解」，但本机未找到 mpv.exe".to_string(),
                msg.clone(),
            ));
            advice = msg;
        }
        if !mpv_inst_err.is_empty() || mpv_inst_stage == "error" {
            st = worst_status(st, "warn");
            let msg = format!("mpv 解码组件安装失败：{}", redact_user_paths(mpv_inst_err));
            findings.push((
                "警告",
                msg.clone(),
                "请检查网络连接或系统代理后重试「一键下载官方解码组件」，或手动指定本地 mpv.exe。".to_string(),
            ));
            advice = msg;
        }
        if free_gb > 0.0 && free_gb < 10.0 {
            st = worst_status(st, "warn");
            let msg = "建议在壁纸中心点击「更改存放目录」，切换到剩余空间充足的非系统盘。".to_string();
            findings.push(("警告", format!("壁纸存放盘剩余空间偏低（{free_gb:.1} GB）"), msg.clone()));
            if advice.is_empty() {
                advice = msg;
            }
        }
        if storage["isSystemDrive"].as_bool().unwrap_or(false) {
            st = worst_status(st, "info");
            findings.push((
                "提示",
                "壁纸库当前位于系统盘".to_string(),
                "若电脑有其他大容量数据盘，建议在壁纸中心切换存放目录以减少系统盘占用。".to_string(),
            ));
        }
        if stale_parts > 0 {
            st = worst_status(st, "info");
            findings.push((
                "提示",
                format!("壁纸目录存在 {stale_parts} 个未完成的 .part 临时文件"),
                "可在壁纸中心「下载中心」继续或取消任务，或清理孤立 .part 残留。".to_string(),
            ));
        }
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        components.push(ComponentHealth {
            id: "wallpaper-live".into(),
            name: "动态壁纸与本地库".into(),
            status: st.into(),
            summary: format!(
                "偏好={pref_engine} · mpv可用={mpv_avail} · 播放={live_active}({actual_eng}/{pause_label}) · {local_label} · {} 盘余 {free_gb:.1}GB{}",
                storage["driveLetter"].as_str().unwrap_or("--"),
                if warns + errs > 0 { format!(" · 日志告警/错 {warns}/{errs}") } else { String::new() }
            ),
            recent_error: latest,
            advice,
        });
    }

    // 8. 在线壁纸与下载中心
    {
        let online_cnt = online["items"].as_array().map(|a| a.len()).unwrap_or(0);
        let online_err = online["error"].as_str().unwrap_or("").trim();
        let dl_err = online["download"]["error"].as_str().unwrap_or("").trim();
        let tasks = downloads["tasks"].as_array().cloned().unwrap_or_default();
        let failed_tasks: Vec<String> = tasks
            .iter()
            .filter(|task| matches!(task["status"].as_str(), Some("failed" | "error")))
            .map(|t| {
                format!(
                    "{}: {}",
                    t["title"].as_str().unwrap_or("未命名"),
                    redact_user_paths(t["error"].as_str().unwrap_or("失败"))
                )
            })
            .collect();
        let active_tasks = tasks
            .iter()
            .filter(|t| matches!(t["status"].as_str(), Some("downloading" | "queued")))
            .count();
        let waiting = tasks.iter().filter(|task| task["status"] == "downloading")
            .filter_map(|task| task["stage"].as_str().filter(|stage| !stage.is_empty()).map(redact_user_paths))
            .collect::<Vec<_>>();
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["wallpaper-online", "wallpaper-download"]);
        let mut st = "ok";
        let mut advice = String::new();
        if !waiting.is_empty() {
            st = "info";
            advice = "正在等待来源响应，可在下载中心查看尝试次数、暂停或取消任务。".into();
        }
        if !online_err.is_empty() {
            st = worst_status(st, "warn");
            let msg = "请检查网络连接或系统代理配置，并在「在线壁纸」页点击「刷新」重试。".to_string();
            findings.push((
                "警告",
                format!("最近一次在线壁纸拉取失败：{}", redact_user_paths(online_err)),
                msg.clone(),
            ));
            advice = msg;
        }
        if !dl_err.is_empty() {
            st = worst_status(st, "warn");
            let msg = "若提示返回网页或超时，说明源站临时限流或网络波动，可换一条壁纸或稍后重试。".to_string();
            findings.push((
                "警告",
                format!("最近一次壁纸任务：{}", redact_user_paths(dl_err)),
                msg.clone(),
            ));
            if advice.is_empty() {
                advice = msg;
            }
        }
        if !failed_tasks.is_empty() {
            st = worst_status(st, "warn");
            let msg = format!("下载中心有 {} 个失败任务：{}", failed_tasks.len(), failed_tasks.join("；"));
            findings.push((
                "警告",
                msg.clone(),
                "可在壁纸中心「下载中心」点击重试，或检查系统代理与目标站点连通性。".to_string(),
            ));
            if advice.is_empty() {
                advice = msg;
            }
        }
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        components.push(ComponentHealth {
            id: "wallpaper-online".into(),
            name: "在线壁纸与下载中心".into(),
            status: st.into(),
            summary: format!(
                "已加载 {online_cnt} 项 · 队列 {active_tasks} 活动中 / {} 失败 · 系统代理={}{}",
                failed_tasks.len(),
                proxy["proxyEnabled"].as_bool().unwrap_or(false),
                if waiting.is_empty() { String::new() } else { format!(" · {}", waiting.join("；")) }
            ),
            recent_error: if !online_err.is_empty() {
                redact_user_paths(online_err)
            } else if !dl_err.is_empty() {
                redact_user_paths(dl_err)
            } else if let Some(task) = failed_tasks.first() {
                task.clone()
            } else {
                latest
            },
            advice,
        });
    }

    // 9. 音频、频谱与 Melos 融合
    {
        let avail = audio["available"].as_bool().unwrap_or(true);
        let dev_name = audio["deviceName"].as_str().unwrap_or("未识别");
        let vol = audio["volume"].as_u64().unwrap_or(0);
        let muted = audio["muted"].as_bool().unwrap_or(false);
        let sess_cnt = audio["sessions"].as_array().map(|a| a.len()).unwrap_or(0);
        let tracks_cnt = music["tracks"].as_array().map(|a| a.len()).unwrap_or(0);
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["audio-music", "spectrum"]);
        let mut st = if !audio.is_null() && !avail { "warn" } else { "ok" };
        let mut advice = String::new();
        if !audio.is_null() && !avail {
            advice = "未获取到默认 WASAPI 音频设备，请检查 Windows 音频服务（Audiosrv）与输出设备连接。".to_string();
            findings.push(("警告", "系统音频主控（WASAPI）不可用".to_string(), advice.clone()));
        }
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        components.push(ComponentHealth {
            id: "audio-music".into(),
            name: "音频与 Melos 音乐融合".into(),
            status: st.into(),
            summary: format!(
                "可用={avail} · 输出={dev_name} · 音量={vol}%{} · 应用会话 {sess_cnt} 个 · 本地曲库 {tracks_cnt} 首",
                if muted { "(静音)" } else { "" }
            ),
            recent_error: latest,
            advice,
        });
    }

    // 10. 屏幕亮度控制
    {
        let has_obj = brightness.is_object();
        let avail = brightness["available"].as_bool().unwrap_or(false);
        let pct = brightness["value"]
            .as_u64()
            .or_else(|| brightness["percent"].as_u64());
        let backend = brightness["backend"]
            .as_str()
            .or_else(|| brightness["method"].as_str())
            .unwrap_or(if avail { "ok" } else { "none" });
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["brightness"]);
        let mut st = if !has_obj {
            "off"
        } else if avail {
            "ok"
        } else if is_laptop {
            "warn"
        } else {
            "info"
        };
        let mut advice = String::new();
        if has_obj && !avail && is_laptop {
            advice = "笔记本内置屏亮度通道（WMI/DDC）读取失败，可能是独显直连或显卡驱动未暴露 WmiMonitorBrightnessMethods，建议检查显卡驱动或以相同会话权限运行。".to_string();
            findings.push(("警告", "笔记本屏幕亮度调节通道不可用".to_string(), advice.clone()));
        } else if has_obj && !avail {
            advice = "外接显示器需开启 OSD 中的 DDC/CI 开关后才支持软件调光。".to_string();
        }
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        components.push(ComponentHealth {
            id: "brightness".into(),
            name: "屏幕亮度控制".into(),
            status: st.into(),
            summary: if avail {
                format!("可用（后端={backend}，当前 {}%）", pct.unwrap_or(0))
            } else if has_obj {
                format!("不可用（后端={backend}）")
            } else {
                "未采样".into()
            },
            recent_error: latest,
            advice,
        });
    }

    // 11. Wi-Fi 与蓝牙
    {
        let has_obj = radio.is_object();
        let wifi_avail = radio["wifi"]["available"].as_bool().unwrap_or(false);
        let wifi_on = radio["wifi"]["enabled"].as_bool().unwrap_or(false);
        let wifi_ssid = radio["wifi"]["connectedSsid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("未连接");
        let bt_avail = radio["bluetooth"]["available"].as_bool().unwrap_or(false);
        let bt_on = radio["bluetooth"]["enabled"].as_bool().unwrap_or(false);
        let bt_conn = radio["bluetooth"]["connectedCount"].as_u64().unwrap_or(0);
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["radio"]);
        let mut st = if !has_obj {
            "off"
        } else if is_laptop && !wifi_avail && !bt_avail {
            "warn"
        } else {
            "ok"
        };
        let mut advice = String::new();
        if has_obj && is_laptop && !wifi_avail && !bt_avail {
            advice = "笔记本未检测到 Wi-Fi 与蓝牙无线电接口，请检查 WLAN AutoConfig 服务、蓝牙支持服务或设备管理器驱动状态。".to_string();
            findings.push(("警告", "笔记本无线硬件（Wi-Fi/蓝牙）状态未获取到".to_string(), advice.clone()));
        }
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        components.push(ComponentHealth {
            id: "radio".into(),
            name: "Wi-Fi 与蓝牙".into(),
            status: st.into(),
            summary: if has_obj {
                format!(
                    "Wi-Fi={}(开启={}, SSID={}) · 蓝牙={}(开启={}, 已连 {} 台)",
                    wifi_avail, wifi_on, wifi_ssid, bt_avail, bt_on, bt_conn
                )
            } else {
                "未采样".into()
            },
            recent_error: latest,
            advice,
        });
    }

    // 12. 系统性能监控传感器
    {
        let has_obj = telemetry.is_object();
        let cpu_ok = telemetry["cpuPercent"].is_number();
        let mem_ok = telemetry["memoryTotalGb"].as_f64().unwrap_or(0.0) > 0.0;
        let gpu_ok = telemetry["gpuPercent"].is_number();
        let temp_ok = telemetry["cpuTempC"].is_number() || telemetry["gpuTempC"].is_number();
        let mut missing = Vec::new();
        if has_obj {
            if !cpu_ok {
                missing.push("CPU");
            }
            if !mem_ok {
                missing.push("内存");
            }
            if !gpu_ok {
                missing.push("GPU");
            }
        }
        let st = if !has_obj {
            "off"
        } else if !missing.is_empty() {
            "info"
        } else {
            "ok"
        };
        let advice = if !missing.is_empty() {
            format!("部分性能计数器暂未返回数据（{}），可能是系统性能计数器刚初始化或驱动未开放该指标。", missing.join(" / "))
        } else {
            String::new()
        };
        components.push(ComponentHealth {
            id: "telemetry".into(),
            name: "系统性能监控".into(),
            status: st.into(),
            summary: if has_obj {
                format!(
                    "CPU={:.0}% · 内存={:.1}/{:.1}GB · GPU={} · 温度传感器={}",
                    telemetry["cpuPercent"].as_f64().unwrap_or(0.0),
                    telemetry["memoryUsedGb"].as_f64().unwrap_or(0.0),
                    telemetry["memoryTotalGb"].as_f64().unwrap_or(0.0),
                    if gpu_ok {
                        format!("{:.0}%", telemetry["gpuPercent"].as_f64().unwrap_or(0.0))
                    } else {
                        "无读数".into()
                    },
                    if temp_ok { "可用" } else { "未暴露" }
                )
            } else {
                "未采样".into()
            },
            recent_error: String::new(),
            advice,
        });
    }

    // 13. 天气、全局热键与更新器
    {
        let hk_enabled = hotkeys["enabled"].as_bool().unwrap_or(false);
        let hk_items = hotkeys["items"].as_array().cloned().unwrap_or_default();
        let hk_failed: Vec<String> = if hk_enabled {
            hk_items
                .iter()
                .filter(|h| h["registered"].as_bool() == Some(false))
                .map(|h| {
                    format!(
                        "{}({})",
                        h["combo"].as_str().unwrap_or(""),
                        h["label"].as_str().unwrap_or("")
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let upd_status = update["status"].as_str().unwrap_or("idle");
        let upd_err = update["error"].as_str().unwrap_or("").trim();
        let upd_mode = update["channelConfig"]["channelMode"]
            .as_str()
            .unwrap_or("auto");
        let upd_mirror_cnt = update["channelConfig"]["mirrors"]
            .as_array()
            .map(|arr| arr.iter().filter(|m| m["enabled"].as_bool() != Some(false)).count())
            .unwrap_or(0);
        let city = weather["city"].as_str().filter(|s| !s.is_empty()).unwrap_or("未设定");
        let (errs, _, latest) = log_summary_for(&log_by_comp, &["weather", "hotkeys", "updater"]);
        let mut st = "ok";
        let mut advice = String::new();
        if !hk_failed.is_empty() && !hk_items.is_empty() {
            st = worst_status(st, "info");
            let msg = format!(
                "以下全局快捷键注册失败（可能被其他软件占用）：{}",
                hk_failed.join("、")
            );
            findings.push(("提示", msg.clone(), "请检查 QQ/微信/显卡驱动等软件是否占用了相同快捷键组合。".to_string()));
            advice = msg;
        }
        if upd_status == "error" && !upd_err.is_empty() {
            st = worst_status(st, "warn");
            let msg = format!("GitHub 自动更新检查/下载失败：{}", redact_user_paths(upd_err));
            findings.push((
                "警告",
                msg.clone(),
                "可在「设置 → 关于 → 更新下载通道与 GitHub 镜像」切换镜像加速、优选 IP 或代理并执行全通道测速。".to_string(),
            ));
            if advice.is_empty() {
                advice = msg;
            }
        }
        if errs > 0 {
            st = worst_status(st, "warn");
        }
        components.push(ComponentHealth {
            id: "weather-hotkeys-update".into(),
            name: "天气 / 热键 / 自动更新".into(),
            status: st.into(),
            summary: format!(
                "天气城市={city} · 热键开启={hk_enabled}(未注册 {} 项) · 更新器={upd_status}(策略={upd_mode}, 启用镜像={upd_mirror_cnt})",
                hk_failed.len()
            ),
            recent_error: if !upd_err.is_empty() {
                redact_user_paths(upd_err)
            } else {
                latest
            },
            advice,
        });
    }

    // 14. 本地配置与运行日志健康度
    {
        let broken_configs: Vec<String> = config_files
            .iter()
            .filter(|f| f["exists"].as_bool() == Some(true) && f["valid"].as_bool() == Some(false))
            .map(|f| {
                format!(
                    "{} ({})",
                    f["name"].as_str().unwrap_or("unknown"),
                    f["error"].as_str().unwrap_or("损坏")
                )
            })
            .collect();
        let panic_cnt: usize = log_by_comp.values().map(|s| s.panic_count).sum();
        let mut st = if !broken_configs.is_empty() || panic_cnt > 0 {
            "error"
        } else if recent_error_events > 0 {
            "warn"
        } else {
            "ok"
        };
        let mut advice = String::new();
        if !broken_configs.is_empty() {
            let msg = format!("检测到损坏的配置文件：{}", broken_configs.join("；"));
            advice = "建议备份后移除对应损坏 JSON 文件并重启 HarborDock 重建默认配置。".to_string();
            findings.push(("异常", msg, advice.clone()));
        }
        if panic_cnt > 0 {
            let msg = format!("本次进程记录了 {panic_cnt} 条 PANIC 日志");
            findings.push(("异常", msg, "请将本诊断报告底部的 PANIC 日志行一并发回用于精准修复。".to_string()));
            if advice.is_empty() {
                advice = "日志中存在组件崩溃记录，请查看底部日志详情。".to_string();
            }
        }
        let existing_cnt = config_files
            .iter()
            .filter(|f| f["exists"].as_bool() == Some(true))
            .count();
        if wv2.is_empty() || wv2 == "missing" {
            st = worst_status(st, "error");
        }
        components.push(ComponentHealth {
            id: "storage-configs".into(),
            name: "配置完整性与运行日志".into(),
            status: st.into(),
            summary: format!(
                "已检 {} 个配置文件（损坏 {} 个）· 本次进程 {} 条日志（错误及 PANIC {} 条 / PANIC {} 条）· 历史及其他进程 PANIC {other_panics} 条",
                existing_cnt,
                broken_configs.len(),
                session_logs.len(),
                recent_error_events,
                panic_cnt
            ),
            recent_error: if !broken_configs.is_empty() {
                broken_configs.join("；")
            } else {
                session_logs
                    .iter()
                    .rev()
                    .find(|e| matches!(e.level.as_str(), "ERROR" | "PANIC"))
                    .map(|e| format!("[{}] [{}] {}", e.level, e.component, e.message))
                    .unwrap_or_default()
            },
            advice,
        });
    }

    let mut ok_count = 0usize;
    let mut info_count = 0usize;
    let mut warn_count = 0usize;
    let mut error_count = 0usize;
    let mut off_count = 0usize;
    for c in &components {
        match c.status.as_str() {
            "ok" => ok_count += 1,
            "info" => info_count += 1,
            "warn" => warn_count += 1,
            "error" => error_count += 1,
            _ => off_count += 1,
        }
    }

    let total_proc_cnt = proc_tree["processCount"].as_u64().unwrap_or(1) as usize;
    let total_mem_mb = proc_tree["totalWorkingSetMB"].as_f64().unwrap_or(mem_mb);
    let log_path_str = harbor_app_preferences::runtime_log::log_file_path()
        .map(|p| redact_user_paths(&p.to_string_lossy()))
        .unwrap_or_else(|| "%LOCALAPPDATA%\\HarborDesk\\logs\\runtime.log".to_string());

    let overview = DiagnosticOverview {
        generated_at: human_ts.clone(),
        ok_count,
        info_count,
        warn_count,
        error_count,
        off_count,
        process_count: total_proc_cnt,
        total_memory_mb: (total_mem_mb * 10.0).round() / 10.0,
        log_path: log_path_str.clone(),
        recent_error_events,
        components: components.clone(),
    };

    #[cfg(windows)]
    let startup_desktop = crate::desktop_tools::session::startup();
    #[cfg(not(windows))]
    let startup_desktop: Option<&Value> = None;
    let snapshot = json!({
        "generatedAt": human_ts,
        "app": {
            "version": app["version"],
            "releaseChannel": app["releaseChannel"],
            "buildNumber": app["buildNumber"],
            "executableSha256": app["executableSha256"],
            "webview2Version": app["webview2Version"],
            "studioTheme": app["studioTheme"],
            "desktopStyle": state["desktopStyle"],
            "autostart": app["autostart"],
            "autostartKnown": app["autostartKnown"],
            "autostartRequested": app["autostartRequested"],
            "autostartLegacy": app["autostartLegacy"],
            "startupEntry": app["startupEntry"],
            "autostartRegistered": app["autostartRegistered"],
            "autostartDisabledByWindows": app["autostartDisabledByWindows"],
            "autostartCommandMismatch": app["autostartCommandMismatch"],
            "currentProcessMemoryMB": (mem_mb * 10.0).round() / 10.0,
        },
        "processTree": proc_tree,
        "display": {
            "monitorCount": monitors.len(),
            "monitors": monitors,
            "shellDisplayMode": state["shellDisplayMode"],
        },
        "hardwareEnv": hw_env,
        "network": proxy,
        "dock": dock,
        "activityIsland": {
            "state": island,
            "runtimeProbe": island_probe,
        },
        "menuBar": menubar,
        "taskbar": taskbar,
        "desktopIcons": desktop_icons,
        "beforeDesktopPolicy": startup_desktop,
        "widgets": {
            "activeTitles": running_widgets,
            "prefs": widget_prefs,
            "items": widgets_arr.iter().map(|w| json!({
                "key": w["key"],
                "title": w["title"],
                "running": w["running"],
            })).collect::<Vec<_>>(),
        },
        "organizerBoxes": state["organizerBoxes"].as_array().map(|arr| {
            arr.iter().map(|b| json!({
                "id": b["id"],
                "title": b["title"],
                "running": b["running"],
                "count": b["count"],
                "collapsed": b["collapsed"],
            })).collect::<Vec<_>>()
        }).unwrap_or_default(),
        "wallpaper": {
            "playbackEnginePreference": pref_engine,
            "mpvAvailable": mpv_avail,
            "mpvConfigured": !storage["mpvPath"].as_str().unwrap_or("").is_empty(),
            "mpvInstall": storage["mpvInstall"],
            "liveWallpaper": live,
            "storageDrive": storage["driveLetter"],
            "storageIsCustom": storage["isCustom"],
            "storageIsSystemDrive": storage["isSystemDrive"],
            "storageFreeGB": (free_gb * 10.0).round() / 10.0,
            "localCount": wp["localCount"],
            "scan": scan,
            "onlineLoadedCount": online["items"].as_array().map(|a| a.len()).unwrap_or(0),
            "onlineError": online["error"],
            "onlineDownload": online["download"],
            "routing": {
                "mode": state["networkAcceleration"]["networkMode"],
                "supportedGroups": state["networkAcceleration"]["supportedCount"],
                "matchedGroups": state["networkAcceleration"]["readyCount"],
                "enabledGroups": state["networkAcceleration"]["activeCount"],
                "unmatched": state["networkAcceleration"]["missingHosts"],
            },
            "downloadsSummary": {
                "total": downloads["tasks"].as_array().map(|a| a.len()).unwrap_or(0),
                "failed": downloads["tasks"].as_array().map(|tasks| tasks.iter().filter(|task| matches!(task["status"].as_str(), Some("error" | "failed"))).count()).unwrap_or(0),
                "waiting": downloads["tasks"].as_array().into_iter().flatten()
                    .filter(|task| task["status"] == "downloading")
                    .filter_map(|task| task["stage"].as_str().map(redact_user_paths)).collect::<Vec<_>>(),
            },
        },
        "audio": {
            "available": audio["available"],
            "volume": audio["volume"],
            "muted": audio["muted"],
            "deviceName": audio["deviceName"],
            "outputCount": audio["outputs"].as_array().map(|a| a.len()).unwrap_or(0),
            "sessionCount": audio["sessions"].as_array().map(|a| a.len()).unwrap_or(0),
        },
        "brightness": brightness,
        "radio": radio,
        "telemetry": telemetry,
        "weather": weather,
        "hotkeys": hotkeys,
        "update": update,
        "configFiles": config_files,
        "componentLogSummary": log_by_comp,
    });

    let mut md = String::new();
    md.push_str("# HarborDock 全组件诊断报告\n\n");
    md.push_str(&format!("- 生成时间：`{human_ts}`\n"));
    if let Some(number) = app["buildNumber"].as_str().filter(|value| !value.is_empty()) {
        md.push_str(&format!(
            "- 构建：`{number}` · 渠道：`{}` · 程序 SHA-256：`{}`\n",
            app["releaseChannel"].as_str().unwrap_or("unknown"),
            app["executableSha256"].as_str().unwrap_or("未读取")
        ));
    }
    md.push_str(&format!(
        "- 软件版本：`v{}` · WebView2：`{}` · 进程树：`{total_proc_cnt}` 个进程 / 总计 `{total_mem_mb:.1} MB`（当前进程 `{mem_mb:.1} MB`）\n",
        app["version"].as_str().unwrap_or("unknown"),
        if wv2.is_empty() { "未检测到" } else { wv2 }
    ));
    md.push_str(&format!(
        "- Windows Build：`{}` · 显示器：`{}` 块 · 设备形态：`{}`\n",
        taskbar["windowsBuild"].as_u64().unwrap_or(0),
        monitors.len(),
        if is_laptop { "笔记本（含电池）" } else { "台式机" }
    ));
    md.push_str(&format!(
        "- 体检汇总：正常 `{ok_count}` · 提示 `{info_count}` · 警告 `{warn_count}` · 异常 `{error_count}` · 未启用 `{off_count}` · 本次进程错误及 PANIC `{recent_error_events}` 条\n\n"
    ));

    md.push_str("## 全组件健康诊断矩阵（14 项）\n\n");
    md.push_str("| 组件 | 状态 | 实时指标与状态 | 最近报错 / 排查建议 |\n");
    md.push_str("| --- | --- | --- | --- |\n");
    for c in &components {
        let note = match (c.recent_error.is_empty(), c.advice.is_empty()) {
            (true, true) => "—".to_string(),
            (false, true) => c.recent_error.clone(),
            (true, false) => c.advice.clone(),
            (false, false) => format!("{}；{}", c.recent_error, c.advice),
        };
        let esc_cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
        md.push_str(&format!(
            "| {} (`{}`) | **{}** | {} | {} |\n",
            esc_cell(&c.name),
            c.id,
            status_label(&c.status),
            esc_cell(&c.summary),
            esc_cell(&note)
        ));
    }
    md.push('\n');

    md.push_str("## 自动健康检查与排查指引\n\n");
    if findings.is_empty() {
        md.push_str("- **全部正常**：未检测到明显的环境、存储、引擎、组件或网络异常。\n\n");
    } else {
        for (level, title, advice) in &findings {
            md.push_str(&format!("- **[{level}] {title}**\n  - 建议：{advice}\n"));
        }
        md.push('\n');
    }

    if let Some(groups) = proc_tree.get("groups").and_then(Value::as_object) {
        if !groups.is_empty() {
            md.push_str("## 进程树与内存占用拆解\n\n");
            for (role, label) in [
                ("shell", "HarborDock 主/组件壳进程"),
                ("webview2", "关联 WebView2 渲染进程"),
                ("mpv", "mpv 动态壁纸解码进程"),
            ] {
                if let Some(g) = groups.get(role) {
                    md.push_str(&format!(
                        "- {label}：`{}` 个进程 · WorkingSet `{:.1} MB`\n",
                        g["count"].as_u64().unwrap_or(0),
                        g["workingSetMB"].as_f64().unwrap_or(0.0)
                    ));
                }
            }
            md.push('\n');
        }
    }

    if !config_files.is_empty() {
        md.push_str("## 本地持久化配置文件完整性\n\n");
        for f in &config_files {
            let name = f["name"].as_str().unwrap_or("");
            let exists = f["exists"].as_bool().unwrap_or(false);
            let valid = f["valid"].as_bool().unwrap_or(true);
            let size = f["sizeBytes"].as_u64().unwrap_or(0);
            let err = f["error"].as_str().unwrap_or("");
            let state_txt = if !exists {
                "未创建（使用默认）".to_string()
            } else if valid {
                format!("正常（{size} B）")
            } else {
                format!("损坏：{err}")
            };
            md.push_str(&format!("- `{name}`：{state_txt}\n"));
        }
        md.push('\n');
    }

    md.push_str(&format!("## 近期运行时事件日志（`{log_path_str}`）\n\n"));
    if recent_logs.is_empty() {
        md.push_str("- 暂无异常或事件日志记录。\n\n");
    } else {
        md.push_str("```text\n");
        let start = recent_logs.len().saturating_sub(80);
        for entry in &recent_logs[start..] {
            md.push_str(&format!(
                "{} [PID:{}] [{}] [{}] {}\n",
                entry.timestamp, entry.pid, entry.level, entry.component, entry.message
            ));
        }
        md.push_str("```\n\n");
    }

    md.push_str("## 结构化全量运行快照（已自动脱敏用户路径）\n\n```json\n");
    let pretty = serde_json::to_string_pretty(&snapshot).unwrap_or_else(|_| "{}".to_string());
    md.push_str(&redact_user_paths(&pretty));
    md.push_str("\n```\n");

    DiagnosticBundle {
        markdown: md,
        issue_count: findings.len(),
        overview,
    }
}

pub fn collect_diagnostic_overview(state: &Value) -> DiagnosticOverview {
    build_diagnostic_bundle(state, true).overview
}

pub fn build_diagnostic_markdown(state: &Value) -> (String, usize) {
    let bundle = build_diagnostic_bundle(state, false);
    (bundle.markdown, bundle.issue_count)
}

pub fn export_diagnostic_report(state: &Value) -> Result<DiagnosticExportResult, String> {
    let (file_ts, _) = timestamp_compact();
    let dir = default_export_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建诊断报告目录失败：{e}"))?;
    let file_path = dir.join(format!("HarborDock-诊断报告-{file_ts}.md"));
    let bundle = build_diagnostic_bundle(state, true);
    std::fs::write(&file_path, bundle.markdown.as_bytes())
        .map_err(|e| format!("写入诊断报告失败：{e}"))?;
    let size_bytes = bundle.markdown.len() as u64;
    let path_str = file_path.to_string_lossy().to_string();
    let fname = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("桌面");
    let summary = if bundle.issue_count == 0 && bundle.overview.error_count == 0 {
        format!(
            "已导出全组件诊断报告至 {fname}（14 项组件体检完成，未发现异常）"
        )
    } else {
        format!(
            "已导出全组件诊断报告至 {fname}（检出 {} 项提示/警告/异常，已附逐组件明细与日志）",
            bundle.issue_count
        )
    };
    Ok(DiagnosticExportResult {
        path: path_str,
        size_bytes,
        issue_count: bundle.issue_count,
        summary,
        overview: bundle.overview,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn monitor_summary_reports_each_edge_in_screen_coordinates() {
        for monitor in query_monitors_summary() {
            let screen: [i32; 4] = serde_json::from_value(monitor["rcMonitor"].clone()).unwrap();
            let work: [i32; 4] = serde_json::from_value(monitor["rcWork"].clone()).unwrap();
            assert_eq!(monitor["origin"], json!([screen[0], screen[1]]));
            assert_eq!(monitor["workInsets"], json!({
                "left": work[0] - screen[0],
                "top": work[1] - screen[1],
                "right": screen[2] - work[2],
                "bottom": screen[3] - work[3],
            }));
        }
    }

    #[test]
    fn builds_redacted_markdown_report_with_actionable_advice() {
        let mock_state = json!({
            "app": { "version": "0.7.4-preview.1", "webview2Version": "159.0", "studioTheme": "obsidian",
                "releaseChannel":"preview", "buildNumber":"0.7.4.1", "executableSha256":"ab".repeat(32),
                "executablePath":"F:\\private-trial\\HarborDock.exe", "dataDirectory":"F:\\private-data" },
            "desktopStyle": "fusion",
            "dock": { "visible": true, "position": "bottom", "material": "liquid-glass", "topmost": false },
            "taskbar": { "windowsBuild": 26100, "enabled": false },
            "desktopIcons": { "hidden": false },
            "widgets": [{ "title": "时钟", "running": true }],
            "wallpapers": {
                "storage": {
                    "playbackEngine": "mpv",
                    "mpvAvailable": false,
                    "mpvPath": "",
                    "driveLetter": "F:",
                    "isCustom": false,
                    "isSystemDrive": false,
                    "freeBytes": 200_000_000_000u64
                },
                "liveWallpaper": { "active": false, "engine": "", "muted": true },
                "localCount": 0,
                "online": { "items": [], "error": "", "download": { "status": "idle", "error": "" } }
            }
        });
        let (md, issues) = build_diagnostic_markdown(&mock_state);
        assert!(md.contains("# HarborDock 全组件诊断报告"));
        assert!(md.contains("0.7.4.1") && md.contains(&"ab".repeat(32)));
        assert!(!md.contains("private-trial") && !md.contains("private-data"));
        assert!(md.contains("## 全组件健康诊断矩阵（14 项）"));
        assert!(md.contains("未找到 mpv.exe"));
        assert!(md.contains("```json"));
        assert_eq!(issues, 1);
    }

    #[test]
    fn download_health_uses_the_queue_even_after_a_later_success() {
        let mut state = json!({"wallpapers": {
            "online":{"items":[], "download":{"status":"done","error":""}},
            "downloads":{"tasks":[
                {"status":"done","title":"风景"},
                {"status":"downloading","stage":"正在等待第 2 次连接"}
            ]}
        }});
        let online = |state: &Value| {
            build_diagnostic_bundle(state, false).overview.components
                .into_iter().find(|item| item.id == "wallpaper-online").unwrap()
        };
        let waiting = online(&state);
        assert_eq!(waiting.status, "info");
        assert!(waiting.summary.contains("正在等待第 2 次连接"));
        for status in ["error", "failed"] {
            state["wallpapers"]["downloads"]["tasks"][1] =
                json!({"status":status,"title":"烟花","error":"来源超时"});
            let failed = online(&state);
            assert_eq!(failed.status, "warn");
            assert!(failed.summary.contains("0 活动中 / 1 失败"));
            assert!(failed.recent_error.contains("来源超时"));
        }
    }

    #[test]
    fn maps_rpc_actions_to_distinct_components() {
        assert_eq!(component_for_rpc_action("toggleIslandShowBattery"), "activity-island");
        assert_eq!(component_for_rpc_action("setDisplayBrightness"), "brightness");
        assert_eq!(component_for_rpc_action("toggleWifi"), "radio");
        assert_eq!(component_for_rpc_action("startMpvRuntimeInstall"), "wallpaper-live");
        assert_eq!(component_for_rpc_action("downloadOnlineWallpaper"), "wallpaper-online");
        assert_eq!(component_for_rpc_action("setAppAudioVolume"), "audio-music");
    }

    #[test]
    fn classifies_laptop_igpu_dgpu_and_virtual_adapters() {
        assert_eq!(classify_gpu_kind("Intel(R) UHD Graphics 630"), "igpu");
        assert_eq!(classify_gpu_kind("NVIDIA GeForce GTX 1060"), "dgpu");
        assert_eq!(classify_gpu_kind("GameViewer Virtual Display Adapter"), "virtual");
        assert_eq!(classify_gpu_kind("MuMu Virtual Display Adapter"), "virtual");
    }
}
