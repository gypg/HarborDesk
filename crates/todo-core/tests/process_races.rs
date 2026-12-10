use harbor_todo_core::{CivilDate, Query, Store, TaskFields};
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let id = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!(
            "harbor-todo-process-test-{}-{id}",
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
    ready_path: PathBuf,
    start_path: PathBuf,
}

impl Worker {
    fn start(directory: &std::path::Path, mode: &str, id: &str) -> Self {
        let ready_path = directory.join(format!(
            "READY-{}",
            NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let start_path = directory.join("START");
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "child_process_worker",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("TODO_CORE_WORKER_DIR", directory)
            .env("TODO_CORE_WORKER_MODE", mode)
            .env("TODO_CORE_WORKER_ID", id)
            .env("TODO_CORE_WORKER_READY", &ready_path)
            .env("TODO_CORE_WORKER_START", &start_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            child,
            ready_path,
            start_path,
        }
    }

    fn ready(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.ready_path.exists() {
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "child exited before its synchronization point"
            );
            assert!(
                Instant::now() < deadline,
                "child process did not reach its synchronization point"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn finish(mut self) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                let mut tail = String::new();
                self.child
                    .stdout
                    .take()
                    .unwrap()
                    .read_to_string(&mut tail)
                    .unwrap();
                let mut errors = String::new();
                self.child
                    .stderr
                    .take()
                    .unwrap()
                    .read_to_string(&mut errors)
                    .unwrap();
                tail.push_str(&errors);
                assert!(status.success(), "child process test failed: {tail}");
                return tail;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("child process test exceeded its deadline");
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

fn fields(title: &str, reminder: Option<i64>) -> TaskFields {
    TaskFields::new(title, "process test", None, reminder).unwrap()
}

fn ready_all(workers: &mut [Worker]) {
    for worker in workers.iter_mut() {
        worker.ready();
    }
    let start_path = workers.first().unwrap().start_path.clone();
    assert!(workers.iter().all(|worker| worker.start_path == start_path));
    fs::write(start_path, b"go").unwrap();
}

#[test]
fn child_process_worker() {
    let Ok(mode) = std::env::var("TODO_CORE_WORKER_MODE") else {
        return;
    };
    let directory = PathBuf::from(std::env::var_os("TODO_CORE_WORKER_DIR").unwrap());
    let id = std::env::var("TODO_CORE_WORKER_ID").unwrap();
    let ready_path = PathBuf::from(std::env::var_os("TODO_CORE_WORKER_READY").unwrap());
    let start_path = PathBuf::from(std::env::var_os("TODO_CORE_WORKER_START").unwrap());
    fs::write(ready_path, b"ready").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !start_path.exists() {
        assert!(
            Instant::now() < deadline,
            "parent process did not release worker barrier"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let store = Store::open(directory).unwrap();
    match mode.as_str() {
        "update" => match store.update(&id, 1, fields("updated in a separate process", None)) {
            Ok(_) => println!("RESULT OK"),
            Err(harbor_todo_core::Error::RevisionConflict { .. }) => println!("RESULT CONFLICT"),
            Err(error) => panic!("separate-process write failed: {error}"),
        },
        "claim" => {
            let batch = store.claim_due(1_000).unwrap();
            println!("RESULT CLAIM {}", batch.items.len());
        }
        other => panic!("unexpected worker mode: {other}"),
    }
}

#[test]
fn separate_processes_edit_independent_rows_without_lost_updates() {
    let dir = TestDir::new();
    let store = Store::open(&dir.0).unwrap();
    let left = store.create(fields("left", None)).unwrap();
    let right = store.create(fields("right", None)).unwrap();
    let mut workers = vec![
        Worker::start(&dir.0, "update", &left.id),
        Worker::start(&dir.0, "update", &right.id),
    ];
    ready_all(&mut workers);
    for worker in workers {
        assert!(worker.finish().contains("RESULT OK"));
    }
    assert_eq!(store.get(&left.id).unwrap().revision, 2);
    assert_eq!(store.get(&right.id).unwrap().revision, 2);
}

#[test]
fn separate_processes_compare_and_swap_the_same_row_revision() {
    let dir = TestDir::new();
    let store = Store::open(&dir.0).unwrap();
    let task = store.create(fields("same row", None)).unwrap();
    let mut workers = vec![
        Worker::start(&dir.0, "update", &task.id),
        Worker::start(&dir.0, "update", &task.id),
    ];
    ready_all(&mut workers);
    let results: Vec<String> = workers.into_iter().map(Worker::finish).collect();
    assert_eq!(
        results.iter().filter(|r| r.contains("RESULT OK")).count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| r.contains("RESULT CONFLICT"))
            .count(),
        1
    );
    assert_eq!(store.get(&task.id).unwrap().revision, 2);
}

#[test]
fn separate_processes_atomically_claim_each_overdue_reminder_once() {
    let dir = TestDir::new();
    let store = Store::open(&dir.0).unwrap();
    let first = store.create(fields("first overdue", Some(100))).unwrap();
    let second = store.create(fields("second overdue", Some(200))).unwrap();
    let mut workers = vec![
        Worker::start(&dir.0, "claim", "unused-a"),
        Worker::start(&dir.0, "claim", "unused-b"),
    ];
    ready_all(&mut workers);
    let results: Vec<String> = workers.into_iter().map(Worker::finish).collect();
    assert_eq!(
        results
            .iter()
            .filter(|r| r.contains("RESULT CLAIM 2"))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| r.contains("RESULT CLAIM 0"))
            .count(),
        1
    );
    assert_eq!(store.get(&first.id).unwrap().revision, 2);
    assert_eq!(store.get(&second.id).unwrap().revision, 2);
    assert!(store.claim_due(1_000).unwrap().items.is_empty());
    assert!(store
        .list(Query::Today("2026-12-11".parse::<CivilDate>().unwrap()))
        .unwrap()
        .is_empty());
}
