use super::{MediaTimeline, Roster, SeekDrag};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pending {
    sent: Instant,
    accepted: bool,
    baseline: i64,
    origin: f64,
    goal: f64,
    projected_at: Instant,
    advanced: f64,
}

impl MediaTimeline {
    fn elapsed(&self, playing: bool, start: Instant, now: Instant) -> f64 {
        if playing {
            now.saturating_duration_since(start).as_secs_f64() * self.rate
        } else {
            0.0
        }
    }

    pub(super) fn position_at(&self, playing: bool, now: Instant) -> f64 {
        let value = match self.pending {
            Some(hold) if now.saturating_duration_since(hold.sent) < LIMIT => {
                hold.goal + hold.advanced + self.elapsed(playing, hold.projected_at, now)
            }
            _ => self.position_secs + self.elapsed(playing, self.captured_at, now),
        };
        value.clamp(0.0, self.duration_secs.max(0.0))
    }
}

impl Pending {
    fn confirmed(&self, clock: MediaTimeline) -> bool {
        if !self.accepted || (self.baseline > 0 && clock.reported_at <= self.baseline) {
            return false;
        }
        let actual = clock.position_secs;
        let expected = (self.goal + self.advanced).min(clock.duration_secs);
        let natural = (self.origin + self.advanced).min(clock.duration_secs);
        let distance = self.goal - self.origin;
        let moved = (actual - natural) * distance.signum();
        (self.goal - 1.25..=expected + 1.25).contains(&actual)
            && (distance.abs() < 0.2 || moved >= (distance.abs() * 0.5).min(1.0))
    }
}

impl Roster {
    fn clock_mut(&mut self) -> Option<&mut MediaTimeline> {
        self.tracks.get_mut(self.active?)?.timeline.as_mut()
    }

    pub(super) fn begin_seek(&mut self, drag: SeekDrag, sent: Instant) -> bool {
        let Some(track) = self.current() else {
            return false;
        };
        let (target, playing) = (track.target, track.playing);
        let Some(clock) = self.clock_mut() else {
            return false;
        };
        let Some(goal) = drag.relative_seconds(target, clock.seek) else {
            return false;
        };
        clock.pending = Some(Pending {
            sent,
            accepted: false,
            baseline: clock.reported_at,
            origin: clock.position_secs + clock.elapsed(playing, clock.captured_at, sent),
            goal,
            projected_at: sent,
            advanced: 0.0,
        });
        true
    }

    pub(super) fn cancel_seek(&mut self) {
        if let Some(clock) = self.clock_mut() {
            clock.pending = None;
        }
    }

    pub(super) fn pending_since(&self) -> Option<Instant> {
        Some(self.current()?.timeline?.pending?.sent)
    }

    pub(super) fn reconcile_seek(
        &mut self,
        published: &Self,
        receipt: Option<(Instant, bool)>,
        now: Instant,
    ) {
        let Some(previous) = published.current() else {
            return;
        };
        if self.current().map(|track| track.target) != Some(previous.target) {
            return;
        }
        let (Some(old), Some(clock)) = (previous.timeline, self.clock_mut()) else {
            return;
        };
        if old.seek.is_none() || old.seek != clock.seek {
            return;
        }
        let Some(mut hold) = old.pending else {
            if clock.reported_at > 0
                && clock.reported_at < old.reported_at
                && now.saturating_duration_since(old.captured_at) < LIMIT
            {
                *clock = old;
            }
            return;
        };
        if now.saturating_duration_since(hold.sent) >= LIMIT {
            return;
        }
        if let Some((_, accepted)) = receipt.filter(|(sent, _)| *sent == hold.sent) {
            if !accepted {
                return;
            }
            hold.accepted = true;
        }
        hold.advanced += old.elapsed(previous.playing, hold.projected_at, now);
        hold.projected_at = now;
        if !hold.confirmed(*clock) {
            clock.pending = Some(hold);
        }
    }
}
