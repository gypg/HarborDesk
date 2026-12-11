use super::*;
use crate::player::finite_seconds_to_millis;
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Default)]
struct FakeBackend {
    opened: Option<PathBuf>,
    calls: std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>,
    position: Duration,
    duration: Option<Duration>,
    samples: VecDeque<BackendStatus>,
}

impl PlaybackBackend for FakeBackend {
    fn open(&mut self, path: &Path) -> Result<(), BackendError> {
        self.calls.lock().unwrap().push("open");
        self.opened = Some(path.to_path_buf());
        self.position = Duration::ZERO;
        Ok(())
    }
    fn play(&mut self) -> Result<(), BackendError> {
        self.calls.lock().unwrap().push("play");
        self.position = self.position.saturating_add(Duration::from_millis(250));
        Ok(())
    }
    fn pause(&mut self) -> Result<(), BackendError> {
        self.calls.lock().unwrap().push("pause");
        Ok(())
    }
    fn stop(&mut self) -> Result<(), BackendError> {
        self.calls.lock().unwrap().push("stop");
        self.position = Duration::ZERO;
        Ok(())
    }
    fn progress(&mut self) -> Result<Progress, BackendError> {
        Ok(Progress {
            position: self.position,
            duration: self.duration,
        })
    }
    fn position_ms(&mut self) -> Option<u64> {
        self.calls.lock().unwrap().push("position_ms");
        Some(self.position.as_millis().min(u64::MAX as u128) as u64)
    }
    fn status(&mut self) -> Result<BackendStatus, BackendError> {
        Ok(self.samples.pop_front().unwrap_or(BackendStatus {
            ready: true,
            ..Default::default()
        }))
    }
    fn close(&mut self) {
        self.calls.lock().unwrap().push("close");
        self.opened = None;
    }
}

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "harbor-music-playback-fixture-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::write(&path, b"explicit test fixture").unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn deterministic_state_machine_covers_open_pause_resume_stop_end_and_release() {
    let fixture = Fixture::new();
    let backend = FakeBackend {
        duration: Some(Duration::from_secs(10)),
        samples: VecDeque::from([
            BackendStatus {
                ready: true,
                ..Default::default()
            },
            BackendStatus {
                ended: true,
                ..Default::default()
            },
        ]),
        ..Default::default()
    };
    let mut player = Player::with_backend(backend);
    assert_eq!(player.position_ms(), None);
    let generation = player.open(&fixture.0).unwrap();
    assert_eq!(player.status(), PlaybackStatus::Loading);
    assert_eq!(player.position_ms(), None);
    assert_eq!(player.play(), Err(PlaybackError::NotReady));
    assert_eq!(
        player.poll().unwrap().unwrap().kind,
        PlaybackEventKind::Ready
    );
    assert_eq!(player.status(), PlaybackStatus::Ready);
    assert_eq!(player.position_ms(), Some(0));

    player.play().unwrap();
    assert_eq!(player.position_ms(), Some(250));
    player.pause().unwrap();
    assert_eq!(player.status(), PlaybackStatus::Paused);
    let paused_position = player.position_ms();
    assert_eq!(paused_position, Some(250));
    assert_eq!(player.position_ms(), paused_position);
    player.resume().unwrap();
    assert_eq!(player.position_ms(), Some(500));
    player.stop().unwrap();
    assert_eq!(player.status(), PlaybackStatus::Stopped);
    assert_eq!(player.position_ms(), Some(0));
    assert_eq!(player.progress().unwrap().position, Duration::ZERO);

    player.play().unwrap();
    assert_eq!(
        player.poll().unwrap().unwrap(),
        PlaybackEvent {
            generation,
            kind: PlaybackEventKind::Ended
        }
    );
    assert_eq!(player.status(), PlaybackStatus::Ended);
    player.close();
    assert_eq!(player.status(), PlaybackStatus::Empty);
    assert_eq!(player.position_ms(), None);
    assert!(matches!(player.progress(), Err(PlaybackError::NoTrack)));
}

#[test]
fn corrupt_media_failure_is_an_event_and_a_new_open_can_proceed() {
    let first = Fixture::new();
    let second = Fixture::new();
    let backend = FakeBackend {
        samples: VecDeque::from([
            BackendStatus {
                failure: Some("decoder rejected the media".into()),
                ..Default::default()
            },
            BackendStatus {
                ready: true,
                ..Default::default()
            },
        ]),
        ..Default::default()
    };
    let mut player = Player::with_backend(backend);
    let first_generation = player.open(&first.0).unwrap();
    assert_eq!(
        player.poll().unwrap().unwrap(),
        PlaybackEvent {
            generation: first_generation,
            kind: PlaybackEventKind::Failed("decoder rejected the media".into()),
        }
    );
    assert_eq!(player.status(), PlaybackStatus::Failed);
    assert_eq!(player.position_ms(), None);
    let second_generation = player.open(&second.0).unwrap();
    assert_ne!(first_generation, second_generation);
    assert_eq!(
        player.poll().unwrap().unwrap().kind,
        PlaybackEventKind::Ready
    );
    assert_eq!(player.status(), PlaybackStatus::Ready);
    assert_eq!(player.position_ms(), Some(0));
    assert_eq!(player.failure(), None);
}

#[test]
fn current_position_conversion_rejects_invalid_values_and_truncates_to_milliseconds() {
    assert_eq!(finite_seconds_to_millis(0.0), Some(0));
    assert_eq!(finite_seconds_to_millis(-0.0), Some(0));
    assert_eq!(finite_seconds_to_millis(0.0009), Some(0));
    assert_eq!(finite_seconds_to_millis(1.2349), Some(1_234));
    assert_eq!(finite_seconds_to_millis(-0.001), None);
    assert_eq!(finite_seconds_to_millis(f64::NAN), None);
    assert_eq!(finite_seconds_to_millis(f64::INFINITY), None);
    assert_eq!(finite_seconds_to_millis(f64::NEG_INFINITY), None);
    assert_eq!(finite_seconds_to_millis(f64::MAX), None);
    assert_eq!(finite_seconds_to_millis(u64::MAX as f64 / 1_000.0), None);
}

#[test]
fn position_ms_does_not_query_backend_until_ready_or_after_failure_or_close() {
    let fixture = Fixture::new();
    let backend = FakeBackend {
        samples: VecDeque::from([
            BackendStatus::default(),
            BackendStatus {
                ready: true,
                ..Default::default()
            },
            BackendStatus {
                failure: Some("synthetic error".into()),
                ..Default::default()
            },
        ]),
        ..Default::default()
    };
    let calls = backend.calls.clone();
    let position_calls = || {
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| **call == "position_ms")
            .count()
    };
    let mut player = Player::with_backend(backend);
    assert_eq!(player.position_ms(), None);
    player.open(&fixture.0).unwrap();
    assert_eq!(player.position_ms(), None);
    assert!(player.poll().unwrap().is_none());
    assert_eq!(player.position_ms(), None);
    assert_eq!(position_calls(), 0);
    player.poll().unwrap();
    assert_eq!(player.position_ms(), Some(0));
    assert_eq!(position_calls(), 1);
    player.poll().unwrap();
    assert_eq!(player.position_ms(), None);
    player.close();
    assert_eq!(player.position_ms(), None);
    assert_eq!(position_calls(), 1);
}

#[test]
fn missing_or_relative_input_is_rejected_without_touching_backend() {
    let fixture = Fixture::new();
    let backend = FakeBackend::default();
    let calls = backend.calls.clone();
    let mut player = Player::with_backend(backend);
    assert_eq!(
        player.open(Path::new("relative.wav")),
        Err(PlaybackError::InvalidFile)
    );
    assert_eq!(
        player.open(fixture.0.with_file_name("does-not-exist.wav")),
        Err(PlaybackError::InvalidFile)
    );
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn end_is_reported_once_and_pause_requires_active_playback() {
    let fixture = Fixture::new();
    let backend = FakeBackend {
        samples: VecDeque::from([
            BackendStatus {
                ready: true,
                ..Default::default()
            },
            BackendStatus {
                ended: true,
                ..Default::default()
            },
            BackendStatus {
                ended: true,
                ..Default::default()
            },
        ]),
        ..Default::default()
    };
    let mut player = Player::with_backend(backend);
    player.open(&fixture.0).unwrap();
    player.poll().unwrap();
    assert!(matches!(
        player.pause(),
        Err(PlaybackError::InvalidState { .. })
    ));
    player.play().unwrap();
    assert_eq!(
        player.poll().unwrap().unwrap().kind,
        PlaybackEventKind::Ended
    );
    assert!(player.poll().unwrap().is_none());
}
