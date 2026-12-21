use harbor_task_series::{reminders, ExceptionState, Frequency, SeriesStore};
use harbor_todo_core::{delivery::DELIVERY_SOURCE, Store, TaskFields};
use std::path::PathBuf;
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        let root = std::env::temp_dir();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        // Reserve the directory itself: Windows can give parallel tests the
        // same wall-clock stamp, and prior evidence must never be reused.
        for attempt in 0..100 {
            let path = root.join(format!(
                "d09-series-{}-{}-{}",
                std::process::id(),
                stamp,
                attempt
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("Could not reserve test directory {}: {error}", path.display()),
            }
        }
        panic!("Could not reserve an isolated task-series test directory");
    }
}
#[test]
fn island_action_requires_visible_ack_and_current_task() {
    let directory = Dir::new();
    let store = Store::open(&directory.0).unwrap();
    let now = reminders::utc_now_ms();
    let task = store.create(TaskFields::new("一次", "", None, Some(now)).unwrap()).unwrap();
    let notice = reminders::lease(&directory.0, DELIVERY_SOURCE, now).unwrap().unwrap();
    assert!(!reminders::complete(&directory.0, &notice.key).unwrap());
    assert!(reminders::acknowledge(&directory.0, DELIVERY_SOURCE, &notice).unwrap());
    assert!(!store.get(&task.id).unwrap().completed);
    assert!(reminders::complete(&directory.0, &notice.key).unwrap());
    assert!(!reminders::complete(&directory.0, &notice.key).unwrap());
    assert!(store.get(&task.id).unwrap().completed);
    let task = store.create(TaskFields::new("原版", "", None, Some(now)).unwrap()).unwrap();
    let notice = reminders::lease(&directory.0, DELIVERY_SOURCE, now).unwrap().unwrap();
    assert!(reminders::acknowledge(&directory.0, DELIVERY_SOURCE, &notice).unwrap());
    let current = store.get(&task.id).unwrap();
    let edited = store.update(&task.id, current.revision, TaskFields::new("改过", "", None, None).unwrap()).unwrap();
    assert!(!reminders::complete(&directory.0, &notice.key).unwrap());
    assert_eq!(store.get(&task.id).unwrap(), edited);
}

#[test]
fn island_done_only_completes_displayed_day() {
    let directory = Dir::new();
    let store = Store::open(&directory.0).unwrap();
    let series = SeriesStore::open(&directory.0).unwrap();
    let now = reminders::utc_now_ms();
    let today = local_day(now);
    let task = store.create(TaskFields::new("每日", "", Some(today), Some(now)).unwrap()).unwrap();
    series.set_rule(&task, Frequency::Daily { interval_days: 1 }, None, None).unwrap();
    let notice = reminders::lease(&directory.0, DELIVERY_SOURCE, now).unwrap().unwrap();
    assert!(reminders::acknowledge(&directory.0, DELIVERY_SOURCE, &notice).unwrap());
    assert!(reminders::complete(&directory.0, &notice.key).unwrap());
    assert!(!reminders::complete(&directory.0, &notice.key).unwrap());
    assert_eq!(store.get(&task.id).unwrap(), task);
    let rules = series.read().unwrap().rules;
    assert_eq!(rules[0].exceptions.get(&today), Some(&ExceptionState::Done));
    assert_eq!(rules[0].exceptions.len(), 1);
}

#[test]
fn recurring_identity_done_skip_undo_edit_and_restart_share_task_uuid() {
    let d = Dir::new();
    let s = Store::open(&d.0).unwrap();
    let series = SeriesStore::open(&d.0).unwrap();
    let now = reminders::utc_now_ms();
    let today = local_day(now);
    let task = s
        .create(TaskFields::new("repeat", "", Some(today), Some(now - 1000)).unwrap())
        .unwrap();
    let mut rule = series
        .set_rule(&task, Frequency::Daily { interval_days: 1 }, None, None)
        .unwrap();
    let first = reminders::pump(&d.0, now).unwrap();
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].task_id, task.id);
    let a = reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .unwrap();
    assert_eq!(a.key.occurrence, today.to_string());
    assert_eq!(a.key.rule_revision, rule.revision);
    assert!(reminders::acknowledge(&d.0, DELIVERY_SOURCE, &a).unwrap());
    assert!(reminders::pump(&d.0, now).unwrap().items.is_empty());
    // Rewinding before the anchor date, then returning, preserves the exact
    // committed occurrence ACK instead of deleting/recreating it.
    assert!(reminders::pump(&d.0, now - 3 * 86400000)
        .unwrap()
        .items
        .is_empty());
    assert_eq!(s.deliveries().unwrap().len(), 1);
    assert!(s.deliveries().unwrap()[0].acknowledged);
    assert!(reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .is_none());
    let tomorrow: harbor_todo_core::CivilDate =
        harbor_task_recurrence::CivilDate::new(today.year(), today.month(), today.day())
            .unwrap()
            .next_day()
            .unwrap()
            .to_string()
            .parse()
            .unwrap();
    rule = series
        .set_exception(&task, tomorrow, ExceptionState::Done, rule.revision)
        .unwrap();
    assert!(reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .is_none());
    assert_eq!(s.deliveries().unwrap()[0].key, a.key);
    rule = series
        .set_exception(&task, today, ExceptionState::Done, rule.revision)
        .unwrap();
    assert!(reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .is_none());
    rule = series
        .set_exception(&task, today, ExceptionState::Skip, rule.revision)
        .unwrap();
    assert!(reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .is_none());
    series.clear_exception(&task, today, rule.revision).unwrap();
    let pending = reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .unwrap();
    assert_eq!(pending.key.task_id, task.id);
    let edited = s
        .update(
            &task.id,
            task.revision,
            TaskFields::new("edited repeat", "", Some(today), Some(now - 500)).unwrap(),
        )
        .unwrap();
    assert!(!reminders::acknowledge(&d.0, DELIVERY_SOURCE, &pending).unwrap());
    let a = reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .unwrap();
    assert_eq!(a.notice.title, "edited repeat");
    assert_eq!(a.key.revision, edited.revision);
    s.set_completed(&edited.id, edited.revision, true).unwrap();
    assert!(!reminders::acknowledge(&d.0, DELIVERY_SOURCE, &a).unwrap());
    assert!(reminders::lease(&d.0, DELIVERY_SOURCE, now + 86400000)
        .unwrap()
        .is_none());
}
#[test]
fn independent_background_guard_publishes_without_editor_and_joins() {
    let d = Dir::new();
    let s = Store::open(&d.0).unwrap();
    s.create(TaskFields::new("background", "", None, Some(1)).unwrap())
        .unwrap();
    let worker = reminders::Background::start(d.0.clone());
    let start = std::time::Instant::now();
    while s.deliveries().unwrap().is_empty() {
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    drop(worker);
    assert_eq!(s.deliveries().unwrap().len(), 1);
    assert!(s.claim_due(10).unwrap().items.is_empty());
}

#[test]
fn future_occurrence_with_multiday_reminder_lead_is_due_now() {
    let d = Dir::new();
    let s = Store::open(&d.0).unwrap();
    let series = SeriesStore::open(&d.0).unwrap();
    let now = reminders::utc_now_ms();
    let today = local_day(now);
    let future: harbor_todo_core::CivilDate =
        harbor_task_recurrence::CivilDate::new(today.year(), today.month(), today.day())
            .unwrap()
            .next_day()
            .unwrap()
            .next_day()
            .unwrap()
            .next_day()
            .unwrap()
            .to_string()
            .parse()
            .unwrap();
    let t = s
        .create(TaskFields::new("three-day lead", "", Some(future), Some(now - 1000)).unwrap())
        .unwrap();
    series
        .set_rule(&t, Frequency::Daily { interval_days: 1 }, None, None)
        .unwrap();
    let a = reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .unwrap();
    assert_eq!(a.key.task_id, t.id);
    assert_eq!(a.key.occurrence, future.to_string());
    assert_eq!(a.key.scheduled_at_ms, now - 1000);
    assert!(reminders::acknowledge(&d.0, DELIVERY_SOURCE, &a).unwrap());
    assert!(reminders::lease(&d.0, DELIVERY_SOURCE, now)
        .unwrap()
        .is_none());
}

#[test]
fn corrupt_rule_preserves_unacked_outbox_and_background_reports_then_recovers() {
    let d = Dir::new();
    let s = Store::open(&d.0).unwrap();
    s.create(TaskFields::new("recover", "", None, Some(1)).unwrap())
        .unwrap();
    reminders::pump(&d.0, reminders::utc_now_ms()).unwrap();
    let p = d.0.join("tasks-v1.json");
    let before = std::fs::read(&p).unwrap();
    let rule = d.0.join("task-series-v1.json");
    std::fs::write(&rule, b"{broken").unwrap();
    assert!(reminders::lease(&d.0, DELIVERY_SOURCE, reminders::utc_now_ms()).is_err());
    assert_eq!(std::fs::read(&p).unwrap(), before);
    let worker = reminders::Background::start(d.0.clone());
    let start = std::time::Instant::now();
    while worker.status().last_error.is_none() {
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::fs::write(&rule, b"{\"version\":1,\"next_revision\":1,\"rules\":{}}").unwrap();
    while worker.status().last_error.is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    drop(worker);
    assert!(
        reminders::lease(&d.0, DELIVERY_SOURCE, reminders::utc_now_ms())
            .unwrap()
            .is_some()
    );
}
#[cfg(windows)]
fn local_day(now: i64) -> harbor_todo_core::CivilDate {
    // The epoch date is deliberately obtained from the real Windows local
    // conversion, same independent API as calendar native clocks.
    #[repr(C)]
    #[derive(Default)]
    struct ST {
        y: u16,
        m: u16,
        w: u16,
        d: u16,
        h: u16,
        min: u16,
        s: u16,
        ms: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(s: *mut ST);
    }
    let _ = now;
    let mut s = ST::default();
    unsafe { GetLocalTime(&mut s) };
    harbor_todo_core::CivilDate::new(s.y, s.m as u8, s.d as u8).unwrap()
}
#[cfg(not(windows))]
fn local_day(_: i64) -> harbor_todo_core::CivilDate {
    "2026-12-14".parse().unwrap()
}
