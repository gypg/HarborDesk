mod provider;

use super::*;
use harbor_activity_island::MusicAction;
use harbor_app_preferences::tr;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
};
use windows::Win32::UI::Accessibility::{UiaClientsAreListening, UiaRootObjectId};

pub(super) const WAKE: u32 = WM_APP + 0x412;
static GENERATION: AtomicU32 = AtomicU32::new(1);

thread_local! {
    static TREE: RefCell<Option<Arc<Tree>>> = const { RefCell::new(None) };
}

#[derive(PartialEq)]
struct Control {
    name: String,
    bounds: WinRect,
    hit: Hit,
}

impl Control {
    fn focus_target(&self) -> Option<WindowTarget> {
        match self.hit {
            Hit::Window(target, Action::Activate) => Some(target),
            _ => None,
        }
    }

    fn available(&self) -> bool {
        match self.hit {
            Hit::Page(_) => true,
            Hit::Window(target, _) | Hit::Media(target, ..) => target.is_current(),
        }
    }
}

struct Snapshot {
    generation: u32,
    name: String,
    controls: Vec<Control>,
    interactive: bool,
    focus: Option<usize>,
}

impl Snapshot {
    fn new(gallery: &Gallery, focused: bool) -> Self {
        let layout = &gallery.layout;
        let language = gallery.source.language;
        let nav = gallery.navigation.as_ref();
        let title = if nav.is_some() {
            tr(language, "窗口总览", "視窗總覽", "Window overview")
        } else {
            tr(language, "窗口预览", "視窗預覽", "Window preview")
        };
        let mut name = format!(
            "{title} · {} · {} / {}",
            gallery.source.windows.len(),
            layout.page + 1,
            layout.pages
        );
        if let Some(nav) = nav.filter(|nav| !nav.query.is_empty()) {
            name.push_str(" · ");
            name.push_str(&nav.query);
        }
        let mut controls = Vec::new();
        for (index, &card) in layout.cards.iter().enumerate() {
            let window = &gallery.source.windows[layout.first + index];
            let status = if window.minimized {
                tr(language, "已最小化", "已最小化", "Minimized")
            } else {
                tr(language, "未最小化", "未最小化", "Not minimized")
            };
            let subject = format!("{} · {} · {status}", window.program, window.title);
            let row = gallery
                .playback
                .row(window.target, card, layout.anchor.scale);
            let mut bounds = card;
            if let Some(row) = &row {
                bounds.bottom -= row.height + 2;
            }
            let switch = tr(language, "切换到窗口", "切換到視窗", "Switch to window");
            let shortcut = if nav.is_some() {
                format!(" · F{}", index + 1)
            } else {
                String::new()
            };
            controls.push(Control {
                name: format!("{subject} · {switch}{shortcut}"),
                bounds,
                hit: Hit::Window(window.target, Action::Activate),
            });
            let media = row.iter().flat_map(playback::Row::buttons);
            for (hit, bounds) in layout.window_buttons(card, window).into_iter().chain(media) {
                let action = match hit {
                    Hit::Window(_, Action::Minimize) => {
                        tr(language, "最小化", "最小化", "Minimize")
                    }
                    Hit::Window(_, Action::Restore) => tr(language, "还原", "還原", "Restore"),
                    Hit::Window(_, Action::Close) => {
                        tr(language, "关闭窗口", "關閉視窗", "Close window")
                    }
                    Hit::Media(_, _, MusicAction::Previous) => {
                        tr(language, "上一曲", "上一首", "Previous track")
                    }
                    Hit::Media(_, _, MusicAction::Pause) => tr(language, "暂停", "暫停", "Pause"),
                    Hit::Media(_, _, MusicAction::Resume) => tr(language, "播放", "播放", "Play"),
                    Hit::Media(_, _, MusicAction::Next) => {
                        tr(language, "下一曲", "下一首", "Next track")
                    }
                    _ => continue,
                };
                controls.push(Control {
                    name: format!("{action} · {subject}"),
                    bounds,
                    hit,
                });
            }
        }
        for (hit, bounds) in layout.page_buttons() {
            let label = if matches!(hit, Hit::Page(page) if page < layout.page) {
                tr(language, "上一页", "上一頁", "Previous page")
            } else {
                tr(language, "下一页", "下一頁", "Next page")
            };
            controls.push(Control {
                name: label.into(),
                bounds,
                hit,
            });
        }
        let focus = nav
            .filter(|_| focused)
            .and_then(|nav| nav.selected)
            .and_then(|selected| {
                controls
                    .iter()
                    .position(|control| control.focus_target() == Some(selected))
            });
        Self {
            generation: 0,
            name,
            controls,
            interactive: nav.is_some(),
            focus,
        }
    }
}

struct Request {
    generation: u32,
    index: Option<usize>,
    focus: bool,
}

struct Tree {
    hwnd: HWND,
    current: Mutex<Option<Arc<Snapshot>>>,
    requests: Mutex<VecDeque<Request>>,
}

impl Tree {
    fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.current.lock().ok()?.clone()
    }

    fn post(&self, request: Request) -> bool {
        let Ok(mut pending) = self.requests.lock() else {
            return false;
        };
        if pending.len() >= 32 || unsafe { PostMessageW(self.hwnd, WAKE, 0, 0) } == 0 {
            return false;
        }
        pending.push_back(request);
        true
    }
}

unsafe fn publish(hwnd: HWND, requested: bool) -> Option<Arc<Tree>> {
    let existing = TREE.with_borrow(Clone::clone);
    if !requested && existing.is_none() && !UiaClientsAreListening().as_bool() {
        return None;
    }
    let mut next = STATE.with(|cell| {
        let state = cell.try_borrow().ok()?;
        if state.hwnd != hwnd {
            return None;
        }
        Some(Snapshot::new(state.gallery.as_ref()?, GetFocus() == hwnd))
    })?;
    let tree = existing.unwrap_or_else(|| {
        let tree = Arc::new(Tree {
            hwnd,
            current: Mutex::default(),
            requests: Mutex::default(),
        });
        TREE.with_borrow_mut(|slot| *slot = Some(tree.clone()));
        tree
    });
    let previous = tree.snapshot();
    let unchanged = previous
        .as_ref()
        .filter(|old| old.name == next.name && old.controls == next.controls);
    let new_focus = next
        .focus
        .filter(|_| unchanged.is_none_or(|old| old.focus != next.focus));
    next.generation = unchanged.map_or_else(
        || GENERATION.fetch_add(1, Ordering::Relaxed),
        |old| old.generation,
    );
    let changed = previous.is_some() && unchanged.is_none();
    *tree.current.lock().ok()? = Some(Arc::new(next));
    if !requested && (changed || new_focus.is_some()) && UiaClientsAreListening().as_bool() {
        provider::notify(&tree, changed, new_focus);
    }
    Some(tree)
}

pub(super) unsafe fn changed(hwnd: HWND) {
    publish(hwnd, false);
}

pub(super) unsafe fn answer(hwnd: HWND, param: WPARAM, position: LPARAM) -> Option<LRESULT> {
    if position as i32 != UiaRootObjectId {
        return None;
    }
    Some(provider::answer(publish(hwnd, true)?, param, position))
}

pub(super) unsafe fn retire(hwnd: HWND) {
    if let Some(tree) = TREE.with_borrow_mut(Option::take) {
        if let Ok(mut current) = tree.current.lock() {
            *current = None;
        }
        provider::disconnect(hwnd);
    }
}

pub(super) unsafe fn dispatch(hwnd: HWND) {
    let Some(tree) = TREE.with_borrow(Clone::clone) else {
        return;
    };
    let Some(request) = tree
        .requests
        .lock()
        .ok()
        .and_then(|mut pending| pending.pop_front())
    else {
        return;
    };
    let Some(page) = tree
        .snapshot()
        .filter(|page| page.generation == request.generation)
    else {
        return;
    };
    if tree.hwnd != hwnd
        || IsWindowVisible(hwnd) == 0
        || GetCapture() == hwnd
        || overview::composing()
    {
        return;
    }
    let control = request.index.and_then(|index| page.controls.get(index));
    if control.is_some_and(|control| !control.available()) {
        return;
    }
    if request.focus {
        if !page.interactive {
            return;
        }
        if let Some(target) = control.and_then(Control::focus_target) {
            STATE.with_borrow_mut(|state| {
                if let Some(gallery) = &mut state.gallery {
                    if let Some(nav) = &mut gallery.navigation {
                        nav.selected = Some(target);
                        gallery.hover = None;
                    }
                }
            });
        }
        SetFocus(hwnd);
        changed(hwnd);
        InvalidateRect(hwnd, null(), 0);
    } else if let Some(control) = control {
        perform(hwnd, control.hit);
    }
}
