use harbor_activity_island::{reminders::{Binding, Consumer}, Profile};
use harbor_todo_core::delivery::{DeliveryAttempt, LEASE_MS};
use std::time::{Duration, Instant};

pub(super) struct Banner {
    consumer: Consumer,
    current: Option<DeliveryAttempt>,
    deadline: Instant,
    presented: bool,
    acknowledged: bool,
}

impl Banner {
    pub fn open() -> Result<Self, String> {
        let profile = Profile::default_profile()?;
        Self::connect(&profile, &Binding::default_tasks(&profile)?)
    }

    fn connect(profile: &Profile, binding: &Binding) -> Result<Self, String> {
        Ok(Self {
            consumer: Consumer::connect(profile, binding)?,
            current: None,
            deadline: Instant::now(),
            presented: false,
            acknowledged: false,
        })
    }

    pub fn title(&self) -> Option<&str> {
        self.current.as_ref().map(|attempt| attempt.notice.title.as_str())
    }

    pub fn clear(&mut self) {
        self.current = None;
        self.acknowledged = false;
        self.presented = false;
    }

    pub fn poll(&mut self, now: Instant) {
        if let Some(attempt) = &self.current {
            if now < self.deadline && self.consumer.current(attempt) == Ok(true) {
                return;
            }
            self.clear();
        }
        if let Ok(Some(attempt)) = self.consumer.next_now() {
            self.current = Some(attempt);
            self.deadline = now + Duration::from_millis(LEASE_MS as u64);
        }
    }

    pub fn mark_presented(&mut self) {
        self.presented = self.current.is_some();
    }

    pub fn acknowledge_visible(&mut self, now: Instant) {
        let Some(attempt) = &self.current else { return };
        if !self.presented || self.acknowledged || now >= self.deadline {
            return;
        }
        match self.consumer.acknowledge(attempt) {
            Ok(true) => {
                self.acknowledged = true;
                self.deadline = now + Duration::from_secs(8);
            }
            Ok(false) => self.deadline = now,
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_todo_core::{Store, TaskFields};

    #[test]
    fn bar_and_island_share_one_delivery_after_editor_closes() {
        let utc = harbor_task_series::reminders::utc_now_ms();
        let root = std::env::temp_dir().join(format!("harbor-bar-reminder-{}-{utc}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let profile = Profile::open_in(&root).unwrap();
        let binding = Binding::new(&profile, &root, "tasks").unwrap();
        let island = Consumer::connect(&profile, &binding).unwrap();
        let store = Store::open(&root).unwrap();
        store.create(TaskFields::new("同步提醒", "", None, Some(utc)).unwrap()).unwrap();
        drop(store);
        let mut banner = Banner::connect(&profile, &binding).unwrap();
        let now = Instant::now();
        banner.poll(now);
        assert_eq!(banner.title(), Some("同步提醒"));
        banner.acknowledge_visible(now);
        assert!(!Store::open(&root).unwrap().deliveries().unwrap()[0].acknowledged);
        assert!(island.next_now().unwrap().is_none());
        banner.mark_presented();
        banner.acknowledge_visible(now);
        assert!(Store::open(&root).unwrap().deliveries().unwrap()[0].acknowledged);
        banner.poll(now + Duration::from_secs(9));
        assert!(banner.title().is_none());
        assert!(island.next(utc + 10_000).unwrap().is_none());
        let tasks = Store::open(&root).unwrap();
        let task = tasks.create(TaskFields::new("取消提醒", "", None, Some(utc)).unwrap()).unwrap();
        banner.poll(now);
        assert_eq!(banner.title(), Some("取消提醒"));
        let current = tasks.get(&task.id).unwrap();
        tasks.delete(&task.id, current.revision).unwrap();
        banner.mark_presented();
        banner.acknowledge_visible(now);
        banner.poll(now);
        assert!(banner.title().is_none());
        for file in std::fs::read_dir(&root).unwrap() {
            std::fs::remove_file(file.unwrap().path()).unwrap();
        }
        std::fs::remove_dir(root).unwrap();
    }
}
