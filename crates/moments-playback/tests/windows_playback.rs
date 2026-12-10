#![cfg(windows)]

use harbor_moments_playback::{Controller, MediaKind, Update};
use std::{
    fs,
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

fn fx(name: &str) -> PathBuf {
    std::env::var_os("MOMENTS_MEDIA_FIXTURE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("moments-media/tests/fixtures")
        })
        .join(name)
}
fn controller() -> (Controller, Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    (
        Controller::new(move || {
            let _ = tx.send(());
        })
        .unwrap(),
        rx,
    )
}
fn event(c: &Controller, rx: &Receiver<()>) -> Update {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("no new media event");
        if let Some(update) = c.take_latest() {
            return update;
        }
    }
}
fn frame(c: &Controller, rx: &Receiver<()>, want: u64) -> (u64, u64, i64, u8) {
    match event(c, rx) {
        Update::Frame {
            generation,
            serial,
            completed_loops,
            frame,
        } => {
            assert_eq!(generation, want);
            assert_eq!((frame.width(), frame.height()), (16, 8));
            let pixel = &frame.pixels_bgra()[..4];
            let dominant = (0u8..3).max_by_key(|&i| pixel[i as usize]).unwrap();
            assert_eq!(pixel[3], 255);
            (
                serial,
                completed_loops,
                frame.timestamp_100ns().unwrap(),
                dominant,
            )
        }
        e => panic!("expected a decoded frame, got {e:?}"),
    }
}

#[test]
fn paused_poster_real_half_second_pts_loop_and_shutdown_release() {
    let d = std::env::temp_dir().join(format!("Harbor-playback-held-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let p = d.join("hold.avi");
    fs::copy(fx("color-bars.avi"), &p).unwrap();
    let (c, rx) = controller();
    let gen = c.select(p.clone(), MediaKind::Video, true);
    assert_eq!(frame(&c, &rx, gen), (1, 0, 0, 2)); // red in BGRA
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(720)),
        Err(RecvTimeoutError::Timeout)
    );
    let start = Instant::now();
    c.set_paused(false);
    assert_eq!(frame(&c, &rx, gen), (2, 0, 5_000_000, 0));
    assert!(start.elapsed() >= Duration::from_millis(430));
    c.set_paused(true);
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(700)),
        Err(RecvTimeoutError::Timeout)
    );
    c.set_paused(false);
    assert_eq!(frame(&c, &rx, gen), (3, 0, 10_000_000, 1));
    assert_eq!(frame(&c, &rx, gen), (4, 1, 0, 2));
    assert!(start.elapsed() >= Duration::from_millis(2080));
    drop(c); // closes the source reader before returning
    let moved = d.join("released.avi");
    fs::rename(p, &moved).unwrap();
    fs::remove_file(moved).unwrap();
    fs::remove_dir(d).unwrap();
}

#[test]
fn stalled_consumer_has_one_notification_and_only_the_latest_pixels() {
    let (c, rx) = controller();
    let gen = c.select(fx("color-bars.avi"), MediaKind::Video, false);
    rx.recv_timeout(Duration::from_secs(8)).unwrap();
    // No take: a slow or hidden UI must not grow a queue of whole bitmaps.
    thread::sleep(Duration::from_millis(1120));
    assert!(rx.try_recv().is_err());
    match c.take_latest().unwrap() {
        Update::Frame {
            generation, serial, ..
        } => {
            assert_eq!(generation, gen);
            assert!(serial >= 2);
        }
        e => panic!("unexpected update: {e:?}"),
    }
    let current = c.select(fx("oriented.jpg"), MediaKind::Photo, false);
    match event(&c, &rx) {
        Update::Frame {
            generation, frame, ..
        } => {
            assert_eq!(generation, current);
            assert_eq!((frame.width(), frame.height()), (40, 80));
        }
        e => panic!("unexpected update: {e:?}"),
    }
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(150)),
        Err(RecvTimeoutError::Timeout)
    );
    c.clear();
    assert!(c.take_latest().is_none());
}

#[test]
fn decode_error_is_scoped_to_selection_and_next_photo_works() {
    let (c, rx) = controller();
    let good = fx("quadrants.png");
    let bad = c.select(
        good.with_file_name("not-in-library.png"),
        MediaKind::Photo,
        false,
    );
    match event(&c, &rx) {
        Update::Failed {
            generation,
            message,
        } => {
            assert_eq!(generation, bad);
            assert!(!message.is_empty());
        }
        e => panic!("expected an error: {e:?}"),
    }
    let next = c.select(good, MediaKind::Photo, true);
    match event(&c, &rx) {
        Update::Frame {
            generation,
            serial,
            frame,
            ..
        } => {
            assert_eq!((generation, serial), (next, 1));
            assert_eq!((frame.width(), frame.height()), (64, 32));
        }
        e => panic!("expected image after error: {e:?}"),
    }
}
