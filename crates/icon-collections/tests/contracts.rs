use harbor_icon_collections::{
    Bounds, Item, ItemKind, Layout, Snapshot, State, DEFAULT_COLLECTION_ID,
};

fn item(id: &str, path: &str) -> Item {
    Item {
        id: id.into(),
        path: path.into(),
        original_path: None,
        kind: ItemKind::File,
        automatic: true,
    }
}

#[test]
fn default_role_and_files_are_real_separate_tabs() {
    let state = State::defaults();
    assert_eq!(state.tabs(DEFAULT_COLLECTION_ID).len(), 2);
    state.validate().unwrap();
}
#[test]
fn failed_target_does_not_remove_source() {
    let mut state = State::defaults();
    state
        .add_items("files", vec![item("one", r"C:\qa\one.txt")])
        .unwrap();
    let before = state.clone();
    assert!(state.move_item("files", "missing", "one").is_err());
    assert_eq!(state, before);
}
#[test]
fn case_variant_is_one_reference() {
    let mut state = State::defaults();
    assert_eq!(
        state
            .add_items(
                "files",
                vec![item("one", r"C:\qa\ONE.txt"), item("two", r"c:\qa\one.txt")]
            )
            .unwrap(),
        1
    );
}
#[test]
fn removing_automatic_reference_survives_later_complete_snapshots() {
    let mut state = State::defaults();
    let one = item("one", r"C:\qa\one.txt");
    let snapshot = Snapshot {
        entries: vec![(one.clone(), false)],
        complete: true,
    };
    state.sync(&snapshot).unwrap();
    state.remove_item("files", "one").unwrap();
    state
        .sync(&Snapshot {
            entries: vec![],
            complete: true,
        })
        .unwrap();
    state.sync(&snapshot).unwrap();
    assert!(state.collection("files").unwrap().items.is_empty());
}
#[test]
fn removing_custom_automatic_reference_also_dismisses() {
    let mut state = State::defaults();
    let custom = state.create_collection("自定义").unwrap();
    let one = item("one", r"C:\qa\one.txt");
    state.add_items(&custom, vec![one.clone()]).unwrap();
    state.remove_item(&custom, "one").unwrap();
    state
        .sync(&Snapshot {
            entries: vec![(one, false)],
            complete: true,
        })
        .unwrap();
    assert!(state.collection("files").unwrap().items.is_empty());
}
#[test]
fn explicit_import_can_restore_a_dismissed_reference() {
    let mut state = State::defaults();
    let one = item("one", r"C:\qa\one.txt");
    state.add_items("files", vec![one.clone()]).unwrap();
    state.remove_item("files", "one").unwrap();
    state.add_items("files", vec![one]).unwrap();
    assert!(state.dismissed.is_empty());
    assert!(state.collection("files").unwrap().dismissed.is_empty());
}
#[test]
fn incomplete_snapshot_preserves_layout_order_and_items() {
    let mut state = State::defaults();
    state
        .add_items("files", vec![item("one", r"C:\qa\one.txt")])
        .unwrap();
    state.collection_mut("files").unwrap().layout = Layout::List;
    let before = state.clone();
    assert!(state
        .sync(&Snapshot {
            entries: vec![],
            complete: false
        })
        .is_err());
    assert_eq!(state, before);
}
#[test]
fn archived_reference_is_not_removed_when_source_leaves_root() {
    let mut state = State::defaults();
    let mut one = item("one", r"C:\qa\.HarborDock39\collections\files\one.txt");
    one.original_path = Some(r"C:\qa\one.txt".into());
    state.add_items("files", vec![one]).unwrap();
    state
        .sync(&Snapshot {
            entries: vec![],
            complete: true,
        })
        .unwrap();
    assert_eq!(state.collection("files").unwrap().items.len(), 1);
    assert!(state.remove_item("files", "one").is_err());
}
#[test]
fn complete_snapshot_keeps_existing_ids_and_user_order() {
    let mut state = State::defaults();
    let one = item("one", r"C:\qa\one.txt");
    let two = item("two", r"C:\qa\two.txt");
    state
        .add_items("files", vec![two.clone(), one.clone()])
        .unwrap();
    state
        .sync(&Snapshot {
            entries: vec![(one, false), (two, false)],
            complete: true,
        })
        .unwrap();
    assert_eq!(
        state
            .collection("files")
            .unwrap()
            .items
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        ["two", "one"]
    );
}
#[test]
fn deleting_host_promotes_first_child_and_keeps_active_page_and_bounds() {
    let mut state = State::defaults();
    let host = state.create_collection("宿主").unwrap();
    state.collection_mut(&host).unwrap().bounds = Some(Bounds::default());
    let first = state.create_tab(&host, "首子页").unwrap();
    let active = state.create_tab(&host, "活动页").unwrap();
    state.delete_collection(&host).unwrap();
    assert_eq!(state.host_id(&active), Some(first.as_str()));
    assert_eq!(state.active(&first).unwrap().id, active);
    assert_eq!(
        state.collection(&first).unwrap().bounds,
        Some(Bounds::default())
    );
    state.validate().unwrap();
}
#[test]
fn deleting_collection_keeps_archived_file_reference() {
    let mut state = State::defaults();
    let host = state.create_collection("宿主").unwrap();
    let mut one = item("one", r"C:\qa\.HarborDock39\collections\c1\one.txt");
    one.original_path = Some(r"C:\qa\one.txt".into());
    state.add_items(&host, vec![one.clone()]).unwrap();
    state.delete_collection(&host).unwrap();
    assert_eq!(
        state.collection(DEFAULT_COLLECTION_ID).unwrap().items[0],
        one
    );
}
#[test]
fn reorder_to_front_can_promote_default_as_child_without_losing_protection() {
    let mut state = State::defaults();
    state.move_tab(DEFAULT_COLLECTION_ID, "files", 0).unwrap();
    assert_eq!(state.host_id(DEFAULT_COLLECTION_ID), Some("files"));
    assert!(state.delete_collection(DEFAULT_COLLECTION_ID).is_err());
    state.validate().unwrap();
}
#[test]
fn detach_host_promotes_its_siblings_and_preserves_default() {
    let mut state = State::defaults();
    state.detach_tab(DEFAULT_COLLECTION_ID).unwrap();
    assert_eq!(state.host_id("files"), Some("files"));
    assert_eq!(
        state.host_id(DEFAULT_COLLECTION_ID),
        Some(DEFAULT_COLLECTION_ID)
    );
    state.validate().unwrap();
}
#[test]
fn state_rejects_cycle_dangling_active_and_duplicate_ids() {
    let mut state = State::defaults();
    state.collection_mut(DEFAULT_COLLECTION_ID).unwrap().parent = Some("files".into());
    assert!(state.validate().is_err());
    let mut state = State::defaults();
    state
        .collection_mut(DEFAULT_COLLECTION_ID)
        .unwrap()
        .active_tab = Some("missing".into());
    assert!(state.validate().is_err());
    let mut state = State::defaults();
    state.collections.push(state.collections[0].clone());
    assert!(state.validate().is_err());
}
#[test]
fn bounds_reject_invalid_sizes_without_losing_saved_values() {
    assert!(Bounds {
        width: 0,
        ..Bounds::default()
    }
    .validate()
    .is_err());
    assert!(Bounds {
        x: -40,
        y: -60,
        width: 900,
        height: 600
    }
    .validate()
    .is_ok());
}
#[test]
fn current_schema_rejects_duplicate_and_unknown_fields() {
    let state = serde_json::to_string(&State::defaults()).unwrap();
    let unknown = state.replacen('{', "{\"unknown\":true,", 1);
    assert!(serde_json::from_str::<State>(&unknown).is_err());
    let duplicate = state.replacen('{', "{\"next_id\":999,", 1);
    assert!(serde_json::from_str::<State>(&duplicate).is_err());
}

#[test]
fn reimport_old_path_after_rename_retains_both_project_identities() {
    let mut state = State::defaults();
    state
        .add_items("files", vec![item("stable", r"C:\qa\old.txt")])
        .unwrap();
    state.collection_mut("files").unwrap().items[0].path = r"C:\qa\renamed.txt".into();
    state
        .add_items("files", vec![item("stable", r"C:\qa\old.txt")])
        .unwrap();
    let items = &state.collection("files").unwrap().items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id, "stable");
    assert_ne!(items[0].id, items[1].id);
    state.validate().unwrap();
}

#[test]
fn snapshot_old_path_after_rename_uses_an_independent_identity() {
    let mut state = State::defaults();
    state
        .add_items("files", vec![item("stable", r"C:\qa\old.txt")])
        .unwrap();
    state.collection_mut("files").unwrap().items[0].path = r"C:\qa\renamed.txt".into();
    assert_eq!(
        state
            .sync(&Snapshot {
                entries: vec![
                    (item("stable", r"C:\qa\old.txt"), false),
                    (item("new-path-id", r"C:\qa\renamed.txt"), false)
                ],
                complete: true,
            })
            .unwrap(),
        1
    );
    let items = &state.collection("files").unwrap().items;
    assert_eq!(items[0].id, "stable");
    assert_ne!(items[0].id, items[1].id);
    state.validate().unwrap();
}
