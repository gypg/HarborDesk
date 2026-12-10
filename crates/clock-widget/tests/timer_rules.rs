use harbor_clock_widget::{format, self_check, Phase, TimerState};

fn utc_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32, ms: i64) -> i64 {
    days_from_civil(year, month, day) * 86_400_000
        + hour as i64 * 3_600_000
        + minute as i64 * 60_000
        + second as i64 * 1000
        + ms
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as i64;
    let mp = (month as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era as i64 * 146_097 + doe - 719_468
}

#[test]
fn start_clamps_and_counts_down() {
    let t0 = utc_ms(2026, 12, 9, 8, 0, 0, 0);
    let mut timer = TimerState::new();

    assert_eq!(timer.start(0.0, t0), 1.0);
    assert_eq!(timer.remaining_ms(t0), 1000);
    assert_eq!(timer.phase(), Phase::Running);

    assert_eq!(timer.start(f64::NAN, t0), 300.0);
    assert_eq!(timer.remaining_ms(t0), 300_000);

    assert_eq!(timer.start(86_400.5, t0), 86_400.0);
    assert_eq!(timer.remaining_ms(t0), 86_400_000);
}

#[test]
fn deadline_is_inclusive_and_fires_once() {
    let t0 = utc_ms(2026, 1, 1, 0, 0, 0, 0);
    let mut timer = TimerState::new();
    timer.start(5.0, t0);

    assert!(!timer.poll(t0 + 4999));
    assert_eq!(timer.remaining_ms(t0 + 4999), 1);
    assert!(timer.poll(t0 + 5000));
    assert_eq!(timer.phase(), Phase::Idle);
    assert_eq!(timer.remaining_ms(t0 + 5000), 0);
    assert!(!timer.poll(t0 + 5001));
}

#[test]
fn pause_freezes_and_resume_rebases() {
    let t0 = utc_ms(2026, 12, 9, 23, 59, 0, 0);
    let mut timer = TimerState::new();
    timer.start(10.0, t0);

    timer.pause(t0 + 2500);
    assert_eq!(timer.phase(), Phase::Paused);
    assert_eq!(timer.remaining_ms(t0), 7500);
    assert_eq!(timer.remaining_ms(t0 + 60_000), 7500);

    assert!(timer.resume(t0 + 60_000));
    assert_eq!(timer.phase(), Phase::Running);
    assert_eq!(timer.remaining_ms(t0 + 60_000), 7500);
    assert!(!timer.poll(t0 + 67_499));
    assert!(timer.poll(t0 + 67_500));
}

#[test]
fn subsecond_pause_resumes_at_one_second_floor() {
    let t0 = utc_ms(2026, 2, 28, 12, 0, 0, 0);
    let mut timer = TimerState::new();
    timer.start(2.0, t0);
    timer.pause(t0 + 1600);

    assert_eq!(timer.remaining_ms(t0), 400);
    assert!(timer.resume(t0 + 10_000));
    assert_eq!(timer.remaining_ms(t0 + 10_000), 1000);
}

#[test]
fn unpause_keeps_the_exact_subsecond_remainder() {
    let t0 = utc_ms(2026, 2, 28, 12, 0, 0, 0);
    let mut timer = TimerState::new();
    timer.start(2.0, t0);
    timer.pause(t0 + 1600);

    assert!(timer.unpause(t0 + 10_000));
    assert_eq!(timer.phase(), Phase::Running);
    assert_eq!(timer.remaining_ms(t0 + 10_000), 400);
    assert!(timer.poll(t0 + 10_400));
}

#[test]
fn cancel_clears_every_phase() {
    let t0 = utc_ms(2026, 12, 9, 0, 0, 0, 0);
    let mut timer = TimerState::new();
    timer.start(10.0, t0);
    timer.cancel();
    assert_eq!(timer.phase(), Phase::Idle);
    assert_eq!(timer.remaining_ms(t0), 0);
    assert!(!timer.poll(t0 + 20_000));
}

#[test]
fn display_matches_source_timer_branch() {
    let t0 = utc_ms(2026, 12, 9, 0, 0, 0, 0);
    let mut timer = TimerState::new();
    timer.start(3661.0, t0);
    assert_eq!(timer.display(t0), "倒计时 01:01:01");
    timer.pause(t0 + 1000);
    assert_eq!(timer.display(t0 + 1000), "已暂停 01:01:00");
}

#[test]
fn formatters_use_fixed_inputs() {
    assert_eq!(format::format_duration_ms(7_199_200), "02:00:00");
    assert_eq!(format::format_date(2026, 12, 9), "2026年12月09日 星期三");
}

#[test]
fn public_self_check_is_headless() {
    self_check().expect("self_check must pass without a window");
}
