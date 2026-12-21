//! Synthetic PCM + real native controls. Never instantiates Wasapi.
use super::*;
use crate::{
    synthetic::{factory, Fixture},
    CaptureError, BAND_COUNT,
};
use std::{
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    System::{
        StationsAndDesktops::*,
        Threading::{GetCurrentProcessId, GetCurrentThreadId},
    },
    UI::Input::{
        Ime::ImmDisableIME,
        KeyboardAndMouse::{SetFocus, VK_SPACE},
    },
};

fn pump() -> Result<(), String> {
    let mut msg: MSG = unsafe { zeroed() };
    while unsafe { PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) } != 0 {
        require(
            msg.message != WM_QUIT,
            "embedded hidden probe leaked WM_QUIT",
        )?;
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
fn until(window: &NativeWindow, predicate: impl Fn(&NativeState) -> bool) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        pump()?;
        if predicate(window.state()) {
            return Ok(());
        }
        require(
            Instant::now() < deadline,
            "hidden spectrum condition timed out",
        )?;
        thread::sleep(Duration::from_millis(2));
    }
}
fn text(hwnd: HWND) -> String {
    let mut value = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, value.as_mut_ptr(), value.len() as i32) };
    String::from_utf16_lossy(&value[..len.max(0) as usize])
}
fn click(window: &NativeWindow, id: i32) -> Result<(), String> {
    // Real async native message delivery, limited to our owned button.
    let button = unsafe { GetDlgItem(window.hwnd, id) };
    require(
        unsafe { PostMessageW(button, BM_CLICK, 0, 0) } != 0,
        "post owned button failed",
    )?;
    pump()
}
fn zeroed_and_released(window: &NativeWindow, f: &Fixture) -> Result<(), String> {
    require(
        !window.state().controller.has_worker(),
        "capture worker was not joined",
    )?;
    require(
        !window.state().timer,
        "spectrum timer still active after stop",
    )?;
    require(
        window.state().controller.snapshot().levels == [0.0; BAND_COUNT],
        "stopped display was not zero",
    )?;
    require(window.state().bins == [0.; VISUAL_BINS], "display bins survived teardown")?;
    require(f.live.load(SeqCst) == 0, "source survived teardown")?;
    require(
        !f.wrong_drop_thread.load(SeqCst),
        "source was released on another thread",
    )
}

fn check_controls(window: &NativeWindow) -> Result<(), String> {
    let ids = [START, PAUSE, STOP, STATUS, INFO, GATE, GRAPH, HELP, PULSE, BLOCKS, WAVES];
    let mut rects = Vec::with_capacity(ids.len());
    for id in ids {
        let child = unsafe { GetDlgItem(window.hwnd, id) };
        require(
            child != 0 && unsafe { GetParent(child) } == window.hwnd,
            &format!("missing/foreign spectrum control {id}"),
        )?;
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(child, &mut pid);
        }
        require(
            pid == unsafe { GetCurrentProcessId() },
            &format!("foreign spectrum PID for control {id}"),
        )?;
        let mut rect: RECT = unsafe { zeroed() };
        unsafe {
            GetWindowRect(child, &mut rect);
            MapWindowPoints(0, window.hwnd, (&mut rect as *mut RECT).cast(), 2);
        }
        let mut parent: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(window.hwnd, &mut parent);
        }
        require(
            rect.left >= 0
                && rect.top >= 0
                && rect.right <= parent.right
                && rect.bottom <= parent.bottom
                && rect.right > rect.left
                && rect.bottom > rect.top,
            &format!("clipped spectrum control {id}"),
        )?;
        rects.push((id, rect));
    }
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let (id_a, a) = rects[i];
            let (id_b, b) = rects[j];
            let overlaps =
                a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
            require(
                !overlaps,
                &format!("overlapping spectrum controls {id_a} and {id_b}"),
            )?;
        }
    }
    require(
        unsafe { IsWindowVisible(window.hwnd) } == 0,
        "hidden spectrum probe became visible",
    )
}

fn capture_graph_pixels(window: &NativeWindow) -> Result<Vec<u8>, String> {
    let graph = unsafe { GetDlgItem(window.hwnd, GRAPH) };
    let mut rect: RECT = unsafe { zeroed() };
    require(
        unsafe { GetClientRect(graph, &mut rect) } != 0,
        "graph client rect failed",
    )?;
    let (width, height) = (rect.right, rect.bottom);
    require(width > 0 && height > 0, "graph dimensions empty")?;
    let dc = unsafe { GetDC(graph) };
    require(dc != 0, "graph DC unavailable")?;
    let mem = unsafe { CreateCompatibleDC(dc) };
    let mut info: BITMAPINFO = unsafe { zeroed() };
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB as u32;
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, 0, 0) };
    let result = if mem != 0 && bmp != 0 && !bits.is_null() {
        let old = unsafe { SelectObject(mem, bmp) };
        let byte_len = (width as usize) * (height as usize) * 4;
        unsafe {
            std::ptr::write_bytes(bits.cast::<u8>(), 0xa5, byte_len);
            SendMessageW(graph, WM_PRINTCLIENT, mem as usize, PRF_CLIENT as isize);
            let slice = std::slice::from_raw_parts(bits.cast::<u8>(), byte_len);
            let copied = slice.to_vec();
            SelectObject(mem, old);
            Ok(copied)
        }
    } else {
        Err("graph DIB capture allocation failed".into())
    };
    if bmp != 0 {
        unsafe { DeleteObject(bmp) };
    }
    if mem != 0 {
        unsafe { DeleteDC(mem) };
    }
    unsafe { ReleaseDC(graph, dc) };
    result
}

fn native_cases() -> Result<(), String> {
    let f = Arc::new(Fixture::default());
    {
        let normal_hidden = create_window(factory(&f), false)?;
        click(&normal_hidden, START)?;
        pump()?;
        require(
            f.calls.load(SeqCst) == 0 && !normal_hidden.state().timer,
            "hidden product window accepted Start without being visible",
        )?;
    }
    pump()?;
    let window = create_window(factory(&f), true)?;
    check_controls(&window)?;
    require(
        window.state().controller.music_gate_enabled(),
        "music gate should default to enabled",
    )?;
    click(&window, GATE)?;
    require(
        !window.state().controller.music_gate_enabled()
            && text(unsafe { GetDlgItem(window.hwnd, GATE) }).contains("关"),
        "music gate button did not toggle off",
    )?;
    click(&window, GATE)?;
    require(
        window.state().controller.music_gate_enabled()
            && text(unsafe { GetDlgItem(window.hwnd, GATE) }).contains("开"),
        "music gate button did not toggle back on",
    )?;
    require(
        text(unsafe { GetDlgItem(window.hwnd, STATUS) }).contains("尚未启动"),
        "initial spectrum is not idle",
    )?;
    require(
        f.calls.load(SeqCst) == 0 && !window.state().timer,
        "construction implicitly opened audio",
    )?;
    let idle_pixels = capture_graph_pixels(&window)?;
    // Idle minimize/hide and Esc must keep Idle status instead of overwriting it.
    unsafe {
        SendMessageW(window.hwnd, WM_SIZE, SIZE_MINIMIZED as usize, 0);
        SendMessageW(window.hwnd, WM_SHOWWINDOW, 0, 0);
        SendMessageW(window.hwnd, WM_SHOWWINDOW, 1, 0);
        SendMessageW(window.hwnd, WM_SIZE, SIZE_RESTORED as usize, 0);
    }
    let mut idle_esc: MSG = unsafe { zeroed() };
    idle_esc.hwnd = window.hwnd;
    idle_esc.message = WM_KEYDOWN;
    idle_esc.wParam = VK_ESCAPE as usize;
    let _ = keyboard(window.hwnd, &idle_esc);
    require(
        window.state().controller.snapshot().status == Status::Idle,
        "idle hide/minimize/esc overwrote idle status",
    )?;
    println!("SPECTRUM_CASE initial_idle explicit_start_only=true source_opens=0");
    click(&window, START)?;
    until(&window, |s| {
        s.controller.snapshot().levels.iter().any(|v| *v > 0.1)
    })?;
    require(
        f.calls.load(SeqCst) == 1,
        "explicit start did not open exactly one source",
    )?;
    let calls = f.calls.load(SeqCst);
    click(&window, START)?; // Disabled native button must not start another.
    require(
        f.calls.load(SeqCst) == calls,
        "duplicate Start overlapped capture",
    )?;
    require(
        unsafe { IsWindowEnabled(GetDlgItem(window.hwnd, START)) } == 0,
        "Start should be disabled while active",
    )?;
    let generation = window.state().controller.snapshot().generation;
    let mut style_frames = Vec::new();
    for mode in [BLOCKS, WAVES, PULSE] {
        click(&window, mode)?;
        let panel = window.state();
        require(Some(panel.style) == graph::Style::from_button(mode), "style switch failed")?;
        for button in [PULSE, BLOCKS, WAVES] {
            let checked = unsafe { SendMessageW(GetDlgItem(window.hwnd, button), BM_GETCHECK, 0, 0) };
            require(checked == isize::from(mode == button), "style selection mismatch")?;
        }
        require(panel.bins == visual_bins(&panel.controller.snapshot().levels), "visual bins mismatch")?;
        require(panel.controller.snapshot().generation == generation && f.calls.load(SeqCst) == calls,
                "style change reopened source")?;
        style_frames.push(capture_graph_pixels(&window)?);
    }
    require(
        style_frames[0] != style_frames[1]
            && style_frames[1] != style_frames[2]
            && style_frames[0] != style_frames[2],
        "Pulse/Blocks/Waves rendered identical pixels",
    )?;
    require(
        style_frames[2] != idle_pixels,
        "active Pulse pixels matched idle silence",
    )?;
    click(&window, PAUSE)?;
    zeroed_and_released(&window, &f)?;
    require(window.state().paused && text(unsafe { GetDlgItem(window.hwnd, PAUSE) }) == "继续",
            "paused control did not update")?;
    click(&window, PAUSE)?;
    until(&window, |panel| panel.bins.iter().any(|value| *value > 0.1))?;
    require(window.state().controller.snapshot().generation != generation && f.calls.load(SeqCst) == calls + 1,
            "resume did not acquire a fresh source")?;
    println!("SPECTRUM_CASE styles=3 bands=24 bins=32 same_source=true pause_joined=true resume_fresh=true");
    click(&window, STOP)?;
    zeroed_and_released(&window, &f)?;
    println!("SPECTRUM_CASE start_stop source_joined=true levels_zero=true");

    // Local keyboard messages only, on our hidden private-desktop controls.
    // No SendInput, foreground activation or global keyboard messages.
    let start_button = unsafe { GetDlgItem(window.hwnd, START) };
    unsafe {
        SetFocus(start_button);
    }
    require(
        unsafe { GetFocus() } == start_button,
        "could not focus owned hidden Start button",
    )?;
    let mut key: MSG = unsafe { zeroed() };
    key.hwnd = start_button;
    key.message = WM_KEYDOWN;
    key.wParam = VK_RETURN as usize;
    require(
        keyboard(window.hwnd, &key),
        "Enter did not invoke focused Start",
    )?;
    until(&window, |s| {
        s.controller.snapshot().levels.iter().any(|v| *v > 0.1)
    })?;
    // Focus must migrate off Start when Start becomes disabled, and back off Stop when stopped.
    require(
        unsafe { GetFocus() } == unsafe { GetDlgItem(window.hwnd, PAUSE) },
        "focus did not migrate from disabled Start to Pause",
    )?;
    // Hotkeys 1/2/3 switch styles and P pauses/resumes.
    for (vk, expected) in [
        (0x32usize, graph::Style::Blocks),
        (0x33usize, graph::Style::Waves),
        (0x31usize, graph::Style::Pulse),
    ] {
        key.wParam = vk;
        require(keyboard(window.hwnd, &key), "style hotkey failed")?;
        require(window.state().style == expected, "style hotkey did not apply")?;
    }
    key.wParam = 0x50usize; // P -> pause
    require(keyboard(window.hwnd, &key), "P hotkey did not pause")?;
    zeroed_and_released(&window, &f)?;
    require(window.state().paused, "P hotkey did not enter paused state")?;
    require(keyboard(window.hwnd, &key), "P hotkey did not resume")?;
    until(&window, |s| {
        s.controller.snapshot().levels.iter().any(|v| *v > 0.1)
    })?;
    key.wParam = VK_ESCAPE as usize;
    require(keyboard(window.hwnd, &key), "Escape did not stop spectrum")?;
    zeroed_and_released(&window, &f)?;
    require(
        unsafe { GetFocus() } == start_button,
        "focus did not migrate back to Start after Stop",
    )?;
    unsafe {
        SetFocus(start_button);
        SendMessageW(start_button, WM_KEYDOWN, VK_SPACE as usize, 0);
        SendMessageW(start_button, WM_KEYUP, VK_SPACE as usize, 0);
    }
    until(&window, |s| {
        s.controller.snapshot().levels.iter().any(|v| *v > 0.1)
    })?;
    key.wParam = 0x54usize; // T -> stop
    require(keyboard(window.hwnd, &key), "T hotkey did not stop")?;
    zeroed_and_released(&window, &f)?;
    key.wParam = 0x53usize; // S -> start
    require(keyboard(window.hwnd, &key), "S hotkey did not start")?;
    until(&window, |s| {
        s.controller.snapshot().levels.iter().any(|v| *v > 0.1)
    })?;
    click(&window, STOP)?;
    zeroed_and_released(&window, &f)?;

    for (message, wp, reason) in [
        (WM_SHOWWINDOW, 0, StopReason::Hidden),
        (WM_SIZE, SIZE_MINIMIZED as usize, StopReason::Minimized),
    ] {
        click(&window, START)?;
        until(&window, |s| {
            s.controller.snapshot().levels.iter().any(|v| *v > 0.1)
        })?;
        unsafe {
            SendMessageW(window.hwnd, message, wp, 0);
        }
        zeroed_and_released(&window, &f)?;
        require(
            window.state().controller.snapshot().status == Status::Stopped(reason),
            "wrong pause reason",
        )?;
        let calls = f.calls.load(SeqCst);
        // Restore messages are real WndProc inputs; actual HWND remains hidden.
        unsafe {
            SendMessageW(window.hwnd, WM_SHOWWINDOW, 1, 0);
            SendMessageW(window.hwnd, WM_SIZE, SIZE_RESTORED as usize, 0);
        }
        pump()?;
        require(
            f.calls.load(SeqCst) == calls && !window.state().timer,
            "restore automatically resumed capture",
        )?;
    }
    println!("SPECTRUM_CASE hidden_minimized restore_requires_explicit_start=true");

    f.fail_open.store(true, SeqCst);
    click(&window, START)?;
    until(&window, |s| !s.controller.has_worker())?;
    require(
        window.state().controller.snapshot().status == Status::Failed(CaptureError::NoDevice),
        "no-device status missing",
    )?;
    require(
        text(unsafe { GetDlgItem(window.hwnd, STATUS) }).contains("没有可用"),
        "no-device native text missing",
    )?;
    // Minimizing after a failure preserves the error text instead of overwriting it.
    unsafe {
        SendMessageW(window.hwnd, WM_SIZE, SIZE_MINIMIZED as usize, 0);
        SendMessageW(window.hwnd, WM_SIZE, SIZE_RESTORED as usize, 0);
    }
    require(
        window.state().controller.snapshot().status == Status::Failed(CaptureError::NoDevice),
        "minimize overwrote no-device failure status",
    )?;
    zeroed_and_released(&window, &f)?;
    println!("SPECTRUM_CASE no_endpoint injected=true retry_available=true levels_zero=true");
    f.fail_open.store(false, SeqCst);
    click(&window, START)?;
    until(&window, |s| {
        s.controller.snapshot().levels.iter().any(|v| *v > 0.1)
    })?;
    f.route_lost.store(true, SeqCst);
    until(&window, |s| !s.controller.has_worker())?;
    require(
        window.state().controller.snapshot().status == Status::Failed(CaptureError::DeviceChanged),
        "device loss was not surfaced",
    )?;
    zeroed_and_released(&window, &f)?;
    f.route_lost.store(false, SeqCst);
    println!("SPECTRUM_CASE route_loss injected=true released=true");

    // Check layout with actual hidden native geometry (including min size), then repaint.
    for (width, height) in [(420, 340), (570, 390), (760, 480), (960, 640)] {
        unsafe {
            SetWindowPos(
                window.hwnd,
                0,
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        check_controls(&window)?;
        unsafe {
            SendMessageW(GetDlgItem(window.hwnd, GRAPH), WM_PAINT, 0, 0);
        }
    }
    // A blocked startup must cancel and release when the owned hidden window closes.
    f.slow_open.store(true, SeqCst);
    let before_calls = f.calls.load(SeqCst);
    click(&window, START)?;
    until(&window, |_| f.calls.load(SeqCst) > before_calls)?;
    let closing = Instant::now();
    unsafe {
        SendMessageW(window.hwnd, WM_CLOSE, 0, 0);
    }
    require(
        closing.elapsed() < crate::STOP_LIMIT,
        "in-flight close exceeded stop budget",
    )?;
    require(!window.alive(), "in-flight close left native window alive")?;
    zeroed_and_released(&window, &f)?;
    pump()?; // Embedded self-check must leave no WM_QUIT.
    println!("SPECTRUM_CASE inflight_close cancelled=true joined=true");
    Ok(())
}

fn gain_zero_cases() -> Result<(), String> {
    let f = Arc::new(Fixture::default());
    f.low_gain.store(true, SeqCst);
    let window = create_window(factory(&f), true)?;
    click(&window, START)?;
    until(&window, |s| {
        s.controller
            .snapshot()
            .levels
            .iter()
            .copied()
            .fold(0.0, f32::max)
            > 0.70
    })?;
    let low = window
        .state()
        .controller
        .snapshot()
        .levels
        .iter()
        .copied()
        .fold(0.0, f32::max);
    f.low_gain.store(false, SeqCst);
    until(&window, |s| {
        s.controller
            .snapshot()
            .levels
            .iter()
            .copied()
            .fold(0.0, f32::max)
            > low + 0.13
    })?;
    let high = window
        .state()
        .controller
        .snapshot()
        .levels
        .iter()
        .copied()
        .fold(0.0, f32::max);
    require(
        high > low + 0.13 && high <= 1.0,
        "4x PCM gain did not raise native bands",
    )?;
    require(
        f.calls.load(SeqCst) == 1 && f.live.load(SeqCst) == 1,
        "gain fixture unexpectedly reopened source",
    )?;
    println!("SPECTRUM_CASE injected_gain pcm_ratio=4 low_peak={low:.6} high_peak={high:.6} same_source=true");
    let reads = f.reads.load(SeqCst);
    f.silence.store(true, SeqCst);
    until(&window, |s| {
        s.controller
            .snapshot()
            .levels
            .iter()
            .all(|v| v.is_finite() && *v <= 0.005)
    })?;
    require(
        f.reads.load(SeqCst) > reads,
        "zero PCM was not read from live source",
    )?;
    require(f.live.load(SeqCst) == 1, "zero PCM ended the source")?;
    println!("SPECTRUM_CASE zero_pcm injected=true live_source=true max_band_le=0.005");
    f.silence.store(false, SeqCst);
    until(&window, |s| {
        s.controller.snapshot().levels.iter().any(|v| *v > 0.8)
    })?;
    f.idle.store(true, SeqCst);
    until(&window, |s| {
        s.controller.snapshot().status == Status::Silent
    })?;
    require(
        window.state().controller.snapshot().levels == [0.0; BAND_COUNT],
        "no-packet silence retained previous bands",
    )?;
    require(
        text(unsafe { GetDlgItem(window.hwnd, STATUS) }).contains("清零"),
        "silent status not rendered",
    )?;
    println!("SPECTRUM_CASE no_packets injected=true status_silent=true levels_zero=true");
    click(&window, STOP)?;
    zeroed_and_released(&window, &f)?;
    Ok(())
}

fn synchronous_owned_close(active: bool) -> Result<(), String> {
    let f = Arc::new(Fixture::default());
    let window = create_window(factory(&f), true)?;
    if active {
        f.block_read.store(true, SeqCst);
        click(&window, START)?;
        until(&window, |_| f.reads.load(SeqCst) > 0)?;
    }
    let hwnd = window.hwnd;
    let closer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(60));
        let mut result = 0;
        require(
            unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_CLOSE,
                    0,
                    0,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    3000,
                    &mut result,
                )
            } != 0,
            "cross-thread synchronous spectrum close timed out",
        )
    });
    owned_loop(&window)?;
    closer
        .join()
        .map_err(|_| "spectrum close helper panicked".to_owned())??;
    require(
        !window.alive() && window.state().quit_posted,
        "owned loop failed to terminate",
    )?;
    zeroed_and_released(&window, &f)?;
    println!("SPECTRUM_CASE owned_close active={active} loop_exited=true worker_joined=true");
    pump()
}

pub(crate) fn exercise() -> Result<(), String> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let foreground = unsafe { GetForegroundWindow() };
    let (desktop, result) = thread::Builder::new()
        .name("harbor-spectrum-private-check".into())
        .spawn(|| {
            let name = wide(&format!(
                "HarborSpectrumCheck-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, SeqCst)
            ));
            let desktop = unsafe {
                CreateDesktopW(
                    name.as_ptr(),
                    null(),
                    null(),
                    0,
                    DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
                    null(),
                )
            };
            require(desktop != 0, "could not create private spectrum desktop")?;
            let result = if unsafe { SetThreadDesktop(desktop) } == 0 {
                Err("could not attach private spectrum desktop".into())
            } else if unsafe { ImmDisableIME(GetCurrentThreadId()) } == 0 {
                Err("could not prepare private spectrum probe thread".into())
            } else {
                std::panic::catch_unwind(|| {
                    native_cases()?;
                    gain_zero_cases()?;
                    synchronous_owned_close(false)?;
                    synchronous_owned_close(true)
                })
                .unwrap_or_else(|_| Err("synthetic native spectrum probe panicked".into()))
            };
            Ok::<_, String>((desktop, result))
        })
        .map_err(|_| "could not spawn spectrum probe thread".to_owned())?
        .join()
        .map_err(|_| "spectrum probe thread panicked".to_owned())??;
    let closed = unsafe { CloseDesktop(desktop) } != 0;
    result?;
    require(closed, "private spectrum desktop was not released")?;
    require(
        unsafe { GetForegroundWindow() } == foreground,
        "spectrum probe changed foreground window",
    )
}
