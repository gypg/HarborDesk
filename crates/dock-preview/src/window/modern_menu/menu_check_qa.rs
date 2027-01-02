use super::{interaction::{PaneKind, ScreenPoint}, menu_accessibility::Snapshot, *};
use std::cell::{Cell, RefCell};

const QUERY: u32 = 0x85e5;
const COMMAND: u32 = 0x85e6;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static OWNER: Cell<HWND> = const { Cell::new(0) };
    static SERIAL: Cell<isize> = const { Cell::new(0) };
    static REVISION: Cell<isize> = const { Cell::new(0) };
    static RETURNS: Cell<isize> = const { Cell::new(0) };
    static CHOSEN: Cell<isize> = const { Cell::new(0) };
    static ISSUED: Cell<isize> = const { Cell::new(0) };
    static ACK: Cell<isize> = const { Cell::new(0) };
    static CURSOR: Cell<Option<ScreenPoint>> = const { Cell::new(None) };
    static LAST: RefCell<Option<Snapshot>> = const { RefCell::new(None) };
}

pub(super) fn armed() -> bool {
    ARMED.get()
}

pub(super) fn observe(snapshot: &Snapshot) {
    if ARMED.get() {
        LAST.with_borrow_mut(|slot| *slot = Some(snapshot.clone()));
        REVISION.set(REVISION.get().saturating_add(1));
    }
}

pub(super) fn cursor() -> Option<ScreenPoint> {
    ARMED.get().then(|| CURSOR.get()).flatten()
}

fn entries() -> Vec<Entry> {
    let disabled = || Entry::Action { id: 0, label: "QA disabled".into(), icon: Icon::Open,
        checked: false, danger: false, enabled: false };
    vec![Entry::Header("S4 menu native fixture".into()), disabled(), Entry::Separator,
        Entry::submenu("QA child", Icon::Layers, vec![Entry::Header("QA child".into()), disabled(),
            Entry::action(0x7f01, "QA first", Icon::Open),
            Entry::action(0x7f01, "QA middle", Icon::Open),
            Entry::action(0x7f01, "QA last", Icon::Open)]),
        Entry::action(0x7f02, "QA sibling", Icon::Open),
        Entry::action(0x7f03, "QA end", Icon::Open)]
}

unsafe fn open(owner: HWND) -> isize {
    if is_open() || ARMED.get() { return -2; }
    let mut bounds: RECT = zeroed();
    if GetWindowRect(owner, &mut bounds) == 0 { return -2; }
    let anchor = POINT { x: (bounds.left + bounds.right) / 2, y: bounds.top };
    let root = GetAncestor(owner, GA_ROOT);
    SetActiveWindow(root);
    if root == 0 || GetActiveWindow() != root { return -2; }
    OWNER.set(owner);
    ARMED.set(true);
    CHOSEN.set(0);
    SERIAL.set(SERIAL.get().saturating_add(1));
    CURSOR.set(Some(ScreenPoint { horizontal: anchor.x, vertical: anchor.y }));
    LAST.with_borrow_mut(|slot| *slot = None);
    let result = show(owner, anchor, entries());
    CHOSEN.set(result as isize);
    RETURNS.set(RETURNS.get().saturating_add(1));
    LAST.with_borrow_mut(|slot| *slot = None);
    CURSOR.set(None);
    ARMED.set(false);
    1
}

unsafe fn replay(operation: usize, packed: isize) -> isize {
    if operation == 9 {
        if packed != ISSUED.get() || packed <= ACK.get() { return -2; }
        ACK.set(packed);
        return 1;
    }
    let Some(session) = session_mut().filter(|_| ARMED.get()) else { return -2; };
    if operation == 2 { session.done = true; return 1; }
    let sequence = ISSUED.get().saturating_add(1);
    if sequence <= ISSUED.get() { return -2; }
    ISSUED.set(sequence);
    if operation == 8 {
        if PostMessageW(session.root.hwnd, WM_MOUSELEAVE, 0, 0) == 0 { return -2; }
        if let Some((_, pane)) = &session.sub {
            if PostMessageW(pane.hwnd, WM_MOUSELEAVE, 0, 0) == 0 { return -2; }
        }
        return if PostMessageW(OWNER.get(), COMMAND, 9, sequence) != 0 { sequence } else { -2 };
    }
    if !(3..=6).contains(&operation) { return -2; }
    let pane = if matches!(operation, 3 | 5) { &session.root }
        else { let Some((_, pane)) = &session.sub else { return -2; }; pane };
    let mut point = POINT { x: packed as i16 as i32, y: (packed >> 16) as i16 as i32 };
    CURSOR.set(Some(ScreenPoint { horizontal: point.x, vertical: point.y }));
    if ScreenToClient(pane.hwnd, &mut point) == 0
        || !(-32768..=32767).contains(&point.x) || !(-32768..=32767).contains(&point.y) { return -2; }
    let position = point.x as u16 as isize | ((point.y as u16 as isize) << 16);
    let message = if matches!(operation, 3 | 4) { WM_MOUSEMOVE } else { WM_LBUTTONUP };
    if operation == 4 && PostMessageW(session.root.hwnd, WM_MOUSELEAVE, 0, 0) == 0 { return -2; }
    if PostMessageW(pane.hwnd, message, 0, position) == 0 { return -2; }
    if PostMessageW(OWNER.get(), COMMAND, 9, sequence) != 0 { sequence } else { -2 }
}

unsafe fn query(selector: usize, index: isize) -> isize {
    match selector {
        0 => return 0x53344d31,
        1 => return REVISION.get(),
        2 => return SERIAL.get(),
        3 => return isize::from(ARMED.get() && is_open() && LAST.with_borrow(Option::is_some)),
        4 => return CHOSEN.get(),
        5 => return RETURNS.get(),
        6 => return isize::from(ARMED.get() && GetActiveWindow() == GetAncestor(OWNER.get(), GA_ROOT)
            && (GetFocus() == OWNER.get() || IsChild(OWNER.get(), GetFocus()) != 0)),
        28 => return isize::from(ARMED.get() && GetForegroundWindow() == GetAncestor(OWNER.get(), GA_ROOT)),
        8 | 9 => {
            let (found, rectangles) = super::menu_accessibility::check_projection();
            return if selector == 8 { found } else { rectangles };
        }
        10 => return session_mut().map_or(0, |session| GetDpiForWindow(session.root.hwnd) as isize),
        11 | 12 => return session_mut().map_or(-1, |session| super::menu_wire::hover(session,
            if selector == 11 { PaneKind::Root } else { PaneKind::Child }).map_or(-1, |row| row as isize)),
        18 => return session_mut().and_then(|session| CURSOR.get().and_then(|point|
            session.root.hit(point.horizontal - session.root.screen_x, point.vertical - session.root.screen_y,
                session.scale))).map_or(-1, |row| row as isize),
        19 => return ACK.get(),
        _ => {}
    }
    LAST.with_borrow(|last| {
        let Some(page) = last else { return -2; };
        match selector {
            7 => page.focus.map_or(-1, |target| target.row as isize
                + if target.pane == PaneKind::Child { 0x10000 } else { 0 }),
            13 => page.parent_row.map_or(-1, |row| row as isize),
            14 => page.root.hwnd,
            15 => page.child.as_ref().map_or(0, |pane| pane.hwnd),
            16 => page.root.rows.len() as isize,
            17 => page.child.as_ref().map_or(0, |pane| pane.rows.len() as isize),
            20..=27 | 32..=39 => {
                let child = matches!(selector, 24..=27 | 36..=39);
                let pane = if child { let Some(pane) = &page.child else { return -2; }; pane } else { &page.root };
                let bounds = if selector >= 32 {
                    let Some(row) = usize::try_from(index).ok().and_then(|row| pane.rows.get(row)) else { return -2; };
                    row.bounds
                } else { pane.bounds };
                [bounds.left, bounds.top, bounds.right, bounds.bottom][selector % 4] as isize
            }
            _ => -2,
        }
    })
}

pub(super) unsafe fn message(owner: HWND, message: u32, parameter: usize, data: isize) -> isize {
    if !crate::telemetry::content::active() || crate::telemetry::content::private_desktop().is_err()
        || std::env::var("HARBORDOCK_REPLAY_INPUT").as_deref() != Ok("1") { return -2; }
    match message {
        QUERY => query(parameter, data),
        COMMAND if parameter == 1 => open(owner),
        COMMAND => replay(parameter, data),
        _ => -2,
    }
}
