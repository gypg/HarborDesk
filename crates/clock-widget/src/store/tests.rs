use super::*;

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static ID: AtomicU32 = AtomicU32::new(0);
        loop {
            let dir = std::env::temp_dir().join(format!(
                "HarborClockStore-{}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join(NAME));
        let _ = fs::remove_dir(&self.0);
    }
}
fn record(timer: &TimerState) -> Record {
    Record {
        version: 1,
        timer: timer.saved(),
        last_seconds: 4.25,
        position: Some((-120, 80)),
    }
}

#[test]
fn restart_pause_subsecond_resume_and_durable_disarm() {
    let dir = Scratch::new();
    let mut s = Store::open(&dir.0).unwrap();
    let mut t = TimerState::new();
    t.start(4.25, 100_000);
    s.save(record(&t)).unwrap();
    let reopen =
        || TimerState::restore(&Store::open(&dir.0).unwrap().saved.unwrap().timer).unwrap();
    let mut t = reopen();
    assert_eq!(t.remaining_ms(104_000), 250);
    t.pause(104_000);
    s.save(record(&t)).unwrap();
    let mut t = reopen();
    assert_eq!(t.remaining_ms(1_000_000), 250);
    assert!(t.unpause(1_000_000));
    s.save(record(&t)).unwrap();
    let mut t = reopen();
    assert!(!t.poll(1_000_249));
    assert!(t.poll(1_000_250));
    s.save(record(&t)).unwrap();
    assert!(!reopen().poll(2_000_000));
    assert_eq!(s.saved.as_ref().unwrap().position, Some((-120, 80)));
}
#[test]
fn unsupported_or_damaged_records_are_left_intact() {
    let dir = Scratch::new();
    let path = dir.0.join(NAME);
    let good = record(&TimerState::new());
    for data in [
        b"{".to_vec(),
        serde_json::to_vec(&Record {
            version: 2,
            ..good.clone()
        })
        .unwrap(),
        serde_json::to_vec(&Record {
            timer: SavedTimer::Paused { remaining_ms: 0 },
            ..good.clone()
        })
        .unwrap(),
        vec![b'x'; LIMIT as usize + 1],
    ] {
        fs::write(&path, &data).unwrap();
        assert!(Store::open(&dir.0).is_err());
        assert_eq!(fs::read(&path).unwrap(), data);
    }
}
#[test]
fn stale_owner_or_invalid_next_record_cannot_replace_a_saved_timer() {
    let dir = Scratch::new();
    let mut a = Store::open(&dir.0).unwrap();
    let mut b = Store::open(&dir.0).unwrap();
    let mut t = TimerState::new();
    t.start(4.25, 100);
    let original = record(&t);
    a.save(original.clone()).unwrap();
    t.cancel();
    assert!(b.save(record(&t)).is_err());
    assert!(a
        .save(Record {
            last_seconds: f64::NAN,
            ..record(&t)
        })
        .is_err());
    assert_eq!(Store::open(&dir.0).unwrap().saved, Some(original));
}
