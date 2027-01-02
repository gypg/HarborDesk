use super::*;
use super::super::VISIBLE;

fn rect(along: f32, depth: f32, width: f32, height: f32) -> Rect {
    Rect {
        x: along,
        y: depth,
        width,
        height,
    }
}

fn empty_areas() -> Areas {
    Areas {
        islands: [Rect::default(); 3],
        buttons: [
            Zone::Launcher,
            Zone::Search,
            Zone::Overview,
            Zone::Tray,
            Zone::Activity,
            Zone::Controls,
        ]
        .map(|zone| (zone, Rect::default())),
        can_expand: false,
        entry: None,
        extra: [None; 7],
        pins: [None; VISIBLE + 1],
    }
}

fn three_islands() -> Areas {
    let mut areas = empty_areas();
    areas.islands = [
        rect(0.0, 100.0, 100.0, 44.0),
        rect(140.0, 100.0, 120.0, 44.0),
        rect(300.0, 100.0, 80.0, 44.0),
    ];
    areas
}

#[test]
fn split_matches_existing_plate_insets_and_radii() {
    let areas = three_islands();
    let expected = areas.islands.map(|area| Plate {
        bounds: rect(
            area.x + 2.0,
            area.y + 2.0,
            area.width - 4.0,
            area.height - 4.0,
        ),
        radius: (area.width.min(area.height) - 4.0) * 0.5,
    });
    assert_eq!(
        geometry(&areas, false).backgrounds().collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn joined_has_one_outer_boundary_and_no_action_in_the_bridge() {
    let areas = three_islands();
    let joined = geometry(&areas, true);
    let plate = joined.backgrounds().next().unwrap();
    assert_eq!(joined.backgrounds().count(), 1);
    assert_eq!(plate.bounds, rect(2.0, 102.0, 376.0, 40.0));
    assert_eq!(plate.radius, 20.0);
    assert_eq!(joined.hit(120.0, 122.0), Hit::Background);
    assert_eq!(geometry(&areas, false).hit(120.0, 122.0), Hit::Outside);
    assert_eq!(joined.target_at(120.0, 122.0), None);
}

#[test]
fn rounded_contains_uses_the_same_bounds_and_radius_as_paint() {
    let plate = Plate::from_area(rect(0.0, 0.0, 44.0, 44.0)).unwrap();
    assert_eq!(plate.bounds, rect(2.0, 2.0, 40.0, 40.0));
    assert_eq!(plate.radius, 20.0);
    assert!(!plate.contains(2.0, 2.0));
    assert!(plate.contains(22.0, 2.0));
    assert!(plate.contains(2.0, 22.0));
    assert!(plate.contains(10.0, 6.0));
    assert!(!plate.contains(9.5, 6.0));
    assert!(!plate.contains(42.0, 22.0));
    assert!(!plate.contains(22.0, 42.0));
}

#[test]
fn targets_keep_rectangular_edges_even_outside_the_glass() {
    let mut areas = three_islands();
    areas.buttons[0] = (Zone::Launcher, rect(0.0, 100.0, 40.0, 44.0));
    for joined in [false, true] {
        let shape = geometry(&areas, joined);
        assert!(!shape.contains_background(0.0, 100.0));
        assert_eq!(shape.hit(0.0, 100.0), Hit::Target(Zone::Launcher));
        assert_eq!(shape.target_at(39.99, 143.99), Some(Zone::Launcher));
        assert_eq!(shape.target_at(40.0, 120.0), None);
        assert_eq!(shape.target_at(20.0, 144.0), None);
    }
}

#[test]
fn all_button_extra_and_favorite_targets_match_areas_hit() {
    let mut areas = three_islands();
    for (index, (_, area)) in areas.buttons.iter_mut().enumerate() {
        *area = rect(index as f32 * 20.0, 100.0, 20.0, 44.0);
    }
    for (index, zone) in [
        Zone::Clock,
        Zone::Weather,
        Zone::Resources,
        Zone::Wallpaper,
        Zone::Desktops,
        Zone::Apps,
        Zone::More,
    ]
    .into_iter()
    .enumerate()
    {
        areas.extra[index] = Some((zone, rect(140.0 + index as f32 * 20.0, 100.0, 20.0, 44.0)));
    }
    areas.pins[0] = Some((Zone::Favorite(0), rect(300.0, 100.0, 32.0, 44.0)));
    areas.pins[1] = Some((Zone::Overflow(19), rect(332.0, 100.0, 32.0, 44.0)));
    for joined in [false, true] {
        let shape = geometry(&areas, joined);
        for along in (0..400).map(|index| index as f32 * 0.5) {
            for depth in [99.0, 100.0, 122.0, 143.5, 144.0] {
                assert_eq!(shape.target_at(along, depth), areas.hit(along, depth));
            }
        }
        for (zone, area) in areas.all() {
            assert_eq!(
                shape.target_at(area.x + area.width * 0.5, 122.0),
                Some(zone)
            );
        }
    }
}

#[test]
fn overlapping_targets_preserve_buttons_extra_then_pins_priority() {
    let mut areas = empty_areas();
    let overlap = rect(10.0, 100.0, 40.0, 44.0);
    areas.buttons[0] = (Zone::Search, overlap);
    areas.extra[0] = Some((Zone::Clock, overlap));
    areas.pins[0] = Some((Zone::Favorite(0), overlap));
    assert_eq!(
        geometry(&areas, true).target_at(20.0, 120.0),
        Some(Zone::Search)
    );
    areas.buttons[0].1 = Rect::default();
    assert_eq!(
        geometry(&areas, true).target_at(20.0, 120.0),
        Some(Zone::Clock)
    );
    areas.extra[0] = None;
    assert_eq!(
        geometry(&areas, true).target_at(20.0, 120.0),
        Some(Zone::Favorite(0))
    );
}

#[test]
fn capsule_growth_is_not_a_full_width_tall_background() {
    let mut areas = three_islands();
    areas.islands[2].width = 180.0;
    areas.can_expand = true;
    let expected = geometry(&areas, true).backgrounds().collect::<Vec<_>>();
    for phase in [0.0, 0.5, 1.0] {
        areas.buttons[4] = (
            Zone::Activity,
            rect(
                306.0,
                100.0 - 94.0 * phase,
                60.0 + 60.0 * phase,
                44.0 + 94.0 * phase,
            ),
        );
        let shape = geometry(&areas, true);
        assert_eq!(shape.backgrounds().collect::<Vec<_>>(), expected);
        assert_eq!(shape.hit(120.0, 20.0), Hit::Outside);
        assert!(!shape.contains_background(340.0, 20.0));
        assert_eq!(
            shape.target_at(340.0, 20.0),
            (phase == 1.0).then_some(Zone::Activity)
        );
    }
}

#[test]
fn custom_entry_is_drawn_and_keeps_its_actual_action() {
    for zone in [Zone::Edit, Zone::More] {
        let mut areas = empty_areas();
        let entry = rect(42.0, 100.0, 56.0, 44.0);
        areas.entry = Some(entry);
        areas.extra[0] = Some((zone, entry));
        for joined in [false, true] {
            let shape = geometry(&areas, joined);
            assert_eq!(shape.backgrounds().count(), 1);
            assert_eq!(shape.hit(70.0, 122.0), Hit::Target(zone));
        }
    }
}

#[test]
fn legacy_empty_edit_island_stays_clickable() {
    let mut areas = empty_areas();
    areas.islands[0] = rect(42.0, 100.0, 56.0, 44.0);
    areas.buttons[0] = (Zone::Edit, areas.islands[0]);
    for joined in [false, true] {
        let shape = geometry(&areas, joined);
        assert_eq!(shape.backgrounds().count(), 1);
        assert_eq!(shape.target_at(70.0, 122.0), Some(Zone::Edit));
    }
}

#[test]
fn entry_rectangle_does_not_invent_an_edit_target() {
    let mut areas = empty_areas();
    areas.entry = Some(rect(42.0, 100.0, 56.0, 44.0));
    assert_eq!(geometry(&areas, true).hit(70.0, 122.0), Hit::Background);
}

#[test]
fn joined_encloses_entry_and_ignores_hidden_islands() {
    let mut areas = three_islands();
    areas.islands[1] = rect(-500.0, -500.0, 0.0, 44.0);
    areas.entry = Some(rect(420.0, 100.0, 32.0, 44.0));
    assert_eq!(geometry(&areas, false).backgrounds().count(), 3);
    let plate = geometry(&areas, true).backgrounds().next().unwrap();
    assert_eq!(plate.bounds, rect(2.0, 102.0, 448.0, 40.0));
}

#[test]
fn section_permutations_do_not_change_the_joined_envelope() {
    let mut areas = three_islands();
    let original = areas.islands;
    let expected = geometry(&areas, true).backgrounds().next().unwrap();
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        areas.islands = order.map(|index| original[index]);
        assert_eq!(geometry(&areas, true).backgrounds().next(), Some(expected));
        assert_eq!(geometry(&areas, false).backgrounds().count(), 3);
    }
}

#[test]
fn empty_invalid_or_inverted_sources_do_not_create_plates() {
    let mut areas = empty_areas();
    for area in [
        Rect::default(),
        rect(0.0, 100.0, -1.0, 44.0),
        rect(0.0, 100.0, 44.0, 4.0),
        rect(0.0, 100.0, 4.0, 44.0),
        rect(f32::NAN, 100.0, 44.0, 44.0),
        rect(0.0, f32::INFINITY, 44.0, 44.0),
        rect(0.0, 100.0, f32::INFINITY, 44.0),
        rect(f32::MAX, 100.0, f32::MAX, 44.0),
    ] {
        areas.islands[0] = area;
        for joined in [false, true] {
            let shape = geometry(&areas, joined);
            assert_eq!(shape.backgrounds().count(), 0);
            assert_eq!(shape.hit(20.0, 120.0), Hit::Outside);
        }
    }
}

#[test]
fn a_tiny_target_survives_when_no_background_can_be_inset() {
    let mut areas = empty_areas();
    areas.entry = Some(rect(0.0, 100.0, 2.0, 44.0));
    areas.extra[0] = Some((Zone::More, areas.entry.unwrap()));
    let shape = geometry(&areas, true);
    assert_eq!(shape.backgrounds().count(), 0);
    assert_eq!(shape.hit(1.0, 120.0), Hit::Target(Zone::More));
}

#[test]
fn non_finite_queries_and_malformed_targets_are_rejected() {
    let mut areas = three_islands();
    areas.buttons[0] = (Zone::Launcher, rect(0.0, 100.0, f32::INFINITY, 44.0));
    areas.extra[0] = Some((Zone::More, rect(0.0, 100.0, 40.0, f32::NAN)));
    areas.pins[0] = Some((Zone::Favorite(0), rect(f32::MAX, 100.0, f32::MAX, 44.0)));
    for joined in [false, true] {
        let shape = geometry(&areas, joined);
        for (along, depth) in [
            (f32::NAN, 120.0),
            (20.0, f32::NAN),
            (f32::INFINITY, 120.0),
            (20.0, f32::NEG_INFINITY),
        ] {
            assert_eq!(shape.hit(along, depth), Hit::Outside);
        }
        assert_eq!(shape.target_at(20.0, 120.0), None);
    }
}

#[test]
fn an_unrepresentable_join_falls_back_to_valid_split_plates() {
    let mut areas = empty_areas();
    areas.islands[0] = rect(-f32::MAX * 0.75, 100.0, f32::MAX * 0.125, 44.0);
    areas.islands[1] = rect(f32::MAX * 0.75, 100.0, f32::MAX * 0.125, 44.0);
    let shape = geometry(&areas, true);
    assert_eq!(shape.backgrounds().count(), 2);
    for plate in shape.backgrounds() {
        assert!(valid_rect(plate.bounds));
        assert!(plate.contains(plate.bounds.x + plate.bounds.width * 0.5, 122.0));
    }
}

#[test]
fn targets_and_expansion_flags_are_not_mutated() {
    let mut areas = three_islands();
    areas.can_expand = true;
    areas.buttons[4] = (Zone::Activity, rect(306.0, 6.0, 68.0, 138.0));
    let islands = areas.islands;
    let buttons = areas.buttons;
    let extra = areas.extra;
    let pins = areas.pins;
    let entry = areas.entry;
    for joined in [false, true] {
        let _shape = geometry(&areas, joined);
    }
    assert_eq!(areas.islands, islands);
    assert_eq!(areas.buttons, buttons);
    assert_eq!(areas.extra, extra);
    assert_eq!(areas.pins, pins);
    assert_eq!(areas.entry, entry);
    assert!(areas.can_expand);
}

#[path = "scene_tests.rs"]
mod scene_tests;
