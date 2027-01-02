use super::*;
use crate::chrome::View;
use harbor_app_preferences::shell_state::DockStyle;
use harbor_dock_core::reflection::Edge;

fn bounds(area: Rect) -> [f32; 4] {
    [area.x, area.y, area.width, area.height]
}

#[test]
fn progress_frames_leave_slots_and_semantic_hit_targets_unchanged() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    scene.smooth = Some(Status {
        kind: StatusKind::Media,
        progress: Some(50),
        active: true,
        ..Status::default()
    });
    let slots: Vec<_> = scene.slots.iter().copied().map(bounds).collect();
    let areas: Vec<_> = scene.smooth_areas().unwrap().all().collect();
    let samples: Vec<_> = areas
        .iter()
        .map(|(_, area)| {
            let along = area.x + area.width * 0.5;
            let depth = area.y + area.height * 0.5;
            (
                along,
                depth,
                scene.hit(along, depth),
                scene.smooth_hit(along, depth),
            )
        })
        .collect();
    let identity = Some((
        progress::Surface::Compact,
        progress::Source::Media {
            target: 7,
            provider: "Player".into(),
            origin: 0,
        },
    ));
    scene
        .smooth_progress
        .retarget(identity.clone(), Some(0), 200., false, false);
    scene
        .smooth_progress
        .retarget(identity, Some(100), 200., false, false);
    for _ in 0..300 {
        scene.step(1. / 60., false);
        assert_eq!(
            scene.slots.iter().copied().map(bounds).collect::<Vec<_>>(),
            slots
        );
        let current: Vec<_> = scene
            .smooth_areas()
            .unwrap()
            .all()
            .map(|(zone, area)| (zone, bounds(area)))
            .collect();
        assert_eq!(
            current,
            areas
                .iter()
                .map(|(zone, area)| (*zone, bounds(*area)))
                .collect::<Vec<_>>()
        );
        for &(along, depth, app_hit, zone_hit) in &samples {
            assert_eq!(scene.hit(along, depth), app_hit);
            assert_eq!(scene.smooth_hit(along, depth), zone_hit);
        }
    }
}

#[test]
fn rail_selection_tracks_actual_paint_geometry_without_modifying_layout() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    scene.smooth = Some(Status {
        kind: StatusKind::Media,
        progress: Some(50),
        active: true,
        ..Status::default()
    });
    let slots: Vec<_> = scene.slots.iter().copied().map(bounds).collect();
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        for dpi in [96, 120, 144, 192] {
            let view = View {
                w: 3840,
                h: 2160,
                dpi,
                ox: 300,
                oy: 300,
                edge: true,
                dock_edge: edge,
            };
            let areas = scene.smooth_areas().unwrap();
            let (_, area) = areas
                .all()
                .find(|(zone, _)| *zone == Zone::Activity)
                .unwrap();
            let screen = view.dip_rect(area.x, area.y, area.x + area.width, area.y + area.height);
            let (surface, rail, percent) = scene.smooth_progress_rail(view).unwrap();
            assert_eq!(surface, progress::Surface::Compact);
            assert_eq!(
                rail,
                progress::Rail::compact(screen, matches!(edge, Edge::Left | Edge::Right))
            );
            assert_eq!(percent, 50);
            assert!(rail.width_px(dpi) > 0.);
        }
    }
    assert_eq!(
        scene.slots.iter().copied().map(bounds).collect::<Vec<_>>(),
        slots
    );
}

#[test]
fn expanded_card_reads_its_own_progress_and_transitions_have_no_hidden_rail() {
    let mut scene = Scene::default();
    scene.set_style(DockStyle::Smooth);
    let view = View {
        w: 1920,
        h: 1080,
        dpi: 96,
        ox: 300,
        oy: 300,
        edge: false,
        dock_edge: Edge::Bottom,
    };
    scene.capsule.show(Card {
        title: String::new(),
        subtitle: String::new(),
        progress: Some(75),
        actions: [None; 3],
        caption: String::new(),
    });
    scene.capsule.step(1. / 60., false);
    assert!(scene.smooth_progress_rail(view).is_none());
    scene.step(1. / 60., true);
    let (surface, rail, percent) = scene.smooth_progress_rail(view).unwrap();
    assert_eq!(surface, progress::Surface::Card);
    assert_eq!(percent, 75);
    let areas = scene.smooth_areas().unwrap();
    let (_, area) = areas
        .all()
        .find(|(zone, _)| *zone == Zone::Activity)
        .unwrap();
    let panel = scene.capsule.panel(view, area);
    assert_eq!(
        rail,
        progress::Rail::card([
            panel.x,
            panel.y,
            panel.x + panel.width,
            panel.y + panel.height
        ])
    );
    scene.capsule.close();
    assert!(scene.smooth_progress_rail(view).is_none());
}
