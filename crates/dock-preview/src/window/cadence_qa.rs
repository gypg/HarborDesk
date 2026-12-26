use super::*;
use std::{thread, time::Duration};

#[test]
#[ignore = "private desktop Dock replay with a fresh HARBORDOCK_FRAME_TRACE"]
fn replay_clock_submissions() {
    assert!(std::env::var_os("HARBORDOCK_FRAME_TRACE").is_some());
    assert!(!telemetry::track_system_cursor());
    preview_qa::isolated_desktop(|| run(Run::CadenceCheck).unwrap());
}

pub(super) unsafe fn sweep(window: HWND) -> Result<(), String> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    assert_eq!(GetShellWindow(), 0);
    edge_host::toggle(window)?;
    ShowWindow(window, SW_SHOWNOACTIVATE);
    refresh(window);
    for style in 0..2 {
        for (round, local) in [false, true, true, false, false, true]
            .into_iter()
            .enumerate()
        {
            let clock =
                FrameClock::with_output(window, local).map_err(|error| error.to_string())?;
            with(|ui| {
                ui.clock = Some(clock);
                ui.ticking = false;
                ui.reduced = false;
                ui.macos_style = style == 1;
                ui.scene.set_macos_style(style == 1);
                ui.scene.pointer(None);
                ui.scene.step(1.0 / 60.0, true);
            });
            let phase = style * 6 + round + 1;
            telemetry::phase(phase);
            let start = Instant::now();
            let mut inputs = 0;
            let mut submissions = 0;
            let mut message = zeroed();
            while start.elapsed() < Duration::from_millis(3200) {
                let elapsed = start.elapsed().as_secs_f32();
                if elapsed < 2.5 && elapsed * 100.0 >= inputs as f32 {
                    let fraction = 0.5 - 0.44 * (elapsed * 6.0).cos();
                    with(|ui| {
                        let scene = &mut ui.scene;
                        scene.pointer(Some((
                            scene.left + scene.width * fraction,
                            scene.bar_top() + 20.0,
                        )));
                    });
                    inputs += 1;
                    animate(window);
                } else if elapsed >= 2.5 && with(|ui| ui.scene.pointer(None)) == Some(true) {
                    animate(window);
                }
                MsgWaitForMultipleObjects(0, null(), 0, 5, QS_ALLINPUT);
                while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) != 0 {
                    if message.hwnd == window && message.message == FRAME {
                        submissions += 1;
                    }
                    DispatchMessageW(&message);
                }
            }
            let (ticks, moving) =
                with(|ui| (ui.clock.take().unwrap().display_ticks(), ui.ticking)).unwrap();
            let mut memory: PROCESS_MEMORY_COUNTERS_EX = zeroed();
            let bytes = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            memory.cb = bytes;
            assert_ne!(
                K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut memory).cast(), bytes),
                0
            );
            let private = memory.PrivateUsage;
            println!("phase={phase} style={style} output={local} inputs={inputs} messages={submissions} output_ticks={ticks} moving={moving} private={private}");
            assert!(submissions > 25 && !moving);
        }
    }
    Ok(())
}

#[test]
#[ignore = "30 s idle and six alternating hardware clock samples"]
fn compare_display_wait() {
    preview_qa::isolated_desktop(|| unsafe {
        let window = session_qa::shell_window("HarborDock.FrameProbe", 0);
        let mut mode: DEVMODEW = zeroed();
        mode.dmSize = size_of::<DEVMODEW>() as u16;
        assert_ne!(
            EnumDisplaySettingsW(null(), ENUM_CURRENT_SETTINGS, &mut mode),
            0
        );
        let refresh = mode.dmDisplayFrequency.max(1);
        let monitors = GetSystemMetrics(SM_CMONITORS);
        let mut event: MSG = zeroed();
        let idle = FrameClock::with_output(window, true).unwrap();
        thread::sleep(Duration::from_secs(30));
        assert_eq!(idle.display_ticks(), 0);
        assert_eq!(PeekMessageW(&mut event, window, FRAME, FRAME, PM_REMOVE), 0);
        drop(idle);
        println!("displays={monitors} primary_hz={refresh} idle_30s=0");
        for (round, local) in [false, true, true, false, false, true]
            .into_iter()
            .enumerate()
        {
            let clock = FrameClock::with_output(window, local).unwrap();
            clock.start();
            thread::sleep(Duration::from_millis(140));
            assert_ne!(PeekMessageW(&mut event, window, FRAME, FRAME, PM_REMOVE), 0);
            let stale = event.wParam;
            assert_eq!(PeekMessageW(&mut event, window, FRAME, FRAME, PM_REMOVE), 0);
            clock.reset_output();
            assert!(!clock.consume(stale));
            let mut samples = Vec::new();
            let mut last = Instant::now();
            while samples.len() < 192 {
                if PeekMessageW(&mut event, window, FRAME, FRAME, PM_REMOVE) != 0 {
                    if clock.consume(event.wParam) {
                        let now = Instant::now();
                        samples.push(now.duration_since(last).as_secs_f64() * 1000.0);
                        last = now;
                    }
                } else {
                    assert!(last.elapsed() < Duration::from_secs(3));
                    MsgWaitForMultipleObjects(0, null(), 0, 100, QS_POSTMESSAGE);
                }
            }
            clock.pause();
            let ticks = clock.display_ticks();
            drop(clock);
            samples.drain(..12);
            samples.sort_by(f64::total_cmp);
            let late = samples
                .iter()
                .filter(|ms| **ms > 1500.0 / refresh as f64)
                .count();
            println!("round={round} output={local} output_ticks={ticks} n=180 p50={:.3} p95={:.3} p99={:.3} late={late}", samples[89], samples[170], samples[178]);
            while PeekMessageW(&mut event, window, FRAME, FRAME, PM_REMOVE) != 0 {}
        }
        DestroyWindow(window);
    });
}
