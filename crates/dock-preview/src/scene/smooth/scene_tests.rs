use super::{geometry, Hit};
use crate::chrome::View;
use crate::scene::sizing::Strip;
use crate::scene::smooth::{permutations, Card, Choice, Zone};
use crate::scene::Scene;
use harbor_app_preferences::shell_state::{DockSize, DockStyle};
use harbor_app_preferences::smooth_layout::{
    Item, Module, Section, BUILTIN_MODULES, DEFAULT_ITEMS, DEFAULT_ORDER,
};
use harbor_dock_core::reflection::Edge;

#[test]
fn actual_legacy_and_custom_targets_survive_edges_scales_and_capsule_growth() {
    let custom = vec![
        Item::new(Module::Clock, Section::Tools),
        Item::new(Module::Apps, Section::Tools),
        Item::new(Module::Search, Section::Tools),
        Item::new(Module::Activity, Section::Apps),
        Item::new(Module::Controls, Section::Apps),
        Item::new(Module::Weather, Section::Apps),
        Item::new(Module::Resources, Section::Status),
        Item {
            width: 196,
            ..Item::new(Module::Tray, Section::Status)
        },
        Item::new(Module::Desktops, Section::Status),
        Item::new(Module::Wallpaper, Section::Status),
    ];
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    for scale in [50, 100, 140] {
        scene.fit_strip(Strip {
            size: DockSize {
                scale,
                length: 0,
                thickness: 100,
            },
            span: 1920.0,
        });
        for order in permutations() {
            for items in [DEFAULT_ITEMS.to_vec(), custom.clone()] {
                scene.set_smooth_layout(order, Vec::new(), items);
                scene.capsule.show(Card {
                    title: "测试".into(),
                    subtitle: String::new(),
                    progress: Some(50),
                    actions: [Some(Choice::Focus(true)), Some(Choice::Open(165)), None],
                    caption: String::new(),
                });
                for expanded in [false, true] {
                    if expanded {
                        scene.step(1.0 / 60.0, true);
                    }
                    assert_eq!(scene.capsule.phase(), if expanded { 1.0 } else { 0.0 });
                    let areas = scene.smooth_areas().unwrap();
                    let targets = areas.all().collect::<Vec<_>>();
                    for joined in [false, true] {
                        let shape = geometry(&areas, joined);
                        let length = (scene.canvas_width * scale as f32 * 0.01).round() as i32;
                        let depth = (200.0 * scale as f32 * 0.01).round() as i32;
                        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
                            let (width, height) = match edge {
                                Edge::Bottom | Edge::Top => (length, depth),
                                Edge::Left | Edge::Right => (depth, length),
                            };
                            let view =
                                View::strip_on_width(width, height, edge, scene.canvas_width);
                            for &(zone, area) in &targets {
                                let pixels = view.rect(
                                    area.x,
                                    area.y,
                                    area.x + area.width,
                                    area.y + area.height,
                                );
                                let horizontal = (pixels.left + pixels.right) / 2;
                                let vertical = (pixels.top + pixels.bottom) / 2;
                                let (along, inward) = view.pos(horizontal, vertical);
                                assert_eq!(shape.target_at(along, inward), Some(zone));
                                assert_eq!(scene.smooth_hit(along, inward), Some(zone));
                                assert_eq!(shape.hit(along, inward), Hit::Target(zone));
                                if let (Zone::Activity, Some(card)) = (zone, scene.capsule.ready())
                                {
                                    for (choice, button) in
                                        card.buttons(scene.capsule.panel(view, area))
                                    {
                                        let horizontal = view.px(button.x + button.width * 0.5);
                                        let vertical = view.px(button.y + button.height * 0.5);
                                        assert_eq!(
                                            scene.card_at(view, horizontal, vertical),
                                            Some(choice)
                                        );
                                    }
                                }
                            }
                        }
                        assert_eq!(areas.all().collect::<Vec<_>>(), targets);
                    }
                }
            }
        }
    }
}

#[test]
fn actual_hidden_layout_keeps_its_single_edit_entry() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    for items in [DEFAULT_ITEMS.to_vec(), Vec::new()] {
        scene.set_smooth_layout(DEFAULT_ORDER, BUILTIN_MODULES.to_vec(), items);
        let areas = scene.smooth_areas().unwrap();
        let targets = areas.all().collect::<Vec<_>>();
        assert_eq!(targets.len(), 1);
        let (zone, area) = targets[0];
        assert_eq!(zone, Zone::Edit);
        for joined in [false, true] {
            let shape = geometry(&areas, joined);
            assert_eq!(shape.backgrounds().count(), 1);
            assert_eq!(
                shape.target_at(area.x + area.width * 0.5, area.y + area.height * 0.5),
                Some(Zone::Edit)
            );
        }
    }
}
