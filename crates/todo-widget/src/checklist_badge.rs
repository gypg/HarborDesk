//! Selected parent's checklist progress; unchanged sidecars do not get parsed or redrawn.
use crate::model::{file_stamp, FileStamp};
use harbor_todo_core::{subtasks::SUBTASK_STORE_FILE_NAME, Error, Store};
use std::path::Path;

#[derive(Default)]
pub(crate) struct ChecklistBadge {
    source: Option<(String, Option<FileStamp>)>,
    label: String,
}

impl ChecklistBadge {
    pub fn refresh(&mut self, dir: &Path, store: &Store, parent: Option<&str>) -> Option<&str> {
        let label = match parent {
            None => {
                self.source = None;
                if self.label == "子任务" {
                    return None;
                }
                "子任务".to_owned()
            }
            Some(id) => match file_stamp(&dir.join(SUBTASK_STORE_FILE_NAME)) {
                Err(_) => {
                    self.source = None;
                    "子任务（不可读）".to_owned()
                }
                Ok(stamp) => {
                    if self
                        .source
                        .as_ref()
                        .is_some_and(|(old_id, old)| old_id == id && old == &stamp)
                    {
                        return None;
                    }
                    let read = match stamp {
                        None => Ok(Vec::new()),
                        Some(_) => store.subtasks().list(id),
                    };
                    match read {
                        Ok(rows) => {
                            self.source = Some((id.to_owned(), stamp));
                            if rows.is_empty() {
                                "子任务".to_owned()
                            } else {
                                format!(
                                    "子任务（{}/{}）",
                                    rows.iter().filter(|r| r.completed).count(),
                                    rows.len()
                                )
                            }
                        }
                        Err(error) => {
                            // A malformed/unsupported file stays unreadable until replaced.
                            // Transient I/O errors must retry even if the timestamp is unchanged.
                            self.source = matches!(
                                error,
                                Error::CorruptStore
                                    | Error::UnsupportedVersion
                                    | Error::LimitExceeded
                            )
                            .then(|| (id.to_owned(), stamp));
                            "子任务（不可读）".to_owned()
                        }
                    }
                }
            },
        };
        if self.label == label {
            return None;
        }
        self.label = label;
        Some(&self.label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_todo_core::TaskFields;
    use std::fs;

    #[test]
    fn tracks_the_saved_parent_and_another_writer_without_touching_the_parent_file() {
        let dir = std::env::temp_dir().join(format!(
            "harbor-child-badge-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let s = Store::open(&dir).unwrap();
        let p = s
            .create(TaskFields::new("同名", "", None, None).unwrap())
            .unwrap();
        let other = s
            .create(TaskFields::new("同名", "", None, None).unwrap())
            .unwrap();
        let original = fs::read(dir.join("tasks-v1.json")).unwrap();
        let mut badge = ChecklistBadge::default();
        assert_eq!(badge.refresh(&dir, &s, Some(&p.id)), Some("子任务"));
        assert!(!dir.join(SUBTASK_STORE_FILE_NAME).exists());
        let writer = Store::open(&dir).unwrap().subtasks();
        let a = writer.create(&p.id, "检查").unwrap();
        writer.create(&p.id, "检查").unwrap();
        assert_eq!(badge.refresh(&dir, &s, Some(&p.id)), Some("子任务（0/2）"));
        assert_eq!(badge.refresh(&dir, &s, Some(&p.id)), None);
        writer
            .set_completed(&p.id, &a.id, a.revision, true)
            .unwrap();
        assert_eq!(badge.refresh(&dir, &s, Some(&p.id)), Some("子任务（1/2）"));
        assert_eq!(badge.refresh(&dir, &s, Some(&other.id)), Some("子任务"));
        assert_eq!(badge.refresh(&dir, &s, Some(&p.id)), Some("子任务（1/2）"));
        let file = dir.join(SUBTASK_STORE_FILE_NAME);
        let valid = fs::read(&file).unwrap();
        fs::write(&file, b"{broken").unwrap();
        assert_eq!(
            badge.refresh(&dir, &s, Some(&p.id)),
            Some("子任务（不可读）")
        );
        assert_eq!(fs::read(&file).unwrap(), b"{broken");
        assert!(badge.source.is_some());
        assert_eq!(badge.refresh(&dir, &s, Some(&p.id)), None);
        fs::write(file, valid).unwrap();
        assert_eq!(badge.refresh(&dir, &s, Some(&p.id)), Some("子任务（1/2）"));
        assert_eq!(badge.refresh(&dir, &s, None), Some("子任务"));
        assert_eq!(fs::read(dir.join("tasks-v1.json")).unwrap(), original);
        fs::remove_dir_all(dir).unwrap();
    }
}
