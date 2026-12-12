use harbor_icon_collections::{
    view::{self, Drag, DropAction},
    Appearance, Bounds, Item, ItemKind, Layout, Material, Mode, Snapshot, State,
    DEFAULT_COLLECTION_ID,
};
fn item(n: &str) -> Item {
    Item {
        id: n.into(),
        path: format!(r"C:\qa\{n}.txt"),
        original_path: None,
        kind: ItemKind::File,
        automatic: true,
    }
}
fn snapshot(names: &[&str]) -> Snapshot {
    Snapshot {
        entries: names.iter().map(|n| (item(n), false)).collect(),
        complete: true,
    }
}
#[test]
fn defaults_match_organizer_geometry_and_scale() {
    let s = State::defaults();
    let c = s.collection(DEFAULT_COLLECTION_ID).unwrap();
    assert_eq!(c.appearance, Appearance::default());
    assert_eq!(
        (Bounds::default().width, Bounds::default().height),
        (260, 680)
    );
    assert_eq!(c.appearance.icon_scale, 70);
}
#[test]
fn appearance_schema_rejects_unknown() {
    let mut v = serde_json::to_value(Appearance::default()).unwrap();
    v["unknown"] = true.into();
    assert!(serde_json::from_value::<Appearance>(v).is_err());
}
#[test]
fn appearance_ranges_are_enforced() {
    for (scale, space) in [(49, 8), (121, 8), (70, 25)] {
        let mut s = State::defaults();
        s.collection_mut(DEFAULT_COLLECTION_ID)
            .unwrap()
            .appearance
            .icon_scale = scale;
        s.collection_mut(DEFAULT_COLLECTION_ID)
            .unwrap()
            .appearance
            .icon_spacing = space;
        assert!(s.validate().is_err());
    }
}
#[test]
fn first_snapshot_only_seeds_new_entries() {
    let mut s = State::defaults();
    s.desktop_sync(&snapshot(&["old"])).unwrap();
    assert!(s.new_entries.seeded);
    assert!(s.new_entries.collection.is_none());
    assert_eq!(s.collection("files").unwrap().items.len(), 1);
}
#[test]
fn later_arrival_is_in_separate_host() {
    let mut s = State::defaults();
    s.desktop_sync(&snapshot(&["old"])).unwrap();
    s.desktop_sync(&snapshot(&["old", "new"])).unwrap();
    let c = s
        .collection(s.new_entries.collection.as_ref().unwrap())
        .unwrap();
    assert!(c.parent.is_none());
    assert_eq!(c.items[0].id, "new");
}
#[test]
fn disabled_new_entry_collection_uses_role() {
    let mut s = State::defaults();
    s.new_entries.enabled = false;
    s.desktop_sync(&snapshot(&["old"])).unwrap();
    s.desktop_sync(&snapshot(&["old", "new"])).unwrap();
    assert!(!s.new_entries.seeded);
    assert!(s.new_entries.collection.is_none());
    assert_eq!(s.collection("files").unwrap().items.len(), 2);
}
#[test]
fn inbox_missing_reference_is_removed() {
    let mut s = State::defaults();
    s.desktop_sync(&snapshot(&[])).unwrap();
    s.desktop_sync(&snapshot(&["new"])).unwrap();
    let inbox = s.new_entries.collection.clone().unwrap();
    s.desktop_sync(&snapshot(&[])).unwrap();
    assert!(s.collection(&inbox).unwrap().items.is_empty());
}
#[test]
fn incomplete_desktop_preserves_seed_and_geometry() {
    let mut s = State::defaults();
    s.collection_mut(DEFAULT_COLLECTION_ID).unwrap().bounds = Some(Bounds::default());
    let old = s.clone();
    assert!(s
        .desktop_sync(&Snapshot {
            entries: vec![],
            complete: false
        })
        .is_err());
    assert_eq!(s, old);
}
#[test]
fn retired_file_role_is_not_recreated() {
    let mut s = State::defaults();
    s.close_tab("files", false).unwrap();
    s.desktop_sync(&snapshot(&["old"])).unwrap();
    assert!(s.files_retired);
    assert!(s.collection("files").is_none());
    assert!(!s
        .collections
        .iter()
        .any(|c| c.role == harbor_icon_collections::CollectionRole::Files));
}
#[test]
fn classification_change_moves_stable_item() {
    let mut s = State::defaults();
    let mut snap = snapshot(&["one"]);
    s.desktop_sync(&snap).unwrap();
    snap.entries[0].1 = true;
    s.desktop_sync(&snap).unwrap();
    assert!(s.collection("files").unwrap().items.is_empty());
    assert_eq!(
        s.collection(DEFAULT_COLLECTION_ID).unwrap().items[0].id,
        "one"
    );
}
#[test]
fn manual_group_keeps_classification_ownership() {
    let mut s = State::defaults();
    let c = s.create_collection("自定义").unwrap();
    s.add_items(&c, vec![item("one")]).unwrap();
    let mut snap = snapshot(&["one"]);
    snap.entries[0].1 = true;
    s.desktop_sync(&snap).unwrap();
    assert_eq!(s.collection(&c).unwrap().items[0].id, "one");
    assert!(s
        .collection(DEFAULT_COLLECTION_ID)
        .unwrap()
        .items
        .is_empty());
}
#[test]
fn promotion_inherits_lock_material_and_position() {
    let mut s = State::defaults();
    let host = s.create_collection("host").unwrap();
    let tab = s.create_tab(&host, "tab").unwrap();
    let h = s.collection_mut(&host).unwrap();
    h.bounds = Some(Bounds::default());
    h.appearance.locked = true;
    h.appearance.material = Material::Frosted;
    h.appearance.icon_scale = 120;
    h.layout = Layout::List;
    s.move_tab(&host, &tab, 0).unwrap();
    let h = s.collection(&tab).unwrap();
    assert!(h.appearance.locked);
    assert_eq!(h.appearance.material, Material::Frosted);
    assert_eq!(h.bounds, Some(Bounds::default()));
    assert_eq!(h.layout, Layout::List);
    s.validate().unwrap();
}
#[test]
fn detach_preserves_accent_unlocks_and_expands() {
    let mut s = State::defaults();
    let h = s.create_collection("h").unwrap();
    let t = s.create_tab(&h, "t").unwrap();
    s.collection_mut(&h).unwrap().appearance.locked = true;
    s.collection_mut(&h).unwrap().mode = Mode::Collapsed;
    s.collection_mut(&t).unwrap().appearance.accent = 0xff3322;
    s.detach_tab(&t).unwrap();
    let c = s.collection(&t).unwrap();
    assert!(!c.appearance.locked);
    assert!(c.appearance.enabled);
    assert_eq!(c.mode, Mode::Expanded);
    assert_eq!(c.appearance.accent, 0xff3322);
}
#[test]
fn merging_inherits_target_presentation() {
    let mut s = State::defaults();
    let a = s.create_collection("a").unwrap();
    let b = s.create_collection("b").unwrap();
    s.collection_mut(&b).unwrap().layout = Layout::List;
    s.collection_mut(&b).unwrap().appearance.icon_scale = 110;
    s.merge_group(&a, &b).unwrap();
    let c = s.collection(&a).unwrap();
    assert_eq!(c.layout, Layout::List);
    assert_eq!(c.appearance.icon_scale, 110);
    s.validate().unwrap();
}
#[test]
fn close_default_disables_module_retains_original_references() {
    let mut s = State::defaults();
    s.add_items(DEFAULT_COLLECTION_ID, vec![item("one")])
        .unwrap();
    s.close_tab(DEFAULT_COLLECTION_ID, false).unwrap();
    assert!(
        !s.collection(DEFAULT_COLLECTION_ID)
            .unwrap()
            .appearance
            .enabled
    );
    assert_eq!(s.collection(DEFAULT_COLLECTION_ID).unwrap().items.len(), 1);
    s.validate().unwrap();
}
#[test]
fn close_custom_without_transfer_keeps_files_out_of_reference() {
    let mut s = State::defaults();
    let a = s.create_collection("a").unwrap();
    s.add_items(&a, vec![item("one")]).unwrap();
    s.close_tab(&a, false).unwrap();
    s.desktop_sync(&snapshot(&["one"])).unwrap();
    assert!(!s
        .collections
        .iter()
        .flat_map(|c| &c.items)
        .any(|i| i.id == "one"));
}
#[test]
fn close_custom_with_transfer_retains_reference() {
    let mut s = State::defaults();
    let a = s.create_collection("a").unwrap();
    s.add_items(&a, vec![item("one")]).unwrap();
    s.close_tab(&a, true).unwrap();
    assert_eq!(
        s.collection(DEFAULT_COLLECTION_ID).unwrap().items[0].id,
        "one"
    );
}
#[test]
fn tabs_share_host_presentation_keep_individual_accent() {
    let mut s = State::defaults();
    s.collection_mut(DEFAULT_COLLECTION_ID)
        .unwrap()
        .appearance
        .icon_scale = 100;
    s.collection_mut("files").unwrap().appearance.accent = 0xff3322;
    s.sync_presentation();
    assert_eq!(s.collection("files").unwrap().appearance.icon_scale, 100);
    assert_eq!(s.collection("files").unwrap().appearance.accent, 0xff3322);
}
#[test]
fn geometry_grid_list_and_collapsed() {
    let s = State::defaults();
    let mut c = s.collection(DEFAULT_COLLECTION_ID).unwrap().clone();
    let g = view::layout(
        260,
        680,
        &c,
        &["A".into(), "B".into()],
        &(0..40).collect::<Vec<_>>(),
        0,
    );
    assert_eq!(g.tabs.len(), 2);
    assert_eq!(g.viewport.x, 21);
    assert_eq!(g.viewport.y, 65);
    assert!(g.max_scroll > 0);
    c.layout = Layout::List;
    let list = view::layout(260, 680, &c, &[], &[0, 1], 0);
    assert_eq!(list.cells[0].1.x, list.cells[1].1.x);
    c.mode = Mode::Collapsed;
    assert!(view::layout(260, 58, &c, &[], &[0], 0).cells.is_empty());
}
#[test]
fn drag_requires_lift_and_has_exact_actions() {
    let mut d = Drag {
        host: "a".into(),
        tab: "t".into(),
        start: (0, 0),
        lifted: false,
        whole_group: false,
    };
    assert_eq!(
        d.release((100, 100), Some("b"), None, false),
        DropAction::None
    );
    d.lifted = true;
    assert_eq!(
        d.release((100, 100), Some("b"), None, false),
        DropAction::Merge {
            source: "t".into(),
            target: "b".into(),
            tab_only: true
        }
    );
    assert_eq!(
        d.release((100, 100), None, Some(0), true),
        DropAction::Reorder {
            host: "a".into(),
            tab: "t".into(),
            to: 0
        }
    );
    assert_eq!(
        d.release((100, 100), None, None, false),
        DropAction::Detach {
            tab: "t".into(),
            x: 20,
            y: 80
        }
    );
}
#[test]
fn legacy_state_defaults_new_fields() {
    let mut v = serde_json::to_value(State::defaults()).unwrap();
    for k in ["applications_retired", "files_retired", "new_entries"] {
        v.as_object_mut().unwrap().remove(k);
    }
    for c in v["collections"].as_array_mut().unwrap() {
        c.as_object_mut().unwrap().remove("appearance");
    }
    let s: State = serde_json::from_value(v).unwrap();
    assert_eq!(s.new_entries, Default::default());
    assert_eq!(
        s.collection("files").unwrap().appearance,
        Appearance::default()
    );
    s.validate().unwrap();
}
#[test]
fn topology_errors_are_transactionally_preserved() {
    let mut s = State::defaults();
    let before = s.clone();
    assert!(s.merge_group("files", DEFAULT_COLLECTION_ID).is_err());
    assert_eq!(s, before);
    assert!(s.move_tab("missing", "files", 0).is_err());
    assert_eq!(s, before);
}
