use std::time::{Duration, Instant};

const SECOND: i64 = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeekRange {
    start: i64,
    duration: i64,
    first: i64,
    last: i64,
}

impl SeekRange {
    pub fn from_ticks(start: i64, end: i64, minimum: i64, maximum: i64) -> Option<Self> {
        let duration = end.checked_sub(start)?;
        let first = minimum.max(start);
        let last = maximum.min(end);
        if !(SECOND..=86400 * SECOND).contains(&duration) || last <= first {
            return None;
        }
        Some(Self {
            start,
            duration,
            first,
            last,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SeekDrag {
    pub(crate) target: u64,
    range: SeekRange,
    left: f32,
    width: f32,
    ticks: i64,
    began: Instant,
}

impl SeekDrag {
    pub fn begin(
        target: u64,
        range: SeekRange,
        left: f32,
        width: f32,
        pointer: f32,
    ) -> Option<Self> {
        if target == 0
            || !left.is_finite()
            || !width.is_finite()
            || width <= 0.0
            || !pointer.is_finite()
        {
            return None;
        }
        let mut drag = Self {
            target,
            range,
            left,
            width,
            ticks: range.first,
            began: Instant::now(),
        };
        drag.update(pointer);
        Some(drag)
    }

    pub fn update(&mut self, pointer: f32) {
        let fraction = (f64::from(pointer) - f64::from(self.left)) / f64::from(self.width);
        let offset = (fraction.clamp(0.0, 1.0) * self.range.duration as f64).round() as i64;
        self.ticks = (self.range.start + offset).clamp(self.range.first, self.range.last);
    }

    pub(crate) fn relative_seconds(&self, target: u64, range: Option<SeekRange>) -> Option<f64> {
        Some((self.position(target, range)? - self.range.start) as f64 / SECOND as f64)
    }

    pub(crate) fn position(&self, target: u64, range: Option<SeekRange>) -> Option<i64> {
        (target == self.target
            && range == Some(self.range)
            && self.began.elapsed() < Duration::from_secs(30))
        .then_some(self.ticks)
    }

    pub fn preview(&self, target: u64, range: Option<SeekRange>) -> Option<(f32, String)> {
        let relative = self.position(target, range)? - self.range.start;
        let time = |ticks: i64| format!("{}:{:02}", ticks / SECOND / 60, ticks / SECOND % 60);
        Some((
            relative as f32 / self.range.duration as f32,
            format!("{} / {}", time(relative), time(self.range.duration)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selecting_a_whole_second_does_not_round_to_the_previous_label() {
        let range = SeekRange::from_ticks(0, 120 * SECOND, 0, 120 * SECOND).unwrap();
        let drag = SeekDrag::begin(1, range, 0.0, 120.0, 85.0).unwrap();
        assert_eq!(drag.preview(1, Some(range)).unwrap().1, "1:25 / 2:00");
    }

    #[test]
    fn preview_clamps_to_advertised_interval_and_uses_absolute_ticks() {
        let range =
            SeekRange::from_ticks(20 * SECOND, 140 * SECOND, 30 * SECOND, 133 * SECOND).unwrap();
        let mut drag = SeekDrag::begin(5, range, 100.0, 80.0, 140.0).unwrap();
        assert_eq!(drag.position(5, Some(range)), Some(80 * SECOND));
        assert_eq!(
            drag.preview(5, Some(range)),
            Some((0.5, "1:00 / 2:00".into()))
        );
        drag.update(-42.0);
        assert_eq!(drag.position(5, Some(range)), Some(30 * SECOND));
        drag.update(320.0);
        assert_eq!(drag.position(5, Some(range)), Some(133 * SECOND));
    }

    #[test]
    fn stale_sources_play_states_live_ranges_and_expired_gestures_are_read_only() {
        assert!(SeekRange::from_ticks(0, 0, 0, 0).is_none());
        assert!(SeekRange::from_ticks(0, SECOND * 45, 0, 0).is_none());
        assert!(SeekRange::from_ticks(0, i64::MAX, 0, i64::MAX).is_none());
        let range = SeekRange::from_ticks(0, 80 * SECOND, 0, 80 * SECOND).unwrap();
        assert!(SeekDrag::begin(1, range, 0.0, 0.0, 0.0).is_none());
        let mut drag = SeekDrag::begin(1, range, 2.0, 120.0, 50.0).unwrap();
        assert!(drag.position(2, Some(range)).is_none());
        assert!(drag.position(1, None).is_none());
        assert!(drag
            .position(
                1,
                Some(SeekRange {
                    first: SECOND,
                    ..range
                })
            )
            .is_none());
        drag.began -= Duration::from_secs(31);
        assert!(drag.position(1, Some(range)).is_none());
    }
}
