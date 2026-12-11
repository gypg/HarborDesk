//! Native, single-threaded Win32 panel. No polling timer exists while hidden.

use crate::{sampler::WindowsSampler, MemoryReading, Sampler, SamplerState};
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
pub const SAMPLE_TIMER_ID: usize = 1;
pub const SAMPLE_INTERVAL_MS: u32 = 1000;

struct Panel {
    sampler: SamplerState<WindowsSampler>,
    status: &'static str,
    timer_active: bool,
    post_quit_on_destroy: bool,
}

impl Panel {
    fn new(post_quit_on_destroy: bool) -> Self {
        Self {
            sampler: SamplerState::new(WindowsSampler),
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
    let width_dip = ((client.right - client.left) * 96 / scale(hwnd, 96)).max(360);
    let column = (width_dip - 80) / 2;
    place(hwnd, ID_CPU_VALUE, 32, 66, column, 58);
    place(hwnd, ID_MEMORY_VALUE, width_dip / 2 + 8, 66, column, 58);
    place(hwnd, ID_CPU_STATUS, 34, 132, column, 28);
    place(hwnd, ID_MEMORY_STATUS, width_dip / 2 + 10, 132, column, 28);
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
    let cpu = match metrics.cpu_percent {
        Some(value) if value.is_finite() => format!("{:.0}%", value.clamp(0.0, 100.0)),
        Some(_) => "不可用".to_owned(),
        None if metrics.cpu_available => "采样中".to_owned(),
        None => "不可用".to_owned(),
    };
    let cpu_detail = if metrics.cpu_available {
        "CPU 使用率 · 全系统差分 · 1 秒"
    } else {
        "CPU 计数器暂不可用"
    };
    let memory_detail = if metrics.memory.is_some() {
        "物理内存 · 已用 / 总量"
    } else {
        "物理内存计数暂不可用"
    };
    for (id, text) in [
        (ID_CPU_VALUE, cpu),
        (ID_MEMORY_VALUE, memory_text(metrics.memory)),
        (ID_CPU_STATUS, cpu_detail.to_owned()),
        (ID_MEMORY_STATUS, format!("{memory_detail} · {status}")),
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
    with(|panel| panel.status = "正在建立 CPU 基线");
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
                info.ptMinTrackSize.x = scale(hwnd, 380);
                info.ptMinTrackSize.y = scale(hwnd, 220);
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
    register_class()?;
    STATE.with(|state| *state.borrow_mut() = Some(Panel::new(post_quit_on_destroy)));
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
            scale_from_dpi(520),
            scale_from_dpi(270),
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
    let hwnd = create_window(false)?;
    let result = (|| {
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("hidden self-check window unexpectedly visible".to_owned());
        }
        if with(|panel| panel.timer_active).unwrap_or(false) {
            return Err("hidden self-check created a sampling timer".to_owned());
        }
        for id in [
            ID_CPU_VALUE,
            ID_MEMORY_VALUE,
            ID_CPU_STATUS,
            ID_MEMORY_STATUS,
        ] {
            if unsafe { GetDlgItem(hwnd, id) } == 0 {
                return Err(format!("hidden self-check missing native control {id}"));
            }
        }

        // One explicit read validates the source without starting a periodic
        // hidden-window timer; failed APIs are represented as “不可用”.
        let raw = WindowsSampler.sample();
        let cpu_value = if raw.cpu.is_some() {
            "采样中"
        } else {
            "不可用"
        };
        let memory_value = memory_text(raw.memory);
        for (id, text) in [
            (ID_CPU_VALUE, cpu_value.to_owned()),
            (ID_MEMORY_VALUE, memory_value),
            (
                ID_CPU_STATUS,
                if raw.cpu.is_some() {
                    "CPU 使用率 · 全系统差分 · 1 秒".to_owned()
                } else {
                    "CPU 计数器暂不可用".to_owned()
                },
            ),
            (
                ID_MEMORY_STATUS,
                if raw.memory.is_some() {
                    "物理内存 · 已用 / 总量".to_owned()
                } else {
                    "物理内存计数暂不可用".to_owned()
                },
            ),
        ] {
            let text = wide(&text);
            unsafe { SetWindowTextW(GetDlgItem(hwnd, id), text.as_ptr()) };
        }
        check_text(hwnd, ID_CPU_VALUE, cpu_value)?;
        check_text(
            hwnd,
            ID_MEMORY_VALUE,
            if raw.memory.is_some() {
                " / "
            } else {
                "不可用"
            },
        )?;

        // Exercise the native visibility transitions through SendMessageW.
        // This arms and kills the real HWND timer
        // while the HWND remains hidden, so the check never takes focus.
        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        let (active_samples, timer_active, active) = with(|panel| {
            (
                panel.sampler.sample_count(),
                panel.timer_active,
                panel.sampler.is_active(),
            )
        })
        .ok_or_else(|| "hidden self-check lost panel state on resume".to_owned())?;
        if !active || !timer_active || active_samples != 1 {
            return Err("hidden self-check failed to start active sampling".to_owned());
        }

        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 0, 0) };
        let (paused_samples, timer_active, active) = with(|panel| {
            (
                panel.sampler.sample_count(),
                panel.timer_active,
                panel.sampler.is_active(),
            )
        })
        .ok_or_else(|| "hidden self-check lost panel state on hide".to_owned())?;
        if paused_samples != active_samples || timer_active || active {
            return Err("hidden self-check did not stop sampling when hidden".to_owned());
        }
        unsafe { SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0) };
        if with(|panel| panel.sampler.sample_count()) != Some(paused_samples) {
            return Err("hidden self-check sampled after hide".to_owned());
        }

        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        let resumed = with(|panel| {
            (
                panel.sampler.sample_count(),
                panel.timer_active,
                panel.sampler.is_active(),
                panel.sampler.metrics().cpu_percent,
            )
        })
        .ok_or_else(|| "hidden self-check lost panel state on resume".to_owned())?;
        if resumed.0 != paused_samples + 1 || !resumed.1 || !resumed.2 || resumed.3.is_some() {
            return Err("hidden self-check did not establish a fresh CPU baseline".to_owned());
        }
        unsafe { SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0) };
        if with(|panel| panel.sampler.sample_count()) != Some(resumed.0 + 1) {
            return Err("hidden self-check active timer did not sample".to_owned());
        }

        unsafe { SendMessageW(hwnd, WM_SIZE, SIZE_MINIMIZED as usize, 0) };
        let minimized = with(|panel| {
            (
                panel.sampler.sample_count(),
                panel.timer_active,
                panel.sampler.is_active(),
            )
        })
        .ok_or_else(|| "hidden self-check lost panel state after minimize".to_owned())?;
        unsafe { SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0) };
        if minimized.1
            || minimized.2
            || with(|panel| panel.sampler.sample_count()) != Some(minimized.0)
        {
            return Err("hidden self-check sampled after minimize".to_owned());
        }

        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        let restored = with(|panel| {
            (
                panel.sampler.sample_count(),
                panel.timer_active,
                panel.sampler.is_active(),
                panel.sampler.metrics().cpu_percent,
            )
        })
        .ok_or_else(|| "hidden self-check lost panel state after restore".to_owned())?;
        if restored.0 != minimized.0 + 1 || !restored.1 || !restored.2 || restored.3.is_some() {
            return Err("hidden self-check did not rebaseline after minimize".to_owned());
        }

        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 0, 0) };
        let final_state = with(|panel| {
            (
                panel.sampler.sample_count(),
                panel.timer_active,
                panel.sampler.is_active(),
            )
        })
        .ok_or_else(|| "hidden self-check lost panel state after pause".to_owned())?;
        unsafe { SendMessageW(hwnd, WM_TIMER, SAMPLE_TIMER_ID, 0) };
        if final_state.1
            || final_state.2
            || with(|panel| panel.sampler.sample_count()) != Some(final_state.0)
        {
            return Err("hidden self-check failed final timer shutdown".to_owned());
        }

        if unsafe { IsWindowVisible(hwnd) } != 0 || with(|panel| panel.timer_active).unwrap_or(true)
        {
            return Err("hidden self-check activated or scheduled the panel".to_owned());
        }
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        check_closed(hwnd, "close after hide")?;
        if unsafe { GetForegroundWindow() } != before_foreground {
            return Err("hidden self-check changed the foreground window".to_owned());
        }
        Ok(())
    })();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    result?;

    // Closing straight from an active timer is a separate teardown path from
    // hide-then-close. Both must clean up without posting WM_QUIT into the
    // host's message loop when invoked as a self-check.
    let hwnd = create_window(false)?;
    let result = (|| {
        unsafe { SendMessageW(hwnd, WM_SHOWWINDOW, 1, 0) };
        if with(|panel| (panel.timer_active, panel.sampler.is_active())) != Some((true, true)) {
            return Err("hidden self-check did not start the timer before close".to_owned());
        }
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("hidden self-check window unexpectedly visible before close".to_owned());
        }
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        check_closed(hwnd, "close while active")?;
        if unsafe { GetForegroundWindow() } != before_foreground {
            return Err("hidden self-check changed the foreground window on close".to_owned());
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
}
