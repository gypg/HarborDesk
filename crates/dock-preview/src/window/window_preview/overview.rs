use super::*;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Input::Ime::{
    ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow, CFS_POINT, COMPOSITIONFORM,
};

pub(super) const TIMER: usize = 8241;

pub(super) struct Navigation {
    original: Option<WindowTarget>,
    pub selected: Option<WindowTarget>,
    pub all: Vec<AppWindow>,
    input: Vec<u16>,
    pub query: String,
    composing: bool,
}

impl Navigation {
    fn filtered(&self) -> Vec<AppWindow> {
        let query = self.query.to_lowercase();
        if query.trim().is_empty() {
            return self.all.clone();
        }
        self.all
            .iter()
            .filter(|window| {
                let title = window.title.to_lowercase();
                query
                    .split_whitespace()
                    .all(|part| title.contains(part) || window.program.contains(part))
            })
            .cloned()
            .collect()
    }

    fn edit(&mut self, unit: Option<u16>) -> bool {
        match unit {
            Some(8) => {
                if self
                    .input
                    .pop()
                    .is_some_and(|last| (0xdc00..=0xdfff).contains(&last))
                {
                    self.input.pop();
                }
            }
            Some(127) => self.input.clear(),
            Some(unit) if unit >= 32 && self.input.len() < 128 => self.input.push(unit),
            Some(_) => return false,
            None => {}
        }
        if self.composing {
            return false;
        }
        let Ok(text) = String::from_utf16(&self.input) else {
            return false;
        };
        if self.query == text {
            return false;
        }
        self.query = text;
        true
    }
}

pub(super) fn composing() -> bool {
    STATE.with(|cell| {
        cell.try_borrow().is_ok_and(|state| {
            state
                .gallery
                .as_ref()
                .and_then(|gallery| gallery.navigation.as_ref())
                .is_some_and(|nav| nav.composing)
        })
    })
}

pub(super) unsafe fn composition(hwnd: HWND, start: bool) {
    STATE.with(|cell| {
        if let Some(nav) = cell
            .borrow_mut()
            .gallery
            .as_mut()
            .and_then(|gallery| gallery.navigation.as_mut())
        {
            nav.composing = start;
        }
    });
    if start {
        let context = ImmGetContext(hwnd);
        if context != 0 {
            let form = COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: POINT {
                    x: 24,
                    y: GetDpiForWindow(hwnd) as i32 / 3,
                },
                rcArea: zeroed(),
            };
            ImmSetCompositionWindow(context, &form);
            ImmReleaseContext(hwnd, context);
        }
    } else {
        edit(hwnd, None);
    }
}

pub(super) unsafe fn edit(hwnd: HWND, unit: Option<u16>) {
    let changed = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let gallery = state.gallery.as_mut()?;
        let nav = gallery.navigation.as_mut()?;
        if !nav.edit(unit) {
            return None;
        }
        let windows = nav.filtered();
        nav.selected = windows.first().map(|window| window.target);
        let rebuild = windows != gallery.source.windows || gallery.layout.page != 0;
        if rebuild {
            gallery.set_layout(Layout::grid(gallery.layout.anchor, windows.len(), 0)?);
            gallery.source.windows = windows;
        }
        gallery.pressed = None;
        Some(rebuild)
    });
    if let Some(rebuild) = changed {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        if rebuild {
            update_frame(hwnd, true);
        } else {
            accessibility::changed(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
    }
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
    let navigation = Navigation {
        original,
        selected,
        all: windows.clone(),
        input: Vec::new(),
        query: String::new(),
        composing: false,
    };
    let source = Source {
        item: 0,
        key: String::new(),
        windows,
        language,
        reduced,
    };
    let gallery = Gallery::new(hwnd, source, layout, Some(navigation));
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
        windows.sort_by_cached_key(|window| {
            nav.all
                .iter()
                .position(|old| old.target == window.target)
                .unwrap_or(usize::MAX)
        });
        nav.all = windows;
        let windows = nav.filtered();
        let previous = &gallery.source.windows;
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
            accessibility::changed(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
        Some((false, false)) => {}
        None => dismiss(),
    }
}

pub(super) unsafe fn key(hwnd: HWND, key: u16) {
    if composing() {
        return;
    }
    if key == VK_ESCAPE {
        dismiss();
        return;
    }
    let number = match key {
        VK_F1..=VK_F12 => Some(key - VK_F1),
        VK_1..=VK_9 if GetKeyState(VK_CONTROL as i32) < 0 => Some(key - VK_1),
        _ => None,
    };
    if number.is_some() || key == VK_RETURN || key == VK_SPACE {
        let target = STATE.with(|cell| {
            let state = cell.borrow();
            let gallery = state.gallery.as_ref()?;
            let nav = gallery.navigation.as_ref()?;
            if key == VK_SPACE && !nav.query.is_empty() {
                return None;
            }
            if let Some(index) = number {
                gallery.layout.cards.get(index as usize)?;
                return Some(
                    gallery
                        .source
                        .windows
                        .get(gallery.layout.first + index as usize)?
                        .target,
                );
            }
            nav.selected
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
            accessibility::changed(hwnd);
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
