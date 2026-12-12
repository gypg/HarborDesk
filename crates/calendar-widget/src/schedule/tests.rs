use super::*;
use harbor_task_series::{ExceptionState, Frequency, SeriesStore};
use harbor_todo_core::{Query, Store, TaskFields};
use std::{fs, path::PathBuf};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "calendar48-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn time(s: &str) -> LocalTime {
    LocalTime::parse(s).unwrap()
}
fn task(id: u32, day: Date) -> Task {
    Task {
        id: format!("{id:08x}-0000-4000-8000-000000000000"),
        revision: 1,
        fields: TaskFields::new(format!("任务{id}"), "原备注", Some(civil(day)), None).unwrap(),
        completed: false,
        deleted: false,
        reminder_claimed_at_ms: None,
    }
}
fn state(day: Date, theme: crate::CalendarTheme, view: BoardView) -> CalendarState {
    CalendarState::new_with_preferences(day, day, crate::CalendarPreferences { theme, view })
        .unwrap()
}
fn draft() -> Draft {
    let start = time("2024-12-31 23:30");
    Draft {
        fields: TaskFields::new(
            "跨年任务",
            "保留备注",
            Some(civil(start.date)),
            Some(123456),
        )
        .unwrap(),
        timing: Some(Timing::between(start, time("2025-01-01 01:15")).unwrap()),
        repeat: Repeat::Daily,
    }
}
#[test]
fn strict_time_parse_leap_and_calendar_endpoints() {
    for s in ["2024-02-29 00:00", "1601-01-01 00:00", "9999-12-31 23:59"] {
        assert_eq!(time(s).text(), s);
    }
    for s in [
        "2023-02-29 00:00",
        "2024-01-01 24:00",
        "2024-01-01 23:60",
        "2024-01-01 +1:00",
        "2024-01-01 00:+1",
        "1600-01-01 00:00",
        "2024-01-01T00:00",
        "2024-01-01 一:二",
        "ééééé 00:00",
    ] {
        assert!(LocalTime::parse(s).is_err(), "{s}");
    }
    assert!(time("9999-12-31 23:59").add(1).is_none());
    assert!(time("1601-01-01 00:00").add(-1).is_none());
}
#[test]
fn timing_duration_and_exact_midnight_do_not_leak() {
    let start = time("2024-12-31 23:00");
    let timing = Timing::between(start, time("2025-01-01 00:00")).unwrap();
    assert_eq!(timing.duration_minutes, 60);
    assert!(Timing::between(start, start).is_err());
    let t = task(1, start.date);
    let mut times = Times::empty();
    times.tasks.insert(t.id.clone(), timing);
    let agenda = project(
        &state(start.date, crate::CalendarTheme::Spacious, BoardView::Week),
        &[t],
        &SeriesSnapshot::default(),
        &times,
        start,
    );
    assert_eq!(agenda.blocks().len(), 1);
    assert_eq!(agenda.blocks()[0].end, 1440);
    assert!(Timing::between(start, start.add(31 * 1440 + 1).unwrap()).is_err());
}
#[test]
fn all_thirty_two_theme_view_combinations_and_week_origins() {
    let day = time("2024-12-31 12:00").date;
    for theme in crate::CalendarTheme::ALL {
        for view in BoardView::ALL {
            let s = state(day, theme, view);
            let a = project(
                &s,
                &[task(1, day)],
                &SeriesSnapshot::default(),
                &Times::empty(),
                LocalTime {
                    date: day,
                    minute: 720,
                },
            );
            assert_eq!(a.total, 1, "{theme:?}/{view:?}");
            if view == BoardView::Week {
                assert_eq!(a.dates.len(), 7);
                assert_eq!(a.dates.first(), Some(&s.board_range().0));
                assert!(a.dates.contains(&time("2025-01-01 00:00").date));
            }
        }
    }
}
#[test]
fn all_two_weeks_next_in_progress_end_exclusion_and_clock_rollback() {
    let n = time("2024-12-31 10:00");
    let mut tasks = Vec::new();
    let mut times = Times::empty();
    for (i, offset) in [-1, 0, 13, 14].into_iter().enumerate() {
        let d = n.date.add_days(offset).unwrap();
        let t = task(i as u32, d);
        times.tasks.insert(
            t.id.clone(),
            Timing::between(
                LocalTime {
                    date: d,
                    minute: 540,
                },
                LocalTime {
                    date: d,
                    minute: 660,
                },
            )
            .unwrap(),
        );
        tasks.push(t);
    }
    let s = state(n.date, crate::CalendarTheme::Todo, BoardView::All);
    let a = project(&s, &tasks, &SeriesSnapshot::default(), &times, n);
    assert_eq!(a.total, 2);
    assert_eq!(a.dates.len(), 14);
    assert_eq!(a.next.unwrap().source.id, tasks[1].id);
    let later = project(
        &s,
        &tasks,
        &SeriesSnapshot::default(),
        &times,
        time("2024-12-31 11:00"),
    );
    assert_eq!(later.total, 1);
    let earlier = project(
        &s,
        &tasks,
        &SeriesSnapshot::default(),
        &times,
        time("2024-12-31 09:00"),
    );
    assert_eq!(earlier.total, 2);
    let newday = project(
        &s,
        &tasks,
        &SeriesSnapshot::default(),
        &times,
        time("2025-01-01 00:00"),
    );
    assert_eq!(newday.dates[0], time("2025-01-01 00:00").date);
}
#[test]
fn cross_day_blocks_clip_and_transitive_overlap_uses_distinct_lanes() {
    let d = time("2024-02-29 00:00").date;
    let mut tasks = Vec::new();
    let mut times = Times::empty();
    for (i, (start, end)) in [(60, 120), (90, 180), (150, 240), (240, 300)]
        .into_iter()
        .enumerate()
    {
        let t = task(i as u32, d);
        times.tasks.insert(
            t.id.clone(),
            Timing {
                due_date: civil(d),
                start_minute: start,
                duration_minutes: end - start as u32,
            },
        );
        tasks.push(t);
    }
    let a = project(
        &state(d, crate::CalendarTheme::Todo, BoardView::Day),
        &tasks,
        &SeriesSnapshot::default(),
        &times,
        time("2024-02-29 00:00"),
    );
    let b = a.blocks();
    assert_eq!(b.len(), 4);
    assert_eq!(b[0].lanes, 2);
    assert_eq!(b[1].lanes, 2);
    assert_eq!(b[2].lanes, 2);
    assert_eq!(b[3].lanes, 1);
}
#[test]
fn moved_shared_due_date_does_not_reuse_stale_time() {
    let d = time("2024-02-29 00:00").date;
    let mut t = task(1, d);
    let mut times = Times::empty();
    times.tasks.insert(
        t.id.clone(),
        Timing {
            due_date: civil(d),
            start_minute: 600,
            duration_minutes: 60,
        },
    );
    t.fields.due_date = Some(civil(d.add_days(1).unwrap()));
    let a = project(
        &state(
            d.add_days(1).unwrap(),
            crate::CalendarTheme::Todo,
            BoardView::Day,
        ),
        &[t],
        &SeriesSnapshot::default(),
        &times,
        LocalTime { date: d, minute: 0 },
    );
    assert_eq!(a.total, 1);
    assert!(a.rows[0].span.is_none());
}
#[test]
fn recurring_cross_midnight_done_skip_and_no_duplicate_anchor() {
    let f = Fixture::new();
    let mut e = EditSession::open(&f.0, None).unwrap();
    let task = e.save(&draft()).unwrap();
    let ss = SeriesStore::open(&f.0).unwrap();
    let mut rule = ss.read().unwrap().rules[0].clone();
    rule = ss
        .set_exception(
            &task,
            civil(time("2025-01-01 00:00").date),
            ExceptionState::Done,
            rule.revision,
        )
        .unwrap();
    ss.set_exception(
        &task,
        civil(time("2025-01-02 00:00").date),
        ExceptionState::Skip,
        rule.revision,
    )
    .unwrap();
    let a = project(
        &state(
            time("2025-01-01 00:00").date,
            crate::CalendarTheme::Todo,
            BoardView::Day,
        ),
        &[task],
        &ss.read().unwrap(),
        e.times.times(),
        time("2025-01-01 00:00"),
    );
    assert_eq!(a.total, 2);
    assert!(a.rows.iter().any(|r| r.completed));
    assert_eq!(a.blocks().len(), 2);
}
#[test]
fn bounded_rows_count_large_snapshot_without_unbounded_native_allocations() {
    let d = time("2024-01-01 00:00").date;
    let tasks: Vec<_> = (0..1500).map(|i| task(i, d)).collect();
    let a = project(
        &state(d, crate::CalendarTheme::Todo, BoardView::All),
        &tasks,
        &SeriesSnapshot::default(),
        &Times::empty(),
        LocalTime { date: d, minute: 0 },
    );
    assert_eq!(a.total, 1500);
    assert_eq!(a.rows.len(), 1000);
}
#[test]
fn store_restart_and_legacy_bytes_not_migrated() {
    let f = Fixture::new();
    let legacy = f.0.join("tasks-v1.json");
    fs::write(&legacy, b"arbitrary future legacy bytes\r\n").unwrap();
    let before = fs::read(&legacy).unwrap();
    let mut s = TimeStore::open(&f.0).unwrap();
    let mut t = Times::empty();
    let task = task(1, time("2024-01-01 00:00").date);
    t.tasks.insert(task.id, draft().timing.unwrap());
    s.save(&t).unwrap();
    assert_eq!(TimeStore::open(&f.0).unwrap().times(), s.times());
    assert_eq!(fs::read(legacy).unwrap(), before);
}
#[test]
fn store_missing_read_is_side_effect_free_and_bad_future_unknown_are_authoritative() {
    let f = Fixture::new();
    let missing = f.0.join("missing");
    TimeStore::open(&missing).unwrap();
    assert!(!missing.exists());
    for b in [
        b"".to_vec(),
        b"{".to_vec(),
        b"null".to_vec(),
        b"{\"version\":99,\"generation\":1,\"tasks\":{}}".to_vec(),
        b"{\"version\":1,\"generation\":1,\"tasks\":{},\"extra\":true}".to_vec(),
    ] {
        fs::write(f.0.join(FILE_NAME), &b).unwrap();
        assert!(TimeStore::open(&f.0).is_err());
        assert_eq!(fs::read(f.0.join(FILE_NAME)).unwrap(), b);
    }
}
#[test]
fn store_stale_same_value_and_empty_delete_replace_conflicts() {
    let f = Fixture::new();
    let mut a = TimeStore::open(&f.0).unwrap();
    let mut b = TimeStore::open(&f.0).unwrap();
    a.save(&Times::empty()).unwrap();
    assert!(b.save(&Times::empty()).is_err());
    for bytes in [None, Some(Vec::new()), Some(b"newer".to_vec())] {
        let mut a = TimeStore::open(&f.0).unwrap();
        if let Some(b) = &bytes {
            fs::write(f.0.join(FILE_NAME), b).unwrap();
        } else {
            fs::remove_file(f.0.join(FILE_NAME)).unwrap();
        }
        assert!(a.save(&Times::empty()).is_err());
        assert_eq!(fs::read(f.0.join(FILE_NAME)).ok(), bytes);
        fs::write(
            f.0.join(FILE_NAME),
            serde_json::to_vec(&Times::empty()).unwrap(),
        )
        .unwrap();
    }
}
#[test]
fn store_failure_keeps_bytes_memory_and_cleans_temp() {
    let f = Fixture::new();
    let mut s = TimeStore::open(&f.0).unwrap();
    s.save(&Times::empty()).unwrap();
    let before = fs::read(f.0.join(FILE_NAME)).unwrap();
    let mut next = Times::empty();
    next.tasks.insert(
        task(1, time("2024-01-01 00:00").date).id,
        draft().timing.unwrap(),
    );
    assert!(s
        .save_with(&next, || Err("injected before replace".into()))
        .is_err());
    assert_eq!(fs::read(f.0.join(FILE_NAME)).unwrap(), before);
    assert!(s.times().tasks.is_empty());
    assert!(fs::read_dir(&f.0).unwrap().all(|p| !p
        .unwrap()
        .path()
        .extension()
        .is_some_and(|e| e == "tmp")));
}
#[test]
fn busy_os_lock_refuses_and_recovers() {
    let f = Fixture::new();
    let l = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(f.0.join(".calendar-schedule.writer"))
        .unwrap();
    l.try_lock().unwrap();
    let mut s = TimeStore::open(&f.0).unwrap();
    assert!(s.save(&Times::empty()).is_err());
    drop(l);
    s.save(&Times::empty()).unwrap();
}
#[test]
fn real_create_edit_restart_and_repeat_completion_share_uuid() {
    let f = Fixture::new();
    let mut session = EditSession::open(&f.0, None).unwrap();
    let t = session.save(&draft()).unwrap();
    let tasks = Store::open(&f.0).unwrap();
    assert_eq!(tasks.get(&t.id).unwrap(), t);
    let mut session = EditSession::open(&f.0, Some(&t.id)).unwrap();
    let mut d = draft();
    d.fields.title = "编辑后".into();
    let t = session.save(&d).unwrap();
    assert_eq!(t.fields.notes, "保留备注");
    assert_eq!(t.fields.reminder_at_ms, Some(123456));
    assert_eq!(tasks.list(Query::All).unwrap().len(), 1);
    let a = project(
        &state(
            time("2025-01-01 00:00").date,
            crate::CalendarTheme::Todo,
            BoardView::Day,
        ),
        &[t.clone()],
        &SeriesStore::open(&f.0).unwrap().read().unwrap(),
        session.times.times(),
        time("2025-01-01 00:00"),
    );
    let row = a
        .rows
        .iter()
        .find(|r| r.day == time("2025-01-01 00:00").date)
        .unwrap();
    toggle(&f.0, row).unwrap();
    assert!(!tasks.get(&t.id).unwrap().completed);
    assert_eq!(
        SeriesStore::open(&f.0).unwrap().read().unwrap().rules[0]
            .exceptions
            .get(&civil(row.day)),
        Some(&ExceptionState::Done)
    );
}
#[test]
fn stale_task_series_and_time_reject_before_shared_task_write() {
    let f = Fixture::new();
    let mut a = EditSession::open(&f.0, None).unwrap();
    let t = a.save(&draft()).unwrap();
    let mut stale = EditSession::open(&f.0, Some(&t.id)).unwrap();
    let store = Store::open(&f.0).unwrap();
    store.set_completed(&t.id, t.revision, true).unwrap();
    let bytes = fs::read(f.0.join("tasks-v1.json")).unwrap();
    assert!(stale.save(&draft()).is_err());
    assert_eq!(fs::read(f.0.join("tasks-v1.json")).unwrap(), bytes);
    let mut fresh = EditSession::open(&f.0, Some(&t.id)).unwrap();
    fs::write(f.0.join(FILE_NAME), b"").unwrap();
    assert!(fresh.save(&draft()).is_err());
    assert_eq!(fs::read(f.0.join("tasks-v1.json")).unwrap(), bytes);
}
#[test]
fn partial_save_keeps_uuid_and_reload_retries_without_duplicate() {
    let f = Fixture::new();
    let mut a = EditSession::open(&f.0, None).unwrap();
    assert!(a
        .save_with(&draft(), || Err("disk replacement failed".into()))
        .is_err());
    let id = a.task.as_ref().unwrap().id.clone();
    a.reload_preserving_draft().unwrap();
    let t = a.save(&draft()).unwrap();
    assert_eq!(t.id, id);
    assert_eq!(
        Store::open(&f.0).unwrap().list(Query::All).unwrap().len(),
        1
    );
}
#[test]
fn every_supported_recurrence_is_saved_and_preserved_interval_stays_original() {
    let f = Fixture::new();
    for repeat in [
        Repeat::None,
        Repeat::Daily,
        Repeat::Weekdays,
        Repeat::Weekly,
        Repeat::Monthly,
    ] {
        let mut e = EditSession::open(&f.0, None).unwrap();
        let mut d = draft();
        d.repeat = repeat.clone();
        let t = e.save(&d).unwrap();
        assert_eq!(
            Repeat::of(EditSession::open(&f.0, Some(&t.id)).unwrap().rule.as_ref()),
            repeat
        );
    }
    let mut e = EditSession::open(&f.0, None).unwrap();
    let mut d = draft();
    d.repeat = Repeat::None;
    let t = e.save(&d).unwrap();
    SeriesStore::open(&f.0)
        .unwrap()
        .set_rule(&t, Frequency::Daily { interval_days: 3 }, None, None)
        .unwrap();
    let mut e = EditSession::open(&f.0, Some(&t.id)).unwrap();
    d.repeat = Repeat::Preserve;
    e.save(&d).unwrap();
    assert_eq!(
        e.rule.unwrap().frequency,
        Frequency::Daily { interval_days: 3 }
    );
}
#[test]
fn duplicate_uuid_nested_unknown_invalid_id_and_limits_preserve_bad_bytes() {
    let f = Fixture::new();
    let id = task(1, time("2024-01-01 00:00").date).id;
    let entry = serde_json::to_string(&draft().timing.unwrap()).unwrap();
    let duplicate = format!(
        "{{\"version\":1,\"generation\":0,\"tasks\":{{\"{id}\":{entry},\"{id}\":{entry}}}}}"
    );
    let nested = format!(
        "{{\"version\":1,\"generation\":0,\"tasks\":{{\"{id}\":{}}}}}",
        entry.replace("}", ",\"future\":true}")
    );
    let invalid_id =
        format!("{{\"version\":1,\"generation\":0,\"tasks\":{{\"not-uuid\":{entry}}}}}");
    let too_large = " ".repeat(2 * 1024 * 1024 + 1);
    for bad in [duplicate, nested, invalid_id, too_large] {
        fs::write(f.0.join(FILE_NAME), &bad).unwrap();
        assert!(TimeStore::open(&f.0).is_err());
        assert_eq!(fs::read(f.0.join(FILE_NAME)).unwrap(), bad.as_bytes());
    }
}
#[test]
fn invalid_public_civil_time_is_rejected_before_projection_or_duration() {
    let invalid = LocalTime {
        date: Date::MIN,
        minute: 1440,
    };
    assert!(Timing::between(invalid, time("2024-01-01 00:00")).is_err());
    let a = project(
        &state(Date::MIN, crate::CalendarTheme::Todo, BoardView::All),
        &[],
        &SeriesSnapshot::default(),
        &Times::empty(),
        invalid,
    );
    assert!(a.error.is_some());
    assert!(a.rows.is_empty());
}
#[test]
fn ordinary_completion_undo_and_stale_row_use_existing_shared_revision() {
    let f = Fixture::new();
    let mut e = EditSession::open(&f.0, None).unwrap();
    let mut d = draft();
    d.repeat = Repeat::None;
    let t = e.save(&d).unwrap();
    let s = state(
        time("2024-12-31 00:00").date,
        crate::CalendarTheme::Todo,
        BoardView::Day,
    );
    let a = project(
        &s,
        &[t],
        &SeriesSnapshot::default(),
        e.times.times(),
        time("2024-12-31 10:00"),
    );
    toggle(&f.0, &a.rows[0]).unwrap();
    assert!(toggle(&f.0, &a.rows[0]).is_err());
    let t = Store::open(&f.0)
        .unwrap()
        .get(&a.rows[0].source.id)
        .unwrap();
    assert!(t.completed);
    let b = project(
        &s,
        &[t],
        &SeriesSnapshot::default(),
        e.times.times(),
        time("2024-12-31 10:00"),
    );
    toggle(&f.0, &b.rows[0]).unwrap();
    assert!(
        !Store::open(&f.0)
            .unwrap()
            .get(&b.rows[0].source.id)
            .unwrap()
            .completed
    );
}
#[test]
fn concurrent_rule_change_rejects_edit_before_any_task_or_time_write() {
    let f = Fixture::new();
    let mut e = EditSession::open(&f.0, None).unwrap();
    let t = e.save(&draft()).unwrap();
    let mut stale = EditSession::open(&f.0, Some(&t.id)).unwrap();
    let store = SeriesStore::open(&f.0).unwrap();
    let rule = store.read().unwrap().rules[0].clone();
    store
        .set_exception(
            &t,
            civil(time("2025-01-01 00:00").date),
            ExceptionState::Done,
            rule.revision,
        )
        .unwrap();
    let before_task = fs::read(f.0.join("tasks-v1.json")).unwrap();
    let before_time = fs::read(f.0.join(FILE_NAME)).unwrap();
    let before_series = store.read().unwrap();
    let mut change = draft();
    change.fields.title = "旧重复快照改标题".into();
    assert!(stale.save(&change).unwrap_err().contains("重复规则已变更"));
    assert_eq!(fs::read(f.0.join("tasks-v1.json")).unwrap(), before_task);
    assert_eq!(fs::read(f.0.join(FILE_NAME)).unwrap(), before_time);
    assert_eq!(store.read().unwrap(), before_series);
}
#[test]
fn exact_sidecar_compare_after_temp_write_preserves_concurrent_newer_version() {
    let f = Fixture::new();
    let mut s = TimeStore::open(&f.0).unwrap();
    s.save(&Times::empty()).unwrap();
    let mut next = Times::empty();
    next.tasks
        .insert(task(1, Date::MIN).id, draft().timing.unwrap());
    let future = b"{\"version\":99,\"keep\":\"future\"}\n";
    assert!(s
        .save_with(&next, || {
            fs::write(f.0.join(FILE_NAME), future).map_err(|e| e.to_string())
        })
        .is_err());
    assert_eq!(fs::read(f.0.join(FILE_NAME)).unwrap(), future);
    assert!(s.times().tasks.is_empty());
}
