use crate::{
    Bounds, Item, ItemKind, Layout, Mode, ScopedRoot, Session, Snapshot, State,
    DEFAULT_COLLECTION_ID,
};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn require(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}
fn fixture(path: &str) -> Item {
    Item {
        id: crate::model::stable_id(path),
        path: path.into(),
        original_path: None,
        kind: ItemKind::File,
        automatic: true,
    }
}
/// 纯模型契约，不枚举目录、不建窗口、不调用 Shell。
pub fn model_check() -> Result<usize, String> {
    let mut count = 0;
    let mut state = State::defaults();
    state.validate()?;
    count += 1;
    require(
        state.delete_collection(DEFAULT_COLLECTION_ID).is_err(),
        "默认集合删除保护失败",
    )?;
    count += 1;
    require(
        state.create_collection(&"字".repeat(81)).is_err() && state.create_collection(" ").is_err(),
        "标题边界失败",
    )?;
    count += 1;
    let a = fixture(r"C:\qa\alpha.txt");
    let b = fixture(r"C:\qa\beta.txt");
    require(
        state.add_items("files", vec![a.clone(), a.clone(), b.clone()])? == 2,
        "同集合去重失败",
    )?;
    count += 1;
    require(
        state.add_items(DEFAULT_COLLECTION_ID, vec![a.clone()])? == 0,
        "跨集合去重失败",
    )?;
    count += 1;
    let custom = state.create_collection("工作")?;
    state.move_item("files", &custom, &a.id)?;
    require(
        state.collection(&custom).unwrap().items[0].id == a.id
            && state.collection("files").unwrap().items.len() == 1,
        "移动稳定 ID 失败",
    )?;
    count += 1;
    state.move_item(&custom, "files", &a.id)?;
    state.reorder("files", &a.id, 0)?;
    require(
        state.collection("files").unwrap().items[0].id == a.id,
        "项目顺序失败",
    )?;
    count += 1;
    require(state.search("files", "ALPHA qa").len() == 1, "多词搜索失败")?;
    count += 1;
    state.rename(&custom, "工作集")?;
    require(
        state.collection(&custom).unwrap().title == "工作集",
        "集合改名失败",
    )?;
    count += 1;
    state.remove_item("files", &a.id)?;
    require(
        state.dismissed.iter().any(|path| path == &a.path),
        "移出自动引用未记 dismissed",
    )?;
    count += 1;
    let snap = Snapshot {
        entries: vec![(a.clone(), false), (b.clone(), false)],
        complete: true,
    };
    state.sync(&snap)?;
    require(
        state.collection("files").unwrap().items.len() == 1,
        "dismissed 被重新加入",
    )?;
    count += 1;
    let before = state.clone();
    require(
        state
            .sync(&Snapshot {
                entries: vec![],
                complete: false,
            })
            .is_err()
            && state == before,
        "不完整快照破坏状态",
    )?;
    count += 1;
    state.collection_mut(&custom).unwrap().bounds = Some(Bounds::default());
    let tab = state.create_tab(&custom, "子页")?;
    require(state.active(&custom).unwrap().id == tab, "活动页失败")?;
    count += 1;
    state.move_tab(&custom, &tab, 0)?;
    require(
        state.host_id(&custom) == Some(tab.as_str())
            && state.collection(&tab).unwrap().bounds == Some(Bounds::default()),
        "标签首位提升未继承几何",
    )?;
    count += 1;
    state.delete_collection(&tab)?;
    require(
        state.collection(&custom).unwrap().parent.is_none()
            && state.collection(&custom).unwrap().bounds == Some(Bounds::default()),
        "关闭宿主未提升首子页",
    )?;
    count += 1;
    let detached = state.create_tab(&custom, "分离页")?;
    state.detach_tab(&detached)?;
    require(
        state.host_id(&detached) == Some(detached.as_str()),
        "标签分离失败",
    )?;
    count += 1;
    state.merge_group(&detached, &custom)?;
    require(
        state.host_id(&detached) == Some(custom.as_str()),
        "标签合并失败",
    )?;
    count += 1;
    state.collection_mut("files").unwrap().layout = Layout::List;
    state.collection_mut("files").unwrap().mode = Mode::Collapsed;
    state.reset("files")?;
    require(
        state.collection("files").unwrap().layout == Layout::Icons
            && state.collection("files").unwrap().items.len() == 1,
        "重置丢失文件引用",
    )?;
    count += 1;
    let mut limits = State::defaults();
    while limits.collections.len() < 64 {
        limits.create_collection("集合")?;
    }
    require(limits.create_collection("超限").is_err(), "64 集合上限失败")?;
    count += 1;
    state.validate()?;
    Ok(count)
}

#[derive(Debug, Serialize)]
pub struct QaReport {
    pub model_cases: usize,
    pub file_cases: usize,
    pub storage_cases: usize,
    pub crash_cases: usize,
    pub native_cases: usize,
    pub foreground_preserved: bool,
    pub input_desktop_preserved: bool,
    pub fixture_bytes_preserved: bool,
}
pub fn run(new_directory: &Path) -> Result<QaReport, String> {
    if !new_directory.is_absolute() {
        return Err("QA 需要尚不存在的新目录绝对路径".into());
    }
    fs::create_dir(new_directory).map_err(|e| format!("QA 独占目录创建失败：{e}"))?;
    let result = (|| -> Result<QaReport, String> {
        let model_cases = model_check()?;
        let files = new_root(new_directory, "files")?;
        let file_cases = file_checks(&files)?;
        let storage_cases = storage_checks(new_directory)?;
        let crash_cases = crate::session::crash_checks(&new_root(new_directory, "crash")?)?;
        let native = new_root(new_directory, "native")?;
        fs::write(native.join("native.txt"), b"owned native fixture\n")
            .map_err(|e| e.to_string())?;
        let native_cases = crate::native::hidden_check(&native)?;
        Ok(QaReport {
            model_cases,
            file_cases,
            storage_cases,
            crash_cases,
            native_cases,
            foreground_preserved: true,
            input_desktop_preserved: true,
            fixture_bytes_preserved: true,
        })
    })();
    let evidence = match &result {
        Ok(report) => serde_json::to_vec_pretty(report).map_err(|e| e.to_string())?,
        Err(error) => {
            serde_json::to_vec_pretty(&serde_json::json!({"status":"failed","error":error}))
                .map_err(|e| e.to_string())?
        }
    };
    crate::store::write_new(&new_directory.join("result.json"), &evidence)?;
    result
}
fn new_root(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let path = parent.join(name);
    fs::create_dir(&path).map_err(|e| e.to_string())?;
    Ok(path)
}
fn file_checks(root: &Path) -> Result<usize, String> {
    let data = b"HarborDock organizer39 actual bytes\r\n";
    fs::write(root.join("sample.txt"), data).map_err(|e| e.to_string())?;
    fs::create_dir(root.join("folder")).map_err(|e| e.to_string())?;
    fs::write(
        root.join("folder").join("nested.txt"),
        b"never recursively scanned",
    )
    .map_err(|e| e.to_string())?;
    let mut cases = 0;
    let mut session = Session::open(root)?;
    require(session.sync_root()? == 2, "根目录完整枚举或文件夹引用失败")?;
    cases += 1;
    require(session.sync_root()? == 0, "重复同步不幂等")?;
    cases += 1;
    let file_id = session
        .state()
        .collection("files")
        .unwrap()
        .items
        .iter()
        .find(|item| item.name() == "sample.txt")
        .ok_or("缺少实际文件")?
        .id
        .clone();
    let custom = session.edit(|state| state.create_collection("实际文件"))?;
    session.edit(|state| state.move_item("files", &custom, &file_id))?;
    session.archive(&custom, &file_id)?;
    require(!root.join("sample.txt").exists(), "归档未移动实际文件")?;
    cases += 1;
    fs::write(root.join("sample.txt"), b"restore collision").map_err(|e| e.to_string())?;
    require(
        session.restore(&custom, &file_id).is_err()
            && fs::read(root.join("sample.txt")).map_err(|e| e.to_string())?
                == b"restore collision",
        "还原冲突覆盖了同名文件",
    )?;
    cases += 1;
    fs::remove_file(root.join("sample.txt")).map_err(|e| e.to_string())?;
    session.restore(&custom, &file_id)?;
    require(
        fs::read(root.join("sample.txt")).map_err(|e| e.to_string())? == data,
        "还原字节不一致",
    )?;
    cases += 1;
    session.rename_file(&custom, &file_id, "renamed.txt")?;
    require(
        !root.join("sample.txt").exists()
            && fs::read(root.join("renamed.txt")).map_err(|e| e.to_string())? == data,
        "实际改名或字节核对失败",
    )?;
    cases += 1;
    session.create_shortcut(&custom, &file_id, "actual-link.lnk")?;
    require(
        crate::model::path_key(
            &crate::shortcut::target(&root.join("actual-link.lnk"))?.to_string_lossy(),
        ) == crate::model::path_key(&root.join("renamed.txt").to_string_lossy()),
        ".lnk 目标未经过真实 Shell 核对",
    )?;
    cases += 1;
    let link = session
        .state()
        .collection(&custom)
        .unwrap()
        .items
        .iter()
        .find(|item| item.kind == ItemKind::Shortcut)
        .ok_or("快捷方式引用缺失")?
        .clone();
    let link_bytes = fs::read(&link.path).map_err(|e| e.to_string())?;
    session.archive(&custom, &link.id)?;
    session.restore(&custom, &link.id)?;
    require(
        fs::read(&link.path).map_err(|e| e.to_string())? == link_bytes,
        "快捷方式归档还原改变字节",
    )?;
    cases += 1;
    let snapshot = session.state().clone();
    fs::write(root.join("collision.txt"), b"existing collision bytes")
        .map_err(|e| e.to_string())?;
    require(
        session
            .rename_file(&custom, &file_id, "collision.txt")
            .is_err()
            && session.state() == &snapshot
            && fs::read(root.join("collision.txt")).map_err(|e| e.to_string())?
                == b"existing collision bytes"
            && fs::read(root.join("renamed.txt")).map_err(|e| e.to_string())? == data,
        "改名冲突改变状态",
    )?;
    cases += 1;
    require(
        session
            .import(&custom, &root.join("..").join("outside.txt"))
            .is_err(),
        "越界导入被准入",
    )?;
    cases += 1;
    require(Session::open(root).is_err(), "同根目录并行实例没有互斥")?;
    cases += 1;
    let id = custom.clone();
    session.edit(|state| {
        state.collection_mut(&id).unwrap().bounds = Some(Bounds {
            x: 300,
            y: 240,
            width: 900,
            height: 600,
        });
        state.selected_host = id;
        Ok(())
    })?;
    let snapshot = session.state().clone();
    drop(session);
    let reopened = Session::open(root)?;
    require(
        reopened.state() == &snapshot,
        "集合、顺序或位置重启恢复不一致",
    )?;
    cases += 1;
    Ok(cases)
}
fn storage_checks(parent: &Path) -> Result<usize, String> {
    let mut cases = 0;
    let root = new_root(parent, "storage")?;
    let mut session = Session::open(&root)?;
    session.edit(|state| state.rename("files", "备份布局"))?;
    let backup_state = session.state().clone();
    session.edit(|state| state.rename("files", "新布局"))?;
    let path = session.store_path().to_owned();
    drop(session);
    fs::write(&path, b"{damaged-layout").map_err(|e| e.to_string())?;
    let mut recovered = Session::open(&root)?;
    require(
        recovered.state() == &backup_state && recovered.status() == crate::LoadStatus::Recovered,
        "损坏状态未回退有效备份",
    )?;
    cases += 1;
    recovered.edit(|state| state.rename("files", "已恢复"))?;
    drop(recovered);
    let preserved = fs::read_dir(path.parent().unwrap())
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("collections.json.corrupt-")
        })
        .any(|entry| fs::read(entry.path()).ok().as_deref() == Some(b"{damaged-layout"));
    require(preserved, "损坏状态原字节未独占保留")?;
    cases += 1;
    let mut future: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    future["version"] = 999.into();
    let bytes = serde_json::to_vec(&future).map_err(|e| e.to_string())?;
    fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    let mut protected = Session::open(&root)?;
    require(
        !protected.writable()
            && protected
                .edit(|state| state.rename("files", "禁止覆盖"))
                .is_err(),
        "未来版本写入未阻止",
    )?;
    cases += 1;
    drop(protected);
    require(
        fs::read(&path).map_err(|e| e.to_string())? == bytes,
        "未来版本原字节被改变",
    )?;
    cases += 1;
    let other = new_root(parent, "stale")?;
    let mut session = Session::open(&other)?;
    session.edit(|_| Ok(()))?;
    let path = session.store_path().to_owned();
    let before = session.state().clone();
    let mut bytes = fs::read(&path).map_err(|e| e.to_string())?;
    bytes.push(b' ');
    fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    require(
        session
            .edit(|state| state.rename("files", "过期写入"))
            .is_err()
            && session.state() == &before
            && fs::read(&path).map_err(|e| e.to_string())? == bytes,
        "快照并发冲突丢失外部写入",
    )?;
    cases += 1;
    drop(session);
    let root = new_root(parent, "reader")?;
    let mut session = Session::open(&root)?;
    session.edit(|_| Ok(()))?;
    #[cfg(windows)]
    {
        use std::{fs::OpenOptions, io::Read, os::windows::fs::OpenOptionsExt};
        let path = session.store_path().to_owned();
        let original = fs::read(&path).map_err(|e| e.to_string())?;
        let mut reader = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x4)
            .open(&path)
            .map_err(|e| e.to_string())?;
        session.edit(|state| state.rename("files", "共享DELETE读取"))?;
        let mut old = Vec::new();
        reader.read_to_end(&mut old).map_err(|e| e.to_string())?;
        require(
            old == original && fs::read(&path).map_err(|e| e.to_string())? != old,
            "ReplaceFileW 未保留共享 DELETE 的原读快照",
        )?;
        cases += 1;
    }
    let _ = ScopedRoot::open(&root)?;
    Ok(cases)
}

#[cfg(test)]
mod tests {
    #[test]
    fn p5_org01_to_org04_model_cases() {
        assert_eq!(super::model_check().unwrap(), 19);
    }
}
