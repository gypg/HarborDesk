use super::*;

fn target(pane: PaneKind, row: usize) -> FocusTarget { FocusTarget { pane, row } }

fn token(pane: PaneKind, row: usize, generation: u64) -> FocusToken {
    FocusToken { session_id: 7, generation, target: target(pane, row) }
}

fn bounds(left: i32, top: i32, right: i32, bottom: i32) -> ScreenRect {
    ScreenRect { left, top, right, bottom }
}

fn row(name: &str, role: RowKind, enabled: bool, index: usize) -> RowSnapshot {
    RowSnapshot { name: name.into(), role, enabled, checked: false, expanded: false,
        bounds: bounds(100, 100 + index as i32 * 34, 300, 134 + index as i32 * 34),
        token: enabled.then_some(token(PaneKind::Root, index, 1)) }
}

fn snapshot() -> Snapshot {
    Snapshot { session_id: 7, generation: 1, name: "菜单".into(), owner_bounds: bounds(0, 900, 1000, 1000),
        input_active: true, focus: Some(target(PaneKind::Root, 1)), parent_row: None, child: None,
        root: PaneSnapshot { hwnd: 11, bounds: bounds(94, 94, 306, 242), rows: vec![
            row("标题", RowKind::Header, false, 0), row("打开", RowKind::Action, true, 1),
            row("风格", RowKind::Submenu, true, 2), row("禁用", RowKind::Action, false, 3),
        ] } }
}

fn tree(page: Snapshot) -> Arc<Tree> {
    let tree = Tree::new(10, 11);
    *tree.current.lock().unwrap() = Some(Arc::new(page));
    tree
}

fn request(page: &Snapshot, row: usize, action: RequestAction) -> Request {
    Request { generation: page.generation, node: Node::Row(target(PaneKind::Root, row)),
        token: page.root.rows[row].token, action }
}

fn with_child(mut page: Snapshot) -> Snapshot {
    page.generation += 1;
    for row in &mut page.root.rows {
        if let Some(token) = &mut row.token { token.generation = page.generation; }
    }
    page.root.rows[2].expanded = true;
    page.parent_row = Some(2);
    let mut child = row("Smooth", RowKind::Action, true, 0);
    child.token = Some(token(PaneKind::Child, 0, page.generation));
    child.bounds = bounds(300, 168, 500, 202);
    page.child = Some(PaneSnapshot { hwnd: 12, bounds: bounds(294, 162, 506, 208), rows: vec![child] });
    page.focus = Some(target(PaneKind::Child, 0));
    page
}

#[test]
fn inactive_owner_never_publishes_a_focused_node() {
    let mut page = snapshot();
    page.input_active = false;
    assert_eq!(page.focus_node(), None);
    assert!(!page.accepts(request(&page, 1, RequestAction::Focus)));
}

#[test]
fn no_row_selection_places_focus_on_the_menu_container() {
    let mut page = snapshot();
    page.focus = None;
    assert_eq!(page.focus_node(), Some(Node::Pane(PaneKind::Root)));
}

#[test]
fn disabled_row_is_exposed_but_cannot_receive_focus_or_invoke() {
    let page = snapshot();
    assert_eq!(page.root.rows[3].name, "禁用");
    for action in [RequestAction::Focus, RequestAction::Invoke] {
        assert!(!page.accepts(request(&page, 3, action)));
    }
}

#[test]
fn header_without_a_token_cannot_be_focused() {
    let page = snapshot();
    assert!(!page.accepts(request(&page, 0, RequestAction::Focus)));
}

#[test]
fn valid_action_and_submenu_patterns_stay_distinct() {
    let page = snapshot();
    assert!(page.accepts(request(&page, 1, RequestAction::Invoke)));
    assert!(!page.accepts(request(&page, 1, RequestAction::Expand)));
    assert!(page.accepts(request(&page, 2, RequestAction::Expand)));
    assert!(page.accepts(request(&page, 2, RequestAction::Collapse)));
    assert!(!page.accepts(request(&page, 2, RequestAction::Invoke)));
}

#[test]
fn request_from_another_session_is_rejected() {
    let page = snapshot();
    let mut request = request(&page, 1, RequestAction::Invoke);
    request.token.as_mut().unwrap().session_id = 8;
    assert!(!page.accepts(request));
}

#[test]
fn token_cannot_be_redirected_to_a_different_row() {
    let page = snapshot();
    let mut request = request(&page, 1, RequestAction::Focus);
    request.node = Node::Row(target(PaneKind::Root, 2));
    assert!(!page.accepts(request));
}

#[test]
fn child_structure_change_invalidates_old_root_requests_too() {
    let page = snapshot();
    let request = request(&page, 1, RequestAction::Invoke);
    assert!(!with_child(page).accepts(request));
}

#[test]
fn owner_bridge_reports_child_focus_but_root_fragment_does_not() {
    let tree = tree(with_child(snapshot()));
    let page = tree.snapshot().unwrap();
    let owner: IRawElementProviderFragmentRoot = tree.element(&page, Node::Owner).into();
    let root: IRawElementProviderFragmentRoot = tree.element(&page, Node::Pane(PaneKind::Root)).into();
    let child: IRawElementProviderFragmentRoot = tree.element(&page, Node::Pane(PaneKind::Child)).into();
    unsafe {
        assert!(owner.GetFocus().is_ok());
        assert!(root.GetFocus().is_err());
        assert!(child.GetFocus().is_ok());
    }
}

#[test]
fn root_fragment_does_not_hit_a_child_that_covers_it() {
    let tree = tree(with_child(snapshot()));
    let page = tree.snapshot().unwrap();
    let root: IRawElementProviderFragmentRoot = tree.element(&page, Node::Pane(PaneKind::Root)).into();
    let child: IRawElementProviderFragmentRoot = tree.element(&page, Node::Pane(PaneKind::Child)).into();
    unsafe {
        assert!(root.ElementProviderFromPoint(300.0, 180.0).is_err());
        assert!(child.ElementProviderFromPoint(300.0, 180.0).is_ok());
    }
}

#[test]
fn physical_bounds_use_half_open_edges_and_negative_coordinates() {
    let rectangle = bounds(-500, -200, -100, 0);
    assert!(point_in(rectangle, -500.0, -200.0));
    assert!(point_in(rectangle, -101.0, -1.0));
    assert!(!point_in(rectangle, -100.0, -1.0));
    assert!(!point_in(rectangle, -101.0, 0.0));
    assert!(!point_in(rectangle, f64::NAN, -1.0));
}

#[test]
fn provider_identity_survives_focus_only_changes() {
    let tree = tree(snapshot());
    let page = tree.snapshot().unwrap();
    let element: IRawElementProviderSimple = tree.element(&page, Node::Row(target(PaneKind::Root, 1))).into();
    let mut next = (*page).clone();
    next.focus = Some(target(PaneKind::Root, 2));
    *tree.current.lock().unwrap() = Some(Arc::new(next));
    assert!(unsafe { element.GetPropertyValue(UIA_NamePropertyId) }.is_ok());
}

#[test]
fn provider_from_an_old_generation_is_unavailable() {
    let tree = tree(snapshot());
    let page = tree.snapshot().unwrap();
    let element: IRawElementProviderSimple = tree.element(&page, Node::Row(target(PaneKind::Root, 1))).into();
    *tree.current.lock().unwrap() = Some(Arc::new(with_child((*page).clone())));
    let error = unsafe { element.GetPropertyValue(UIA_NamePropertyId) }.unwrap_err();
    assert_eq!(error.code(), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
}

#[test]
fn closed_tree_rejects_all_existing_row_providers() {
    let tree = tree(snapshot());
    let page = tree.snapshot().unwrap();
    let element: IRawElementProviderSimple = tree.element(&page, Node::Row(target(PaneKind::Root, 1))).into();
    *tree.current.lock().unwrap() = None;
    assert!(unsafe { element.GetPropertyValue(UIA_NamePropertyId) }.is_err());
}

#[test]
fn old_child_provider_is_not_reused_when_the_same_hwnd_reopens() {
    let page = with_child(snapshot());
    let tree = tree(page.clone());
    let child: IRawElementProviderFragmentRoot = tree.element(&page, Node::Pane(PaneKind::Child)).into();
    let mut reopened = page;
    reopened.generation += 2;
    *tree.current.lock().unwrap() = Some(Arc::new(reopened));
    assert!(unsafe { child.GetFocus() }.is_err());
}

#[test]
fn request_queue_is_bounded_and_keeps_fifo_order() {
    let page = snapshot();
    let tree = tree(page.clone());
    for index in 0..REQUEST_LIMIT {
        let row = if index % 2 == 0 { 1 } else { 2 };
        tree.enqueue(request(&page, row, RequestAction::Focus), || true).unwrap();
    }
    assert!(tree.enqueue(request(&page, 1, RequestAction::Focus), || true).is_err());
    let pending = tree.take_requests();
    assert_eq!(pending.len(), REQUEST_LIMIT);
    for (index, request) in pending.iter().enumerate() {
        assert_eq!(request.node, Node::Row(target(PaneKind::Root, if index % 2 == 0 { 1 } else { 2 })));
    }
    assert!(tree.take_requests().is_empty());
}

#[test]
fn failed_post_removes_only_its_own_request() {
    let page = snapshot();
    let tree = tree(page.clone());
    tree.enqueue(request(&page, 1, RequestAction::Focus), || true).unwrap();
    assert!(tree.enqueue(request(&page, 2, RequestAction::Focus), || false).is_err());
    let pending = tree.take_requests();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].node, Node::Row(target(PaneKind::Root, 1)));
}

#[test]
fn new_requests_after_retirement_are_rejected_before_waking() {
    let page = snapshot();
    let tree = tree(page.clone());
    *tree.current.lock().unwrap() = None;
    assert!(tree.enqueue(request(&page, 1, RequestAction::Focus), || panic!("retired tree must not wake")).is_err());
}

#[test]
fn close_notifications_cannot_accept_reentrant_actions() {
    let page = snapshot();
    let tree = tree(page.clone());
    tree.accepting.store(false, Ordering::Release);
    assert!(tree.snapshot().is_ok());
    assert!(tree.enqueue(request(&page, 1, RequestAction::Invoke), || panic!("closing tree must not wake")).is_err());
}

#[test]
fn child_retirement_gap_preserves_root_close_data_without_reviving_old_providers() {
    let page = with_child(snapshot());
    let tree = tree(page.clone());
    let child: IRawElementProviderFragmentRoot = tree.element(&page, Node::Pane(PaneKind::Child)).into();
    *tree.announced.lock().unwrap() = Some(Arc::new(page));
    *tree.current.lock().unwrap() = None;
    assert_eq!(tree.closing_snapshot().unwrap().root.hwnd, 11);
    assert!(tree.snapshot().is_err());
    assert!(unsafe { child.GetFocus() }.is_err());
}

#[test]
fn pattern_requests_never_store_a_product_command_id() {
    let page = snapshot();
    let tree = tree(page.clone());
    tree.enqueue(request(&page, 1, RequestAction::Invoke), || true).unwrap();
    let request = tree.take_requests()[0];
    assert_eq!(request.token, Some(token(PaneKind::Root, 1, 1)));
    assert_eq!(request.action, RequestAction::Invoke);
}

#[test]
fn focus_only_update_does_not_invalidate_an_accepted_request() {
    let mut page = snapshot();
    let request = request(&page, 1, RequestAction::Invoke);
    page.focus = Some(target(PaneKind::Root, 2));
    assert!(page.accepts(request));
}

#[test]
fn root_sibling_request_resolves_before_the_child_close_changes_generation() {
    let mut focus = super::super::interaction::MenuFocus::new(7, vec![false, true, true, false]);
    focus.child_opened(2, vec![true], true);
    let token = focus.token_for(target(PaneKind::Root, 1)).unwrap();
    let resolved = focus.resolve(token).unwrap();
    focus.close_child();
    assert!(focus.resolve(token).is_none());
    assert!(focus.set_focus(resolved));
    assert_eq!(focus.focused(), Some(target(PaneKind::Root, 1)));
}
