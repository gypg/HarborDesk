use super::{should_restore_icons_on_shutdown, win_impl};
use harbor_app_preferences::shell_state::{self, IconHideSource, ShellState};
use harbor_desktop_icon_visibility::{
    policy::{Action, Policy, Preferences},
    policy_input::{self, Observer},
};
use std::{cell::RefCell, sync::Mutex};
use windows_sys::Win32::{
    Foundation::HWND,
    System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
    UI::Input::KeyboardAndMouse::GetDoubleClickTime,
    UI::WindowsAndMessaging::{
        GetSystemMetrics, IsWindowVisible, KillTimer, SetTimer,
        SM_CXDOUBLECLK, SM_CYDOUBLECLK,
    },
};

pub use policy_input::CLICK;
pub const IDLE_TIMER: usize = 0x4849;
static LIVE_HIDE: Mutex<Option<OwnedIcons>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct OwnedIcons {
    list: HWND,
    source: IconHideSource,
    system_hidden: Option<bool>,
}

#[derive(Clone, Copy)]
enum Request {
    Hide(IconHideSource),
    Show,
    Release(Option<IconHideSource>),
}

fn transition(
    request: Request,
    hidden: bool,
    owner: Option<IconHideSource>,
    handle: u64,
) -> Option<(bool, Option<IconHideSource>)> {
    use IconHideSource::{Idle, Manual, Organizer};
    match request {
        Request::Hide(Idle { list, .. }) if hidden || list != handle => None,
        Request::Hide(_) if hidden && owner.is_none() => None,
        Request::Hide(Organizer) if hidden && owner == Some(Manual) => None,
        Request::Hide(source) => Some((true, Some(source))),
        Request::Show => Some((false, None)),
        Request::Release(expected) => {
            let current = owner?;
            if expected.is_some_and(|source| source != current) {
                return None;
            }
            let replaced = matches!(current, Idle { list, .. } if list != handle);
            Some((replaced && hidden, None))
        }
    }
}

fn owner(saved: &ShellState) -> Option<IconHideSource> {
    should_restore_icons_on_shutdown(saved).then_some(saved.desktop_icons_hide_source)
}

fn effective_owner(saved: &ShellState, live: Option<OwnedIcons>, list: HWND) -> Option<IconHideSource> {
    match saved.owned_desktop_icons_original_hidden {
        Some(_) => owner(saved),
        None => live.filter(|current| current.list == list).map(|current| current.source),
    }
}

fn sync_visible_preference(request: Request, original: Option<bool>) -> bool {
    matches!(request, Request::Show)
        || (matches!(request, Request::Release(_)) && original == Some(false))
}

fn apply(request: Request) -> Result<(), String> {
    apply_inner(request, false)
}

fn apply_inner(request: Request, reopening: bool) -> Result<(), String> {
    if harbor_app_preferences::trial::active() {
        return match request {
            Request::Release(_) => Ok(()),
            _ => Err(harbor_app_preferences::trial::READ_ONLY.into()),
        };
    }
    let mut live = super::restore_lock(&LIVE_HIDE)?;
    if super::session::paused() && !matches!(request, Request::Release(_)) {
        return Err("Windows 正在结束会话，已暂停桌面图标设置".into());
    }
    let saved = shell_state::load_from_env();
    if (reopening && !saved.organizer_hide_icons_on_restore)
        || (matches!(request, Request::Hide(IconHideSource::Idle { .. })) && !saved.desktop_icons_auto_hide)
    {
        return Ok(());
    }
    if matches!(request, Request::Release(_)) && owner(&saved).is_none() && live.is_none() {
        return Ok(());
    }
    let (view, list) = win_impl::find_desktop_shell_handles().ok_or("Explorer 桌面尚未就绪")?;
    let previous = effective_owner(&saved, *live, list);
    let hidden = unsafe { IsWindowVisible(list) == 0 };
    let Some((next, source)) = transition(request, hidden, previous, list as u64) else {
        return Ok(());
    };
    let system_hidden = if previous.is_some() {
        saved.owned_desktop_icons_system_hidden
            .or_else(|| live.filter(|current| current.list == list).and_then(|current| current.system_hidden))
    } else {
        win_impl::system_icons_hidden()
    };
    let record = |value: Option<IconHideSource>| {
        shell_state::update_in_env(|state| {
            state.owned_desktop_icons_original_hidden = value.map(|_| false);
            state.owned_desktop_icons_system_hidden = value.and(system_hidden);
            state.desktop_icons_hide_source = value.unwrap_or_default();
            match request {
                Request::Show if value.is_none() => {
                    state.desktop_icons_manual_hidden = false;
                    state.organizer_hide_icons_on_restore = false;
                }
                Request::Hide(_) if value == previous => {
                    state.desktop_icons_manual_hidden = saved.desktop_icons_manual_hidden;
                    state.organizer_hide_icons_on_restore = saved.organizer_hide_icons_on_restore;
                }
                Request::Hide(IconHideSource::Manual) => state.desktop_icons_manual_hidden = true,
                Request::Hide(IconHideSource::Organizer) => state.organizer_hide_icons_on_restore = true,
                _ => {}
            }
        })
    };
    if previous != source && source.is_some() {
        record(source)?;
    } else if previous.is_some() && owner(&saved).is_none() {
        record(previous)?;
    }
    if next != hidden || !next {
        let sync_system = sync_visible_preference(request, system_hidden)
            && (system_hidden.is_some() || win_impl::registered_shell());
        let sync_view = !matches!(request, Request::Release(Some(IconHideSource::Idle { .. })));
        if let Err(error) = win_impl::change_icons(view, list, next, sync_system, sync_view) {
            if next && unsafe { IsWindowVisible(list) != 0 } {
                record(previous)?;
            }
            return Err(error);
        }
    }
    if source.is_none() && (previous.is_some() || matches!(request, Request::Show)) {
        record(None)?;
    }
    *live = source.map(|source| OwnedIcons { list, source, system_hidden });
    drop(live);
    if hidden != next && !super::session::paused() {
        crate::notify_studio_state_changed();
    }
    Ok(())
}

pub(super) fn hide(source: IconHideSource) -> Result<(), String> {
    apply(Request::Hide(source))
}

pub(crate) fn reopen_organizer() -> Result<(), String> {
    if !crate::is_any_organizer_running() {
        return Ok(());
    }
    apply_inner(Request::Hide(IconHideSource::Organizer), true)
}

pub(super) fn show() -> Result<(), String> {
    apply(Request::Show)
}

pub(super) fn release(source: Option<IconHideSource>) -> Result<(), String> {
    apply(Request::Release(source))
}

pub fn restore_manual(saved: &ShellState) {
    if saved.desktop_icons_manual_hidden && !harbor_app_preferences::trial::active() {
        if let Err(error) = hide(IconHideSource::Manual) {
            harbor_app_preferences::runtime_log::error("desktop-icons", error);
        }
    }
}

fn preferences(saved: &ShellState) -> Preferences {
    Preferences {
        enabled: saved.desktop_icons_auto_hide || saved.desktop_icons_double_click,
        blank_double_click: saved.desktop_icons_double_click,
        auto_hide: saved.desktop_icons_auto_hide,
        delay_seconds: u32::from(saved.desktop_icons_idle_seconds.clamp(3, 60)),
        ..Preferences::default()
    }
}

fn idle_action(saved: &ShellState, list: u64, hidden: bool, sample: (u32, u32, bool)) -> Option<Request> {
    let (now, input, fullscreen) = sample;
    let prefs = preferences(saved);
    let mut policy = Policy::default();
    let source = owner(saved);
    if let Some(IconHideSource::Idle { list: original, input: last }) = source {
        if !hidden || list != original || !prefs.auto_hide {
            return Some(Request::Release(source));
        }
        policy.confirm(Action::Hide, last);
    }
    match policy.tick(&prefs, hidden, now, input, fullscreen)? {
        Action::Hide => Some(Request::Hide(IconHideSource::Idle { list, input })),
        Action::Restore => Some(Request::Release(source)),
    }
}

#[derive(Default)]
struct Runtime {
    observer: Option<Observer>,
    clicks: Policy,
    timer: bool,
    last_error: Option<String>,
}

thread_local! {
    static RUNTIME: RefCell<Runtime> = RefCell::default();
}

fn run(step: impl FnOnce(&mut Runtime) -> Result<(), String>) {
    RUNTIME.with(|cell| {
        let Ok(mut runtime) = cell.try_borrow_mut() else { return };
        let error = step(&mut runtime).err();
        if error != runtime.last_error {
            if let Some(message) = &error {
                harbor_app_preferences::runtime_log::error("desktop-icons", message);
            }
            runtime.last_error = error;
        }
    });
}

pub fn refresh(hwnd: HWND) {
    if harbor_app_preferences::trial::active() || super::session::paused() {
        return;
    }
    run(|runtime| {
        let saved = shell_state::load_from_env();
        let prefs = preferences(&saved);
        if !prefs.auto_hide {
            if runtime.timer {
                unsafe { KillTimer(hwnd, IDLE_TIMER); }
                runtime.timer = false;
            }
            if let Some(source @ IconHideSource::Idle { .. }) = owner(&saved) {
                release(Some(source))?;
            }
        } else if !runtime.timer {
            runtime.timer = unsafe { SetTimer(hwnd, IDLE_TIMER, 300, None) != 0 };
            if !runtime.timer {
                return Err("无法启动桌面空闲计时".into());
            }
        }
        if !prefs.blank_double_click {
            runtime.observer = None;
            runtime.clicks = Policy::default();
        } else if runtime.observer.is_none() {
            runtime.observer = Some(unsafe { Observer::start(hwnd)? });
        }
        Ok(())
    });
}

pub fn stop(hwnd: HWND) {
    run(|runtime| {
        if runtime.timer {
            unsafe { KillTimer(hwnd, IDLE_TIMER); }
        }
        *runtime = Runtime::default();
        Ok(())
    });
}

pub fn idle() {
    run(|runtime| {
        if !runtime.timer { return Ok(()); }
        let Ok(sample) = (unsafe { policy_input::observation() }) else { return Ok(()) };
        let saved = shell_state::load_from_env();
        if owner(&saved).is_none() && sample.0.wrapping_sub(sample.1) < u32::from(saved.desktop_icons_idle_seconds) * 1000 {
            return Ok(());
        }
        let Some((_, list)) = win_impl::find_desktop_shell_handles() else { return Ok(()) };
        let hidden = unsafe { IsWindowVisible(list) == 0 };
        if let Some(request) = idle_action(&saved, list as u64, hidden, sample) {
            apply(request)?;
        }
        Ok(())
    });
}

pub fn click(time: usize, packed: isize) {
    run(|runtime| unsafe {
        if runtime.observer.is_none() { return Ok(()); }
        let Some((view, list)) = win_impl::find_desktop_shell_handles() else {
            runtime.clicks = Policy::default();
            return Ok(());
        };
        let left = packed as i32;
        let top = ((packed as u64) >> 32) as i32;
        let initialized = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let blank = policy_input::hit_view(view, list, left, top).unwrap_or(false);
        if initialized { CoUninitialize(); }
        let prefs = Preferences { enabled: true, blank_double_click: true, ..Preferences::default() };
        if runtime.clicks.press(&prefs, view as u64, blank, left, top, time as u32,
            GetDoubleClickTime(), GetSystemMetrics(SM_CXDOUBLECLK) / 2, GetSystemMetrics(SM_CYDOUBLECLK) / 2) {
            let saved = shell_state::load_from_env();
            if saved.desktop_icons_double_click && owner(&saved) != Some(IconHideSource::Organizer) {
                super::toggle_desktop_icons()?;
            }
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use IconHideSource::{Idle, Manual, Organizer};

    #[test]
    fn missing_disk_owner_uses_only_this_sessions_matching_list() {
        let mut saved = ShellState { desktop_icons_manual_hidden: true, ..Default::default() };
        let live = Some(OwnedIcons { list: 12, source: Organizer, system_hidden: Some(false) });
        assert_eq!(effective_owner(&saved, None, 12), None);
        assert_eq!(effective_owner(&saved, live, 9), None);
        assert_eq!(effective_owner(&saved, live, 12), Some(Organizer));
        saved.owned_desktop_icons_original_hidden = Some(true);
        assert_eq!(effective_owner(&saved, live, 12), None);
        saved.owned_desktop_icons_original_hidden = Some(false);
        assert_eq!(effective_owner(&saved, None, 18), Some(Manual));
    }

    #[test]
    fn restore_only_syncs_a_known_visible_windows_preference_unless_explicit() {
        for original in [None, Some(true), Some(false)] {
            assert!(sync_visible_preference(Request::Show, original));
            assert!(!sync_visible_preference(Request::Hide(Manual), original));
            assert_eq!(sync_visible_preference(Request::Release(None), original), original == Some(false));
        }
    }

    #[test]
    fn both_styles_wait_for_idle_and_only_restore_their_own_hide() {
        for style in ["fusion", "macos"] {
            let mut saved = ShellState {
                desktop_style: style.into(),
                desktop_icons_auto_hide: true,
                desktop_icons_idle_seconds: 5,
                ..ShellState::default()
            };
            assert!(idle_action(&saved, 7, false, (5_009, 10, false)).is_none());
            assert!(idle_action(&saved, 7, false, (5_010, 10, true)).is_none());
            assert!(idle_action(&saved, 7, true, (5_010, 10, false)).is_none());
            let request = idle_action(&saved, 7, false, (5_010, 10, false)).unwrap();
            let (hidden, source) = transition(request, false, None, 7).unwrap();
            assert!(hidden);
            saved.owned_desktop_icons_original_hidden = Some(false);
            saved.desktop_icons_hide_source = source.unwrap();
            assert!(idle_action(&saved, 7, true, (5_310, 10, false)).is_none());
            let restore = idle_action(&saved, 7, true, (5_310, 5_200, false)).unwrap();
            assert_eq!(transition(restore, true, source, 7), Some((false, None)));
            assert_eq!(transition(restore, true, source, 8), Some((true, None)));
            for other in [Manual, Organizer] {
                assert_eq!(transition(restore, true, Some(other), 7), None);
                let mut changed = saved.clone();
                changed.desktop_icons_hide_source = other;
                assert!(idle_action(&changed, 7, true, (5_310, 5_200, false)).is_none());
            }
            saved.desktop_icons_auto_hide = false;
            assert!(matches!(idle_action(&saved, 7, true, (5_310, 10, false)), Some(Request::Release(_))));
        }
    }

    #[test]
    fn organizer_never_claims_original_or_manual_hiding() {
        assert_eq!(transition(Request::Hide(Organizer), true, None, 7), None);
        assert_eq!(transition(Request::Hide(Organizer), true, Some(Manual), 7), None);
        let idle = Idle { list: 7, input: 10 };
        assert_eq!(transition(Request::Hide(Organizer), true, Some(idle), 7), Some((true, Some(Organizer))));
        let close = Request::Release(Some(Organizer));
        assert_eq!(transition(close, true, Some(Manual), 7), None);
        assert_eq!(transition(close, true, Some(Organizer), 7), Some((false, None)));
    }

    #[test]
    fn blank_double_click_ignores_icons_and_consumes_each_pair_once() {
        let saved = ShellState { desktop_icons_double_click: true, ..ShellState::default() };
        let prefs = preferences(&saved);
        let mut policy = Policy::default();
        let mut press = |blank, time| policy.press(&prefs, 7, blank, -180, 50, time, 500, 2, 2);
        assert!(!press(true, 200));
        assert!(!press(false, 220));
        assert!(!press(true, 240));
        assert!(press(true, 260));
        assert!(!press(true, 280));
        assert!(!press(true, 900));
    }
}
