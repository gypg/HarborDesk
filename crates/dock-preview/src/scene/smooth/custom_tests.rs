use super::*;

#[test]
fn automatic_lane_reserves_other_controls_and_collapses_when_crowded() {
    let mut apps = item(Module::Apps, Section::Status);
    let clock = item(Module::Clock, Section::Status);
    let launcher = item(Module::Launcher, Section::Tools);
    let span = 600.;
    assert_eq!(app_capacity(&[clock], &[], span), None);
    assert_eq!(app_capacity(&[apps, clock], &[], span), Some(504.));
    assert_eq!(app_capacity(&[apps, clock], &[Module::Clock], span), Some(588.));
    assert_eq!(app_capacity(&[apps, clock, launcher], &[], 60.), Some(MIN_WIDTH));
    apps.width = 164;
    assert_eq!(app_capacity(&[apps], &[], span), Some(164.));
    apps.compact = true;
    assert_eq!(app_capacity(&[apps], &[], span), Some(MIN_WIDTH));
}

const ORDERS: [[Section; 3]; 6] = [
    [Section::Tools, Section::Apps, Section::Status],
    [Section::Tools, Section::Status, Section::Apps],
    [Section::Apps, Section::Tools, Section::Status],
    [Section::Apps, Section::Status, Section::Tools],
    [Section::Status, Section::Tools, Section::Apps],
    [Section::Status, Section::Apps, Section::Tools],
];

const MODULES: [Module; MAX_MODULES] = [
    Module::Launcher,
    Module::Search,
    Module::Overview,
    Module::Apps,
    Module::Tray,
    Module::Activity,
    Module::Controls,
    Module::Clock,
    Module::Weather,
    Module::Resources,
    Module::Wallpaper,
    Module::Desktops,
];

fn metrics(span: f32) -> Metrics {
    Metrics { span, bar_top: 106.0, bar_height: 54.0, apps_envelope: 320.0 }
}

fn item(module: Module, section: Section) -> Item {
    Item { module, section, width: 0, compact: false }
}

fn custom(items: &[Item], hidden: &[Module], order: [Section; 3], metrics: Metrics) -> Geometry {
    geometry(items, hidden, order, metrics).unwrap().expect("custom geometry")
}

fn center(rect: Rect) -> (f32, f32) {
    (rect.along + rect.width * 0.5, rect.depth + rect.height * 0.5)
}

fn close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() <= 0.01, "{actual} != {expected}");
}

fn check_bounds(geometry: &Geometry, metrics: Metrics) {
    for area in geometry.modules() {
        assert!(area.rest.width > 0.0);
        assert!(area.allocation.along >= 0.0);
        assert!(area.allocation.end() <= metrics.span + 0.01);
        assert!(area.rest.end() <= area.allocation.end() + 0.01);
        assert!(area.rest.depth >= 0.0);
        assert!(area.rest.bottom() <= metrics.bar_top + metrics.bar_height + 0.01);
        let section = geometry.section(area.item.section).unwrap();
        assert!(section.along <= area.allocation.along);
        assert!(section.end() + 0.01 >= area.allocation.end());
        for other in geometry.modules().filter(|other| other.item.module != area.item.module) {
            assert!(
                area.allocation.end() <= other.allocation.along + 0.01
                    || other.allocation.end() <= area.allocation.along + 0.01
            );
        }
        if let Some(entry) = geometry.entry {
            assert!(area.allocation.end() <= entry.rect.along);
        }
    }
    if let Some(entry) = geometry.entry {
        assert!(entry.rect.width > 0.0 && entry.rect.height > 0.0);
        assert!(entry.rect.along >= 0.0 && entry.rect.end() <= metrics.span + 0.01);
        let (along, depth) = center(entry.rect);
        assert_eq!(geometry.hit(along, depth, 0.0), Some(entry.target));
        assert!(!geometry.needs_host_menu);
    }
}

#[test]
fn default_seven_delegate_for_every_visibility_mask_and_section_order() {
    for order in ORDERS {
        for mask in 0..128 {
            let mut hidden = [Module::Launcher; 7];
            let mut count = 0;
            for (index, item) in LEGACY_ITEMS.iter().enumerate() {
                if mask & (1 << index) != 0 {
                    hidden[count] = item.module;
                    count += 1;
                }
            }
            for span in [615.0, 860.0, 1920.0] {
                assert_eq!(geometry(&LEGACY_ITEMS, &hidden[..count], order, metrics(span)), Ok(None));
            }
        }
    }
    assert!(!uses_legacy_geometry(&[]));
    let mut changed = LEGACY_ITEMS;
    changed[0].compact = true;
    assert!(!uses_legacy_geometry(&changed));
    changed = LEGACY_ITEMS;
    changed[0].width = 32;
    assert!(!uses_legacy_geometry(&changed));
    changed = LEGACY_ITEMS;
    changed[3].section = Section::Tools;
    assert!(!uses_legacy_geometry(&changed));
    changed = LEGACY_ITEMS;
    changed.swap(0, 1);
    assert!(!uses_legacy_geometry(&changed));
}

#[test]
fn apps_can_move_to_every_group_and_every_position_inside_it() {
    for section in [Section::Tools, Section::Apps, Section::Status] {
        for order in ORDERS {
            for destination in 1..=3 {
                let mut items = [
                    item(Module::Launcher, Section::Tools),
                    item(Module::Clock, section),
                    item(Module::Apps, section),
                    item(Module::Weather, section),
                    item(Module::Controls, Section::Status),
                ];
                items.swap(2, destination);
                let before = items;
                let geometry = custom(&items, &[], order, metrics(1920.0));
                let mut actual = geometry.modules();
                for group in order {
                    for expected in items.iter().filter(|item| item.section == group) {
                        assert_eq!(actual.next().unwrap().item, *expected);
                    }
                }
                assert!(actual.next().is_none());
                assert_eq!(items, before);
                let apps = geometry.module(Module::Apps).unwrap();
                assert_eq!(apps.item.section, section);
                let AppsFrame::Slots { lane, rest_start, live_start } = geometry.apps_frame(200.0, 300.0)
                else {
                    panic!("inline apps")
                };
                assert_eq!(lane, apps.rest);
                close(rest_start, apps.rest.along + 60.0);
                close(live_start, apps.rest.along + 10.0);
                check_bounds(&geometry, metrics(1920.0));
            }
        }
    }
}

#[test]
fn actual_rest_hover_drag_slots_and_markers_fit_the_apps_allocation() {
    let kinds = [34.0, 34.0, 1.0, 34.0, 34.0];
    let envelope = 30.0 + 4.0 * 34.0 * 1.25 + 1.0 + 4.0 * 12.0 + 40.0;
    let mut limits = metrics(1200.0);
    limits.apps_envelope = envelope;
    for section in [Section::Tools, Section::Apps, Section::Status] {
        let items =
            [item(Module::Clock, section), item(Module::Apps, section), item(Module::Weather, section)];
        let geometry = custom(&items, &[], ORDERS[0], limits);
        for scale in [0.84, 1.0, 1.18, 1.25] {
            for gap_extra in [0.0, 32.0, 40.0] {
                for gap_position in 0..=kinds.len() {
                    let rest_width = 30.0 + 4.0 * 34.0 + 1.0 + 4.0 * 12.0;
                    let live_width = 30.0 + 4.0 * 34.0 * scale + 1.0 + 4.0 * 12.0 + gap_extra;
                    let AppsFrame::Slots { lane, rest_start, live_start } =
                        geometry.apps_frame(rest_width, live_width)
                    else {
                        panic!("reserved animation envelope")
                    };
                    assert!(rest_start >= lane.along && rest_start + rest_width <= lane.end() + 0.01);
                    let mut cursor = live_start + 15.0;
                    for (position, base) in kinds.iter().enumerate() {
                        if position == gap_position {
                            let marker = cursor + (gap_extra - 12.0) * 0.5;
                            assert!(marker >= lane.along && marker <= lane.end());
                            cursor += gap_extra;
                        }
                        let width = if *base == 1.0 { *base } else { *base * scale };
                        assert!(cursor >= lane.along && cursor + width <= lane.end() + 0.01);
                        cursor += width + 12.0;
                    }
                    if gap_position == kinds.len() {
                        let marker = cursor + (gap_extra - 12.0) * 0.5;
                        assert!(marker >= lane.along && marker <= lane.end());
                    }
                    check_bounds(&geometry, limits);
                }
            }
        }
        let AppsFrame::Menu { anchor } = geometry.apps_frame(envelope, envelope + 1.0) else {
            panic!("overshoot must become a reachable menu")
        };
        let (along, depth) = center(anchor);
        assert_eq!(geometry.hit(along, depth, 0.0), Some(Target::Module(Module::Apps)));
        for bad in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
            assert!(matches!(geometry.apps_frame(bad, 100.0), AppsFrame::Menu { .. }));
            assert!(matches!(geometry.apps_frame(100.0, bad), AppsFrame::Menu { .. }));
        }
    }
}

#[test]
fn fixed_width_and_compact_apps_never_squeeze_unbounded_slots_into_a_tile() {
    for width in [0, 32, 240] {
        for compact in [false, true] {
            let items = [Item { module: Module::Apps, section: Section::Tools, width, compact }];
            let geometry = custom(&items, &[], ORDERS[0], metrics(860.0));
            let rect = geometry.module(Module::Apps).unwrap().rest;
            let expected = if width > 0 {
                width as f32
            } else if compact {
                32.0
            } else {
                320.0
            };
            close(rect.width, expected);
            let frame = geometry.apps_frame(200.0, 220.0);
            assert_eq!(matches!(frame, AppsFrame::Menu { .. }), compact || expected < 220.0);
        }
    }
}

#[test]
fn overflow_is_a_complete_ordered_menu_with_a_clickable_anchor() {
    let items = core::array::from_fn::<_, MAX_MODULES, _>(|index| Item {
        module: MODULES[index],
        section: ORDERS[0][index % 3],
        width: 240,
        compact: false,
    });
    for order in ORDERS {
        for span in [0.0, 1.0, 16.0, 31.0, 32.0, 43.0, 44.0, 64.0, 128.0, 615.0, 860.0, 1920.0, 32768.0] {
            for mask in [0, 1, 0x555, 0xaaa, 0xfff] {
                let mut hidden = [Module::Launcher; MAX_MODULES];
                let mut hidden_count = 0;
                for (index, module) in MODULES.iter().enumerate() {
                    if mask & (1 << index) != 0 {
                        hidden[hidden_count] = *module;
                        hidden_count += 1;
                    }
                }
                let hidden = &hidden[..hidden_count];
                let geometry = custom(&items, hidden, order, metrics(span));
                let mut combined = geometry.modules().map(|area| area.item).chain(geometry.overflow_items());
                for group in order {
                    for expected in
                        items.iter().filter(|item| item.section == group && !hidden.contains(&item.module))
                    {
                        assert_eq!(combined.next(), Some(*expected));
                    }
                }
                assert!(combined.next().is_none());
                assert_eq!(geometry.menu_entries().last(), Some(MenuEntry::Edit));
                assert_eq!(geometry.menu_entries().count(), geometry.overflow_items().count() + 1);
                assert_eq!(geometry.needs_host_menu, span == 0.0);
                if geometry.overflow_items().next().is_some() && span > 0.0 {
                    let entry = geometry.entry.unwrap();
                    assert_eq!(entry.target, Target::Overflow);
                    assert!(entry.rect.width >= span.min(32.0));
                    let mut menu = geometry.menu_entries();
                    for missing in geometry.overflow_items() {
                        assert_eq!(menu.next(), Some(MenuEntry::Module(missing.module)));
                    }
                    assert_eq!(menu.next(), Some(MenuEntry::Edit));
                    assert_eq!(menu.next(), None);
                }
                check_bounds(&geometry, metrics(span));
            }
        }
    }
}

#[test]
fn oversized_apps_go_to_overflow_without_leaking_slots_or_losing_their_action() {
    let items = [item(Module::Apps, Section::Tools), item(Module::Clock, Section::Status)];
    let geometry = custom(&items, &[], ORDERS[0], metrics(128.0));
    assert_eq!(geometry.apps_frame(200.0, 300.0), AppsFrame::Absent);
    assert_eq!(geometry.modules().count(), 0);
    assert_eq!(geometry.overflow_items().count(), 2);
    assert_eq!(geometry.menu_entries().next(), Some(MenuEntry::Module(Module::Apps)));
    check_bounds(&geometry, metrics(128.0));
}

#[test]
fn empty_and_fully_hidden_custom_layouts_keep_only_the_edit_target() {
    let items = [item(Module::Clock, Section::Status)];
    for order in ORDERS {
        for span in [1.0, 32.0, 615.0, 1920.0] {
            for (input, hidden) in [(&[][..], &[][..]), (&items[..], &[Module::Clock][..])] {
                let geometry = custom(input, hidden, order, metrics(span));
                assert_eq!(geometry.modules().count(), 0);
                assert_eq!(geometry.overflow_items().count(), 0);
                assert!(geometry.activity.is_none());
                assert_eq!(geometry.apps_frame(10.0, 10.0), AppsFrame::Absent);
                let entry = geometry.entry.unwrap();
                assert_eq!(entry.target, Target::Edit);
                assert_eq!(geometry.menu_entries().count(), 1);
                assert!(ORDERS[0].iter().all(|section| geometry.section(*section).is_none()));
                close(entry.rect.width, span.min(56.0));
                check_bounds(&geometry, metrics(span));
            }
        }
    }
}

#[test]
fn activity_uses_only_reserved_spare_and_never_moves_other_modules_or_entry() {
    for order in ORDERS {
        for section in ORDERS[0] {
            for destination in 0..3 {
                let mut items = [
                    item(Module::Clock, section),
                    item(Module::Activity, section),
                    item(Module::Weather, Section::Status),
                ];
                items.swap(1, destination);
                for span in [128.0, 300.0, 615.0, 860.0, 1920.0] {
                    let geometry = custom(&items, &[], order, metrics(span));
                    if let Some(activity) = geometry.activity {
                        close(activity.extra, activity.expanded.width - activity.rest.width);
                        for phase in [-2.0, 0.0, 0.5, 1.0, 2.0, f32::NAN, f32::INFINITY] {
                            let rect = activity.at(phase);
                            assert!(rect.depth >= 0.0 && rect.width <= 260.0);
                            close(rect.bottom(), activity.rest.bottom());
                            let allocation = geometry.module(Module::Activity).unwrap().allocation;
                            assert!(rect.end() <= allocation.end() + 0.01);
                            for area in geometry.modules().filter(|area| area.item.module != Module::Activity)
                            {
                                assert!(
                                    rect.end() <= area.allocation.along
                                        || area.allocation.end() <= rect.along
                                );
                            }
                            let (along, depth) = center(rect);
                            assert_eq!(
                                geometry.hit(along, depth, phase),
                                Some(Target::Module(Module::Activity))
                            );
                        }
                        if activity.can_expand {
                            assert!(activity.expanded.width >= 134.0 && activity.expanded.height >= 138.0);
                        } else {
                            assert_eq!(activity.at(1.0), activity.rest);
                        }
                    }
                    check_bounds(&geometry, metrics(span));
                }
            }
        }
    }
}

#[test]
fn activity_needs_depth_and_compact_activity_never_expands() {
    for top in [0.0, 83.0, 84.0, 106.0] {
        for width in [0, 32, 134, 240] {
            for compact in [false, true] {
                let items = [Item { module: Module::Activity, section: Section::Tools, width, compact }];
                let mut limits = metrics(860.0);
                limits.bar_top = top;
                let geometry = custom(&items, &[], ORDERS[0], limits);
                let activity = geometry.activity.unwrap();
                assert_eq!(activity.can_expand, !compact && top + limits.bar_height >= 138.0);
                if !activity.can_expand {
                    assert_eq!(activity.extra, 0.0);
                    assert_eq!(activity.at(1.0), activity.rest);
                }
            }
        }
    }
}

#[test]
fn invalid_inputs_return_errors_and_zero_sized_hosts_request_a_host_menu() {
    let clock = item(Module::Clock, Section::Tools);
    for width in [1, 31, 241, u16::MAX] {
        assert_eq!(
            geometry(&[Item { width, ..clock }], &[], ORDERS[0], metrics(860.0)),
            Err(Error::InvalidWidth(Module::Clock))
        );
    }
    assert_eq!(
        geometry(&[clock, clock], &[], ORDERS[0], metrics(860.0)),
        Err(Error::DuplicateModule(Module::Clock))
    );
    assert_eq!(geometry(&[clock; MAX_MODULES + 1], &[], ORDERS[0], metrics(860.0)), Err(Error::TooManyItems));
    assert_eq!(geometry(&[clock], &[], [Section::Tools; 3], metrics(860.0)), Err(Error::InvalidSectionOrder));
    for field in 0..4 {
        for bad in [f32::NAN, f32::INFINITY, -1.0, 32769.0] {
            let mut limits = metrics(860.0);
            match field {
                0 => limits.span = bad,
                1 => limits.bar_top = bad,
                2 => limits.bar_height = bad,
                _ => limits.apps_envelope = bad,
            }
            assert_eq!(geometry(&[clock], &[], ORDERS[0], limits), Err(Error::InvalidMetrics));
        }
    }
    for (span, height) in [(0.0, 54.0), (860.0, 0.0)] {
        let limits = Metrics { span, bar_height: height, ..metrics(860.0) };
        let geometry = custom(&[clock], &[], ORDERS[0], limits);
        assert!(geometry.needs_host_menu);
        assert!(geometry.entry.is_none());
        assert_eq!(geometry.modules().count(), 0);
        assert_eq!(geometry.overflow_items().next(), Some(clock));
    }
    let geometry = custom(&[clock], &[Module::Search, Module::Search], ORDERS[0], metrics(860.0));
    assert_eq!(geometry.modules().count(), 1);
    assert_eq!(geometry.hit(f32::NAN, 120.0, 0.0), None);
    assert_eq!(geometry.hit(100.0, f32::INFINITY, 0.0), None);
}

#[test]
fn four_edge_logical_projection_keeps_targets_at_50_100_and_140_percent() {
    let items = [
        item(Module::Clock, Section::Tools),
        item(Module::Activity, Section::Apps),
        item(Module::Weather, Section::Status),
    ];
    for span in [128.0, 615.0, 860.0, 1920.0] {
        let geometry = custom(&items, &[], ORDERS[0], metrics(span));
        for edge in 0..4 {
            for scale in [0.5, 1.0, 1.4] {
                for phase in [0.0, 0.5, 1.0] {
                    let areas = geometry
                        .modules()
                        .map(|area| Entry {
                            target: Target::Module(area.item.module),
                            rect: if area.item.module == Module::Activity {
                                geometry.activity.unwrap().at(phase)
                            } else {
                                area.rest
                            },
                        })
                        .chain(geometry.entry);
                    for entry in areas {
                        let (along, depth) = center(entry.rect);
                        let host_depth = 260.0;
                        let (horizontal, vertical) = match edge {
                            0 => (along, depth),
                            1 => (along, host_depth - depth),
                            2 => (host_depth - depth, along),
                            _ => (depth, along),
                        };
                        let horizontal = (horizontal * scale).round() / scale;
                        let vertical = (vertical * scale).round() / scale;
                        let (along, depth) = match edge {
                            0 => (horizontal, vertical),
                            1 => (horizontal, host_depth - vertical),
                            2 => (vertical, host_depth - horizontal),
                            _ => (vertical, horizontal),
                        };
                        assert_eq!(geometry.hit(along, depth, phase), Some(entry.target));
                    }
                }
            }
        }
    }
}

#[test]
fn geometry_is_copy_and_has_fixed_capacity() {
    fn requires_copy<T: Copy>() {}
    requires_copy::<Geometry>();
    assert!(core::mem::size_of::<Geometry>() <= 4096);
    let items = [item(Module::Clock, Section::Tools)];
    let geometry = custom(&items, &[], ORDERS[0], metrics(860.0));
    assert_eq!(geometry.modules().count(), 1);
    assert_eq!(geometry.menu_entries().count(), 1);
    let rect = geometry.module(Module::Clock).unwrap().rest;
    let (along, depth) = center(rect);
    assert_eq!(geometry.hit(along, depth, 0.0), Some(Target::Module(Module::Clock)));
    assert_eq!(geometry.hit(rect.end(), depth, 0.0), None);
}
