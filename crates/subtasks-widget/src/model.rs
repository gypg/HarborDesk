//! Persistence-independent editor state and the compare-and-swap operations
//! used by the native window.

use harbor_todo_core::{Store, Subtask, SubtaskStore, Task};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParentInfo {
    pub id: String,
    pub title: String,
    pub deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditorModel {
    pub parent: ParentInfo,
    pub rows: Vec<Subtask>,
    pub selected: Option<usize>,
    pub draft: String,
    pub storage_error: Option<String>,
}

impl ParentInfo {
    pub(crate) fn from_task(task: Task) -> Self {
        Self {
            id: task.id,
            title: task.fields.title,
            deleted: task.deleted,
        }
    }
}

impl EditorModel {
    pub(crate) fn new(parent: ParentInfo, rows: Vec<Subtask>) -> Self {
        let selected = (!rows.is_empty()).then_some(0);
        let draft = rows
            .first()
            .map(|row| row.title.clone())
            .unwrap_or_default();
        Self {
            parent,
            rows,
            selected,
            draft,
            storage_error: None,
        }
    }

    pub(crate) fn with_storage_error(parent: ParentInfo, error: impl Into<String>) -> Self {
        Self {
            parent,
            rows: Vec::new(),
            selected: None,
            draft: String::new(),
            storage_error: Some(error.into()),
        }
    }

    pub(crate) fn writable(&self) -> bool {
        !self.parent.deleted && self.storage_error.is_none()
    }

    pub(crate) fn selected_row(&self) -> Option<&Subtask> {
        self.selected.and_then(|index| self.rows.get(index))
    }

    pub(crate) fn select(&mut self, index: usize) -> bool {
        if index >= self.rows.len() {
            return false;
        }
        self.selected = Some(index);
        self.draft = self.rows[index].title.clone();
        true
    }

    pub(crate) fn new_draft(&mut self) {
        self.selected = None;
        self.draft.clear();
    }

    pub(crate) fn set_draft(&mut self, value: impl Into<String>) {
        self.draft = value.into();
    }

    pub(crate) fn reload(&mut self, store: &SubtaskStore) -> Result<(), String> {
        self.reload_if_changed(store)?;
        // Explicit Reload discards the edit even when repaired bytes exactly match
        // the last good list. An unsuccessful read leaves the draft untouched.
        self.draft = self
            .selected_row()
            .map(|row| row.title.clone())
            .unwrap_or_default();
        Ok(())
    }

    pub(crate) fn reload_if_changed(&mut self, store: &SubtaskStore) -> Result<bool, String> {
        match store.list(&self.parent.id) {
            Ok(rows) => {
                if rows == self.rows {
                    return Ok(self.storage_error.take().is_some());
                }
                let selected_id = self.selected_row().map(|row| row.id.clone());
                self.rows = rows;
                self.selected =
                    selected_id.and_then(|id| self.rows.iter().position(|row| row.id == id));
                if let Some(index) = self.selected {
                    self.draft = self.rows[index].title.clone();
                } else {
                    self.draft.clear();
                }
                self.storage_error = None;
                Ok(true)
            }
            Err(error) => {
                let message = error.to_string();
                self.storage_error = Some(message.clone());
                Err(message)
            }
        }
    }

    pub(crate) fn save(&mut self, store: &SubtaskStore, title: String) -> Result<(), String> {
        if !self.writable() {
            return Err(self.read_only_reason());
        }
        // Retain the user's exact draft if the sidecar reports a stale
        // revision; the window can present the conflict without discarding it.
        self.draft = title.clone();
        let result = if let Some(index) = self.selected {
            let row = self
                .rows
                .get(index)
                .ok_or_else(|| "所选子任务已不存在".to_owned())?;
            store.rename(&self.parent.id, &row.id, row.revision, title)
        } else {
            store.create(&self.parent.id, title)
        };
        match result {
            Ok(saved) => {
                if let Some(index) = self.selected {
                    self.rows[index] = saved;
                } else {
                    self.rows.push(saved);
                    self.selected = Some(self.rows.len() - 1);
                }
                self.draft = self.rows[self.selected.expect("saved row selected")]
                    .title
                    .clone();
                self.storage_error = None;
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    pub(crate) fn toggle(&mut self, store: &SubtaskStore) -> Result<(), String> {
        if !self.writable() {
            return Err(self.read_only_reason());
        }
        let index = self
            .selected
            .ok_or_else(|| "请先选择一个子任务".to_owned())?;
        let row = self
            .rows
            .get(index)
            .ok_or_else(|| "所选子任务已不存在".to_owned())?;
        match store.set_completed(&self.parent.id, &row.id, row.revision, !row.completed) {
            Ok(saved) => {
                self.rows[index] = saved;
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    pub(crate) fn remove(&mut self, store: &SubtaskStore) -> Result<(), String> {
        if !self.writable() {
            return Err(self.read_only_reason());
        }
        let index = self
            .selected
            .ok_or_else(|| "请先选择一个子任务".to_owned())?;
        let row = self
            .rows
            .get(index)
            .ok_or_else(|| "所选子任务已不存在".to_owned())?;
        match store.remove(&self.parent.id, &row.id, row.revision) {
            Ok(_) => {
                self.rows.remove(index);
                self.selected = if self.rows.is_empty() {
                    None
                } else {
                    Some(index.min(self.rows.len() - 1))
                };
                self.draft = self
                    .selected
                    .and_then(|next| self.rows.get(next))
                    .map(|row| row.title.clone())
                    .unwrap_or_default();
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    pub(crate) fn read_only_reason(&self) -> String {
        if let Some(error) = &self.storage_error {
            format!("子任务配置只读：{error}")
        } else if self.parent.deleted {
            "父任务在回收站，子任务只读；恢复父任务后可继续编辑。".to_owned()
        } else {
            "子任务当前只读。".to_owned()
        }
    }

    /// Re-read the parent immediately before each sidecar mutation. Parent
    /// state is stored separately, so this keeps a live editor read-only after
    /// another window moves its task to the recycle bin.
    pub(crate) fn refresh_parent(&mut self, tasks: &Store) -> Result<(), String> {
        match tasks.get(&self.parent.id) {
            Ok(task) => {
                self.parent.title = task.fields.title;
                self.parent.deleted = false;
                Ok(())
            }
            Err(harbor_todo_core::Error::NotFound) => {
                match tasks.list(harbor_todo_core::Query::Deleted) {
                    Ok(deleted) if deleted.iter().any(|task| task.id == self.parent.id) => {
                        self.parent.deleted = true;
                        Err("父任务已移入回收站，子任务现为只读。".to_owned())
                    }
                    Ok(_) => Err("父任务已不存在，子任务现为只读。".to_owned()),
                    Err(error) => Err(format!("父任务状态暂不可读：{error}")),
                }
            }
            Err(error) => Err(format!("父任务状态暂不可读：{error}")),
        }
    }
}

pub(crate) fn find_parent(store: &Store, parent_id: &str) -> Result<ParentInfo, String> {
    match store.get(parent_id) {
        Ok(task) => Ok(ParentInfo::from_task(task)),
        Err(harbor_todo_core::Error::NotFound) => store
            .list(harbor_todo_core::Query::Deleted)
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|task| task.id == parent_id)
            .map(|task| ParentInfo::from_task(task))
            .ok_or_else(|| "父任务不存在或不属于当前配置。".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}

pub(crate) fn self_check() -> Result<(), String> {
    let parent = ParentInfo {
        id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_owned(),
        title: "父任务".to_owned(),
        deleted: false,
    };
    let mut model = EditorModel::new(parent, Vec::new());
    assert!(model.writable());
    assert!(model.rows.is_empty());
    model.new_draft();
    model.set_draft("第一步");
    assert_eq!(model.selected, None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_todo_core::TaskFields;

    fn row(id: &str, revision: u64, title: &str, completed: bool) -> Subtask {
        Subtask {
            id: id.to_owned(),
            revision,
            title: title.to_owned(),
            completed,
        }
    }

    #[test]
    fn selection_and_draft_are_id_stable_when_titles_repeat() {
        let parent = ParentInfo {
            id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            title: "Parent".into(),
            deleted: false,
        };
        let mut model = EditorModel::new(
            parent,
            vec![
                row("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", 1, "same", false),
                row("cccccccc-cccc-4ccc-8ccc-cccccccccccc", 2, "same", true),
            ],
        );
        assert!(model.select(1));
        assert_eq!(
            model.selected_row().unwrap().id,
            "cccccccc-cccc-4ccc-8ccc-cccccccccccc"
        );
        assert_eq!(model.draft, "same");
        model.new_draft();
        assert_eq!(model.selected, None);
        assert!(model.draft.is_empty());
    }

    #[test]
    fn read_only_parent_and_corrupt_storage_never_become_writable() {
        let parent = ParentInfo {
            id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            title: "Parent".into(),
            deleted: true,
        };
        let model = EditorModel::new(parent.clone(), Vec::new());
        assert!(!model.writable());
        let broken = EditorModel::with_storage_error(parent, "损坏");
        assert!(!broken.writable());
    }

    #[test]
    fn live_parent_recycle_bin_transition_blocks_child_mutations() {
        use std::{
            path::PathBuf,
            sync::atomic::{AtomicU32, Ordering},
        };
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "harbor-subtasks-model-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let store = Store::open(&dir).unwrap();
        let task = store
            .create(TaskFields::new("父项", "", None, None).unwrap())
            .unwrap();
        let mut model = EditorModel::new(ParentInfo::from_task(task.clone()), Vec::new());
        model.refresh_parent(&store).unwrap();
        store.delete(&task.id, task.revision).unwrap();
        assert!(model.refresh_parent(&store).is_err());
        assert!(!model.writable());
        let _ = std::fs::remove_dir_all(PathBuf::from(dir));
    }

    #[test]
    fn deleted_parent_keeps_children_read_only_and_restore_reenables_them() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "harbor-subtasks-parent-state-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let store = Store::open(&dir).unwrap();
        let task = store
            .create(TaskFields::new("父项", "", None, None).unwrap())
            .unwrap();
        let children = store.subtasks();
        let child = children.create(&task.id, "保留步骤").unwrap();
        let mut model = EditorModel::new(ParentInfo::from_task(task.clone()), vec![child.clone()]);
        let deleted = store.delete(&task.id, task.revision).unwrap();
        assert!(model.refresh_parent(&store).is_err());
        model.set_draft("不应写入");
        assert!(model.save(&children, "不应写入".to_owned()).is_err());
        assert_eq!(children.list(&task.id).unwrap(), vec![child.clone()]);

        let restored = store.restore(&task.id, deleted.revision).unwrap();
        model.refresh_parent(&store).unwrap();
        assert!(model.writable());
        model.reload(&children).unwrap();
        assert_eq!(model.rows, vec![child.clone()]);
        model.select(0);
        model.save(&children, "恢复后重命名".to_owned()).unwrap();
        assert_eq!(children.list(&task.id).unwrap()[0].title, "恢复后重命名");
        assert!(!restored.deleted);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_sidecar_reads_are_lazy_and_revision_conflicts_keep_the_draft() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "harbor-subtasks-draft-conflict-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let store = Store::open(&dir).unwrap();
        let task = store
            .create(TaskFields::new("父项", "", None, None).unwrap())
            .unwrap();
        let children = store.subtasks();
        assert!(children.list(&task.id).unwrap().is_empty());
        assert!(!dir.join("subtasks-v1.json").exists());

        let original = children.create(&task.id, "原始名称").unwrap();
        let mut model = EditorModel::new(ParentInfo::from_task(task), vec![original.clone()]);
        let external = children
            .rename(
                &model.parent.id,
                &original.id,
                original.revision,
                "外部更新",
            )
            .unwrap();
        model.select(0);
        let error = model.save(&children, "我的草稿".to_owned()).unwrap_err();
        assert!(error.contains("revision conflict"));
        assert_eq!(model.draft, "我的草稿");
        assert_eq!(model.rows[0], original);
        model.reload(&children).unwrap();
        assert_eq!(model.rows[0], external);
        assert_eq!(model.draft, "外部更新");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dirty_draft_survives_corrupt_reload_and_recovers_after_sidecar_repair() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "harbor-subtasks-corrupt-recovery-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let store = Store::open(&dir).unwrap();
        let task = store
            .create(TaskFields::new("父项", "", None, None).unwrap())
            .unwrap();
        let children = store.subtasks();
        let row = children.create(&task.id, "保存过的标题").unwrap();
        let path = dir.join("subtasks-v1.json");
        let original_bytes = std::fs::read(&path).unwrap();
        let mut model = EditorModel::new(ParentInfo::from_task(task), vec![row.clone()]);
        model.set_draft("尚未保存的草稿");

        let broken = b"{corrupt sidecar";
        std::fs::write(&path, broken).unwrap();
        assert!(model.reload(&children).is_err());
        assert_eq!(model.draft, "尚未保存的草稿");
        assert_eq!(model.rows, vec![row.clone()]);
        assert!(!model.writable());
        assert_eq!(std::fs::read(&path).unwrap(), broken);

        std::fs::write(&path, original_bytes).unwrap();
        assert!(model.reload_if_changed(&children).unwrap());
        assert!(model.writable());
        assert_eq!(model.rows, vec![row]);
        assert_eq!(model.draft, "尚未保存的草稿");
        model.reload(&children).unwrap();
        assert_eq!(model.draft, "保存过的标题");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
