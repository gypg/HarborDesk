use super::{
    close_submenu,
    interaction::{EscapeEdge, FocusTarget, HoverDecision, HoverIntent, MenuFocus, PaneKind, ScreenPoint, ScreenRect},
    menu_accessibility::{self as accessibility, Node, PaneSnapshot, RequestAction, RowKind, RowSnapshot, Snapshot, Tree},
    open_submenu, paint_pane, Entry, MenuSession, Pane,
};
use std::{mem::zeroed, sync::{Arc, Mutex}, time::Instant};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::ClientToScreen,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

static NEXT_SESSION: Mutex<u64> = Mutex::new(1);

pub(super) struct Wire {
    focus: MenuFocus,
    intent: HoverIntent,
    escape: EscapeEdge,
    input: InputOwner,
    tree: Arc<Tree>,
    session_id: u64,
    started: Instant,
    last_pointer: Option<ScreenPoint>,
    semantic: bool,
    closing: bool,
    next_tick_ms: u64,
}

struct InputOwner {
    owner: HWND,
    root: HWND,
    previous_focus: HWND,
    foreground: HWND,
    acquired: bool,
    active: bool,
}

impl InputOwner {
    unsafe fn active_root() -> HWND {
        #[cfg(feature = "content-qa")]
        if super::menu_check_qa::armed() { return GetActiveWindow(); }
        GetForegroundWindow()
    }

    unsafe fn new(owner: HWND) -> Self {
        let root = GetAncestor(owner, GA_ROOT);
        let previous_focus = GetFocus();
        let same_thread = GetWindowThreadProcessId(owner, std::ptr::null_mut()) == GetCurrentThreadId();
        let can_activate = same_thread && root != 0
            && GetWindowLongPtrW(owner, GWL_EXSTYLE) & WS_EX_NOACTIVATE as isize == 0
            && GetWindowLongPtrW(root, GWL_EXSTYLE) & WS_EX_NOACTIVATE as isize == 0;
        if can_activate {
            if Self::active_root() != root {
                SetForegroundWindow(root);
            }
            if Self::active_root() == root {
                SetFocus(owner);
            }
        }
        let mut input = Self {
            owner, root, previous_focus, foreground: Self::active_root(), acquired: false, active: false,
        };
        input.active = same_thread && input.owns_input();
        input.acquired = input.active;
        input
    }

    unsafe fn owns_input(&self) -> bool {
        let focus = GetFocus();
        self.root != 0 && Self::active_root() == self.root
            && (focus == self.owner || IsChild(self.owner, focus) != 0)
    }

    unsafe fn refresh(&mut self) -> bool {
        let active = self.owns_input();
        let lost = IsWindow(self.owner) == 0 || self.acquired && !active
            || !self.acquired && Self::active_root() != self.foreground && !active;
        self.active = active;
        self.acquired |= active;
        !lost
    }

    unsafe fn restore(&self) {
        if self.acquired && Self::active_root() == self.root && IsWindow(self.previous_focus) != 0
            && (self.previous_focus == self.root || IsChild(self.root, self.previous_focus) != 0)
            && GetWindowThreadProcessId(self.previous_focus, std::ptr::null_mut()) == GetCurrentThreadId()
        {
            SetFocus(self.previous_focus);
        }
    }
}

impl Wire {
    pub(super) unsafe fn new(owner: HWND, hwnd: HWND, entries: &[Entry]) -> Self {
        let session_id = {
            let mut next = NEXT_SESSION.lock().expect("menu session counter poisoned");
            let session_id = *next;
            *next = next.checked_add(1).expect("menu session counter exhausted");
            session_id
        };
        let mut escape = EscapeEdge::default();
        escape.observe(GetAsyncKeyState(VK_ESCAPE as i32) < 0);
        Self {
            focus: MenuFocus::new(session_id, entries.iter().map(Entry::interactive).collect()),
            intent: HoverIntent::default(), escape, input: InputOwner::new(owner),
            tree: Tree::new(owner, hwnd), session_id, started: Instant::now(),
            last_pointer: cursor(), semantic: true, closing: false, next_tick_ms: 0,
        }
    }
}

unsafe fn cursor() -> Option<ScreenPoint> {
    #[cfg(feature = "content-qa")]
    if let Some(point) = super::menu_check_qa::cursor() { return Some(point); }
    let mut point: POINT = zeroed();
    (GetCursorPos(&mut point) != 0).then_some(ScreenPoint { horizontal: point.x, vertical: point.y })
}

fn screen_rect(bounds: RECT) -> ScreenRect {
    ScreenRect { left: bounds.left, top: bounds.top, right: bounds.right, bottom: bounds.bottom }
}

fn now_ms(session: &MenuSession) -> u64 {
    session.wire.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

pub(super) fn hover(session: &MenuSession, pane: PaneKind) -> Option<usize> {
    if session.wire.semantic {
        session.wire.focus.focused().filter(|target| target.pane == pane).map(|target| target.row)
    } else {
        match pane {
            PaneKind::Root => session.root.hover,
            PaneKind::Child => session.sub.as_ref().and_then(|(_, child)| child.hover),
        }
    }
}

fn pane_snapshot(session: &MenuSession, pane: &Pane, kind: PaneKind) -> PaneSnapshot {
    let rows = pane.entries.iter().enumerate().map(|(row, entry)| {
        let bounds = pane.row_screen_rect(row, session.scale);
        let (name, role, checked) = match entry {
            Entry::Header(label) => (label.clone(), RowKind::Header, false),
            Entry::Separator => (String::new(), RowKind::Separator, false),
            Entry::Action { label, checked, .. } => (label.clone(), RowKind::Action, *checked),
            Entry::Submenu { label, .. } => (label.clone(), RowKind::Submenu, false),
        };
        RowSnapshot {
            name, role, checked, bounds, enabled: entry.interactive(),
            expanded: kind == PaneKind::Root && session.sub.as_ref().is_some_and(|(parent, _)| *parent == row),
            token: session.wire.focus.token_for(FocusTarget { pane: kind, row }),
        }
    }).collect();
    PaneSnapshot { hwnd: pane.hwnd, bounds: screen_rect(pane.card_screen_rect(session.scale)), rows }
}

pub(super) unsafe fn publish(session: &MenuSession) {
    if session.wire.closing || session.done {
        return;
    }
    let mut owner_bounds: RECT = zeroed();
    GetWindowRect(session.wire.input.owner, &mut owner_bounds);
    let owner_bounds = screen_rect(owner_bounds);
    let input_active = session.wire.input.owns_input();
    let focus = session.wire.focus.focused();
    let generation = session.wire.focus.generation();
    if session.wire.tree.snapshot().is_ok_and(|page| {
        page.generation == generation && page.focus == focus
            && page.input_active == input_active && page.owner_bounds == owner_bounds
    }) {
        return;
    }
    let snapshot = Snapshot {
        session_id: session.wire.session_id, generation,
        name: session.root.entries.iter().find_map(|entry| match entry {
            Entry::Header(label) => Some(label.clone()), _ => None,
        }).unwrap_or_else(|| "HarborDock".into()),
        owner_bounds, input_active, focus, root: pane_snapshot(session, &session.root, PaneKind::Root),
        child: session.sub.as_ref().map(|(_, pane)| pane_snapshot(session, pane, PaneKind::Child)),
        parent_row: session.sub.as_ref().map(|(parent, _)| *parent),
    };
    session.wire.tree.publish(snapshot);
}

pub(super) unsafe fn begin(session: &MenuSession) {
    accessibility::install(session.wire.tree.clone());
    publish(session);
}

pub(super) unsafe fn finish(session: &mut MenuSession) {
    session.wire.closing = true;
    session.wire.intent.cancel();
    session.wire.tree.retire();
    session.wire.input.restore();
}

pub(super) unsafe fn child_closed(session: &mut MenuSession, hwnd: HWND) {
    session.wire.intent.cancel();
    session.wire.focus.close_child();
    if !session.wire.closing {
        session.wire.tree.retire_child(hwnd);
        publish(session);
    }
}

pub(super) fn child_opened(session: &mut MenuSession, parent: usize) {
    session.wire.intent.cancel();
    if let Some((_, pane)) = &session.sub {
        session.wire.focus.child_opened(parent, pane.entries.iter().map(Entry::interactive).collect(), false);
    }
}

unsafe fn repaint(session: &MenuSession) {
    paint_pane(session, false);
    paint_pane(session, true);
}

fn highlights(session: &MenuSession) -> (Option<usize>, Option<usize>) {
    (hover(session, PaneKind::Root), hover(session, PaneKind::Child))
}

unsafe fn pointer(session: &mut MenuSession, kind: PaneKind, point: ScreenPoint, forced: bool) {
    if !forced && session.wire.last_pointer == Some(point) {
        return;
    }
    let previous = highlights(session);
    let generation = session.wire.focus.generation();
    session.wire.last_pointer = Some(point);
    session.wire.semantic = false;
    if kind == PaneKind::Child {
        session.wire.intent.cancel();
        if let Some((_, pane)) = &mut session.sub {
            let raw = pane.hit(point.horizontal - pane.screen_x, point.vertical - pane.screen_y, session.scale);
            pane.hover = raw;
            if let Some(row) = raw {
                session.wire.focus.set_focus(FocusTarget { pane: kind, row });
            }
        }
    } else {
        let raw = session.root.hit(point.horizontal - session.root.screen_x, point.vertical - session.root.screen_y, session.scale);
        if let Some((parent, pane)) = &session.sub {
            if raw == Some(*parent) {
                session.wire.intent.arm(*parent, point, screen_rect(pane.card_screen_rect(session.scale)));
            }
        }
        let elapsed = now_ms(session);
        if session.wire.intent.consider(raw, point, elapsed) == HoverDecision::RetainSubmenu {
            return;
        }
        session.root.hover = raw;
        if let Some(row) = raw {
            if matches!(session.root.entries.get(row), Some(Entry::Submenu { .. })) {
                open_submenu(session, row, GetModuleHandleW(std::ptr::null()), session.root.hwnd);
                if let Some((parent, pane)) = &session.sub {
                    session.wire.intent.arm(*parent, point, screen_rect(pane.card_screen_rect(session.scale)));
                }
            } else {
                close_submenu(session);
            }
            session.wire.focus.set_focus(FocusTarget { pane: kind, row });
        }
    }
    if generation != session.wire.focus.generation() {
        if session.sub.is_none() { paint_pane(session, false); }
    } else {
        let current = highlights(session);
        if previous.0 != current.0 { paint_pane(session, false); }
        if previous.1 != current.1 { paint_pane(session, true); }
    }
}

unsafe fn track_leave(hwnd: HWND) {
    #[cfg(feature = "content-qa")]
    if super::menu_check_qa::armed() { return; }
    let mut tracking = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0,
    };
    TrackMouseEvent(&mut tracking);
}

pub(super) unsafe fn mouse_move(session: &mut MenuSession, hwnd: HWND, position: LPARAM) {
    track_leave(hwnd);
    let mut point = POINT { x: position as i16 as i32, y: (position >> 16) as i16 as i32 };
    if ClientToScreen(hwnd, &mut point) != 0 {
        let kind = if hwnd == session.root.hwnd { PaneKind::Root } else { PaneKind::Child };
        pointer(session, kind, ScreenPoint { horizontal: point.x, vertical: point.y }, false);
    }
}

pub(super) unsafe fn leave(session: &mut MenuSession, hwnd: HWND) {
    let child = hwnd != session.root.hwnd;
    let previous = if child {
        session.sub.as_mut().and_then(|(_, pane)| pane.hover.take())
    } else {
        session.root.hover.take()
    };
    if previous.is_some() && !session.wire.semantic { paint_pane(session, child); }
}

pub(super) unsafe fn set_cursor(session: &MenuSession, hwnd: HWND) {
    let raw = cursor().and_then(|point| {
        let pane = if hwnd == session.root.hwnd { Some(&session.root) }
            else { session.sub.as_ref().map(|(_, pane)| pane) }?;
        pane.hit(point.horizontal - pane.screen_x, point.vertical - pane.screen_y, session.scale)
    });
    SetCursor(LoadCursorW(0, if raw.is_some() { IDC_HAND } else { IDC_ARROW }));
}

unsafe fn select(session: &mut MenuSession, target: FocusTarget) {
    if target.pane == PaneKind::Root && session.sub.as_ref().is_some_and(|(parent, _)| *parent != target.row) {
        close_submenu(session);
    }
    session.wire.focus.set_focus(target);
}

unsafe fn activate(session: &mut MenuSession, target: FocusTarget, enter_child: bool) {
    let entry = match target.pane {
        PaneKind::Root => session.root.entries.get(target.row),
        PaneKind::Child => session.sub.as_ref().and_then(|(_, pane)| pane.entries.get(target.row)),
    };
    match entry {
        Some(Entry::Action { id, enabled: true, .. }) => {
            session.chosen = *id;
            session.done = true;
        }
        Some(Entry::Submenu { children, .. }) if target.pane == PaneKind::Root && !children.is_empty() => {
            open_submenu(session, target.row, GetModuleHandleW(std::ptr::null()), session.root.hwnd);
            if enter_child && session.sub.as_ref().is_some_and(|(parent, _)| *parent == target.row) {
                session.wire.focus.enter_child();
            }
        }
        _ => {}
    }
}

pub(super) unsafe fn click(session: &mut MenuSession, hwnd: HWND, position: LPARAM) {
    session.wire.intent.cancel();
    let kind = if hwnd == session.root.hwnd { PaneKind::Root } else { PaneKind::Child };
    let pane = if kind == PaneKind::Root { Some(&session.root) }
        else { session.sub.as_ref().map(|(_, pane)| pane) };
    let row = pane.and_then(|pane| pane.hit(position as i16 as i32, (position >> 16) as i16 as i32, session.scale));
    if let Some(row) = row {
        let target = FocusTarget { pane: kind, row };
        activate(session, target, false);
        if session.done { return; }
        select(session, target);
    }
    repaint(session);
}

pub(super) unsafe fn allows_key(session: &MenuSession, message: &MSG) -> bool {
    session.wire.input.owns_input() && (message.hwnd == session.wire.input.owner
        || IsChild(session.wire.input.owner, message.hwnd) != 0 || message.hwnd == session.root.hwnd
        || session.sub.as_ref().is_some_and(|(_, pane)| pane.hwnd == message.hwnd))
}

unsafe fn escape(session: &mut MenuSession) {
    session.wire.intent.cancel();
    session.wire.semantic = true;
    if session.sub.is_some() {
        close_submenu(session);
        paint_pane(session, false);
    } else {
        session.done = true;
    }
}

pub(super) unsafe fn key(session: &mut MenuSession, message: &MSG) -> bool {
    if !matches!(message.message, WM_KEYDOWN | WM_KEYUP) || !allows_key(session, message) {
        return false;
    }
    let key = message.wParam as u16;
    if key == VK_ESCAPE {
        if session.wire.escape.key_event(message.message == WM_KEYDOWN, message.lParam & (1 << 30) != 0) {
            escape(session);
        }
        publish(session);
        return true;
    }
    if message.message != WM_KEYDOWN || !matches!(key, VK_UP | VK_DOWN | VK_RIGHT | VK_LEFT | VK_RETURN) {
        return false;
    }
    session.wire.intent.cancel();
    session.wire.semantic = true;
    match key {
        VK_UP | VK_DOWN => { session.wire.focus.step(key == VK_DOWN); }
        VK_LEFT => close_submenu(session),
        VK_RETURN => {
            if let Some(target) = session.wire.focus.focused() { activate(session, target, true); }
        }
        VK_RIGHT => {
            if let Some(target) = session.wire.focus.focused().filter(|target| target.pane == PaneKind::Root) {
                if matches!(session.root.entries.get(target.row), Some(Entry::Submenu { .. })) {
                    activate(session, target, true);
                }
            }
        }
        _ => {}
    }
    repaint(session);
    publish(session);
    true
}

pub(super) fn maintenance_due(session: &MenuSession) -> bool {
    now_ms(session) >= session.wire.next_tick_ms
}

pub(super) unsafe fn tick(session: &mut MenuSession, dragging: bool, queue_idle: bool) {
    session.wire.next_tick_ms = now_ms(session).saturating_add(16);
    if !session.wire.input.refresh() {
        session.done = true;
        return;
    }
    let held = GetAsyncKeyState(VK_ESCAPE as i32) < 0;
    if queue_idle && dragging && held { session.done = true; return; }
    if queue_idle && session.wire.input.active && session.wire.escape.observe(held) { escape(session); }
    if session.done { return; }
    if session.wire.intent.deadline_reached(now_ms(session)) {
        if let Some(point) = cursor() {
            if session.sub.as_ref().is_some_and(|(_, pane)| screen_rect(pane.card_screen_rect(session.scale)).contains(point)) {
                pointer(session, PaneKind::Child, point, true);
            } else if screen_rect(session.root.card_screen_rect(session.scale)).contains(point) {
                pointer(session, PaneKind::Root, point, true);
            } else {
                session.wire.intent.cancel();
            }
        } else {
            session.wire.intent.cancel();
        }
    }
    for request in session.wire.tree.take_requests() {
        if session.done || !session.wire.input.active || request.generation != session.wire.focus.generation() { continue; }
        session.wire.intent.cancel();
        session.wire.semantic = true;
        if let Some(token) = request.token {
            let Some(target) = session.wire.focus.resolve(token) else { continue; };
            select(session, target);
            match request.action {
                RequestAction::Focus => {}
                RequestAction::Invoke => activate(session, target, false),
                RequestAction::Expand => {
                    if target.pane == PaneKind::Root && matches!(session.root.entries.get(target.row), Some(Entry::Submenu { .. })) {
                        activate(session, target, false);
                    }
                }
                RequestAction::Collapse => {
                    if target.pane == PaneKind::Root && session.sub.as_ref().is_some_and(|(parent, _)| *parent == target.row) {
                        close_submenu(session);
                    }
                }
            }
        } else if request.action == RequestAction::Focus {
            match request.node {
                Node::Pane(PaneKind::Child) => { session.wire.focus.enter_child(); }
                Node::Owner | Node::Pane(PaneKind::Root) => {
                    if let Some(row) = session.root.entries.iter().position(Entry::interactive) {
                        select(session, FocusTarget { pane: PaneKind::Root, row });
                    }
                }
                Node::Row(_) => {}
            }
        }
        repaint(session);
    }
    publish(session);
}
