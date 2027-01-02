#![allow(non_upper_case_globals)]

use super::interaction::{FocusTarget, FocusToken, PaneKind, ScreenRect};
use std::{cell::RefCell, collections::VecDeque, ptr::null_mut, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex}};
use windows::{
    core::{implement, Error, IUnknown, IUnknownImpl, Interface, Result, HRESULT},
    Win32::{
        Foundation::{E_OUTOFMEMORY, HWND as WinHwnd, LPARAM as WinLparam, WPARAM as WinWparam},
        System::{Com::SAFEARRAY, Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement}, Variant::{VARIANT, VT_I4, VT_UNKNOWN}},
        UI::Accessibility::*,
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP, WM_GETOBJECT};

pub(super) const WAKE: u32 = WM_APP + 0x42D;
const REQUEST_LIMIT: usize = 32;

thread_local! {
    static TREE: RefCell<Option<Arc<Tree>>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowKind { Header, Separator, Action, Submenu }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RowSnapshot {
    pub(super) name: String,
    pub(super) role: RowKind,
    pub(super) bounds: ScreenRect,
    pub(super) enabled: bool,
    pub(super) checked: bool,
    pub(super) expanded: bool,
    pub(super) token: Option<FocusToken>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PaneSnapshot {
    pub(super) hwnd: isize,
    pub(super) bounds: ScreenRect,
    pub(super) rows: Vec<RowSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub(super) session_id: u64,
    pub(super) generation: u64,
    pub(super) name: String,
    pub(super) owner_bounds: ScreenRect,
    pub(super) input_active: bool,
    pub(super) focus: Option<FocusTarget>,
    pub(super) root: PaneSnapshot,
    pub(super) child: Option<PaneSnapshot>,
    pub(super) parent_row: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Node { Owner, Pane(PaneKind), Row(FocusTarget) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RequestAction { Focus, Invoke, Expand, Collapse }

#[derive(Clone, Copy, Debug)]
pub(super) struct Request {
    pub(super) generation: u64,
    pub(super) node: Node,
    pub(super) token: Option<FocusToken>,
    pub(super) action: RequestAction,
}

impl Snapshot {
    fn pane(&self, pane: PaneKind) -> Option<&PaneSnapshot> {
        match pane { PaneKind::Root => Some(&self.root), PaneKind::Child => self.child.as_ref() }
    }

    fn row(&self, target: FocusTarget) -> Option<&RowSnapshot> {
        self.pane(target.pane)?.rows.get(target.row)
    }

    fn focus_node(&self) -> Option<Node> {
        if !self.input_active { return None; }
        Some(self.focus.filter(|target| self.row(*target).is_some_and(|row| row.enabled && row.token.is_some()))
            .map(Node::Row).unwrap_or(Node::Pane(PaneKind::Root)))
    }

    fn accepts(&self, request: Request) -> bool {
        if !self.input_active || request.generation != self.generation { return false; }
        match request.node {
            Node::Owner => request.token.is_none() && request.action == RequestAction::Focus,
            Node::Pane(pane) => self.pane(pane).is_some() && request.token.is_none() && request.action == RequestAction::Focus,
            Node::Row(target) => {
                let Some(row) = self.row(target) else { return false; };
                let Some(token) = row.token else { return false; };
                row.enabled && request.token == Some(token) && token.session_id == self.session_id
                    && token.generation == self.generation && token.target == target
                    && match request.action {
                        RequestAction::Focus => true,
                        RequestAction::Invoke => row.role == RowKind::Action,
                        RequestAction::Expand | RequestAction::Collapse => row.role == RowKind::Submenu && target.pane == PaneKind::Root,
                    }
            }
        }
    }
}

pub(super) struct Tree {
    owner: isize,
    wake: isize,
    current: Mutex<Option<Arc<Snapshot>>>,
    announced: Mutex<Option<Arc<Snapshot>>>,
    pending: Mutex<VecDeque<Request>>,
    accepting: AtomicBool,
}

fn unavailable() -> Error { Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32)) }
fn invalid_operation() -> Error { Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)) }

impl Tree {
    pub(super) fn new(owner: isize, wake: isize) -> Arc<Self> {
        Arc::new(Self { owner, wake, current: Mutex::default(), announced: Mutex::default(), pending: Mutex::default(), accepting: AtomicBool::new(true) })
    }

    pub(super) fn snapshot(&self) -> Result<Arc<Snapshot>> {
        self.current.lock().ok().and_then(|snapshot| snapshot.clone()).ok_or_else(unavailable)
    }

    fn closing_snapshot(&self) -> Option<Arc<Snapshot>> {
        self.snapshot().ok().or_else(|| self.announced.lock().ok().and_then(|snapshot| snapshot.clone()))
    }

    fn enqueue(&self, request: Request, wake: impl FnOnce() -> bool) -> Result<()> {
        if !self.accepting.load(Ordering::Acquire) || !self.snapshot()?.accepts(request) { return Err(invalid_operation()); }
        let mut pending = self.pending.lock().map_err(|_| unavailable())?;
        if !self.accepting.load(Ordering::Acquire) || pending.len() >= REQUEST_LIMIT { return Err(invalid_operation()); }
        pending.push_back(request);
        if !wake() {
            pending.pop_back();
            return Err(unavailable());
        }
        Ok(())
    }

    fn post(&self, request: Request) -> Result<()> {
        self.enqueue(request, || unsafe { PostMessageW(self.wake, WAKE, 0, 0) != 0 })
    }

    pub(super) fn take_requests(&self) -> Vec<Request> {
        self.pending.lock().map(|mut pending| pending.drain(..).collect()).unwrap_or_default()
    }

    fn element(self: &Arc<Self>, snapshot: &Snapshot, node: Node) -> Element {
        let generation = match node {
            Node::Owner | Node::Pane(PaneKind::Root) => None,
            Node::Pane(PaneKind::Child) | Node::Row(_) => Some(snapshot.generation),
        };
        Element { tree: self.clone(), node, generation }
    }

    pub(super) unsafe fn publish(self: &Arc<Self>, snapshot: Snapshot) {
        let snapshot = Arc::new(snapshot);
        let previous = {
            let Ok(mut current) = self.current.lock() else { return; };
            if current.as_deref() == Some(snapshot.as_ref()) { return; }
            *current = Some(snapshot.clone());
            drop(current);
            self.accepting.store(true, Ordering::Release);
            let Ok(mut announced) = self.announced.lock() else { return; };
            announced.replace(snapshot.clone())
        };
        #[cfg(feature = "content-qa")]
        super::menu_check_qa::observe(&snapshot);
        if !UiaClientsAreListening().as_bool() { return; }
        let root: IRawElementProviderSimple = self.element(&snapshot, Node::Pane(PaneKind::Root)).into();
        if previous.is_none() {
            let _ = UiaRaiseAutomationEvent(&root, UIA_MenuOpenedEventId);
        } else if previous.as_ref().is_some_and(|old| old.generation != snapshot.generation) {
            let _ = UiaRaiseStructureChangedEvent(&root, StructureChangeType_ChildrenInvalidated, null_mut(), 0);
        }
        if let Some(child) = &snapshot.child {
            if previous.as_ref().is_none_or(|old| old.generation != snapshot.generation || old.child.as_ref().is_none_or(|pane| pane.hwnd != child.hwnd)) {
                let child: IRawElementProviderSimple = self.element(&snapshot, Node::Pane(PaneKind::Child)).into();
                let _ = UiaRaiseAutomationEvent(&child, UIA_MenuOpenedEventId);
            }
        }
        let focus = snapshot.focus_node();
        let previous_focus = previous.as_ref().and_then(|old| old.focus_node().map(|node| (old.generation, node)));
        if let Some(node) = focus.filter(|node| previous_focus != Some((snapshot.generation, *node))) {
            let element: IRawElementProviderSimple = self.element(&snapshot, node).into();
            let _ = UiaRaiseAutomationEvent(&element, UIA_AutomationFocusChangedEventId);
        }
    }

    pub(super) unsafe fn retire_child(self: &Arc<Self>, hwnd: isize) {
        self.accepting.store(false, Ordering::Release);
        if let Ok(snapshot) = self.snapshot() {
            if snapshot.child.as_ref().is_some_and(|pane| pane.hwnd == hwnd) && UiaClientsAreListening().as_bool() {
                let child: IRawElementProviderSimple = self.element(&snapshot, Node::Pane(PaneKind::Child)).into();
                let _ = UiaRaiseAutomationEvent(&child, UIA_MenuClosedEventId);
            }
        }
        if let Ok(mut current) = self.current.lock() { *current = None; }
        self.take_requests();
        UiaReturnRawElementProvider(WinHwnd(hwnd as _), WinWparam(0), WinLparam(0), None);
    }

    pub(super) unsafe fn retire(self: &Arc<Self>) {
        self.accepting.store(false, Ordering::Release);
        let live_child = self.snapshot().ok().and_then(|snapshot| snapshot.child.as_ref().map(|pane| pane.hwnd));
        let snapshot = self.closing_snapshot();
        if let Some(snapshot) = &snapshot {
            if UiaClientsAreListening().as_bool() {
                if live_child.is_some() {
                    let child: IRawElementProviderSimple = self.element(snapshot, Node::Pane(PaneKind::Child)).into();
                    let _ = UiaRaiseAutomationEvent(&child, UIA_MenuClosedEventId);
                }
                let root: IRawElementProviderSimple = self.element(snapshot, Node::Pane(PaneKind::Root)).into();
                let _ = UiaRaiseAutomationEvent(&root, UIA_MenuClosedEventId);
            }
        }
        if let Ok(mut current) = self.current.lock() { *current = None; }
        self.take_requests();
        TREE.with_borrow_mut(|slot| {
            if slot.as_ref().is_some_and(|tree| Arc::ptr_eq(tree, self)) { *slot = None; }
        });
        for hwnd in std::iter::once(self.wake).chain(live_child).chain(std::iter::once(self.owner)) {
            UiaReturnRawElementProvider(WinHwnd(hwnd as _), WinWparam(0), WinLparam(0), None);
        }
    }
}

pub(super) fn install(tree: Arc<Tree>) { TREE.with_borrow_mut(|slot| *slot = Some(tree)); }

#[cfg(feature = "content-qa")]
pub(super) unsafe fn check_projection() -> (isize, isize) {
    let Some(tree) = TREE.with_borrow(Clone::clone) else { return (0, 0); };
    let Ok(page) = tree.snapshot() else { return (0, 0); };
    let expected = match page.focus_node() {
        Some(Node::Row(target)) => page.row(target).map(|row| row.bounds),
        Some(Node::Pane(pane)) => page.pane(pane).map(|pane| pane.bounds),
        _ => None,
    };
    let mut found = 0;
    let mut rectangles = 0;
    for (offset, node) in [Node::Owner, Node::Pane(PaneKind::Root), Node::Pane(PaneKind::Child)].into_iter().enumerate() {
        if node == Node::Pane(PaneKind::Child) && page.child.is_none() { continue; }
        let provider: IRawElementProviderFragmentRoot = tree.element(&page, node).into();
        if let Ok(focused) = provider.GetFocus() {
            found |= 1 << offset;
            if let (Some(expected), Ok(actual)) = (expected, focused.BoundingRectangle()) {
                if actual.left == f64::from(expected.left) && actual.top == f64::from(expected.top)
                    && actual.width == f64::from(expected.right - expected.left)
                    && actual.height == f64::from(expected.bottom - expected.top) { rectangles |= 1 << offset; }
            }
        }
    }
    (found, rectangles)
}

pub(super) unsafe fn answer(hwnd: isize, message: u32, param: usize, position: isize) -> Option<isize> {
    if message != WM_GETOBJECT || position as i32 != UiaRootObjectId { return None; }
    let tree = TREE.with_borrow(Clone::clone)?;
    let snapshot = tree.snapshot().ok()?;
    let node = if hwnd == tree.owner { Node::Owner }
        else if hwnd == snapshot.root.hwnd { Node::Pane(PaneKind::Root) }
        else if snapshot.child.as_ref().is_some_and(|pane| pane.hwnd == hwnd) { Node::Pane(PaneKind::Child) }
        else { return None; };
    let element: IRawElementProviderSimple = tree.element(&snapshot, node).into();
    Some(UiaReturnRawElementProvider(WinHwnd(hwnd as _), WinWparam(param), WinLparam(position), &element).0)
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot, IInvokeProvider, IExpandCollapseProvider)]
struct Element {
    tree: Arc<Tree>,
    node: Node,
    generation: Option<u64>,
}

impl Element_Impl {
    fn page(&self) -> Result<Arc<Snapshot>> {
        let page = self.tree.snapshot()?;
        if self.generation.is_some_and(|generation| generation != page.generation) { return Err(unavailable()); }
        let present = match self.node {
            Node::Owner => true,
            Node::Pane(pane) => page.pane(pane).is_some(),
            Node::Row(target) => page.row(target).is_some(),
        };
        if !present { return Err(unavailable()); }
        Ok(page)
    }

    fn request(&self, action: RequestAction) -> Result<()> {
        let page = self.page()?;
        let token = match self.node {
            Node::Row(target) => page.row(target).and_then(|row| row.token),
            _ => None,
        };
        self.tree.post(Request { generation: page.generation, node: self.node, token, action })
    }

    fn fragment(&self, page: &Snapshot, node: Node) -> IRawElementProviderFragment {
        self.tree.element(page, node).into()
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> { Ok(ProviderOptions_ServerSideProvider) }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let page = self.page()?;
        let Node::Row(target) = self.node else { return Err(Error::empty()); };
        let row = page.row(target).ok_or_else(unavailable)?;
        if pattern == UIA_InvokePatternId && row.role == RowKind::Action {
            self.to_interface::<IInvokeProvider>().cast()
        } else if pattern == UIA_ExpandCollapsePatternId && row.role == RowKind::Submenu && target.pane == PaneKind::Root {
            self.to_interface::<IExpandCollapseProvider>().cast()
        } else { Err(Error::empty()) }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let page = self.page()?;
        let row = match self.node { Node::Row(target) => page.row(target), _ => None };
        Ok(match property {
            UIA_NamePropertyId => row.map_or(page.name.as_str(), |row| row.name.as_str()).into(),
            UIA_ControlTypePropertyId => match row.map(|row| row.role) {
                Some(RowKind::Header) => UIA_TextControlTypeId.0,
                Some(RowKind::Separator) => UIA_SeparatorControlTypeId.0,
                Some(RowKind::Action | RowKind::Submenu) => UIA_MenuItemControlTypeId.0,
                None if self.node == Node::Owner => UIA_PaneControlTypeId.0,
                None => UIA_MenuControlTypeId.0,
            }.into(),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => true.into(),
            UIA_IsEnabledPropertyId => row.is_none_or(|row| row.enabled).into(),
            UIA_IsKeyboardFocusablePropertyId => (page.input_active && row.is_none_or(|row| row.enabled && row.token.is_some())).into(),
            UIA_HasKeyboardFocusPropertyId => (page.focus_node() == Some(self.node)).into(),
            UIA_IsOffscreenPropertyId => false.into(),
            UIA_IsInvokePatternAvailablePropertyId => row.is_some_and(|row| row.role == RowKind::Action).into(),
            UIA_IsExpandCollapsePatternAvailablePropertyId => (matches!(self.node, Node::Row(FocusTarget { pane: PaneKind::Root, .. })) && row.is_some_and(|row| row.role == RowKind::Submenu)).into(),
            UIA_ExpandCollapseExpandCollapseStatePropertyId if row.is_some_and(|row| row.role == RowKind::Submenu) => {
                if row.is_some_and(|row| row.expanded) { ExpandCollapseState_Expanded.0.into() } else { ExpandCollapseState_Collapsed.0.into() }
            }
            UIA_ItemStatusPropertyId => if row.is_some_and(|row| row.checked) { "已选中".into() } else { "".into() },
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        let page = self.page()?;
        let hwnd = match self.node {
            Node::Owner => self.tree.owner,
            Node::Pane(pane) => page.pane(pane).ok_or_else(unavailable)?.hwnd,
            Node::Row(_) => return Err(Error::empty()),
        };
        unsafe { UiaHostProviderFromHwnd(WinHwnd(hwnd as _)) }
    }
}

fn uia_bounds(bounds: ScreenRect) -> UiaRect {
    UiaRect { left: f64::from(bounds.left), top: f64::from(bounds.top),
        width: f64::from(bounds.right) - f64::from(bounds.left), height: f64::from(bounds.bottom) - f64::from(bounds.top) }
}

unsafe fn integer_array(parts: &[i32]) -> Result<*mut SAFEARRAY> {
    let array = SafeArrayCreateVector(VT_I4, 0, parts.len() as u32);
    if array.is_null() { return Err(Error::from_hresult(E_OUTOFMEMORY)); }
    for (slot, value) in parts.iter().enumerate() {
        if let Err(error) = SafeArrayPutElement(array, &(slot as i32), std::ptr::from_ref(value).cast()) {
            let _ = SafeArrayDestroy(array);
            return Err(error);
        }
    }
    Ok(array)
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let page = self.page()?;
        let node = match self.node {
            Node::Owner => return Err(Error::empty()),
            Node::Pane(pane) => {
                let rows = &page.pane(pane).ok_or_else(unavailable)?.rows;
                let row = match direction {
                    NavigateDirection_FirstChild if !rows.is_empty() => 0,
                    NavigateDirection_LastChild if !rows.is_empty() => rows.len() - 1,
                    _ => return Err(Error::empty()),
                };
                Node::Row(FocusTarget { pane, row })
            }
            Node::Row(target) => {
                let row = match direction {
                    NavigateDirection_Parent => return Ok(self.fragment(&page, Node::Pane(target.pane))),
                    NavigateDirection_NextSibling => target.row + 1,
                    NavigateDirection_PreviousSibling => target.row.checked_sub(1).ok_or_else(Error::empty)?,
                    _ => return Err(Error::empty()),
                };
                let next = FocusTarget { pane: target.pane, row };
                page.row(next).ok_or_else(Error::empty)?;
                Node::Row(next)
            }
        };
        Ok(self.fragment(&page, node))
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let page = self.page()?;
        let Node::Row(target) = self.node else { return Ok(null_mut()); };
        unsafe { integer_array(&[UiaAppendRuntimeId as i32, page.session_id as i32, (page.session_id >> 32) as i32,
            page.generation as i32, (page.generation >> 32) as i32, if target.pane == PaneKind::Root { 0 } else { 1 }, target.row as i32]) }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let page = self.page()?;
        let bounds = match self.node {
            Node::Owner => page.owner_bounds,
            Node::Pane(pane) => page.pane(pane).ok_or_else(unavailable)?.bounds,
            Node::Row(target) => page.row(target).ok_or_else(unavailable)?.bounds,
        };
        Ok(uia_bounds(bounds))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        let page = self.page()?;
        let node = match self.node {
            Node::Owner => Node::Pane(PaneKind::Root),
            Node::Row(target) if target.pane == PaneKind::Root && page.parent_row == Some(target.row) && page.child.is_some() => Node::Pane(PaneKind::Child),
            _ => return Ok(null_mut()),
        };
        let provider: IRawElementProviderFragmentRoot = self.tree.element(&page, node).into();
        unsafe {
            let array = SafeArrayCreateVector(VT_UNKNOWN, 0, 1);
            if array.is_null() { return Err(Error::from_hresult(E_OUTOFMEMORY)); }
            if let Err(error) = SafeArrayPutElement(array, &0, provider.as_raw().cast()) {
                let _ = SafeArrayDestroy(array);
                return Err(error);
            }
            Ok(array)
        }
    }

    fn SetFocus(&self) -> Result<()> { self.request(RequestAction::Focus) }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        let page = self.page()?;
        let root = match self.node { Node::Row(target) => Node::Pane(target.pane), node => node };
        Ok(self.tree.element(&page, root).into())
    }
}

fn point_in(bounds: ScreenRect, horizontal: f64, vertical: f64) -> bool {
    horizontal >= f64::from(bounds.left) && horizontal < f64::from(bounds.right)
        && vertical >= f64::from(bounds.top) && vertical < f64::from(bounds.bottom)
}

impl IRawElementProviderFragmentRoot_Impl for Element_Impl {
    fn ElementProviderFromPoint(&self, horizontal: f64, vertical: f64) -> Result<IRawElementProviderFragment> {
        let page = self.page()?;
        let pane = match self.node {
            Node::Owner if page.child.as_ref().is_some_and(|pane| point_in(pane.bounds, horizontal, vertical)) => PaneKind::Child,
            Node::Owner => PaneKind::Root,
            Node::Pane(pane) => pane,
            Node::Row(_) => return Err(invalid_operation()),
        };
        if self.node == Node::Pane(PaneKind::Root)
            && page.child.as_ref().is_some_and(|child| point_in(child.bounds, horizontal, vertical))
        {
            return Err(Error::empty());
        }
        let bounds = page.pane(pane).ok_or_else(unavailable)?;
        if !point_in(bounds.bounds, horizontal, vertical) { return Err(Error::empty()); }
        let node = bounds.rows.iter().position(|row| point_in(row.bounds, horizontal, vertical))
            .map(|row| Node::Row(FocusTarget { pane, row })).unwrap_or(Node::Pane(pane));
        Ok(self.fragment(&page, node))
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let page = self.page()?;
        let node = page.focus_node().ok_or_else(Error::empty)?;
        let pane = match node { Node::Row(target) => target.pane, Node::Pane(pane) => pane, Node::Owner => return Err(Error::empty()) };
        if self.node != Node::Owner && self.node != Node::Pane(pane) { return Err(Error::empty()); }
        Ok(self.fragment(&page, node))
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> { self.request(RequestAction::Invoke) }
}

impl IExpandCollapseProvider_Impl for Element_Impl {
    fn Expand(&self) -> Result<()> { self.request(RequestAction::Expand) }
    fn Collapse(&self) -> Result<()> { self.request(RequestAction::Collapse) }
    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        let page = self.page()?;
        let Node::Row(target) = self.node else { return Err(invalid_operation()); };
        let row = page.row(target).ok_or_else(unavailable)?;
        if row.role != RowKind::Submenu || target.pane != PaneKind::Root { return Err(invalid_operation()); }
        Ok(if row.expanded { ExpandCollapseState_Expanded } else { ExpandCollapseState_Collapsed })
    }
}

#[cfg(test)]
#[path = "menu_accessibility_tests.rs"]
mod tests;
