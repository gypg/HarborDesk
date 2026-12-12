use super::*;
use harbor_task_series::{ExceptionState, Frequency, SeriesRule, SeriesStore};
use harbor_todo_core::{Store, TaskFields};
use std::path::{Path, PathBuf};
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Repeat {
    None,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    Preserve,
}
impl Repeat {
    pub fn of(rule: Option<&SeriesRule>) -> Self {
        match rule.map(|r| &r.frequency) {
            None => Self::None,
            Some(Frequency::Daily { interval_days: 1 }) => Self::Daily,
            Some(Frequency::Weekdays) => Self::Weekdays,
            Some(Frequency::Weekly { interval_weeks: 1 }) => Self::Weekly,
            Some(Frequency::Monthly) => Self::Monthly,
            _ => Self::Preserve,
        }
    }
    fn frequency(&self) -> Option<Frequency> {
        match self {
            Self::Daily => Some(Frequency::Daily { interval_days: 1 }),
            Self::Weekdays => Some(Frequency::Weekdays),
            Self::Weekly => Some(Frequency::Weekly { interval_weeks: 1 }),
            Self::Monthly => Some(Frequency::Monthly),
            _ => None,
        }
    }
}
#[derive(Clone)]
pub struct Draft {
    pub fields: TaskFields,
    pub timing: Option<Timing>,
    pub repeat: Repeat,
}
/// The session retains the UUID/revision even on a partial commit. A retry
/// edits that task instead of creating a duplicate. Revisions of every store
/// are rechecked before writes, including same-value submissions.
pub struct EditSession {
    dir: PathBuf,
    pub task: Option<Task>,
    pub rule: Option<SeriesRule>,
    pub times: TimeStore,
}
impl EditSession {
    pub fn open(dir: &Path, id: Option<&str>) -> Result<Self, String> {
        let times = TimeStore::open(dir)?;
        let task = id
            .map(|id| Store::open(dir).and_then(|s| s.get(id)))
            .transpose()
            .map_err(|e| e.to_string())?;
        let rules = SeriesStore::open(dir)
            .and_then(|s| s.read())
            .map_err(|e| e.to_string())?;
        let rule = task
            .as_ref()
            .and_then(|t| rules.rules.into_iter().find(|r| r.source_id == t.id));
        Ok(Self {
            dir: dir.into(),
            task,
            rule,
            times,
        })
    }
    pub fn reload_preserving_draft(&mut self) -> Result<(), String> {
        *self = Self::open(&self.dir, self.task.as_ref().map(|t| t.id.as_str()))?;
        Ok(())
    }
    pub fn save(&mut self, draft: &Draft) -> Result<Task, String> {
        self.save_with(draft, || Ok(()))
    }
    pub(super) fn save_with(
        &mut self,
        draft: &Draft,
        before_times: impl FnOnce() -> Result<(), String>,
    ) -> Result<Task, String> {
        TaskFields::new(
            &draft.fields.title,
            &draft.fields.notes,
            draft.fields.due_date,
            draft.fields.reminder_at_ms,
        )
        .map_err(|e| e.to_string())?;
        if let Some(t) = &draft.timing {
            t.validate()?;
            if draft.fields.due_date != Some(t.due_date) {
                return Err("任务日期与开始日期不一致".into());
            }
        }
        let todo = Store::open(&self.dir).map_err(|e| e.to_string())?;
        let series = SeriesStore::open(&self.dir).map_err(|e| e.to_string())?;
        let snapshot = series.read().map_err(|e| e.to_string())?;
        if let Some(old) = &self.task {
            let current = todo.get(&old.id).map_err(|e| e.to_string())?;
            if &current != old {
                return Err("共享待办已变更，拒绝旧编辑版本".into());
            }
            if snapshot.rules.iter().find(|r| r.source_id == old.id) != self.rule.as_ref() {
                return Err("重复规则已变更，拒绝旧编辑版本".into());
            }
        }
        self.times.assert_current()?;
        let task = match &self.task {
            Some(old) if old.fields == draft.fields => old.clone(),
            Some(old) => todo
                .update(&old.id, old.revision, draft.fields.clone())
                .map_err(|e| e.to_string())?,
            None => todo
                .create(draft.fields.clone())
                .map_err(|e| e.to_string())?,
        };
        self.task = Some(task.clone());
        let mut times = self.times.times().clone();
        match &draft.timing {
            Some(t) => {
                times.tasks.insert(task.id.clone(), t.clone());
            }
            None => {
                times.tasks.remove(&task.id);
            }
        }
        self.times.save_with(&times, before_times).map_err(|e| {
            format!(
                "任务已保留（{}），时间未保存：{e}；草稿保留，重载版本后重试",
                task.id
            )
        })?;
        if draft.repeat != Repeat::Preserve && draft.repeat != Repeat::of(self.rule.as_ref()) {
            let result = if let Some(f) = draft.repeat.frequency() {
                series
                    .set_rule(
                        &task,
                        f,
                        self.rule.as_ref().and_then(|r| r.end),
                        self.rule.as_ref().map(|r| r.revision),
                    )
                    .map(Some)
            } else if let Some(r) = &self.rule {
                series.remove_rule(&task, r.revision).map(|_| None)
            } else {
                Ok(None)
            };
            self.rule = result.map_err(|e| {
                format!("任务和时间已保存，重复规则未保存：{e}；保留草稿并重载版本重试")
            })?;
        }
        Ok(task)
    }
}
pub fn toggle(dir: &Path, row: &Row) -> Result<(), String> {
    let todo = Store::open(dir).map_err(|e| e.to_string())?;
    let task = todo.get(&row.source.id).map_err(|e| e.to_string())?;
    if task.revision != row.source.revision {
        return Err("任务已改变，请刷新后再完成".into());
    }
    if row.recurring {
        let series = SeriesStore::open(dir).map_err(|e| e.to_string())?;
        let rules = series.read().map_err(|e| e.to_string())?;
        let rule = rules
            .rules
            .iter()
            .find(|r| r.source_id == task.id)
            .ok_or("重复规则已删除")?;
        if Some(rule.revision) != row.rule_revision {
            return Err("重复状态已改变，请刷新后重试".into());
        }
        if row.completed {
            series.clear_exception(&task, civil(row.day), rule.revision)
        } else {
            series.set_exception(&task, civil(row.day), ExceptionState::Done, rule.revision)
        }
        .map_err(|e| e.to_string())?;
    } else {
        todo.set_completed(&task.id, task.revision, !row.completed)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
