use super::*;
use crate::{
    appearance::Preferences,
    instances::{Life, Registry},
    test_support::Scratch,
};
const NAME: &str = "clock-appearance-v1.json";
#[test]
fn open_missing_does_not_create_files_and_restart_is_exact() {
    let d = Scratch::new();
    let mut s = Journal::<Preferences>::open(&d.0, NAME).unwrap();
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 0);
    let mut p = Preferences::default();
    p.lume[3].scale = 270;
    p.lume[4].color = 0xabcdef;
    p.style.slot = 4;
    s.save(p.clone()).unwrap();
    assert_eq!(
        Journal::<Preferences>::open(&d.0, NAME).unwrap().value,
        Some(p)
    );
}
#[test]
fn malformed_future_unknown_empty_authoritative_files_are_never_replaced() {
    let d = Scratch::new();
    for b in [
        b"{".to_vec(),
        b"{}".to_vec(),
        b"null".to_vec(),
        Vec::new(),
        serde_json::to_vec(&Preferences {
            version: 2,
            ..Preferences::default()
        })
        .unwrap(),
        vec![0; 128 * 1024 + 1],
    ] {
        fs::write(d.0.join(NAME), &b).unwrap();
        assert!(Journal::<Preferences>::open(&d.0, NAME).is_err());
        assert_eq!(fs::read(d.0.join(NAME)).unwrap(), b);
    }
}
#[test]
fn old_snapshot_rejects_even_equivalent_reformatted_file_and_no_op() {
    let d = Scratch::new();
    let mut a = Journal::open(&d.0, NAME).unwrap();
    a.save(Preferences::default()).unwrap();
    let mut stale = Journal::open(&d.0, NAME).unwrap();
    let mut b = fs::read(d.0.join(NAME)).unwrap();
    b.push(b' ');
    fs::write(d.0.join(NAME), &b).unwrap();
    assert!(a.save(Preferences::default()).is_err());
    let mut p = Preferences::default();
    p.lume[0].scale = 260;
    assert!(stale.save(p).is_err());
    assert_eq!(fs::read(d.0.join(NAME)).unwrap(), b);
}
#[test]
fn deletion_or_future_replacement_after_open_blocks_saves() {
    let d = Scratch::new();
    let mut a = Journal::open(&d.0, NAME).unwrap();
    a.save(Preferences::default()).unwrap();
    fs::remove_file(d.0.join(NAME)).unwrap();
    assert!(a.save(Preferences::default()).is_err());
    let mut b = Journal::open(&d.0, NAME).unwrap();
    let future = serde_json::to_vec(&Preferences {
        version: 99,
        ..Preferences::default()
    })
    .unwrap();
    fs::write(d.0.join(NAME), &future).unwrap();
    assert!(b.save(Preferences::default()).is_err());
    assert_eq!(fs::read(d.0.join(NAME)).unwrap(), future);
}
#[test]
fn concurrent_missing_snapshot_has_exactly_one_winner() {
    let d = Scratch::new();
    let a = Journal::<Preferences>::open(&d.0, NAME).unwrap();
    let b = Journal::<Preferences>::open(&d.0, NAME).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = [a, b]
        .into_iter()
        .enumerate()
        .map(|(i, mut s)| {
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut p = Preferences::default();
                p.lume[0].scale = 110 + i as u16 * 10;
                barrier.wait();
                s.save(p).is_ok()
            })
        })
        .collect();
    assert_eq!(
        handles
            .into_iter()
            .map(|h| h.join().unwrap() as usize)
            .sum::<usize>(),
        1
    );
    Journal::<Preferences>::open(&d.0, NAME).unwrap();
}
#[test]
fn registry_close_pause_and_reopen_preserve_separate_generation_paths() {
    let d = Scratch::new();
    let mut j = Journal::open(&d.0, "clock-instances-v1.json").unwrap();
    let mut r = Registry::default();
    r.create().unwrap();
    r.pause_all();
    j.save(r.clone()).unwrap();
    let mut q = Journal::<Registry>::open(&d.0, "clock-instances-v1.json")
        .unwrap()
        .value
        .unwrap();
    assert_eq!(q, r);
    q.launch();
    assert_eq!(q.slots[1].life, Life::Active);
    q.slots[1].life = Life::Closed;
    j.save(q).unwrap();
}
#[test]
fn real_writer_lock_blocks_an_independent_writer() {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let d = Scratch::new();
        let _lock = OpenOptions::new()
            .create(true)
            .write(true)
            .share_mode(0)
            .open(d.0.join(format!(".{NAME}.writer.lock")))
            .unwrap();
        let mut s = Journal::open(&d.0, NAME).unwrap();
        assert!(s.save(Preferences::default()).is_err());
        assert!(!d.0.join(NAME).exists());
    }
}

#[cfg(windows)]
#[test]
fn ordinary_long_native_replace_preserves_create_overwrite_and_neighbor() {
    use std::os::windows::ffi::OsStrExt;
    let scratch = Scratch::new();
    let mut directory = scratch.0.clone();
    while directory.as_os_str().encode_wide().count() < 300 {
        directory.push("ordinary-clock-path-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
    }
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join(".clock-instances-owned-temporary.json");
    let target = directory.join("clock-instances-v1.json");
    let neighbor = directory.join("untouched-neighbor.json");
    assert!(source.is_absolute());
    assert!(!source.as_os_str().encode_wide().collect::<Vec<_>>().starts_with(&[92,92,63,92]));
    assert!(source.as_os_str().encode_wide().count() > 260);
    fs::write(&neighbor, b"clock neighbor").unwrap();
    fs::write(&source, b"new clock").unwrap();
    replace(&source, &target, false).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"new clock");
    assert!(!source.exists());
    fs::write(&source, b"replacement clock").unwrap();
    replace(&source, &target, true).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"replacement clock");
    assert_eq!(fs::read(&neighbor).unwrap(), b"clock neighbor");
    assert!(!source.exists());
}
