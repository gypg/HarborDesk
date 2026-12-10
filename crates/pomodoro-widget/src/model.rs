//! Deterministic port of 01's `core/pomodoro/pomodoro_timer.h`.

use serde::{Deserialize, Serialize};

pub const DEFAULT_FOCUS_MINUTES: u32 = 25;
pub const DEFAULT_SHORT_BREAK_MINUTES: u32 = 5;
pub const DEFAULT_LONG_BREAK_MINUTES: u32 = 15;
pub const DEFAULT_ROUNDS: u32 = 4;
pub const MIN_REMAINDER_MS: i64 = 1_000;
pub const MAX_COMPLETED_FOCUS: u32 = 10_000_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Focus,
    ShortBreak,
    LongBreak,
}

impl Phase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Focus => "focus",
            Self::ShortBreak => "short_break",
            Self::LongBreak => "long_break",
        }
    }

    const fn minutes(self, settings: &Settings) -> u32 {
        match self {
            Self::Focus => settings.focus_minutes,
            Self::ShortBreak => settings.short_break_minutes,
            Self::LongBreak => settings.long_break_minutes,
        }
    }

    pub const fn next_name(self) -> &'static str {
        match self {
            Self::Focus => "休息",
            Self::ShortBreak | Self::LongBreak => "专注",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Idle,
    Running,
    Paused,
}

impl Status {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Paused => "paused",
        }
    }
}

/// User preferences. The ranges and defaults match the Lume source timer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub focus_minutes: u32,
    pub short_break_minutes: u32,
    pub long_break_minutes: u32,
    pub rounds: u32,
    pub auto_start: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            focus_minutes: DEFAULT_FOCUS_MINUTES,
            short_break_minutes: DEFAULT_SHORT_BREAK_MINUTES,
            long_break_minutes: DEFAULT_LONG_BREAK_MINUTES,
            rounds: DEFAULT_ROUNDS,
            auto_start: true,
        }
    }
}

impl Settings {
    pub fn validate(self) -> Result<Self, String> {
        if !(1..=120).contains(&self.focus_minutes)
            || !(1..=60).contains(&self.short_break_minutes)
            || !(1..=60).contains(&self.long_break_minutes)
            || !(2..=8).contains(&self.rounds)
        {
            return Err("番茄钟设置超出允许范围".into());
        }
        Ok(self)
    }

    pub const fn length_ms(self, phase: Phase) -> i64 {
        phase.minutes(&self) as i64 * 60_000
    }
}

/// The persisted session is deliberately data-only and rejects unknown fields.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub version: u32,
    pub settings: Settings,
    pub session: Session,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub phase: Phase,
    pub round: u32,
    pub completed_focus: u32,
    pub status: Status,
    pub remaining_ms: i64,
    pub due_unix_ms: Option<i64>,
}

impl Snapshot {
    pub const VERSION: u32 = 1;

    pub fn validate(&self) -> Result<(), String> {
        self.settings.validate()?;
        if self.version != Self::VERSION {
            return Err(format!("尚不支持番茄钟记录版本 {}", self.version));
        }
        let session = &self.session;
        if !(1..=self.settings.rounds).contains(&session.round)
            || session.completed_focus > MAX_COMPLETED_FOCUS
        {
            return Err("番茄钟轮次或完成计数无效".into());
        }
        match session.phase {
            Phase::Focus => {}
            // Reducing `rounds` mid-session clamps the live round just like
            // the source timer; its current short break remains valid.
            Phase::ShortBreak => {}
            Phase::LongBreak if session.round == self.settings.rounds => {}
            _ => return Err("番茄钟阶段与当前轮次不一致".into()),
        }
        let length = self.settings.length_ms(session.phase);
        match session.status {
            Status::Running => {
                let due = session.due_unix_ms.unwrap_or(-1);
                if session.due_unix_ms.is_none()
                    || !(0..=length).contains(&session.remaining_ms)
                    || !(0..=253_402_300_799_999).contains(&due)
                {
                    return Err("番茄钟运行记录缺少有效截止时间或剩余时间".into());
                }
            }
            Status::Paused => {
                if session.due_unix_ms.is_some()
                    || !(MIN_REMAINDER_MS..=length).contains(&session.remaining_ms)
                {
                    return Err("番茄钟暂停记录的剩余时间无效".into());
                }
            }
            Status::Idle => {
                if session.due_unix_ms.is_some() || session.remaining_ms != length {
                    return Err("番茄钟空闲记录与阶段时长不一致".into());
                }
            }
        }
        Ok(())
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        let settings = Settings::default();
        Self {
            version: Self::VERSION,
            settings,
            session: Session {
                phase: Phase::Focus,
                round: 1,
                completed_focus: 0,
                status: Status::Idle,
                remaining_ms: settings.length_ms(Phase::Focus),
                due_unix_ms: None,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Transition {
    pub finished: Phase,
    pub next: Phase,
    pub counted_focus: bool,
}

/// Pure timer driven by caller-supplied monotonic and UTC milliseconds.
///
/// A timer tick, resume, and restore can complete at most one stage. An
/// automatic next stage is based at the observation time, never at an
/// expired deadline, so long sleep cannot silently consume later rounds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Timer {
    settings: Settings,
    phase: Phase,
    round: u32,
    completed_focus: u32,
    status: Status,
    remaining_ms: i64,
    due_mono_ms: Option<i64>,
    last_mono_ms: i64,
}

impl Default for Timer {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

impl Timer {
    pub fn new(settings: Settings) -> Self {
        let settings = settings.validate().unwrap_or_default();
        Self {
            settings,
            phase: Phase::Focus,
            round: 1,
            completed_focus: 0,
            status: Status::Idle,
            remaining_ms: settings.length_ms(Phase::Focus),
            due_mono_ms: None,
            last_mono_ms: 0,
        }
    }

    pub fn restore(
        snapshot: &Snapshot,
        wall_now_ms: i64,
        monotonic_now_ms: i64,
    ) -> Result<(Self, Option<Transition>), String> {
        snapshot.validate()?;
        let session = &snapshot.session;
        let mut timer = Self {
            settings: snapshot.settings,
            phase: session.phase,
            round: session.round,
            completed_focus: session.completed_focus,
            status: session.status,
            remaining_ms: session.remaining_ms,
            due_mono_ms: None,
            last_mono_ms: monotonic_now_ms,
        };
        let transition = if session.status == Status::Running {
            let remaining = session
                .due_unix_ms
                .expect("validated running record has a deadline")
                .saturating_sub(wall_now_ms)
                .clamp(0, session.remaining_ms);
            timer.remaining_ms = remaining;
            if remaining == 0 {
                Some(timer.finish(monotonic_now_ms, true))
            } else {
                timer.due_mono_ms = Some(monotonic_now_ms.saturating_add(remaining));
                None
            }
        } else {
            None
        };
        Ok((timer, transition))
    }

    pub const fn settings(&self) -> Settings {
        self.settings
    }

    pub const fn phase(&self) -> Phase {
        self.phase
    }

    pub const fn round(&self) -> u32 {
        self.round
    }

    pub const fn completed_focus(&self) -> u32 {
        self.completed_focus
    }

    pub const fn status(&self) -> Status {
        self.status
    }

    pub fn remaining_ms(&mut self, monotonic_now_ms: i64) -> i64 {
        match self.due_mono_ms {
            Some(due) => due
                .saturating_sub(self.monotonic_now(monotonic_now_ms))
                .max(0),
            None => self.remaining_ms.max(0),
        }
    }

    pub fn progress(&mut self, monotonic_now_ms: i64) -> f64 {
        let length = self.settings.length_ms(self.phase);
        (1.0 - self.remaining_ms(monotonic_now_ms) as f64 / length as f64).clamp(0.0, 1.0)
    }

    pub fn start_pause(&mut self, monotonic_now_ms: i64) {
        let now = self.monotonic_now(monotonic_now_ms);
        match self.status {
            Status::Running => {
                self.remaining_ms = self.due_mono_ms.unwrap_or(now).saturating_sub(now).max(0);
                self.due_mono_ms = None;
                self.status = Status::Paused;
            }
            Status::Idle | Status::Paused => {
                self.status = Status::Running;
                self.due_mono_ms = Some(now.saturating_add(self.remaining_ms));
            }
        }
    }

    /// Apply validated preferences and retain the elapsed portion of this phase.
    pub fn configure(&mut self, next: Settings, monotonic_now_ms: i64) -> Result<(), String> {
        let next = next.validate()?;
        let now = self.monotonic_now(monotonic_now_ms);
        let old_remaining = self.remaining_ms(monotonic_now_ms);
        let elapsed = self
            .settings
            .length_ms(self.phase)
            .saturating_sub(old_remaining);
        self.settings = next;
        self.round = self.round.min(next.rounds);
        self.remaining_ms = next
            .length_ms(self.phase)
            .saturating_sub(elapsed)
            .max(MIN_REMAINDER_MS);
        if self.status == Status::Running {
            self.due_mono_ms = Some(now.saturating_add(self.remaining_ms));
        }
        Ok(())
    }

    pub fn reset_current(&mut self, monotonic_now_ms: i64) {
        self.monotonic_now(monotonic_now_ms);
        self.status = Status::Idle;
        self.due_mono_ms = None;
        self.remaining_ms = self.settings.length_ms(self.phase);
    }

    pub fn reset_all(&mut self, monotonic_now_ms: i64) {
        self.monotonic_now(monotonic_now_ms);
        self.phase = Phase::Focus;
        self.round = 1;
        self.completed_focus = 0;
        self.reset_current(monotonic_now_ms);
    }

    /// Settle a natural expiry once; subsequent calls at the same instant see
    /// the new phase's fresh full duration, even when `now` is far in the past.
    pub fn advance(&mut self, monotonic_now_ms: i64) -> Option<Transition> {
        let now = self.monotonic_now(monotonic_now_ms);
        if self.status != Status::Running || self.due_mono_ms.is_none_or(|due| now < due) {
            return None;
        }
        Some(self.finish(now, true))
    }

    /// Skip this stage without counting a focused session; an already-due
    /// natural transition consumes this action instead of skipping two stages.
    pub fn skip(&mut self, monotonic_now_ms: i64) -> Transition {
        if let Some(transition) = self.advance(monotonic_now_ms) {
            return transition;
        }
        let now = self.monotonic_now(monotonic_now_ms);
        self.finish(now, false)
    }

    pub fn snapshot(&mut self, wall_now_ms: i64, monotonic_now_ms: i64) -> Snapshot {
        let now = self.monotonic_now(monotonic_now_ms);
        let remaining = self.remaining_ms(now);
        let due = if self.status == Status::Running {
            Some(wall_now_ms.saturating_add(remaining))
        } else {
            None
        };
        Snapshot {
            version: Snapshot::VERSION,
            settings: self.settings,
            session: Session {
                phase: self.phase,
                round: self.round,
                completed_focus: self.completed_focus,
                status: self.status,
                remaining_ms: remaining,
                due_unix_ms: due,
            },
        }
    }

    fn finish(&mut self, now: i64, counted_focus: bool) -> Transition {
        let finished = self.phase;
        let counted_focus = counted_focus && finished == Phase::Focus;
        match finished {
            Phase::Focus => {
                if counted_focus {
                    self.completed_focus = self.completed_focus.saturating_add(1);
                }
                self.phase = if self.round >= self.settings.rounds {
                    Phase::LongBreak
                } else {
                    Phase::ShortBreak
                };
            }
            Phase::ShortBreak => {
                self.round = (self.round + 1).min(self.settings.rounds);
                self.phase = Phase::Focus;
            }
            Phase::LongBreak => {
                self.round = 1;
                self.phase = Phase::Focus;
            }
        }
        self.remaining_ms = self.settings.length_ms(self.phase);
        if self.settings.auto_start {
            self.status = Status::Running;
            self.due_mono_ms = Some(now.saturating_add(self.remaining_ms));
        } else {
            self.status = Status::Paused;
            self.due_mono_ms = None;
        }
        Transition {
            finished,
            next: self.phase,
            counted_focus,
        }
    }

    fn monotonic_now(&mut self, requested: i64) -> i64 {
        self.last_mono_ms = self.last_mono_ms.max(requested);
        self.last_mono_ms
    }
}

/// Run invariant tests using fixed synthetic clocks only.
pub fn self_check() -> Result<(), String> {
    let check = |ok: bool, label: &str| {
        if ok {
            Ok(())
        } else {
            Err(format!("番茄钟状态机自检失败：{label}"))
        }
    };

    let settings = Settings::default();
    let mut timer = Timer::new(settings);
    check(settings.focus_minutes == 25, "默认专注 25 分钟")?;
    check(settings.short_break_minutes == 5, "默认短休 5 分钟")?;
    check(settings.long_break_minutes == 15, "默认长休 15 分钟")?;
    check(timer.remaining_ms(0) == 1_500_000, "默认剩余时长")?;
    timer.start_pause(0);
    check(timer.advance(1_499_999).is_none(), "截止前未结束")?;
    let first = timer.advance(1_500_000);
    check(
        first
            == Some(Transition {
                finished: Phase::Focus,
                next: Phase::ShortBreak,
                counted_focus: true,
            }),
        "专注自然结束并计数",
    )?;
    check(timer.completed_focus() == 1, "专注完成计数")?;
    check(timer.phase() == Phase::ShortBreak, "进入短休")?;
    check(timer.remaining_ms(1_500_000) == 300_000, "短休完整起始时长")?;

    let mut timer = Timer::new(settings);
    let skip = timer.skip(20);
    check(
        skip.finished == Phase::Focus && !skip.counted_focus,
        "跳过专注不计完成",
    )?;
    check(
        timer.completed_focus() == 0 && timer.phase() == Phase::ShortBreak,
        "跳过阶段",
    )?;

    let mut timer = Timer::new(settings);
    timer.start_pause(1_000);
    timer.start_pause(11_000);
    check(timer.status() == Status::Paused, "暂停")?;
    check(timer.remaining_ms(99_000) == 1_490_000, "暂停期间余量冻结")?;
    timer.start_pause(100_000);
    check(timer.remaining_ms(100_000) == 1_490_000, "恢复精确剩余时间")?;

    // A system-wall-clock change cannot alter an active monotonic deadline.
    let mut timer = Timer::new(settings);
    timer.start_pause(0);
    let checkpoint = timer.snapshot(1_700_000_000_000, 50_000);
    let (mut restored, none) = Timer::restore(&checkpoint, 1_700_000_000_000, 8_000).unwrap();
    check(none.is_none(), "未到期恢复无阶段切换")?;
    check(
        restored.remaining_ms(8_000) == 1_450_000,
        "关闭恢复保留运行余量",
    )?;
    check(
        restored.remaining_ms(2_000) == 1_450_000,
        "单调时间向后跳时冻结观测基线",
    )?;
    check(
        restored.remaining_ms(58_000) == 1_400_000,
        "壁钟跳变不参与运行时计时",
    )?;
    let clock_rollback = 60 * 60_000;
    let (mut after_rollback, no_transition) =
        Timer::restore(&checkpoint, 1_700_000_000_000 - clock_rollback, 8_000)?;
    check(no_transition.is_none(), "恢复遇到壁钟回拨不提前结束")?;
    check(
        after_rollback.remaining_ms(8_000) == checkpoint.session.remaining_ms,
        "壁钟回拨恢复不延长到期时间",
    )?;

    // Large sleep settles one phase and gives the next one a fresh full length.
    let mut timer = Timer::new(Settings {
        focus_minutes: 1,
        short_break_minutes: 1,
        long_break_minutes: 1,
        rounds: 2,
        auto_start: true,
    });
    timer.start_pause(0);
    let transition = timer.advance(90 * 60_000).ok_or("长睡眠没有结算到期阶段")?;
    check(
        transition.finished == Phase::Focus,
        "长睡眠只结算原专注阶段",
    )?;
    check(timer.phase() == Phase::ShortBreak, "长睡眠不快进多个阶段")?;
    check(
        timer.remaining_ms(90 * 60_000) == 60_000,
        "长睡眠后新阶段从完整时长启动",
    )?;
    check(
        timer.advance(90 * 60_000).is_none(),
        "同一时刻只结算一个阶段",
    )?;

    let mut no_auto = Timer::new(Settings {
        auto_start: false,
        ..settings
    });
    no_auto.start_pause(0);
    check(
        no_auto.advance(1_500_000).is_some(),
        "自动开始关闭时依然完成阶段",
    )?;
    check(no_auto.status() == Status::Paused, "下一阶段暂停等待用户")?;
    check(no_auto.completed_focus() == 1, "自动开始关闭仍记录真实完成")?;

    let mut rounds = Timer::new(Settings {
        focus_minutes: 1,
        short_break_minutes: 1,
        long_break_minutes: 1,
        rounds: 2,
        auto_start: false,
    });
    rounds.start_pause(0);
    rounds.advance(60_000).unwrap();
    check(
        rounds.phase() == Phase::ShortBreak && rounds.round() == 1,
        "第 1 轮进入短休",
    )?;
    rounds.start_pause(60_000);
    rounds.advance(120_000).unwrap();
    check(
        rounds.phase() == Phase::Focus && rounds.round() == 2,
        "短休后进入第 2 轮",
    )?;
    rounds.start_pause(120_000);
    rounds.advance(180_000).unwrap();
    check(rounds.phase() == Phase::LongBreak, "最后一轮进入长休")?;
    check(rounds.completed_focus() == 2, "只统计自然结束的专注")?;
    rounds.start_pause(180_000);
    rounds.advance(240_000).unwrap();
    check(
        rounds.phase() == Phase::Focus && rounds.round() == 1,
        "长休后新周期",
    )?;

    let mut reset = Timer::new(settings);
    reset.start_pause(0);
    reset.advance(1_500_000).unwrap();
    reset.reset_current(1_500_001);
    check(
        reset.phase() == Phase::ShortBreak && reset.status() == Status::Idle,
        "重置当前阶段",
    )?;
    check(reset.completed_focus() == 1, "重置当前不清完成数")?;
    reset.reset_all(1_500_002);
    check(
        reset.phase() == Phase::Focus && reset.round() == 1 && reset.completed_focus() == 0,
        "重置全部",
    )?;

    let mut due = Timer::new(Settings {
        focus_minutes: 1,
        short_break_minutes: 1,
        long_break_minutes: 1,
        ..settings
    });
    due.start_pause(0);
    let running = due.snapshot(100_000, 0);
    let (mut overdue, transition) = Timer::restore(&running, 200_000, 50).unwrap();
    check(transition.is_some(), "重启时结算一项已到期阶段")?;
    check(
        overdue.phase() == Phase::ShortBreak,
        "恢复到期仅进入一个后继阶段",
    )?;
    check(
        overdue.remaining_ms(50) == 60_000,
        "恢复后继阶段从完整时长启动",
    )?;

    let mut jumped = Timer::new(settings);
    jumped.start_pause(500);
    check(jumped.advance(400).is_none(), "倒退单调样本不提前结束")?;
    check(
        jumped.remaining_ms(400) == 1_500_000,
        "倒退单调样本不延长计时",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_defaults_and_supported_ranges() {
        assert_eq!(
            Settings::default(),
            Settings {
                focus_minutes: 25,
                short_break_minutes: 5,
                long_break_minutes: 15,
                rounds: 4,
                auto_start: true,
            }
        );
        for settings in [
            Settings {
                focus_minutes: 0,
                ..Settings::default()
            },
            Settings {
                focus_minutes: 121,
                ..Settings::default()
            },
            Settings {
                short_break_minutes: 61,
                ..Settings::default()
            },
            Settings {
                long_break_minutes: 0,
                ..Settings::default()
            },
            Settings {
                rounds: 1,
                ..Settings::default()
            },
            Settings {
                rounds: 9,
                ..Settings::default()
            },
        ] {
            assert!(settings.validate().is_err());
        }
    }

    #[test]
    fn due_long_sleep_does_not_consume_more_than_one_phase() {
        let mut timer = Timer::new(Settings {
            focus_minutes: 1,
            short_break_minutes: 1,
            long_break_minutes: 1,
            rounds: 2,
            auto_start: true,
        });
        timer.start_pause(0);
        assert_eq!(
            timer.advance(8 * 60 * 60_000).unwrap().finished,
            Phase::Focus
        );
        assert_eq!(timer.phase(), Phase::ShortBreak);
        assert_eq!(timer.remaining_ms(8 * 60 * 60_000), 60_000);
        assert!(timer.advance(8 * 60 * 60_000).is_none());
    }

    #[test]
    fn wall_clock_jump_during_run_does_not_change_monotonic_countdown() {
        let mut timer = Timer::new(Settings::default());
        timer.start_pause(0);
        let record = timer.snapshot(1_700_000_000_000, 40_000);
        let (mut restored, _) = Timer::restore(&record, 1_700_000_000_000, 5_000).unwrap();
        assert_eq!(restored.remaining_ms(55_000), 1_410_000);
        assert_eq!(restored.remaining_ms(1_000), 1_410_000);
        assert_eq!(restored.advance(55_000), None);
    }

    #[test]
    fn restore_of_expired_record_settles_one_phase_only() {
        let mut timer = Timer::new(Settings {
            focus_minutes: 1,
            short_break_minutes: 1,
            long_break_minutes: 1,
            ..Settings::default()
        });
        timer.start_pause(0);
        let record = timer.snapshot(10_000, 0);
        let (mut restored, event) = Timer::restore(&record, 5 * 60_000, 100).unwrap();
        assert!(event.is_some());
        assert_eq!(restored.phase(), Phase::ShortBreak);
        assert_eq!(restored.remaining_ms(100), 60_000);
    }

    #[test]
    fn skipped_focus_is_not_counted_and_final_round_uses_long_break() {
        let mut timer = Timer::new(Settings {
            focus_minutes: 1,
            short_break_minutes: 1,
            long_break_minutes: 1,
            rounds: 2,
            auto_start: false,
        });
        assert!(!timer.skip(0).counted_focus);
        assert_eq!(timer.completed_focus(), 0);
        timer.start_pause(0);
        timer.advance(60_000).unwrap();
        assert_eq!((timer.phase(), timer.round()), (Phase::Focus, 2));
        timer.start_pause(60_000);
        timer.advance(120_000).unwrap();
        assert_eq!(timer.phase(), Phase::LongBreak);
    }

    #[test]
    fn same_time_skip_cannot_settle_two_stages() {
        let mut timer = Timer::new(Settings {
            focus_minutes: 1,
            short_break_minutes: 1,
            ..Settings::default()
        });
        timer.start_pause(0);
        timer.advance(60_000);
        let transition = timer.skip(60_000);
        assert_eq!(transition.finished, Phase::ShortBreak);
        assert_eq!(timer.phase(), Phase::Focus);
        assert_eq!(timer.completed_focus(), 1);
    }

    #[test]
    fn snapshot_round_trip_preserves_running_and_paused_sessions() {
        let mut timer = Timer::new(Settings::default());
        timer.start_pause(200);
        let running = timer.snapshot(1_000_000, 20_200);
        let (mut restored, _) = Timer::restore(&running, 1_010_000, 10).unwrap();
        assert_eq!(restored.remaining_ms(10), 1_470_000);
        assert_eq!(restored.status(), Status::Running);
        let mut paused = restored;
        paused.start_pause(10);
        let record = paused.snapshot(1_010_000, 20_010);
        let (mut round_trip, _) = Timer::restore(&record, 1_900_000, 80).unwrap();
        assert_eq!(round_trip.status(), Status::Paused);
        assert_eq!(round_trip.remaining_ms(80), record.session.remaining_ms);
    }
}
