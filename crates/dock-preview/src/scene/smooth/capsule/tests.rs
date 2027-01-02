use super::super::{Scene, Zone};
use super::*;
use crate::scene::sizing::Strip;
use harbor_app_preferences::shell_state::{DockSize, DockStyle};
use harbor_dock_core::reflection::Edge;

fn music(target: u64) -> Card {
    Card {
        title: "静音验收".into(),
        subtitle: "歌词".into(),
        progress: Some(31),
        actions: [MusicAction::Previous, MusicAction::Pause, MusicAction::Next]
            .map(|action| Some(Choice::Media(target, action))),
        caption: String::new(),
    }
}

#[test]
fn open_card_keeps_controls_fixed_and_hits_the_painted_buttons_on_every_edge() {
    for order in super::super::permutations() {
        check_expansion(order);
    }
}

fn check_expansion(order: super::super::Order) {
    let mut expanded = 0;
    let mut fallback = 0;
    for span in [615., 860., 960., 1024., 1366., 1920., 3840.] {
        for scale in [50, 70, 100, 125, 140] {
            for thickness in [70, 100, 150] {
                for count in [0, 4, 24] {
                    let mut scene = Scene::default();
                    scene.set_section_order(order);
                    scene.set_style(DockStyle::Smooth);
                    scene.fit_strip(Strip { size: DockSize { scale, length: 0, thickness }, span });
                    let compact = scene.areas_with_pins(count);
                    scene.capsule.show(music(12));
                    for _ in 0..20 {
                        scene.step(1. / 60., false);
                        let areas = scene.areas_with_pins(count);
                        areas.check_order(&scene);
                        if order[2] == super::super::Section::Status {
                            assert!((areas.buttons[5].1.x - compact.buttons[5].1.x).abs() < 0.01);
                        }
                        assert!((areas.buttons[4].1.x + areas.buttons[4].1.width - areas.buttons[5].1.x).abs() < 0.01);
                    }
                    let areas = scene.areas_with_pins(count);
                    let message = areas.buttons[4].1;
                    if !areas.can_expand {
                        fallback += 1;
                        assert_eq!(message.width, compact.buttons[4].1.width);
                        assert_eq!(message.height, compact.buttons[4].1.height);
                        continue;
                    }
                    expanded += 1;
                    assert!((message.height - 138.).abs() < 0.01);
                    let factor = scale as f32 / 100.;
                    let pixels = (scene.canvas_width * factor).round() as i32;
                    let depth = (144. * factor).round() as i32;
                    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
                        let (width, height) = match edge {
                            Edge::Bottom | Edge::Top => (pixels, depth),
                            Edge::Left | Edge::Right => (depth, pixels),
                        };
                        let view = View::strip_on_width(width, height, edge, scene.canvas_width);
                        let panel = scene.capsule.panel(view, message);
                        assert!(panel.width >= 123.99 && panel.height >= 123.99);
                        assert!(view.px(panel.x) >= 0 && view.px(panel.y) >= 0);
                        assert!(view.px(panel.x + panel.width) <= width);
                        assert!(view.px(panel.y + panel.height) <= height);
                        let card = scene.capsule.ready().unwrap();
                        for (choice, bounds) in card.buttons(panel) {
                            let horizontal = view.px(bounds.x + bounds.width * 0.5);
                            let vertical = view.px(bounds.y + bounds.height * 0.5);
                            let (along, depth) = view.pos(horizontal, vertical);
                            assert_eq!(areas.hit(along, depth), Some(Zone::Activity));
                            assert_eq!(scene.capsule.hit(view, message, horizontal, vertical), Some(choice));
                            assert_eq!(scene.hit(along, depth), None);
                        }
                    }
                }
            }
        }
    }
    assert!(expanded > 0 && fallback > 0);
}

#[test]
fn reversing_or_resizing_the_capsule_cancels_hidden_actions() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    scene.fit_strip(Strip { size: DockSize::default(), span: 1920. });
    scene.capsule.show(music(1));
    scene.step(0.04, false);
    let phase = scene.capsule.phase();
    assert!(phase > 0. && phase < 1.);
    assert!(scene.capsule.ready().is_none());
    assert!(scene.capsule.close());
    for _ in 0..24 {
        scene.step(1. / 60., false);
        assert!((0.0..=1.0).contains(&scene.capsule.phase()));
    }
    assert_eq!(scene.capsule.phase(), 0.);
    scene.capsule.show(music(2));
    scene.step(1. / 60., true);
    assert!(scene.capsule.ready().is_some());
    scene.fit_strip(Strip { size: DockSize::default(), span: 615. });
    assert!(!scene.capsule.open());
    assert_eq!(scene.capsule.phase(), 0.);
}

#[test]
fn keys_visit_exactly_the_available_commands_and_discard_stale_track_selection() {
    let mut capsule = Capsule::default();
    for mask in 0..8u32 {
        let mut card = music(15);
        for (index, choice) in card.actions.iter_mut().enumerate() {
            if mask & (1 << index) == 0 {
                *choice = None;
            }
        }
        capsule.show(card.clone());
        capsule.step(0., true);
        let choices: Vec<_> = card.buttons(Rect { x: 0., y: 0., width: 124., height: 124. })
            .map(|(choice, _)| choice).collect();
        assert_eq!(choices.len(), 2 + mask.count_ones() as usize);
        for choice in &choices {
            capsule.navigate(false);
            assert_eq!(capsule.selected, Some(*choice));
        }
        capsule.navigate(false);
        assert_eq!(capsule.selected, Some(choices[0]));
        capsule.navigate(true);
        assert_eq!(capsule.selected, Some(Choice::Collapse));
        capsule.close();
        assert!(capsule.ready().is_none() && capsule.selected.is_none());
    }
    capsule.show(music(1));
    capsule.navigate(false);
    capsule.hover = capsule.selected;
    capsule.show(Card { progress: Some(32), ..music(1) });
    assert!(capsule.selected.is_some() && capsule.hover.is_some());
    capsule.show(music(2));
    assert!(capsule.selected.is_none() && capsule.hover.is_none());
}
