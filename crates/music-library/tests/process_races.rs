use harbor_music_library::MusicLibrary;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let id = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!(
            "harbor-music-process-test-{}-{id}",
            std::process::id()
        )))
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Worker {
    child: Child,
    ready: PathBuf,
    start: PathBuf,
}

impl Worker {
    fn start(profile: &Path, selected_file: &Path, serial: usize) -> Self {
        let ready = profile.join(format!("READY-{serial}"));
        let start = profile.join("START");
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "child_process_worker",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("MUSIC_LIBRARY_WORKER_PROFILE", profile)
            .env("MUSIC_LIBRARY_WORKER_FILE", selected_file)
            .env("MUSIC_LIBRARY_WORKER_READY", &ready)
            .env("MUSIC_LIBRARY_WORKER_START", &start)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            child,
            ready,
            start,
        }
    }

    fn wait_ready(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.ready.exists() {
            if let Some(status) = self.child.try_wait().unwrap() {
                let mut stdout = String::new();
                self.child
                    .stdout
                    .take()
                    .unwrap()
                    .read_to_string(&mut stdout)
                    .unwrap();
                let mut stderr = String::new();
                self.child
                    .stderr
                    .take()
                    .unwrap()
                    .read_to_string(&mut stderr)
                    .unwrap();
                panic!("worker exited before ready ({status}); stdout: {stdout}; stderr: {stderr}");
            }
            assert!(
                Instant::now() < deadline,
                "music worker did not reach barrier"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn finish(mut self) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                let mut stdout = String::new();
                self.child
                    .stdout
                    .take()
                    .unwrap()
                    .read_to_string(&mut stdout)
                    .unwrap();
                let mut stderr = String::new();
                self.child
                    .stderr
                    .take()
                    .unwrap()
                    .read_to_string(&mut stderr)
                    .unwrap();
                stdout.push_str(&stderr);
                assert!(status.success(), "music worker failed: {stdout}");
                return stdout;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("music worker exceeded deadline");
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn child_process_worker() {
    let Ok(profile) = std::env::var("MUSIC_LIBRARY_WORKER_PROFILE") else {
        return;
    };
    let selected = PathBuf::from(std::env::var_os("MUSIC_LIBRARY_WORKER_FILE").unwrap());
    let ready = PathBuf::from(std::env::var_os("MUSIC_LIBRARY_WORKER_READY").unwrap());
    let start = PathBuf::from(std::env::var_os("MUSIC_LIBRARY_WORKER_START").unwrap());
    fs::create_dir_all(ready.parent().unwrap()).unwrap();
    fs::write(&ready, b"ready").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !start.exists() {
        assert!(
            Instant::now() < deadline,
            "parent did not release music worker"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let mut library = MusicLibrary::open_in(profile).unwrap();
    let report = library.add_selected_files([selected]).unwrap();
    assert_eq!(report.added, 1);
    println!("RESULT ADDED {}", library.tracks()[0].id());
}

#[test]
fn separate_process_additions_keep_both_selected_files() {
    for round in 0..5 {
        let dir = TestDir::new();
        let profile = dir.0.join("profile");
        fs::create_dir_all(&profile).unwrap();
        let album_a = dir.0.join("album-a");
        let album_b = dir.0.join("album-b");
        fs::create_dir_all(&album_a).unwrap();
        fs::create_dir_all(&album_b).unwrap();
        let first = album_a.join("same.mp3");
        let second = album_b.join("same.mp3");
        fs::write(&first, b"track a").unwrap();
        fs::write(&second, b"track b").unwrap();

        let mut workers = vec![
            Worker::start(&profile, &first, round * 2),
            Worker::start(&profile, &second, round * 2 + 1),
        ];
        for worker in &mut workers {
            worker.wait_ready();
        }
        assert_eq!(workers[0].start, workers[1].start);
        fs::write(&workers[0].start, b"go").unwrap();
        for worker in workers {
            assert!(worker.finish().contains("RESULT ADDED"));
        }

        let library = MusicLibrary::open_in(&profile).unwrap();
        assert_eq!(library.tracks().len(), 2, "concurrent round {round}");
        assert_eq!(library.tracks()[0].title(), library.tracks()[1].title());
        assert_ne!(library.tracks()[0].path(), library.tracks()[1].path());
        assert_ne!(library.tracks()[0].id(), library.tracks()[1].id());
    }
}
