//! Native, single-threaded Win32 panel. No polling timer exists while hidden.

use crate::{
    shared_system_sampler, MemoryReading, MetricStatus, Metrics, PerformanceFeed, SamplingSubscription,
    SharedSampler, Snapshot, WindowsSampler, SNAPSHOT_READY,
};
use harbor_app_preferences::{
    load_from_env,
    runtime::{current_runtime_policy, preferences_changed_message, ThemeSurface},
    ui_kit::{self, rgb, PixelBuffer},
    scale_dip, tr, Language, RuntimePolicy,
};
use std::{cell::RefCell, mem::zeroed, ptr::null, time::Duration};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        BeginPaint, CreateFontW, DeleteObject, EndPaint, GetStockObject, GetSysColor,
        GetSysColorBrush, InvalidateRect, SetBkMode, SetTextColor, UpdateWindow, CLIP_DEFAULT_PRECIS,
        COLOR_WINDOW, COLOR_WINDOWTEXT, DEFAULT_CHARSET, DEFAULT_GUI_FONT, DEFAULT_PITCH,
        FW_NORMAL, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
    },
    System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_LEFT},
    UI::{
        HiDpi::{GetDpiForSystem, GetDpiForWindow},
        HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        WindowsAndMessaging::*,
    },
};

pub const WINDOW_CLASS: &str = "HarborDesk.PerformancePanel.v1";
pub const WINDOW_TITLE: &str = "HarborDesk · 性能";
pub const ID_CPU_VALUE: i32 = 4101;
pub const ID_MEMORY_VALUE: i32 = 4102;
pub const ID_CPU_STATUS: i32 = 4103;
pub const ID_MEMORY_STATUS: i32 = 4104;
pub const ID_GPU_VALUE: i32 = 4105;
pub const ID_DOWNLOAD_VALUE: i32 = 4106;
pub const ID_UPLOAD_VALUE: i32 = 4107;
pub const ID_GPU_STATUS: i32 = 4108;
pub const ID_NETWORK_STATUS: i32 = 4109;
pub const ID_PANEL_STATUS: i32 = 4110;
pub const SAMPLE_TIMER_ID: usize = 1;
#[allow(dead_code)]
pub const SAMPLE_INTERVAL_MS: u32 = 1000;

struct Panel {
    sampler: SamplingSubscription<WindowsSampler>,
    profile: Option<String>,
    feed: Option<PerformanceFeed>,
    snapshot: Option<Snapshot>,
    status: String,
    timer_active: bool,
    session: crate::SessionWatch,
    post_quit_on_destroy: bool,
    theme: ThemeSurface,
    policy: RuntimePolicy,
    interval_ms: u32,
    font: HFONT,
    font_sub: HFONT,
    font_net: HFONT,
    cpu_hist: Vec<f32>,
    mem_hist: Vec<f32>,
    gpu_hist: Vec<f32>,
    net_hist: Vec<f32>,
    net_peak_bps: f64,
}

impl Panel {
    fn new(post_quit_on_destroy: bool, hub: SharedSampler<WindowsSampler>) -> Self {
        let theme = ThemeSurface::from_env();
        let policy = current_runtime_policy(theme.preferences());
        let interval_ms = policy.recommended_sample_ms.max(250);
        let sampler = hub.subscribe();
        sampler.set_interval(Duration::from_millis(u64::from(interval_ms)));
        let status = tr(
            theme.language(),
            "等待面板显示",
            "等待面板顯示",
            "Waiting for panel",
        )
        .to_owned();
        Self {
            sampler,
            profile: None,
            feed: None,
            snapshot: None,
            status,
            timer_active: false,
            session: Default::default(),
            post_quit_on_destroy,
            theme,
            policy,
            interval_ms,
            font: 0,
            font_sub: 0,
            font_net: 0,
            cpu_hist: Vec::with_capacity(32),
            mem_hist: Vec::with_capacity(32),
            gpu_hist: Vec::with_capacity(32),
            net_hist: Vec::with_capacity(32),
            net_peak_bps: 64.0 * 1024.0,
        }
    }

    fn push_metrics_history(&mut self, m: Metrics) {
        fn push(hist: &mut Vec<f32>, v: f32) {
            if hist.len() >= 32 {
                hist.remove(0);
            }
            hist.push(v.clamp(0.0, 1.0));
        }
        if let Some(cpu) = m.cpu_percent.filter(|v| v.is_finite()) {
            push(&mut self.cpu_hist, (cpu / 100.0) as f32);
        }
        if let Some(mem) = m.memory.filter(|r| r.total_bytes > 0 && r.used_bytes <= r.total_bytes) {
            push(&mut self.mem_hist, (mem.used_bytes as f64 / mem.total_bytes as f64) as f32);
        }
        if let Some(gpu) = m.gpu_percent.filter(|v| v.is_finite()) {
            push(&mut self.gpu_hist, (gpu / 100.0) as f32);
        }
        if let Some(net) = m.network {
            let total = (net.download_bytes_per_sec.max(0.0) + net.upload_bytes_per_sec.max(0.0))
                .max(0.0);
            self.net_peak_bps = (self.net_peak_bps * 0.92).max(total).max(64.0 * 1024.0);
            push(&mut self.net_hist, (total / self.net_peak_bps) as f32);
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        if self.font != 0 {
            unsafe { DeleteObject(self.font) };
            self.font = 0;
        }
        if self.font_sub != 0 {
            unsafe { DeleteObject(self.font_sub) };
            self.font_sub = 0;
        }
        if self.font_net != 0 {
            unsafe { DeleteObject(self.font_net) };
            self.font_net = 0;
        }
    }
}

thread_local! { static STATE: RefCell<Option<Panel>> = const { RefCell::new(None) }; }

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn with<T>(f: impl FnOnce(&mut Panel) -> T) -> Option<T> {
    STATE.with(|state| state.try_borrow_mut().ok()?.as_mut().map(f))
}

fn interface_scale() -> u16 {
    with(|p| p.theme.interface_scale()).unwrap_or_else(|| load_from_env().interface_scale)
}

fn language() -> Language {
    with(|p| p.theme.language()).unwrap_or_else(|| load_from_env().language)
}

fn window_title(lang: Language) -> &'static str {
    tr(lang, WINDOW_TITLE, "HarborDesk · 效能", "HarborDesk · Performance")
}

fn live_status_text(lang: Language, policy: &RuntimePolicy) -> String {
    let secs = policy.recommended_sample_ms as f32 / 1000.0;
    let cadence = if policy.recommended_sample_ms % 1000 == 0 {
        format!("{}", policy.recommended_sample_ms / 1000)
    } else {
        format!("{secs:.1}")
    };
    if policy.game_mode {
        match lang {
            Language::SimplifiedChinese => format!("实时 · 游戏模式降频（{cadence} 秒采样）"),
            Language::TraditionalChinese => format!("即時 · 遊戲模式降頻（{cadence} 秒取樣）"),
            Language::English => format!("Live · Game Mode throttled ({cadence}s interval)"),
        }
    } else if policy.balanced {
        match lang {
            Language::SimplifiedChinese => format!("实时 · {cadence} 秒采样"),
            Language::TraditionalChinese => format!("即時 · {cadence} 秒取樣"),
            Language::English => format!("Live · Balanced ({cadence}s interval)"),
        }
    } else {
        match lang {
            Language::SimplifiedChinese => format!("实时 · 高频采样（{cadence} 秒）"),
            Language::TraditionalChinese => format!("即時 · 高頻取樣（{cadence} 秒）"),
            Language::English => format!("Live · High frequency ({cadence}s interval)"),
        }
    }
}

fn scale(hwnd: HWND, dip: i32) -> i32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    scale_dip(dip, dpi, interface_scale())
}

fn rebuild_font(hwnd: HWND) {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let make = |dip: i32, weight: i32| unsafe {
        CreateFontW(
            -scale_dip(dip, dpi, interface_scale()).max(10),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            5, // CLEARTYPE_QUALITY
            DEFAULT_PITCH as u32,
            wide("Microsoft YaHei UI").as_ptr(),
        )
    };
    let font = make(18, 600);
    let font_sub = make(11, FW_NORMAL as i32);
    let font_net = make(14, 600);
    if font == 0 {
        return;
    }
    let (old, old_sub, old_net) = with(|p| {
        (
            std::mem::replace(&mut p.font, font),
            std::mem::replace(&mut p.font_sub, font_sub),
            std::mem::replace(&mut p.font_net, font_net),
        )
    })
    .unwrap_or((0, 0, 0));
    for id in [
        ID_CPU_VALUE,
        ID_MEMORY_VALUE,
        ID_CPU_STATUS,
        ID_MEMORY_STATUS,
        ID_GPU_VALUE,
        ID_DOWNLOAD_VALUE,
        ID_UPLOAD_VALUE,
        ID_GPU_STATUS,
        ID_NETWORK_STATUS,
        ID_PANEL_STATUS,
    ] {
        let ctrl = unsafe { GetDlgItem(hwnd, id) };
        if ctrl != 0 {
            let use_font = if [ID_CPU_VALUE, ID_MEMORY_VALUE, ID_GPU_VALUE].contains(&id) {
                font
            } else if [ID_DOWNLOAD_VALUE, ID_UPLOAD_VALUE].contains(&id) && font_net != 0 {
                font_net
            } else if font_sub != 0 {
                font_sub
            } else {
                font
            };
            unsafe { SendMessageW(ctrl, WM_SETFONT, use_font as WPARAM, 1) };
        }
    }
    if old != 0 {
        unsafe { DeleteObject(old) };
    }
    if old_sub != 0 {
        unsafe { DeleteObject(old_sub) };
    }
    if old_net != 0 {
        unsafe { DeleteObject(old_net) };
    }
}

fn apply_preferences(hwnd: HWND) {
    let Some((lang, timer_active, interval_ms)) = with(|panel| {
        let _ = panel.theme.reload_from_env();
        let next_policy = current_runtime_policy(panel.theme.preferences());
        let next_interval = next_policy.recommended_sample_ms.max(250);
        panel.policy = next_policy;
        panel.interval_ms = next_interval;
        panel
            .sampler
            .set_interval(Duration::from_millis(u64::from(next_interval)));
        if panel.timer_active || panel.feed.is_some() {
            panel.status = live_status_text(panel.theme.language(), &panel.policy);
        }
        (panel.theme.language(), panel.timer_active, next_interval)
    }) else {
        return;
    };
    unsafe { SetWindowTextW(hwnd, wide(window_title(lang)).as_ptr()) };
    if timer_active {
        unsafe { SetTimer(hwnd, SAMPLE_TIMER_ID, interval_ms, None) };
    }
    with(|panel| panel.theme.apply_chrome(hwnd));
    rebuild_font(hwnd);
    layout(hwnd);
    update_text(hwnd);
    unsafe { InvalidateRect(hwnd, null(), 1) };
}

fn child(hwnd: HWND, class: &str, text: &str, id: i32, style: WINDOW_STYLE) -> HWND {
    let class = wide(class);
    let text = wide(text);
    let instance = unsafe { GetModuleHandleW(null()) };
    let control = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            hwnd,
            id as HMENU,
            instance,
            null(),
        )
    };
    if control != 0 {
        let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
        if font != 0 {
            unsafe { SendMessageW(control, WM_SETFONT, font as WPARAM, 1) };
        }
    }
    control
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let controls = [
        child(hwnd, "STATIC", "采样中", ID_CPU_VALUE, SS_LEFT),
        child(hwnd, "STATIC", "不可用", ID_MEMORY_VALUE, SS_LEFT),
        child(
            hwnd,
            "STATIC",
            "CPU 使用率 · 全系统差分 · 1 秒",
            ID_CPU_STATUS,
            SS_LEFT,
        ),
        child(hwnd, "STATIC", "不可用", ID_GPU_VALUE, SS_LEFT),
        child(hwnd, "STATIC", "下载 · 不可用", ID_DOWNLOAD_VALUE, SS_LEFT),
        child(hwnd, "STATIC", "上传 · 不可用", ID_UPLOAD_VALUE, SS_LEFT),
        child(hwnd, "STATIC", "GPU · 等待采样", ID_GPU_STATUS, SS_LEFT),
        child(
            hwnd,
            "STATIC",
            "物理网络接口 · 等待采样",
            ID_NETWORK_STATUS,
            SS_LEFT,
        ),
        child(hwnd, "STATIC", "等待面板显示", ID_PANEL_STATUS, SS_LEFT),
        child(
            hwnd,
            "STATIC",
            "物理内存 · 已用 / 总量",
            ID_MEMORY_STATUS,
            SS_LEFT,
        ),
    ];
    if controls.contains(&0) {
        return Err(format!(
            "CreateWindowExW failed for performance controls: {}",
            std::io::Error::last_os_error()
        ));
    }
    rebuild_font(hwnd);
    with(|panel| panel.theme.apply_chrome(hwnd));
    layout(hwnd);
    update_text(hwnd);
    Ok(())
}

fn place(hwnd: HWND, id: i32, x: i32, y: i32, width: i32, height: i32) {
    let control = unsafe { GetDlgItem(hwnd, id) };
    if control != 0 {
        unsafe {
            SetWindowPos(
                control,
                0,
                scale(hwnd, x),
                scale(hwnd, y),
                scale(hwnd, width),
                scale(hwnd, height),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

fn layout(hwnd: HWND) {
    let mut client: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
        return;
    }
    let width_dip = ((client.right - client.left) * 96 / scale(hwnd, 96)).max(640);
    let height_dip = ((client.bottom - client.top) * 96 / scale(hwnd, 96)).max(380);
    let pad = 20;
    let gap = 14;
    let card_w = (width_dip - pad * 2 - gap) / 2;
    let status_h = 34;
    let cards_h = (height_dip - pad * 2 - status_h - gap * 2).max(260);
    let card_h = cards_h / 2;
    let lx = pad;
    let rx = pad + card_w + gap;
    let top_y = pad;
    let bot_y = pad + card_h + gap;
    let inner_w = (card_w - 32).max(120);

    place(hwnd, ID_CPU_VALUE, lx + 22, top_y + 14, inner_w, 28);
    place(hwnd, ID_CPU_STATUS, lx + 16, top_y + card_h - 46, inner_w, 38);

    place(hwnd, ID_MEMORY_VALUE, rx + 22, top_y + 14, inner_w, 28);
    place(hwnd, ID_MEMORY_STATUS, rx + 16, top_y + card_h - 46, inner_w, 38);

    place(hwnd, ID_GPU_VALUE, lx + 22, bot_y + 14, inner_w, 28);
    place(hwnd, ID_GPU_STATUS, lx + 16, bot_y + card_h - 46, inner_w, 38);

    place(hwnd, ID_DOWNLOAD_VALUE, rx + 22, bot_y + 14, inner_w, 24);
    place(hwnd, ID_UPLOAD_VALUE, rx + 22, bot_y + 38, inner_w, 24);
    place(hwnd, ID_NETWORK_STATUS, rx + 16, bot_y + card_h - 46, inner_w, 38);

    place(
        hwnd,
        ID_PANEL_STATUS,
        pad + 26,
        bot_y + card_h + gap + 8,
        width_dip - pad * 2 - 40,
        22,
    );
}

fn percent_text(label: &str, value: Option<f64>, status: MetricStatus) -> String {
    match value {
        Some(value) if value.is_finite() => format!("{label} · {:.0}%", value.clamp(0.0, 100.0)),
        _ if status == MetricStatus::WarmingUp => format!("{label} · 采样中"),
        _ if status == MetricStatus::Inactive => format!("{label} · 采样暂停"),
        _ => format!("{label} · 不可用"),
    }
}
fn rate_text(label: &str, value: Option<f64>, status: MetricStatus) -> String {
    match value {
        Some(v) if v.is_finite() && v >= 0.0 => {
            let (n, unit) = if v >= 1024.0 * 1024.0 {
                (v / (1024.0 * 1024.0), "MiB/s")
            } else if v >= 1024.0 {
                (v / 1024.0, "KiB/s")
            } else {
                (v, "B/s")
            };
            format!("{label} · {n:.1} {unit}")
        }
        _ if status == MetricStatus::WarmingUp => format!("{label} · 采样中"),
        _ if status == MetricStatus::Inactive => format!("{label} · 采样暂停"),
        _ => format!("{label} · 不可用"),
    }
}

fn memory_text(memory: Option<MemoryReading>) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    match memory {
        Some(value) if value.total_bytes > 0 && value.used_bytes <= value.total_bytes => {
            let pct = (value.used_bytes as f64 / value.total_bytes as f64) * 100.0;
            format!(
                "{:.0}% · {:.1} / {:.1} GB",
                pct.clamp(0.0, 100.0),
                value.used_bytes as f64 / GIB,
                value.total_bytes as f64 / GIB
            )
        }
        _ => "不可用".to_owned(),
    }
}

fn format_freq_ghz_or_mhz(mhz: u32) -> String {
    if mhz >= 1000 {
        format!("{:.2} GHz", f64::from(mhz) / 1000.0)
    } else {
        format!("{mhz} MHz")
    }
}

fn format_cpu_status_line(metrics: Metrics, lang: Language) -> String {
    let mut parts = Vec::new();
    if let Some(active) = metrics.cpu_active_cores() {
        let unit = tr(lang, "核", "核", "cores");
        parts.push(format!("{active:.1} / {} {unit}", metrics.cpu_logical_cores));
    } else if metrics.cpu_logical_cores > 0 {
        let unit = tr(lang, "逻辑核心", "邏輯核心", "logical cores");
        parts.push(format!("{} {unit}", metrics.cpu_logical_cores));
    }
    if let Some(mhz) = metrics.cpu_freq_mhz {
        parts.push(format_freq_ghz_or_mhz(mhz));
    }
    if let Some(watts) = metrics.cpu_power_watts {
        parts.push(format!("{watts:.1} W"));
    } else if let Some(watts) = metrics.system_power_watts {
        let p_lbl = tr(lang, "整机", "整機", "Sys");
        parts.push(format!("{p_lbl} {watts:.1} W"));
    }
    if let Some(temp) = metrics.cpu_temp_c {
        parts.push(format!("{temp}°C"));
    }
    let top = if parts.is_empty() {
        tr(
            lang,
            "CPU 使用率 · 全系统差分",
            "CPU 使用率 · 全系統差分",
            "CPU Usage · System Delta",
        )
        .to_owned()
    } else {
        parts.join(" · ")
    };
    format!("{top}\r\n{}", metrics.cpu_status.text())
}

fn format_memory_status_line(metrics: Metrics, lang: Language) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let top = match metrics.memory.filter(|m| m.total_bytes > 0 && m.used_bytes <= m.total_bytes) {
        Some(mem) => {
            let free_gb = mem.total_bytes.saturating_sub(mem.used_bytes) as f64 / GIB;
            let used_gb = mem.used_bytes as f64 / GIB;
            let total_gb = mem.total_bytes as f64 / GIB;
            match lang {
                Language::SimplifiedChinese => {
                    format!("已用 {used_gb:.1} / {total_gb:.1} GB · 可用 {free_gb:.1} GB")
                }
                Language::TraditionalChinese => {
                    format!("已用 {used_gb:.1} / {total_gb:.1} GB · 可用 {free_gb:.1} GB")
                }
                Language::English => {
                    format!("Used {used_gb:.1} / {total_gb:.1} GB · Free {free_gb:.1} GB")
                }
            }
        }
        None => tr(
            lang,
            "物理内存 · 已用 / 总量",
            "實體記憶體 · 已用 / 總量",
            "Physical Memory · Used / Total",
        )
        .to_owned(),
    };
    format!("{top}\r\n{}", metrics.memory_status.text())
}

fn format_gpu_status_line(metrics: Metrics, lang: Language) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let mut parts = Vec::new();
    if let Some(vram) = metrics
        .gpu_vram
        .filter(|m| m.total_bytes > 0 && m.used_bytes <= m.total_bytes)
    {
        let pct = (vram.used_bytes as f64 / vram.total_bytes as f64) * 100.0;
        let lbl = tr(lang, "显存", "顯示卡記憶體", "VRAM");
        parts.push(format!(
            "{lbl} {:.0}% ({:.2}/{:.1}G)",
            pct.clamp(0.0, 100.0),
            vram.used_bytes as f64 / GIB,
            vram.total_bytes as f64 / GIB
        ));
    }
    if let Some(mhz) = metrics.gpu_freq_mhz {
        parts.push(format!("{mhz} MHz"));
    }
    if let Some(watts) = metrics.gpu_power_watts {
        parts.push(format!("{watts:.1} W"));
    }
    if let Some(temp) = metrics.gpu_temp_c {
        parts.push(format!("{temp}°C"));
    }
    if let Some(fan) = metrics.gpu_fan_percent {
        parts.push(format!("风扇 {fan}%"));
    }
    let top = if parts.is_empty() {
        tr(
            lang,
            "GPU · 最忙物理引擎",
            "GPU · 最忙實體引擎",
            "GPU · Busiest Engine",
        )
        .to_owned()
    } else {
        parts.join(" · ")
    };
    format!("{top}\r\n{}", metrics.gpu_status.text())
}

impl Metrics {
    pub fn compact_lines(self) -> [String; 2] {
        let memory = self.memory.filter(|reading| {
            reading.total_bytes != 0 && reading.used_bytes <= reading.total_bytes
        }).map(|reading| reading.used_bytes as f64 * 100. / reading.total_bytes as f64);
        [
            format!("{}      {}      {}",
                percent_text("CPU", self.cpu_percent, self.cpu_status),
                percent_text("内存", memory, self.memory_status),
                percent_text("GPU", self.gpu_percent, self.gpu_status)),
            format!("{}      {}",
                rate_text("↓", self.network.map(|rates| rates.download_bytes_per_sec), self.network_status),
                rate_text("↑", self.network.map(|rates| rates.upload_bytes_per_sec), self.network_status)),
        ]
    }
}

fn update_text(hwnd: HWND) {
    let (metrics, status, lang) = with(|panel| {
        let m = panel
            .snapshot
            .map_or_else(|| panel.sampler.metrics(), |frame| frame.metrics);
        panel.push_metrics_history(m);
        (m, panel.status.clone(), panel.theme.language())
    })
    .unwrap_or_else(|| (Metrics::default(), String::new(), language()));
    render_metrics(hwnd, metrics, &status, lang);
}

fn render_metrics(hwnd: HWND, metrics: Metrics, status: &str, lang: Language) {
    let dl_label = tr(lang, "下载", "下載", "Download");
    let ul_label = tr(lang, "上传", "上傳", "Upload");
    let net_desc = tr(lang, "物理网络接口", "實體網路介面", "Physical NICs");
    let power_note = match (metrics.cpu_power_watts, metrics.gpu_power_watts, metrics.system_power_watts) {
        (Some(c), Some(g), _) => format!(" · 功耗 {:.1}W", c + g),
        (_, Some(g), _) => format!(" · GPU {:.1}W", g),
        (Some(c), None, _) => format!(" · CPU {:.1}W", c),
        (None, None, Some(s)) => format!(" · 整机 {:.1}W", s),
        _ => String::new(),
    };
    for (id, text) in [
        (
            ID_CPU_VALUE,
            percent_text("CPU", metrics.cpu_percent, metrics.cpu_status),
        ),
        (ID_MEMORY_VALUE, memory_text(metrics.memory)),
        (ID_CPU_STATUS, format_cpu_status_line(metrics, lang)),
        (ID_MEMORY_STATUS, format_memory_status_line(metrics, lang)),
        (
            ID_GPU_VALUE,
            percent_text("GPU", metrics.gpu_percent, metrics.gpu_status),
        ),
        (ID_GPU_STATUS, format_gpu_status_line(metrics, lang)),
        (
            ID_DOWNLOAD_VALUE,
            rate_text(
                dl_label,
                metrics.network.map(|n| n.download_bytes_per_sec),
                metrics.network_status,
            ),
        ),
        (
            ID_UPLOAD_VALUE,
            rate_text(
                ul_label,
                metrics.network.map(|n| n.upload_bytes_per_sec),
                metrics.network_status,
            ),
        ),
        (
            ID_NETWORK_STATUS,
            format!(
                "{net_desc} · {}{power_note}\r\n{}",
                metrics.interface_count,
                metrics.network_status.text()
            ),
        ),
        (ID_PANEL_STATUS, status.to_owned()),
    ] {
        let text = wide(&text);
        unsafe { SetWindowTextW(GetDlgItem(hwnd, id), text.as_ptr()) };
    }
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

fn refresh(hwnd: HWND) {
    let rearm = with(|panel| {
        if !panel.sampler.is_active() {
            return None;
        }
        let next_policy = current_runtime_policy(panel.theme.preferences());
        let next_interval = next_policy.recommended_sample_ms.max(250);
        let interval_changed = next_interval != panel.interval_ms;
        panel.policy = next_policy;
        if interval_changed {
            panel.interval_ms = next_interval;
            panel
                .sampler
                .set_interval(Duration::from_millis(u64::from(next_interval)));
        }
        let sampled = panel.sampler.tick().is_some();
        if sampled {
            panel.status = live_status_text(panel.theme.language(), &panel.policy);
        }
        Some((sampled, interval_changed, next_interval))
    })
    .flatten();
    if let Some((sampled, interval_changed, next_interval)) = rearm {
        if interval_changed {
            unsafe { SetTimer(hwnd, SAMPLE_TIMER_ID, next_interval, None) };
        }
        if sampled {
            update_text(hwnd);
        }
    }
}

/// Timer teardown must remain effective after the model is already inactive:
/// hide, minimize, close and destroy may all request it during one lifetime.
fn stop_sampling(hwnd: HWND) {
    unsafe { KillTimer(hwnd, SAMPLE_TIMER_ID) };
    with(|panel| {
        panel.feed = None;
        panel.snapshot = None;
        panel.sampler.set_active(false);
        panel.timer_active = false;
        panel.status = tr(
            panel.theme.language(),
            "已隐藏或最小化 · 采样暂停",
            "已隱藏或最小化 · 取樣暫停",
            "Hidden or minimized · Sampling paused",
        )
        .to_owned();
    });
}

fn set_sampling(hwnd: HWND, active: bool) {
    if !active || with(|panel| panel.session.paused()).unwrap_or(true) {
        stop_sampling(hwnd);
        update_text(hwnd);
        return;
    }
    if let Some(started) = with(|panel| {
        let profile = panel.profile.as_deref()?;
        if panel.feed.is_some() {
            return Some(false);
        }
        let lang = panel.theme.language();
        panel.feed = PerformanceFeed::start(hwnd, profile).ok();
        panel.status = if panel.feed.is_some() {
            tr(lang, "正在建立采样基线", "正在建立取樣基線", "Establishing sampling baseline")
        } else {
            tr(lang, "性能采样不可用", "效能取樣不可用", "Performance sampling unavailable")
        }
        .to_owned();
        Some(true)
    })
    .flatten()
    {
        if started {
            update_text(hwnd);
        }
        return;
    }
    let Some((changed, interval_ms)) = with(|panel| {
        let next_policy = current_runtime_policy(panel.theme.preferences());
        let next_interval = next_policy.recommended_sample_ms.max(250);
        panel.policy = next_policy;
        panel.interval_ms = next_interval;
        panel
            .sampler
            .set_interval(Duration::from_millis(u64::from(next_interval)));
        (panel.sampler.set_active(true), next_interval)
    }) else {
        return;
    };
    if !changed {
        return;
    }
    with(|panel| {
        panel.status = tr(
            panel.theme.language(),
            "正在建立 CPU / GPU / 网络基线",
            "正在建立 CPU / GPU / 網路基線",
            "Establishing CPU / GPU / Network baseline",
        )
        .to_owned();
    });
    let timer = unsafe { SetTimer(hwnd, SAMPLE_TIMER_ID, interval_ms, None) };
    with(|panel| panel.timer_active = timer != 0);
    if timer == 0 {
        stop_sampling(hwnd);
        with(|panel| {
            panel.status = tr(
                panel.theme.language(),
                "定时器不可用 · 未采样",
                "計時器不可用 · 未取樣",
                "Timer unavailable · Not sampling",
            )
            .to_owned();
        });
        update_text(hwnd);
        return;
    }
    // The first sample gets memory immediately and establishes CPU baseline.
    refresh(hwnd);
}

fn paint_dashboard(hwnd: HWND, dc: HDC) {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let Some((tokens, metrics, cpu_h, mem_h, gpu_h, net_h, active)) = with(|panel| {
        let m = panel
            .snapshot
            .map_or_else(|| panel.sampler.metrics(), |frame| frame.metrics);
        (
            panel.theme.tokens(),
            m,
            panel.cpu_hist.clone(),
            panel.mem_hist.clone(),
            panel.gpu_hist.clone(),
            panel.net_hist.clone(),
            panel.timer_active || panel.feed.is_some(),
        )
    }) else {
        return;
    };

    let px = |dip: i32| scale(hwnd, dip) as f32;
    let width_dip = ((rect.right - rect.left) * 96 / scale(hwnd, 96)).max(640);
    let height_dip = ((rect.bottom - rect.top) * 96 / scale(hwnd, 96)).max(380);
    let pad = 20;
    let gap = 14;
    let card_w = (width_dip - pad * 2 - gap) / 2;
    let status_h = 34;
    let cards_h = (height_dip - pad * 2 - status_h - gap * 2).max(260);
    let card_h = cards_h / 2;
    let lx = pad;
    let rx = pad + card_w + gap;
    let top_y = pad;
    let bot_y = pad + card_h + gap;
    let rad = px(14);

    let mut buf = PixelBuffer::new(w, h, tokens.canvas);

    let cpu_accent = if tokens.high_contrast { tokens.accent } else { rgb(47, 143, 255) };
    let mem_accent = if tokens.high_contrast { tokens.accent } else { rgb(139, 92, 246) };
    let gpu_accent = if tokens.high_contrast { tokens.accent } else { rgb(16, 185, 129) };
    let net_accent = if tokens.high_contrast { tokens.accent } else { rgb(6, 182, 212) };

    let cpu_frac = metrics.cpu_percent.unwrap_or(0.0).clamp(0.0, 100.0) as f32 / 100.0;
    let mem_frac = metrics
        .memory
        .filter(|r| r.total_bytes > 0 && r.used_bytes <= r.total_bytes)
        .map(|r| r.used_bytes as f32 / r.total_bytes as f32)
        .unwrap_or(0.0);
    let gpu_frac = metrics.gpu_percent.unwrap_or(0.0).clamp(0.0, 100.0) as f32 / 100.0;

    let draw_metric_card = |buf: &mut PixelBuffer,
                            x_dip: i32,
                            y_dip: i32,
                            accent: u32,
                            bar_frac: Option<f32>,
                            hist: &[f32]| {
        let cx = px(x_dip);
        let cy = px(y_dip);
        let cw = px(card_w);
        let ch = px(card_h);
        buf.draw_card(cx, cy, cw, ch, rad, &tokens);
        // Left accent pill indicator beside the main metric readout
        buf.round_rect(
            cx + px(12),
            cy + px(18),
            px(4).max(3.0),
            px(22),
            px(2),
            Some((accent, 1.0)),
            None,
        );
        if let Some(frac) = bar_frac {
            buf.progress_bar(
                cx + px(16),
                cy + px(50),
                (cw - px(32)).max(20.0),
                px(7).max(5.0),
                frac,
                accent,
                &tokens,
            );
        }
        let spark_top = if bar_frac.is_some() { 62 } else { 68 };
        let spark_h = (card_h - spark_top - 52).max(16);
        if hist.len() >= 2 && spark_h >= 16 {
            buf.sparkline(
                cx + px(16),
                cy + px(spark_top),
                (cw - px(32)).max(20.0),
                px(spark_h),
                hist,
                accent,
                tokens.dark,
            );
        }
    };

    draw_metric_card(&mut buf, lx, top_y, cpu_accent, Some(cpu_frac), &cpu_h);
    draw_metric_card(&mut buf, rx, top_y, mem_accent, Some(mem_frac), &mem_h);
    draw_metric_card(&mut buf, lx, bot_y, gpu_accent, Some(gpu_frac), &gpu_h);
    draw_metric_card(&mut buf, rx, bot_y, net_accent, None, &net_h);

    // Bottom live status capsule bar
    let sy = bot_y + card_h + gap;
    buf.draw_card(px(pad), px(sy), px(width_dip - pad * 2), px(status_h), px(12), &tokens);
    let dot_col = if active { tokens.success } else { tokens.warning };
    buf.circle(px(pad + 15), px(sy + status_h / 2), px(4).max(3.0), dot_col, 1.0);

    ui_kit::present_buffer(dc, 0, 0, &buf, |_| {});
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => {
                let watch = crate::SessionWatch::listen(hwnd);
                with(|panel| panel.session = watch);
                0
            }
            Err(_) => -1,
        },
        _ if crate::session_message(message, wp) => {
            if let Some(paused) = with(|panel| panel.session.update(message, wp, lp)).flatten() {
                set_sampling(hwnd, !paused && IsIconic(hwnd) == 0 && IsWindowVisible(hwnd) != 0);
            }
            isize::from(message == WM_POWERBROADCAST)
        }
        WM_SHOWWINDOW => {
            let visible = wp != 0 && IsIconic(hwnd) == 0;
            set_sampling(hwnd, visible);
            0
        }
        WM_SIZE => {
            layout(hwnd);
            let visible = wp != SIZE_MINIMIZED as usize && IsWindowVisible(hwnd) != 0;
            set_sampling(hwnd, visible);
            0
        }
        WM_TIMER if wp == SAMPLE_TIMER_ID => {
            refresh(hwnd);
            0
        }
        SNAPSHOT_READY => {
            if with(|panel| {
                let Some(feed) = &panel.feed else { return false };
                panel.snapshot = feed.latest();
                panel.status = if panel.snapshot.is_some() {
                    live_status_text(panel.theme.language(), &panel.policy)
                } else {
                    tr(
                        panel.theme.language(),
                        "性能采样不可用",
                        "效能取樣不可用",
                        "Performance sampling unavailable",
                    )
                    .to_owned()
                };
                true
            }) == Some(true) {
                update_text(hwnd);
            }
            0
        }
        crate::SNAPSHOT_INFO => with(|panel| {
            crate::snapshot_info(panel.snapshot, wp)
        }).unwrap_or(0),
        WM_DPICHANGED => {
            if lp != 0 {
                let suggested = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    0,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            rebuild_font(hwnd);
            layout(hwnd);
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            apply_preferences(hwnd);
            0
        }
        m if m != 0 && m == preferences_changed_message() => {
            apply_preferences(hwnd);
            0
        }
        WM_GETMINMAXINFO => {
            if lp != 0 {
                let info = &mut *(lp as *mut MINMAXINFO);
                info.ptMinTrackSize.x = scale(hwnd, 680);
                info.ptMinTrackSize.y = scale(hwnd, 410);
            }
            0
        }
        WM_CTLCOLORSTATIC => with(|panel| {
            let id = GetDlgCtrlID(lp);
            let muted = [
                ID_CPU_STATUS,
                ID_MEMORY_STATUS,
                ID_GPU_STATUS,
                ID_NETWORK_STATUS,
                ID_PANEL_STATUS,
            ]
            .contains(&id);
            panel.theme.ctl_color_card(wp as isize, muted)
        })
        .unwrap_or_else(|| {
                SetTextColor(wp as HDC, GetSysColor(COLOR_WINDOWTEXT));
                SetBkMode(wp as HDC, TRANSPARENT as i32);
                GetSysColorBrush(COLOR_WINDOW) as LRESULT
            },
        ),
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            if dc != 0 {
                paint_dashboard(hwnd, dc);
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_CLOSE => {
            stop_sampling(hwnd);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            with(|panel| std::mem::take(&mut panel.session));
            stop_sampling(hwnd);
            let post_quit = with(|panel| panel.post_quit_on_destroy).unwrap_or(false);
            if post_quit {
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            STATE.with(|state| {
                if let Ok(mut slot) = state.try_borrow_mut() {
                    slot.take();
                }
            });
            DefWindowProcW(hwnd, message, wp, lp)
        }
        _ => DefWindowProcW(hwnd, message, wp, lp),
    }
}

fn register_class() -> Result<(), String> {
    let class_name = wide(WINDOW_CLASS);
    let instance = unsafe { GetModuleHandleW(null()) };
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: unsafe { LoadIconW(0, IDI_APPLICATION) },
        hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        hbrBackground: unsafe { GetSysColorBrush(COLOR_WINDOW) },
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        let error = unsafe { GetLastError() };
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "RegisterClassW failed for performance panel: {error}"
            ));
        }
    }
    Ok(())
}

fn scale_from_dpi(dip: i32) -> i32 {
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    scale_dip(dip, dpi, interface_scale())
}

fn create_window(post_quit_on_destroy: bool) -> Result<HWND, String> {
    create_window_with_hub(post_quit_on_destroy, shared_system_sampler())
}

fn create_window_with_hub(
    post_quit_on_destroy: bool,
    hub: SharedSampler<WindowsSampler>,
) -> Result<HWND, String> {
    register_class()?;
    let panel = Panel::new(post_quit_on_destroy, hub);
    let title = wide(window_title(panel.theme.language()));
    STATE.with(|state| *state.borrow_mut() = Some(panel));
    let class = wide(WINDOW_CLASS);
    let instance = unsafe { GetModuleHandleW(null()) };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            scale_from_dpi(780),
            scale_from_dpi(470),
            0,
            0,
            instance,
            null(),
        )
    };
    if hwnd == 0 {
        STATE.with(|state| {
            state.borrow_mut().take();
        });
        return Err(format!(
            "CreateWindowExW failed for performance panel: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(hwnd)
}

fn set_dpi_awareness() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn run(profile: Option<&str>) -> Result<(), String> {
    set_dpi_awareness();
    let hwnd = create_window(true)?;
    with(|panel| panel.profile = profile.map(str::to_owned));
    unsafe {
        // The panel is useful immediately but does not request foreground focus.
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                DestroyWindow(hwnd);
                return Err(format!(
                    "performance panel message loop failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

fn check_text(hwnd: HWND, id: i32, expected: &str) -> Result<String, String> {
    let control = unsafe { GetDlgItem(hwnd, id) };
    if control == 0 {
        return Err(format!("hidden self-check missing control {id}"));
    }
    let mut text = [0u16; 256];
    let length = unsafe { GetWindowTextW(control, text.as_mut_ptr(), text.len() as i32) };
    let actual = String::from_utf16_lossy(&text[..length.max(0) as usize]);
    if !actual.contains(expected) {
        return Err(format!(
            "hidden self-check control {id} did not show expected status"
        ));
    }
    Ok(actual)
}

fn check_closed(hwnd: HWND, context: &str) -> Result<(), String> {
    if unsafe { IsWindow(hwnd) } != 0 {
        return Err(format!(
            "hidden self-check {context}: HWND was not destroyed"
        ));
    }
    // WM_NCDESTROY releases the state once all child controls are destroyed.
    // Absence means successful teardown, rather than an unknown/still-running timer.
    if STATE.with(|state| state.borrow().is_some()) {
        return Err(format!(
            "hidden self-check {context}: panel state was not released"
        ));
    }
    Ok(())
}

pub fn self_check() -> Result<(), String> {
    set_dpi_awareness();
    let before_foreground = unsafe { GetForegroundWindow() };
    // A dedicated hub keeps this contract independent of other live consumers.
    let hub = SharedSampler::new(WindowsSampler::default(), std::time::Duration::from_secs(1));
    let hwnd = create_window_with_hub(false, hub.clone())?;
    let result: Result<(), String> = (|| {
        let require = |ok: bool, why: &str| if ok { Ok(()) } else { Err(why.to_owned()) };
        require(
            unsafe { IsWindowVisible(hwnd) } == 0,
            "self-check HWND became visible",
        )?;
        require(
            with(|p| p.timer_active) == Some(false),
            "hidden window owns a timer",
        )?;
        for id in [
            ID_CPU_VALUE,
            ID_MEMORY_VALUE,
            ID_CPU_STATUS,
            ID_MEMORY_STATUS,
            ID_GPU_VALUE,
            ID_DOWNLOAD_VALUE,
            ID_UPLOAD_VALUE,
            ID_GPU_STATUS,
            ID_NETWORK_STATUS,
            ID_PANEL_STATUS,
        ] {
            require(
                unsafe { GetDlgItem(hwnd, id) } != 0,
                "missing performance control",
            )?;
        }
        unsafe { SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0) };
        require(hub.stats().sample_count == 0, "inactive window sampled")?;
        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        require(
            with(|p| (p.timer_active, p.sampler.is_active())) == Some((true, true)),
            "resume failed to arm native timer",
        )?;
        let baseline = with(|p| p.sampler.metrics()).ok_or("missing panel state")?;
        require(
            baseline.cpu_percent.is_none() && baseline.network.is_none(),
            "first read was not a fresh baseline",
        )?;
        require(
            hub.stats().sample_count == 1,
            "resume did not make one real source read",
        )?;
        check_text(hwnd, ID_GPU_STATUS, &baseline.gpu_status.text())?;
        check_text(hwnd, ID_NETWORK_STATUS, &baseline.network_status.text())?;
        check_text(hwnd, ID_GPU_VALUE, "GPU")?;
        check_text(hwnd, ID_DOWNLOAD_VALUE, "下载")?;
        check_text(hwnd, ID_UPLOAD_VALUE, "上传")?;

        let mut mirror = hub.subscribe();
        mirror.set_active(true);
        require(
            mirror.tick() == Some(baseline),
            "mirror did not share the cached real snapshot",
        )?;
        require(
            hub.stats().sample_count == 1 && hub.stats().active_consumers == 2,
            "mirroring multiplied source reads",
        )?;
        unsafe {
            SendMessageW(hwnd, WM_SHOWWINDOW, 0, 0);
            SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0);
        }
        require(
            with(|p| (p.timer_active, p.sampler.is_active())) == Some((false, false)),
            "hide did not stop timer and subscription",
        )?;
        require(
            hub.stats().sample_count == 1 && hub.stats().active_consumers == 1,
            "hidden consumer kept sampling",
        )?;
        mirror.set_active(false);
        require(
            hub.stats().backend_resources == 0 && hub.stats().active_consumers == 0,
            "last hidden consumer retained a PDH query",
        )?;
        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        let resumed = with(|p| p.sampler.metrics()).ok_or("missing resumed state")?;
        require(
            hub.stats().sample_count == 2
                && resumed.cpu_percent.is_none()
                && resumed.network.is_none(),
            "resume did not reset rate baselines",
        )?;
        unsafe {
            SendMessageW(hwnd, WM_SIZE, SIZE_MINIMIZED as usize, 0);
            SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0);
        }
        require(
            with(|p| (p.timer_active, p.sampler.is_active())) == Some((false, false)),
            "minimize did not deactivate",
        )?;
        require(
            hub.stats().sample_count == 2 && hub.stats().backend_resources == 0,
            "minimized panel sampled or retained resources",
        )?;
        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        let restored = with(|p| p.sampler.metrics()).ok_or("missing restored state")?;
        require(
            hub.stats().sample_count == 3
                && restored.cpu_percent.is_none()
                && restored.network.is_none(),
            "restore reused a stale baseline",
        )?;

        // Injected errors verify presentation contracts only. These are not
        // device observations; the baseline above always came from Windows.
        let error = MetricStatus::Error {
            api: "PdhCollectQueryData",
            code: 0xC0000BB8,
        };
        render_metrics(
            hwnd,
            Metrics {
                gpu_status: error,
                network_status: MetricStatus::Unavailable,
                ..Metrics::default()
            },
            "contract fixture",
            Language::SimplifiedChinese,
        );
        check_text(hwnd, ID_GPU_VALUE, "不可用")?;
        check_text(hwnd, ID_GPU_STATUS, "PdhCollectQueryData 错误 0xC0000BB8")?;
        check_text(hwnd, ID_DOWNLOAD_VALUE, "不可用")?;
        check_text(hwnd, ID_NETWORK_STATUS, "无有效设备计数器")?;
        update_text(hwnd);
        unsafe {
            SendMessageW(hwnd, WM_SHOWWINDOW, 0, 0);
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        check_closed(hwnd, "hide then close")?;
        require(
            hub.stats().active_consumers == 0 && hub.stats().backend_resources == 0,
            "close leaked a shared lease/query",
        )?;
        require(
            unsafe { GetForegroundWindow() } == before_foreground,
            "self-check changed foreground",
        )?;
        Ok(())
    })();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    result?;

    let hwnd = create_window_with_hub(false, hub.clone())?;
    let result = (|| {
        unsafe {
            SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0);
        }
        if with(|p| (p.timer_active, p.sampler.is_active())) != Some((true, true)) {
            return Err("active-close setup failed".to_owned());
        }
        unsafe {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        check_closed(hwnd, "close while active")?;
        if hub.stats().active_consumers != 0 || hub.stats().backend_resources != 0 {
            return Err("active close retained shared sampling resources".to_owned());
        }
        if unsafe { GetForegroundWindow() } != before_foreground {
            return Err("active close changed foreground".to_owned());
        }
        Ok(())
    })();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct HiddenWindow(HWND);

    impl Drop for HiddenWindow {
        fn drop(&mut self) {
            if unsafe { IsWindow(self.0) } != 0 {
                unsafe { DestroyWindow(self.0) };
            }
        }
    }

    #[test]
    fn stop_kills_os_timer_even_when_model_is_already_inactive() {
        let window = HiddenWindow(create_window(false).expect("create hidden native window"));
        let hwnd = window.0;
        assert_eq!(with(|panel| panel.sampler.is_active()), Some(false));

        // Simulate a repeated teardown whose model already became inactive.
        // The OS resource must be stopped independently of that transition.
        assert_ne!(
            unsafe { SetTimer(hwnd, SAMPLE_TIMER_ID, SAMPLE_INTERVAL_MS, None) },
            0
        );
        with(|panel| panel.timer_active = true);
        set_sampling(hwnd, false);
        assert_eq!(
            with(|panel| (panel.timer_active, panel.sampler.is_active())),
            Some((false, false))
        );
        assert_eq!(unsafe { KillTimer(hwnd, SAMPLE_TIMER_ID) }, 0);

        set_sampling(hwnd, false);
        unsafe { SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0) };
        assert_eq!(with(|panel| panel.sampler.sample_count()), Some(0));
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        check_closed(hwnd, "repeated stop then close").unwrap();
    }

    #[test]
    fn locked_session_ignores_show_and_timer_messages_until_unlocked() {
        let hub = SharedSampler::new(WindowsSampler::default(), Duration::from_secs(1));
        let window = HiddenWindow(create_window_with_hub(false, hub.clone()).unwrap());
        let hwnd = window.0;
        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        assert_eq!(hub.stats().active_consumers, 1);
        let before = hub.stats().sample_count;
        unsafe {
            SendMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize, 0);
            SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0);
            SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0);
        }
        assert_eq!(hub.stats().active_consumers, 0);
        assert_eq!(hub.stats().sample_count, before);
        assert_eq!(hub.stats().backend_resources, 0);
        assert_eq!(unsafe { KillTimer(hwnd, SAMPLE_TIMER_ID) }, 0);
        unsafe { SendMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize, 0) };
        assert_eq!(hub.stats().active_consumers, 0);
        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        assert_eq!(hub.stats().active_consumers, 1);
        assert_eq!(hub.stats().sample_count, before + 1);
        assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
    }

    #[test]
    fn hidden_native_lifecycle_can_reopen_without_posting_quit() {
        for _ in 0..2 {
            self_check().expect("hidden native lifecycle and OS sample check");
            assert!(STATE.with(|state| state.borrow().is_none()));
            let mut message: MSG = unsafe { zeroed() };
            assert_eq!(
                unsafe { PeekMessageW(&mut message, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) },
                0,
                "self-check must leave the host's message loop running"
            );
        }
    }

    #[test]
    fn formatting_keeps_unavailable_memory_explicit_and_bounds_values() {
        assert_eq!(memory_text(None), "不可用");
        assert_eq!(
            memory_text(Some(MemoryReading {
                used_bytes: 9,
                total_bytes: 8
            })),
            "不可用"
        );
        assert_eq!(
            memory_text(Some(MemoryReading {
                used_bytes: 0,
                total_bytes: 0
            })),
            "不可用"
        );
        assert!(memory_text(Some(MemoryReading {
            used_bytes: 1024,
            total_bytes: 2048
        }))
        .contains(" / "));
    }

    #[test]
    fn formatting_distinguishes_unavailable_warmup_and_measured_idle() {
        assert_eq!(
            rate_text("下载", None, MetricStatus::Unavailable),
            "下载 · 不可用"
        );
        assert_eq!(
            rate_text("下载", None, MetricStatus::WarmingUp),
            "下载 · 采样中"
        );
        assert_eq!(
            rate_text("下载", Some(0.0), MetricStatus::Available),
            "下载 · 0.0 B/s"
        );
        assert_eq!(
            rate_text("上传", Some(2048.0), MetricStatus::Available),
            "上传 · 2.0 KiB/s"
        );
        assert_eq!(
            rate_text("上传", Some(2.0 * 1024.0 * 1024.0), MetricStatus::Available),
            "上传 · 2.0 MiB/s"
        );
        assert_eq!(
            percent_text("GPU", None, MetricStatus::Unavailable),
            "GPU · 不可用"
        );
        assert_eq!(
            percent_text("GPU", Some(0.0), MetricStatus::Available),
            "GPU · 0%"
        );
        assert_eq!(
            percent_text("GPU", Some(f64::NAN), MetricStatus::Available),
            "GPU · 不可用"
        );
    }

    #[test]
    fn wm_dpichanged_without_suggested_rect_still_rebuilds_font() {
        let window = HiddenWindow(create_window(false).expect("create hidden native window"));
        let hwnd = window.0;
        let old_font = with(|p| p.font).unwrap_or(0);
        assert_ne!(old_font, 0);

        unsafe {
            SendMessageW(hwnd, WM_DPICHANGED, (144 << 16) | 144, 0);
        }
        let new_font = with(|p| p.font).unwrap_or(0);
        assert_ne!(
            new_font, old_font,
            "WM_DPICHANGED with lp == 0 must still rebuild the HFONT"
        );
        let child_font = unsafe { SendMessageW(GetDlgItem(hwnd, ID_CPU_VALUE), WM_GETFONT, 0, 0) };
        assert_eq!(
            child_font, new_font,
            "child controls must receive WM_SETFONT with the rebuilt font"
        );
    }

    #[test]
    fn destroy_keeps_font_alive_until_wm_ncdestroy_after_children_destroyed() {
        use std::cell::Cell;
        use windows_sys::Win32::Graphics::Gdi::{GetObjectW, LOGFONTW};

        thread_local! {
            static ORIG_PROC: Cell<isize> = const { Cell::new(0) };
            static STATE_ALIVE_ON_CHILD_DESTROY: Cell<bool> = const { Cell::new(false) };
            static FONT_VALID_ON_CHILD_DESTROY: Cell<bool> = const { Cell::new(false) };
        }

        unsafe extern "system" fn probe(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
        ) -> LRESULT {
            if msg == WM_DESTROY {
                let font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
                let mut lf: LOGFONTW = zeroed();
                let bytes = GetObjectW(
                    font,
                    std::mem::size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                );
                FONT_VALID_ON_CHILD_DESTROY.with(|slot| slot.set(bytes > 0));
                STATE_ALIVE_ON_CHILD_DESTROY
                    .with(|slot| slot.set(STATE.with(|s| s.borrow().is_some())));
            }
            let orig = ORIG_PROC.with(Cell::get);
            if orig != 0 {
                let proc_fn: WNDPROC = Some(std::mem::transmute(orig));
                CallWindowProcW(proc_fn, hwnd, msg, wp, lp)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }

        let hwnd = create_window(false).expect("create hidden native window");
        let font = with(|p| p.font).unwrap_or(0);
        assert_ne!(font, 0);

        unsafe {
            let child = GetDlgItem(hwnd, ID_CPU_VALUE);
            assert_ne!(child, 0);
            STATE_ALIVE_ON_CHILD_DESTROY.with(|slot| slot.set(false));
            FONT_VALID_ON_CHILD_DESTROY.with(|slot| slot.set(false));
            let orig = SetWindowLongPtrW(child, GWLP_WNDPROC, probe as *const () as isize);
            ORIG_PROC.with(|slot| slot.set(orig));
            DestroyWindow(hwnd);
        }

        assert!(
            STATE_ALIVE_ON_CHILD_DESTROY.with(Cell::get)
                && FONT_VALID_ON_CHILD_DESTROY.with(Cell::get),
            "performance panel dropped state / deleted HFONT before child WM_DESTROY"
        );
        assert!(
            STATE.with(|s| s.borrow().is_none()),
            "performance panel state must be released after DestroyWindow"
        );
        let mut lf: LOGFONTW = unsafe { zeroed() };
        assert_eq!(
            unsafe {
                GetObjectW(
                    font,
                    std::mem::size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            },
            0,
            "performance panel HFONT must be deleted once WM_NCDESTROY completes"
        );
    }
}
