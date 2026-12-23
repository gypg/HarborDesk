use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticExportResult {
    pub path: String,
    pub size_bytes: u64,
    pub issue_count: usize,
    pub summary: String,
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
            list.push(json!({
                "index": list.len() + 1,
                "primary": (info.dwFlags & 1) != 0,
                "width": w,
                "height": h,
                "origin": [r.left, r.top],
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

pub fn build_diagnostic_markdown(state: &Value) -> (String, usize) {
    let (_, human_ts) = timestamp_compact();
    let app = &state["app"];
    let wp = &state["wallpapers"];
    let storage = &wp["storage"];
    let live = &wp["liveWallpaper"];
    let online = &wp["online"];
    let taskbar = &state["taskbar"];
    let desktop_icons = &state["desktopIcons"];
    let dock = &state["dock"];
    let monitors = query_monitors_summary();
    let proxy = query_windows_proxy_summary();
    let mem_mb = current_process_memory_mb();
    let hw_env = state.get("hardwareEnv").filter(|v| v.is_object()).cloned();

    let mut findings: Vec<(&'static str, String, String)> = Vec::new();

    if let Some(hw) = &hw_env {
        let dual_gpu = hw["dualGpu"].as_bool().unwrap_or(false);
        let gpu_pref = hw["gpuPreference"].as_str().unwrap_or("system_default");
        let overlays = hw["overlayToolsRunning"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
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
    }

    let wv2 = app["webview2Version"].as_str().unwrap_or("");
    if wv2.is_empty() || wv2 == "missing" {
        findings.push((
            "异常",
            "未检测到 WebView2 Runtime".to_string(),
            "请安装 Microsoft Edge WebView2 Runtime（Evergreen）以启用主控台、小组件和 WebView2 兼容壁纸。".to_string(),
        ));
    }

    let pref_engine = storage["playbackEngine"].as_str().unwrap_or("auto");
    let mpv_avail = storage["mpvAvailable"].as_bool().unwrap_or(false);
    if pref_engine == "mpv" && !mpv_avail {
        findings.push((
            "提示",
            "动态壁纸已设为「mpv 硬解」，但本机未找到 mpv.exe".to_string(),
            "播放将自动回退至 WebView2（仅支持 H.264/WebM/GIF）。如需解码 H.265/MKV，请在壁纸中心点击「指定 mpv.exe」或将 mpv.exe 放入程序目录 wallpaper-runtime\\。".to_string(),
        ));
    }

    let free_gb = storage["freeBytes"].as_u64().unwrap_or(0) as f64 / (1024.0 * 1024.0 * 1024.0);
    if free_gb > 0.0 && free_gb < 10.0 {
        findings.push((
            "警告",
            format!("壁纸存放盘剩余空间偏低（{free_gb:.1} GB）"),
            "建议在壁纸中心点击「更改存放目录」，切换到剩余空间充足的非系统盘。".to_string(),
        ));
    }
    if storage["isSystemDrive"].as_bool().unwrap_or(false) {
        findings.push((
            "提示",
            "壁纸库当前位于系统盘".to_string(),
            "若电脑有其他大容量数据盘，建议在壁纸中心切换存放目录以减少系统盘占用。".to_string(),
        ));
    }

    if desktop_icons["hidden"].as_bool().unwrap_or(false) {
        findings.push((
            "信息",
            "桌面图标当前处于隐藏状态".to_string(),
            "如非预期，请在「桌面美化 → 桌面与任务栏 → 图标显隐」关闭隐藏，或关闭桌面收纳浮窗即可自动恢复。".to_string(),
        ));
    }

    if let Some(err) = online["error"].as_str().filter(|s| !s.trim().is_empty()) {
        findings.push((
            "警告",
            format!("最近一次在线壁纸拉取失败：{}", redact_user_paths(err)),
            "请检查网络连接或系统代理配置，并在「在线壁纸」页点击「刷新」重试。".to_string(),
        ));
    }
    if let Some(dl_err) = online["download"]["error"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        findings.push((
            "警告",
            format!("最近一次在线壁纸下载失败：{}", redact_user_paths(dl_err)),
            "若提示返回网页或超时，说明源站临时限流或网络波动，可换一条壁纸或稍后重试。".to_string(),
        ));
    }

    let active_widgets: Vec<String> = state["widgets"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|w| w["running"].as_bool() == Some(true))
                .filter_map(|w| w["title"].as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();

    let snapshot = json!({
        "generatedAt": human_ts,
        "app": {
            "version": app["version"],
            "webview2Version": app["webview2Version"],
            "studioTheme": app["studioTheme"],
            "desktopStyle": state["desktopStyle"],
            "processMemoryMB": (mem_mb * 10.0).round() / 10.0,
        },
        "display": {
            "monitorCount": monitors.len(),
            "monitors": monitors,
            "shellDisplayMode": state["shellDisplayMode"],
        },
        "hardwareEnv": hw_env.clone().unwrap_or_else(query_hardware_environment),
        "network": proxy,
        "dock": {
            "visible": dock["visible"],
            "position": dock["position"],
            "material": dock["material"],
            "topmost": dock["topmost"],
        },
        "taskbar": taskbar,
        "desktopIcons": desktop_icons,
        "activeWidgets": active_widgets,
        "wallpaper": {
            "playbackEnginePreference": pref_engine,
            "mpvAvailable": mpv_avail,
            "mpvConfigured": !storage["mpvPath"].as_str().unwrap_or("").is_empty(),
            "liveActive": live["active"],
            "liveEngineActual": live["engine"],
            "liveMuted": live["muted"],
            "livePaused": live["paused"],
            "livePauseReason": live["pauseReason"],
            "livePauseFullscreen": live["pauseFullscreen"],
            "livePauseMaximized": live["pauseMaximized"],
            "livePauseBattery": live["pauseBattery"],
            "storageDrive": storage["driveLetter"],
            "storageIsCustom": storage["isCustom"],
            "storageIsSystemDrive": storage["isSystemDrive"],
            "storageFreeGB": (free_gb * 10.0).round() / 10.0,
            "localCount": wp["localFiles"].as_array().map(|a| a.len()).unwrap_or(0),
            "onlineLoadedCount": online["items"].as_array().map(|a| a.len()).unwrap_or(0),
            "onlineDownloadStatus": online["download"]["status"],
        },
        "hotkeys": state["hotkeys"],
    });

    let mut md = String::new();
    md.push_str("# HarborDock 诊断报告\n\n");
    md.push_str(&format!("- 生成时间：`{human_ts}`\n"));
    md.push_str(&format!(
        "- 软件版本：`v{}` · WebView2：`{}` · 进程内存：`{:.1} MB`\n",
        app["version"].as_str().unwrap_or("unknown"),
        if wv2.is_empty() { "未检测到" } else { wv2 },
        mem_mb
    ));
    md.push_str(&format!(
        "- Windows Build：`{}` · 显示器数量：`{}`\n",
        taskbar["windowsBuild"].as_u64().unwrap_or(0),
        monitors.len()
    ));
    md.push_str(&format!(
        "- 动态壁纸引擎：偏好 `{pref_engine}` · mpv 可用 `{mpv_avail}` · 正在播放 `{}`（实际引擎 `{}` · 状态 `{}`）\n",
        live["active"].as_bool().unwrap_or(false),
        live["engine"].as_str().unwrap_or("none"),
        live["pauseLabel"].as_str().unwrap_or("播放中")
    ));
    md.push_str(&format!(
        "- 壁纸库位置：`{}` 盘（{}，可用 `{:.1} GB`）\n\n",
        storage["driveLetter"].as_str().unwrap_or("--"),
        if storage["isCustom"].as_bool().unwrap_or(false) {
            "自定义目录"
        } else {
            "自动分配"
        },
        free_gb
    ));

    md.push_str("## 自动健康检查与排查指引\n\n");
    if findings.is_empty() {
        md.push_str("- **全部正常**：未检测到明显的环境、存储、引擎或网络异常。\n\n");
    } else {
        for (level, title, advice) in &findings {
            md.push_str(&format!("- **[{level}] {title}**\n  - 建议：{advice}\n"));
        }
        md.push('\n');
    }

    md.push_str("## 常见故障快速对照\n\n");
    md.push_str("- **动态壁纸黑屏或打不开 H.265/MKV**：切到「mpv 硬解」并在壁纸中心指定 `mpv.exe`；若仅播放常见 H.264 MP4/WebM，可用「WebView2 兼容」模式。\n");
    md.push_str("- **动态壁纸触发游戏监控软件（如游戏加加/RTSS）**：切换为「WebView2 兼容」模式，或在监控软件中排除 `mpv.exe`。\n");
    md.push_str("- **桌面图标未恢复**：进入「桌面美化 → 桌面与任务栏 → 图标显隐」关闭隐藏图标，或关闭桌面收纳浮窗。\n");
    md.push_str("- **在线壁纸加载或下载超时**：核对本报告中 `network.proxyEnabled` 状态，确认当前网络可访问对应壁纸站后点击刷新。\n\n");

    md.push_str("## 结构化运行快照（已自动脱敏用户路径）\n\n```json\n");
    let pretty = serde_json::to_string_pretty(&snapshot).unwrap_or_else(|_| "{}".to_string());
    md.push_str(&redact_user_paths(&pretty));
    md.push_str("\n```\n");

    (md, findings.len())
}

pub fn export_diagnostic_report(state: &Value) -> Result<DiagnosticExportResult, String> {
    let (file_ts, _) = timestamp_compact();
    let dir = default_export_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建诊断报告目录失败：{e}"))?;
    let file_path = dir.join(format!("HarborDock-诊断报告-{file_ts}.md"));
    let (content, issue_count) = build_diagnostic_markdown(state);
    std::fs::write(&file_path, content.as_bytes())
        .map_err(|e| format!("写入诊断报告失败：{e}"))?;
    let size_bytes = content.len() as u64;
    let path_str = file_path.to_string_lossy().to_string();
    let summary = if issue_count == 0 {
        format!("已导出诊断报告至 {}（未发现异常项）", file_path.file_name().and_then(|s| s.to_str()).unwrap_or("桌面"))
    } else {
        format!(
            "已导出诊断报告至 {}（检测到 {} 项提示/警告，已附排查建议）",
            file_path.file_name().and_then(|s| s.to_str()).unwrap_or("桌面"),
            issue_count
        )
    };
    Ok(DiagnosticExportResult {
        path: path_str,
        size_bytes,
        issue_count,
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_redacted_markdown_report_with_actionable_advice() {
        let mock_state = json!({
            "app": { "version": "0.6.0", "webview2Version": "159.0", "studioTheme": "obsidian" },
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
                "localFiles": [],
                "online": { "items": [], "error": "", "download": { "status": "idle", "error": "" } }
            }
        });
        let (md, issues) = build_diagnostic_markdown(&mock_state);
        assert!(md.contains("# HarborDock 诊断报告"));
        assert!(md.contains("未找到 mpv.exe"));
        assert!(md.contains("```json"));
        assert_eq!(issues, 1);
    }

    #[test]
    fn classifies_laptop_igpu_dgpu_and_virtual_adapters() {
        assert_eq!(classify_gpu_kind("Intel(R) UHD Graphics 630"), "igpu");
        assert_eq!(classify_gpu_kind("NVIDIA GeForce GTX 1060"), "dgpu");
        assert_eq!(classify_gpu_kind("GameViewer Virtual Display Adapter"), "virtual");
        assert_eq!(classify_gpu_kind("MuMu Virtual Display Adapter"), "virtual");
    }
}
