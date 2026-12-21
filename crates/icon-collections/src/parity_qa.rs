//! .45 的真实文件、来源适配、窗口消息和存储恢复核对。
use crate::{
    desktop::{self, DesktopRoots, Watcher},
    Bounds, Layout, Material, Session, State, DEFAULT_COLLECTION_ID,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
fn make(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let p = parent.join(name);
    fs::create_dir(&p).map_err(|e| e.to_string())?;
    Ok(p)
}
fn put(p: &Path, b: &[u8]) -> Result<(), String> {
    fs::write(p, b).map_err(|e| e.to_string())
}
fn bytes(p: &Path) -> Result<Vec<u8>, String> {
    fs::read(p).map_err(|e| e.to_string())
}
fn digest(p: &Path) -> Result<String, String> {
    Ok(format!("{:x}", Sha256::digest(bytes(p)?)))
}
pub fn run(root: &Path) -> Result<serde_json::Value, String> {
    if !root.is_absolute() {
        return Err("QA 需要新绝对目录".into());
    }
    fs::create_dir(root).map_err(|e| e.to_string())?;
    let result = (|| {
        let regression = crate::run_qa(&root.join("regression39"))?;
        let regression_count = regression.model_cases
            + regression.file_cases
            + regression.storage_cases
            + regression.crash_cases
            + regression.native_cases;
        let migration = migration_checks(&make(root, "migration-v1")?)?;
        let desktop = desktop_checks(&make(root, "desktop-adapter")?)?;
        let native_root = make(root, "native45")?;
        let user = make(&native_root, "user")?;
        let public = make(&native_root, "public")?;
        make(&native_root, "state")?;
        put(&user.join("user-owned.txt"), b"owned user desktop fixture")?;
        put(
            &public.join("public-owned.cmd"),
            b"@rem owned public desktop fixture",
        )?;
        let native = crate::hosts::native_checks(&native_root)?;
        let system=DesktopRoots::system().map(|r|{let scan=desktop::scan(&r);serde_json::json!({"known_folders_resolved":true,"snapshot_complete":scan.snapshot.complete,"entry_count":scan.snapshot.entries.len(),"error_count":scan.errors.len(),"errors":scan.errors.iter().take(5).collect::<Vec<_>>(),"system_desktop_write":"not_executed"})}).map_err(|e|e.to_string())?;
        Ok(
            serde_json::json!({"status":"passed","regression39":regression,"regression39_count":regression_count,"migration":migration,"desktop":desktop,"native":native,"system_desktop":system,"controlled_sources_only_for_writes":true}),
        )
    })();
    let value = match &result {
        Ok(v) => v.clone(),
        Err(e) => serde_json::json!({"status":"failed","error":e}),
    };
    crate::store::write_new(
        &root.join("result.json"),
        &serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?,
    )?;
    result
}
fn desktop_checks(root: &Path) -> Result<serde_json::Value, String> {
    let user = make(root, "user")?;
    let public = make(root, "public")?;
    let state_root = make(root, "state")?;
    let untouched = user.join("third-party-fixture.txt");
    let pubfile = public.join("third-party-fixture.cmd");
    put(&untouched, b"third-party original fixture never modified")?;
    put(&pubfile, b"@rem immutable public fixture")?;
    let folder = make(&user, "folder")?;
    put(&folder.join("nested.txt"), b"not enumerated")?;
    let untouched_hash = digest(&untouched)?;
    let pub_hash = digest(&pubfile)?;
    let roots = DesktopRoots::controlled(user.clone(), public.clone())?;
    let mut checks = Vec::<String>::new();
    macro_rules! check {
        ($name:expr,$ok:expr) => {{
            if !($ok) {
                return Err(format!("桌面契约失败：{}", $name));
            }
            checks.push($name.into());
        }};
    }
    let scan = desktop::scan(&roots);
    check!(
        "complete_two_sources",
        scan.snapshot.complete && scan.snapshot.entries.len() == 3
    );
    check!(
        "nonrecursive",
        !scan
            .snapshot
            .entries
            .iter()
            .any(|(i, _)| i.path.contains("nested.txt"))
    );
    check!(
        "source_scan_preserves_bytes",
        digest(&untouched)? == untouched_hash && digest(&pubfile)? == pub_hash
    );
    let mut session = Session::open_desktops(&state_root, &roots)?;
    session.sync_desktop(&scan.snapshot)?;
    check!(
        "first_scan_baseline",
        session.state().new_entries.seeded && session.state().new_entries.collection.is_none()
    );
    check!(
        "roles_classify",
        session
            .state()
            .collection(DEFAULT_COLLECTION_ID)
            .unwrap()
            .items
            .len()
            == 1
            && session.state().collection("files").unwrap().items.len() == 2
    );
    let original = session.state().clone();
    check!(
        "incomplete_keeps_everything",
        session
            .sync_desktop(&crate::Snapshot {
                entries: vec![],
                complete: false
            })
            .is_err()
            && session.state() == &original
    );
    let watched = Watcher::start(roots.clone())?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while watched.poll().is_none() {
        if Instant::now() > deadline {
            return Err("来源 watcher 首扫超时".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let arrival = user.join("arrival.txt");
    put(&arrival, b"owned mutable transaction fixture")?;
    let deadline = Instant::now() + Duration::from_secs(4);
    let watched_scan = loop {
        if let Some(scan) = watched.poll() {
            if scan
                .snapshot
                .entries
                .iter()
                .any(|(i, _)| Path::new(&i.path) == arrival)
            {
                break scan;
            }
        }
        if Instant::now() > deadline {
            return Err("来源 watcher 变更超时".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    check!(
        "native_notification_debounced",
        watched_scan.snapshot.complete
    );
    session.sync_desktop(&watched_scan.snapshot)?;
    let inbox = session
        .state()
        .new_entries
        .collection
        .clone()
        .ok_or("新增收纳未创建")?;
    check!(
        "arrival_own_collection",
        session.state().collection(&inbox).unwrap().items.len() == 1
    );
    let arrival_id = session.state().collection(&inbox).unwrap().items[0]
        .id
        .clone();
    let newname = "renamed.txt";
    session.rename_file(&inbox, &arrival_id, newname)?;
    check!(
        "desktop_actual_rename",
        !arrival.exists() && bytes(&user.join(newname))? == b"owned mutable transaction fixture"
    );
    session.archive(&inbox, &arrival_id)?;
    check!("desktop_actual_archive", !user.join(newname).exists());
    let archived = session.state().collection(&inbox).unwrap().items[0]
        .path
        .clone();
    session.sync_desktop(&desktop::scan(&roots).snapshot)?;
    check!(
        "archived_reference_maintained",
        session
            .state()
            .collection(&inbox)
            .unwrap()
            .items
            .iter()
            .any(|i| i.id == arrival_id && i.path == archived)
    );
    put(&user.join(newname), b"owned collision")?;
    check!(
        "restore_collision_preserves_both",
        session.restore(&inbox, &arrival_id).is_err()
            && bytes(&user.join(newname))? == b"owned collision"
            && Path::new(&archived).exists()
    );
    fs::remove_file(user.join(newname)).map_err(|e| e.to_string())?;
    session.restore(&inbox, &arrival_id)?;
    check!(
        "restore_original_desktop",
        bytes(&user.join(newname))? == b"owned mutable transaction fixture"
    );
    session.create_shortcut(&inbox, &arrival_id, "owned-link.lnk")?;
    check!(
        "actual_shell_link",
        crate::shortcut::target(&user.join("owned-link.lnk"))? == user.join(newname)
    );
    session.sync_desktop(&desktop::scan(&roots).snapshot)?;
    check!(
        "no_duplicate_after_shortcut",
        session
            .state()
            .collections
            .iter()
            .flat_map(|c| &c.items)
            .filter(|i| Path::new(&i.path) == user.join("owned-link.lnk"))
            .count()
            == 1
    );
    let other = session.edit(|s| s.create_collection("用户手动分组"))?;
    let kept_id = session
        .state()
        .collection("files")
        .unwrap()
        .items
        .iter()
        .find(|i| Path::new(&i.path) == untouched)
        .unwrap()
        .id
        .clone();
    session.edit(|s| s.move_item("files", &other, &kept_id))?;
    session.sync_desktop(&desktop::scan(&roots).snapshot)?;
    check!(
        "manual_collection_not_duplicated",
        session
            .state()
            .collection(&other)
            .unwrap()
            .items
            .iter()
            .any(|i| i.id == kept_id)
    );
    session.edit(|s| s.remove_item(&other, &kept_id))?;
    session.sync_desktop(&desktop::scan(&roots).snapshot)?;
    check!(
        "dismissed_kept_out",
        !session
            .state()
            .collections
            .iter()
            .flat_map(|c| &c.items)
            .any(|i| Path::new(&i.path) == untouched)
    );
    session.import(&other, &untouched)?;
    check!(
        "explicit_reimport",
        session.state().collection(&other).unwrap().items.len() == 1
    );
    let old_state = session.state().clone();
    let store = session.store_path().to_owned();
    drop(session);
    let mut restored = Session::open_desktops(&state_root, &roots)?;
    check!("desktop_binding_restart", restored.state() == &old_state);
    let external = bytes(&store)?;
    let mut conflict = external.clone();
    conflict.push(b' ');
    put(&store, &conflict)?;
    check!(
        "external_state_conflict",
        restored.edit(|s| s.rename(&other, "外部冲突")).is_err() && bytes(&store)? == conflict
    );
    drop(restored);
    let mut future: serde_json::Value =
        serde_json::from_slice(&external).map_err(|e| e.to_string())?;
    future["version"] = 999.into();
    let future = serde_json::to_vec(&future).map_err(|e| e.to_string())?;
    put(&store, &future)?;
    let mut protected = Session::open_desktops(&state_root, &roots)?;
    check!(
        "future_version_protected",
        !protected.writable()
            && protected.edit(|s| s.rename(&other, "覆盖")).is_err()
            && bytes(&store)? == future
    );
    drop(protected);
    drop(watched);
    check!(
        "immutable_sources_preserved",
        digest(&untouched)? == untouched_hash
            && digest(&pubfile)? == pub_hash
            && bytes(&folder.join("nested.txt"))? == b"not enumerated"
    );
    Ok(
        serde_json::json!({"checks":checks,"count":checks.len(),"third_party_bytes_preserved":true,"two_desktop_adapter":true,"watcher_stopped":true}),
    )
}

pub fn restart_write(root: &Path) -> Result<serde_json::Value, String> {
    fs::create_dir(root).map_err(|e| e.to_string())?;
    let user = make(root, "user")?;
    let public = make(root, "public")?;
    let state = make(root, "state")?;
    put(&user.join("immutable.txt"), b"process restart fixture")?;
    let roots = DesktopRoots::controlled(user, public)?;
    let mut session = Session::open_desktops(&state, &roots)?;
    session.sync_desktop(&desktop::scan(&roots).snapshot)?;
    session.edit(|s| {
        let id = s.create_collection("进程重启宿主")?;
        let c = s.collection_mut(&id).unwrap();
        c.bounds = Some(Bounds {
            x: 260,
            y: 160,
            ..Bounds::default()
        });
        c.appearance.locked = true;
        c.appearance.material = Material::Frosted;
        c.layout = Layout::List;
        s.create_tab(&id, "进程重启页")?;
        Ok(())
    })?;
    let expected = serde_json::to_vec(session.state()).map_err(|e| e.to_string())?;
    crate::store::write_new(&root.join("expected.json"), &expected)?;
    Ok(
        serde_json::json!({"status":"passed","mode":"restart-write","state_sha256":format!("{:x}",Sha256::digest(expected))}),
    )
}
pub fn restart_read(root: &Path) -> Result<serde_json::Value, String> {
    let roots = DesktopRoots::controlled(root.join("user"), root.join("public"))?;
    let session = Session::open_desktops(&root.join("state"), &roots)?;
    let expected: State =
        serde_json::from_slice(&bytes(&root.join("expected.json"))?).map_err(|e| e.to_string())?;
    if session.state() != &expected
        || bytes(&root.join("user/immutable.txt"))? != b"process restart fixture"
    {
        return Err("跨进程重启状态或文件字节不一致".into());
    }
    crate::hosts::restore_check(session, Some(roots))?;
    Ok(
        serde_json::json!({"status":"passed","mode":"restart-read","state_restored":true,"native_hosts_restored":true,"bytes_preserved":true}),
    )
}

fn migration_checks(root: &Path) -> Result<serde_json::Value, String> {
    let mut session = Session::open(root)?;
    session.edit(|s| {
        s.collection_mut(DEFAULT_COLLECTION_ID).unwrap().bounds = Some(Bounds {
            x: 320,
            y: 180,
            ..Bounds::default()
        });
        s.rename("files", "旧版文件")
    })?;
    let expected = session.state().clone();
    let path = session.store_path().to_owned();
    drop(session);
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&bytes(&path)?).map_err(|e| e.to_string())?;
    legacy["version"] = 1.into();
    let object = legacy["state"].as_object_mut().unwrap();
    for key in ["applications_retired", "files_retired", "new_entries"] {
        object.remove(key);
    }
    for c in legacy["state"]["collections"].as_array_mut().unwrap() {
        c.as_object_mut().unwrap().remove("appearance");
    }
    let legacy = serde_json::to_vec(&legacy).map_err(|e| e.to_string())?;
    put(&path, &legacy)?;
    let mut session = Session::open(root)?;
    if session.state() != &expected || bytes(&path)? != legacy {
        return Err("v1 布局加载改变原状态或字节".into());
    }
    session.edit(|_| Ok(()))?;
    let upgraded: serde_json::Value =
        serde_json::from_slice(&bytes(&path)?).map_err(|e| e.to_string())?;
    if upgraded["version"] != 2 || session.state() != &expected {
        return Err("v1 显式保存迁移失败".into());
    }
    if bytes(&crate::store::sidecar(&path, ".bak"))? != legacy {
        return Err("v1 原文备份不一致".into());
    }
    Ok(
        serde_json::json!({"count":3,"checks":["v1_read_preserves_layout_and_bytes","explicit_save_migrates_v2","v1_original_backup_exact"]}),
    )
}
