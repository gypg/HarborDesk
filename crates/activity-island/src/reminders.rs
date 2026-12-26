//! Profile/source-bound durable consumer. Music remains an independent channel.
use crate::Profile;
use harbor_todo_core::{
    delivery::{DeliveryAttempt, DELIVERY_SOURCE},
    Store,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Binding {
    profile: String,
    directory: PathBuf,
    source: String,
}
impl Binding {
    pub fn default_tasks(profile: &Profile) -> Result<Self, String> {
        let tasks = Store::open_default().map_err(|error| error.to_string())?;
        Self::new(profile, tasks.directory(), DELIVERY_SOURCE)
    }

    pub fn new(
        profile: &Profile,
        directory: impl AsRef<Path>,
        source: &str,
    ) -> Result<Self, String> {
        if source != DELIVERY_SOURCE {
            return Err("提醒来源必须为 tasks".into());
        }
        let directory = directory.as_ref();
        Profile::open_in(directory)?;
        Ok(Self {
            profile: profile.key().into(),
            directory: directory.into(),
            source: source.into(),
        })
    }
    pub(crate) fn connect(&self, profile: &Profile) -> Result<Consumer, String> {
        if self.profile != profile.key() {
            return Err("提醒来源与选定 profile 不匹配".into());
        }
        Ok(Consumer {
            store: Store::open(&self.directory).map_err(|e| e.to_string())?,
            source: self.source.clone(),
            directory: self.directory.clone(),
        })
    }
}

pub struct Consumer {
    store: Store,
    source: String,
    directory: PathBuf,
}
impl Consumer {
    pub fn connect(profile: &Profile, binding: &Binding) -> Result<Self, String> {
        binding.connect(profile)
    }
    /// Evaluate rules under their lock immediately before reserving. This also
    /// runs the production path when only the island is open.
    pub fn next(&self, now: i64) -> Result<Option<DeliveryAttempt>, String> {
        harbor_task_series::reminders::lease(&self.directory, &self.source, now)
            .map_err(|e| e.to_string())
    }
    pub fn next_now(&self) -> Result<Option<DeliveryAttempt>, String> {
        harbor_task_series::reminders::lease_now(&self.directory, &self.source)
            .map_err(|error| error.to_string())
    }
    pub fn refresh(&self, now: i64) -> Result<(), String> {
        harbor_task_series::reminders::pump(&self.directory, now).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn acknowledge(&self, attempt: &DeliveryAttempt) -> Result<bool, String> {
        harbor_task_series::reminders::acknowledge(&self.directory, &self.source, attempt)
            .map_err(|e| e.to_string())
    }
    pub fn complete(&self, attempt: &DeliveryAttempt) -> Result<bool, String> {
        harbor_task_series::reminders::complete(&self.directory, &attempt.key)
            .map_err(|error| error.to_string())
    }
    pub fn current(&self, attempt: &DeliveryAttempt) -> Result<bool, String> {
        let task = match self.store.get(&attempt.key.task_id) {
            Ok(t) => t,
            Err(harbor_todo_core::Error::NotFound) => return Ok(false),
            Err(e) => return Err(e.to_string()),
        };
        Ok(!task.completed
            && !task.deleted
            && self
                .store
                .deliveries()
                .map_err(|e| e.to_string())?
                .iter()
                .any(|delivery| {
                    delivery.key == attempt.key
                        && delivery.task_revision == task.revision
                        && (delivery.acknowledged || delivery.lease.as_ref().is_some_and(|lease| lease.token == attempt.token))
                }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_profile_and_source_can_connect() {
        let root = std::env::temp_dir().join(format!("reminder-binding-{}", std::process::id()));
        let a = Profile::open_in(root.join("a")).unwrap();
        let b = Profile::open_in(root.join("b")).unwrap();
        let binding = Binding::new(&a, root.join("todo"), "tasks").unwrap();
        assert!(Consumer::connect(&a, &binding).is_ok());
        assert!(Consumer::connect(&b, &binding).is_err());
        assert!(Binding::new(&a, root.join("todo"), "music").is_err());
        assert!(Binding::new(&a, "relative", "tasks").is_err());
        assert!(!root.exists());
    }
}
