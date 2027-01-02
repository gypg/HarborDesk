use super::*;

fn area(horizontal: f32, width: f32) -> Rect {
    Rect {
        x: horizontal,
        y: 100.0,
        width,
        height: 44.0,
    }
}

fn map() -> Map {
    Map {
        scale: 1.0,
        origin: [320.0, 600.0],
        edge: Edge::Bottom,
        edge_dock: true,
    }
}

fn targets() -> [Option<Rect>; NODE_COUNT] {
    [
        Some(area(0.0, 136.0)),
        Some(area(156.0, 396.0)),
        Some(area(572.0, 234.0)),
        None,
        None,
    ]
}

fn snapshot(tween: &LayoutTween) -> Vec<Option<[(u32, u32); 4]>> {
    tween
        .nodes
        .iter()
        .map(|pose| {
            pose.map(|pose| {
                pose.axes
                    .map(|axis| (axis.value.to_bits(), axis.velocity.to_bits()))
            })
        })
        .collect()
}

fn assert_rect_close(actual: Rect, expected: Rect) {
    for (actual, expected) in components(actual).into_iter().zip(components(expected)) {
        assert!((actual - expected).abs() < 0.002, "{actual} != {expected}");
    }
}

fn settle(tween: &mut LayoutTween, elapsed: f32) {
    for _ in 0..2000 {
        if !tween.step(elapsed, false) {
            assert!(!tween.moving());
            for pose in tween.nodes.iter().flatten() {
                assert_eq!(components(pose.rect()), pose.target);
                assert!(pose.axes.iter().all(|axis| axis.velocity == 0.0));
            }
            return;
        }
    }
    panic!("布局装饰弹簧未收敛");
}

#[test]
fn first_frame_and_unchanged_frames_do_not_wake() {
    let mut tween = LayoutTween::default();
    assert!(!tween.prepare(map(), targets(), 1, false, false));
    for _ in 0..100 {
        assert!(!tween.prepare(map(), targets(), 1, false, false));
        assert!(!tween.step(1.0 / 144.0, false));
    }
}

#[test]
fn width_changes_start_at_the_visible_rectangle() {
    let mut tween = LayoutTween::default();
    tween.prepare(map(), targets(), 1, false, false);
    let before = snapshot(&tween);
    let mut next = targets();
    next[2].as_mut().unwrap().width = 140.0;
    assert!(tween.prepare(map(), next, 2, false, false));
    assert_eq!(snapshot(&tween), before);
    assert!(tween.step(1.0 / 60.0, false));
    let width = tween.rect(Node::Status, next[2].unwrap()).width;
    assert!(width < 234.0 && width > 140.0);
    settle(&mut tween, 1.0 / 60.0);
}

#[test]
fn section_identity_survives_reordering_instead_of_following_output_index() {
    let mut tween = LayoutTween::default();
    tween.prepare(map(), targets(), 1, false, false);
    let mut next = targets();
    next[0].as_mut().unwrap().x = 670.0;
    next[1].as_mut().unwrap().x = 0.0;
    next[2].as_mut().unwrap().x = 416.0;
    let before = snapshot(&tween);
    assert!(tween.prepare(map(), next, 2, false, false));
    assert_eq!(snapshot(&tween), before);
    assert_rect_close(
        tween.rect(Node::Tools, Rect::default()),
        targets()[0].unwrap(),
    );
    assert_rect_close(
        tween.rect(Node::Apps, Rect::default()),
        targets()[1].unwrap(),
    );
    settle(&mut tween, 1.0 / 144.0);
    assert_rect_close(tween.rect(Node::Tools, Rect::default()), next[0].unwrap());
}

#[test]
fn reversal_keeps_current_pixels_and_velocity() {
    let mut tween = LayoutTween::default();
    tween.prepare(map(), targets(), 1, false, false);
    let mut next = targets();
    next[0].as_mut().unwrap().x = 300.0;
    tween.prepare(map(), next, 2, false, false);
    tween.step(0.04, false);
    let before = snapshot(&tween);
    let position = tween.nodes[0].unwrap().axes[0].value;
    assert!(tween.nodes[0].unwrap().axes[0].velocity > 0.0);
    assert!(tween.prepare(map(), targets(), 3, false, false));
    assert_eq!(snapshot(&tween), before);
    tween.step(0.001, false);
    assert!(tween.nodes[0].unwrap().axes[0].value > position);
    settle(&mut tween, 1.0 / 144.0);
}

#[test]
fn one_hundred_reversals_are_continuous_at_sixty_and_one_forty_four_hz() {
    for refresh in [60.0, 144.0] {
        let mut tween = LayoutTween::default();
        tween.prepare(map(), targets(), 0, false, false);
        for revision in 1..=100 {
            let mut next = targets();
            next[0].as_mut().unwrap().x = if revision % 2 == 1 { 600.0 } else { 0.0 };
            next[2].as_mut().unwrap().width = if revision % 2 == 1 { 134.0 } else { 234.0 };
            let before = snapshot(&tween);
            tween.prepare(map(), next, revision, false, false);
            assert_eq!(snapshot(&tween), before);
            for _ in 0..3 {
                tween.step(1.0 / refresh, false);
                assert!(tween.nodes.iter().flatten().all(|pose| valid(pose.rect())));
            }
        }
        settle(&mut tween, 1.0 / refresh);
    }
}

#[test]
fn existing_capsule_phase_is_followed_without_a_second_spring() {
    let mut tween = LayoutTween::default();
    let mut next = targets();
    next[4] = Some(area(600.0, 100.0));
    assert!(!tween.prepare(map(), next, 1, false, false));
    for phase in [0.0, 0.5, 1.0, 0.5, 0.0] {
        next[4] = Some(Rect {
            y: 100.0 - 94.0 * phase,
            height: 44.0 + 94.0 * phase,
            ..area(600.0, 100.0 + 120.0 * phase)
        });
        assert!(!tween.prepare(map(), next, 1, false, false));
        assert_rect_close(
            tween.rect(Node::Activity, Rect::default()),
            next[4].unwrap(),
        );
    }
}

#[test]
fn capsule_follow_preserves_an_independent_layout_residual() {
    let mut tween = LayoutTween::default();
    let mut next = targets();
    next[4] = Some(area(600.0, 100.0));
    tween.prepare(map(), next, 1, false, false);
    next[4].as_mut().unwrap().x = 400.0;
    tween.prepare(map(), next, 2, false, false);
    tween.step(0.02, false);
    let before = tween.nodes[4].unwrap();
    next[4].as_mut().unwrap().y -= 20.0;
    next[4].as_mut().unwrap().height += 20.0;
    tween.prepare(map(), next, 2, false, false);
    let after = tween.nodes[4].unwrap();
    assert_eq!(after.axes[0].value, before.axes[0].value);
    assert_eq!(after.axes[0].velocity, before.axes[0].velocity);
    assert_eq!(after.axes[1].value, before.axes[1].value - 20.0);
    assert_eq!(after.axes[3].value, before.axes[3].value + 20.0);
}

#[test]
fn zero_negative_and_nonfinite_time_keep_momentum_active() {
    let mut tween = LayoutTween::default();
    tween.prepare(map(), targets(), 1, false, false);
    tween.nodes[0].as_mut().unwrap().axes[0].velocity = 120.0;
    let before = snapshot(&tween);
    for elapsed in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(tween.step(elapsed, false));
        assert_eq!(snapshot(&tween), before);
    }
    settle(&mut tween, 1.0 / 144.0);
}

#[test]
fn reduced_or_high_contrast_preparation_snaps_without_waiting_for_time() {
    for phase in [0.0, 0.5, 1.0] {
        let mut tween = LayoutTween::default();
        tween.prepare(map(), targets(), 1, false, false);
        let mut next = targets();
        next[0].as_mut().unwrap().x = 600.0 * phase;
        tween.prepare(map(), next, 2, false, false);
        tween.step(0.02, false);
        assert!(!tween.prepare(map(), next, 2, false, true));
        assert!(!tween.moving());
        assert_rect_close(tween.rect(Node::Tools, Rect::default()), next[0].unwrap());
        assert!(!tween.prepare(map(), next, 2, false, false));
        assert!(!tween.step(1.0 / 60.0, false));
    }
}

#[test]
fn timer_failure_snap_has_priority_over_invalid_time() {
    for elapsed in [0.0, -1.0, f32::NAN] {
        let mut tween = LayoutTween::default();
        tween.prepare(map(), targets(), 1, false, false);
        let mut next = targets();
        next[0].as_mut().unwrap().x = 600.0;
        tween.prepare(map(), next, 2, false, false);
        assert!(!tween.step(elapsed, true));
        assert_rect_close(tween.rect(Node::Tools, Rect::default()), next[0].unwrap());
    }
}

#[test]
fn dpi_and_window_origin_retarget_from_physical_pixels_on_all_edges() {
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        let mut projection = Map { edge, ..map() };
        let mut tween = LayoutTween::default();
        tween.prepare(projection, targets(), 1, false, false);
        let before = snapshot(&tween);
        let physical = tween.nodes[0].unwrap().rect();
        projection.scale = 1.4;
        projection.origin = [-1200.0, 300.0];
        assert!(tween.prepare(projection, targets(), 1, false, false));
        assert_eq!(snapshot(&tween), before);
        assert_rect_close(
            projection
                .screen(tween.rect(Node::Tools, Rect::default()))
                .unwrap(),
            physical,
        );
        settle(&mut tween, 1.0 / 60.0);
    }
}

#[test]
fn map_roundtrips_negative_monitor_origins_and_vertical_rectangles() {
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        for scale in [0.5, 1.0, 1.4, 2.0] {
            let projection = Map {
                edge,
                scale,
                origin: [-1920.0, -500.0],
                ..map()
            };
            for target in targets().into_iter().flatten() {
                assert_rect_close(
                    projection.logical(projection.screen(target).unwrap()),
                    target,
                );
            }
        }
    }
}

#[test]
fn edge_window_mode_and_joined_switches_reset_old_coordinates() {
    for mode in 0..3 {
        let mut tween = LayoutTween::default();
        tween.prepare(map(), targets(), 1, false, false);
        let mut next = targets();
        next[0].as_mut().unwrap().x = 600.0;
        tween.prepare(map(), next, 2, false, false);
        tween.step(0.02, false);
        let mut projection = map();
        if mode == 0 {
            projection.edge = Edge::Left;
        }
        if mode == 1 {
            projection.edge_dock = false;
        }
        assert!(!tween.prepare(projection, next, 2, mode == 2, false));
        assert_rect_close(tween.rect(Node::Tools, Rect::default()), next[0].unwrap());
    }
}

#[test]
fn deleted_and_new_nodes_have_no_ghost_or_inherited_velocity() {
    let mut tween = LayoutTween::default();
    tween.prepare(map(), targets(), 1, false, false);
    let mut next = targets();
    next[0].as_mut().unwrap().x = 600.0;
    tween.prepare(map(), next, 2, false, false);
    tween.step(0.02, false);
    next[0] = None;
    next[3] = Some(area(0.0, 56.0));
    assert!(!tween.prepare(map(), next, 3, false, false));
    assert!(tween.nodes[0].is_none());
    assert!(tween.nodes[3]
        .unwrap()
        .axes
        .iter()
        .all(|axis| axis.velocity == 0.0));
    next[0] = targets()[0];
    tween.prepare(map(), next, 4, false, false);
    assert!(!tween.nodes[0].unwrap().moving());
}

#[test]
fn rebuild_reflow_transfers_the_in_flight_pose() {
    let mut old = LayoutTween::default();
    old.prepare(map(), targets(), 1, false, false);
    let mut next = targets();
    next[1].as_mut().unwrap().x = 0.0;
    old.prepare(map(), next, 2, false, false);
    old.step(0.02, false);
    let before = snapshot(&old);
    let mut rebuilt = std::mem::take(&mut old);
    rebuilt.reflow();
    next[1].as_mut().unwrap().width += 60.0;
    rebuilt.prepare(map(), next, 2, false, false);
    assert_eq!(snapshot(&rebuilt), before);
    assert!(!old.moving());
    settle(&mut rebuilt, 1.0 / 60.0);
}

#[test]
fn invalid_geometry_is_dropped_and_dimension_overshoot_is_projected() {
    let mut tween = LayoutTween::default();
    tween.prepare(map(), targets(), 1, false, false);
    tween.nodes[0].as_mut().unwrap().axes[2].velocity = -1_000_000.0;
    tween.step(0.02, false);
    assert!(valid(tween.nodes[0].unwrap().rect()));
    let mut next = targets();
    next[0].as_mut().unwrap().width = f32::NAN;
    next[1].as_mut().unwrap().width = 0.0;
    next[2].as_mut().unwrap().height = -4.0;
    assert!(!tween.prepare(map(), next, 2, false, false));
    assert!(tween.nodes.iter().all(Option::is_none));
    assert!(!tween.prepare(
        Map {
            scale: 0.0,
            ..map()
        },
        targets(),
        3,
        false,
        false
    ));
    assert!(tween.map.is_none());
}

#[test]
fn last_step_is_renderable_even_when_it_reports_no_more_frames() {
    let mut tween = LayoutTween::default();
    tween.prepare(map(), targets(), 1, false, false);
    let mut next = targets();
    next[0].as_mut().unwrap().width = 96.0;
    tween.prepare(map(), next, 2, false, false);
    let mut frames = 0;
    loop {
        let moving = tween.step(1.0 / 60.0, false);
        let painted = tween.rect(Node::Tools, Rect::default());
        frames += 1;
        if !moving {
            assert_rect_close(painted, next[0].unwrap());
            break;
        }
        assert!(frames < 2000);
    }
    assert!(frames > 1);
    assert!(!tween.prepare(map(), next, 2, false, false));
}
