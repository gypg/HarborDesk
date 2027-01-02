use super::*;
use harbor_studio::desktop_tools::icon_policy;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Idle,
    Locked,
    Covered,
}

pub(super) fn locked() -> bool {
    with(|ui| ui.polling == Mode::Locked) == Some(true)
}

pub(super) fn covered() -> bool {
    with(|ui| ui.polling == Mode::Covered) == Some(true)
}

unsafe fn schedule(dock: HWND, mode: Mode) {
    with(|ui| {
        ui.polling = mode;
        smooth::readings::poll(ui);
        if mode != Mode::Idle {
            ui.smooth_feed = None;
            ui.scene.capsule = Default::default();
        }
    });
    KillTimer(dock, RUNNING_POLL_TIMER);
    KillTimer(dock, EDGE_SUMMON_TIMER);
    match mode {
        Mode::Idle => {
            SetTimer(dock, RUNNING_POLL_TIMER, 1400, None);
            SetTimer(dock, EDGE_SUMMON_TIMER, 110, None);
        }
        Mode::Covered => {
            SetTimer(dock, RUNNING_POLL_TIMER, 1000, None);
        }
        Mode::Locked => {}
    }
}

pub(super) unsafe fn start(dock: HWND) {
    schedule(dock, Mode::Idle);
    if edge_host::active() {
        edge_host::recheck(dock);
    }
}

pub(super) unsafe fn coverage(dock: HWND, fullscreen: bool) {
    if !locked() && covered() != fullscreen {
        schedule(
            dock,
            if fullscreen {
                Mode::Covered
            } else {
                Mode::Idle
            },
        );
        update_island::reposition(dock, false);
    }
}

pub(super) unsafe fn session(dock: HWND, lock: bool) {
    if lock == locked() {
        return;
    }
    if lock {
        schedule(dock, Mode::Locked);
        edge_host::quiet(dock);
        icon_policy::stop(dock);
    } else {
        start(dock);
        if with(|ui| ui.action_log.is_none()) == Some(true) {
            icon_policy::refresh(dock);
        }
        if !covered() {
            sync_running_apps(dock);
            refresh(dock);
        }
    }
    update_island::refresh(dock);
}

#[cfg(test)]
pub(super) unsafe fn measure(dock: HWND) -> Result<(), String> {
    use std::time::Duration;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let cpu_time = || {
        let mut created = zeroed();
        let mut ended = zeroed();
        let mut kernel = zeroed();
        let mut user = zeroed();
        assert_ne!(
            GetThreadTimes(
                GetCurrentThread(),
                &mut created,
                &mut ended,
                &mut kernel,
                &mut user
            ),
            0
        );
        let ticks = |time: windows_sys::Win32::Foundation::FILETIME| {
            (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
        };
        ticks(kernel) + ticks(user)
    };
    #[repr(C)]
    struct DisplayStatus(windows_core::GUID, u32, u32);
    let display = |power: u32| {
        let setting = windows_core::GUID::from_u128(0x2b84c20e_ad23_4ddf_93db_05ffbd7efca5);
        let notification = DisplayStatus(setting, 4, power);
        SendMessageW(
            dock,
            WM_POWERBROADCAST,
            PBT_POWERSETTINGCHANGE as usize,
            &notification as *const _ as LPARAM,
        );
    };
    start(dock);
    for label in ["idle", "display-off", "dim", "locked", "fullscreen", "resumed"] {
        match label {
            "display-off" => display(0),
            "dim" => display(2),
            "locked" => {
                SendMessageW(dock, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize, 0);
                coverage(dock, true);
                assert!(locked());
            }
            "fullscreen" => {
                SendMessageW(dock, WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize, 0);
                coverage(dock, true);
            }
            "resumed" => coverage(dock, false),
            _ => {}
        }
        let began = Instant::now();
        let before = cpu_time();
        let mut edge_count = 0;
        let mut running_count = 0;
        let duration = Duration::from_millis(3300);
        while began.elapsed() < duration {
            let remaining = duration.saturating_sub(began.elapsed()).as_millis() as u32;
            MsgWaitForMultipleObjects(0, null(), 0, remaining.max(1), QS_ALLINPUT);
            let mut message = zeroed();
            while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) != 0 {
                if message.hwnd == dock && message.message == WM_TIMER {
                    edge_count += usize::from(message.wParam == EDGE_SUMMON_TIMER);
                    running_count += usize::from(message.wParam == RUNNING_POLL_TIMER);
                }
                DispatchMessageW(&message);
            }
        }
        let cpu_ms = (cpu_time() - before) as f64 / 10000.0;
        println!(
            "{label}: {:.2}s edge={edge_count} poll={running_count} thread_cpu_ms={cpu_ms:.3}",
            began.elapsed().as_secs_f64()
        );
        match label {
            "locked" | "display-off" => assert_eq!((edge_count, running_count), (0, 0)),
            "fullscreen" => assert!(edge_count == 0 && running_count > 0),
            _ => assert!(edge_count > 0 && running_count > 0),
        }
    }
    Ok(())
}

#[test]
#[ignore = "private desktop timer and CPU sample"]
fn sample_power_modes() {
    preview_qa::isolated_desktop(|| run(Run::PollingCheck).unwrap());
}
