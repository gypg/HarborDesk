//! Direct timing subset of GlassBoard `ClockRules.cs`.
//!
//! Scope:
//! - `Remaining(o, utc)` -> [`TimerState::remaining_ms`]
//! - `Start(o, seconds, utc)` -> [`TimerState::start`]
//! - `Pause(o, utc)` -> [`TimerState::pause`]
//! - `Resume(o, utc)` -> [`TimerState::resume`]
//! - `Cancel(o)` -> [`TimerState::cancel`]
//! - `Check(o, local, utc)` timer branch -> [`TimerState::poll`]
//! - `Display(o, utc)` timer branch -> [`TimerState::display`]
//!
//! Excluded: `Next`, `ClockAlarm`, daily alarms, `WidgetOptions`, and UI
//! persistence. Time is integer Unix milliseconds instead of `DateTime`; this
//! preserves the original boundary rule (`due <= now`) without floating drift.

use crate::format::format_duration_ms;

pub const MIN_SECONDS: f64 = 1.0;
pub const MAX_SECONDS: f64 = 86_400.0;
pub const FALLBACK_SECONDS: f64 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Running,
    Paused,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimerState {
    due_unix_ms: Option<i64>,
    paused_ms: i64,
}

/// A running timer has one UTC deadline; a paused one has only a frozen duration.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SavedTimer {
    Idle {},
    Running { due_unix_ms: i64 },
    Paused { remaining_ms: i64 },
}

impl TimerState {
    pub(crate) fn saved(&self) -> SavedTimer {
        match self.due_unix_ms {
            Some(due_unix_ms) => SavedTimer::Running { due_unix_ms },
            None if self.paused_ms > 0 => SavedTimer::Paused {
                remaining_ms: self.paused_ms,
            },
            None => SavedTimer::Idle {},
        }
    }

    pub(crate) fn restore(s: &SavedTimer) -> Result<Self, String> {
        match *s {
            SavedTimer::Idle {} => Ok(Self::new()),
            SavedTimer::Running {
                due_unix_ms: due @ 0..=253_402_300_799_999,
            } => Ok(Self {
                due_unix_ms: Some(due),
                paused_ms: 0,
            }),
            SavedTimer::Paused {
                remaining_ms: ms @ 1..=86_400_000,
            } => Ok(Self {
                due_unix_ms: None,
                paused_ms: ms,
            }),
            _ => Err("截止时间或暂停时长超出范围".into()),
        }
    }
}

impl TimerState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mirrors `LayoutRules.Clamp(seconds, 1.0, 86400.0, 300.0)`.
    pub fn clamp_seconds(seconds: f64) -> f64 {
        if seconds.is_finite() {
            seconds.clamp(MIN_SECONDS, MAX_SECONDS)
        } else {
            FALLBACK_SECONDS
        }
    }

    /// Starts or replaces the countdown. Returns the clamped duration actually used.
    pub fn start(&mut self, seconds: f64, now_unix_ms: i64) -> f64 {
        let clamped = Self::clamp_seconds(seconds);
        let duration_ms = (clamped * 1000.0).round() as i64;
        self.paused_ms = 0;
        self.due_unix_ms = Some(now_unix_ms.saturating_add(duration_ms));
        clamped
    }

    /// Mirrors `Remaining`: due time while running, frozen remainder while paused.
    pub fn remaining_ms(&self, now_unix_ms: i64) -> i64 {
        match self.due_unix_ms {
            Some(due) => due.saturating_sub(now_unix_ms).max(0),
            None => self.paused_ms.max(0),
        }
    }

    pub fn phase(&self) -> Phase {
        if self.due_unix_ms.is_some() {
            Phase::Running
        } else if self.paused_ms > 0 {
            Phase::Paused
        } else {
            Phase::Idle
        }
    }

    pub fn pause(&mut self, now_unix_ms: i64) {
        self.paused_ms = self.remaining_ms(now_unix_ms);
        self.due_unix_ms = None;
    }

    /// Mirrors `Resume`: re-enters `Start` with the frozen remainder, including
    /// its 1-second minimum. Returns true when a paused timer was resumed.
    pub fn resume(&mut self, now_unix_ms: i64) -> bool {
        if self.paused_ms > 0 {
            let seconds = self.paused_ms as f64 / 1000.0;
            self.start(seconds, now_unix_ms);
            true
        } else {
            false
        }
    }

    pub fn cancel(&mut self) {
        self.paused_ms = 0;
        self.due_unix_ms = None;
    }

    /// Starts a paused timer without the `Resume` minimum-duration rewrite.
    /// Used by the window's "继续" action so sub-second pauses do not jump up.
    pub fn unpause(&mut self, now_unix_ms: i64) -> bool {
        if self.due_unix_ms.is_none() && self.paused_ms > 0 {
            self.due_unix_ms = Some(now_unix_ms.saturating_add(self.paused_ms));
            self.paused_ms = 0;
            true
        } else {
            false
        }
    }

    /// Timer branch of `Check`: due time is inclusive. Returns true exactly once
    /// when the deadline is reached, and clears the timer like `Cancel`.
    pub fn poll(&mut self, now_unix_ms: i64) -> bool {
        if let Some(due) = self.due_unix_ms {
            if due <= now_unix_ms {
                self.cancel();
                return true;
            }
        }
        false
    }

    /// Timer branch of `Display`. Returns an empty string when idle.
    pub fn display(&self, now_unix_ms: i64) -> String {
        let remaining = self.remaining_ms(now_unix_ms);
        match self.phase() {
            Phase::Running if remaining > 0 => {
                format!("倒计时 {}", format_duration_ms(remaining))
            }
            Phase::Paused if remaining > 0 => {
                format!("已暂停 {}", format_duration_ms(remaining))
            }
            _ => String::new(),
        }
    }
}

/// Synthetic UTC used by `self_check`; no local timezone or system clock.
pub(crate) fn utc_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> i64 {
    let days = days_from_civil(year, month, day);
    days * 86_400_000 + hour as i64 * 3_600_000 + minute as i64 * 60_000 + second as i64 * 1000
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

pub fn self_check() -> Result<(), String> {
    let t0 = utc_ms(2026, 12, 9, 0, 0, 0);

    let mut timer = TimerState::new();
    check(timer.phase() == Phase::Idle, "初始应为空闲")?;
    check(timer.start(0.0, t0) == 1.0, "0 秒应钳到 1 秒")?;
    check(timer.remaining_ms(t0) == 1000, "1 秒起始余量")?;
    check(!timer.poll(t0 + 999), "到期前 1 ms 不应结束")?;
    check(timer.remaining_ms(t0 + 999) == 1, "到期前余量")?;
    check(timer.poll(t0 + 1000), "到期时刻应结束")?;
    check(timer.phase() == Phase::Idle, "结束后应清空")?;

    let mut timer = TimerState::new();
    check(timer.start(f64::NAN, t0) == 300.0, "NaN 应回退 300 秒")?;
    check(timer.start(f64::INFINITY, t0) == 300.0, "无穷应回退 300 秒")?;
    check(timer.start(90_000.0, t0) == 86_400.0, "上限应钳到 86400 秒")?;

    let mut timer = TimerState::new();
    timer.start(10.0, t0);
    timer.pause(t0 + 2500);
    check(timer.phase() == Phase::Paused, "暂停后应处于暂停态")?;
    check(timer.remaining_ms(t0 + 2500) == 7500, "暂停余量")?;
    check(
        timer.remaining_ms(t0 + 999_999) == 7500,
        "暂停余量不应随时间减少",
    )?;
    check(timer.resume(t0 + 100_000), "暂停态应可恢复")?;
    check(timer.phase() == Phase::Running, "恢复后应处于运行态")?;
    check(timer.remaining_ms(t0 + 100_000) == 7500, "恢复后余量保持")?;
    check(timer.remaining_ms(t0 + 107_499) == 1, "恢复后的到期前 1 ms")?;
    check(!timer.poll(t0 + 107_499), "恢复后到期前不应结束")?;
    check(timer.poll(t0 + 107_500), "恢复后的到期时刻应结束")?;

    let mut timer = TimerState::new();
    timer.start(2.0, t0);
    timer.pause(t0 + 1600);
    check(timer.remaining_ms(t0) == 400, "亚秒暂停余量")?;
    check(timer.resume(t0 + 5000), "亚秒暂停应可恢复")?;
    check(
        timer.remaining_ms(t0 + 5000) == 1000,
        "恢复沿用 Start 的 1 秒下限",
    )?;

    timer.cancel();
    check(timer.phase() == Phase::Idle, "取消后应空闲")?;
    check(timer.remaining_ms(t0) == 0, "取消后余量为零")?;

    let mut timer = TimerState::new();
    timer.start(1.0, t0);
    timer.pause(t0 + 600);
    check(timer.unpause(t0 + 5000), "亚秒暂停应可继续")?;
    check(timer.remaining_ms(t0 + 5000) == 400, "继续后保持精确余量")?;
    check(timer.poll(t0 + 5400), "继续后的精确到期")?;

    let mut timer = TimerState::new();
    timer.start(3661.0, t0);
    check(timer.display(t0) == "倒计时 01:01:01", "运行态显示文本")?;
    timer.pause(t0 + 1000);
    check(
        timer.display(t0 + 1000) == "已暂停 01:01:00",
        "暂停态显示文本",
    )?;
    Ok(())
}

fn check(ok: bool, what: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("计时自检失败：{what}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_epoch_is_known() {
        assert_eq!(utc_ms(1970, 1, 1, 0, 0, 0), 0);
        assert_eq!(utc_ms(2026, 12, 9, 0, 0, 0), 1_796_774_400_000);
    }
}
