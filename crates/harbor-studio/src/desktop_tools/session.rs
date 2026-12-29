use super::{icon_policy, win_impl};
use harbor_app_preferences::{
    runtime_log,
    shell_state::{self, IconHideSource, ShellState},
};
use std::sync::{Mutex, MutexGuard};
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::SetProcessShutdownParameters,
    UI::WindowsAndMessaging::{IsWindowVisible, WM_QUERYENDSESSION},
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

fn pending() -> MutexGuard<'static, Option<(HWND, Resume)>> {
    PENDING.lock().unwrap_or_else(|error| error.into_inner())
}

pub(super) fn paused() -> bool {
    pending().is_some()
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

pub fn recover_abandoned() -> Result<(), String> {
    if harbor_app_preferences::trial::active() {
        return Ok(());
    }
    let saved = shell_state::load_from_env();
    let mut failures = Vec::new();
    if super::should_restore_icons_on_shutdown(&saved) {
        if let Err(error) = super::restore_desktop_icons_for_shutdown() {
            failures.push(error);
        }
    }
    if super::should_restore_taskbar_on_shutdown(&saved) {
        if let Err(error) = super::restore_taskbar_for_shutdown() {
            failures.push(error);
        }
    }
    if let Err(error) = crate::static_wallpaper::end_preview() {
        failures.push(error);
    }
    if failures.is_empty() { Ok(()) } else { Err(failures.join("；")) }
}

pub fn release(hwnd: HWND) -> Result<(), String> {
    icon_policy::stop(hwnd);
    let icons = super::restore_desktop_icons_for_shutdown();
    let taskbar = super::restore_taskbar_for_shutdown();
    if let Err(error) = &icons {
        runtime_log::error("desktop-icons", error);
    }
    if let Err(error) = &taskbar {
        runtime_log::error("taskbar", error);
    }
    icons.and(taskbar)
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
        if should_release && release(hwnd).is_err() {
            if let Some((_, resume)) = pending().as_mut().filter(|(owner, _)| *owner == hwnd) {
                resume.needs_release = true;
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
