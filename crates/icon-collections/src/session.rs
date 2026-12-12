use crate::{
    model::{path_key, valid_id, ItemKind},
    scope::{self, ScopedRoot},
    store::{self, Store},
    Snapshot, State,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u32,
    source: PathBuf,
    destination: PathBuf,
    fingerprint: String,
    before: State,
    after: State,
    temporary_source: bool,
}

impl Journal {
    fn validate_transition(&self) -> Result<(), String> {
        let mut expected = self.after.clone();
        if self.temporary_source {
            let added: Vec<(&str, &crate::Item)> = self
                .after
                .collections
                .iter()
                .flat_map(|c| c.items.iter().map(move |item| (c.id.as_str(), item)))
                .filter(|(_, item)| {
                    !self
                        .before
                        .collections
                        .iter()
                        .flat_map(|c| &c.items)
                        .any(|old| old.id == item.id)
                })
                .collect();
            if added.len() != 1 {
                return Err("快捷方式事务须恰好新增一项".into());
            }
            let (collection, item) = added[0];
            expected = self.before.clone();
            if item.kind != ItemKind::Shortcut
                || Path::new(&item.path) != self.destination
                || item.original_path.is_some()
                || item.automatic
                || expected.add_items(collection, vec![item.clone()])? != 1
                || expected != self.after
            {
                return Err("快捷方式事务前后状态不一致".into());
            }
        } else {
            let mut found = false;
            for c in &mut expected.collections {
                for item in &mut c.items {
                    let old = self
                        .before
                        .collections
                        .iter()
                        .flat_map(|c| &c.items)
                        .find(|old| old.id == item.id);
                    if let Some(old) = old {
                        if Path::new(&old.path) == self.source
                            && Path::new(&item.path) == self.destination
                        {
                            if found || item.kind != old.kind || item.automatic != old.automatic {
                                return Err("文件事务改变了多项或项目身份".into());
                            }
                            let valid_original = (old.original_path.is_none()
                                && (item.original_path.is_none()
                                    || item.original_path.as_ref() == Some(&old.path)))
                                || (old
                                    .original_path
                                    .as_ref()
                                    .is_some_and(|path| Path::new(path) == self.destination)
                                    && item.original_path.is_none());
                            if !valid_original {
                                return Err("文件事务归档原路径不一致".into());
                            }
                            *item = old.clone();
                            found = true;
                        }
                    }
                }
            }
            if !found || expected != self.before {
                return Err("文件事务不是单项目路径变更".into());
            }
        }
        Ok(())
    }
}

pub struct Session {
    pub(crate) scope: ScopedRoot,
    store: Store,
    state: State,
    blocked: Option<String>,
}
impl Session {
    pub fn open(root: &Path) -> Result<Self, String> {
        Self::open_scope(ScopedRoot::open(root)?)
    }
    pub fn open_desktops(
        state_root: &Path,
        roots: &crate::desktop::DesktopRoots,
    ) -> Result<Self, String> {
        Self::open_scope(ScopedRoot::with_references(state_root, &roots.paths())?)
    }
    fn open_scope(scope: ScopedRoot) -> Result<Self, String> {
        let (store, state) = Store::open(scope.clone())?;
        let mut result = Self {
            scope,
            store,
            state,
            blocked: None,
        };
        if result.writable() {
            if let Err(error) = result.recover() {
                result.blocked = Some(format!("待恢复事务已保护：{error}"));
            }
        }
        Ok(result)
    }
    pub fn root(&self) -> &Path {
        self.scope.path()
    }
    pub fn store_path(&self) -> &Path {
        self.store.path()
    }
    pub fn state(&self) -> &State {
        &self.state
    }
    pub fn status(&self) -> crate::LoadStatus {
        self.store.status
    }
    pub fn detail(&self) -> &str {
        self.blocked.as_deref().unwrap_or(&self.store.detail)
    }
    pub fn writable(&self) -> bool {
        !self.store.protected && self.blocked.is_none()
    }
    fn can_write(&self) -> Result<(), String> {
        if !self.writable() {
            return Err(self.detail().to_owned());
        }
        self.scope.ensure_data()?;
        self.store.check_unchanged()
    }
    pub fn edit<T>(
        &mut self,
        action: impl FnOnce(&mut State) -> Result<T, String>,
    ) -> Result<T, String> {
        self.can_write()?;
        let mut next = self.state.clone();
        let output = action(&mut next)?;
        self.scope.validate_state(&next)?;
        self.store.commit(&next)?;
        self.state = next;
        Ok(output)
    }
    pub fn sync_desktop(&mut self, snapshot: &Snapshot) -> Result<usize, String> {
        self.edit(|state| state.desktop_sync(snapshot))
    }
    pub fn sync_root(&mut self) -> Result<usize, String> {
        let snapshot = self.scope.snapshot()?;
        self.edit(|state| state.sync(&snapshot))
    }
    pub fn import(&mut self, collection: &str, path: &Path) -> Result<usize, String> {
        let item = self.scope.item(path, false)?;
        self.edit(|state| state.add_items(collection, vec![item]))
    }
    pub fn checked_item_path(&self, collection: &str, item_id: &str) -> Result<PathBuf, String> {
        let item = self
            .state
            .collection(collection)
            .and_then(|c| c.items.iter().find(|i| i.id == item_id))
            .ok_or("项目不存在")?;
        self.scope.checked(Path::new(&item.path), true)
    }
    pub fn archive(&mut self, collection: &str, item_id: &str) -> Result<(), String> {
        self.can_write()?;
        if !valid_id(collection) {
            return Err("集合 ID 无效".into());
        }
        let item = self.item(collection, item_id)?;
        if item.original_path.is_some() {
            return Err("项目已经归档".into());
        }
        if item.kind == ItemKind::Folder {
            return Err("文件夹支持引用与打开；归档操作接受普通文件和快捷方式".into());
        }
        let source = self.scope.direct_child(Path::new(&item.path), true)?;
        let archive = self.scope.data_path().join("collections");
        create_ordinary_dir(&archive)?;
        let folder = archive.join(collection);
        create_ordinary_dir(&folder)?;
        let destination = self.scope.checked(
            &folder.join(source.file_name().ok_or("源文件无名称")?),
            false,
        )?;
        let mut after = self.state.clone();
        let item = find_mut(&mut after, collection, item_id)?;
        item.original_path = Some(item.path.clone());
        item.path = text(&destination)?;
        self.transact_move(source, destination, after, false)
    }
    pub fn restore(&mut self, collection: &str, item_id: &str) -> Result<(), String> {
        self.can_write()?;
        let item = self.item(collection, item_id)?;
        let original = item.original_path.ok_or("项目未归档")?;
        let source = self.scope.checked(Path::new(&item.path), true)?;
        let destination = self.scope.direct_child(Path::new(&original), false)?;
        let mut after = self.state.clone();
        let item = find_mut(&mut after, collection, item_id)?;
        item.path = original;
        item.original_path = None;
        self.transact_move(source, destination, after, false)
    }
    pub fn rename_file(
        &mut self,
        collection: &str,
        item_id: &str,
        name: &str,
    ) -> Result<(), String> {
        self.can_write()?;
        let item = self.item(collection, item_id)?;
        if item.original_path.is_some() || item.kind == ItemKind::Folder {
            return Err("请先还原归档项目；文件夹使用集合改名".into());
        }
        let source = self.scope.direct_child(Path::new(&item.path), true)?;
        let destination = self.scope.sibling_name(&source, name)?;
        if source.extension().map(|e| e.to_ascii_lowercase())
            != destination.extension().map(|e| e.to_ascii_lowercase())
        {
            return Err("实际文件改名保留原扩展名".into());
        }
        let mut after = self.state.clone();
        find_mut(&mut after, collection, item_id)?.path = text(&destination)?;
        self.transact_move(source, destination, after, false)
    }
    pub fn create_shortcut(
        &mut self,
        collection: &str,
        item_id: &str,
        name: &str,
    ) -> Result<(), String> {
        self.can_write()?;
        let target = self.checked_item_path(collection, item_id)?;
        let name = if name.to_ascii_lowercase().ends_with(".lnk") {
            name.to_owned()
        } else {
            format!("{name}.lnk")
        };
        let destination = self.scope.sibling_name(&target, &name)?;
        let temporary = self
            .scope
            .data_path()
            .join(format!("new-link-{}.lnk", store::nonce()));
        let result = (|| {
            crate::shortcut::create(&temporary, &target)?;
            if crate::shortcut::target(&temporary).map(|path| path_key(&path.to_string_lossy()))?
                != path_key(&target.to_string_lossy())
            {
                return Err("生成的快捷方式目标与指定文件不一致".into());
            }
            let mut after = self.state.clone();
            let mut item = self.item(collection, item_id)?;
            item.path = text(&destination)?;
            item.id = crate::model::stable_id(&path_key(&item.path));
            item.kind = ItemKind::Shortcut;
            item.original_path = None;
            item.automatic = false;
            if after.add_items(collection, vec![item])? != 1 {
                return Err("快捷方式目标路径已有集合引用".into());
            }
            self.transact_move(temporary.clone(), destination, after, true)
        })();
        if self.blocked.is_none() && temporary.exists() {
            fs::remove_file(temporary).map_err(|error| {
                format!("快捷方式临时文件待清理：{error}；原操作结果：{result:?}")
            })?;
        }
        result
    }
    fn item(&self, collection: &str, id: &str) -> Result<crate::Item, String> {
        self.state
            .collection(collection)
            .and_then(|c| c.items.iter().find(|i| i.id == id))
            .cloned()
            .ok_or_else(|| "项目不存在".into())
    }
    fn journal_path(&self) -> PathBuf {
        self.scope.data_path().join("transaction.json")
    }
    fn clear_journal(&mut self) -> Result<(), String> {
        if let Err(error) = fs::remove_file(self.journal_path()) {
            let detail = format!("事务日志尚未清除，后续写入已阻止：{error}");
            self.blocked = Some(detail.clone());
            return Err(detail);
        }
        Ok(())
    }
    fn transact_move(
        &mut self,
        source: PathBuf,
        destination: PathBuf,
        after: State,
        temporary_source: bool,
    ) -> Result<(), String> {
        self.can_write()?;
        self.scope.validate_state(&after)?;
        let fingerprint = scope::fingerprint(&source)?;
        self.scope.checked(&destination, false)?;
        // 基线先持久化；崩溃恢复只接受明确的 before/after 状态。
        self.store.commit(&self.state)?;
        let journal = Journal {
            version: 1,
            source,
            destination,
            fingerprint,
            before: self.state.clone(),
            after,
            temporary_source,
        };
        journal.validate_transition()?;
        let bytes = serde_json::to_vec_pretty(&journal).map_err(|e| e.to_string())?;
        if let Err(error) = store::write_new(&self.journal_path(), &bytes) {
            if fs::symlink_metadata(self.journal_path()).is_ok() {
                self.blocked = Some(format!("事务日志写入失败，已保留并阻止后续写入：{error}"));
            }
            return Err(error);
        }
        if let Err(error) = scope::move_no_replace(&journal.source, &journal.destination) {
            self.clear_journal()
                .map_err(|cleanup| format!("{error}；{cleanup}"))?;
            return Err(format!("{error}；文件事务未提交，日志已清除"));
        }
        if let Err(error) = self.store.commit(&journal.after) {
            match scope::move_no_replace(&journal.destination, &journal.source) {
                Ok(()) => {
                    self.clear_journal()
                        .map_err(|cleanup| format!("保存失败：{error}；文件已回滚；{cleanup}"))?;
                }
                Err(rollback) => {
                    self.blocked = Some(format!(
                        "保存失败且文件回滚受阻，保留事务日志：{error}；{rollback}"
                    ));
                }
            }
            return Err(self
                .blocked
                .clone()
                .unwrap_or_else(|| format!("保存失败，文件已回滚：{error}")));
        }
        self.state = journal.after;
        self.clear_journal()
            .map_err(|error| format!("文件与状态已提交；{error}"))?;
        Ok(())
    }
    fn recover(&mut self) -> Result<(), String> {
        let Some(bytes) = store::read_optional(&self.journal_path())? else {
            return Ok(());
        };
        let journal: Journal =
            serde_json::from_slice(&bytes).map_err(|e| format!("事务日志损坏：{e}"))?;
        if journal.version != 1 {
            return Err("事务日志版本不受支持".into());
        }
        self.scope.validate_state(&journal.before)?;
        self.scope.validate_state(&journal.after)?;
        journal.validate_transition()?;
        self.scope
            .checked(&journal.source, journal.source.exists())?;
        self.scope
            .checked(&journal.destination, journal.destination.exists())?;
        if journal.temporary_source
            && (journal.source.parent() != Some(self.scope.data_path().as_path())
                || !journal
                    .source
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.starts_with("new-link-")))
        {
            return Err("事务临时源路径不匹配".into());
        }
        let source_exists = journal.source.exists();
        let destination_exists = journal.destination.exists();
        if self.state == journal.after
            && !source_exists
            && destination_exists
            && scope::fingerprint(&journal.destination)? == journal.fingerprint
        {
            fs::remove_file(self.journal_path()).map_err(|e| e.to_string())?;
            self.store.detail = "已清理完成提交的文件事务".into();
            return Ok(());
        }
        if self.state == journal.before {
            if !source_exists
                && destination_exists
                && scope::fingerprint(&journal.destination)? == journal.fingerprint
            {
                scope::move_no_replace(&journal.destination, &journal.source)?;
            } else if !(source_exists
                && !destination_exists
                && scope::fingerprint(&journal.source)? == journal.fingerprint)
            {
                return Err("事务文件现状存在冲突，保留全部文件与日志".into());
            }
            if journal.temporary_source {
                fs::remove_file(&journal.source).map_err(|e| e.to_string())?;
            }
            fs::remove_file(self.journal_path()).map_err(|e| e.to_string())?;
            self.store.detail = "已回滚未提交的文件事务，恢复原位置".into();
            return Ok(());
        }
        Err("状态与事务 before/after 均不匹配，原证据已保护".into())
    }
}
fn find_mut<'a>(
    state: &'a mut State,
    collection: &str,
    id: &str,
) -> Result<&'a mut crate::Item, String> {
    state
        .collection_mut(collection)
        .and_then(|c| c.items.iter_mut().find(|i| i.id == id))
        .ok_or_else(|| "项目不存在".into())
}
fn create_ordinary_dir(path: &Path) -> Result<(), String> {
    scope::ordinary_chain(path.parent().ok_or("归档父目录不存在")?)?;
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.to_string()),
    }
    scope::ordinary_chain(path)?;
    if !path.is_dir() {
        return Err("归档目录不是普通目录".into());
    }
    Ok(())
}
fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "路径字符无法保存".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn move_journal() -> Journal {
        let mut before = State::defaults();
        before
            .add_items(
                "files",
                vec![crate::Item {
                    id: "fixture".into(),
                    path: r"C:\qa\before.txt".into(),
                    original_path: None,
                    kind: ItemKind::File,
                    automatic: false,
                }],
            )
            .unwrap();
        let mut after = before.clone();
        after.collection_mut("files").unwrap().items[0].path = r"C:\qa\after.txt".into();
        Journal {
            version: 1,
            source: PathBuf::from(r"C:\qa\before.txt"),
            destination: PathBuf::from(r"C:\qa\after.txt"),
            fingerprint: "fixture-byte-digest".into(),
            before,
            after,
            temporary_source: false,
        }
    }
    #[test]
    fn journal_schema_rejects_unknown_fields() {
        let mut value = serde_json::to_value(move_journal()).unwrap();
        value["unknown"] = true.into();
        assert!(serde_json::from_value::<Journal>(value).is_err());
    }
    #[test]
    fn recovery_rejects_mismatched_paths_and_unrelated_state_edits() {
        let mut journal = move_journal();
        journal.validate_transition().unwrap();
        journal.destination = PathBuf::from(r"C:\qa\different.txt");
        assert!(journal.validate_transition().is_err());
        let mut journal = move_journal();
        journal.after.collection_mut("files").unwrap().title = "unrelated mutation".into();
        assert!(journal.validate_transition().is_err());
    }
}

pub(crate) fn crash_checks(root: &Path) -> Result<usize, String> {
    for (name, committed, ambiguous) in [
        ("uncommitted", false, false),
        ("committed", true, false),
        ("ambiguous", false, true),
    ] {
        let case = root.join(name);
        fs::create_dir(&case).map_err(|e| e.to_string())?;
        let source = case.join("crash.txt");
        fs::write(&source, b"owned crash recovery fixture").map_err(|e| e.to_string())?;
        let mut session = Session::open(&case)?;
        session.sync_root()?;
        let item = session.state.collection("files").unwrap().items[0].clone();
        let folder = session.scope.data_path().join("collections");
        create_ordinary_dir(&folder)?;
        let folder = folder.join("files");
        create_ordinary_dir(&folder)?;
        let destination = folder.join("crash.txt");
        let mut after = session.state.clone();
        let row = find_mut(&mut after, "files", &item.id)?;
        row.original_path = Some(row.path.clone());
        row.path = text(&destination)?;
        let journal = Journal {
            version: 1,
            source: source.clone(),
            destination: destination.clone(),
            fingerprint: scope::fingerprint(&source)?,
            before: session.state.clone(),
            after: after.clone(),
            temporary_source: false,
        };
        store::write_new(
            &session.journal_path(),
            &serde_json::to_vec(&journal).map_err(|e| e.to_string())?,
        )?;
        scope::move_no_replace(&source, &destination)?;
        if committed {
            session.store.commit(&after)?;
        }
        if ambiguous {
            fs::write(&source, b"external collision").map_err(|e| e.to_string())?;
        }
        drop(session);
        let mut reopened = Session::open(&case)?;
        if ambiguous {
            if reopened.writable()
                || !source.exists()
                || !destination.exists()
                || !reopened.journal_path().exists()
            {
                return Err("崩溃冲突未保留全部文件与事务证据".into());
            }
        } else if committed {
            if reopened.state != after
                || source.exists()
                || !destination.exists()
                || reopened.journal_path().exists()
            {
                return Err("已提交事务重启恢复失败".into());
            }
            reopened.restore("files", &item.id)?;
        } else if reopened.state != journal.before
            || !source.exists()
            || destination.exists()
            || reopened.journal_path().exists()
        {
            return Err("未提交事务重启回滚失败".into());
        }
        if !ambiguous
            && fs::read(&source).map_err(|e| e.to_string())? != b"owned crash recovery fixture"
        {
            return Err("崩溃恢复后文件字节改变".into());
        }
    }
    Ok(3)
}
