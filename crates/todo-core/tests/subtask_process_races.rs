use harbor_todo_core::{Error, Store, SubtaskStore, TaskFields};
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
            "harbor-subtask-process-test-{}-{id}",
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
    fn start(dir: &Path, mode: &str, parent_id: &str, item_id: &str, title: &str) -> Self {
        let ready = dir.join(format!(
            "READY-{}",
            NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let start = dir.join("START");
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "child_process_worker",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("TODO_SUBTASK_WORKER_DIR", dir)
            .env("TODO_SUBTASK_WORKER_MODE", mode)
            .env("TODO_SUBTASK_WORKER_PARENT_ID", parent_id)
            .env("TODO_SUBTASK_WORKER_ID", item_id)
            .env("TODO_SUBTASK_WORKER_TITLE", title)
            .env("TODO_SUBTASK_WORKER_READY", &ready)
            .env("TODO_SUBTASK_WORKER_START", &start)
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
                "worker did not reach its barrier"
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
                assert!(status.success(), "subtask worker failed: {stdout}");
                return stdout;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("subtask worker exceeded its deadline");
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

fn release(workers: &mut [Worker]) {
    for worker in workers.iter_mut() {
        worker.wait_ready();
    }
    let barrier = workers.first().unwrap().start.clone();
    assert!(workers.iter().all(|worker| worker.start == barrier));
    fs::write(barrier, b"go").unwrap();
}

#[test]
fn child_process_worker() {
    let Ok(mode) = std::env::var("TODO_SUBTASK_WORKER_MODE") else {
        return;
    };
    let directory = PathBuf::from(std::env::var_os("TODO_SUBTASK_WORKER_DIR").unwrap());
    let parent_id = std::env::var("TODO_SUBTASK_WORKER_PARENT_ID").unwrap();
    let id = std::env::var("TODO_SUBTASK_WORKER_ID").unwrap();
    let title = std::env::var("TODO_SUBTASK_WORKER_TITLE").unwrap();
    let ready = PathBuf::from(std::env::var_os("TODO_SUBTASK_WORKER_READY").unwrap());
    let start = PathBuf::from(std::env::var_os("TODO_SUBTASK_WORKER_START").unwrap());
    fs::create_dir_all(ready.parent().unwrap()).unwrap();
    fs::write(ready, b"ready").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !start.exists() {
        assert!(Instant::now() < deadline, "parent did not release workers");
        thread::sleep(Duration::from_millis(5));
    }
    let store = SubtaskStore::open(&directory).unwrap();
    match mode.as_str() {
        "create" => match store.create(&parent_id, title) {
            Ok(row) => println!("RESULT CREATED {}", row.id),
            Err(Error::NotFound) => println!("RESULT PARENT_GONE"),
            Err(error) => panic!("subtask creation failed: {error}"),
        },
        "rename" => match store.rename(&parent_id, &id, 1, title) {
            Ok(row) => println!("RESULT OK {}", row.revision),
            Err(Error::RevisionConflict { .. }) => println!("RESULT CONFLICT"),
            Err(error) => panic!("subtask CAS failed: {error}"),
        },
        "delete" => {
            let tasks = Store::open(directory).unwrap();
            match tasks.delete(&parent_id, 1) {
                Ok(_) => println!("RESULT DELETED"),
                Err(error) => panic!("parent deletion failed: {error}"),
            }
        }
        other => panic!("unknown worker mode: {other}"),
    }
}

#[test]
fn independent_process_creates_are_serialized_without_lost_subtasks() {
    let dir = TestDir::new();
    let tasks = Store::open(&dir.0).unwrap();
    let parent = tasks
        .create(TaskFields::new("parent", "", None, None).unwrap())
        .unwrap();
    let sidecar = tasks.subtasks();
    let mut workers = vec![
        Worker::start(&dir.0, "create", &parent.id, "unused", "from process A"),
        Worker::start(&dir.0, "create", &parent.id, "unused", "from process B"),
    ];
    release(&mut workers);
    for worker in workers {
        assert!(worker.finish().contains("RESULT CREATED"));
    }
    let rows = sidecar.list(&parent.id).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| row.title == "from process A"));
    assert!(rows.iter().any(|row| row.title == "from process B"));
    assert_ne!(rows[0].id, rows[1].id);
}

#[test]
fn independent_processes_compare_and_swap_the_same_subtask_revision() {
    let dir = TestDir::new();
    let tasks = Store::open(&dir.0).unwrap();
    let parent = tasks
        .create(TaskFields::new("parent", "", None, None).unwrap())
        .unwrap();
    let store = tasks.subtasks();
    let row = store.create(&parent.id, "initial").unwrap();
    let mut workers = vec![
        Worker::start(&dir.0, "rename", &parent.id, &row.id, "winner A"),
        Worker::start(&dir.0, "rename", &parent.id, &row.id, "winner B"),
    ];
    release(&mut workers);
    let results: Vec<String> = workers.into_iter().map(Worker::finish).collect();
    assert_eq!(
        results
            .iter()
            .filter(|result| result.contains("RESULT OK"))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|result| result.contains("RESULT CONFLICT"))
            .count(),
        1
    );
    assert_eq!(store.list(&parent.id).unwrap()[0].revision, 2);
}

#[test]
fn parent_delete_and_child_create_share_parent_then_sidecar_lock_order() {
    for _round in 0..8 {
        let dir = TestDir::new();
        let tasks = Store::open(&dir.0).unwrap();
        let parent = tasks
            .create(TaskFields::new("parent", "", None, None).unwrap())
            .unwrap();
        let mut workers = vec![
            Worker::start(&dir.0, "delete", &parent.id, "unused", "delete parent"),
            Worker::start(&dir.0, "create", &parent.id, "unused", "racing child"),
        ];
        release(&mut workers);
        let results: Vec<String> = workers.into_iter().map(Worker::finish).collect();
        assert_eq!(
            results
                .iter()
                .filter(|r| r.contains("RESULT DELETED"))
                .count(),
            1
        );
        assert_eq!(tasks.get(&parent.id), Err(Error::NotFound));

        let created_before_delete = results.iter().any(|r| r.contains("RESULT CREATED"));
        let rejected_after_delete = results.iter().any(|r| r.contains("RESULT PARENT_GONE"));
        assert_ne!(
            created_before_delete, rejected_after_delete,
            "results: {results:?}"
        );
        let sidecar = tasks.subtasks();
        let rows = sidecar.list(&parent.id).unwrap();
        assert_eq!(
            rows.len(),
            usize::from(created_before_delete),
            "results: {results:?}"
        );
        if rejected_after_delete {
            let before = fs::read(dir.0.join("subtasks-v1.json")).ok();
            assert_eq!(
                sidecar.create(&parent.id, "after delete"),
                Err(Error::NotFound)
            );
            assert_eq!(fs::read(dir.0.join("subtasks-v1.json")).ok(), before);
        }
    }
}
