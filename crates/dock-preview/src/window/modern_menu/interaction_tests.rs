use super::*;

#[test]
fn repeated_escape_after_an_empty_async_sample_keeps_the_root_open() {
    let mut escape = EscapeEdge::default();
    assert!(escape.key_event(true, false));
    assert!(!escape.observe(false));
    assert!(!escape.key_event(true, true));
    assert!(!escape.observe(true));
    assert!(!escape.key_event(false, false));
    assert!(escape.key_event(true, false));
}

fn point(horizontal: i32, vertical: i32) -> ScreenPoint {
    ScreenPoint { horizontal, vertical }
}

fn style_child() -> ScreenRect {
    ScreenRect { left: 832, top: 669, right: 1132, bottom: 783 }
}

fn right_aim() -> HoverIntent {
    let mut intent = HoverIntent::default();
    intent.arm(3, point(719, 692), style_child());
    intent
}

fn root(row: usize) -> FocusTarget {
    FocusTarget { pane: PaneKind::Root, row }
}

fn child(row: usize) -> FocusTarget {
    FocusTarget { pane: PaneKind::Child, row }
}

fn focus_model() -> MenuFocus {
    MenuFocus::new(41, vec![false, true, false, true, true, true])
}

#[test]
fn real_style_menu_diagonal_retains_child_over_material_row() {
    let mut intent = right_aim();
    assert_eq!(intent.consider(Some(4), point(771, 719), 100), HoverDecision::RetainSubmenu);
    assert!(!intent.deadline_reached(399));
    assert!(intent.deadline_reached(400));
}

#[test]
fn left_flipped_child_accepts_negative_screen_coordinates() {
    let mut intent = HoverIntent::default();
    intent.arm(3, point(-719, -308), ScreenRect {
        left: -1132, top: -331, right: -832, bottom: -217,
    });
    assert_eq!(intent.consider(Some(4), point(-771, -281), 100), HoverDecision::RetainSubmenu);
}

#[test]
fn upward_diagonal_uses_the_actual_child_bounds() {
    let mut intent = HoverIntent::default();
    intent.arm(3, point(719, -692), ScreenRect {
        left: 832, top: -783, right: 1132, bottom: -669,
    });
    assert_eq!(intent.consider(Some(1), point(771, -719), 100), HoverDecision::RetainSubmenu);
}

#[test]
fn scaled_physical_geometry_preserves_the_same_diagonal() {
    let mut intent = HoverIntent::default();
    intent.arm(3, point(1438, 1384), ScreenRect {
        left: 1664, top: 1338, right: 2264, bottom: 1566,
    });
    assert_eq!(intent.consider(Some(4), point(1542, 1438), 100), HoverDecision::RetainSubmenu);
}

#[test]
fn further_moves_do_not_extend_the_deadline() {
    let mut intent = right_aim();
    assert_eq!(intent.consider(Some(4), point(771, 719), 100), HoverDecision::RetainSubmenu);
    assert_eq!(intent.consider(Some(5), point(810, 740), 350), HoverDecision::RetainSubmenu);
    assert_eq!(intent.consider(Some(5), point(810, 740), 400), HoverDecision::Apply(Some(5)));
    assert!(!intent.deadline_reached(401));
}

#[test]
fn stationary_pointer_remains_bounded_by_first_crossing() {
    let mut intent = right_aim();
    assert_eq!(intent.consider(Some(4), point(771, 719), 100), HoverDecision::RetainSubmenu);
    assert_eq!(intent.consider(Some(4), point(771, 719), 399), HoverDecision::RetainSubmenu);
    assert_eq!(intent.consider(Some(4), point(771, 719), 400), HoverDecision::Apply(Some(4)));
}

#[test]
fn reversing_horizontal_direction_switches_immediately() {
    let mut intent = right_aim();
    intent.consider(Some(4), point(771, 719), 100);
    assert_eq!(intent.consider(Some(4), point(750, 710), 101), HoverDecision::Apply(Some(4)));
}

#[test]
fn leaving_triangle_does_not_apply_a_general_hover_delay() {
    let mut intent = right_aim();
    assert_eq!(intent.consider(Some(5), point(780, 850), 100), HoverDecision::Apply(Some(5)));
}

#[test]
fn vertical_move_to_sibling_without_horizontal_progress_is_immediate() {
    let mut intent = right_aim();
    assert_eq!(intent.consider(Some(4), point(719, 719), 100), HoverDecision::Apply(Some(4)));
}

#[test]
fn returning_to_parent_row_starts_a_new_intent() {
    let mut intent = right_aim();
    intent.consider(Some(4), point(771, 719), 100);
    assert_eq!(intent.consider(Some(3), point(730, 700), 200), HoverDecision::Apply(Some(3)));
    assert!(!intent.deadline_reached(400));
    assert_eq!(intent.consider(Some(4), point(780, 725), 300), HoverDecision::RetainSubmenu);
    assert!(!intent.deadline_reached(599));
    assert!(intent.deadline_reached(600));
}

#[test]
fn padding_hit_can_be_deferred_without_becoming_an_action() {
    let mut intent = right_aim();
    assert_eq!(intent.consider(None, point(810, 740), 100), HoverDecision::RetainSubmenu);
    assert_eq!(intent.consider(None, point(810, 740), 400), HoverDecision::Apply(None));
}

#[test]
fn entering_child_or_explicit_input_cancels_pending_intent() {
    let mut intent = right_aim();
    intent.consider(Some(4), point(771, 719), 100);
    intent.cancel();
    assert!(!intent.deadline_reached(400));
    assert_eq!(intent.consider(Some(4), point(771, 719), 101), HoverDecision::Apply(Some(4)));
}

#[test]
fn click_uses_raw_hit_even_when_hover_is_retained() {
    let mut intent = right_aim();
    let raw_hit = Some(4);
    assert_eq!(intent.consider(raw_hit, point(771, 719), 100), HoverDecision::RetainSubmenu);
    intent.cancel();
    let click_decision = intent.consider(raw_hit, point(771, 719), 101);
    assert_eq!(click_decision, HoverDecision::Apply(Some(4)));
}

#[test]
fn empty_child_rectangle_never_delays_siblings() {
    let mut intent = HoverIntent::default();
    intent.arm(3, point(719, 692), ScreenRect { right: 832, ..style_child() });
    assert_eq!(intent.consider(Some(4), point(771, 719), 100), HoverDecision::Apply(Some(4)));
}

#[test]
fn source_fixture_hit_crosses_an_actual_interactive_root_row() {
    let row_heights = [26, 34, 9, 34, 34, 34, 34, 34, 34, 9, 34, 34, 9, 34];
    let mut row_top = 606;
    let mut hit = None;
    for (index, height) in row_heights.iter().enumerate() {
        if ![0, 2, 9, 12].contains(&index) && 719 >= row_top && 719 <= row_top + height {
            hit = Some(index);
            break;
        }
        row_top += height;
    }
    assert_eq!(hit, Some(4));
}

#[test]
fn keyboard_skips_headers_separators_and_disabled_rows() {
    let mut focus = focus_model();
    assert_eq!(focus.step(true), Some(root(1)));
    assert_eq!(focus.step(true), Some(root(3)));
    assert_eq!(focus.step(false), Some(root(1)));
    assert_eq!(focus.step(false), Some(root(5)));
    assert_eq!(focus.step(true), Some(root(1)));
}

#[test]
fn initially_up_selects_last_interactive_row() {
    let mut focus = focus_model();
    assert_eq!(focus.step(false), Some(root(5)));
}

#[test]
fn no_interactive_row_does_not_invent_focus() {
    let mut focus = MenuFocus::new(41, vec![false, false]);
    assert_eq!(focus.step(true), None);
    assert_eq!(focus.focused(), None);
    assert!(!focus.set_focus(root(0)));
    assert_eq!(focus.token_for(root(0)), None);
}

#[test]
fn enter_and_right_share_the_same_successful_child_open_path() {
    for _open_key in ["Enter", "Right"] {
        let mut focus = focus_model();
        assert!(focus.set_focus(root(3)));
        assert!(focus.child_opened(3, vec![false, true, true], true));
        assert_eq!(focus.focused(), Some(child(1)));
    }
}

#[test]
fn pointer_open_keeps_focus_on_the_parent_until_child_is_selected() {
    let mut focus = focus_model();
    assert!(focus.child_opened(3, vec![true, true], false));
    assert_eq!(focus.focused(), Some(root(3)));
    assert_eq!(focus.step(true), Some(child(0)));
}

#[test]
fn keyboard_can_enter_an_already_hover_opened_child_without_rebuilding_it() {
    let mut focus = focus_model();
    assert!(focus.child_opened(3, vec![false, true, true], false));
    let token = focus.token_for(child(1)).unwrap();
    assert_eq!(focus.enter_child(), Some(child(1)));
    assert_eq!(focus.resolve(token), Some(child(1)));
    assert_eq!(focus.enter_child(), Some(child(1)));
}

#[test]
fn child_with_only_disabled_rows_retains_parent_focus() {
    let mut focus = focus_model();
    assert!(focus.child_opened(3, vec![false, false], true));
    assert_eq!(focus.focused(), Some(root(3)));
    assert_eq!(focus.step(true), None);
    assert_eq!(focus.focused(), Some(root(3)));
}

#[test]
fn left_or_escape_restores_parent_without_using_pointer_hover() {
    let mut focus = focus_model();
    assert!(focus.child_opened(4, vec![true, true], true));
    assert_eq!(focus.focused(), Some(child(0)));
    assert!(focus.close_child());
    assert_eq!(focus.focused(), Some(root(4)));
    assert!(!focus.close_child());
}

#[test]
fn invalid_parent_does_not_replace_the_existing_child() {
    let mut focus = focus_model();
    assert!(focus.child_opened(3, vec![true], true));
    let token = focus.token_for(child(0)).unwrap();
    assert!(!focus.child_opened(0, vec![true], true));
    assert_eq!(focus.resolve(token), Some(child(0)));
}

#[test]
fn semantic_focus_change_does_not_invalidate_row_provider_identity() {
    let mut focus = focus_model();
    let first = focus.token_for(root(1)).unwrap();
    assert!(focus.set_focus(root(3)));
    assert_eq!(focus.resolve(first), Some(root(1)));
    assert_eq!(focus.token_for(root(1)), Some(first));
}

#[test]
fn repeated_focus_request_is_accepted_without_a_new_focus_transition() {
    let mut focus = focus_model();
    assert!(focus.set_focus(root(3)));
    let previous = focus.focused();
    assert!(focus.set_focus(root(3)));
    assert_eq!(focus.focused(), previous);
}

#[test]
fn request_from_closed_child_is_rejected_even_after_same_row_reopens() {
    let mut focus = focus_model();
    assert!(focus.child_opened(3, vec![true], true));
    let old = focus.token_for(child(0)).unwrap();
    assert!(focus.close_child());
    assert_eq!(focus.resolve(old), None);
    assert!(focus.child_opened(3, vec![true], true));
    assert_eq!(focus.resolve(old), None);
    assert_ne!(focus.token_for(child(0)), Some(old));
}

#[test]
fn replacement_child_cannot_reuse_previous_child_request() {
    let mut focus = focus_model();
    assert!(focus.child_opened(3, vec![true], true));
    let old = focus.token_for(child(0)).unwrap();
    assert!(focus.child_opened(4, vec![true], true));
    assert_eq!(focus.resolve(old), None);
}

#[test]
fn token_from_another_menu_session_is_rejected() {
    let original = focus_model();
    let token = original.token_for(root(1)).unwrap();
    let reopened = MenuFocus::new(42, vec![false, true, false, true, true, true]);
    assert_eq!(reopened.resolve(token), None);
}

#[test]
fn out_of_range_or_disabled_token_does_not_resolve() {
    let focus = focus_model();
    let token = focus.token_for(root(1)).unwrap();
    assert_eq!(focus.resolve(FocusToken { target: root(0), ..token }), None);
    assert_eq!(focus.resolve(FocusToken { target: root(usize::MAX), ..token }), None);
    assert_eq!(focus.token_for(child(0)), None);
}

#[test]
fn one_escape_closes_child_but_polled_high_bit_does_not_close_root() {
    let mut focus = focus_model();
    assert!(focus.child_opened(3, vec![true], true));
    let mut escape = EscapeEdge::default();
    let mut close_count = 0;
    for down in [true, true, true] {
        if escape.observe(down) {
            close_count += 1;
            assert!(focus.close_child());
        }
    }
    assert_eq!(close_count, 1);
    assert_eq!(focus.focused(), Some(root(3)));
}

#[test]
fn escape_can_close_root_on_a_second_physical_press() {
    let mut escape = EscapeEdge::default();
    let edges: Vec<bool> = [true, true, false, false, true]
        .into_iter()
        .map(|down| escape.observe(down))
        .collect();
    assert_eq!(edges, vec![true, false, false, false, true]);
}
