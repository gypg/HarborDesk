use super::{queue::Recording, Duration, ExternalMediaSnapshot, Instant, MediaOrigin, MediaTimeline, SongWindow};

const CONTINUITY: Duration = Duration::from_secs(4);
const SAMPLE_LIFETIME: Duration = Duration::from_secs(3);

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Key {
    pub song: SongWindow,
    recording: Recording,
    source: String,
    origin: MediaOrigin,
}

impl Key {
    pub fn new(song: SongWindow, recording: Recording, track: &ExternalMediaSnapshot) -> Self {
        Self { song, recording, source: track.source_id.clone(), origin: track.origin }
    }

    fn changed_song(&self, other: &Self) -> bool {
        self.source == other.source && (self.origin == MediaOrigin::Audio) == (other.origin == MediaOrigin::Audio)
            && self.song.pid == other.song.pid && self.song.handle == other.song.handle
            && self.recording.id != other.recording.id
            && (self.song.title != other.song.title || self.song.artist != other.song.artist)
    }

    fn clock(&self, position_secs: f64, captured_at: Instant, estimated: bool) -> MediaTimeline {
        MediaTimeline {
            netease_id: Some(self.recording.id), estimated, seek: None,
            position_secs, duration_secs: self.recording.seconds(), captured_at,
            rate: 1.0, reported_at: 0, pending: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Reading {
    pub captured: Instant,
    pub visible: bool,
    pub filled: i32,
    pub width: i32,
}

struct Frame {
    key: Key,
    playing: bool,
    visible: bool,
    at: Instant,
}

#[derive(Default)]
pub(super) struct Tracker {
    previous: Option<Frame>,
    changed: Option<Instant>,
    bar: Option<Reading>,
    clock: Option<MediaTimeline>,
}

impl Tracker {
    pub fn retain_audio_transition(&mut self, now: Instant) -> bool {
        let previous = self.previous.take().filter(|last| last.key.origin == MediaOrigin::Audio
            && now.saturating_duration_since(last.at) < CONTINUITY);
        *self = Self { previous, ..Self::default() };
        self.previous.is_some()
    }

    pub fn needs_reset_sample(&self, key: &Key) -> bool {
        self.changed.is_some() || self.previous.as_ref().is_some_and(|last| key.changed_song(&last.key))
    }

    pub fn update(&mut self, key: Key, playing: bool, visible: bool, reading: Option<Reading>, now: Instant) -> Option<MediaTimeline> {
        let previous = self.previous.take().filter(|last| now.saturating_duration_since(last.at) <= CONTINUITY);
        let mut earliest = now;
        if let Some(last) = previous.as_ref().filter(|last| last.key == key) {
            if last.visible == visible && last.playing == playing {
                earliest = last.at;
            } else {
                self.bar = None;
            }
            if last.playing != playing {
                if let Some(clock) = self.clock.as_mut() {
                    clock.position_secs = clock.position_at(last.playing, now);
                    clock.captured_at = now;
                    clock.estimated = true;
                }
                self.changed = None;
            }
        } else {
            *self = Self::default();
            if playing && previous.is_some_and(|last| last.playing && key.changed_song(&last.key)) {
                self.changed = Some(now);
            }
        }
        self.changed = self.changed.filter(|start| now.saturating_duration_since(*start) <= CONTINUITY);
        if let Some(sample) = reading.filter(|sample| sample.visible == visible && sample.captured >= earliest
            && now.saturating_duration_since(sample.captured) <= SAMPLE_LIFETIME) {
            let position = key.recording.seconds() * f64::from(sample.filled) / f64::from(sample.width);
            let confirmed = self.bar.is_some_and(|prior| prior.width == sample.width
                && sample.captured > prior.captured && sample.captured.duration_since(prior.captured) <= SAMPLE_LIFETIME
                && (prior.filled != sample.filled) == playing);
            if visible && confirmed {
                self.clock = Some(key.clock(position, sample.captured, false));
                self.changed = None;
            } else if let Some(start) = self.changed.filter(|_| position <= 2.0) {
                self.clock = Some(key.clock(0.0, start, true));
                self.changed = None;
            }
            self.bar = Some(sample);
        }
        if let Some(clock) = self.clock.as_mut() {
            if !visible || (playing && now.saturating_duration_since(clock.captured_at) > SAMPLE_LIFETIME) {
                clock.estimated = true;
            }
            if playing && clock.position_at(true, now) >= clock.duration_secs {
                self.clock = None;
            }
        }
        self.previous = Some(Frame { key, playing, visible, at: now });
        self.clock
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: u64) -> Key {
        Key {
            song: SongWindow { pid: 10, handle: 20, browser: true, title: id.to_string(), artist: "歌手".into() },
            recording: Recording { id, millis: 200000 },
            origin: MediaOrigin::System, source: "cloudmusic".into(),
        }
    }

    fn sample(captured: Instant, visible: bool, filled: i32) -> Option<Reading> {
        Some(Reading { captured, visible, filled, width: 1000 })
    }

    #[test]
    fn visible_playback_requires_movement_and_follows_seek_pause_and_resume() {
        let mut tracker = Tracker::default();
        let start = Instant::now();
        let mut step = |seconds, playing, visible, filled| {
            let now = start + Duration::from_secs(seconds);
            tracker.update(song(1), playing, visible, sample(now, visible, filled), now)
                .map(|clock| (clock.position_at(playing, now), clock.estimated))
        };
        assert_eq!(step(0, true, true, 120), None);
        assert_eq!(step(1, true, true, 120), None);
        assert_eq!(step(2, true, true, 130), Some((26.0, false)));
        assert_eq!(step(3, true, false, 130), Some((27.0, true)));
        assert_eq!(step(4, false, false, 130), Some((28.0, true)));
        assert_eq!(step(7, false, false, 130), Some((28.0, true)));
        assert_eq!(step(8, true, false, 130), Some((28.0, true)));
        assert_eq!(step(9, true, true, 600), Some((29.0, true)));
        assert_eq!(step(10, true, true, 605), Some((121.0, false)));
        assert_eq!(step(11, true, true, 0), Some((0.0, false)));
        assert_eq!(step(15, true, true, 0), Some((4.0, true)));
        assert_eq!(step(21, true, true, 0), None);
    }

    #[test]
    fn paused_clock_ignores_a_delayed_playing_frame_and_waits_for_confirmation() {
        let mut tracker = Tracker::default();
        let start = Instant::now();
        let mut step = |seconds, playing, captured, filled| {
            let now = start + Duration::from_secs(seconds);
            let bar = sample(start + Duration::from_secs(captured), true, filled);
            tracker.update(song(1), playing, true, bar, now)
                .map(|clock| (clock.position_at(playing, now), clock.estimated))
        };
        assert_eq!(step(0, true, 0, 100), None);
        assert_eq!(step(1, true, 1, 105), Some((21.0, false)));
        assert_eq!(step(2, false, 1, 105), Some((22.0, true)));
        assert_eq!(step(3, false, 2, 109), Some((22.0, true)));
        assert_eq!(step(4, false, 3, 109), Some((21.8, false)));
        assert_eq!(step(5, true, 4, 109), Some((21.8, true)));
        assert_eq!(step(6, true, 5, 109), Some((22.8, true)));
        assert_eq!(step(7, true, 6, 115), Some((24.0, false)));
    }

    #[test]
    fn stale_frames_cannot_restart_the_clock_after_a_gap_or_past_the_end() {
        let mut tracker = Tracker::default();
        let start = Instant::now();
        let mut step = |seconds, captured, filled| {
            let now = start + Duration::from_secs(seconds);
            tracker.update(song(1), true, true, sample(start + Duration::from_secs(captured), true, filled), now)
        };
        assert!(step(0, 0, 800).is_none());
        assert!(step(7, 6, 820).is_none());
        assert!(step(8, 7, 950).is_none());
        assert!(step(9, 8, 990).is_some());
        assert!(step(10, 9, 990).is_none());
        assert!(step(11, 10, 990).is_none());
        assert!(step(12, 11, 0).is_some());
    }

    #[test]
    fn same_bar_position_after_repeat_publishes_the_new_anchor() {
        let start = Instant::now();
        let key = song(1);
        let first = key.clock(0., start, false);
        let repeated = key.clock(0., start + Duration::from_secs(200), false);
        assert!(!first.same_sample(&repeated, true));
        assert!(first.same_sample(&key.clock(1., start + Duration::from_secs(1), false), true));
        assert!(first.same_sample(&repeated, false));
    }

    #[test]
    fn audio_gap_keeps_only_a_recent_identity_for_a_confirmed_new_song() {
        let mut tracker = Tracker::default();
        let audio = |id| Key { origin: MediaOrigin::Audio, ..song(id) };
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        tracker.update(audio(1), true, true, sample(at(0), true, 100), at(0));
        assert!(tracker.update(audio(1), true, true, sample(at(1), true, 105), at(1)).is_some());
        assert!(tracker.retain_audio_transition(at(2)));
        assert!(tracker.update(audio(1), true, false, None, at(3)).is_none());
        assert!(tracker.retain_audio_transition(at(4)));
        assert!(tracker.retain_audio_transition(at(5)));
        assert!(tracker.needs_reset_sample(&audio(2)));
        assert!(tracker.update(audio(2), true, false, None, at(6)).is_none());
        let next = tracker.update(audio(2), true, false, sample(at(6), false, 0), at(7)).unwrap();
        assert!(next.estimated);
        assert_eq!(next.position_at(true, at(7)), 1.0);
        assert!(!tracker.retain_audio_transition(at(12)));
        assert!(tracker.update(audio(3), true, false, sample(at(13), false, 0), at(13)).is_none());
    }

    #[test]
    fn no_guess_on_attach_or_replacement_only_a_continuous_track_change_with_reset() {
        let mut tracker = Tracker::default();
        let start = Instant::now();
        let mut step = |seconds, key, pixels| {
            let now = start + Duration::from_secs(seconds);
            tracker.update(key, true, false, sample(now, false, pixels), now)
        };
        assert!(step(0, song(1), 0).is_none());
        assert!(step(2, song(1), 0).is_none());
        assert!(step(3, song(2), 390).is_none());
        let clock = step(4, song(2), 0).unwrap();
        assert!(clock.estimated && clock.seek.is_none());
        assert_eq!(clock.position_at(true, start + Duration::from_secs(5)), 2.0);
        let mut replacement = song(3);
        replacement.song.handle += 1;
        assert!(step(5, replacement, 0).is_none());
        assert!(step(11, song(4), 0).is_none());
    }
}
