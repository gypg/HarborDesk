use super::*;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};

pub(super) const TIMER: usize = 8241;

pub(super) struct Navigation {
    original: Option<WindowTarget>,
    pub selected: Option<WindowTarget>,
}

pub(super) fn active() -> bool {
    STATE.with(|cell| {
        cell.try_borrow().is_ok_and(|state| {
            state
                .gallery
                .as_ref()
                .is_some_and(|gallery| gallery.navigation.is_some())
        })
    })
}

unsafe fn monitor_anchor(monitor: HMONITOR, macos: bool) -> Option<Anchor> {
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return None;
    }
    let (mut horizontal, mut vertical) = (96, 96);
    GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut horizontal, &mut vertical);
    Some(Anchor {
        work: rect(info.rcWork),
        icon: WinRect::default(),
        scale: horizontal.max(96) as f32 / 96.0,
        edge: Edge::Bottom,
        macos,
    })
}

pub(in crate::window) unsafe fn toggle_overview() {
    if active() {
        dismiss();
        return;
    }
    let settings = with(|ui| {
        (
            ui.macos_style,
            ui.prefs.language,
            ui.reduced || ui.policy.pause_background_effects,
        )
    });
    if let Some((macos, language, reduced)) = settings {
        show(macos, language, reduced);
    }
}

pub(super) unsafe fn show(macos: bool, language: Language, reduced: bool) -> bool {
    let original = WindowTarget::capture(GetForegroundWindow())
        .or_else(|| WindowTarget::capture(GetActiveWindow()));
    let monitor = MonitorFromWindow(
        original.map_or(0, |target| target.hwnd),
        MONITOR_DEFAULTTOPRIMARY,
    );
    let Some(anchor) = monitor_anchor(monitor, macos) else {
        return false;
    };
    hide();
    crate::window::hover_label::hide();
    let windows = running_apps::overview_windows();
    let Some(layout) = Layout::grid(anchor, windows.len(), 0) else {
        return false;
    };
    let hwnd = ensure_window(0, true);
    if hwnd == 0 {
        return false;
    }
    let selected = windows.first().map(|window| window.target);
    let source = Source {
        item: 0,
        key: String::new(),
        windows,
        language,
        reduced,
    };
    let gallery = Gallery::new(
        hwnd,
        source,
        layout,
        Some(Navigation { original, selected }),
    );
    STATE.with(|cell| cell.borrow_mut().gallery = Some(gallery));
    update_frame(hwnd, true);
    SetForegroundWindow(hwnd);
    SetActiveWindow(hwnd);
    SetFocus(hwnd);
    SetTimer(hwnd, TIMER, REFRESH_INTERVAL.as_millis() as u32, None);
    true
}

pub(super) unsafe fn dismiss() {
    let original = STATE.with(|cell| {
        cell.borrow()
            .gallery
            .as_ref()?
            .navigation
            .as_ref()?
            .original
    });
    hide();
    if let Some(target) = original {
        running_apps::focus_window(target);
    }
}

pub(super) unsafe fn refresh(hwnd: HWND) {
    if !active() {
        return;
    }
    let mut windows = running_apps::overview_windows();
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let changes = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let gallery = state.gallery.as_mut()?;
        let nav = gallery.navigation.as_mut()?;
        let anchor = monitor_anchor(monitor, gallery.layout.anchor.macos)?;
        let previous = &gallery.source.windows;
        windows.sort_by_cached_key(|window| {
            previous
                .iter()
                .position(|old| old.target == window.target)
                .unwrap_or(usize::MAX)
        });
        let relayout = anchor != gallery.layout.anchor
            || previous
                .iter()
                .map(|entry| entry.target)
                .ne(windows.iter().map(|entry| entry.target));
        let repaint = *previous != windows;
        if relayout {
            let index = windows
                .iter()
                .position(|entry| Some(entry.target) == nav.selected);
            if index.is_none() {
                nav.selected = None;
            }
            let mut layout = Layout::grid(anchor, windows.len(), gallery.layout.page)?;
            if let Some(page) = index
                .map(|slot| slot / layout.capacity)
                .filter(|page| *page != layout.page)
            {
                layout = Layout::grid(anchor, windows.len(), page)?;
            }
            gallery.set_layout(layout);
        }
        gallery.source.windows = windows;
        let live_changed = !relayout && gallery.update_thumbnails(hwnd, 255);
        Some((relayout, repaint || live_changed))
    });
    match changes {
        Some((true, _)) => {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            update_frame(hwnd, true);
        }
        Some((false, true)) => {
            InvalidateRect(hwnd, null(), 0);
        }
        Some((false, false)) => {}
        None => dismiss(),
    }
}

pub(super) unsafe fn key(hwnd: HWND, key: u16) {
    if key == VK_ESCAPE {
        dismiss();
        return;
    }
    if key == VK_RETURN || key == VK_SPACE {
        let target = STATE.with(|cell| {
            cell.borrow()
                .gallery
                .as_ref()?
                .navigation
                .as_ref()?
                .selected
        });
        if let Some(target) = target {
            perform(hwnd, Hit::Window(target, Action::Activate));
        }
        return;
    }
    let moved = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let gallery = state.gallery.as_mut()?;
        let nav = gallery.navigation.as_mut()?;
        let layout = &gallery.layout;
        let windows = &gallery.source.windows;
        let last = windows.len().checked_sub(1)?;
        let current = windows
            .iter()
            .position(|entry| Some(entry.target) == nav.selected);
        let index = current.unwrap_or(layout.first);
        let next = match key {
            VK_HOME => 0,
            VK_END => last,
            VK_PRIOR => index.saturating_sub(layout.capacity),
            VK_NEXT => (index + layout.capacity).min(last),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_TAB if current.is_none() => index,
            VK_UP => index.saturating_sub(layout.columns),
            VK_DOWN => (index + layout.columns).min(last),
            VK_LEFT => index.saturating_sub(1),
            VK_RIGHT => (index + 1).min(last),
            VK_TAB if GetKeyState(VK_SHIFT as i32) < 0 => index.checked_sub(1).unwrap_or(last),
            VK_TAB => (index + 1) % windows.len(),
            _ => return None,
        };
        nav.selected = Some(windows[next].target);
        gallery.pressed = None;
        gallery.hover = None;
        let page = next / layout.capacity;
        let relayout = page != layout.page;
        if relayout {
            gallery.set_layout(Layout::grid(layout.anchor, windows.len(), page)?);
        }
        Some(relayout)
    });
    if let Some(relayout) = moved {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        if relayout {
            update_frame(hwnd, true);
        } else {
            InvalidateRect(hwnd, null(), 0);
        }
    }
}

pub(crate) fn run_standalone() -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let macos = harbor_app_preferences::shell_state::load_from_env().desktop_style == "macos";
        let prefs = harbor_app_preferences::load_from_env();
        if !show(macos, prefs.language, true) {
            return Err("无法在当前屏幕打开窗口总览".into());
        }
        let mut message: MSG = zeroed();
        while active() && GetMessageW(&mut message, 0, 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        destroy();
        Ok(())
    }
}
