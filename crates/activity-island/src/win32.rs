use crate::{
    activities::{Activity, Command, Focus, Frame, Session},
    channel::{wide, Handle, MusicControls},
    MusicAction, MusicReader, MusicState, Observation, Options, SourceIssue, View, WINDOW_CLASS,
};
use harbor_app_preferences::{
    load_from_env,
    runtime::{current_runtime_policy, preferences_changed_message},
    tr, Language, Preferences, RuntimePolicy,
};
use harbor_performance_panel::{
    compact_system_sampler, snapshot_info, PerformanceFeed, SamplingSubscription, Snapshot,
    WindowsSampler, SNAPSHOT_INFO, SNAPSHOT_READY,
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        DataExchange::{
            AddClipboardFormatListener, GetClipboardSequenceNumber, RemoveClipboardFormatListener,
        },
        LibraryLoader::GetModuleHandleW,
        SystemInformation::GetLocalTime,
        Threading::*,
        Time::*,
    },
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        Shell::{DragAcceptFiles, DragFinish, HDROP},
        WindowsAndMessaging::*,
    },
};

mod canvas;
pub use canvas::update;
#[cfg(test)]
mod drag_tests;
mod menu;
mod movement;
mod notices;
mod spring;
pub mod stash;
mod tools;

use canvas::{
    hit_zones, pill_bounds, ClipPreview, ExpandTab, HitAction, IslandCanvas, IslandMaterial,
    IslandShape, RenderModel, StashPreview, BATTERY_EXTRA_H, PAD_BOTTOM, PAD_TOP, PAD_X,
    TAB_BAR_OFFSET,
};
use notices::{Kind as ToastKind, Notices, Toast};
use spring::IslandMotion;
use tools::{
    describe_payload, file_display_name, load_persisted_tools, open_stashed_file, read_drop_paths,
    read_system_clipboard, save_clip_history, write_payload_to_clipboard, ClipPayload,
    ClipRecord, CLIP_HISTORY_LIMIT,
};

const STYLE: u32 = WS_POPUP;
const EX_STYLE: u32 = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_ISLAND_OUTSIDE_CLICK: u32 = WM_APP + 0x511;
const CLIP_RETRY_TIMER: usize = 7492;
const SCALE_FIRST: u32 = 7440;
const CMD_TOGGLE_TOPMOST: u32 = 7450;
const CMD_TOGGLE_AUTOHIDE: u32 = 7451;
const CMD_HIDE_ISLAND: u32 = 7452;
const CMD_OPEN_STUDIO: u32 = 7453;
const CMD_RESET_POSITION: u32 = 7454;
const CMD_SWITCH_MACOS_STYLE: u32 = 7455;
const CMD_SHOW_PERSISTENT: u32 = 7456;
const CMD_SHAPE_CAPSULE: u32 = 7470;
const CMD_SHAPE_NOTCH: u32 = 7471;
const CMD_MAT_OBSIDIAN: u32 = 7472;
const CMD_MAT_LIQUID: u32 = 7473;
const CMD_MAT_FROSTED: u32 = 7474;
const CMD_MAT_ACRYLIC: u32 = 7475;
const CMD_TOGGLE_FULLSCREEN_HIDE: u32 = 7476;
const CMD_TOGGLE_HOVER_EXPAND: u32 = 7477;
const CMD_TOGGLE_SHOW_BATTERY: u32 = 7478;
const CMD_COMPACT_MONITOR: u32 = 7479;
const CMD_CARE_WATER_OFF: u32 = 7480;
const CMD_CARE_WATER_45: u32 = 7481;
const CMD_CARE_WATER_60: u32 = 7482;
const CMD_CARE_STAND_OFF: u32 = 7483;
const CMD_CARE_STAND_45: u32 = 7484;
const CMD_CARE_STAND_60: u32 = 7485;
const CMD_WIDGET_CLOCK: u32 = 7460;
const CMD_WIDGET_WEATHER: u32 = 7461;
const CMD_WIDGET_TODO: u32 = 7462;
const CMD_WIDGET_POMODORO: u32 = 7463;
const CMD_WIDGET_SPECTRUM: u32 = 7464;
const CMD_WIDGET_PERF: u32 = 7465;
const SCALES: [u16; 5] = [75, 100, 125, 150, 200];
const ANIM_TIMER: usize = 7490;
const HOVER_TIMER: usize = 7491;
const ANIM_FRAME_MS: u32 = 16;
const COMPACT_IDLE: [f32; 2] = [216.0, 34.0];
const COMPACT_MAX_WIDTH: f32 = 376.0;
const COMPACT_BATTERY_EXTRA_W: f32 = 74.0;
const COMPACT_MAX_WIDTH_BATTERY: f32 = 436.0;
const IDLE_HIDE_DELAY_MS: u64 = 3500;
const EXPANDED_IDLE: [f32; 2] = [420.0, 238.0 + TAB_BAR_OFFSET];
const EXPANDED_ACTIVE: [f32; 2] = [420.0, 290.0 + TAB_BAR_OFFSET];
const TOAST_DURATION_MS: u64 = 2400;

#[repr(C)]
struct MemoryStatusExRaw {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

fn instant_memory_reading() -> Option<(f32, f64, f64)> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(lpBuffer: *mut MemoryStatusExRaw) -> i32;
    }
    let mut raw: MemoryStatusExRaw = unsafe { zeroed() };
    raw.dw_length = size_of::<MemoryStatusExRaw>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut raw) } == 0 || raw.ull_total_phys == 0 {
        return None;
    }
    let used = raw.ull_total_phys.saturating_sub(raw.ull_avail_phys);
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    Some((
        (used as f64 / raw.ull_total_phys as f64 * 100.0) as f32,
        used as f64 / GIB,
        raw.ull_total_phys as f64 / GIB,
    ))
}

fn send_dock_command(cmd: usize) {
    let cls = wide("HarborDesk.IndependentDock.Interactive");
    unsafe {
        let dock = FindWindowW(cls.as_ptr(), null());
        if dock != 0 {
            PostMessageW(dock, WM_COMMAND, cmd, 0);
        }
    }
}

fn open_dock_studio() {
    send_dock_command(184);
}

fn studio_theme_accent_for_id(id: &str) -> u32 {
    match id.trim() {
        "obsidian" | "porcelain" => 0x0A84FF,
        "nordic-slate" => 0x38BDF8,
        "matcha-mist" => 0x34D399,
        "warm-sand" => 0xD97706,
        "amber-espresso" => 0xF59E0B,
        "lume-violet" => 0x8B7CF6,
        _ => 0x38BDF8,
    }
}

fn load_studio_theme_accent() -> u32 {
    let Some(base) = harbor_app_preferences::local_app_data_from_env() else {
        return 0x38BDF8;
    };
    let path = base.join("HarborDesk").join("Studio").join("studio_theme.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return 0x38BDF8;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return 0x38BDF8;
    };
    val.get("theme")
        .and_then(|v| v.as_str())
        .map(studio_theme_accent_for_id)
        .unwrap_or(0x38BDF8)
}

fn tab_to_index(tab: ExpandTab) -> f32 {
    match tab {
        ExpandTab::Monitor => 0.0,
        ExpandTab::Clock => 1.0,
        ExpandTab::Focus => 2.0,
        ExpandTab::Clipboard => 3.0,
        ExpandTab::Stash => 4.0,
    }
}

fn parse_island_shape(raw: &str) -> IslandShape {
    match raw.trim().to_ascii_lowercase().as_str() {
        "notch" | "standard" => IslandShape::Notch,
        _ => IslandShape::Capsule,
    }
}

fn shape_to_str(shape: IslandShape) -> &'static str {
    match shape {
        IslandShape::Notch => "notch",
        IslandShape::Capsule => "capsule",
    }
}

fn parse_island_material(raw: &str) -> IslandMaterial {
    match raw.trim().to_ascii_lowercase().as_str() {
        "liquid" | "liquid-glass" => IslandMaterial::Liquid,
        "frosted" | "frosted-glass" => IslandMaterial::Frosted,
        "acrylic" => IslandMaterial::Acrylic,
        _ => IslandMaterial::Obsidian,
    }
}

fn material_to_str(mat: IslandMaterial) -> &'static str {
    match mat {
        IslandMaterial::Obsidian => "obsidian",
        IslandMaterial::Liquid => "liquid",
        IslandMaterial::Frosted => "frosted",
        IslandMaterial::Acrylic => "acrylic",
    }
}

fn file_ext_badge(path: &str) -> String {
    if std::path::Path::new(path).is_dir() {
        return "DIR".into();
    }
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_uppercase().chars().take(4).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "FILE".into())
}

/// Checks whether a foreign fullscreen application (game, video, presentation)
/// is covering the island's monitor, following Lume's `ForegroundCoversMonitor` policy.
unsafe fn is_fullscreen_covering_monitor(island_hwnd: HWND) -> bool {
    let fg = GetForegroundWindow();
    if fg == 0 || fg == island_hwnd || IsWindowVisible(fg) == 0 || IsIconic(fg) != 0 {
        return false;
    }
    let mut fg_pid = 0u32;
    GetWindowThreadProcessId(fg, &mut fg_pid);
    if fg_pid == 0 || fg_pid == GetCurrentProcessId() {
        return false;
    }
    let shell = GetShellWindow();
    if shell != 0 {
        let mut shell_pid = 0u32;
        GetWindowThreadProcessId(shell, &mut shell_pid);
        if shell_pid != 0 && fg_pid == shell_pid {
            return false;
        }
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(fg, cls.as_mut_ptr(), cls.len() as i32);
    if n > 0 {
        let name = String::from_utf16_lossy(&cls[..n as usize]);
        if matches!(name.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return false;
        }
    }
    let mut fg_rect: RECT = zeroed();
    if GetWindowRect(fg, &mut fg_rect) == 0 {
        return false;
    }
    let mon = MonitorFromWindow(island_hwnd, MONITOR_DEFAULTTOPRIMARY);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return false;
    }
    let m = mi.rcMonitor;
    let covers = fg_rect.left <= m.left
        && fg_rect.top <= m.top
        && fg_rect.right >= m.right
        && fg_rect.bottom >= m.bottom;
    if !covers {
        return false;
    }
    let style = GetWindowLongW(fg, GWL_STYLE) as u32;
    let maximized = IsZoomed(fg) != 0;
    let ordinary_frame = (style & WS_POPUP) == 0
        && ((style & WS_THICKFRAME) != 0 || (style & WS_CAPTION) == WS_CAPTION);
    !maximized || !ordinary_frame
}

thread_local! {
    static OUTSIDE_HOOK_STATE: RefCell<(HHOOK, HWND)> = const { RefCell::new((0, 0)) };
}

unsafe extern "system" fn island_outside_mouse_hook(
    code: i32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32
        && matches!(w as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
    {
        let pt = (*(l as *const MSLLHOOKSTRUCT)).pt;
        let target_hwnd = OUTSIDE_HOOK_STATE.with(|s| s.borrow().1);
        if target_hwnd != 0 && IsWindow(target_hwnd) != 0 {
            if let Some(cell) = slot(target_hwnd) {
                if let Ok(st) = cell.try_borrow() {
                    if st.expanded && !st.menu_open {
                        let pr = pill_screen_rect(target_hwnd, &st);
                        let inside = pt.x >= pr.left - 4
                            && pt.x <= pr.right + 4
                            && pt.y >= pr.top - 4
                            && pt.y <= pr.bottom + 4;
                        if !inside {
                            PostMessageW(target_hwnd, WM_ISLAND_OUTSIDE_CLICK, 0, 0);
                        }
                    }
                }
            }
        }
    }
    CallNextHookEx(0, code, w, l)
}

unsafe fn sync_outside_mouse_hook(hwnd: HWND, watch: bool) {
    OUTSIDE_HOOK_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        if watch {
            st.1 = hwnd;
            if st.0 == 0 {
                let module = GetModuleHandleW(null());
                st.0 = SetWindowsHookExW(WH_MOUSE_LL, Some(island_outside_mouse_hook), module, 0);
            }
        } else if st.0 != 0 {
            UnhookWindowsHookEx(st.0);
            st.0 = 0;
            st.1 = 0;
        }
    });
}

#[repr(C)]
struct SystemPowerStatusRaw {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PowerStatus {
    has_battery: bool,
    battery_percent: Option<u8>,
    charging: bool,
    plugged: bool,
}

fn parse_power_status(ac_line_status: u8, battery_flag: u8, battery_life_percent: u8) -> PowerStatus {
    let has_battery = (battery_flag & 128) == 0 && battery_flag != 255;
    if !has_battery {
        return PowerStatus::default();
    }
    PowerStatus {
        has_battery: true,
        battery_percent: (battery_life_percent <= 100).then_some(battery_life_percent),
        charging: (battery_flag & 8) != 0,
        plugged: ac_line_status == 1,
    }
}

fn sample_power_status() -> PowerStatus {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemPowerStatus(lpSystemPowerStatus: *mut SystemPowerStatusRaw) -> i32;
    }
    let mut raw: SystemPowerStatusRaw = unsafe { zeroed() };
    if unsafe { GetSystemPowerStatus(&mut raw) } == 0 {
        return PowerStatus::default();
    }
    parse_power_status(raw.ac_line_status, raw.battery_flag, raw.battery_life_percent)
}

fn battery_status_label(power: PowerStatus, lang: Language) -> String {
    if power.charging {
        tr(lang, "充电中", "充電中", "Charging")
    } else if power.plugged {
        if power.battery_percent.is_some_and(|p| p >= 100) {
            tr(lang, "电量已满", "電量已滿", "Fully charged")
        } else {
            tr(lang, "已接通电源", "已接通電源", "Plugged in")
        }
    } else {
        tr(lang, "电池供电", "電池供電", "On battery")
    }
    .to_string()
}

const WM_POWERBROADCAST_MSG: u32 = 0x0218;

/// Detects user-facing laptop power events (AC plugged/unplugged, fully charged,
/// low battery <= 20%) so the island smoothly pops down a hardware toast capsule.
fn detect_power_event(
    prev: PowerStatus,
    next: PowerStatus,
    low_battery_warned: &mut bool,
    lang: Language,
) -> Option<(String, u32, bool, u64)> {
    if !next.has_battery {
        *low_battery_warned = false;
        return None;
    }
    if next.plugged || next.battery_percent.is_some_and(|p| p >= 25) {
        *low_battery_warned = false;
    }
    let pct_suffix = next
        .battery_percent
        .map(|p| format!(" {p}%"))
        .unwrap_or_default();
    if prev.has_battery && !prev.plugged && next.plugged {
        let label = if next.battery_percent.is_some_and(|p| p >= 100) {
            format!("{}{}", tr(lang, "已接通电源 · 电量已满", "已接通電源 · 電量已滿", "Power connected · Full"), pct_suffix)
        } else {
            format!("{}{}", tr(lang, "已接通电源 · 充电中", "已接通電源 · 充電中", "Power connected · Charging"), pct_suffix)
        };
        return Some((label, 0x34D399, true, 3200));
    }
    if prev.has_battery && prev.plugged && !next.plugged {
        let label = format!(
            "{}{}",
            tr(lang, "电池供电 · 剩余", "電池供電 · 剩餘", "On battery ·"),
            pct_suffix
        );
        return Some((label, 0xF59E0B, false, 3200));
    }
    if prev.has_battery
        && prev.charging
        && next.plugged
        && next.battery_percent.is_some_and(|p| p >= 100)
        && prev.battery_percent.is_some_and(|p| p < 100)
    {
        return Some((
            tr(lang, "电量已充满 100%", "電量已充滿 100%", "Battery fully charged 100%").to_string(),
            0x34D399,
            true,
            3200,
        ));
    }
    if !next.plugged
        && !*low_battery_warned
        && next.battery_percent.is_some_and(|p| p <= 20)
    {
        *low_battery_warned = true;
        let label = format!(
            "{}{} · {}",
            tr(lang, "电量偏低", "電量偏低", "Low battery"),
            pct_suffix,
            tr(lang, "请连接电源", "請連接電源", "Plug in charger")
        );
        return Some((label, 0xF87171, false, 4200));
    }
    None
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct AudioHwStatus {
    available: bool,
    volume: u8,
    muted: bool,
    device_id: String,
    device_name: String,
    is_bluetooth: bool,
}

fn is_bluetooth_audio_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const KEYWORDS: &[&str] = &[
        "bluetooth",
        "airpods",
        "buds",
        "freebuds",
        "earbuds",
        "wh-1000",
        "wf-1000",
        "bose",
        "beats",
        "jabra",
        "hands-free",
        "bthhfenum",
        "bth",
        "蓝牙",
        "无线耳机",
    ];
    KEYWORDS.iter().any(|k| lower.contains(k))
}

fn compact_audio_device_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "默认音频".to_string();
    }
    let cleaned = trimmed
        .strip_prefix("耳机 (")
        .or_else(|| trimmed.strip_prefix("扬声器 ("))
        .or_else(|| trimmed.strip_prefix("Headphones ("))
        .or_else(|| trimmed.strip_prefix("Speakers ("))
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(trimmed);
    let mut out = String::new();
    for (idx, ch) in cleaned.chars().enumerate() {
        if idx >= 18 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn sample_audio_hw_status() -> AudioHwStatus {
    use windows::core::GUID;
    use windows::Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{
            eConsole, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator,
            MMDeviceEnumerator,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_APARTMENTTHREADED, STGM_READ,
        },
    };

    const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };

    unsafe {
        let init_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let res = (|| -> Option<AudioHwStatus> {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let device_id = device
                .GetId()
                .ok()
                .and_then(|raw| {
                    let s = raw.to_string().ok();
                    CoTaskMemFree(Some(raw.0.cast()));
                    s
                })
                .unwrap_or_default();
            let device_name = device
                .OpenPropertyStore(STGM_READ)
                .ok()
                .and_then(|store| store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME).ok())
                .map(|val| val.to_string().trim().to_string())
                .unwrap_or_default();
            let is_bluetooth = is_bluetooth_audio_name(&device_name);
            let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            let scalar = endpoint.GetMasterVolumeLevelScalar().ok()?.clamp(0.0, 1.0);
            let muted = endpoint.GetMute().ok()?.as_bool();
            Some(AudioHwStatus {
                available: true,
                volume: (scalar * 100.0).round() as u8,
                muted,
                device_id,
                device_name,
                is_bluetooth,
            })
        })();
        if init_ok {
            CoUninitialize();
        }
        res.unwrap_or_default()
    }
}

fn detect_audio_hw_event(
    prev: &AudioHwStatus,
    next: &AudioHwStatus,
    lang: Language,
) -> Option<(String, u32, bool, u64)> {
    if !prev.available || !next.available {
        return None;
    }
    if !prev.device_id.is_empty()
        && !next.device_id.is_empty()
        && prev.device_id != next.device_id
    {
        let short = compact_audio_device_name(&next.device_name);
        if next.is_bluetooth {
            return Some((
                format!(
                    "{} · {short}",
                    tr(lang, "蓝牙音频已连接", "藍牙音訊已連線", "Bluetooth Audio")
                ),
                0x38BDF8,
                true,
                2800,
            ));
        }
        if prev.is_bluetooth {
            return Some((
                format!(
                    "{} · {short}",
                    tr(lang, "蓝牙已断开", "藍牙已斷線", "Bluetooth Disconnected")
                ),
                0xF59E0B,
                false,
                2600,
            ));
        }
        return Some((
            format!(
                "{} · {short}",
                tr(lang, "音频输出", "音訊輸出", "Audio Output")
            ),
            0x60A5FA,
            true,
            2400,
        ));
    }
    if prev.muted != next.muted {
        if next.muted {
            return Some((
                tr(lang, "系统已静音", "系統已靜音", "Muted").to_string(),
                0xF87171,
                false,
                1800,
            ));
        }
        return Some((
            format!(
                "{} {}%",
                tr(lang, "音量", "音量", "Volume"),
                next.volume
            ),
            0x34D399,
            false,
            1800,
        ));
    }
    if prev.volume != next.volume {
        let accent = if next.volume == 0 { 0xF87171 } else { 0x38BDF8 };
        return Some((
            format!(
                "{} {}%",
                tr(lang, "音量", "音量", "Volume"),
                next.volume
            ),
            accent,
            false,
            1700,
        ));
    }
    None
}

/// Read-only QA metrics: wParam 0=wakes, 1=samples, 2=text writes,
/// 3=paints, 4=WM_TIMER received, 5=expanded, 6=component scale.
const METRICS: u32 = WM_APP + 0x4d0;

struct State {
    view: View,
    music: Option<MusicControls>,
    external_media: Option<crate::gsmtc::ExternalMediaSnapshot>,
    media_observer: Option<crate::SystemMediaObserver>,
    media_wheel: crate::MediaWheel,
    external_pinned: bool,
    local_progress: Option<(f32, String)>,
    consumer: Option<std::rc::Rc<crate::reminders::Consumer>>,
    profile: String,
    feed: Option<PerformanceFeed>,
    snapshot: Option<Snapshot>,
    cached_snapshot: Option<(Snapshot, std::time::Instant)>,
    instant_mem: Option<(f32, f64, f64)>,
    weather: Option<harbor_weather_panel::Store>,
    clock_due: std::time::Instant,
    time_text: String,
    clock_hms: String,
    clock_day_progress: f32,
    clock_week_progress: f32,
    clock_day_label: String,
    clock_week_label: String,
    date_compact: String,
    date_expanded: String,
    perf_status_override: Option<String>,
    status_override: Option<String>,
    reminder: Option<harbor_todo_core::delivery::DeliveryAttempt>,
    reminder_since: std::time::Instant,
    reminder_acknowledged: bool,
    expanded: bool,
    active: bool,
    hovered: bool,
    topmost: bool,
    summoned: bool,
    auto_hide: bool,
    tucked: bool,
    shape: IslandShape,
    material: IslandMaterial,
    hide_fullscreen: bool,
    fullscreen_suppressed: bool,
    session_watch: harbor_performance_panel::SessionWatch,
    hover_interval_ms: u32,
    hover_expand: bool,
    show_battery: bool,
    compact_monitor: bool,
    compact_sampler: SamplingSubscription<WindowsSampler>,
    compact_reading: Option<String>,
    hover_expanded: bool,
    hover_enter_since: Option<std::time::Instant>,
    hover_leave_collapse_since: Option<std::time::Instant>,
    care_water_mins: u16,
    care_stand_mins: u16,
    care_water_due: std::time::Instant,
    care_stand_due: std::time::Instant,
    menu_open: bool,
    outside_lbtn_was_down: bool,
    expanded_at: std::time::Instant,
    expanded_fg: HWND,
    movement: Option<movement::Press>,
    anchor_center_x: i32,
    anchor_top_y: i32,
    has_anchor: bool,
    saved_offset_x: i32,
    saved_top_y: Option<i32>,
    snap_center_guide: bool,
    hover_action: Option<HitAction>,
    pressed_action: Option<HitAction>,
    seek: Option<crate::SeekDrag>,
    last_activity: std::time::Instant,
    leave_since: Option<std::time::Instant>,
    last_frame: std::time::Instant,
    anim_running: bool,
    pulse_phase: f32,
    compact_width_dip: f32,
    motion: IslandMotion,
    percent: u16,
    dpi: u32,
    scale: f32,
    prefs: Preferences,
    policy: RuntimePolicy,
    theme_accent: u32,
    is_default_profile: bool,
    power: PowerStatus,
    power_due: std::time::Instant,
    low_battery_warned: bool,
    audio_hw: AudioHwStatus,
    audio_hw_due: std::time::Instant,
    display_mode: String,
    last_monitor_area: RECT,
    tab: ExpandTab,
    session: Session,
    activities: Frame,
    activity_due: std::time::Instant,
    sec_tick_due: std::time::Instant,
    notices: Notices,
    clip_history: Vec<ClipRecord>,
    clip_next_id: u64,
    clip_last_seq: u32,
    clip_self_seq: u32,
    clip_flash: Option<(u64, std::time::Instant)>,
    clip_retries: u8,
    stash_files: Vec<String>,
    stash_press: Option<stash::Press>,
    stash_offset: usize,
    stash_copied_until: Option<std::time::Instant>,
    last_track_sig: String,
    canvas: Option<IslandCanvas>,
    scales: ScaleMenu,
    metrics: [u64; 5],
    displayed_reminder_title: String,
}
type Slot = RefCell<State>;

impl State {
    fn local_active(&self) -> bool {
        crate::prefer_local(self.view.active.then(|| self.music.as_ref().is_some_and(|music| music.playing)),
            self.external_media.as_ref().map(|media| media.playing), self.external_pinned)
    }

    fn media_controls(&self) -> [bool; 3] {
        if self.primary() != Some(Activity::Media) {
            [false; 3]
        } else if self.local_active() {
            [self.music.is_some(); 3]
        } else {
            self.external_media.as_ref().map_or([false; 3], |track| track.actions.map(|action| action.is_some()))
        }
    }

    fn update_music(&mut self, reader: Option<&MusicReader>, observation: &Observation) {
        let controls = reader.and_then(|source| source.controls(observation));
        if controls != self.music { self.cancel_media_press(); }
        self.music = controls;
        self.local_progress = local_progress(observation);
        self.status_override = None;
    }

    fn cancel_media_press(&mut self) {
        self.seek = None;
        self.media_wheel = crate::MediaWheel::default();
        if matches!(self.pressed_action, Some(HitAction::PlayPause | HitAction::Previous | HitAction::Next | HitAction::Seek)) {
            self.pressed_action = None;
        }
    }

    fn seek_target(&self) -> Option<(u64, crate::SeekRange)> {
        if !self.expanded || self.local_active() || self.primary() != Some(Activity::Media) { return None; }
        let track = self.external_media.as_ref()?;
        Some((track.target, track.timeline?.seek?))
    }

    fn media_playing(&self) -> Option<bool> {
        if self.local_active() {
            self.music.as_ref().map(|music| music.playing)
        } else {
            self.external_media.as_ref().map(|media| media.playing)
        }
    }

    fn primary(&self) -> Option<Activity> {
        if self.reminder.is_some() { return None; }
        self.activities.primary(self.media_playing())
    }

    fn active_toast(&self) -> Option<&Toast> {
        self.notices.active(std::time::Instant::now(), self.reminder.is_some() || self.hovered || self.menu_open || self.movement.is_some())
    }

    fn suspended(&self) -> bool {
        self.session_watch.paused() || self.fullscreen_suppressed
    }

    fn show_monitor(&self) -> bool {
        self.compact_monitor && !self.suspended() && !self.policy.pause_background_effects
            && !self.expanded && !self.active && self.primary().is_none() && !should_hide_idle(self)
            && self.reminder.is_none() && self.active_toast().is_none()
    }

    fn refresh_monitor(&mut self, visible: bool) -> bool {
        self.compact_sampler.set_active(visible && self.show_monitor());
        let next = self.compact_sampler.tick().map(|metrics| metrics.compact_label());
        let changed = self.compact_reading != next;
        self.compact_reading = next;
        changed
    }
}

unsafe fn slot<'a>(hwnd: HWND) -> Option<&'a Slot> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Slot).as_ref()
}

fn estimate_text_dip(value: &str) -> f32 {
    value
        .chars()
        .map(|ch| if ch.is_ascii() { 6.8 } else { 12.2 })
        .sum()
}

fn adaptive_compact_width(
    active: bool,
    title: &str,
    has_media_controls: bool,
    show_battery_capsule: bool,
) -> f32 {
    let bat_extra = if show_battery_capsule {
        COMPACT_BATTERY_EXTRA_W
    } else {
        0.0
    };
    let idle_w = COMPACT_IDLE[0] + bat_extra;
    let max_w = if show_battery_capsule {
        COMPACT_MAX_WIDTH_BATTERY
    } else {
        COMPACT_MAX_WIDTH
    };
    if !active {
        return idle_w;
    }
    let text_dip = estimate_text_dip(title).min(200.0);
    let chrome_dip = if has_media_controls { 142.0 } else { 114.0 } + bat_extra;
    (text_dip + chrome_dip).clamp(idle_w, max_w)
}

fn local_deadline(millis: i64) -> Option<String> {
    let ticks = u64::try_from(millis.checked_add(11_644_473_600_000)?)
        .ok()?
        .checked_mul(10_000)?;
    let source = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = unsafe { zeroed() };
    let mut local = unsafe { zeroed() };
    if unsafe {
        FileTimeToSystemTime(&source, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
    } {
        return None;
    }
    Some(format!(
        "{:02}-{:02} {:02}:{:02}",
        local.wMonth, local.wDay, local.wHour, local.wMinute
    ))
}

fn island_window_title(language: Language) -> &'static str {
    tr(
        language,
        "HarborDesk · 活动小岛",
        "HarborDesk · 活動小島",
        "HarborDesk · Activity Island",
    )
}

fn format_rate(bps: f64) -> String {
    if !bps.is_finite() || bps < 1024.0 {
        format!("{} B/s", bps.max(0.0).round() as u64)
    } else if bps < 1024.0 * 1024.0 {
        format!("{:.1} KB/s", bps / 1024.0)
    } else {
        format!("{:.1} MB/s", bps / (1024.0 * 1024.0))
    }
}

fn reduced_motion_enabled(policy: &RuntimePolicy) -> bool {
    if policy.pause_background_effects {
        return true;
    }
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    ok != 0 && enabled == 0
}

fn should_hide_idle(s: &State) -> bool {
    s.tucked
        && s.auto_hide
        && !s.hovered
        && !s.expanded
        && !s.active
        && s.primary().is_none()
        && !s.menu_open
        && s.movement.is_none()
        && s.active_toast().is_none()
        && s.reminder.is_none()
}

fn target_geometry(s: &State) -> (f32, f32, f32) {
    if !s.expanded {
        if let Some(toast) = s.active_toast() {
            let w = (estimate_text_dip(&toast.text) + 124.0).clamp(248.0, COMPACT_MAX_WIDTH);
            let h = COMPACT_IDLE[1] + 4.0;
            return (w, h, h * 0.5);
        }
        let show_bat = s.power.has_battery && s.show_battery;
        let bat_extra = if show_bat {
            COMPACT_BATTERY_EXTRA_W
        } else {
            0.0
        };
        let min_w = COMPACT_IDLE[0] + bat_extra;
        let max_w = if show_bat {
            COMPACT_MAX_WIDTH_BATTERY
        } else {
            COMPACT_MAX_WIDTH
        };
        let base_w = if s.show_monitor() {
            260.0 + bat_extra
        } else if let Some(label) = s.primary().and_then(|item| s.activities.label(item, s.prefs.language)) {
            adaptive_compact_width(true, &label, false, show_bat).max(232.0 + bat_extra)
        } else {
            s.compact_width_dip.clamp(min_w, max_w)
        };
        if s.hovered && !should_hide_idle(s) {
            let w = (base_w + 16.0).min(max_w);
            let h = COMPACT_IDLE[1] + 4.0;
            (w, h, h * 0.5)
        } else {
            (base_w, COMPACT_IDLE[1], COMPACT_IDLE[1] * 0.5)
        }
    } else {
        let extra_h = if s.tab == ExpandTab::Monitor && s.power.has_battery {
            BATTERY_EXTRA_H
        } else {
            0.0
        };
        if s.active || s.reminder.is_some() || s.primary().is_some() {
            (EXPANDED_ACTIVE[0], EXPANDED_ACTIVE[1] + extra_h, 26.0)
        } else {
            (EXPANDED_IDLE[0], EXPANDED_IDLE[1] + extra_h, 26.0)
        }
    }
}

fn format_mm_ss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

fn local_progress(observation: &Observation) -> Option<(f32, String)> {
    let Observation::Live(sample) = observation else { return None };
    let total = sample.duration_ms.filter(|duration| *duration > 0)?;
    let position = sample.position_ms?.min(total);
    Some((position as f32 / total as f32, format!("{} / {}",
        format_mm_ss(position as f64 / 1000.0), format_mm_ss(total as f64 / 1000.0))))
}

fn build_model(s: &State) -> RenderModel {
    let activity = s.primary();
    let playing_opt = s.media_playing();
    let count = s.activities.items(playing_opt.is_some()).count();
    let focus = s.activities.focus;
    let mut view = s.view.clone();
    if let Some(label) = activity.and_then(|item| s.activities.label(item, s.prefs.language)) {
        view.active = true;
        view.title = label;
        view.details = if count > 1 {
            tr(s.prefs.language, "点击切换活动 · Ctrl + 滚轮", "點擊切換活動 · Ctrl + 滾輪", "Switch activity · Ctrl + wheel")
        } else if activity == Some(Activity::Focus) {
            tr(s.prefs.language, "点击暂停专注", "點擊暫停專注", "Click to pause focus")
        } else {
            tr(s.prefs.language, "正在下载", "正在下載", "Downloading")
        }.into();
    } else if !s.local_active() && s.reminder.is_none() {
        if let Some(ext) = &s.external_media {
            view = ext.to_view();
            let status = s.media_observer.as_ref().and_then(|observer| observer.lyric_status(ext.target));
            let estimated = ext.timeline.is_some_and(|clock| clock.estimated);
            if ext.platform == "网易云音乐" {
                if estimated {
                    view.status = format!("{} · {}", tr(s.prefs.language, "估算进度", "估算進度", "Estimated"), view.status);
                }
                let hint = status.as_ref().and_then(|state| state.hint(s.prefs.language, ext.origin == crate::MediaOrigin::Audio));
                if !ext.artist.is_empty() && (hint.is_some() || matches!(status, Some(crate::LyricStatus::Synced(Some(_))))) {
                    view.status.push_str(&format!(" · {}", ext.artist));
                }
                if let Some(hint) = hint {
                    view.details = hint.into();
                }
            }
            if let Some(crate::LyricStatus::Synced(Some(line))) = status {
                if !s.expanded && ext.playing {
                    view.title = if estimated { format!("≈ ♪ {line}") } else { format!("♪ {line}") };
                }
                view.details = format!("♪ {line}");
            }
        }
    }
    let has_reminder = s.reminder.is_some();
    if let Some(a) = &s.reminder {
        view.active = true;
        view.status = "待办提醒".into();
        view.title = a.notice.title.clone();
        let due = local_deadline(a.key.scheduled_at_ms).unwrap_or_else(|| "时间已到".into());
        let kind = if a.key.occurrence == "once" {
            "单次提醒"
        } else {
            "重复提醒"
        };
        let note = a.notice.notes.trim();
        view.details = if note.is_empty() {
            format!("{due} · {kind}")
        } else {
            format!("{due} · {note}")
        };
    }

    let is_media = activity == Some(Activity::Media);
    let playing = playing_opt == Some(true) && is_media;

    let (cpu_pct, gpu_pct, mem_pct, cpu_ratio, cpu_meta, gpu_ratio, gpu_meta, mem_ratio, mem_meta, net_summary) =
        if let Some(msg) = &s.perf_status_override {
            (
                None,
                None,
                None,
                "CPU".to_string(),
                String::new(),
                "GPU".to_string(),
                String::new(),
                tr(s.prefs.language, "内存", "記憶體", "RAM").to_string(),
                String::new(),
                msg.clone(),
            )
    } else if let Some(frame) = s.snapshot.or_else(|| {
        s.cached_snapshot
            .filter(|(_, ts)| ts.elapsed() <= std::time::Duration::from_secs(5))
            .map(|(snap, _)| snap)
    }) {
        const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
        let m = frame.metrics;
        let cpu = m.cpu_percent.map(|v| v as f32);
        let gpu = m.gpu_percent.map(|v| v as f32);
        let mem_tuple = m
            .memory
            .filter(|r| r.total_bytes > 0 && r.used_bytes <= r.total_bytes)
            .map(|r| {
                (
                    (r.used_bytes as f64 / r.total_bytes as f64 * 100.0) as f32,
                    r.used_bytes as f64 / GIB,
                    r.total_bytes as f64 / GIB,
                )
            })
            .or(s.instant_mem);
        let mem = mem_tuple.map(|(p, _, _)| p);

        let cpu_ratio = match m.cpu_active_cores() {
            Some(active) => format!("CPU {active:.1}/{}核", m.cpu_logical_cores),
            None if m.cpu_logical_cores > 0 => format!("CPU {}核", m.cpu_logical_cores),
            None => "CPU".to_string(),
        };
        let mut cpu_meta_parts = Vec::new();
        if let Some(mhz) = m.cpu_freq_mhz {
            if mhz >= 1000 {
                cpu_meta_parts.push(format!("{:.2}GHz", f64::from(mhz) / 1000.0));
            } else {
                cpu_meta_parts.push(format!("{mhz}MHz"));
            }
        }
        if let Some(w) = m.cpu_power_watts {
            cpu_meta_parts.push(format!("{w:.0}W"));
        }
        let cpu_meta = cpu_meta_parts.join(" · ");

        let gpu_ratio = match m.gpu_vram.filter(|r| r.total_bytes > 0 && r.used_bytes <= r.total_bytes) {
            Some(v) => format!("GPU {:.1}/{:.1}G", v.used_bytes as f64 / GIB, v.total_bytes as f64 / GIB),
            None => "GPU".to_string(),
        };
        let mut gpu_meta_parts = Vec::new();
        if let Some(mhz) = m.gpu_freq_mhz {
            gpu_meta_parts.push(format!("{mhz}MHz"));
        }
        if let Some(w) = m.gpu_power_watts {
            gpu_meta_parts.push(format!("{w:.1}W"));
        }
        if let Some(temp) = m.gpu_temp_c {
            gpu_meta_parts.push(format!("{temp}°C"));
        }
        let gpu_meta = gpu_meta_parts.join(" · ");

        let mem_lbl = tr(s.prefs.language, "内存", "記憶體", "RAM");
        let (mem_ratio, mem_meta) = match mem_tuple {
            Some((_, used_gb, total_gb)) => (
                format!("{mem_lbl} {used_gb:.1}/{total_gb:.0}G"),
                format!(
                    "{} {:.1}G",
                    tr(s.prefs.language, "可用", "可用", "Free"),
                    (total_gb - used_gb).max(0.0)
                ),
            ),
            None => (mem_lbl.to_string(), String::new()),
        };

        let power_suffix = match (m.cpu_power_watts, m.gpu_power_watts, m.system_power_watts) {
            (Some(c), Some(g), _) => format!("   ·   {:.1}W", c + g),
            (_, Some(g), _) => format!("   ·   GPU {:.1}W", g),
            (Some(c), None, _) => format!("   ·   CPU {:.1}W", c),
            (None, None, Some(sys)) => format!("   ·   {:.1}W", sys),
            _ => String::new(),
        };
        let net = match m.network {
            Some(n) => format!(
                "↓ {}   ↑ {}{power_suffix}",
                format_rate(n.download_bytes_per_sec),
                format_rate(n.upload_bytes_per_sec)
            ),
            None => tr(
                s.prefs.language,
                "网络采样就绪中",
                "網路取樣就緒中",
                "Network sampling…",
            )
            .to_string(),
        };
        (cpu, gpu, mem, cpu_ratio, cpu_meta, gpu_ratio, gpu_meta, mem_ratio, mem_meta, net)
    } else {
        let mem_lbl = tr(s.prefs.language, "内存", "記憶體", "RAM");
        let (mem_ratio, mem_meta) = match s.instant_mem {
            Some((_, used_gb, total_gb)) => (
                format!("{mem_lbl} {used_gb:.1}/{total_gb:.0}G"),
                format!(
                    "{} {:.1}G",
                    tr(s.prefs.language, "可用", "可用", "Free"),
                    (total_gb - used_gb).max(0.0)
                ),
            ),
            None => (mem_lbl.to_string(), String::new()),
        };
        (
            None,
            None,
            s.instant_mem.map(|(p, _, _)| p),
            "CPU".to_string(),
            String::new(),
            "GPU".to_string(),
            String::new(),
            mem_ratio,
            mem_meta,
            tr(
                s.prefs.language,
                "正在建立性能采样基线…",
                "正在建立效能取樣基線…",
                "Warming up telemetry…",
            )
            .to_string(),
        )
    };

    let status_badge = s
        .status_override
        .clone()
        .unwrap_or_else(|| view.status.clone());
    let date_text = if s.expanded {
        s.date_expanded.clone()
    } else if s.show_monitor() {
        s.compact_reading.clone().unwrap_or_else(|| harbor_performance_panel::Metrics::default().compact_label())
    } else {
        s.date_compact.clone()
    };
    let lang = s.prefs.language;
    let topmost_label = if s.topmost {
        tr(lang, "已始终置顶", "已始終置頂", "Pinned Top")
    } else {
        tr(lang, "桌面层模式", "桌面層模式", "Desktop Layer")
    }
    .to_string();
    let (toast_text, toast_accent, toast_is_check) = match s.active_toast() {
        Some(t) if !s.expanded => (Some(t.text.clone()), t.accent, t.is_check),
        _ => (None, s.theme_accent, false),
    };
    let now_inst = std::time::Instant::now();
    let clip_items: Vec<ClipPreview> = s
        .clip_history
        .iter()
        .take(4)
        .map(|rec| ClipPreview {
            label: rec.label.clone(),
            tag: rec.tag.to_string(),
            copied_flash: s
                .clip_flash
                .is_some_and(|(id, until)| id == rec.id && now_inst < until),
        })
        .collect();
    let stash_items: Vec<StashPreview> = s
        .stash_files
        .iter()
        .skip(s.stash_offset)
        .take(4)
        .map(|p| StashPreview {
            name: stash::display_name(p, &s.stash_files),
            ext: file_ext_badge(p),
        })
        .collect();
    let stash_copied_flash = s.stash_copied_until.is_some_and(|u| now_inst < u);
    let (album_art, media_progress) = if s.local_active() && is_media {
        (None, s.local_progress.clone())
    } else if is_media {
        if let Some(ext) = &s.external_media {
            let prog = ext.timeline.and_then(|tl| {
                if tl.duration_secs > 1.0 {
                    let pos = tl.current_position(ext.playing);
                    let ratio = (pos / tl.duration_secs) as f32;
                    let label = format!(
                        "{}{} / {}",
                        if tl.estimated { "≈" } else { "" },
                        format_mm_ss(pos),
                        format_mm_ss(tl.duration_secs)
                    );
                    Some((ratio, label))
                } else {
                    None
                }
            });
            let preview = s.seek.and_then(|drag| drag.preview(ext.target, ext.timeline.and_then(|clock| clock.seek)));
            (ext.artwork.clone(), preview.or(prog))
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    RenderModel {
        language: lang,
        pill_w: s.motion.width.value.max(24.0),
        pill_h: s.motion.height.value.max(8.0),
        radius: s.motion.radius.value.max(2.0),
        expand_t: s.motion.expand_t.value,
        hover_t: s.motion.hover_t.value,
        hide_t: s.motion.hide_t.value.clamp(0.0, 1.0),
        tucked: s.tucked,
        expanded: s.expanded,
        active: view.active,
        activity,
        activity_count: count,
        activity_progress: activity.and_then(|item| s.activities.visible_progress(item, media_progress.as_ref().map(|value| value.0))),
        media_controls: s.media_controls(),
        playing,
        has_reminder,
        topmost: s.topmost,
        pulse_phase: s.pulse_phase,
        time_text: s.time_text.clone(),
        date_text,
        status_badge,
        title_text: view.title,
        detail_text: view.details,
        cpu_pct,
        gpu_pct,
        mem_pct,
        cpu_ratio,
        cpu_meta,
        gpu_ratio,
        gpu_meta,
        mem_ratio,
        mem_meta,
        net_summary,
        has_battery: s.power.has_battery,
        show_battery: s.show_battery,
        battery_pct: s.power.battery_percent,
        battery_charging: s.power.charging,
        battery_plugged: s.power.plugged,
        battery_status: battery_status_label(s.power, lang),
        tab: s.tab,
        tab_slide: s.motion.tab_slide.value,
        theme_accent: s.theme_accent,
        clock_hms: s.clock_hms.clone(),
        clock_day_progress: s.clock_day_progress,
        clock_week_progress: s.clock_week_progress,
        clock_day_label: s.clock_day_label.clone(),
        clock_week_label: s.clock_week_label.clone(),
        focus_running: focus.running(),
        focus_preset_mins: focus.minutes,
        focus_remaining_secs: focus.seconds,
        focus_progress: focus.progress(),
        album_art,
        media_progress,
        can_seek: s.seek_target().is_some(),
        snap_center_guide: s.movement.is_some() && s.snap_center_guide,
        toast_text,
        toast_accent,
        toast_is_check,
        shape: s.shape,
        material: s.material,
        clip_items,
        clip_total: s.clip_history.len(),
        stash_items,
        stash_total: s.stash_files.len(),
        stash_offset: s.stash_offset,
        stash_copied_flash,
        complete_label: tr(lang, "完成", "完成", "Done").to_string(),
        topmost_label,
        idle_footer: tr(
            lang,
            "暂无媒体或提醒 · 点外部收起",
            "暫無媒體或提醒 · 點外部收合",
            "Idle · Click outside to collapse",
        )
        .to_string(),
        hover_action: s.hover_action,
        pressed_action: s.pressed_action,
    }
}

fn resolve_monitor_handle(hwnd: HWND, display_mode: &str) -> HMONITOR {
    unsafe {
        let mode = display_mode.trim().to_ascii_lowercase();
        if mode == "cursor" {
            let mut pt: POINT = zeroed();
            if GetCursorPos(&mut pt) != 0 {
                let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                if mon != 0 {
                    return mon;
                }
            }
        } else if let Some(handle) = harbor_app_preferences::display::monitor_for_mode(&mode) {
            return handle;
        }
        let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if primary != 0 {
            primary
        } else {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY)
        }
    }
}

fn monitor_work_area_for_mode(hwnd: HWND, display_mode: &str) -> (RECT, u32) {
    unsafe {
        let monitor = resolve_monitor_handle(hwnd, display_mode);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        let dpi = if monitor != 0
            && GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0
            && dpi_x >= 48
        {
            dpi_x
        } else {
            GetDpiForWindow(hwnd).max(96)
        };
        let area = if monitor != 0 && GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        (area, dpi)
    }
}

fn monitor_work_area(hwnd: HWND) -> RECT {
    let mode = unsafe { slot(hwnd) }
        .map(|cell| cell.borrow().display_mode.clone())
        .unwrap_or_else(|| "primary".to_string());
    monitor_work_area_for_mode(hwnd, &mode).0
}

fn compute_scale(s: &State, area: &RECT) -> f32 {
    let interface_factor = s.prefs.interface_scale.clamp(75, 200) as f32 / 100.0;
    let base = s.dpi as f32 / 96.0 * s.percent as f32 / 100.0 * interface_factor;
    let max_w = EXPANDED_ACTIVE[0] + PAD_X * 2.0;
    let extra_h = if s.power.has_battery {
        BATTERY_EXTRA_H
    } else {
        0.0
    };
    let max_h = EXPANDED_ACTIVE[1] + extra_h + PAD_TOP + PAD_BOTTOM;
    base.min((area.right - area.left) as f32 / max_w)
        .min((area.bottom - area.top) as f32 / max_h)
        .clamp(0.45, 3.0)
}

fn trigger_toast(hwnd: HWND, text: impl Into<String>, accent: u32) {
    trigger_toast_kind(hwnd, text, accent, false, TOAST_DURATION_MS);
}

fn trigger_toast_kind(
    hwnd: HWND,
    text: impl Into<String>,
    accent: u32,
    is_check: bool,
    duration_ms: u64,
) {
    queue_toast(hwnd, ToastKind::Confirmation, text, accent, is_check, duration_ms);
}

fn queue_toast(
    hwnd: HWND,
    kind: ToastKind,
    text: impl Into<String>,
    accent: u32,
    is_check: bool,
    duration_ms: u64,
) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    let should_show = {
        let mut s = cell.borrow_mut();
        if s.expanded || s.suspended() {
            false
        } else {
            s.notices.push(kind, text.into(), accent, is_check, duration_ms);
            s.tucked = false;
            s.last_activity = std::time::Instant::now();
            s.reminder.is_none()
        }
    };
    if should_show {
        unsafe {
            apply_island_z_order(hwnd);
        }
        sync_targets(hwnd, false);
    }
}

unsafe fn capture_clipboard_update(hwnd: HWND) {
    let Some(cell) = slot(hwnd) else {
        return;
    };
    let seq = GetClipboardSequenceNumber();
    {
        let mut s = cell.borrow_mut();
        if seq == s.clip_last_seq {
            return;
        }
        if seq == s.clip_self_seq {
            s.clip_last_seq = seq;
            return;
        }
    }
    let Some(payload) = read_system_clipboard(hwnd) else {
        let retry = {
            let mut s = cell.borrow_mut();
            if s.clip_retries < 4 {
                s.clip_retries += 1;
                true
            } else {
                s.clip_last_seq = seq;
                s.clip_retries = 0;
                false
            }
        };
        if retry {
            SetTimer(hwnd, CLIP_RETRY_TIMER, 45, None);
        }
        return;
    };
    let (toast_msg, was_expanded) = {
        let mut s = cell.borrow_mut();
        s.clip_last_seq = seq;
        s.clip_retries = 0;
        let (tag, label, toast) = describe_payload(&payload);
        if let Some(pos) = s.clip_history.iter().position(|r| r.same_content(&payload)) {
            let rec = s.clip_history.remove(pos);
            s.clip_history.insert(0, rec);
        } else {
            let id = s.clip_next_id;
            s.clip_next_id = s.clip_next_id.wrapping_add(1).max(1);
            s.clip_history.insert(
                0,
                ClipRecord {
                    id,
                    payload,
                    label,
                    tag,
                },
            );
            s.clip_history.truncate(CLIP_HISTORY_LIMIT);
        }
        if s.is_default_profile {
            save_clip_history(&s.clip_history);
        }
        (toast, s.expanded)
    };
    if was_expanded {
        present_now(hwnd);
    } else {
        trigger_toast_kind(hwnd, toast_msg, 0x34D399, true, 1900);
    }
}

unsafe fn handle_dropped_files(hwnd: HWND, hdrop: HDROP) {
    let dropped = read_drop_paths(hdrop);
    DragFinish(hdrop);
    if dropped.is_empty() {
        return;
    }
    let Some(cell) = slot(hwnd) else {
        return;
    };
    let (added_count, first_name, was_expanded) = {
        let mut s = cell.borrow_mut();
        if s.is_default_profile { s.stash_files = stash::files(); }
        let added = stash::merge(&mut s.stash_files, &dropped);
        s.stash_offset = 0;
        if s.is_default_profile {
            tools::store_stash(&s.stash_files);
        }
        let first = dropped
            .first()
            .map(|p| file_display_name(p))
            .unwrap_or_else(|| "文件".into());
        (added.max(1), first, s.expanded)
    };
    let msg = if added_count > 1 {
        format!("已暂存 · {first_name} 等 {added_count} 项")
    } else {
        format!("已暂存 · {first_name}")
    };
    if was_expanded {
        present_now(hwnd);
    } else {
        trigger_toast_kind(hwnd, msg, 0x34D399, true, 2100);
    }
}

fn persist_shell_state(state: &State) {
    if !state.is_default_profile {
        return;
    }
    let topmost = state.topmost;
    let auto_hide = state.auto_hide;
    let percent = state.percent;
    let offset_x = state.saved_offset_x;
    let top_y = state.saved_top_y;
    let shape = shape_to_str(state.shape).to_string();
    let material = material_to_str(state.material).to_string();
    let hide_fullscreen = state.hide_fullscreen;
    let hover_expand = state.hover_expand;
    let show_battery = state.show_battery;
    let compact_monitor = state.compact_monitor;
    let care_water_mins = state.care_water_mins;
    let care_stand_mins = state.care_stand_mins;
    let _ = harbor_app_preferences::shell_state::update_in_env(|s| {
        s.island_topmost = topmost;
        s.island_auto_hide = auto_hide;
        s.island_scale_percent = percent;
        s.island_offset_x = offset_x;
        s.island_top_y = top_y;
        s.island_shape = shape;
        s.island_material = material;
        s.island_hide_fullscreen = hide_fullscreen;
        s.island_hover_expand = hover_expand;
        s.island_show_battery = show_battery;
        s.island_compact_monitor = compact_monitor;
        s.island_care_water_mins = care_water_mins;
        s.island_care_stand_mins = care_stand_mins;
    });
}

fn start_anim(hwnd: HWND) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    let need = {
        let mut s = cell.borrow_mut();
        if s.anim_running || s.suspended() {
            false
        } else {
            s.anim_running = true;
            s.last_frame = std::time::Instant::now();
            true
        }
    };
    if need {
        unsafe {
            SetTimer(hwnd, ANIM_TIMER, ANIM_FRAME_MS, None);
        }
    }
}

fn stop_anim(hwnd: HWND) {
    unsafe {
        KillTimer(hwnd, ANIM_TIMER);
    }
    if let Some(cell) = unsafe { slot(hwnd) } {
        cell.borrow_mut().anim_running = false;
    }
}

fn present_now(hwnd: HWND) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    if cell.borrow().suspended() {
        return;
    }
    let mode = cell.borrow().display_mode.clone();
    let (area, mon_dpi) = monitor_work_area_for_mode(hwnd, &mode);
    let mut s = cell.borrow_mut();
    if mon_dpi >= 48 {
        s.dpi = mon_dpi;
    }
    if s.last_monitor_area.left != area.left
        || s.last_monitor_area.top != area.top
        || s.last_monitor_area.right != area.right
        || s.last_monitor_area.bottom != area.bottom
    {
        s.last_monitor_area = area;
        s.has_anchor = s.movement.is_some_and(|press| press.moved);
    }
    s.scale = compute_scale(&s, &area);
    let scale = s.scale;
    if !s.has_anchor {
        let default_cx = area.left + (area.right - area.left) / 2;
        let default_top = if s.shape == IslandShape::Notch {
            area.top
        } else {
            area.top + (8.0 * scale).round() as i32
        };
        s.anchor_center_x = default_cx + (s.saved_offset_x as f32 * scale).round() as i32;
        s.anchor_top_y = s
            .saved_top_y
            .map(|dip| area.top + (dip as f32 * scale).round() as i32)
            .unwrap_or(default_top);
        s.has_anchor = true;
    }
    let model = build_model(&s);
    s.displayed_reminder_title.clear();
    let total_w_px = ((model.pill_w + PAD_X * 2.0) * scale).ceil().max(4.0) as i32;
    let total_h_px = ((model.pill_h + PAD_TOP + PAD_BOTTOM) * scale)
        .ceil()
        .max(4.0) as i32;
    let pad_x_px = (PAD_X * scale).round() as i32;
    let pad_top_px = (PAD_TOP * scale).round() as i32;
    let pad_bot_px = (PAD_BOTTOM * scale).round() as i32;
    let min_x = area.left - pad_x_px;
    let min_y = area.top - pad_top_px;
    let screen_x = (s.anchor_center_x - total_w_px / 2)
        .clamp(min_x, (area.right - total_w_px + pad_x_px).max(min_x));
    let base_screen_y = (s.anchor_top_y - pad_top_px)
        .clamp(min_y, (area.bottom - total_h_px + pad_bot_px).max(min_y));
    if s.movement.is_some_and(|press| press.moved) {
        s.anchor_center_x = screen_x + total_w_px / 2;
        s.anchor_top_y = base_screen_y + pad_top_px;
    }
    let hide_lift_px =
        ((model.pill_h + PAD_TOP + 16.0) * scale * model.hide_t.clamp(0.0, 1.0)).round() as i32;
    let screen_y = base_screen_y - hide_lift_px;
    let canvas = s.canvas.take();
    drop(s);
    if let Some(mut canvas) = canvas.or_else(|| unsafe { IslandCanvas::new().ok() }) {
        let presented = unsafe { canvas.present(hwnd, screen_x, screen_y, scale, &model) };
        let mut s = cell.borrow_mut();
        s.canvas = Some(canvas);
        if presented && model.has_reminder && model.hide_t < 0.5 {
            s.displayed_reminder_title = model.title_text.clone();
        }
        s.metrics[3] += 1;
    }
}

fn sync_targets(hwnd: HWND, snap: bool) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    let (scales_menu, percent) = {
        let mut s = cell.borrow_mut();
        let (tw, th, tr) = target_geometry(&s);
        let expanded = s.expanded;
        let hovered = s.hovered;
        let hidden = should_hide_idle(&s);
        let reduced = reduced_motion_enabled(&s.policy);
        if snap || reduced {
            s.motion.snap(tw, th, tr, expanded, hovered, hidden);
        } else {
            s.motion.set_targets(tw, th, tr, expanded, hovered, hidden);
        }
        (s.scales.0, s.percent)
    };
    unsafe {
        CheckMenuRadioItem(
            scales_menu,
            SCALE_FIRST,
            SCALE_FIRST + 4,
            SCALE_FIRST + SCALES.iter().position(|p| *p == percent).unwrap_or(1) as u32,
            MF_BYCOMMAND,
        );
    }
    present_now(hwnd);
    if !snap {
        start_anim(hwnd);
    }
}

fn render(hwnd: HWND) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    let (need_anim, z_changed) = {
        let mut s = cell.borrow_mut();
        let active_view = if s.reminder.is_some() {
            true
        } else if s.local_active() {
            true
        } else {
            s.external_media.as_ref().is_some_and(|e| e.to_view().active)
        };
        let title = if let Some(a) = &s.reminder {
            a.notice.title.clone()
        } else if s.local_active() {
            s.view.title.clone()
        } else if let Some(ext) = &s.external_media {
            ext.to_view().title
        } else {
            String::new()
        };
        let playing_opt = s.media_playing();
        let has_compact_play = s.media_controls()[1];
        let playing = playing_opt.unwrap_or(false) && s.reminder.is_none();
        let prev_active = s.active;
        s.active = active_view;
        s.compact_width_dip = adaptive_compact_width(
            active_view,
            &title,
            has_compact_play,
            s.power.has_battery && s.show_battery,
        );
        if active_view {
            s.tucked = false;
            s.last_activity = std::time::Instant::now();
        }
        let track_toast = if playing && !title.is_empty() {
            let sig = title.clone();
            if s.last_track_sig != sig {
                let had_prev = !s.last_track_sig.is_empty() || !prev_active;
                s.last_track_sig = sig;
                if had_prev && !s.expanded {
                    let prefix = tr(s.prefs.language, "正在播放", "播放中", "Now playing");
                    Some(format!("{prefix} · {title}"))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            if !active_view {
                s.last_track_sig.clear();
            }
            None
        };
        if let Some(msg) = track_toast.filter(|_| !s.suspended()) {
            s.notices.push(ToastKind::Track, msg, 0x34D399, false, TOAST_DURATION_MS);
            s.tucked = false;
            s.last_activity = std::time::Instant::now();
        }
        let (tw, th, tr) = target_geometry(&s);
        let expanded = s.expanded;
        let hovered = s.hovered;
        let hidden = should_hide_idle(&s);
        s.motion.set_targets(tw, th, tr, expanded, hovered, hidden);
        s.metrics[2] += 1;
        (
            s.motion.needs_frame() || (playing && s.primary() == Some(Activity::Media)
                && s.active_toast().is_none() && !reduced_motion_enabled(&s.policy)),
            prev_active != active_view || s.reminder.is_some() || s.active_toast().is_some()
                || (!s.topmost && !s.summoned && !s.expanded
                    && unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }),
        )
    };
    if z_changed {
        unsafe {
            apply_island_z_order(hwnd);
        }
    }
    present_now(hwnd);
    if need_anim {
        start_anim(hwnd);
    }
}

fn step_animation(hwnd: HWND) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    let keep_running = {
        let mut s = cell.borrow_mut();
        if !s.anim_running || s.suspended() {
            return;
        }
        let now = std::time::Instant::now();
        let dt = now.duration_since(s.last_frame).as_secs_f32();
        s.last_frame = now;
        let reduced = reduced_motion_enabled(&s.policy);
        let moving = s.motion.step(dt, reduced);
        let playing = s.primary() == Some(Activity::Media) && s.active_toast().is_none()
            && s.media_playing() == Some(true);
        if playing && !reduced {
            s.pulse_phase = (s.pulse_phase + dt * 4.8) % std::f32::consts::TAU;
        }
        moving || (playing && !reduced)
    };
    present_now(hwnd);
    if !keep_running {
        stop_anim(hwnd);
    }
}

fn refresh_clock(hwnd: HWND, state: &Slot) {
    let now = std::time::Instant::now();
    if now < state.borrow().clock_due {
        return;
    }
    let mut local = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut local) };
    let elapsed = u64::from(local.wSecond) * 1000 + u64::from(local.wMilliseconds);
    let weather = state.borrow().weather.as_ref().and_then(|store| {
        let current = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        store.compact_weather(current.as_secs())
    });
    let day = ["日", "一", "二", "三", "四", "五", "六"][local.wDayOfWeek as usize];
    let date = format!("{}月{}日 周{day}", local.wMonth, local.wDay);
    let time = format!("{:02}:{:02}", local.wHour, local.wMinute);
    let hms = format!("{:02}:{:02}:{:02}", local.wHour, local.wMinute, local.wSecond);
    let secs_today = u32::from(local.wHour.min(23)) * 3600
        + u32::from(local.wMinute.min(59)) * 60
        + u32::from(local.wSecond.min(59));
    let day_prog = secs_today as f32 / 86_400.0;
    let weekday_mon1 = ((local.wDayOfWeek as u32 % 7) + 6) % 7 + 1;
    let week_prog = ((weekday_mon1 - 1) as f32 + day_prog) / 7.0;
    {
        let mut s = state.borrow_mut();
        s.clock_due = now + std::time::Duration::from_millis(60_010 - elapsed.min(60_000));
        s.time_text = time;
        s.clock_hms = hms;
        s.clock_day_progress = day_prog;
        s.clock_week_progress = week_prog;
        s.clock_day_label = format!("今日已过 {}%", (day_prog * 100.0).round() as u32);
        s.clock_week_label = format!("本周进度 {}%", (week_prog * 100.0).round() as u32);
        s.date_expanded = match &weather {
            Some(w) => format!("{date} · {w}"),
            None => date.clone(),
        };
        s.date_compact = match &weather {
            Some(w) => format!("周{day} · {w}"),
            None => date,
        };
        s.metrics[2] += 1;
    }
    present_now(hwnd);
}

fn refresh_live_seconds(state: &mut State) -> bool {
    let now = std::time::Instant::now();
    let mut repaint = false;
    if state.expanded && state.tab == ExpandTab::Clock && now >= state.sec_tick_due {
        let mut local: SYSTEMTIME = unsafe { zeroed() };
        unsafe { GetLocalTime(&mut local) };
        state.clock_hms = format!("{:02}:{:02}:{:02}", local.wHour, local.wMinute, local.wSecond);
        let secs_today = u32::from(local.wHour.min(23)) * 3600
            + u32::from(local.wMinute.min(59)) * 60
            + u32::from(local.wSecond.min(59));
        let day_prog = secs_today as f32 / 86_400.0;
        let weekday_mon1 = ((local.wDayOfWeek as u32 % 7) + 6) % 7 + 1;
        let week_prog = ((weekday_mon1 - 1) as f32 + day_prog) / 7.0;
        state.clock_day_progress = day_prog;
        state.clock_week_progress = week_prog;
        state.clock_day_label = format!("今日已过 {}%", (day_prog * 100.0).round() as u32);
        state.clock_week_label = format!("本周进度 {}%", (week_prog * 100.0).round() as u32);
        state.sec_tick_due = now + std::time::Duration::from_millis(250);
        repaint = true;
    } else if state.primary() == Some(Activity::Media)
        && !state.local_active()
        && state.reminder.is_none()
        && state.external_media.as_ref().is_some_and(|ext| {
            ext.playing && ext.timeline.is_some_and(|tl| tl.duration_secs > 1.0)
        })
        && now >= state.sec_tick_due
    {
        state.sec_tick_due = now + std::time::Duration::from_millis(500);
        repaint = true;
    }
    repaint
}

fn refresh_activities(hwnd: HWND, cell: &Slot) {
    let (changed, completed, language) = {
        let mut state = cell.borrow_mut();
        let now = std::time::Instant::now();
        if now < state.activity_due { return; }
        state.activity_due = now + std::time::Duration::from_secs(1);
        let can_present = !state.hovered && !state.expanded && state.movement.is_none() && !state.menu_open && state.reminder.is_none();
        let (next, completed) = state.session.poll(can_present);
        let changed = state.activities != next;
        state.activities = next;
        let sample_changed = state.refresh_monitor(true);
        (changed || sample_changed, completed, state.prefs.language)
    };
    if completed {
        queue_toast(hwnd, ToastKind::Focus, Focus::complete_label(language), 0x34D399, false, TOAST_DURATION_MS);
    }
    if changed || completed { render(hwnd); }
}

fn cycle_activity(hwnd: HWND, reverse: bool) {
    let Some(cell) = (unsafe { slot(hwnd) }) else { return };
    {
        let mut state = cell.borrow_mut();
        let Some(current) = state.primary() else { return };
        let mut items: Vec<_> = state.activities.items(state.media_playing().is_some()).collect();
        if reverse { items.reverse(); }
        let Some(index) = items.iter().position(|item| *item == current) else { return };
        let next = items[(index + 1) % items.len()];
        let command = if next == Activity::Media && state.media_playing() == Some(false) {
            Command::PeekPaused
        } else { Command::Select(Some(next)) };
        state.activities = state.session.command(command);
    }
    render(hwnd);
}

fn sync_performance(hwnd: HWND, visible: bool) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    {
        let mut state = cell.borrow_mut();
        state.refresh_monitor(visible);
        if !visible || state.suspended() || !state.expanded || state.tab != ExpandTab::Monitor {
            if let Some(snap) = state.snapshot {
                state.cached_snapshot = Some((snap, std::time::Instant::now()));
            }
            state.feed = None;
            state.snapshot = None;
            state.perf_status_override = None;
            return;
        }
        state.instant_mem = instant_memory_reading();
        if state.policy.pause_background_effects {
            state.feed = None;
            state.snapshot = None;
            state.perf_status_override = Some(
                tr(
                    state.prefs.language,
                    "游戏模式已暂停性能采样",
                    "遊戲模式已暫停效能取樣",
                    "Game mode paused telemetry",
                )
                .to_string(),
            );
        } else if state.feed.is_none() {
            state.feed = PerformanceFeed::start(hwnd, &state.profile).ok();
            state.perf_status_override = if state.feed.is_some() {
                None
            } else {
                Some(
                    tr(
                        state.prefs.language,
                        "性能采样不可用",
                        "效能取樣不可用",
                        "Telemetry unavailable",
                    )
                    .to_string(),
                )
            };
        }
    }
    present_now(hwnd);
}

fn render_performance(hwnd: HWND) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    {
        let mut state = cell.borrow_mut();
        let Some(feed) = &state.feed else {
            return;
        };
        state.snapshot = feed.latest();
        if let Some(snap) = state.snapshot {
            state.cached_snapshot = Some((snap, std::time::Instant::now()));
        }
        state.perf_status_override = None;
    }
    present_now(hwnd);
}

fn execute_action(hwnd: HWND, action: HitAction) {
    match action {
        HitAction::Collapse => {
            set_expanded(hwnd, false);
            return;
        }
        HitAction::ToggleTopmost => {
            handle_command(hwnd, CMD_TOGGLE_TOPMOST);
            return;
        }
        HitAction::ExpandMonitor => {
            if let Some(cell) = unsafe { slot(hwnd) } {
                let mut s = cell.borrow_mut();
                s.tab = ExpandTab::Monitor;
                let reduced = reduced_motion_enabled(&s.policy);
                s.motion
                    .set_tab_target(tab_to_index(ExpandTab::Monitor), reduced);
                s.sec_tick_due = std::time::Instant::now();
                let _ = refresh_live_seconds(&mut s);
            }
            set_expanded(hwnd, true);
            return;
        }
        HitAction::TabMonitor
        | HitAction::TabClock
        | HitAction::TabFocus
        | HitAction::TabClipboard
        | HitAction::TabStash => {
            let next = match action {
                HitAction::TabMonitor => ExpandTab::Monitor,
                HitAction::TabClock => ExpandTab::Clock,
                HitAction::TabFocus => ExpandTab::Focus,
                HitAction::TabClipboard => ExpandTab::Clipboard,
                _ => ExpandTab::Stash,
            };
            if let Some(cell) = unsafe { slot(hwnd) } {
                let mut s = cell.borrow_mut();
                s.tab = next;
                if next == ExpandTab::Stash {
                    if s.is_default_profile { s.stash_files = stash::files(); }
                    s.stash_offset = 0;
                }
                let reduced = reduced_motion_enabled(&s.policy);
                s.motion.set_tab_target(tab_to_index(next), reduced);
                s.sec_tick_due = std::time::Instant::now();
                let _ = refresh_live_seconds(&mut s);
            }
            sync_performance(hwnd, unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 });
            sync_targets(hwnd, false);
            return;
        }
        HitAction::ClipClear => {
            if let Some(cell) = unsafe { slot(hwnd) } {
                let mut s = cell.borrow_mut();
                s.clip_history.clear();
                s.clip_flash = None;
                if s.is_default_profile {
                    save_clip_history(&s.clip_history);
                }
            }
            present_now(hwnd);
            return;
        }
        HitAction::ClipDelete(idx) => {
            if let Some(cell) = unsafe { slot(hwnd) } {
                let mut s = cell.borrow_mut();
                let i = idx as usize;
                if i < s.clip_history.len() {
                    s.clip_history.remove(i);
                    if s.is_default_profile {
                        save_clip_history(&s.clip_history);
                    }
                }
            }
            present_now(hwnd);
            return;
        }
        HitAction::ClipCopy(idx) => {
            if let Some(cell) = unsafe { slot(hwnd) } {
                let item = {
                    let s = cell.borrow();
                    s.clip_history.get(idx as usize).cloned()
                };
                if let Some(rec) = item {
                    if unsafe { write_payload_to_clipboard(hwnd, &rec.payload) } {
                        let seq = unsafe { GetClipboardSequenceNumber() };
                        let mut s = cell.borrow_mut();
                        s.clip_self_seq = seq;
                        s.clip_last_seq = seq;
                        s.clip_flash = Some((
                            rec.id,
                            std::time::Instant::now()
                                + std::time::Duration::from_millis(1200),
                        ));
                    }
                }
            }
            present_now(hwnd);
            return;
        }
        HitAction::StashOpen(idx) => {
            if let Some(cell) = unsafe { slot(hwnd) } {
                let path = {
                    let state = cell.borrow();
                    state.stash_files.get(state.stash_offset + idx as usize).cloned()
                };
                if let Some(p) = path {
                    unsafe {
                        open_stashed_file(&p);
                    }
                }
            }
            return;
        }
        HitAction::StashDelete(idx) => {
            if let Some(cell) = unsafe { slot(hwnd) } {
                let mut s = cell.borrow_mut();
                let index = s.stash_offset + idx as usize;
                if s.is_default_profile && stash::files() != s.stash_files {
                    s.stash_files = stash::files();
                    s.stash_offset = 0;
                } else if index < s.stash_files.len() {
                    s.stash_files.remove(index);
                    if s.stash_offset >= s.stash_files.len() { s.stash_offset = s.stash_offset.saturating_sub(4); }
                    if s.is_default_profile {
                        tools::store_stash(&s.stash_files);
                    }
                }
            }
            present_now(hwnd);
            return;
        }
        HitAction::StashCopyAll => {
            if let Some(cell) = unsafe { slot(hwnd) } {
                let paths = cell.borrow().stash_files.clone();
                if !paths.is_empty()
                    && unsafe { write_payload_to_clipboard(hwnd, &ClipPayload::Files(paths)) }
                {
                    let seq = unsafe { GetClipboardSequenceNumber() };
                    let mut s = cell.borrow_mut();
                    s.clip_self_seq = seq;
                    s.clip_last_seq = seq;
                    s.stash_copied_until =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(1200));
                }
            }
            present_now(hwnd);
            return;
        }
        HitAction::StashClear => {
            if let Some(cell) = unsafe { slot(hwnd) } {
                let mut s = cell.borrow_mut();
                if s.is_default_profile && !stash::clear(&s.stash_files) {
                    s.stash_files = stash::files();
                } else {
                    s.stash_files.clear();
                }
                s.stash_offset = 0;
                s.stash_copied_until = None;
            }
            present_now(hwnd);
            return;
        }
        HitAction::CycleActivity => {
            cycle_activity(hwnd, false);
            return;
        }
        HitAction::FocusToggle | HitAction::FocusReset | HitAction::FocusPreset15
        | HitAction::FocusPreset25 | HitAction::FocusPreset45 => {
            let command = match action {
                HitAction::FocusToggle => Command::Toggle,
                HitAction::FocusReset => Command::Reset,
                HitAction::FocusPreset15 => Command::Preset(15),
                HitAction::FocusPreset45 => Command::Preset(45),
                _ => Command::Preset(25),
            };
            if let Some(cell) = unsafe { slot(hwnd) } {
                let mut state = cell.borrow_mut();
                state.activities = state.session.command(command);
                state.activity_due = std::time::Instant::now() + std::time::Duration::from_secs(1);
            }
            render(hwnd);
            return;
        }
        _ => {}
    }
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    let (music, external_playing, observer, local_active, reminder, consumer) = {
        let state = cell.borrow();
        (
            state.music.clone(),
            state.external_media.as_ref().map(|ext| (ext.target, ext.playing)),
            state.media_observer.clone(),
            state.local_active(),
            state.reminder.clone(),
            state.consumer.clone(),
        )
    };
    if let Some(attempt) = reminder {
        if action != HitAction::Complete {
            return;
        }
        let Some(consumer) = consumer else {
            return;
        };
        match consumer.complete(&attempt) {
            Ok(true) => {
                {
                    let mut s = cell.borrow_mut();
                    s.reminder = None;
                    s.status_override = None;
                }
                render(hwnd);
            }
            Ok(false) => {
                cell.borrow_mut().status_override = Some("提醒已变化，请查看待办".into());
                present_now(hwnd);
            }
            Err(_) => {
                cell.borrow_mut().status_override = Some("未能完成，请刷新待办".into());
                present_now(hwnd);
            }
        }
    } else if local_active {
        if let Some(music) = music {
            let cmd = match action {
                HitAction::Previous => MusicAction::Previous,
                HitAction::PlayPause if music.playing => MusicAction::Pause,
                HitAction::PlayPause => MusicAction::Resume,
                HitAction::Next => MusicAction::Next,
                _ => return,
            };
            if !music.post(cmd) {
                cell.borrow_mut().status_override = Some("播放器已断开".into());
                present_now(hwnd);
            }
        }
    } else if let (Some((target, playing)), Some(observer)) = (external_playing, observer) {
        let cmd = match action {
            HitAction::Previous => MusicAction::Previous,
            HitAction::PlayPause if playing => MusicAction::Pause,
            HitAction::PlayPause => MusicAction::Resume,
            HitAction::Next => MusicAction::Next,
            _ => return,
        };
        if !observer.control(target, cmd) {
            cell.borrow_mut().status_override = Some("系统媒体会话已断开".into());
            present_now(hwnd);
        }
    }
}

fn set_expanded(hwnd: HWND, expanded: bool) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    let changed = {
        let mut s = cell.borrow_mut();
        if s.expanded == expanded {
            false
        } else {
            s.expanded = expanded;
            s.seek = None;
            s.stash_press = None;
            if expanded && s.is_default_profile && s.tab == ExpandTab::Stash {
                s.stash_files = stash::files();
                s.stash_offset = 0;
            }
            s.hover_enter_since = None;
            s.hover_leave_collapse_since = None;
            if expanded {
                s.power = sample_power_status();
                s.power_due = std::time::Instant::now() + std::time::Duration::from_secs(2);
            } else {
                s.hover_expanded = false;
            }
            s.hover_action = None;
            s.pressed_action = None;
            s.clock_due = std::time::Instant::now();
            s.last_activity = std::time::Instant::now();
            s.tucked = false;
            s.outside_lbtn_was_down = false;
            if expanded {
                s.expanded_at = std::time::Instant::now();
                s.expanded_fg = unsafe { GetForegroundWindow() };
            } else {
                s.expanded_fg = 0;
            }
            true
        }
    };
    if !changed {
        return;
    }
    if expanded {
        unsafe {
            // Drain any latched click bit from the click that opened the island.
            let _ = GetAsyncKeyState(VK_LBUTTON as i32);
            sync_outside_mouse_hook(hwnd, true);
        }
    } else {
        unsafe {
            sync_outside_mouse_hook(hwnd, false);
        }
    }
    unsafe {
        apply_island_z_order(hwnd);
    }
    sync_performance(hwnd, unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 });
    sync_targets(hwnd, false);
}

fn toggle(hwnd: HWND) {
    let next = unsafe { slot(hwnd) }
        .map(|cell| !cell.borrow().expanded)
        .unwrap_or(false);
    set_expanded(hwnd, next);
}

unsafe fn find_island_ceiling(island_hwnd: HWND) -> HWND {
    let own_pid = GetCurrentProcessId();
    let mut shell_pid: u32 = 0;
    let shell = GetShellWindow();
    if shell != 0 {
        GetWindowThreadProcessId(shell, &mut shell_pid);
    }
    let mut current = GetTopWindow(0);
    let mut lowest: HWND = 0;
    let mut steps = 0usize;
    while current != 0 && steps < 400 {
        steps += 1;
        if current != island_hwnd && IsWindowVisible(current) != 0 && IsIconic(current) == 0 {
            let ex = GetWindowLongPtrW(current, GWL_EXSTYLE) as u32;
            let style = GetWindowLongPtrW(current, GWL_STYLE) as u32;
            let is_topmost = (ex & WS_EX_TOPMOST) != 0;
            let is_tool = (ex & WS_EX_TOOLWINDOW) != 0;
            let is_child = (style & WS_CHILD) != 0;
            if !is_topmost && !is_tool && !is_child {
                let mut pid = 0u32;
                GetWindowThreadProcessId(current, &mut pid);
                if pid != own_pid && pid != shell_pid {
                    let mut rc: RECT = zeroed();
                    if GetWindowRect(current, &mut rc) != 0
                        && (rc.right - rc.left) >= 80
                        && (rc.bottom - rc.top) >= 60
                    {
                        lowest = current;
                    }
                }
            }
        }
        current = GetWindow(current, GW_HWNDNEXT);
    }
    lowest
}

unsafe fn apply_island_z_order(hwnd: HWND) {
    let Some(cell) = slot(hwnd) else {
        return;
    };
    let above_apps = {
        let s = cell.borrow();
        s.topmost || s.summoned || s.expanded || s.reminder.is_some() || s.active_toast().is_some()
    };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if above_apps {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        return;
    }
    if (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST) != 0 {
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
    }
    let ceiling = find_island_ceiling(hwnd);
    let after = if ceiling != 0 { ceiling } else { HWND_TOP };
    SetWindowPos(hwnd, after, 0, 0, 0, 0, flags);
}

unsafe fn pill_screen_rect(hwnd: HWND, s: &State) -> RECT {
    let mut wr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    let pad_x = (PAD_X * s.scale).round() as i32;
    let pad_top = (PAD_TOP * s.scale).round() as i32;
    let pad_bot = (PAD_BOTTOM * s.scale).round() as i32;
    RECT {
        left: wr.left + pad_x,
        top: wr.top + pad_top,
        right: (wr.right - pad_x).max(wr.left + pad_x + 1),
        bottom: (wr.bottom - pad_bot).max(wr.top + pad_top + 1),
    }
}

fn poll_interval_ms(
    locked: bool,
    suppressed: bool,
    interactive: bool,
    edge_wake: bool,
    deadline: Option<std::time::Duration>,
) -> u32 {
    if locked {
        return 0;
    }
    if suppressed {
        return 500;
    }
    let interval = if interactive { 65 } else if edge_wake { 140 } else { 320 };
    deadline.map_or(interval, |remaining| {
        remaining.as_millis().clamp(10, u128::from(interval)) as u32
    })
}

unsafe fn sync_hover_timer(hwnd: HWND, pointer_event: bool) {
    let Some(cell) = slot(hwnd) else {
        return;
    };
    let mut state = cell.borrow_mut();
    let now = std::time::Instant::now();
    let mut deadline = state.active_toast().map(|toast| toast.expires_at);
    if state.activities.focus.running() || !state.activities.downloads.is_empty() {
        let tick = state.activity_due;
        deadline = Some(deadline.map_or(tick, |due| due.min(tick)));
    }
    let delay = poll_interval_ms(
        state.session_watch.paused(),
        state.fullscreen_suppressed || IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0,
        pointer_event || state.hovered || state.expanded || state.movement.is_some() || state.leave_since.is_some(),
        state.tucked || !state.topmost,
        deadline.map(|due| due.saturating_duration_since(now)),
    );
    if state.hover_interval_ms == delay
        || (pointer_event && state.hover_interval_ms > 0 && state.hover_interval_ms < delay)
    {
        return;
    }
    if delay == 0 {
        KillTimer(hwnd, HOVER_TIMER);
    } else if SetTimer(hwnd, HOVER_TIMER, delay, None) == 0 {
        return;
    }
    state.hover_interval_ms = delay;
}

unsafe fn poll_island_hover_and_summon(hwnd: HWND) {
    let Some(cell) = slot(hwnd) else {
        return;
    };
    if cell.borrow().session_watch.paused() || IsIconic(hwnd) != 0 {
        return;
    }
    if cell.borrow().movement.is_some() && GetAsyncKeyState(VK_ESCAPE as i32) < 0 {
        SendMessageW(hwnd, WM_CANCELMODE, 0, 0);
    }
    let hide_fs = cell.borrow().hide_fullscreen;
    let fs_now = hide_fs && is_fullscreen_covering_monitor(hwnd);
    let prev_fs = cell.borrow().fullscreen_suppressed;
    if fs_now != prev_fs {
        cell.borrow_mut().fullscreen_suppressed = fs_now;
        if fs_now {
            SendMessageW(hwnd, WM_CANCELMODE, 0, 0);
            stop_anim(hwnd);
            set_expanded(hwnd, false);
            sync_performance(hwnd, false);
            ShowWindow(hwnd, SW_HIDE);
            return;
        } else {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            apply_island_z_order(hwnd);
            sync_performance(hwnd, true);
            render(hwnd);
        }
    }
    if fs_now || IsWindowVisible(hwnd) == 0 {
        return;
    }
    refresh_activities(hwnd, cell);
    let mut pt: POINT = zeroed();
    if GetCursorPos(&mut pt) == 0 {
        return;
    }
    let mode_now = cell.borrow().display_mode.clone();
    let (area, mon_dpi) = monitor_work_area_for_mode(hwnd, &mode_now);
    let lbtn_state = GetAsyncKeyState(VK_LBUTTON as i32) as u16;
    let lbtn_down = (lbtn_state & 0x8000) != 0;
    let lbtn_latched = (lbtn_state & 0x0001) != 0;

    let (
        need_targets,
        need_z,
        need_collapse,
        need_hover_expand,
        need_repaint,
        care_toast,
        power_toast,
        audio_toast,
    ) = {
        let mut s = cell.borrow_mut();
        if s.movement.is_some() || s.seek.is_some() || s.stash_press.is_some() {
            return;
        }
        let mut monitor_switched = false;
        if !s.expanded
            && (s.last_monitor_area.left != area.left
                || s.last_monitor_area.top != area.top
                || s.last_monitor_area.right != area.right
                || s.last_monitor_area.bottom != area.bottom)
        {
            s.last_monitor_area = area;
            if mon_dpi >= 48 {
                s.dpi = mon_dpi;
            }
            s.has_anchor = false;
            monitor_switched = true;
        }
        let now = std::time::Instant::now();
        let toast_expired = s.notices.expire(now);
        if toast_expired && s.active_toast().is_none() {
            s.last_activity = now
                .checked_sub(std::time::Duration::from_millis(2200))
                .unwrap_or(now);
        }
        let mut clip_flash_expired = false;
        if s.clip_flash.is_some_and(|(_, until)| now >= until) {
            s.clip_flash = None;
            clip_flash_expired = true;
        }
        if s.stash_copied_until.is_some_and(|until| now >= until) {
            s.stash_copied_until = None;
            clip_flash_expired = true;
        }
        let mut care_toast: Option<&'static str> = None;
        if s.care_water_mins > 0 && now >= s.care_water_due {
            s.care_water_due = now + std::time::Duration::from_secs(u64::from(s.care_water_mins) * 60);
            care_toast = Some("喝水提醒 · 补充一口温水");
        } else if s.care_stand_mins > 0 && now >= s.care_stand_due {
            s.care_stand_due = now + std::time::Duration::from_secs(u64::from(s.care_stand_mins) * 60);
            care_toast = Some("久坐提醒 · 起身舒展一下");
        }
        let sec_repaint = refresh_live_seconds(&mut s);
        let mut power_changed = false;
        let mut power_visual_changed = false;
        let mut power_toast: Option<(String, u32, bool, u64)> = None;
        if now >= s.power_due {
            let next_power = sample_power_status();
            power_changed = next_power.has_battery != s.power.has_battery;
            power_visual_changed = next_power != s.power;
            let lang = s.prefs.language;
            power_toast = detect_power_event(s.power, next_power, &mut s.low_battery_warned, lang);
            s.power = next_power;
            s.power_due = now + std::time::Duration::from_secs(if s.expanded { 2 } else { 3 });
        }
        let mut audio_toast: Option<(String, u32, bool, u64)> = None;
        if now >= s.audio_hw_due {
            let next_audio = sample_audio_hw_status();
            let lang = s.prefs.language;
            audio_toast = detect_audio_hw_event(&s.audio_hw, &next_audio, lang);
            s.audio_hw = next_audio;
            s.audio_hw_due = now + std::time::Duration::from_millis(320);
        }
        let pr = pill_screen_rect(hwnd, &s);
        let is_visibly_present = s.motion.hide_t.value < 0.85;
        let over_pill = is_visibly_present
            && pt.x >= pr.left - 6
            && pt.x <= pr.right + 6
            && pt.y >= pr.top - 6
            && pt.y <= pr.bottom + 6;
        let center_x = if s.has_anchor {
            s.anchor_center_x
        } else {
            area.left + (area.right - area.left) / 2
        };
        let trigger_half = (s.compact_width_dip * s.scale * 0.55).max(140.0).round() as i32;
        let trigger_l = (center_x - trigger_half).max(area.left);
        let trigger_r = (center_x + trigger_half).min(area.right);
        let in_top_trigger = pt.y <= area.top + 8 && pt.x >= trigger_l && pt.x <= trigger_r;

        let mut collapse = false;
        let mut hover_expand_now = false;
        if s.expanded && !s.menu_open {
            let fresh_click = (lbtn_down && !s.outside_lbtn_was_down) || lbtn_latched;
            let fg_now = GetForegroundWindow();
            let fg_switched = fg_now != 0
                && fg_now != hwnd
                && s.expanded_fg != 0
                && fg_now != s.expanded_fg;
            let past_grace = s.expanded_at.elapsed() >= std::time::Duration::from_millis(180);
            if past_grace && ((fresh_click && !over_pill) || (fg_switched && !over_pill)) {
                collapse = true;
            }
            if s.hover_expanded && !over_pill {
                match s.hover_leave_collapse_since {
                    None => s.hover_leave_collapse_since = Some(now),
                    Some(since) if since.elapsed() >= std::time::Duration::from_millis(550) => {
                        collapse = true;
                    }
                    _ => {}
                }
            } else {
                s.hover_leave_collapse_since = None;
            }
            s.outside_lbtn_was_down = lbtn_down;
        } else {
            s.outside_lbtn_was_down = lbtn_down;
            if s.hover_expand && !s.menu_open && over_pill {
                match s.hover_enter_since {
                    None => s.hover_enter_since = Some(now),
                    Some(since) if since.elapsed() >= std::time::Duration::from_millis(320) => {
                        s.hover_expanded = true;
                        s.hover_enter_since = None;
                        hover_expand_now = true;
                    }
                    _ => {}
                }
            } else {
                s.hover_enter_since = None;
            }
        }

        let prev_hover = s.hovered;
        let prev_summoned = s.summoned;
        let prev_tucked = s.tucked;
        s.hovered = over_pill;
        if !over_pill && s.hover_action.is_some() {
            s.hover_action = None;
        }

        let keeping_awake = in_top_trigger
            || over_pill
            || s.expanded
            || s.active
            || s.primary().is_some()
            || s.menu_open
            || s.active_toast().is_some()
            || s.reminder.is_some();
        if keeping_awake {
            if s.active_toast().is_none() {
                s.last_activity = now;
            }
            s.leave_since = None;
            if in_top_trigger && !s.topmost {
                s.summoned = true;
            }
            if s.tucked {
                s.tucked = false;
            }
        } else {
            if s.summoned && !s.topmost {
                match s.leave_since {
                    None => s.leave_since = Some(std::time::Instant::now()),
                    Some(since) if since.elapsed() >= std::time::Duration::from_millis(550) => {
                        s.summoned = false;
                        s.leave_since = None;
                    }
                    _ => {}
                }
            }
            if s.auto_hide
                && !s.active
                && !s.expanded
                && s.primary().is_none()
                && !s.menu_open
                && s.active_toast().is_none()
                && s.reminder.is_none()
                && s.last_activity.elapsed() >= std::time::Duration::from_millis(IDLE_HIDE_DELAY_MS)
            {
                s.tucked = true;
            }
        }
        (
            prev_hover != s.hovered
                || prev_tucked != s.tucked
                || toast_expired
                || power_changed
                || monitor_switched,
            prev_summoned != s.summoned || toast_expired,
            collapse,
            hover_expand_now,
            sec_repaint || clip_flash_expired || power_visual_changed,
            care_toast,
            power_toast,
            audio_toast,
        )
    };
    if let Some((text, accent, is_check, dur)) = power_toast {
        queue_toast(hwnd, ToastKind::Power, text, accent, is_check, dur);
    }
    if let Some((text, accent, is_check, dur)) = audio_toast {
        queue_toast(hwnd, ToastKind::Audio, text, accent, is_check, dur);
    }
    if let Some(msg) = care_toast {
        queue_toast(hwnd, ToastKind::Care, msg, 0xF59E0B, false, 4500);
    }
    if need_hover_expand {
        set_expanded(hwnd, true);
        return;
    }
    if need_collapse {
        set_expanded(hwnd, false);
        return;
    }
    if need_z {
        apply_island_z_order(hwnd);
    }
    if need_targets {
        sync_targets(hwnd, false);
    } else if need_repaint {
        present_now(hwnd);
    }
}

struct ScaleMenu(HMENU);
impl Drop for ScaleMenu {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                DestroyMenu(self.0);
            }
        }
    }
}

fn menu() -> Result<ScaleMenu, String> {
    unsafe {
        let scales = CreatePopupMenu();
        if scales == 0 {
            return Err("无法创建活动小岛菜单".into());
        }
        AppendMenuW(
            scales,
            MF_STRING,
            CMD_TOGGLE_TOPMOST as usize,
            wide("始终置顶（关闭则沉入桌面层）").as_ptr(),
        );
        AppendMenuW(
            scales,
            MF_STRING,
            CMD_TOGGLE_AUTOHIDE as usize,
            wide("空闲自动收拢为细胶囊").as_ptr(),
        );
        AppendMenuW(scales, MF_SEPARATOR, 0, null());
        let ok = SCALES.iter().enumerate().all(|(i, n)| {
            AppendMenuW(
                scales,
                MF_STRING,
                (SCALE_FIRST + i as u32) as usize,
                wide(&format!("缩放   {n}%")).as_ptr(),
            ) != 0
        });
        AppendMenuW(scales, MF_SEPARATOR, 0, null());
        AppendMenuW(
            scales,
            MF_STRING,
            CMD_HIDE_ISLAND as usize,
            wide("关闭灵动岛").as_ptr(),
        );
        if !ok {
            DestroyMenu(scales);
            return Err("无法填充活动小岛缩放菜单".into());
        }
        Ok(ScaleMenu(scales))
    }
}

fn reload_preferences(hwnd: HWND) {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return;
    };
    let prefs = load_from_env();
    let lang = prefs.language;
    let policy = current_runtime_policy(&prefs);
    let theme_accent = load_studio_theme_accent();
    let shell_display_mode = harbor_app_preferences::shell_state::load_from_env().shell_display_mode;
    let mut display_changed = false;
    {
        let mut state = cell.borrow_mut();
        state.prefs = prefs;
        state.policy = policy;
        state.theme_accent = theme_accent;
        if state.is_default_profile && state.display_mode != shell_display_mode {
            state.display_mode = shell_display_mode;
            state.has_anchor = false;
            display_changed = true;
        }
    }
    unsafe {
        SetWindowTextW(hwnd, wide(island_window_title(lang)).as_ptr());
    }
    sync_performance(hwnd, unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 });
    sync_targets(hwnd, display_changed);
}

fn hit_at_client(s: &State, client_x: i32, client_y: i32) -> (Option<HitAction>, bool) {
    let scale = s.scale.max(0.25);
    let dx = client_x as f32 / scale;
    let dy = client_y as f32 / scale;
    let model = build_model(s);
    for z in hit_zones(&model) {
        if z.rect.contains(dx, dy) {
            return (Some(z.action), true);
        }
    }
    (None, pill_bounds(&model).contains(dx, dy))
}

fn key(hwnd: HWND, key_code: usize, repeated: bool) -> bool {
    if repeated {
        return matches!(key_code as u16, VK_ESCAPE | VK_SPACE | VK_RETURN);
    }
    match key_code as u16 {
        VK_ESCAPE => {
            if unsafe { slot(hwnd) }.is_some_and(|cell| {
                let state = cell.borrow();
                state.movement.is_some() || state.seek.is_some() || state.stash_press.is_some()
            }) {
                unsafe { SendMessageW(hwnd, WM_CANCELMODE, 0, 0); }
                return true;
            }
            let expanded = unsafe { slot(hwnd) }.is_some_and(|c| c.borrow().expanded);
            if expanded {
                set_expanded(hwnd, false);
            } else {
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
            true
        }
        VK_SPACE | VK_RETURN => {
            toggle(hwnd);
            true
        }
        _ => false,
    }
}

fn handle_command(hwnd: HWND, id: u32) -> bool {
    let Some(cell) = (unsafe { slot(hwnd) }) else {
        return false;
    };
    match id {
        CMD_TOGGLE_TOPMOST => {
            let next = {
                let mut s = cell.borrow_mut();
                s.topmost = !s.topmost;
                if s.topmost {
                    s.summoned = false;
                }
                persist_shell_state(&s);
                s.topmost
            };
            unsafe {
                apply_island_z_order(hwnd);
            }
            trigger_toast(
                hwnd,
                if next {
                    "已开启始终置顶"
                } else {
                    "已切回桌面层"
                },
                0x38BDF8,
            );
            present_now(hwnd);
            true
        }
        CMD_SHOW_PERSISTENT => {
            {
                let mut s = cell.borrow_mut();
                s.auto_hide = false;
                s.tucked = false;
                s.last_activity = std::time::Instant::now();
                persist_shell_state(&s);
            }
            sync_targets(hwnd, false);
            true
        }
        CMD_TOGGLE_AUTOHIDE => {
            let next = {
                let mut s = cell.borrow_mut();
                s.auto_hide = !s.auto_hide;
                if !s.auto_hide {
                    s.tucked = false;
                }
                s.last_activity = std::time::Instant::now();
                persist_shell_state(&s);
                s.auto_hide
            };
            trigger_toast(
                hwnd,
                if next {
                    "已开启空闲自动贴顶隐去"
                } else {
                    "已关闭自动隐去 · 常驻显示"
                },
                0x38BDF8,
            );
            sync_targets(hwnd, false);
            true
        }
        CMD_HIDE_ISLAND => {
            let result = crate::apply_enabled_change(false, || {
                if unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } == 0 {
                    return Err("无法关闭灵动岛".into());
                }
                Ok(())
            });
            if result.is_err() {
                set_expanded(hwnd, false);
                trigger_toast(hwnd, "关闭失败，请稍后重试", 0xF59E0B);
            }
            true
        }
        CMD_OPEN_STUDIO => {
            open_dock_studio();
            true
        }
        CMD_SWITCH_MACOS_STYLE => {
            send_dock_command(188);
            true
        }
        CMD_SHAPE_CAPSULE | CMD_SHAPE_NOTCH => {
            let next = if id == CMD_SHAPE_NOTCH {
                IslandShape::Notch
            } else {
                IslandShape::Capsule
            };
            let area = monitor_work_area(hwnd);
            {
                let mut s = cell.borrow_mut();
                s.shape = next;
                s.saved_top_y = None;
                s.anchor_top_y = if next == IslandShape::Notch {
                    area.top
                } else {
                    area.top + (8.0 * s.scale).round() as i32
                };
                persist_shell_state(&s);
            }
            trigger_toast_kind(
                hwnd,
                if next == IslandShape::Notch {
                    "已切换为贴顶刘海形态"
                } else {
                    "已切换为悬浮胶囊形态"
                },
                0x38BDF8,
                true,
                1800,
            );
            present_now(hwnd);
            true
        }
        CMD_MAT_OBSIDIAN | CMD_MAT_LIQUID | CMD_MAT_FROSTED | CMD_MAT_ACRYLIC => {
            let (next, label) = match id {
                CMD_MAT_LIQUID => (IslandMaterial::Liquid, "已切换为液态玻璃材质"),
                CMD_MAT_FROSTED => (IslandMaterial::Frosted, "已切换为磨砂玻璃材质"),
                CMD_MAT_ACRYLIC => (IslandMaterial::Acrylic, "已切换为深色亚克力材质"),
                _ => (IslandMaterial::Obsidian, "已切换为经典纯黑材质"),
            };
            {
                let mut s = cell.borrow_mut();
                s.material = next;
                persist_shell_state(&s);
            }
            trigger_toast_kind(hwnd, label, 0x38BDF8, true, 1800);
            present_now(hwnd);
            true
        }
        CMD_TOGGLE_FULLSCREEN_HIDE => {
            let next = {
                let mut s = cell.borrow_mut();
                s.hide_fullscreen = !s.hide_fullscreen;
                if !s.hide_fullscreen {
                    s.fullscreen_suppressed = false;
                }
                persist_shell_state(&s);
                s.hide_fullscreen
            };
            trigger_toast_kind(
                hwnd,
                if next {
                    "已开启全屏自动避让"
                } else {
                    "已关闭全屏自动避让"
                },
                0x38BDF8,
                true,
                1800,
            );
            true
        }
        CMD_TOGGLE_HOVER_EXPAND => {
            let next = {
                let mut s = cell.borrow_mut();
                s.hover_expand = !s.hover_expand;
                s.hover_enter_since = None;
                persist_shell_state(&s);
                s.hover_expand
            };
            trigger_toast_kind(
                hwnd,
                if next {
                    "已开启悬停自动展开"
                } else {
                    "已切回点击展开"
                },
                0x38BDF8,
                true,
                1800,
            );
            true
        }
        CMD_COMPACT_MONITOR => {
            {
                let mut state = cell.borrow_mut();
                state.compact_monitor = !state.compact_monitor;
                state.refresh_monitor(true);
                persist_shell_state(&state);
            }
            sync_targets(hwnd, false);
            true
        }
        CMD_TOGGLE_SHOW_BATTERY => {
            let next = {
                let mut s = cell.borrow_mut();
                s.show_battery = !s.show_battery;
                s.tucked = false;
                s.last_activity = std::time::Instant::now();
                persist_shell_state(&s);
                s.show_battery
            };
            render(hwnd);
            trigger_toast_kind(
                hwnd,
                if next {
                    "已开启灵动岛缩略电量胶囊"
                } else {
                    "已关闭缩略电量胶囊"
                },
                0x34D399,
                true,
                1800,
            );
            true
        }
        CMD_CARE_WATER_OFF | CMD_CARE_WATER_45 | CMD_CARE_WATER_60 => {
            let mins = match id {
                CMD_CARE_WATER_45 => 45,
                CMD_CARE_WATER_60 => 60,
                _ => 0,
            };
            {
                let mut s = cell.borrow_mut();
                s.care_water_mins = mins;
                if mins > 0 {
                    s.care_water_due =
                        std::time::Instant::now() + std::time::Duration::from_secs(u64::from(mins) * 60);
                }
                persist_shell_state(&s);
            }
            let msg = if mins > 0 {
                format!("已开启喝水提醒（每 {mins} 分钟）")
            } else {
                "已关闭喝水提醒".to_string()
            };
            trigger_toast_kind(hwnd, msg, 0x34D399, true, 1800);
            true
        }
        CMD_CARE_STAND_OFF | CMD_CARE_STAND_45 | CMD_CARE_STAND_60 => {
            let mins = match id {
                CMD_CARE_STAND_45 => 45,
                CMD_CARE_STAND_60 => 60,
                _ => 0,
            };
            {
                let mut s = cell.borrow_mut();
                s.care_stand_mins = mins;
                if mins > 0 {
                    s.care_stand_due =
                        std::time::Instant::now() + std::time::Duration::from_secs(u64::from(mins) * 60);
                }
                persist_shell_state(&s);
            }
            let msg = if mins > 0 {
                format!("已开启久坐提醒（每 {mins} 分钟）")
            } else {
                "已关闭久坐提醒".to_string()
            };
            trigger_toast_kind(hwnd, msg, 0x34D399, true, 1800);
            true
        }
        CMD_WIDGET_CLOCK => {
            send_dock_command(153);
            true
        }
        CMD_WIDGET_WEATHER => {
            send_dock_command(151);
            true
        }
        CMD_WIDGET_TODO => {
            send_dock_command(158);
            true
        }
        CMD_WIDGET_POMODORO => {
            send_dock_command(156);
            true
        }
        CMD_WIDGET_SPECTRUM => {
            send_dock_command(175);
            true
        }
        CMD_WIDGET_PERF => {
            send_dock_command(164);
            true
        }
        CMD_RESET_POSITION => {
            let area = monitor_work_area(hwnd);
            {
                let mut s = cell.borrow_mut();
                s.saved_offset_x = 0;
                s.saved_top_y = None;
                s.anchor_center_x = area.left + (area.right - area.left) / 2;
                s.anchor_top_y = if s.shape == IslandShape::Notch {
                    area.top
                } else {
                    area.top + (8.0 * s.scale).round() as i32
                };
                s.has_anchor = true;
                s.snap_center_guide = false;
                persist_shell_state(&s);
            }
            trigger_toast(hwnd, "已重置到顶部居中", 0x38BDF8);
            present_now(hwnd);
            true
        }
        x if (SCALE_FIRST..SCALE_FIRST + 5).contains(&x) => {
            let pct = SCALES[(x - SCALE_FIRST) as usize];
            {
                let mut s = cell.borrow_mut();
                s.percent = pct;
                persist_shell_state(&s);
            }
            trigger_toast(hwnd, format!("灵动岛缩放 {pct}%"), 0x38BDF8);
            sync_targets(hwnd, false);
            true
        }
        _ => false,
    }
}

unsafe fn show_context_menu(hwnd: HWND) {
    let Some(cell) = slot(hwnd) else {
        return;
    };
    let (
        topmost,
        auto_hide,
        percent,
        expanded,
        shape,
        material,
        hide_fs,
        hover_exp,
        show_bat,
        has_bat,
        water_mins,
        stand_mins,
        pr,
    ) = {
        let mut s = cell.borrow_mut();
        s.menu_open = true;
        let pr = pill_screen_rect(hwnd, &s);
        (
            s.topmost,
            s.auto_hide,
            s.percent,
            s.expanded,
            s.shape,
            s.material,
            s.hide_fullscreen,
            s.hover_expand,
            s.show_battery,
            s.power.has_battery,
            s.care_water_mins,
            s.care_stand_mins,
            pr,
        )
    };
    let scale_children: Vec<menu::Entry> = SCALES
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            menu::Entry::checked(
                SCALE_FIRST + i as u32,
                format!("{p}%"),
                menu::Icon::Scale,
                percent == p,
            )
        })
        .collect();
    let shape_children = vec![
        menu::Entry::checked(
            CMD_SHAPE_CAPSULE,
            "悬浮胶囊形态",
            menu::Icon::AutoHide,
            shape == IslandShape::Capsule,
        ),
        menu::Entry::checked(
            CMD_SHAPE_NOTCH,
            "贴顶刘海形态",
            menu::Icon::Topmost,
            shape == IslandShape::Notch,
        ),
    ];
    let mat_children = vec![
        menu::Entry::checked(
            CMD_MAT_OBSIDIAN,
            "经典纯黑",
            menu::Icon::Studio,
            material == IslandMaterial::Obsidian,
        ),
        menu::Entry::checked(
            CMD_MAT_LIQUID,
            "液态玻璃",
            menu::Icon::Studio,
            material == IslandMaterial::Liquid,
        ),
        menu::Entry::checked(
            CMD_MAT_FROSTED,
            "磨砂玻璃",
            menu::Icon::Studio,
            material == IslandMaterial::Frosted,
        ),
        menu::Entry::checked(
            CMD_MAT_ACRYLIC,
            "深色亚克力",
            menu::Icon::Studio,
            material == IslandMaterial::Acrylic,
        ),
    ];
    let care_children = vec![
        menu::Entry::checked(CMD_CARE_WATER_OFF, "喝水提醒：关闭", menu::Icon::Center, water_mins == 0),
        menu::Entry::checked(CMD_CARE_WATER_45, "喝水提醒：每 45 分钟", menu::Icon::Center, water_mins == 45),
        menu::Entry::checked(CMD_CARE_WATER_60, "喝水提醒：每 60 分钟", menu::Icon::Center, water_mins == 60),
        menu::Entry::Separator,
        menu::Entry::checked(CMD_CARE_STAND_OFF, "久坐提醒：关闭", menu::Icon::Center, stand_mins == 0),
        menu::Entry::checked(CMD_CARE_STAND_45, "久坐提醒：每 45 分钟", menu::Icon::Center, stand_mins == 45),
        menu::Entry::checked(CMD_CARE_STAND_60, "久坐提醒：每 60 分钟", menu::Icon::Center, stand_mins == 60),
    ];
    let widget_children = vec![
        menu::Entry::action(CMD_WIDGET_CLOCK, "数字时钟", menu::Icon::Center),
        menu::Entry::action(CMD_WIDGET_WEATHER, "实时天气", menu::Icon::Center),
        menu::Entry::action(CMD_WIDGET_TODO, "今日待办", menu::Icon::Center),
        menu::Entry::action(CMD_WIDGET_POMODORO, "番茄专注钟", menu::Icon::Center),
        menu::Entry::action(CMD_WIDGET_SPECTRUM, "音频频谱", menu::Icon::Center),
        menu::Entry::action(CMD_WIDGET_PERF, "性能监控浮窗", menu::Icon::Center),
    ];
    let mut entries = vec![
        menu::Entry::Header("HarborDock 灵动岛".into()),
        menu::Entry::action(CMD_OPEN_STUDIO, "打开主控台 Studio", menu::Icon::Studio),
        menu::Entry::submenu("桌面玻璃小组件", menu::Icon::Studio, widget_children),
        menu::Entry::submenu("外观形态", menu::Icon::AutoHide, shape_children),
        menu::Entry::submenu("玻璃材质", menu::Icon::Studio, mat_children),
        menu::Entry::submenu("日常关怀提醒", menu::Icon::Center, care_children),
        menu::Entry::action(
            CMD_SWITCH_MACOS_STYLE,
            "切换至 macOS 经典风格",
            menu::Icon::Topmost,
        ),
        menu::Entry::Separator,
        menu::Entry::checked(
            CMD_TOGGLE_TOPMOST,
            "始终置顶（关闭则沉入桌面层）",
            menu::Icon::Topmost,
            topmost,
        ),
        menu::Entry::checked(
            CMD_TOGGLE_AUTOHIDE,
            "空闲自动贴顶隐去",
            menu::Icon::AutoHide,
            auto_hide,
        ),
        menu::Entry::checked(
            CMD_TOGGLE_FULLSCREEN_HIDE,
            "全屏游戏 / 视频自动避让",
            menu::Icon::Topmost,
            hide_fs,
        ),
        menu::Entry::checked(
            CMD_TOGGLE_HOVER_EXPAND,
            "鼠标悬停自动展开 / 离开收起",
            menu::Icon::AutoHide,
            hover_exp,
        ),
    ];
    if has_bat {
        entries.push(menu::Entry::checked(
            CMD_TOGGLE_SHOW_BATTERY,
            "缩略胶囊显示笔记本电量",
            menu::Icon::Topmost,
            show_bat,
        ));
    }
    entries.extend([
        menu::Entry::submenu("缩放比例", menu::Icon::Scale, scale_children),
        menu::Entry::action(CMD_RESET_POSITION, "重置位置到顶部居中", menu::Icon::Center),
        menu::Entry::Separator,
        menu::Entry::danger(CMD_HIDE_ISLAND, "关闭灵动岛", menu::Icon::Power),
    ]);
    const PLAYER_MENU: u32 = 9600;
    let (observer, lang) = {
        let state = cell.borrow();
        (state.media_observer.clone(), state.prefs.language)
    };
    let players = observer.as_ref().map(|observer| observer.players()).unwrap_or_default();
    entries.insert(3, menu::Entry::checked(CMD_COMPACT_MONITOR,
        tr(lang, "轻量监控 · CPU / 内存", "輕量監控 · CPU / 記憶體", "Compact monitor · CPU / RAM"),
        menu::Icon::Center, cell.borrow().compact_monitor));
    if let Some(observer) = observer.as_ref().filter(|_| !players.is_empty()) {
        let current = observer.latest().map(|track| track.target);
        let mut options = vec![menu::Entry::checked(PLAYER_MENU,
            tr(lang, "自动跟随播放", "自動跟隨播放", "Follow playback"), menu::Icon::Center, !observer.pinned())];
        for (index, player) in players.iter().enumerate() {
            let title: String = player.title.chars().take(22).collect();
            options.push(menu::Entry::checked(PLAYER_MENU + index as u32 + 1,
                format!("{} · {title}", player.platform), menu::Icon::Studio,
                observer.pinned() && current == Some(player.target)));
        }
        entries.insert(2, menu::Entry::submenu(tr(lang, "播放器", "播放器", "Player"), menu::Icon::Studio, options));
    }
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    let anchor = if !expanded {
        POINT {
            x: (pr.left + pr.right) / 2,
            y: pr.bottom + 2,
        }
    } else {
        cursor
    };
    let chosen = menu::show(hwnd, anchor, entries);
    if let Some(cell) = slot(hwnd) {
        let mut s = cell.borrow_mut();
        s.menu_open = false;
        s.last_activity = std::time::Instant::now();
        s.outside_lbtn_was_down = (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0;
    }
    let _ = GetAsyncKeyState(VK_LBUTTON as i32);
    if chosen >= PLAYER_MENU && chosen <= PLAYER_MENU + players.len() as u32 {
        if let Some(observer) = observer {
            let player = (chosen - PLAYER_MENU).checked_sub(1).and_then(|index| players.get(index as usize));
            if observer.select(player.map(|track| track.target)) {
                let mut state = cell.borrow_mut();
                let command = if player.is_some_and(|track| !track.playing) {
                    Command::PeekPaused
                } else {
                    Command::Select(Some(Activity::Media))
                };
                state.activities = state.session.command(command);
            }
        }
    } else if chosen != 0 {
        handle_command(hwnd, chosen);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = &*(l as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            1
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            0
        }
        WM_SETCURSOR => {
            let over_btn = slot(hwnd).is_some_and(|c| c.borrow().hover_action.is_some());
            let cursor = LoadCursorW(0, if over_btn { IDC_HAND } else { IDC_ARROW });
            SetCursor(cursor);
            1
        }
        WM_MOUSEMOVE => {
            sync_hover_timer(hwnd, true);
            let cx = l as i16 as i32;
            let cy = (l >> 16) as i16 as i32;
            let Some(cell) = slot(hwnd) else {
                return 0;
            };
            let armed = cell.borrow().stash_press.as_ref().is_some_and(|press| press.moved(cx, cy));
            if armed && w & 1 != 0 && GetCapture() == hwnd {
                let press = {
                    let mut state = cell.borrow_mut();
                    state.pressed_action = None;
                    state.stash_press.take()
                };
                ReleaseCapture();
                present_now(hwnd);
                if let Some(press) = press { stash::drag_copy(hwnd, press); }
                return 0;
            }
            if cell.borrow().seek.is_some() {
                if let Some(drag) = &mut cell.borrow_mut().seek { drag.update(cx as f32); }
                present_now(hwnd);
                return 0;
            }
            if cell.borrow().movement.is_some() {
                if w & 1 != 0 && GetCapture() == hwnd {
                    movement::update(hwnd, cell, cx, cy);
                } else {
                    SendMessageW(hwnd, WM_CANCELMODE, 0, 0);
                }
                return 0;
            }
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut tme);
            let changed = {
                let mut s = cell.borrow_mut();
                let (hit, _) = hit_at_client(&s, cx, cy);
                if s.hover_action != hit {
                    s.hover_action = hit;
                    true
                } else {
                    false
                }
            };
            if changed {
                present_now(hwnd);
            }
            0
        }
        WM_MOUSELEAVE => {
            sync_hover_timer(hwnd, true);
            if let Some(cell) = slot(hwnd) {
                let changed = cell.borrow_mut().hover_action.take().is_some();
                if changed {
                    present_now(hwnd);
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            let cx = l as i16 as i32;
            let cy = (l >> 16) as i16 as i32;
            let Some(cell) = slot(hwnd) else {
                return 0;
            };
            let (hit, in_pill, expanded, scale) = {
                let s = cell.borrow();
                let (h, p) = hit_at_client(&s, cx, cy);
                (h, p, s.expanded, s.scale)
            };
            if let Some(action) = hit {
                if let HitAction::StashOpen(index) = action {
                    let mut state = cell.borrow_mut();
                    let Some(path) = state.stash_files.get(state.stash_offset + index as usize).cloned() else { return 0 };
                    state.stash_press = Some(stash::Press::new(path, cx, cy));
                }
                if action == HitAction::Seek {
                    let mut state = cell.borrow_mut();
                    let Some((target, range)) = state.seek_target() else { return 0 };
                    let Some(zone) = hit_zones(&build_model(&state)).into_iter().find(|zone| zone.action == HitAction::Seek) else { return 0 };
                    state.seek = crate::SeekDrag::begin(target, range, zone.rect.x * scale, zone.rect.w * scale, cx as f32);
                }
                cell.borrow_mut().pressed_action = Some(action);
                SetCapture(hwnd);
                present_now(hwnd);
                return 0;
            }
            if !in_pill {
                return 0;
            }
            let can_toggle = !expanded || (cy as f32 / scale.max(0.25)) <= PAD_TOP + 46.0;
            movement::begin(hwnd, cell, cx, cy, can_toggle);
            0
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            if let Some(cell) = slot(hwnd) {
                let cancelled = {
                    let mut state = cell.borrow_mut();
                    let moving = state.movement.take().is_some();
                    if moving {
                        state.snap_center_guide = false;
                        state.has_anchor = false;
                    }
                    moving | state.seek.take().is_some() | state.stash_press.take().is_some()
                };
                if cancelled {
                    cell.borrow_mut().pressed_action = None;
                    present_now(hwnd);
                }
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_LBUTTONUP => {
            let cx = l as i16 as i32;
            let cy = (l >> 16) as i16 as i32;
            let Some(cell) = slot(hwnd) else {
                return 0;
            };
            if cell.borrow().movement.is_some() {
                movement::finish(hwnd, cell, cx, cy);
                return 0;
            }
            let seek = cell.borrow_mut().seek.take();
            let file_press = cell.borrow_mut().stash_press.take();
            if let Some(mut drag) = seek {
                cell.borrow_mut().pressed_action = None;
                if GetCapture() == hwnd {
                    ReleaseCapture();
                    drag.update(cx as f32);
                    let mut state = cell.borrow_mut();
                    if state.seek_target().is_some_and(|(target, range)| drag.position(target, Some(range)).is_some()) {
                        if let Some(observer) = state.media_observer.as_ref().filter(|observer| observer.seek(drag)) {
                            state.external_media = observer.monitor.latest();
                        }
                    }
                }
                present_now(hwnd);
                return 0;
            }
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            let (pressed, hit) = {
                let mut s = cell.borrow_mut();
                let pr = s.pressed_action.take().filter(|action| match action {
                    HitAction::StashOpen(index) => file_press.as_ref().is_some_and(|press| {
                        !press.moved(cx, cy) && s.stash_files.get(s.stash_offset + *index as usize) == Some(&press.path)
                    }),
                    _ => true,
                });
                let (h, _) = hit_at_client(&s, cx, cy);
                (pr, h)
            };
            if let Some(action) = pressed.filter(|action| hit == Some(*action)) {
                execute_action(hwnd, action);
            } else if pressed.is_some() {
                present_now(hwnd);
            }
            0
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            show_context_menu(hwnd);
            0
        }
        WM_ISLAND_OUTSIDE_CLICK => {
            let should_collapse = slot(hwnd).is_some_and(|cell| {
                let s = cell.borrow();
                s.expanded
                    && !s.menu_open
                    && s.expanded_at.elapsed() >= std::time::Duration::from_millis(140)
            });
            if should_collapse {
                set_expanded(hwnd, false);
            }
            0
        }
        WM_CLIPBOARDUPDATE => {
            KillTimer(hwnd, CLIP_RETRY_TIMER);
            if let Some(cell) = slot(hwnd) {
                cell.borrow_mut().clip_retries = 0;
            }
            capture_clipboard_update(hwnd);
            0
        }
        WM_DROPFILES => {
            handle_dropped_files(hwnd, w as HDROP);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((w >> 16) as u16) as i16;
            if delta != 0 && w & 0x0008 != 0 {
                cycle_activity(hwnd, delta > 0);
                return 0;
            }
            let shift_down = (w & 0x0004) != 0;
            if delta != 0 {
                if let Some(cell) = slot(hwnd) {
                    if !shift_down {
                        let mut state = cell.borrow_mut();
                        if state.stash_press.is_some() || state.seek.is_some() { return 0; }
                        if state.expanded && state.tab == ExpandTab::Stash && state.stash_files.len() > 4 {
                            let pages = state.stash_files.len().div_ceil(4);
                            let next = (state.stash_offset / 4 + if delta < 0 { 1 } else { pages - 1 }) % pages;
                            state.stash_offset = next * 4;
                            drop(state);
                            present_now(hwnd);
                            return 0;
                        }
                    }
                    let (expanded, next_tab, has_media, media_accent) = {
                        let s = cell.borrow();
                        let tabs = [
                            ExpandTab::Monitor,
                            ExpandTab::Clock,
                            ExpandTab::Focus,
                            ExpandTab::Clipboard,
                            ExpandTab::Stash,
                        ];
                        let cur = tabs.iter().position(|t| *t == s.tab).unwrap_or(0) as isize;
                        let step = if delta < 0 { 1 } else { -1 };
                        let next = tabs[(cur + step).rem_euclid(tabs.len() as isize) as usize];
                        let accent = s.external_media.as_ref().filter(|_| !s.local_active())
                            .and_then(|track| track.artwork.as_ref())
                            .map_or(s.theme_accent, |art| art.accent_rgb);
                        (s.expanded, next, s.primary() == Some(Activity::Media), accent)
                    };
                    let steps = if has_media && (shift_down || !expanded) {
                        let mut state = cell.borrow_mut();
                        let target = if state.local_active() { u64::MAX } else {
                            state.external_media.as_ref().map_or(0, |media| media.target)
                        };
                        let steps = state.media_wheel.steps(target, shift_down, delta);
                        if steps == 0 { return 0; }
                        steps
                    } else { 0 };
                    if shift_down && has_media {
                        let action = if steps > 0 { MusicAction::Previous } else { MusicAction::Next };
                        let available = {
                            let state = cell.borrow();
                            state.reminder.is_none() && (state.local_active() || state.external_media.as_ref()
                                .is_some_and(|track| track.actions.contains(&Some(action))))
                        };
                        if !available {
                            trigger_toast_kind(hwnd, "当前不可切歌，请检查播放器的系统媒体控制", media_accent, false, 1800);
                            return 0;
                        }
                        let act = if steps > 0 {
                            HitAction::Previous
                        } else {
                            HitAction::Next
                        };
                        execute_action(hwnd, act);
                        let label = if steps > 0 { "上一首" } else { "下一首" };
                        trigger_toast_kind(hwnd, label, media_accent, false, 1200);
                    } else if expanded {
                        let act = match next_tab {
                            ExpandTab::Monitor => HitAction::TabMonitor,
                            ExpandTab::Clock => HitAction::TabClock,
                            ExpandTab::Focus => HitAction::TabFocus,
                            ExpandTab::Clipboard => HitAction::TabClipboard,
                            ExpandTab::Stash => HitAction::TabStash,
                        };
                        execute_action(hwnd, act);
                    } else if has_media {
                        let (local, observer, target) = {
                            let state = cell.borrow();
                            (state.local_active(), state.media_observer.clone(), state.external_media.as_ref().map(|track| track.target))
                        };
                        let outcome = if local {
                            crate::media_volume::adjust_source_volume("harbordock.exe", "HarborDock 音乐", steps)
                        } else {
                            observer.zip(target).and_then(|(player, target)| player.adjust_volume(target, steps))
                        };
                        let label = outcome.map_or_else(|| "音量不可用".to_string(), |out| format!("{} {}%", out.target_label, out.percent));
                        queue_toast(hwnd, ToastKind::Audio, label, media_accent, false, 1600);
                    }
                }
            }
            0
        }
        WM_COMMAND => {
            let id = (w & 0xffff) as u32;
            let notification = (w >> 16) as u16;
            if l == 0 && notification == 0 {
                let _ = handle_command(hwnd, id);
            }
            0
        }
        WM_DPICHANGED => {
            if let Some(cell) = slot(hwnd) {
                cell.borrow_mut().dpi = (w as u32 & 0xffff).max(48);
            }
            sync_targets(hwnd, true);
            0
        }
        WM_DISPLAYCHANGE => {
            harbor_app_preferences::display::invalidate();
            if let Some(cell) = slot(hwnd) {
                cell.borrow_mut().has_anchor = false;
            }
            sync_targets(hwnd, true);
            0
        }
        _ if harbor_performance_panel::session_message(msg, w) => {
            let change = slot(hwnd).and_then(|cell| {
                let paused = cell.try_borrow_mut().ok()?.session_watch.update(msg, w, l)?;
                Some((cell, paused))
            });
            if let Some((cell, paused)) = change {
                if let Some(observer) = &cell.borrow().media_observer {
                    observer.sender.pause_sampling(paused);
                }
                if paused {
                    SendMessageW(hwnd, WM_CANCELMODE, 0, 0);
                    stop_anim(hwnd);
                    sync_performance(hwnd, false);
                    cell.borrow_mut().notices.clear();
                } else {
                    let now = std::time::Instant::now();
                    {
                        let mut state = cell.borrow_mut();
                        state.clock_due = now;
                        state.power_due = now;
                        state.activity_due = now;
                    }
                    poll_island_hover_and_summon(hwnd);
                    sync_performance(hwnd, IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0);
                    render(hwnd);
                }
                sync_hover_timer(hwnd, false);
            }
            isize::from(msg == WM_POWERBROADCAST_MSG)
        }
        WM_POWERBROADCAST_MSG => {
            let (ev, geom_changed, visual_changed) = slot(hwnd)
                .map(|cell| {
                let mut s = cell.borrow_mut();
                let next_power = sample_power_status();
                let geom = next_power.has_battery != s.power.has_battery;
                let visual = next_power != s.power;
                let lang = s.prefs.language;
                let ev = detect_power_event(s.power, next_power, &mut s.low_battery_warned, lang);
                s.power = next_power;
                s.power_due = std::time::Instant::now() + std::time::Duration::from_secs(3);
                (ev, geom, visual)
            })
                .unwrap_or((None, false, false));
            if let Some((text, accent, is_check, dur)) = ev {
                queue_toast(hwnd, ToastKind::Power, text, accent, is_check, dur);
            } else if geom_changed {
                render(hwnd);
            } else if visual_changed {
                present_now(hwnd);
            }
            1
        }
        WM_SYSCOLORCHANGE | WM_SETTINGCHANGE => {
            reload_preferences(hwnd);
            0
        }
        _ if msg == preferences_changed_message() && msg != 0 => {
            reload_preferences(hwnd);
            0
        }
        SNAPSHOT_READY => {
            render_performance(hwnd);
            0
        }
        SNAPSHOT_INFO => slot(hwnd)
            .and_then(|cell| cell.borrow().snapshot)
            .map_or(-1, |frame| snapshot_info(Some(frame), w)),
        WM_TIMER if w == ANIM_TIMER => {
            step_animation(hwnd);
            0
        }
        WM_TIMER if w == HOVER_TIMER => {
            poll_island_hover_and_summon(hwnd);
            sync_hover_timer(hwnd, false);
            0
        }
        WM_TIMER if w == CLIP_RETRY_TIMER => {
            KillTimer(hwnd, CLIP_RETRY_TIMER);
            capture_clipboard_update(hwnd);
            0
        }
        WM_TIMER => {
            if let Some(cell) = slot(hwnd) {
                cell.borrow_mut().metrics[4] += 1;
            }
            0
        }
        METRICS => slot(hwnd)
            .map(|cell| {
                let s = cell.borrow();
                match w {
                    0..=4 => s.metrics[w] as isize,
                    5 => s.expanded as isize,
                    6 => s.percent as isize,
                    7 => s.scales.0,
                    _ => -1,
                }
            })
            .unwrap_or(-1),
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if let Some(cell) = slot(hwnd) {
                let watch = std::mem::take(&mut cell.borrow_mut().session_watch);
                if watch.paused() {
                    if let Some(observer) = &cell.borrow().media_observer {
                        observer.sender.pause_sampling(false);
                    }
                }
            }
            stop_anim(hwnd);
            KillTimer(hwnd, HOVER_TIMER);
            KillTimer(hwnd, CLIP_RETRY_TIMER);
            sync_outside_mouse_hook(hwnd, false);
            RemoveClipboardFormatListener(hwnd);
            sync_performance(hwnd, false);
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, w, l)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

struct Instance {
    handle: Handle,
    owner: bool,
}
impl Drop for Instance {
    fn drop(&mut self) {
        if self.owner {
            unsafe {
                ReleaseMutex(self.handle.0);
            }
        }
    }
}

fn instance(options: &Options) -> Result<Instance, String> {
    let name = wide(&format!(
        "Local\\HarborDesk.ActivityIsland.v1.{}.instance",
        options.profile.key()
    ));
    let raw = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    if raw == 0 {
        return Err("无法创建当前 profile 的活动小岛实例锁".into());
    }
    let handle = Handle(raw);
    let wait = unsafe { WaitForSingleObject(raw, 0) };
    match wait {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Instance {
            handle,
            owner: true,
        }),
        WAIT_TIMEOUT => Ok(Instance {
            handle,
            owner: false,
        }),
        _ => Err("无法取得活动小岛实例锁".into()),
    }
}

struct WindowClass {
    module: HINSTANCE,
    registered: bool,
}
impl Drop for WindowClass {
    fn drop(&mut self) {
        if self.registered {
            unsafe {
                UnregisterClassW(wide(WINDOW_CLASS).as_ptr(), self.module);
            }
        }
    }
}

pub(crate) fn run(options: Options) -> Result<(), String> {
    run_window(options, |_| {})
}

pub(super) fn run_window(options: Options, ready: impl FnOnce(HWND)) -> Result<(), String> {
    if !SCALES.contains(&options.scale_percent) {
        return Err("活动小岛缩放必须为 75/100/125/150/200".into());
    }
    let instance = instance(&options)?;
    if !instance.owner {
        return Ok(());
    }
    let directory = if options.discover_music {
        Some(crate::channel::MusicDirectory::open(&options.profile).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let initial_binding = match &directory {
        Some(d) => d.binding().map_err(|e| e.to_string())?,
        None => options.source.clone(),
    };
    let (mut reader, observation) = match initial_binding {
        None => (None, Observation::Unbound),
        Some(ref binding) => match MusicReader::connect(&options.profile, binding) {
            Ok(mut reader) => {
                let value = reader
                    .sample()
                    .map(Observation::Live)
                    .unwrap_or_else(Observation::Issue);
                (Some(reader), value)
            }
            Err(issue) => (None, Observation::Issue(issue)),
        },
    };
    let reminders = options
        .reminders
        .as_ref()
        .map(|binding| binding.connect(&options.profile).map(std::rc::Rc::new))
        .transpose()?;
    let gsmtc = if options.discover_system_media {
        crate::SystemMediaObserver::start()
    } else {
        None
    };
    let initial_external = gsmtc.as_ref().and_then(|observer| observer.monitor.latest());
    let prefs = load_from_env();
    let policy = current_runtime_policy(&prefs);
    let initial_title = island_window_title(prefs.language);
    let is_default_profile = crate::Profile::default_profile()
        .ok()
        .is_some_and(|p| p == options.profile);
    let saved_shell = if is_default_profile {
        harbor_app_preferences::shell_state::migrate_display_modes()
    } else {
        harbor_app_preferences::ShellState::default()
    };
    let initial_percent = if is_default_profile && options.scale_percent == 100 {
        saved_shell.island_scale_percent
    } else {
        options.scale_percent
    };
    let (persisted_clips, persisted_stash, persisted_clip_next_id) = if is_default_profile {
        load_persisted_tools()
    } else {
        (Vec::new(), Vec::new(), 1)
    };
    let now_boot = std::time::Instant::now();
    let initial_shape = parse_island_shape(&saved_shell.island_shape);
    let initial_material = parse_island_material(&saved_shell.island_material);
    let initial_power = sample_power_status();
    let initial_compact_w = COMPACT_IDLE[0]
        + if initial_power.has_battery && saved_shell.island_show_battery {
            COMPACT_BATTERY_EXTRA_W
        } else {
            0.0
        };
    let state = Box::new(RefCell::new(State {
        view: View::from_observation(&observation),
        music: reader.as_ref().and_then(|source| source.controls(&observation)),
        external_media: initial_external,
        media_observer: gsmtc.clone(),
        media_wheel: crate::MediaWheel::default(),
        external_pinned: gsmtc.as_ref().is_some_and(|observer| observer.pinned()),
        local_progress: local_progress(&observation),
        consumer: reminders.clone(),
        profile: options.profile.key().to_owned(),
        feed: None,
        snapshot: None,
        cached_snapshot: None,
        instant_mem: None,
        weather: crate::Profile::default_profile()
            .ok()
            .filter(|profile| profile == &options.profile)
            .and_then(|_| harbor_weather_panel::Store::from_env().ok()),
        clock_due: std::time::Instant::now(),
        time_text: "00:00".into(),
        clock_hms: "00:00:00".into(),
        clock_day_progress: 0.0,
        clock_week_progress: 0.0,
        clock_day_label: "今日已过 0%".into(),
        clock_week_label: "本周进度 0%".into(),
        date_compact: String::new(),
        date_expanded: String::new(),
        perf_status_override: None,
        status_override: None,
        reminder: None,
        reminder_since: std::time::Instant::now(),
        reminder_acknowledged: false,
        expanded: false,
        active: false,
        hovered: false,
        topmost: saved_shell.island_topmost,
        summoned: false,
        auto_hide: saved_shell.island_auto_hide,
        tucked: false,
        shape: initial_shape,
        material: initial_material,
        hide_fullscreen: saved_shell.island_hide_fullscreen,
        fullscreen_suppressed: false,
        session_watch: Default::default(),
        hover_interval_ms: 0,
        hover_expand: saved_shell.island_hover_expand,
        show_battery: saved_shell.island_show_battery,
        compact_monitor: saved_shell.island_compact_monitor,
        compact_sampler: compact_system_sampler().subscribe(),
        compact_reading: None,
        hover_expanded: false,
        hover_enter_since: None,
        hover_leave_collapse_since: None,
        care_water_mins: saved_shell.island_care_water_mins,
        care_stand_mins: saved_shell.island_care_stand_mins,
        care_water_due: now_boot
            + std::time::Duration::from_secs(u64::from(saved_shell.island_care_water_mins.max(1)) * 60),
        care_stand_due: now_boot
            + std::time::Duration::from_secs(u64::from(saved_shell.island_care_stand_mins.max(1)) * 60),
        menu_open: false,
        outside_lbtn_was_down: false,
        expanded_at: std::time::Instant::now(),
        expanded_fg: 0,
        movement: None,
        anchor_center_x: 960,
        anchor_top_y: 8,
        has_anchor: false,
        saved_offset_x: saved_shell.island_offset_x,
        saved_top_y: saved_shell.island_top_y,
        snap_center_guide: false,
        hover_action: None,
        pressed_action: None,
        seek: None,
        last_activity: std::time::Instant::now(),
        leave_since: None,
        last_frame: std::time::Instant::now(),
        anim_running: false,
        pulse_phase: 0.0,
        compact_width_dip: initial_compact_w,
        motion: IslandMotion::new(initial_compact_w, COMPACT_IDLE[1], COMPACT_IDLE[1] * 0.5),
        percent: initial_percent,
        dpi: 96,
        scale: 1.0,
        prefs,
        policy,
        theme_accent: load_studio_theme_accent(),
        is_default_profile,
        power: initial_power,
        power_due: std::time::Instant::now() + std::time::Duration::from_secs(2),
        low_battery_warned: false,
        audio_hw: sample_audio_hw_status(),
        audio_hw_due: std::time::Instant::now() + std::time::Duration::from_millis(600),
        display_mode: saved_shell.shell_display_mode.clone(),
        last_monitor_area: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        tab: ExpandTab::Monitor,
        session: Session::open(&options.profile),
        activities: Frame::default(),
        activity_due: std::time::Instant::now(),
        sec_tick_due: std::time::Instant::now(),
        notices: Notices::default(),
        clip_history: persisted_clips,
        clip_next_id: persisted_clip_next_id,
        clip_last_seq: unsafe { GetClipboardSequenceNumber() },
        clip_self_seq: 0,
        clip_flash: None,
        clip_retries: 0,
        stash_files: persisted_stash,
        stash_press: None,
        stash_offset: 0,
        stash_copied_until: None,
        last_track_sig: String::new(),
        canvas: None,
        scales: menu()?,
        metrics: [0; 5],
        displayed_reminder_title: String::new(),
    }));
    let weather_event = state.borrow().weather.as_ref().and_then(|store| {
        let event = unsafe { CreateEventW(null(), 0, 0, store.change_event_name().as_ptr()) };
        (event != 0).then_some(Handle(event))
    });
    let module = unsafe { GetModuleHandleW(null()) };
    let class_name = wide(WINDOW_CLASS);
    let cls = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(procedure),
        hInstance: module,
        hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        hbrBackground: 0,
        lpszClassName: class_name.as_ptr(),
        ..unsafe { zeroed() }
    };
    let registered = unsafe { RegisterClassW(&cls) } != 0;
    if !registered && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
        return Err("注册活动小岛窗口类失败".into());
    }
    let _class = WindowClass { module, registered };
    let hwnd = unsafe {
        CreateWindowExW(
            EX_STYLE,
            class_name.as_ptr(),
            wide(initial_title).as_ptr(),
            STYLE,
            0,
            0,
            320,
            80,
            0,
            0,
            module,
            (&*state as *const Slot).cast(),
        )
    };
    if hwnd == 0 {
        return Err("创建活动小岛窗口失败".into());
    }
    let result = (|| {
        harbor_app_preferences::trial::mark_window(hwnd)?;
        state.borrow_mut().dpi = unsafe { GetDpiForWindow(hwnd) }.max(48);
        refresh_clock(hwnd, &state);
        sync_targets(hwnd, true);
        render(hwnd);
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            apply_island_z_order(hwnd);
            let watch = harbor_performance_panel::SessionWatch::listen(hwnd);
            state.borrow_mut().session_watch = watch;
            sync_hover_timer(hwnd, false);
            AddClipboardFormatListener(hwnd);
            DragAcceptFiles(hwnd, 1);
        }
        if is_default_profile {
            let boot_toast = unsafe { slot(hwnd) }.map(|cell| {
                let s = cell.borrow();
                let lang = s.prefs.language;
                if s.power.has_battery {
                    let pct = s.power.battery_percent.map(|p| format!(" {p}%")).unwrap_or_default();
                    if s.power.plugged {
                        (
                            format!(
                                "{}{}",
                                tr(lang, "灵动岛已就绪 · 已接电源", "靈動島已就緒 · 已接電源", "Island Ready · AC"),
                                pct
                            ),
                            0x34D399u32,
                        )
                    } else {
                        (
                            format!(
                                "{}{}",
                                tr(lang, "灵动岛已就绪 · 电池供电", "靈動島已就緒 · 電池供電", "Island Ready · Battery"),
                                pct
                            ),
                            0xF59E0B,
                        )
                    }
                } else {
                    (
                        tr(lang, "HarborDock 灵动岛已就绪", "HarborDock 靈動島已就緒", "HarborDock Island Ready")
                            .to_string(),
                        0x38BDF8,
                    )
                }
            });
            if let Some((msg, accent)) = boot_toast {
                trigger_toast_kind(hwnd, msg, accent, true, 3200);
            }
        }
        sync_performance(hwnd, true);
        ready(hwnd);
        let mut reminder_due = std::time::Instant::now();
        while unsafe { IsWindow(hwnd) } != 0 {
            let mut timeout = INFINITE;
            if !state.borrow().suspended() && unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 } {
                refresh_clock(hwnd, &state);
                let mut due = state.borrow().clock_due;
                if let Some(consumer) = &reminders {
                    if std::time::Instant::now() >= reminder_due {
                        refresh_reminder(hwnd, &state, consumer);
                        reminder_due = std::time::Instant::now() + std::time::Duration::from_secs(1);
                    }
                    due = due.min(reminder_due);
                }
                timeout = due
                    .saturating_duration_since(std::time::Instant::now())
                    .as_millis()
                    .max(1) as u32;
            }
            let mut handles: Vec<_> = reader
                .as_ref()
                .map(|r| vec![r.process.0, r.event.0])
                .unwrap_or_default();
            let directory_index = handles.len();
            if let Some(d) = &directory {
                handles.push(d.event.0);
            }
            let weather_index = handles.len();
            if let Some(event) = &weather_event {
                handles.push(event.0);
            }
            let gsmtc_index = handles.len();
            if let Some(monitor) = &gsmtc {
                handles.push(monitor.monitor.event.0);
            }
            let wait = unsafe {
                MsgWaitForMultipleObjectsEx(
                    handles.len() as u32,
                    handles.as_ptr(),
                    timeout,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            if wait == WAIT_FAILED {
                return Err("活动小岛消息等待失败".into());
            }
            if gsmtc.is_some() && wait == WAIT_OBJECT_0 + gsmtc_index as u32 {
                let next = gsmtc.as_ref().and_then(|observer| observer.monitor.latest());
                let pinned = gsmtc.as_ref().is_some_and(|observer| observer.pinned());
                let changed = {
                    let mut s = state.borrow_mut();
                    if s.external_media == next && s.external_pinned == pinned {
                        false
                    } else {
                        if s.external_media.as_ref().map(|track| track.target) != next.as_ref().map(|track| track.target)
                            || s.external_pinned != pinned {
                            s.cancel_media_press();
                        }
                        s.external_pinned = pinned;
                        s.external_media = next;
                        s.status_override = None;
                        true
                    }
                };
                if changed {
                    render(hwnd);
                }
            } else if weather_event.is_some() && wait == WAIT_OBJECT_0 + weather_index as u32 {
                state.borrow_mut().clock_due = std::time::Instant::now();
            } else if directory.is_some() && wait == WAIT_OBJECT_0 + directory_index as u32 {
                state.borrow_mut().metrics[0] += 1;
                let observation = match directory.as_ref().unwrap().binding() {
                    Ok(Some(binding)) => match MusicReader::connect(&options.profile, &binding) {
                        Ok(mut source) => {
                            let value = source
                                .sample()
                                .map(Observation::Live)
                                .unwrap_or_else(Observation::Issue);
                            reader = Some(source);
                            value
                        }
                        Err(issue) => {
                            reader = None;
                            Observation::Issue(issue)
                        }
                    },
                    Ok(None) => {
                        reader = None;
                        Observation::Unbound
                    }
                    Err(issue) => {
                        reader = None;
                        Observation::Issue(issue)
                    }
                };
                {
                    let mut s = state.borrow_mut();
                    s.update_music(reader.as_ref(), &observation);
                    s.view = View::from_observation(&observation);
                }
                render(hwnd);
            } else if reader.is_some() && wait < WAIT_OBJECT_0 + 2 {
                state.borrow_mut().metrics[0] += 1;
                let observation = if wait == WAIT_OBJECT_0 {
                    Observation::Issue(SourceIssue::Disconnected)
                } else {
                    state.borrow_mut().metrics[1] += 1;
                    reader
                        .as_mut()
                        .unwrap()
                        .sample()
                        .map(Observation::Live)
                        .unwrap_or_else(Observation::Issue)
                };
                let disconnected = matches!(
                    observation,
                    Observation::Issue(SourceIssue::Disconnected)
                ) || matches!(&observation, Observation::Live(s) if s.state == MusicState::Closed);
                let view = View::from_observation(&observation);
                let changed = {
                    let mut s = state.borrow_mut();
                    s.update_music(reader.as_ref(), &observation);
                    if s.view == view {
                        false
                    } else {
                        s.view = view;
                        true
                    }
                };
                if disconnected {
                    reader = None;
                }
                if changed {
                    render(hwnd);
                }
            }
            let mut msg: MSG = unsafe { zeroed() };
            while unsafe { PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) } != 0 {
                if msg.message == WM_QUIT {
                    return Err("活动小岛宿主收到外部 WM_QUIT".into());
                }
                if msg.message == WM_KEYDOWN && msg.hwnd == hwnd && key(hwnd, msg.wParam, msg.lParam & (1 << 30) != 0) {
                    continue;
                }
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if unsafe { IsWindow(hwnd) } == 0 {
                    break;
                }
            }
        }
        Ok(())
    })();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    drop(gsmtc);
    drop(reader);
    drop(state);
    drop(instance);
    result
}

fn refresh_reminder(hwnd: HWND, state: &Slot, consumer: &crate::reminders::Consumer) {
    let now = harbor_task_series::reminders::utc_now_ms();
    let current = state.borrow().reminder.clone();
    if let Some(a) = current {
        if consumer.refresh(now).is_err() {
            return;
        }
        match consumer.current(&a) {
            Ok(false) => {
                state.borrow_mut().reminder = None;
                render(hwnd);
            }
            Err(_) => return,
            Ok(true)
                if state.borrow().reminder_since.elapsed() < std::time::Duration::from_secs(8) =>
            {
                acknowledge_visible(hwnd, state, consumer, &a);
                return;
            }
            Ok(_) => {
                state.borrow_mut().reminder = None;
                render(hwnd);
            }
        }
    }
    let a = match consumer.next_now() {
        Ok(Some(a)) => a,
        Ok(None) => return,
        Err(error) => {
            state.borrow_mut().status_override = Some(format!("提醒待重试：{error}"));
            present_now(hwnd);
            return;
        }
    };
    if consumer.current(&a) != Ok(true) {
        return;
    }
    state.borrow_mut().reminder = Some(a.clone());
    state.borrow_mut().reminder_acknowledged = false;
    state.borrow_mut().reminder_since = std::time::Instant::now();
    render(hwnd);
    acknowledge_visible(hwnd, state, consumer, &a);
}

fn acknowledge_visible(
    hwnd: HWND,
    state: &Slot,
    consumer: &crate::reminders::Consumer,
    a: &harbor_todo_core::delivery::DeliveryAttempt,
) {
    if !state.borrow().reminder_acknowledged && unsafe { IsWindowVisible(hwnd) } != 0
        && state.borrow().displayed_reminder_title == a.notice.title
    {
        if consumer.acknowledge(a) == Ok(true) {
            state.borrow_mut().reminder_acknowledged = true;
        } else {
            state.borrow_mut().status_override = Some("待办提醒已显示 · 确认待重试".into());
            present_now(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_poll_slows_down_when_idle_and_stops_on_lock() {
        use std::time::Duration;
        assert_eq!(poll_interval_ms(true, false, true, true, None), 0);
        assert_eq!(poll_interval_ms(false, true, true, true, None), 500);
        let active = poll_interval_ms(false, false, true, false, None);
        let edge = poll_interval_ms(false, false, false, true, None);
        let idle = poll_interval_ms(false, false, false, false, None);
        assert_eq!((active, edge, idle), (65, 140, 320));
        assert_eq!((60_000 / active, 60_000 / idle), (923, 187));
        let deadline = Some(Duration::from_millis(38));
        assert_eq!(poll_interval_ms(false, false, false, false, deadline), 38);
    }

    fn sample_model(
        expanded: bool,
        active: bool,
        media: bool,
        reminder: bool,
        has_battery: bool,
        tab: ExpandTab,
    ) -> RenderModel {
        let extra_h = if tab == ExpandTab::Monitor && has_battery {
            BATTERY_EXTRA_H
        } else {
            0.0
        };
        let (w, h, r) = if !expanded {
            (
                adaptive_compact_width(active, "晴天 - 周杰伦", media, has_battery),
                COMPACT_IDLE[1],
                COMPACT_IDLE[1] * 0.5,
            )
        } else if active || reminder {
            (EXPANDED_ACTIVE[0], EXPANDED_ACTIVE[1] + extra_h, 26.0)
        } else {
            (EXPANDED_IDLE[0], EXPANDED_IDLE[1] + extra_h, 26.0)
        };
        RenderModel {
            language: Language::SimplifiedChinese,
            pill_w: w,
            pill_h: h,
            radius: r,
            expand_t: if expanded { 1.0 } else { 0.0 },
            hover_t: 0.0,
            hide_t: 0.0,
            tucked: false,
            expanded,
            active,
            activity: (media && !reminder).then_some(Activity::Media),
            activity_count: usize::from(media),
            activity_progress: None,
            media_controls: [media && !reminder; 3],
            playing: media && !reminder,
            has_reminder: reminder,
            topmost: false,
            pulse_phase: 0.0,
            time_text: "19:45".into(),
            date_text: "12月19日 周六".into(),
            status_badge: "正在播放".into(),
            title_text: "晴天 - 周杰伦".into(),
            detail_text: "本地音乐".into(),
            cpu_pct: Some(24.0),
            gpu_pct: Some(12.0),
            mem_pct: Some(48.0),
            cpu_ratio: "CPU 3.8/16核".into(),
            cpu_meta: "2.96GHz · 42W".into(),
            gpu_ratio: "GPU 1.4/2.0G".into(),
            gpu_meta: "135MHz · 13.4W".into(),
            mem_ratio: "内存 15.4/32G".into(),
            mem_meta: "可用 16.6G".into(),
            net_summary: "↓ 12.4 KB/s   ↑ 3.1 KB/s".into(),
            has_battery,
            show_battery: true,
            battery_pct: has_battery.then_some(78),
            battery_charging: has_battery,
            battery_plugged: has_battery,
            battery_status: if has_battery { "充电中" } else { "" }.into(),
            tab,
            tab_slide: tab_to_index(tab),
            theme_accent: 0x38BDF8,
            clock_hms: "19:45:30".into(),
            clock_day_progress: 0.82,
            clock_week_progress: 0.85,
            clock_day_label: "今日已过 82%".into(),
            clock_week_label: "本周进度 85%".into(),
            focus_running: false,
            focus_preset_mins: 25,
            focus_remaining_secs: 1500,
            focus_progress: 0.0,
            album_art: None,
            media_progress: None,
            can_seek: false,
            snap_center_guide: false,
            toast_text: None,
            toast_accent: 0x38BDF8,
            toast_is_check: false,
            shape: IslandShape::Capsule,
            material: IslandMaterial::Obsidian,
            clip_items: vec![
                ClipPreview {
                    label: "HarborDock 剪贴板测试条目".into(),
                    tag: "文本".into(),
                    copied_flash: false,
                },
            ],
            clip_total: 1,
            stash_items: vec![
                StashPreview {
                    name: "示例文档.pdf".into(),
                    ext: "PDF".into(),
                },
            ],
            stash_total: 1,
            stash_offset: 0,
            stash_copied_flash: false,
            complete_label: "完成".into(),
            topmost_label: "桌面层模式".into(),
            idle_footer: "暂无媒体或提醒".into(),
            hover_action: None,
            pressed_action: None,
        }
    }

    #[test]
    fn audio_only_keeps_activity_switching_without_transport_or_seek_targets() {
        for expanded in [false, true] {
            let mut model = sample_model(expanded, true, true, false, false, ExpandTab::Monitor);
            model.media_controls = [false; 3];
            model.activity_count = 2;
            model.media_progress = Some((0.25, "0:30 / 2:00".into()));
            let zones = hit_zones(&model);
            assert!(zones.iter().any(|zone| zone.action == HitAction::CycleActivity));
            assert!(!zones.iter().any(|zone| matches!(zone.action, HitAction::Previous | HitAction::Next | HitAction::PlayPause | HitAction::Seek)));
        }
    }

    #[test]
    fn media_buttons_follow_each_available_action_and_leave_seek_independent() {
        for expanded in [false, true] {
            for mask in 0..8 {
                let mut model = sample_model(expanded, true, true, false, true, ExpandTab::Monitor);
                model.media_controls = [mask & 1 != 0, mask & 2 != 0, mask & 4 != 0];
                model.activity_count = 2;
                model.media_progress = Some((0.25, "0:30 / 2:00".into()));
                model.can_seek = true;
                let zones = hit_zones(&model);
                let has = |action| zones.iter().any(|zone| zone.action == action);
                assert_eq!(has(HitAction::Previous), expanded && model.media_controls[0]);
                assert_eq!(has(HitAction::PlayPause), model.media_controls[1]);
                assert_eq!(has(HitAction::Next), expanded && model.media_controls[2]);
                assert_eq!(has(HitAction::Seek), expanded);
                assert!(has(HitAction::CycleActivity));
                let mut center = PAD_X + model.pill_w - 31.0;
                for zone in zones.iter().rev().filter(|zone| expanded && matches!(zone.action,
                    HitAction::Previous | HitAction::PlayPause | HitAction::Next)) {
                    assert_eq!(zone.rect.x + zone.rect.w * 0.5, center);
                    center -= 38.0;
                }
            }
        }
    }

    #[test]
    fn progress_input_uses_the_painted_media_track() {
        let mut model = sample_model(true, true, true, false, true, ExpandTab::Monitor);
        model.media_progress = Some((0.25, "0:30 / 2:00".into()));
        assert!(!hit_zones(&model).iter().any(|zone| zone.action == HitAction::Seek));
        model.can_seek = true;
        let zones = hit_zones(&model);
        let buttons = zones.iter().find(|zone| zone.action == HitAction::Previous).unwrap();
        assert!(zones.iter().any(|zone| zone.action == HitAction::Seek && zone.rect.contains(PAD_X + 46.0, buttons.rect.y + 48.5)));
    }

    #[test]
    fn both_header_positions_fold_without_closing_the_island() {
        let model = sample_model(true, true, true, false, false, ExpandTab::Monitor);
        let bounds = pill_bounds(&model);
        let zones = hit_zones(&model);
        for inset in [55.0, 39.0, 23.0] {
            let hit = zones.iter().find(|zone| zone.rect.contains(bounds.x + bounds.w - inset, bounds.y + 23.0));
            assert_eq!(hit.map(|zone| zone.action), Some(HitAction::Collapse));
        }
    }

    #[test]
    fn hit_zones_stay_inside_pill_and_never_overlap() {
        for tab in [
            ExpandTab::Monitor,
            ExpandTab::Clock,
            ExpandTab::Focus,
            ExpandTab::Clipboard,
            ExpandTab::Stash,
        ] {
            for has_battery in [false, true] {
                for (expanded, active, media, reminder) in [
                    (false, false, false, false),
                    (false, true, true, false),
                    (true, false, false, false),
                    (true, true, true, false),
                    (true, true, false, true),
                ] {
                    let model = sample_model(expanded, active, media, reminder, has_battery, tab);
            let bounds = pill_bounds(&model);
            let zones = hit_zones(&model);
            for (i, z) in zones.iter().enumerate() {
                assert!(z.rect.x >= bounds.x && z.rect.y >= bounds.y);
                assert!(z.rect.x + z.rect.w <= bounds.x + bounds.w);
                assert!(z.rect.y + z.rect.h <= bounds.y + bounds.h);
                for other in &zones[i + 1..] {
                    let overlap = (z.rect.x + z.rect.w).min(other.rect.x + other.rect.w)
                        - z.rect.x.max(other.rect.x)
                        > 0.0
                        && (z.rect.y + z.rect.h).min(other.rect.y + other.rect.h)
                            - z.rect.y.max(other.rect.y)
                            > 0.0;
                    assert!(!overlap, "{:?} overlaps {:?}", z.action, other.action);
                }
            }
                }
            }
        }
    }

    #[test]
    fn power_status_distinguishes_desktop_and_laptop_states() {
        let desktop = parse_power_status(1, 128, 255);
        assert!(!desktop.has_battery);
        assert_eq!(desktop.battery_percent, None);

        let unknown = parse_power_status(255, 255, 255);
        assert!(!unknown.has_battery);

        let charging = parse_power_status(1, 9, 64);
        assert!(charging.has_battery);
        assert!(charging.charging);
        assert!(charging.plugged);
        assert_eq!(charging.battery_percent, Some(64));

        let discharging = parse_power_status(0, 1, 18);
        assert!(discharging.has_battery);
        assert!(!discharging.charging);
        assert!(!discharging.plugged);
        assert_eq!(discharging.battery_percent, Some(18));
    }

    #[test]
    fn power_event_toasts_cover_plug_unplug_full_and_low_battery_hysteresis() {
        let mut low_warned = false;
        let desktop = PowerStatus::default();
        assert!(
            detect_power_event(desktop, desktop, &mut low_warned, Language::SimplifiedChinese)
                .is_none()
        );

        let batt60 = PowerStatus {
            has_battery: true,
            battery_percent: Some(60),
            charging: false,
            plugged: false,
        };
        let ac60 = PowerStatus {
            has_battery: true,
            battery_percent: Some(60),
            charging: true,
            plugged: true,
        };
        let ev_plug =
            detect_power_event(batt60, ac60, &mut low_warned, Language::SimplifiedChinese)
            .expect("plug event");
        assert!(ev_plug.0.contains("60%"));
        assert!(ev_plug.2);

        let ev_unplug =
            detect_power_event(ac60, batt60, &mut low_warned, Language::SimplifiedChinese)
            .expect("unplug event");
        assert!(ev_unplug.0.contains("60%"));
        assert!(!ev_unplug.2);

        let batt18 = PowerStatus {
            has_battery: true,
            battery_percent: Some(18),
            charging: false,
            plugged: false,
        };
        let ev_low =
            detect_power_event(batt60, batt18, &mut low_warned, Language::SimplifiedChinese)
            .expect("low battery event");
        assert!(ev_low.0.contains("18%"));
        assert!(low_warned);
        // Must not spam on subsequent polls while still below threshold
        assert!(
            detect_power_event(batt18, batt18, &mut low_warned, Language::SimplifiedChinese)
                .is_none()
        );

        let ac99 = PowerStatus {
            has_battery: true,
            battery_percent: Some(99),
            charging: true,
            plugged: true,
        };
        let ac100 = PowerStatus {
            has_battery: true,
            battery_percent: Some(100),
            charging: false,
            plugged: true,
        };
        let ev_full =
            detect_power_event(ac99, ac100, &mut low_warned, Language::SimplifiedChinese)
            .expect("full event");
        assert!(ev_full.0.contains("100%"));
        assert!(!low_warned);
    }

    #[test]
    fn audio_and_bluetooth_events_cover_mute_volume_and_bt_switch() {
        let spk = AudioHwStatus {
            available: true,
            volume: 50,
            muted: false,
            device_id: "dev-spk".into(),
            device_name: "扬声器 (Realtek(R) Audio)".into(),
            is_bluetooth: false,
        };
        assert!(detect_audio_hw_event(&spk, &spk, Language::SimplifiedChinese).is_none());

        let spk_vol = AudioHwStatus { volume: 72, ..spk.clone() };
        let ev_vol = detect_audio_hw_event(&spk, &spk_vol, Language::SimplifiedChinese)
            .expect("volume event");
        assert!(ev_vol.0.contains("72%"));

        let spk_mute = AudioHwStatus { muted: true, ..spk_vol.clone() };
        let ev_mute = detect_audio_hw_event(&spk_vol, &spk_mute, Language::SimplifiedChinese)
            .expect("mute event");
        assert!(ev_mute.0.contains("静音"));

        let bt = AudioHwStatus {
            available: true,
            volume: 65,
            muted: false,
            device_id: "dev-bt".into(),
            device_name: "耳机 (AirPods Pro Stereo)".into(),
            is_bluetooth: is_bluetooth_audio_name("耳机 (AirPods Pro Stereo)"),
        };
        assert!(bt.is_bluetooth);
        let ev_bt_in = detect_audio_hw_event(&spk_mute, &bt, Language::SimplifiedChinese)
            .expect("bt connect event");
        assert!(ev_bt_in.0.contains("蓝牙音频"));
        assert!(ev_bt_in.0.contains("AirPods Pro"));
        assert!(ev_bt_in.2);

        let ev_bt_out = detect_audio_hw_event(&bt, &spk, Language::SimplifiedChinese)
            .expect("bt disconnect event");
        assert!(ev_bt_out.0.contains("蓝牙已断开"));
        assert!(!ev_bt_out.2);
    }

    #[test]
    fn adaptive_compact_width_scales_with_content_and_clamps() {
        assert_eq!(
            adaptive_compact_width(false, "很长的标题", false, false),
            COMPACT_IDLE[0]
        );
        assert_eq!(
            adaptive_compact_width(false, "很长的标题", false, true),
            COMPACT_IDLE[0] + COMPACT_BATTERY_EXTRA_W
        );
        let short = adaptive_compact_width(true, "夜曲", false, false);
        let long = adaptive_compact_width(
            true,
            "这是一段非常非常长的实时歌曲标题测试内容用于验证上限裁剪",
            true,
            false,
        );
        let long_bat = adaptive_compact_width(
            true,
            "这是一段非常非常长的实时歌曲标题测试内容用于验证上限裁剪",
            true,
            true,
        );
        assert!(short >= COMPACT_IDLE[0]);
        assert!(long <= COMPACT_MAX_WIDTH);
        assert!(long >= short);
        assert!(long_bat <= COMPACT_MAX_WIDTH_BATTERY);
        assert!(long_bat > long);

        let compact_laptop = sample_model(false, false, false, false, true, ExpandTab::Monitor);
        let zones = hit_zones(&compact_laptop);
        assert!(zones.iter().any(|z| z.action == HitAction::ExpandMonitor));
        let compact_desktop = sample_model(false, false, false, false, false, ExpandTab::Monitor);
        assert!(hit_zones(&compact_desktop).is_empty());
    }

    #[test]
    fn expanded_activity_card_resizes_without_media_or_hover_change() {
        for reduced in [false, true] {
            let mut motion = IslandMotion::new(EXPANDED_IDLE[0], EXPANDED_IDLE[1], 26.0);
            motion.snap(EXPANDED_IDLE[0], EXPANDED_IDLE[1], 26.0, true, false, false);
            for size in [EXPANDED_ACTIVE, EXPANDED_IDLE] {
                motion.set_targets(size[0], size[1], 26.0, true, false, false);
                assert!(motion.needs_frame());
                for _ in 0..90 {
                    if !motion.step(1.0 / 60.0, reduced) {
                        break;
                    }
                }
                assert_eq!(motion.height.value, size[1]);
                assert!(!motion.needs_frame());
            }
        }
    }

    #[test]
    fn spring_motion_converges_cleanly_to_expanded_and_back() {
        let mut m = IslandMotion::new(COMPACT_IDLE[0], COMPACT_IDLE[1], 17.0);
        m.set_targets(EXPANDED_IDLE[0], EXPANDED_IDLE[1], 26.0, true, true, false);
        for _ in 0..90 {
            m.step(1.0 / 60.0, false);
        }
        assert!((m.width.value - EXPANDED_IDLE[0]).abs() < 0.5);
        assert!((m.height.value - EXPANDED_IDLE[1]).abs() < 0.5);
        assert!((m.expand_t.value - 1.0).abs() < 0.02);

        m.set_targets(COMPACT_IDLE[0], COMPACT_IDLE[1], 17.0, false, false, true);
        for _ in 0..90 {
            m.step(1.0 / 60.0, false);
        }
        assert!((m.width.value - COMPACT_IDLE[0]).abs() < 0.5);
        assert!((m.expand_t.value).abs() < 0.02);
        assert!((m.hide_t.value - 1.0).abs() < 0.02);

        m.set_targets(COMPACT_IDLE[0], COMPACT_IDLE[1], 17.0, false, false, false);
        for _ in 0..90 {
            m.step(1.0 / 60.0, false);
        }
        assert!((m.hide_t.value).abs() < 0.02);
    }

    #[test]
    fn tab_slide_spring_and_studio_theme_accent_mapping_work() {
        let mut m = IslandMotion::new(COMPACT_IDLE[0], COMPACT_IDLE[1], 17.0);
        m.set_tab_target(4.0, false);
        for _ in 0..60 {
            m.step(1.0 / 60.0, false);
        }
        assert!((m.tab_slide.value - 4.0).abs() < 0.02);
        assert_eq!(studio_theme_accent_for_id("obsidian"), 0x0A84FF);
        assert_eq!(studio_theme_accent_for_id("matcha-mist"), 0x34D399);
        assert_eq!(studio_theme_accent_for_id("amber-espresso"), 0xF59E0B);
        assert_eq!(studio_theme_accent_for_id("unknown"), 0x38BDF8);
    }
}
