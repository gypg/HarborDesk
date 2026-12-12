//! Native, single-threaded Win32 panel. No polling timer exists while hidden.

use crate::{
    shared_system_sampler, MemoryReading, MetricStatus, Metrics, SamplingSubscription,
    SharedSampler, WindowsSampler,
};
use std::{cell::RefCell, mem::zeroed, ptr::null};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        BeginPaint, EndPaint, FillRect, GetStockObject, GetSysColor, GetSysColorBrush,
        InvalidateRect, SetBkMode, SetTextColor, UpdateWindow, COLOR_WINDOW, COLOR_WINDOWTEXT,
        DEFAULT_GUI_FONT, HDC, PAINTSTRUCT, TRANSPARENT,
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
pub const SAMPLE_INTERVAL_MS: u32 = 1000;

struct Panel {
    sampler: SamplingSubscription<WindowsSampler>,
    status: &'static str,
    timer_active: bool,
    post_quit_on_destroy: bool,
}

impl Panel {
    fn new(post_quit_on_destroy: bool, hub: SharedSampler<WindowsSampler>) -> Self {
        Self {
            sampler: hub.subscribe(),
            status: "等待面板显示",
            timer_active: false,
            post_quit_on_destroy,
        }
    }
}

thread_local! { static STATE: RefCell<Option<Panel>> = const { RefCell::new(None) }; }

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn with<T>(f: impl FnOnce(&mut Panel) -> T) -> Option<T> {
    STATE.with(|state| state.borrow_mut().as_mut().map(f))
}

fn scale(hwnd: HWND, dip: i32) -> i32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let dpi = if dpi == 0 { 96 } else { dpi };
    ((i64::from(dip) * i64::from(dpi) + 48) / 96) as i32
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
    let column = (width_dip - 80) / 2;
    let right = width_dip / 2 + 8;
    place(hwnd, ID_CPU_VALUE, 32, 30, column, 32);
    place(hwnd, ID_MEMORY_VALUE, right, 30, column, 32);
    place(hwnd, ID_CPU_STATUS, 32, 66, column, 60);
    place(hwnd, ID_MEMORY_STATUS, right, 66, column, 60);
    place(hwnd, ID_GPU_VALUE, 32, 152, column, 32);
    place(hwnd, ID_GPU_STATUS, 32, 196, column, 84);
    place(hwnd, ID_DOWNLOAD_VALUE, right, 152, column, 32);
    place(hwnd, ID_UPLOAD_VALUE, right, 192, column, 32);
    place(hwnd, ID_NETWORK_STATUS, right, 232, column, 64);
    place(hwnd, ID_PANEL_STATUS, 32, 310, width_dip - 64, 36);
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
        Some(value) if value.total_bytes > 0 && value.used_bytes <= value.total_bytes => format!(
            "{:.1} / {:.1} GB",
            value.used_bytes as f64 / GIB,
            value.total_bytes as f64 / GIB
        ),
        _ => "不可用".to_owned(),
    }
}

fn update_text(hwnd: HWND) {
    let (metrics, status) =
        with(|panel| (panel.sampler.metrics(), panel.status)).unwrap_or_default();
    render_metrics(hwnd, metrics, status);
}

fn render_metrics(hwnd: HWND, metrics: Metrics, status: &str) {
    for (id, text) in [
        (
            ID_CPU_VALUE,
            percent_text("CPU", metrics.cpu_percent, metrics.cpu_status),
        ),
        (ID_MEMORY_VALUE, memory_text(metrics.memory)),
        (
            ID_CPU_STATUS,
            format!("CPU 使用率 · 全系统差分\r\n{}", metrics.cpu_status.text()),
        ),
        (
            ID_MEMORY_STATUS,
            format!("物理内存 · 已用 / 总量\r\n{}", metrics.memory_status.text()),
        ),
        (
            ID_GPU_VALUE,
            percent_text("GPU", metrics.gpu_percent, metrics.gpu_status),
        ),
        (
            ID_GPU_STATUS,
            format!("GPU · 最忙物理引擎\r\n{}", metrics.gpu_status.text()),
        ),
        (
            ID_DOWNLOAD_VALUE,
            rate_text(
                "下载",
                metrics.network.map(|n| n.download_bytes_per_sec),
                metrics.network_status,
            ),
        ),
        (
            ID_UPLOAD_VALUE,
            rate_text(
                "上传",
                metrics.network.map(|n| n.upload_bytes_per_sec),
                metrics.network_status,
            ),
        ),
        (
            ID_NETWORK_STATUS,
            format!(
                "物理网络接口 · {}\r\n{}",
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
    let sampled = with(|panel| {
        if !panel.sampler.is_active() {
            return false;
        }
        panel.sampler.tick().is_some()
    })
    .unwrap_or(false);
    if sampled {
        with(|panel| panel.status = "实时 · 1 秒采样");
        update_text(hwnd);
    }
}

/// Timer teardown must remain effective after the model is already inactive:
/// hide, minimize, close and destroy may all request it during one lifetime.
fn stop_sampling(hwnd: HWND) {
    unsafe { KillTimer(hwnd, SAMPLE_TIMER_ID) };
    with(|panel| {
        panel.sampler.set_active(false);
        panel.timer_active = false;
        panel.status = "已隐藏或最小化 · 采样暂停";
    });
}

fn set_sampling(hwnd: HWND, active: bool) {
    if !active {
        stop_sampling(hwnd);
        update_text(hwnd);
        return;
    }
    let changed = with(|panel| panel.sampler.set_active(true)).unwrap_or(false);
    if !changed {
        return;
    }
    with(|panel| panel.status = "正在建立 CPU / GPU / 网络基线");
    let timer = unsafe { SetTimer(hwnd, SAMPLE_TIMER_ID, SAMPLE_INTERVAL_MS, None) };
    with(|panel| panel.timer_active = timer != 0);
    if timer == 0 {
        stop_sampling(hwnd);
        with(|panel| panel.status = "定时器不可用 · 未采样");
        update_text(hwnd);
        return;
    }
    // The first sample gets memory immediately and establishes CPU baseline.
    refresh(hwnd);
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => 0,
            Err(_) => -1,
        },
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
                layout(hwnd);
            }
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
        WM_CTLCOLORSTATIC => {
            SetTextColor(wp as HDC, GetSysColor(COLOR_WINDOWTEXT));
            SetBkMode(wp as HDC, TRANSPARENT as i32);
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            if dc != 0 {
                let mut rect: RECT = zeroed();
                GetClientRect(hwnd, &mut rect);
                FillRect(dc, &rect, GetSysColorBrush(COLOR_WINDOW));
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
            stop_sampling(hwnd);
            let post_quit = with(|panel| panel.post_quit_on_destroy).unwrap_or(false);
            STATE.with(|state| {
                state.borrow_mut().take();
            });
            if post_quit {
                PostQuitMessage(0);
            }
            0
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
    let dpi = unsafe { GetDpiForSystem() };
    let dpi = if dpi == 0 { 96 } else { dpi };
    ((i64::from(dip) * i64::from(dpi) + 48) / 96) as i32
}

fn create_window(post_quit_on_destroy: bool) -> Result<HWND, String> {
    create_window_with_hub(post_quit_on_destroy, shared_system_sampler())
}

fn create_window_with_hub(
    post_quit_on_destroy: bool,
    hub: SharedSampler<WindowsSampler>,
) -> Result<HWND, String> {
    register_class()?;
    STATE.with(|state| *state.borrow_mut() = Some(Panel::new(post_quit_on_destroy, hub)));
    let class = wide(WINDOW_CLASS);
    let title = wide(WINDOW_TITLE);
    let instance = unsafe { GetModuleHandleW(null()) };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            scale_from_dpi(740),
            scale_from_dpi(440),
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

pub fn run() -> Result<(), String> {
    set_dpi_awareness();
    let hwnd = create_window(true)?;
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
    // WM_DESTROY releases the state entirely. Absence means successful
    // teardown, rather than an unknown/still-running timer.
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
}
