use super::{persistence, store_path, GlassWidgetStoreData};
use harbor_clock_widget::{rules::SavedTimer, TimerState};
use harbor_pomodoro_widget::{Phase, Snapshot, Status, Timer};
use serde_json::{json, Value};
use std::{path::Path, time::{SystemTime, UNIX_EPOCH}};

pub(crate) fn run(kind: &str, payload: &Value) -> Result<Value, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| "系统时间无效")?.as_millis() as i64;
    run_in(&store_path().ok_or("缺少组件目录")?, kind, payload, now)
}

fn run_in(path: &Path, kind: &str, payload: &Value, now: i64) -> Result<Value, String> {
    let operation = payload["operation"].as_str().ok_or("请选择计时操作")?;
    let mut result = Value::Null;
    persistence::update_in(path, |data| {
        result = match kind {
            "clock" => countdown(data, operation, payload, now)?,
            "pomodoro" => focus(data, operation, payload, now)?,
            _ => return Err("当前组件不支持计时".into()),
        };
        Ok(())
    })?;
    Ok(result)
}

fn countdown(data: &mut GlassWidgetStoreData, operation: &str, payload: &Value, now: i64) -> Result<Value, String> {
    let mut timer = data.clock_timer.as_ref().map(TimerState::restore).transpose()?.unwrap_or_default();
    let expired = timer.poll(now);
    match operation {
        "read" => {}
        "start" => {
            let seconds = payload["seconds"].as_u64().filter(|value| (1..=86400).contains(value)).ok_or("倒计时可设为 1 到 86400 秒")?;
            timer.start(seconds as f64, now);
            data.clock_total_ms = Some(seconds * 1000);
        }
        "pause" => timer.pause(now),
        "resume" => { timer.resume(now); }
        "cancel" => timer.cancel(),
        _ => return Err("未知倒计时操作".into()),
    }
    let saved = timer.saved();
    let (mode, due) = match saved {
        SavedTimer::Idle {} => ("idle", None),
        SavedTimer::Paused { .. } => ("paused", None),
        SavedTimer::Running { due_unix_ms } => ("running", Some(due_unix_ms)),
    };
    data.clock_timer = (mode != "idle").then_some(saved);
    if mode == "idle" { data.clock_total_ms = None; }
    Ok(json!({"status":mode,"dueMs":due,"totalMs":data.clock_total_ms,"remainingMs":timer.remaining_ms(now),"expired":expired && operation != "start"}))
}

fn focus(data: &mut GlassWidgetStoreData, operation: &str, payload: &Value, now: i64) -> Result<Value, String> {
    let previous = data.pomodoro_timer.clone().unwrap_or_else(|| {
        let mut initial = Snapshot::default();
        initial.settings.auto_start = false;
        initial.session.completed_focus = data.pomodoro_sessions;
        initial
    });
    let (mut timer, transition) = Timer::restore(&previous, now, 0)?;
    match operation {
        "read" => {}
        "toggle" => {
            if transition.is_none() { timer.start_pause(0); }
        }
        "reset" => timer.reset_current(0),
        "minutes" => {
            let mut settings = timer.settings();
            settings.focus_minutes = payload["minutes"].as_u64().and_then(|value| u32::try_from(value).ok()).ok_or("专注时长无效")?;
            timer.configure(settings, 0)?;
            timer.reset_current(0);
        }
        "phase" => {
            let mut next = timer.snapshot(now, 0);
            let phase = match payload["phase"].as_str() {
                Some("focus") => Phase::Focus,
                Some("short") => Phase::ShortBreak,
                Some("long") => Phase::LongBreak,
                _ => return Err("未知计时阶段".into()),
            };
            if phase == Phase::LongBreak { next.session.round = next.settings.rounds; }
            else if next.session.phase == Phase::LongBreak { next.session.round = 1; }
            next.session.phase = phase;
            next.session.status = Status::Idle;
            next.session.remaining_ms = next.settings.length_ms(phase);
            next.session.due_unix_ms = None;
            timer = Timer::restore(&next, now, 0)?.0;
        }
        _ => return Err("未知番茄钟操作".into()),
    }
    let next = timer.snapshot(now, 0);
    let phase = match timer.phase() {
        Phase::Focus => "focus",
        Phase::ShortBreak => "short",
        Phase::LongBreak => "long",
    };
    let result = json!({
        "phase":phase,"status":timer.status().as_str(),"sessions":timer.completed_focus(),
        "focusMinutes":timer.settings().focus_minutes,"totalMs":timer.settings().length_ms(timer.phase()),
        "remainingMs":next.session.remaining_ms,"dueMs":next.session.due_unix_ms,
        "expired":transition.is_some(),
    });
    if operation != "read" || transition.is_some() {
        data.pomodoro_sessions = timer.completed_focus();
        data.pomodoro_timer = Some(next);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use persistence::tests::isolated;

    #[test]
    fn slept_focus_settles_once_preserving_legacy_count_and_frozen_time() {
        isolated(|path| {
            std::fs::write(path, br#"{"pomodoroSessions":7}"#).unwrap();
            let run = |operation: &str, now| run_in(path, "pomodoro", &json!({"operation":operation,"minutes":5}), now).unwrap();
            assert_eq!(run("read", 1)["sessions"], 7);
            run("minutes", 1);
            assert_eq!(run("toggle", 1000)["dueMs"], 301000);
            let saved = std::fs::read(path).unwrap();
            assert_eq!(run("read", 6000)["remainingMs"], 295000);
            assert_eq!(std::fs::read(path).unwrap(), saved);
            assert_eq!(run("toggle", 10000)["remainingMs"], 291000);
            assert_eq!(run("read", 500000)["remainingMs"], 291000);
            run("toggle", 500000);
            let woke = run("read", 9_000_000);
            assert_eq!(woke["expired"], true);
            assert_eq!(woke["sessions"], 8);
            assert_eq!(woke["phase"], "short");
            let reopened = run("read", 20_000_000);
            assert_eq!(reopened["sessions"], 8);
            assert_eq!(reopened["expired"], false);
            assert_eq!(reopened["remainingMs"], 300000);
        });
    }

    #[test]
    fn seconds_countdown_pauses_resumes_and_expires_once() {
        isolated(|path| {
            let run = |operation: &str, now| run_in(path, "clock", &json!({"operation":operation,"seconds":3}), now).unwrap();
            assert_eq!(run("start", 1000)["dueMs"], 4000);
            assert_eq!(run("pause", 2100)["remainingMs"], 1900);
            assert_eq!(run("read", 55555)["status"], "paused");
            assert_eq!(run("read", 55555)["totalMs"], 3000);
            assert_eq!(run("resume", 60000)["dueMs"], 61900);
            assert_eq!(run("read", 60001)["totalMs"], 3000);
            assert_eq!(run("read", 61900)["expired"], true);
            assert!(run("read", 62000)["totalMs"].is_null());
            assert_eq!(run("read", 62000)["expired"], false);
            assert!(run_in(path,"clock",&json!({"operation":"start","seconds":0}),62000).is_err());
        });
    }
}
