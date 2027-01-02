use super::*;
use crate::chrome::View;
use crate::running_apps::WindowGroups;
use crate::scene::sizing::Strip;
use crate::scene::smooth::{permutations, Card, Choice};
use harbor_app_preferences::shell_state::{DockSize, DockStyle};
use harbor_app_preferences::smooth_layout::{Item, BUILTIN_MODULES, DEFAULT_ITEMS, DEFAULT_ORDER};
use harbor_dock_core::reflection::Edge;
use harbor_dock_pins::Layout;

fn moved_items() -> Vec<Item> {
    vec![
        Item::new(Module::Clock, Section::Tools),
        Item::new(Module::Apps, Section::Tools),
        Item::new(Module::Search, Section::Tools),
        Item::new(Module::Activity, Section::Apps),
        Item::new(Module::Controls, Section::Apps),
        Item::new(Module::Weather, Section::Apps),
        Item::new(Module::Resources, Section::Status),
        Item { width: 196, ..Item::new(Module::Tray, Section::Status) },
        Item::new(Module::Desktops, Section::Status),
        Item::new(Module::Wallpaper, Section::Status),
    ]
}

fn assert_controls(scene: &Scene, areas: &Areas, scale: u8) {
    let factor = scale as f32 * 0.01;
    let length = (scene.canvas_width * factor).round() as i32;
    let height = (144. * factor).round() as i32;
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        let (wide, tall) = match edge {
            Edge::Bottom | Edge::Top => (length, height),
            Edge::Left | Edge::Right => (height, length),
        };
        let view = View::strip_on_width(wide, tall, edge, scene.canvas_width);
        for (zone, rect) in areas.all() {
            let pixels = view.rect(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
            let (along, depth) = view.pos((pixels.left + pixels.right) / 2, (pixels.top + pixels.bottom) / 2);
            assert_eq!(areas.hit(along, depth), Some(zone));
            assert!(scene.hit(along, depth).is_none());
            assert!(scene.insertion(along, depth, None).is_none());
            if let (Zone::Activity, Some(card)) = (zone, scene.capsule.ready()) {
                for (choice, button) in card.buttons(scene.capsule.panel(view, rect)) {
                    let horizontal = view.px(button.x + button.width * 0.5);
                    let vertical = view.px(button.y + button.height * 0.5);
                    assert_eq!(scene.card_at(view, horizontal, vertical), Some(choice));
                }
            }
        }
    }
}

#[test]
fn custom_app_lane_tray_and_expanded_activity_use_the_painted_rects_after_each_move() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    for scale in [50, 100, 140] {
        scene.fit_strip(Strip { size: DockSize { scale, length: 0, thickness: 100 }, span: 1920. });
        for order in permutations() {
            scene.set_smooth_layout(order, Vec::new(), moved_items());
            let areas = scene.areas_with_pins(21);
            assert!(areas.can_expand);
            assert!(areas.all().any(|(zone, _)| zone == Zone::Favorite(0)));
            assert!(areas.all().any(|(zone, _)| matches!(zone, Zone::Overflow(_))));
            assert_controls(&scene, &areas, scale);
            let first = scene.order[0];
            let rect = scene.slots[first];
            let center = (rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
            assert_eq!(scene.hit(center.0, center.1), Some(first));
            assert_eq!(scene.insertion(rect.x, center.1, None), Some(0));
            let lane = scene.custom.as_ref().unwrap().module(Module::Apps).unwrap().rest;
            assert!(scene.insertion(lane.along - 1., center.1, None).is_none());
            assert!(scene.insertion(lane.end(), center.1, None).is_none());
            scene.pointer(Some(center));
            scene.drag_gap_pos = Some(1);
            scene.drag_gap_open.value = 1.25;
            scene.scales[first].value = 1.9;
            scene.layout();
            assert!(scene.slots[first].width <= scene.icon_base() * scene.max_scale());
            scene.capsule.show(Card {
                title: "测试".into(),
                subtitle: String::new(),
                progress: Some(50),
                actions: [Some(Choice::Focus(true)), Some(Choice::Open(165)), None],
                caption: String::new(),
            });
            for _ in 0..25 {
                scene.step(1. / 60., false);
                assert!(scene.apps_visible());
                assert!(scene.left >= lane.along && scene.left + scene.width <= lane.end() + 0.01);
                assert!((lane.along..lane.end()).contains(&scene.drag_marker.unwrap()));
            }
            assert!(scene.capsule.ready().is_some());
            let expanded = scene.areas_with_pins(21);
            assert_eq!(areas.buttons[5], expanded.buttons[5]);
            assert_eq!(expanded.buttons[4].1.height, 138.);
            assert_controls(&scene, &expanded, scale);
            scene.drag_gap_pos = None;
            scene.drag_gap_open.value = 0.;
        }
    }
}

#[test]
fn narrow_or_empty_layout_always_has_an_entry_and_hides_stale_slots() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    for scale in [50, 100, 140] {
        for span in [56., 124., 390., 615.] {
            scene.fit_strip(Strip { size: DockSize { scale, length: 0, thickness: 100 }, span });
            scene.set_smooth_layout(DEFAULT_ORDER, Vec::new(), moved_items());
            let areas = scene.areas_with_pins(5);
            assert_controls(&scene, &areas, scale);
            assert!(areas.all().any(|(zone, _)| zone == Zone::More));
            let menu = scene.overflow_modules().collect::<Vec<_>>();
            assert_eq!(menu.last(), Some(&Module::Wallpaper));
            assert!(menu.contains(&Module::Apps) || areas.all().any(|(zone, _)| zone == Zone::Apps));
            assert!(!scene.apps_visible());
            for hidden in [false, true] {
                let items = if hidden { moved_items() } else { Vec::new() };
                scene.set_smooth_layout(DEFAULT_ORDER, BUILTIN_MODULES.to_vec(), items);
                let areas = scene.areas_with_pins(5);
                assert_eq!(areas.all().map(|(zone, _)| zone).collect::<Vec<_>>(), [Zone::Edit]);
                assert_controls(&scene, &areas, scale);
            }
        }
    }
}

#[test]
fn fixed_app_width_stays_in_menu_mode_until_the_whole_animation_fits() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    let mut apps = Item::new(Module::Apps, Section::Status);
    apps.width = scene.rest_width().ceil() as u16;
    assert!((32..=240).contains(&apps.width));
    scene.set_smooth_layout(DEFAULT_ORDER, Vec::new(), vec![apps]);
    for gap in [0., 1.25, 0.] {
        scene.drag_gap_pos = Some(1);
        scene.drag_gap_open.value = gap;
        scene.layout();
        assert!(!scene.apps_visible());
        assert!(scene.drag_marker.is_none());
        let areas = scene.smooth_areas().unwrap();
        assert_eq!(areas.all().next().unwrap().0, Zone::Apps);
    }
}

#[test]
fn rebuilding_running_apps_and_switching_styles_preserves_items_and_hidden_options() {
    let mut scene = Scene::default();
    let items = moved_items();
    scene.set_smooth_layout(DEFAULT_ORDER, vec![Module::Search], items.clone());
    scene.set_style(DockStyle::Smooth);
    scene.fit_strip(Strip { size: DockSize::default(), span: 1920. });
    scene.readings.clock = "09:42".into();
    let before = scene.smooth_areas().unwrap().islands;
    scene.sync_running(&Layout::default(), &[], &[], WindowGroups::new(), None, 1440.);
    assert_eq!(scene.readings.clock, "09:42");
    for style in [DockStyle::Classic, DockStyle::Fusion] {
        scene.set_style(style);
        assert!(scene.custom.is_none() && scene.apps_visible());
        scene.set_style(DockStyle::Smooth);
        assert_eq!(scene.smooth_items, items);
        assert!(!scene.shows_module(Module::Search));
        assert_eq!(scene.smooth_areas().unwrap().islands, before);
    }
    scene.set_smooth_layout(DEFAULT_ORDER, Vec::new(), DEFAULT_ITEMS.to_vec());
    assert!(scene.custom.is_none() && scene.shows_module(Module::Search));
}
