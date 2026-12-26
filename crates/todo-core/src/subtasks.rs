//! Independent, process-safe ordered first-level subtasks keyed by task UUID.
//!
//! Reads need only the sidecar. Writes check an active parent under the task
//! store lock but never rewrite `tasks-v1.json`. Recycling or restoring a parent
//! in either version leaves its UUID-keyed children intact.

use super::{atomic_write_bytes, valid_id, Error, Store, StoreLock, MAX_STORE_BYTES};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const SUBTASK_STORE_FILE_NAME: &str = "subtasks-v1.json";
pub const SUBTASK_STORE_VERSION: u64 = 1;
pub const MAX_SUBTASK_TITLE_CHARS: usize = 256;
pub const MAX_SUBTASKS_PER_PARENT: usize = 1_000;
pub const MAX_SUBTASK_PARENTS: usize = 10_000;
pub const MAX_TOTAL_SUBTASKS: usize = 50_000;
const LOCK_FILE_NAME: &str = "subtasks-v1.json.lock";

/// One stable, independently revisioned first-level child row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subtask {
    pub id: String,
    pub revision: u64,
    pub title: String,
    pub completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubtaskDocument {
    version: u64,
    parents: Vec<ParentRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ParentRecord {
    parent_task_id: String,
    subtasks: Vec<Subtask>,
}

impl Default for SubtaskDocument {
    fn default() -> Self {
        Self {
            version: SUBTASK_STORE_VERSION,
            parents: Vec::new(),
        }
    }
}

impl SubtaskDocument {
    fn validate(&self) -> Result<(), Error> {
        if self.version != SUBTASK_STORE_VERSION {
            return Err(Error::UnsupportedVersion);
        }
        if self.parents.len() > MAX_SUBTASK_PARENTS {
            return Err(Error::LimitExceeded);
        }
        let mut parent_ids = HashSet::with_capacity(self.parents.len());
        let mut subtask_ids = HashSet::new();
        let mut total = 0usize;
        for parent in &self.parents {
            if !valid_id(&parent.parent_task_id)
                || !parent_ids.insert(parent.parent_task_id.as_str())
            {
                return Err(Error::CorruptStore);
            }
            if parent.subtasks.len() > MAX_SUBTASKS_PER_PARENT {
                return Err(Error::LimitExceeded);
            }
            total = total
                .checked_add(parent.subtasks.len())
                .ok_or(Error::LimitExceeded)?;
            if total > MAX_TOTAL_SUBTASKS {
                return Err(Error::LimitExceeded);
            }
            for subtask in &parent.subtasks {
                if !valid_id(&subtask.id)
                    || subtask.revision == 0
                    || !subtask_ids.insert(subtask.id.as_str())
                {
                    return Err(Error::CorruptStore);
                }
                validate_title(&subtask.title).map_err(|_| Error::CorruptStore)?;
            }
        }
        Ok(())
    }
}

/// Storage facade for the independent `subtasks-v1.json` sidecar.
///
/// Obtain the profile-matched facade with [`Store::subtasks`]. Reads do not
/// create a directory, lock file, or data file.
#[derive(Debug, Clone)]
pub struct SubtaskStore {
    directory: PathBuf,
}

impl Store {
    /// Open the subtask sidecar beside this store's `tasks-v1.json` file.
    pub fn subtasks(&self) -> SubtaskStore {
        SubtaskStore {
            directory: self.directory.clone(),
        }
    }

    pub fn verify_snapshot(&self) -> Result<(), Error> {
        self.read_document()?;
        self.subtasks().read_document()?;
        Ok(())
    }
}

impl SubtaskStore {
    /// Configure a sidecar in an explicit profile data directory without I/O.
    pub fn open(directory: impl AsRef<Path>) -> Result<Self, Error> {
        if directory.as_ref().as_os_str().is_empty() {
            return Err(Error::InvalidInput);
        }
        Ok(Self {
            directory: directory.as_ref().to_path_buf(),
        })
    }

    /// Resolve the standard HarborDesk profile without creating files or folders.
    pub fn open_default() -> Result<Self, Error> {
        Ok(Store::open_default()?.subtasks())
    }

    /// Return a snapshot in persistent insertion order; an absent parent is empty.
    pub fn list(&self, parent_task_id: &str) -> Result<Vec<Subtask>, Error> {
        validate_parent_id(parent_task_id)?;
        let document = self.read_document()?;
        Ok(document
            .parents
            .into_iter()
            .find(|parent| parent.parent_task_id == parent_task_id)
            .map(|parent| parent.subtasks)
            .unwrap_or_default())
    }

    /// Append a new child with a fresh UUID and revision 1.
    pub fn create(&self, parent_task_id: &str, title: impl Into<String>) -> Result<Subtask, Error> {
        validate_parent_id(parent_task_id)?;
        let title = title.into();
        validate_title(&title)?;
        self.with_latest(parent_task_id, |document| {
            let total: usize = document.parents.iter().map(|p| p.subtasks.len()).sum();
            if total >= MAX_TOTAL_SUBTASKS {
                return Err(Error::LimitExceeded);
            }
            let parent_index = match document
                .parents
                .iter()
                .position(|parent| parent.parent_task_id == parent_task_id)
            {
                Some(index) => index,
                None => {
                    if document.parents.len() >= MAX_SUBTASK_PARENTS {
                        return Err(Error::LimitExceeded);
                    }
                    document.parents.push(ParentRecord {
                        parent_task_id: parent_task_id.to_owned(),
                        subtasks: Vec::new(),
                    });
                    document.parents.len() - 1
                }
            };
            if document.parents[parent_index].subtasks.len() >= MAX_SUBTASKS_PER_PARENT {
                return Err(Error::LimitExceeded);
            }
            let id = fresh_id(document)?;
            let item = Subtask {
                id,
                revision: 1,
                title,
                completed: false,
            };
            document.parents[parent_index].subtasks.push(item.clone());
            Ok((item, true))
        })
    }

    /// Rename an existing child only if its latest revision matches.
    /// Repeating the same title is a no-op and does not change its revision.
    pub fn rename(
        &self,
        parent_task_id: &str,
        subtask_id: &str,
        expected_revision: u64,
        title: impl Into<String>,
    ) -> Result<Subtask, Error> {
        validate_parent_id(parent_task_id)?;
        validate_subtask_id(subtask_id)?;
        if expected_revision == 0 {
            return Err(Error::InvalidInput);
        }
        let title = title.into();
        validate_title(&title)?;
        self.with_latest(parent_task_id, |document| {
            let item = find_item_mut(document, parent_task_id, subtask_id)?;
            check_revision(item, expected_revision)?;
            if item.title == title {
                return Ok((item.clone(), false));
            }
            bump_revision(item)?;
            item.title = title;
            Ok((item.clone(), true))
        })
    }

    /// Set completion using compare-and-swap revision semantics.
    /// Reapplying the current state is a no-op and does not bump the revision.
    pub fn set_completed(
        &self,
        parent_task_id: &str,
        subtask_id: &str,
        expected_revision: u64,
        completed: bool,
    ) -> Result<Subtask, Error> {
        validate_parent_id(parent_task_id)?;
        validate_subtask_id(subtask_id)?;
        if expected_revision == 0 {
            return Err(Error::InvalidInput);
        }
        self.with_latest(parent_task_id, |document| {
            let item = find_item_mut(document, parent_task_id, subtask_id)?;
            check_revision(item, expected_revision)?;
            if item.completed == completed {
                return Ok((item.clone(), false));
            }
            bump_revision(item)?;
            item.completed = completed;
            Ok((item.clone(), true))
        })
    }

    /// Remove an existing child after checking its latest revision.
    pub fn remove(
        &self,
        parent_task_id: &str,
        subtask_id: &str,
        expected_revision: u64,
    ) -> Result<Subtask, Error> {
        validate_parent_id(parent_task_id)?;
        validate_subtask_id(subtask_id)?;
        if expected_revision == 0 {
            return Err(Error::InvalidInput);
        }
        self.with_latest(parent_task_id, |document| {
            let parent_index = document
                .parents
                .iter()
                .position(|parent| parent.parent_task_id == parent_task_id)
                .ok_or(Error::NotFound)?;
            let item_index = document.parents[parent_index]
                .subtasks
                .iter()
                .position(|item| item.id == subtask_id)
                .ok_or(Error::NotFound)?;
            let item = &document.parents[parent_index].subtasks[item_index];
            check_revision(item, expected_revision)?;
            let removed = document.parents[parent_index].subtasks.remove(item_index);
            if document.parents[parent_index].subtasks.is_empty() {
                document.parents.remove(parent_index);
            }
            Ok((removed, true))
        })
    }

    fn data_path(&self) -> PathBuf {
        self.directory.join(SUBTASK_STORE_FILE_NAME)
    }

    fn lock_path(&self) -> PathBuf {
        self.directory.join(LOCK_FILE_NAME)
    }

    fn read_document(&self) -> Result<SubtaskDocument, Error> {
        let file = match File::open(self.data_path()) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(SubtaskDocument::default())
            }
            Err(_) => return Err(Error::Io),
        };
        let size = file.metadata().map_err(|_| Error::Io)?.len();
        if size > MAX_STORE_BYTES {
            return Err(Error::LimitExceeded);
        }
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(MAX_STORE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Io)?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err(Error::LimitExceeded);
        }
        let document: SubtaskDocument =
            serde_json::from_slice(&bytes).map_err(|_| Error::CorruptStore)?;
        if document.version != SUBTASK_STORE_VERSION {
            return Err(Error::UnsupportedVersion);
        }
        document.validate()?;
        Ok(document)
    }

    fn with_latest<T>(
        &self,
        parent_task_id: &str,
        operation: impl FnOnce(&mut SubtaskDocument) -> Result<(T, bool), Error>,
    ) -> Result<T, Error> {
        let task_store = Store {
            directory: self.directory.clone(),
        };
        // Keep reads of an absent/recycled parent side-effect free. The second
        // check is the authoritative one and runs under the parent lock.
        task_store.get(parent_task_id)?;
        // All product writes take locks in this order: tasks-v1, then the
        // independent subtask sidecar. Parent Store writes take tasks-v1 only.
        // This closes the delete-vs-child-write race without modifying the
        // parent document from this module.
        let _task_lock = StoreLock::acquire(&task_store.lock_path())?;
        task_store.get(parent_task_id)?;
        fs::create_dir_all(&self.directory).map_err(|_| Error::Io)?;
        let _subtask_lock = StoreLock::acquire(&self.lock_path())?;
        let mut document = self.read_document()?;
        let (value, changed) = operation(&mut document)?;
        if changed {
            document.validate()?;
            self.write_document(&document)?;
        }
        Ok(value)
    }

    fn write_document(&self, document: &SubtaskDocument) -> Result<(), Error> {
        let bytes = serde_json::to_vec(document).map_err(|_| Error::CorruptStore)?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err(Error::LimitExceeded);
        }
        atomic_write_bytes(
            &self.directory,
            &self.data_path(),
            SUBTASK_STORE_FILE_NAME,
            &bytes,
        )
    }
}

fn validate_parent_id(id: &str) -> Result<(), Error> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(Error::InvalidInput)
    }
}

fn validate_subtask_id(id: &str) -> Result<(), Error> {
    validate_parent_id(id)
}

fn validate_title(title: &str) -> Result<(), Error> {
    if title.trim().is_empty()
        || title.chars().count() > MAX_SUBTASK_TITLE_CHARS
        || title.contains('\0')
    {
        return Err(Error::InvalidInput);
    }
    Ok(())
}

fn check_revision(item: &Subtask, expected: u64) -> Result<(), Error> {
    if item.revision == expected {
        Ok(())
    } else {
        Err(Error::RevisionConflict {
            expected,
            actual: item.revision,
        })
    }
}

fn bump_revision(item: &mut Subtask) -> Result<(), Error> {
    item.revision = item.revision.checked_add(1).ok_or(Error::LimitExceeded)?;
    Ok(())
}

fn find_item_mut<'a>(
    document: &'a mut SubtaskDocument,
    parent_task_id: &str,
    subtask_id: &str,
) -> Result<&'a mut Subtask, Error> {
    document
        .parents
        .iter_mut()
        .find(|parent| parent.parent_task_id == parent_task_id)
        .and_then(|parent| {
            parent
                .subtasks
                .iter_mut()
                .find(|item| item.id == subtask_id)
        })
        .ok_or(Error::NotFound)
}

fn fresh_id(document: &SubtaskDocument) -> Result<String, Error> {
    for _ in 0..8 {
        let id = super::new_id()?;
        if document
            .parents
            .iter()
            .flat_map(|parent| &parent.subtasks)
            .all(|item| item.id != id)
        {
            return Ok(id);
        }
    }
    Err(Error::RandomSource)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    const PARENT: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            Self(
                std::env::temp_dir()
                    .join(format!("harbor-todo-subtasks-{}-{id}", std::process::id())),
            )
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ordered_operations_allow_duplicate_titles_and_keep_independent_ids() {
        let dir = TestDir::new();
        let tasks = Store::open(&dir.0).unwrap();
        let parent = tasks
            .create(super::super::TaskFields::new("parent", "", None, None).unwrap())
            .unwrap();
        let store = tasks.subtasks();
        let first = store.create(&parent.id, "same title").unwrap();
        let second = store.create(&parent.id, "same title").unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(first.revision, 1);
        assert_eq!(
            store.list(&parent.id).unwrap(),
            vec![first.clone(), second.clone()]
        );

        let renamed = store.rename(&parent.id, &first.id, 1, "renamed").unwrap();
        assert_eq!(renamed.revision, 2);
        let completed = store
            .set_completed(&parent.id, &second.id, 1, true)
            .unwrap();
        assert!(completed.completed);
        assert_eq!(completed.revision, 2);
        let undone = store
            .set_completed(&parent.id, &second.id, 2, false)
            .unwrap();
        assert!(!undone.completed);
        assert_eq!(undone.revision, 3);
        store.remove(&parent.id, &renamed.id, 2).unwrap();
        assert_eq!(store.list(&parent.id).unwrap(), vec![undone]);
    }

    #[test]
    fn stale_revisions_and_wrong_parent_cannot_change_a_child() {
        let dir = TestDir::new();
        let tasks = Store::open(&dir.0).unwrap();
        let parent = tasks
            .create(super::super::TaskFields::new("parent", "", None, None).unwrap())
            .unwrap();
        let store = tasks.subtasks();
        let item = store.create(&parent.id, "before").unwrap();
        let latest = store.rename(&parent.id, &item.id, 1, "after").unwrap();
        assert_eq!(
            store.set_completed(&parent.id, &item.id, 1, true),
            Err(Error::RevisionConflict {
                expected: 1,
                actual: 2
            })
        );
        assert_eq!(
            store.rename(
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                &item.id,
                2,
                "wrong parent"
            ),
            Err(Error::NotFound)
        );
        assert_eq!(store.list(&parent.id).unwrap(), vec![latest]);
    }

    #[test]
    fn no_op_and_read_operations_preserve_bytes_and_file_time() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap().subtasks();
        assert!(store.list(PARENT).unwrap().is_empty());
        assert!(!dir.0.exists());
        let tasks = Store::open(&dir.0).unwrap();
        let parent = tasks
            .create(super::super::TaskFields::new("parent", "", None, None).unwrap())
            .unwrap();
        let item = store.create(&parent.id, "unchanged").unwrap();
        let path = dir.0.join(SUBTASK_STORE_FILE_NAME);
        let bytes = fs::read(&path).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(
            store.rename(&parent.id, &item.id, 1, "unchanged").unwrap(),
            item
        );
        assert_eq!(
            store.set_completed(&parent.id, &item.id, 1, false).unwrap(),
            item
        );
        assert_eq!(store.list(&parent.id).unwrap(), vec![item]);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    }

    #[test]
    fn invalid_titles_and_ids_are_rejected_before_sidecar_creation() {
        let dir = TestDir::new();
        let store = SubtaskStore::open(&dir.0).unwrap();
        for title in ["", "  \t", "bad\0title"] {
            assert_eq!(store.create(PARENT, title), Err(Error::InvalidInput));
        }
        assert_eq!(
            store.create(PARENT, "界".repeat(MAX_SUBTASK_TITLE_CHARS + 1)),
            Err(Error::InvalidInput)
        );
        assert_eq!(store.list("not-a-uuid"), Err(Error::InvalidInput));
        assert!(!dir.0.exists());
    }

    #[test]
    fn corrupt_and_future_sidecars_are_rejected_without_rewriting_bytes() {
        let dir = TestDir::new();
        let tasks = Store::open(&dir.0).unwrap();
        let parent = tasks
            .create(super::super::TaskFields::new("parent", "", None, None).unwrap())
            .unwrap();
        let path = dir.0.join(SUBTASK_STORE_FILE_NAME);
        let store = tasks.subtasks();
        for (bytes, expected) in [
            (b"{broken".as_slice(), Error::CorruptStore),
            (
                br#"{"version":2,"parents":[]}"#.as_slice(),
                Error::UnsupportedVersion,
            ),
            (
                br#"{"version":1,"parents":[{"parent_task_id":"invalid","subtasks":[]}]}"#,
                Error::CorruptStore,
            ),
            (
                br#"{"version":1,"parents":[],"extra":true}"#,
                Error::CorruptStore,
            ),
        ] {
            fs::write(&path, bytes).unwrap();
            assert_eq!(store.list(&parent.id), Err(expected));
            assert_eq!(store.create(&parent.id, "must not replace"), Err(expected));
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn task_store_rollback_delete_and_restore_preserve_subtask_relationships() {
        let dir = TestDir::new();
        let tasks = Store::open(&dir.0).unwrap();
        let parent = tasks
            .create(super::super::TaskFields::new("parent", "", None, None).unwrap())
            .unwrap();
        let old_task_bytes = fs::read(dir.0.join(super::super::STORE_FILE_NAME)).unwrap();
        let children = tasks.subtasks();
        let first = children.create(&parent.id, "retain me").unwrap();
        let second = children.create(&parent.id, "also retain me").unwrap();
        assert_eq!(
            fs::read(dir.0.join(super::super::STORE_FILE_NAME)).unwrap(),
            old_task_bytes
        );

        let deleted = tasks.delete(&parent.id, 1).unwrap();
        assert!(deleted.deleted);
        assert_eq!(
            children.list(&parent.id).unwrap(),
            vec![first.clone(), second.clone()]
        );
        let restored = tasks.restore(&parent.id, deleted.revision).unwrap();
        assert!(!restored.deleted);
        assert_eq!(
            children.list(&parent.id).unwrap(),
            vec![first.clone(), second.clone()]
        );

        // Reinstating the pre-subtask v1 task snapshot leaves the sidecar intact.
        fs::write(dir.0.join(super::super::STORE_FILE_NAME), old_task_bytes).unwrap();
        assert_eq!(tasks.get(&parent.id).unwrap().revision, 1);
        assert_eq!(children.list(&parent.id).unwrap(), vec![first, second]);
    }

    #[test]
    fn soft_deleted_parent_rejects_all_subtask_writes_then_restore_keeps_ids() {
        let dir = TestDir::new();
        let tasks = Store::open(&dir.0).unwrap();
        let parent = tasks
            .create(super::super::TaskFields::new("parent", "", None, None).unwrap())
            .unwrap();
        let sidecar = tasks.subtasks();
        let first = sidecar.create(&parent.id, "repeat").unwrap();
        let duplicate = sidecar.create(&parent.id, "repeat").unwrap();
        assert_ne!(first.id, duplicate.id);

        let deleted = tasks.delete(&parent.id, parent.revision).unwrap();
        let sidecar_path = dir.0.join(SUBTASK_STORE_FILE_NAME);
        let before = fs::read(&sidecar_path).unwrap();
        assert_eq!(sidecar.create(&parent.id, "blocked"), Err(Error::NotFound));
        assert_eq!(
            sidecar.rename(&parent.id, &first.id, 1, "blocked"),
            Err(Error::NotFound)
        );
        assert_eq!(
            sidecar.set_completed(&parent.id, &first.id, 1, true),
            Err(Error::NotFound)
        );
        assert_eq!(
            sidecar.remove(&parent.id, &first.id, 1),
            Err(Error::NotFound)
        );
        assert_eq!(fs::read(&sidecar_path).unwrap(), before);

        tasks.restore(&parent.id, deleted.revision).unwrap();
        assert_eq!(
            sidecar.list(&parent.id).unwrap(),
            vec![first.clone(), duplicate]
        );
        let renamed = sidecar
            .rename(&parent.id, &first.id, first.revision, "restored")
            .unwrap();
        assert_eq!(renamed.id, first.id);
        assert_eq!(renamed.revision, first.revision + 1);
    }

    #[test]
    fn absent_parent_cannot_create_profile_config_on_read_or_write() {
        let dir = TestDir::new();
        let store = SubtaskStore::open(&dir.0).unwrap();
        assert!(store.list(PARENT).unwrap().is_empty());
        assert_eq!(store.create(PARENT, "orphan"), Err(Error::NotFound));
        assert!(!dir.0.exists());
    }

    #[test]
    fn sidecar_schema_is_versioned_and_contains_no_profile_path() {
        let dir = TestDir::new();
        let tasks = Store::open(&dir.0).unwrap();
        let parent = tasks
            .create(super::super::TaskFields::new("parent", "", None, None).unwrap())
            .unwrap();
        let store = tasks.subtasks();
        let item = store.create(&parent.id, "schema child").unwrap();
        let raw = fs::read_to_string(dir.0.join(SUBTASK_STORE_FILE_NAME)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["version"], SUBTASK_STORE_VERSION);
        assert_eq!(value["parents"][0]["parent_task_id"], parent.id);
        assert_eq!(value["parents"][0]["subtasks"][0]["id"], item.id);
        assert_eq!(value["parents"][0]["subtasks"][0]["revision"], 1);
        assert!(!raw.contains(dir.0.to_string_lossy().as_ref()));
        assert!(!raw.contains("LOCALAPPDATA"));
    }
}
