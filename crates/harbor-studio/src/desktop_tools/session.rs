use super::{icon_policy, win_impl};
use harbor_app_preferences::{
    runtime_log,
    shell_state::{self, IconHideSource, ShellState},
};
use std::sync::{atomic::{AtomicBool, Ordering}, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::SetProcessShutdownParameters,
    UI::WindowsAndMessaging::{IsWindowVisible, KillTimer, SetTimer, WM_QUERYENDSESSION},
};

#[derive(Default)]
struct Resume {
    taskbar: bool,
    icons: Option<(HWND, IconHideSource)>,
    needs_release: bool,
}

impl Resume {
    fn capture(saved: &ShellState, hidden_list: Option<HWND>) -> Self {
        let icons = match saved.desktop_icons_hide_source {
            IconHideSource::Idle { .. } => None,
            source if super::should_restore_icons_on_shutdown(saved) => {
                hidden_list.map(|list| (list, source))
            }
            _ => None,
        };
        Self {
            taskbar: saved.taskbar_enabled && super::should_restore_taskbar_on_shutdown(saved),
            icons,
            needs_release: true,
        }
    }

    fn apply(self) {
        if self.taskbar {
            super::apply_saved_taskbar_policy(&shell_state::load_from_env());
        }
        if let Some((list, source)) = self.icons {
            if win_impl::find_desktop_shell_handles().is_some_and(|pair| pair.1 == list) {
                if let Err(error) = icon_policy::hide(source) {
                    runtime_log::error("desktop-icons", error);
                }
            }
        }
    }
}

static PENDING: Mutex<Option<(HWND, Resume)>> = Mutex::new(None);
static CLOSING: AtomicBool = AtomicBool::new(false);
static RECOVERY_NEEDED: AtomicBool = AtomicBool::new(false);
static STARTUP: OnceLock<serde_json::Value> = OnceLock::new();
pub const SHELL_RETRY: usize = 0x4852;
static RETRIES: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static WAITING_FOR_ICONS: AtomicBool = AtomicBool::new(false);

fn await_ready(attempts: usize, mut ready: impl FnMut() -> bool, mut wait: impl FnMut()) -> bool {
    for _ in 0..attempts {
        if ready() {
            return true;
        }
        wait();
    }
    ready()
}

pub fn wait_at_login() {
    let started = std::time::Instant::now();
    let ready = await_ready(40, || {
        win_impl::registered_shell() && win_impl::find_desktop_shell_handles().is_some()
            && !win_impl::find_taskbar_windows().is_empty()
    }, || std::thread::sleep(Duration::from_millis(200)));
    runtime_log::info("desktop-session", format!("登录等待 {} ms，Explorer 就绪={ready}", started.elapsed().as_millis()));
}

pub fn apply_startup(hwnd: HWND, saved: &ShellState) {
    if harbor_app_preferences::trial::active() {
        return;
    }
    super::apply_saved_taskbar_policy(saved);
    let desktop = win_impl::find_desktop_shell_handles().is_some();
    WAITING_FOR_ICONS.store(!desktop, Ordering::Release);
    if desktop {
        icon_policy::restore_manual(saved);
    }
    if !taskbar_ready(saved) || !desktop {
        RETRIES.store(30, Ordering::Release);
        unsafe { SetTimer(hwnd, SHELL_RETRY, 1000, None); }
    }
}

fn taskbar_ready(saved: &ShellState) -> bool {
    !saved.taskbar_enabled || super::restore_lock(&super::TASKBAR_LOCK).is_ok_and(|live| live.is_some())
}

pub fn retry_startup(hwnd: HWND) {
    if paused() || RETRIES.load(Ordering::Acquire) == 0 {
        unsafe { KillTimer(hwnd, SHELL_RETRY); }
        return;
    }
    let remaining = RETRIES.fetch_sub(1, Ordering::AcqRel) - 1;
    let saved = shell_state::load_from_env();
    let mut taskbar = taskbar_ready(&saved);
    if !taskbar && !win_impl::find_taskbar_windows().is_empty() {
        super::apply_saved_taskbar_policy(&saved);
        taskbar = taskbar_ready(&saved);
    }
    let desktop = !WAITING_FOR_ICONS.load(Ordering::Acquire) || win_impl::find_desktop_shell_handles().is_some();
    if desktop && WAITING_FOR_ICONS.swap(false, Ordering::AcqRel) {
        icon_policy::restore_manual(&saved);
        if saved.organizer_hide_icons_on_restore && !saved.desktop_icons_manual_hidden {
            if let Err(error) = icon_policy::reopen_organizer() {
                runtime_log::warn("desktop-icons", error);
            }
        }
        icon_policy::refresh(hwnd);
    }
    if (taskbar && desktop) || remaining == 0 {
        unsafe { KillTimer(hwnd, SHELL_RETRY); }
        RETRIES.store(0, Ordering::Release);
        runtime_log::info("desktop-session", format!("启动复查：任务栏策略就绪={taskbar} 图标窗口就绪={desktop}"));
    }
}

pub fn capture_startup() {
    if harbor_app_preferences::trial::active() {
        return;
    }
    STARTUP.get_or_init(|| {
        let startup = serde_json::json!({
            "startupEntry": std::env::args_os().nth(1).is_some_and(|flag| flag == "--startup"),
            "taskbar": super::read_taskbar_status(),
            "desktopIcons": super::read_desktop_icons_status(),
        });
        runtime_log::info("desktop-session", format!("启动前：{startup}"));
        startup
    });
}

pub(crate) fn startup() -> Option<&'static serde_json::Value> {
    STARTUP.get()
}

fn pending() -> MutexGuard<'static, Option<(HWND, Resume)>> {
    PENDING.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn paused() -> bool {
    CLOSING.load(Ordering::Acquire) || pending().is_some()
}

pub fn recovery_needed() -> bool {
    RECOVERY_NEEDED.load(Ordering::Acquire)
}

pub fn request_early_shutdown() {
    const BEFORE_NORMAL_APPS: u32 = 0x380;
    if unsafe { SetProcessShutdownParameters(BEFORE_NORMAL_APPS, 0) } == 0 {
        runtime_log::error(
            "desktop-session",
            std::io::Error::last_os_error().to_string(),
        );
    }
}

fn restore(delays: &[u64], wallpaper: bool) -> Result<(), String> {
    if harbor_app_preferences::trial::active() {
        return Ok(());
    }
    let mut taskbar = super::restore_taskbar_for_shutdown();
    let mut background = if wallpaper {
        crate::static_wallpaper::restore_session()
    } else {
        Ok(())
    };
    let mut icons = super::restore_desktop_icons_for_shutdown();
    for &delay in delays {
        if icons.is_ok() && taskbar.is_ok() && background.is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(delay));
        if taskbar.is_err() {
            taskbar = super::restore_taskbar_for_shutdown();
        }
        if background.is_err() {
            background = crate::static_wallpaper::restore_session();
        }
        if icons.is_err() {
            icons = super::restore_desktop_icons_for_shutdown();
        }
    }
    let failures = [icons, taskbar, background].into_iter().filter_map(Result::err).collect::<Vec<_>>();
    if failures.is_empty() { Ok(()) } else { Err(failures.join("；")) }
}

pub fn recover_abandoned() -> Result<(), String> {
    restore(&[60, 140, 240, 400, 700, 900], true)
}

fn finish(hwnd: HWND) -> Result<(), String> {
    icon_policy::stop(hwnd);
    if !harbor_app_preferences::trial::active() {
        crate::stop_live_wallpaper_for_shutdown();
    }
    let result = restore(&[60, 140, 240], true);
    RECOVERY_NEEDED.store(result.is_err(), Ordering::Release);
    if let Err(error) = &result {
        runtime_log::error("desktop-recovery", format!("退出时仍有待恢复项：{error}"));
    } else {
        let icons = super::read_desktop_icons_status();
        let taskbar = super::read_taskbar_status();
        runtime_log::info("desktop-session", format!(
            "退出后：图标窗口隐藏={} 系统隐藏={:?} 桌面就绪={} 任务栏自动隐藏={:?} 任务栏数={}",
            icons.hidden, icons.system_hidden, icons.shell_ready, taskbar.system_auto_hide, taskbar.taskbar_count
        ));
    }
    result
}

pub fn release(hwnd: HWND) -> Result<(), String> {
    if harbor_app_preferences::trial::active() {
        return Ok(());
    }
    if CLOSING.swap(true, Ordering::AcqRel) && !recovery_needed() {
        icon_policy::stop(hwnd);
        return Ok(());
    }
    finish(hwnd)
}

pub fn handle(hwnd: HWND, message: u32, ending: bool, monitor_icons: bool) -> isize {
    if harbor_app_preferences::trial::active() {
        return isize::from(message == WM_QUERYENDSESSION);
    }
    if message == WM_QUERYENDSESSION {
        if !paused() {
            let saved = shell_state::load_from_env();
            let hidden = win_impl::find_desktop_shell_handles()
                .map(|pair| pair.1)
                .filter(|&list| unsafe { IsWindowVisible(list) == 0 });
            pending().get_or_insert_with(|| (hwnd, Resume::capture(&saved, hidden)));
        }
        let should_release = pending().as_mut().is_some_and(|(owner, resume)| {
            *owner == hwnd && std::mem::take(&mut resume.needs_release)
        });
        if should_release {
            icon_policy::stop(hwnd);
            if restore(&[], false).is_err() {
                if let Some((_, resume)) = pending().as_mut().filter(|(owner, _)| *owner == hwnd) {
                    resume.needs_release = true;
                }
            }
        }
        return 1;
    }
    if ending {
        pending().get_or_insert_with(|| (hwnd, Resume::default()));
        let _ = release(hwnd);
    } else {
        let resume = pending().take_if(|(owner, _)| *owner == hwnd);
        if let Some((_, resume)) = resume {
            CLOSING.store(false, Ordering::Release);
            resume.apply();
            if monitor_icons {
                icon_policy::refresh(hwnd);
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_explorer_is_bounded_and_ready_desktop_does_not_wait() {
        for (states, expected, waits) in [
            ([true, false, false], true, 0),
            ([false, true, true], true, 1),
            ([false, false, true], true, 2),
            ([false, false, false], false, 2),
        ] {
            let mut samples = states.into_iter();
            let mut elapsed = 0;
            assert_eq!(await_ready(2, || samples.next().unwrap(), || elapsed += 1), expected);
            assert_eq!(elapsed, waits);
        }
    }

    #[test]
    fn cancellation_only_resumes_owned_effects_and_reevaluates_idle() {
        for original in [true, false] {
            let mut saved = ShellState {
                taskbar_enabled: true,
                taskbar_fully_hidden: true,
                ..Default::default()
            };
            let unowned = Resume::capture(&saved, Some(12));
            assert!(!unowned.taskbar && unowned.icons.is_none());
            saved.owned_taskbar_original_auto_hide = Some(original);
            saved.owned_desktop_icons_original_hidden = Some(original);
            let owned = Resume::capture(&saved, Some(12));
            assert!(owned.taskbar);
            assert_eq!(
                owned.icons,
                (!original).then_some((12, IconHideSource::Manual))
            );
            saved.desktop_icons_hide_source = IconHideSource::Idle { list: 12, input: 1 };
            assert!(Resume::capture(&saved, Some(12)).icons.is_none());
        }
    }
}
