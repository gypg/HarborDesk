use super::layout_tween::{LayoutTween, Map, Node};
use super::{permutations, Card, Choice, Scene, Zone};
use crate::chrome::View;
use crate::scene::sizing::Strip;
use harbor_app_preferences::shell_state::{DockSize, DockStyle};
use harbor_app_preferences::smooth_layout::{
    Item, Module, Section, BUILTIN_MODULES, DEFAULT_ITEMS,
};
use harbor_dock_core::reflection::Edge;

fn projection(view: View) -> Map {
    Map {
        scale: view.dpi as f32 / 96.0,
        origin: [view.ox as f32 - 1920.0, view.oy as f32 + 300.0],
        edge: view.dock_edge,
        edge_dock: view.edge,
    }
}

fn prepare(scene: &mut Scene, view: View, immediate: bool) -> bool {
    let targets = scene.smooth_layout_targets(view).unwrap();
    scene.smooth_layout_tween.prepare(
        projection(view),
        targets,
        scene.pin_revision,
        scene.smooth_joined,
        immediate,
    )
}

#[test]
fn swapping_wings_keeps_the_first_painted_glass_frame() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    scene.set_section_order(permutations()[0]);
    let view = View::strip_on_width(1720, 300, Edge::Bottom, scene.canvas_width);
    assert!(!prepare(&mut scene, view, false));
    let before = scene.smooth_paint_areas().unwrap().islands[0];
    scene.set_section_order(permutations()[5]);
    let target = scene.smooth_areas().unwrap().islands[0];
    assert!(target.x - before.x > 100.);
    assert!(prepare(&mut scene, view, false));
    let painted = scene.smooth_paint_areas().unwrap().islands[0];
    assert_rectangle_near(painted, before);
    scene.step(0.02, false);
    let moving = scene.smooth_paint_areas().unwrap().islands[0];
    assert!(moving.x > before.x && moving.x < target.x);
    scene.set_section_order(permutations()[0]);
    assert!(prepare(&mut scene, view, false));
    assert_rectangle_near(scene.smooth_paint_areas().unwrap().islands[0], moving);
}

#[test]
fn joined_band_does_not_collapse_while_islands_cross() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    scene.smooth_joined = true;
    let view = View::strip_on_width(1720, 300, Edge::Bottom, scene.canvas_width);
    prepare(&mut scene, view, false);
    let band = |scene: &Scene| {
        let areas = scene.smooth_paint_areas().unwrap();
        let glass = super::plates::geometry(&areas, true).backgrounds().next().unwrap();
        glass.bounds
    };
    let before = band(&scene);
    scene.set_section_order(permutations()[5]);
    prepare(&mut scene, view, false);
    for _ in 0..64 {
        scene.step(1. / 60., false);
        assert_rectangle_near(band(&scene), before);
    }
}

fn assert_semantics(actual: &Scene, expected: &Scene, view: View) {
    assert_eq!(actual.slots, expected.slots);
    assert_eq!(actual.rest, expected.rest);
    assert_eq!(actual.order, expected.order);
    assert_eq!(actual.hot, expected.hot);
    assert_eq!(actual.smooth_hover, expected.smooth_hover);
    assert_eq!(actual.capsule.selected, expected.capsule.selected);
    let areas = actual.smooth_areas().unwrap();
    assert_eq!(
        areas.all().collect::<Vec<_>>(),
        expected.smooth_areas().unwrap().all().collect::<Vec<_>>()
    );
    for (zone, bounds) in areas.all() {
        let along = bounds.x + bounds.width * 0.5;
        let depth = bounds.y + bounds.height * 0.5;
        assert_eq!(
            actual.smooth_hit(along, depth),
            expected.smooth_hit(along, depth)
        );
        assert_eq!(actual.smooth_hit(along, depth), Some(zone));
        if let (Zone::Activity, Some(card)) = (zone, actual.capsule.ready()) {
            for (choice, button) in card.buttons(actual.capsule.panel(view, bounds)) {
                let horizontal = view.px(button.x + button.width * 0.5);
                let vertical = view.px(button.y + button.height * 0.5);
                assert_eq!(actual.card_at(view, horizontal, vertical), Some(choice));
            }
        }
    }
    for &slot in &actual.order {
        let bounds = actual.slots[slot];
        let along = bounds.x + bounds.width * 0.5;
        let depth = bounds.y + bounds.height * 0.5;
        assert_eq!(actual.hit(along, depth), expected.hit(along, depth));
        assert_eq!(
            actual.insertion(along, depth, None),
            expected.insertion(along, depth, None)
        );
    }
}

#[test]
fn layout_decoration_preserves_actual_hit_drag_and_focus_geometry() {
    let custom = vec![
        Item {
            width: 160,
            ..Item::new(Module::Clock, Section::Tools)
        },
        Item::new(Module::Apps, Section::Apps),
        Item::new(Module::Activity, Section::Status),
        Item::new(Module::Controls, Section::Status),
        Item::new(Module::Weather, Section::Tools),
    ];
    for scale in [50, 100, 140] {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            let mut scene = Scene::default();
            scene.set_style(DockStyle::Smooth);
            scene.fit_strip(Strip {
                size: DockSize {
                    scale,
                    length: 0,
                    thickness: 100,
                },
                span: 1920.0,
            });
            let length = (scene.canvas_width * scale as f32 / 100.0).round() as i32;
            let depth = 300;
            let (width, height) = if matches!(edge, Edge::Left | Edge::Right) {
                (depth, length)
            } else {
                (length, depth)
            };
            let view = View::strip_on_width(width, height, edge, scene.canvas_width);
            prepare(&mut scene, view, false);
            for order in permutations() {
                for items in [custom.clone(), DEFAULT_ITEMS.to_vec(), Vec::new()] {
                    scene.set_smooth_layout(order, Vec::new(), items);
                    prepare(&mut scene, view, false);
                    let mut control = scene.clone();
                    control.smooth_layout_tween = LayoutTween::default();
                    for _ in 0..48 {
                        scene.step(1.0 / 144.0, false);
                        control.step(1.0 / 144.0, false);
                        prepare(&mut scene, view, false);
                        assert_semantics(&scene, &control, view);
                    }
                }
            }
        }
    }
}

#[test]
fn capsule_reversal_uses_existing_phase_and_keeps_ready_actions_at_their_real_positions() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    let view = View::strip_on_width(1720, 400, Edge::Bottom, scene.canvas_width);
    let card = Card {
        title: "布局测试".into(),
        subtitle: String::new(),
        progress: Some(50),
        actions: [Some(Choice::Focus(true)), Some(Choice::Open(165)), None],
        caption: String::new(),
    };
    prepare(&mut scene, view, false);
    for turn in 0..100 {
        if turn % 2 == 0 {
            scene.capsule.show(card.clone());
        } else {
            scene.capsule.close();
        }
        let mut control = scene.clone();
        control.smooth_layout_tween = LayoutTween::default();
        for _ in 0..3 {
            scene.step(1.0 / 144.0, false);
            control.step(1.0 / 144.0, false);
            prepare(&mut scene, view, false);
            assert_eq!(scene.capsule.phase(), control.capsule.phase());
            assert_semantics(&scene, &control, view);
            assert!(!scene.smooth_layout_tween.moving());
        }
    }
    scene.capsule.show(card);
    scene.step(0.0, true);
    prepare(&mut scene, view, true);
    scene.capsule.navigate(false);
    assert_semantics(&scene, &scene.clone(), view);
}

#[test]
fn hidden_layout_and_style_switch_do_not_resurrect_a_previous_glass_shape() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    let view = View::strip_on_width(1720, 300, Edge::Bottom, scene.canvas_width);
    prepare(&mut scene, view, false);
    scene.set_smooth_layout(permutations()[5], BUILTIN_MODULES.to_vec(), Vec::new());
    prepare(&mut scene, view, false);
    let areas = scene.smooth_areas().unwrap();
    assert_eq!(areas.all().next().unwrap().0, Zone::Edit);
    assert_eq!(
        scene
            .smooth_paint_areas()
            .unwrap()
            .all()
            .collect::<Vec<_>>(),
        areas.all().collect::<Vec<_>>()
    );
    scene.set_style(DockStyle::Fusion);
    assert!(!scene.smooth_layout_tween.moving());
    scene.set_style(DockStyle::Smooth);
    assert!(!prepare(&mut scene, view, false));
    assert_eq!(
        scene
            .smooth_layout_tween
            .rect(Node::Status, Default::default()),
        Default::default()
    );
}

#[test]
fn actual_scene_rebuild_keeps_paint_pose_while_rebuilding_semantic_slots() {
    let layout = harbor_dock_pins::Layout::default();
    let mut scene = Scene::from_layout(&layout);
    scene.set_style(DockStyle::Smooth);
    let view = View::strip_on_width(1720, 300, Edge::Bottom, scene.canvas_width);
    prepare(&mut scene, view, false);
    scene.set_section_order(permutations()[2]);
    prepare(&mut scene, view, false);
    scene.step(0.02, false);
    let displayed = scene
        .smooth_layout_tween
        .rect(Node::Tools, Default::default());
    scene.sync_running(&layout, &[], &[], Default::default(), None, 1560.0);
    prepare(&mut scene, view, false);
    assert_eq!(
        scene
            .smooth_layout_tween
            .rect(Node::Tools, Default::default()),
        displayed
    );
}

#[test]
fn legacy_edit_entry_does_not_inherit_the_tools_section_pose() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    let view = View::strip_on_width(1720, 300, Edge::Bottom, scene.canvas_width);
    prepare(&mut scene, view, false);
    scene.set_smooth_layout(
        permutations()[5],
        BUILTIN_MODULES.to_vec(),
        DEFAULT_ITEMS.to_vec(),
    );
    let targets = scene.smooth_layout_targets(view).unwrap();
    assert!(targets[0].is_none());
    assert!(targets[3].is_some());
    assert!(!prepare(&mut scene, view, false));
    assert_semantics(&scene, &scene.clone(), view);
    let paint = scene.smooth_paint_areas().unwrap();
    let semantic = scene.smooth_areas().unwrap();
    assert_eq!(paint.islands, semantic.islands);
}

fn assert_rectangle_near(actual: harbor_dock_core::Rect, expected: harbor_dock_core::Rect) {
    for (actual, expected) in [actual.x, actual.y, actual.width, actual.height]
        .into_iter()
        .zip([expected.x, expected.y, expected.width, expected.height])
    {
        assert!((actual - expected).abs() < 0.002, "{actual} != {expected}");
    }
}

fn physical_plate(scene: &Scene, view: View) -> harbor_dock_core::Rect {
    let areas = scene.smooth_paint_areas().unwrap();
    let plate = super::plates::geometry(&areas, false)
        .backgrounds()
        .next()
        .unwrap();
    projection(view).screen(plate.bounds).unwrap()
}

#[test]
fn actual_inset_plate_keeps_screen_pixels_when_dpi_and_window_origin_change() {
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        let mut scene = Scene::default();
        scene.set_style(DockStyle::Smooth);
        let view = View {
            w: 1920,
            h: 400,
            dpi: 96,
            ox: 10,
            oy: 200,
            edge: true,
            dock_edge: edge,
        };
        prepare(&mut scene, view, false);
        scene.set_section_order(permutations()[5]);
        prepare(&mut scene, view, false);
        scene.step(0.02, false);
        let painted = physical_plate(&scene, view);
        let changed = View {
            dpi: 134,
            ox: -100,
            oy: 240,
            ..view
        };
        assert!(prepare(&mut scene, changed, false));
        assert_rectangle_near(physical_plate(&scene, changed), painted);
        assert_semantics(&scene, &scene.clone(), changed);
    }
}

#[test]
fn existing_host_slide_moves_decoration_and_content_together_without_retargeting_layout() {
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        let mut scene = Scene::default();
        scene.set_style(DockStyle::Smooth);
        let rest = View {
            w: 1720,
            h: 400,
            dpi: 144,
            ox: 20,
            oy: 250,
            edge: true,
            dock_edge: edge,
        };
        prepare(&mut scene, rest, false);
        scene.capsule.show(Card {
            title: "保持原唤出位移".into(),
            subtitle: String::new(),
            progress: None,
            actions: [Some(Choice::Focus(true)), None, None],
            caption: String::new(),
        });
        scene.step(0.0, true);
        prepare(&mut scene, rest, false);
        let area = scene
            .smooth_areas()
            .unwrap()
            .all()
            .find(|(zone, _)| *zone == Zone::Activity)
            .unwrap()
            .1;
        let painted = scene.smooth_paint_panel(rest, area);
        let shifted = View {
            ox: rest.ox + 12,
            oy: rest.oy - 30,
            ..rest
        };
        let shifted_panel = scene.smooth_paint_panel(shifted, area);
        let ratio = 96.0 / rest.dpi as f32;
        assert_rectangle_near(
            shifted_panel,
            harbor_dock_core::Rect {
                x: painted.x + 12.0 * ratio,
                y: painted.y - 30.0 * ratio,
                ..painted
            },
        );
        assert!(!scene.smooth_layout_tween.moving());
    }
}
