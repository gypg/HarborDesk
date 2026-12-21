use super::*;
use crate::synthetic::{factory, Fixture};
use std::sync::atomic::Ordering::SeqCst;

fn wait_until(controller: &mut Controller, predicate: impl Fn(&Controller) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        controller.poll();
        if predicate(controller) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "controller timeout: {:?}",
            controller.snapshot()
        );
        thread::sleep(Duration::from_millis(2));
    }
}
fn running() -> (Controller, Arc<Fixture>) {
    let f = Arc::new(Fixture::default());
    let mut c = Controller::new(factory(&f));
    c.start().unwrap();
    wait_until(&mut c, |c| c.snapshot().levels.iter().any(|v| *v > 0.1));
    (c, f)
}

#[test]
fn construction_and_poll_are_idle_and_do_not_open_the_factory() {
    let f = Arc::new(Fixture::default());
    let mut c = Controller::new(factory(&f));
    for _ in 0..10 {
        c.poll();
    }
    assert_eq!(c.snapshot(), &Snapshot::default());
    assert!(!c.has_worker());
    assert_eq!(f.calls.load(SeqCst), 0);
}
#[test]
fn explicit_start_publishes_finite_bands_then_stop_joins_and_clears() {
    let (mut c, f) = running();
    assert!(c
        .snapshot()
        .levels
        .iter()
        .all(|v| v.is_finite() && (0.0..=1.0).contains(v)));
    assert!(c.start().is_err());
    let began = Instant::now();
    c.stop(StopReason::User).unwrap();
    assert!(began.elapsed() < STOP_LIMIT);
    assert!(!c.has_worker());
    assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
    assert_eq!((f.live.load(SeqCst), f.dropped.load(SeqCst)), (0, 1));
    assert!(!f.wrong_drop_thread.load(SeqCst));
}
#[test]
fn hide_minimize_user_and_close_each_join_without_implicit_restart() {
    for reason in [
        StopReason::Hidden,
        StopReason::Minimized,
        StopReason::User,
        StopReason::Closing,
    ] {
        let (mut c, f) = running();
        c.stop(reason).unwrap();
        let reads = f.reads.load(SeqCst);
        for _ in 0..10 {
            c.poll();
        }
        assert_eq!(c.snapshot().status, Status::Stopped(reason));
        assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
        assert_eq!((f.reads.load(SeqCst), f.calls.load(SeqCst)), (reads, 1));
        assert_eq!(f.live.load(SeqCst), 0);
    }
}
#[test]
fn stop_during_open_wakes_and_never_keeps_a_late_source() {
    let f = Arc::new(Fixture::default());
    f.slow_open.store(true, SeqCst);
    let mut c = Controller::new(factory(&f));
    c.start().unwrap();
    wait_until(&mut c, |_| f.calls.load(SeqCst) == 1);
    let began = Instant::now();
    c.close().unwrap();
    assert!(began.elapsed() < STOP_LIMIT);
    assert_eq!(f.live.load(SeqCst), 0);
    assert_eq!(f.reads.load(SeqCst), 0);
    assert!(!c.has_worker());
    assert!(c.start().is_err());
}
#[test]
fn stop_interrupts_a_waiting_read_and_releases_on_the_creating_thread() {
    let f = Arc::new(Fixture::default());
    f.block_read.store(true, SeqCst);
    let mut c = Controller::new(factory(&f));
    c.start().unwrap();
    wait_until(&mut c, |_| f.reads.load(SeqCst) > 0);
    c.stop(StopReason::Hidden).unwrap();
    assert_eq!(f.live.load(SeqCst), 0);
    assert_eq!(f.dropped.load(SeqCst), 1);
    assert!(!f.wrong_drop_thread.load(SeqCst));
}
#[test]
fn no_device_failure_is_visible_and_retry_requires_explicit_start() {
    let f = Arc::new(Fixture::default());
    f.fail_open.store(true, SeqCst);
    let mut c = Controller::new(factory(&f));
    c.start().unwrap();
    wait_until(&mut c, |c| !c.has_worker());
    assert_eq!(c.snapshot().status, Status::Failed(CaptureError::NoDevice));
    f.fail_open.store(false, SeqCst);
    c.poll();
    assert_eq!(f.calls.load(SeqCst), 1);
    c.start().unwrap();
    wait_until(&mut c, |c| c.snapshot().levels.iter().any(|v| *v > 0.0));
    c.close().unwrap();
    assert_eq!(f.calls.load(SeqCst), 2);
}
#[test]
fn changed_or_disconnected_endpoint_stops_without_opening_another() {
    let (mut c, f) = running();
    f.route_lost.store(true, SeqCst);
    let began = Instant::now();
    wait_until(&mut c, |c| !c.has_worker());
    assert!(began.elapsed() < Duration::from_millis(1500));
    assert_eq!(
        c.snapshot().status,
        Status::Failed(CaptureError::DeviceChanged)
    );
    assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
    assert_eq!((f.calls.load(SeqCst), f.live.load(SeqCst)), (1, 0));
    f.route_lost.store(false, SeqCst);
    c.poll();
    assert_eq!(f.calls.load(SeqCst), 1);
    c.close().unwrap();
}
#[test]
fn stalled_packets_clear_display_then_sound_may_return_only_within_same_active_session() {
    let (mut c, f) = running();
    f.idle.store(true, SeqCst);
    wait_until(&mut c, |c| c.snapshot().status == Status::Silent);
    assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
    f.idle.store(false, SeqCst);
    wait_until(&mut c, |c| c.snapshot().levels.iter().any(|v| *v > 0.1));
    assert_eq!(f.calls.load(SeqCst), 1);
    c.close().unwrap();
}
#[test]
fn malformed_packet_stops_and_releases_without_publishing_nonfinite_values() {
    let f = Arc::new(Fixture::default());
    f.invalid_packet.store(true, SeqCst);
    let mut c = Controller::new(factory(&f));
    c.start().unwrap();
    wait_until(&mut c, |c| !c.has_worker());
    assert_eq!(
        c.snapshot().status,
        Status::Failed(CaptureError::InvalidPacket)
    );
    assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
    assert_eq!(f.live.load(SeqCst), 0);
}
#[test]
fn many_generations_cannot_republish_stopped_audio_or_overlap_sources() {
    let f = Arc::new(Fixture::default());
    let mut c = Controller::new(factory(&f));
    for i in 1..=20 {
        c.start().unwrap();
        wait_until(&mut c, |_| f.live.load(SeqCst) == 1);
        assert_eq!(c.snapshot().generation, i);
        c.stop(StopReason::User).unwrap();
        c.poll();
        assert_eq!(f.live.load(SeqCst), 0);
        assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
    }
    assert_eq!(f.dropped.load(SeqCst), 20);
    c.close().unwrap();
    c.close().unwrap();
}

#[test]
fn slow_external_teardown_keeps_ownership_zeros_display_and_prevents_reentry() {
    struct SlowFactory {
        release: Arc<AtomicBool>,
        dropping: Arc<AtomicBool>,
        dropped: Arc<AtomicBool>,
    }
    struct SlowSource {
        release: Arc<AtomicBool>,
        dropping: Arc<AtomicBool>,
        dropped: Arc<AtomicBool>,
    }
    impl CaptureFactory for SlowFactory {
        fn open(&self, _: &Cancellation) -> Result<Box<dyn CaptureSource>, CaptureError> {
            Ok(Box::new(SlowSource {
                release: self.release.clone(),
                dropping: self.dropping.clone(),
                dropped: self.dropped.clone(),
            }))
        }
    }
    impl CaptureSource for SlowSource {
        fn format(&self) -> Format {
            Format {
                sample_rate: 48000,
                channels: 1,
            }
        }
        fn read(&mut self, _: &mut [f32], _: &Cancellation) -> Result<Read, CaptureError> {
            Ok(Read::Idle)
        }
        fn check_route(&mut self, _: &Cancellation) -> Result<(), CaptureError> {
            Ok(())
        }
    }
    impl Drop for SlowSource {
        fn drop(&mut self) {
            self.dropping.store(true, SeqCst);
            while !self.release.load(SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
            self.dropped.store(true, SeqCst);
        }
    }
    let release = Arc::new(AtomicBool::new(false));
    let dropping = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicBool::new(false));
    let mut c = Controller::new(Arc::new(SlowFactory {
        release: release.clone(),
        dropping: dropping.clone(),
        dropped: dropped.clone(),
    }));
    c.start().unwrap();
    wait_until(&mut c, |c| c.snapshot().format.is_some());
    let began = Instant::now();
    let result = c.stop(StopReason::Hidden);
    let reentry_blocked = c.start().is_err();
    // Release the fixture before any assertion can panic; keep failures from
    // stranding the deliberately delayed destructor thread in the test runner.
    release.store(true, SeqCst);
    assert!(result.is_err());
    assert!(reentry_blocked);
    assert!(began.elapsed() < STOP_LIMIT + Duration::from_millis(500));
    assert_eq!(c.snapshot().status, Status::Releasing);
    assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
    assert!(c.has_worker() && dropping.load(SeqCst));
    wait_until(&mut c, |c| !c.has_worker());
    assert!(dropped.load(SeqCst));
    assert_eq!(c.snapshot().status, Status::Stopped(StopReason::Hidden));
    c.close().unwrap();
}

#[test]
fn music_gate_blocks_non_music_audio_and_resumes_when_disabled() {
    struct GatedFactory {
        blocked: Arc<AtomicBool>,
    }
    struct GatedSource {
        blocked: Arc<AtomicBool>,
        phase: f32,
    }
    impl CaptureFactory for GatedFactory {
        fn open(&self, _: &Cancellation) -> Result<Box<dyn CaptureSource>, CaptureError> {
            Ok(Box::new(GatedSource {
                blocked: self.blocked.clone(),
                phase: 0.0,
            }))
        }
    }
    impl CaptureSource for GatedSource {
        fn format(&self) -> Format {
            Format {
                sample_rate: 48_000,
                channels: 2,
            }
        }
        fn read(&mut self, output: &mut [f32], _: &Cancellation) -> Result<Read, CaptureError> {
            let frames = 480;
            for frame in 0..frames {
                let sample = (self.phase * std::f32::consts::TAU * 440.0 / 48_000.0).sin() * 0.8;
                self.phase += 1.0;
                output[frame * 2] = sample;
                output[frame * 2 + 1] = sample;
            }
            Ok(Read::Frames {
                frames,
                discontinuity: false,
            })
        }
        fn check_route(&mut self, _: &Cancellation) -> Result<(), CaptureError> {
            Ok(())
        }
        fn check_music_gate(&mut self, gate_enabled: bool) -> Option<GateDecision> {
            if gate_enabled && self.blocked.load(SeqCst) {
                Some(GateDecision::Blocked)
            } else {
                Some(GateDecision::Pass)
            }
        }
    }
    let blocked = Arc::new(AtomicBool::new(true));
    let mut c = Controller::new(Arc::new(GatedFactory {
        blocked: blocked.clone(),
    }));
    assert!(c.music_gate_enabled());
    c.start().unwrap();
    wait_until(&mut c, |c| c.snapshot().status == Status::Gated);
    assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
    c.set_music_gate_enabled(false);
    assert!(!c.music_gate_enabled());
    wait_until(&mut c, |c| {
        c.snapshot().status == Status::Listening
            && c.snapshot().levels.iter().any(|v| *v > 0.1)
    });
    c.set_music_gate_enabled(true);
    wait_until(&mut c, |c| c.snapshot().status == Status::Gated);
    assert_eq!(c.snapshot().levels, [0.0; BAND_COUNT]);
    blocked.store(false, SeqCst);
    c.close().unwrap();
}
