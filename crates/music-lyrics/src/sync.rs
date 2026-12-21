//! Lyric playback clock interpolation, jitter guard, seek re-anchoring, and
//! stalled-timeline fallback.

pub const SEEK_DRIFT_THRESHOLD_MS: u64 = 1_500;
pub const STALL_DEAD_THRESHOLD_MS: u64 = 6_000;

#[derive(Clone, Debug, Default)]
pub struct DriftCalibrator {
    anchor_media_ms: Option<u64>,
    anchor_clock_ms: u64,
    last_raw_ms: Option<u64>,
    last_raw_change_ms: u64,
    display_ms: Option<u64>,
    paused_ms: Option<u64>,
    timeline_stalled: bool,
}

impl DriftCalibrator {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn is_timeline_stalled(&self) -> bool {
        self.timeline_stalled
    }

    pub fn on_paused(&mut self, raw_position_ms: Option<u64>) {
        if let Some(raw) = raw_position_ms {
            self.paused_ms = Some(raw);
            self.anchor_media_ms = Some(raw);
            self.display_ms = Some(raw);
            self.last_raw_ms = Some(raw);
        } else if let Some(disp) = self.display_ms {
            self.paused_ms = Some(disp);
        }
    }

    pub fn sample(&mut self, playing: bool, raw_position_ms: u64, now_ms: u64) -> u64 {
        if !playing {
            self.paused_ms = Some(raw_position_ms);
            self.anchor_media_ms = Some(raw_position_ms);
            self.anchor_clock_ms = now_ms;
            self.last_raw_ms = Some(raw_position_ms);
            self.last_raw_change_ms = now_ms;
            self.display_ms = Some(raw_position_ms);
            return raw_position_ms;
        }

        if self.paused_ms.take().is_some() || self.anchor_media_ms.is_none() {
            self.anchor_media_ms = Some(raw_position_ms);
            self.anchor_clock_ms = now_ms;
            self.last_raw_ms = Some(raw_position_ms);
            self.last_raw_change_ms = now_ms;
            self.display_ms = Some(raw_position_ms);
            self.timeline_stalled = false;
            return raw_position_ms;
        }

        let anchor_media = self.anchor_media_ms.unwrap_or(raw_position_ms);
        let stopwatch = anchor_media.saturating_add(now_ms.saturating_sub(self.anchor_clock_ms));
        let prev_raw = self.last_raw_ms;
        let raw_moved_backward = prev_raw.is_some_and(|prev| raw_position_ms < prev);
        let raw_moved_forward = prev_raw.is_none_or(|prev| raw_position_ms > prev);
        let raw_changed = raw_moved_backward || raw_moved_forward;

        if raw_changed {
            self.last_raw_ms = Some(raw_position_ms);
            self.last_raw_change_ms = now_ms;
            self.timeline_stalled = false;
        } else if now_ms.saturating_sub(self.last_raw_change_ms) >= STALL_DEAD_THRESHOLD_MS {
            self.timeline_stalled = true;
        }

        if raw_moved_backward {
            self.anchor_media_ms = Some(raw_position_ms);
            self.anchor_clock_ms = now_ms;
            self.display_ms = Some(raw_position_ms);
            return raw_position_ms;
        }

        let candidate = if self.timeline_stalled {
            stopwatch
        } else if raw_position_ms.abs_diff(stopwatch) >= SEEK_DRIFT_THRESHOLD_MS {
            self.anchor_media_ms = Some(raw_position_ms);
            self.anchor_clock_ms = now_ms;
            self.display_ms = Some(raw_position_ms);
            return raw_position_ms;
        } else if raw_moved_forward && raw_position_ms >= stopwatch {
            self.anchor_media_ms = Some(raw_position_ms);
            self.anchor_clock_ms = now_ms;
            raw_position_ms
        } else if raw_moved_forward {
            raw_position_ms
        } else {
            stopwatch
        };

        if let Some(prev_disp) = self.display_ms {
            if candidate < prev_disp && prev_disp - candidate < SEEK_DRIFT_THRESHOLD_MS {
                return prev_disp;
            }
        }
        self.display_ms = Some(candidate);
        candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_between_coarse_backend_updates() {
        let mut cal = DriftCalibrator::default();
        assert_eq!(cal.sample(true, 1_000, 0), 1_000);
        assert_eq!(cal.sample(true, 1_000, 250), 1_250);
        assert_eq!(cal.sample(true, 1_000, 500), 1_500);
        assert_eq!(cal.sample(true, 2_000, 1_000), 2_000);
    }

    #[test]
    fn guards_small_backward_jitter_but_allows_real_seek() {
        let mut cal = DriftCalibrator::default();
        assert_eq!(cal.sample(true, 5_000, 0), 5_000);
        assert_eq!(cal.sample(true, 5_000, 400), 5_400);
        // Backend advances coarsely (5_000 -> 5_200), slightly behind stopwatch (5_400):
        // clamped to prevent display rollback flicker.
        assert_eq!(cal.sample(true, 5_200, 450), 5_400);
        // Explicit seek backward (>=1.5s) re-anchors immediately.
        assert_eq!(cal.sample(true, 1_000, 500), 1_000);
        // Explicit short seek backward (1_000 -> 900) also re-anchors immediately.
        assert_eq!(cal.sample(true, 900, 520), 900);
        // Explicit seek forward (>=1.5s) re-anchors immediately.
        assert_eq!(cal.sample(true, 12_000, 550), 12_000);
    }

    #[test]
    fn detects_stalled_timeline_and_continues_via_stopwatch() {
        let mut cal = DriftCalibrator::default();
        assert_eq!(cal.sample(true, 0, 0), 0);
        assert_eq!(cal.sample(true, 0, 1_000), 1_000);
        // Backend stuck at 0 for >6s marks timeline stalled and keeps advancing smoothly.
        assert_eq!(cal.sample(true, 0, 6_500), 6_500);
        assert!(cal.is_timeline_stalled());
        assert_eq!(cal.sample(true, 0, 7_000), 7_000);
    }

    #[test]
    fn pause_freezes_and_resume_reanchors() {
        let mut cal = DriftCalibrator::default();
        assert_eq!(cal.sample(true, 1_000, 0), 1_000);
        assert_eq!(cal.sample(false, 1_500, 500), 1_500);
        assert_eq!(cal.sample(false, 1_500, 5_000), 1_500);
        assert_eq!(cal.sample(true, 1_500, 5_100), 1_500);
        assert_eq!(cal.sample(true, 1_500, 5_350), 1_750);
    }
}
