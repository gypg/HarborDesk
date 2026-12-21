use harbor_todo_core::{
    delivery::{DELIVERY_SOURCE, LEASE_MS},
    Store, TaskFields,
};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
                "d09-delivery-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )))
    }
    fn store(&self) -> Store {
        Store::open(&self.0).unwrap()
    }
}
// Preserve both successful and failed process originals for external readback.
fn fields(title: &str, at: i64) -> TaskFields {
    TaskFields::new(
        title,
        "notes",
        Some("2026-12-14".parse().unwrap()),
        Some(at),
    )
    .unwrap()
}

#[test]
fn claim_and_outbox_are_one_commit_restart_retries_and_ack_survives_clock_changes() {
    let d = Dir::new();
    let s = d.store();
    let t = s.create(fields("remind", 100)).unwrap();
    let b = s.claim_due(100).unwrap();
    assert_eq!(b.items.len(), 1);
    assert_eq!(b.items[0].revision, t.revision);
    let raw = fs::read(d.0.join("tasks-v1.json")).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(v["version"], 3);
    assert_eq!(v["tasks"][0]["reminder_claimed_at_ms"], 100);
    assert_eq!(v["deliveries"][0]["acknowledged"], false);
    let first = d
        .store()
        .lease_delivery(DELIVERY_SOURCE, 110)
        .unwrap()
        .unwrap();
    assert!(d
        .store()
        .lease_delivery(DELIVERY_SOURCE, 111)
        .unwrap()
        .is_none());
    let recovered = d
        .store()
        .lease_delivery(DELIVERY_SOURCE, 110 + LEASE_MS)
        .unwrap()
        .unwrap();
    assert_eq!(first.key, recovered.key);
    assert_ne!(first.token, recovered.token);
    assert!(!s.ack_delivery(DELIVERY_SOURCE, &first).unwrap());
    assert!(s.ack_delivery(DELIVERY_SOURCE, &recovered).unwrap());
    assert!(s.ack_delivery(DELIVERY_SOURCE, &recovered).unwrap());
    for now in [0, 100, 100_000_000] {
        assert!(d.store().claim_due(now).unwrap().items.is_empty());
        assert!(d
            .store()
            .lease_delivery(DELIVERY_SOURCE, now)
            .unwrap()
            .is_none());
    }
}

#[test]
fn rollback_export_preserves_all_task_bytes_and_upgrades_only_on_delivery() {
    let d = Dir::new();
    let s = d.store();
    let t = s.create(fields("rollback", 100)).unwrap();
    let path = d.0.join("tasks-v1.json");
    let initial: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(initial["version"], 1);
    s.claim_due(100).unwrap();
    let upgraded = fs::read(&path).unwrap();
    let v3: serde_json::Value = serde_json::from_slice(&upgraded).unwrap();
    let legacy = s.legacy_snapshot().unwrap();
    let v1: serde_json::Value = serde_json::from_slice(&legacy).unwrap();
    assert_eq!(v1["version"], 1);
    assert!(v1.get("deliveries").is_none());
    assert_eq!(v1["tasks"], v3["tasks"]);
    assert_eq!(fs::read(&path).unwrap(), upgraded);
    fs::write(&path, &legacy).unwrap();
    assert_eq!(s.get(&t.id).unwrap().id, t.id);
    assert!(s.claim_due(1000).unwrap().items.is_empty());
    // Exact original v3 restore recovers the unacknowledged delivery.
    fs::write(&path, &upgraded).unwrap();
    assert_eq!(
        s.lease_delivery(DELIVERY_SOURCE, 1000)
            .unwrap()
            .unwrap()
            .key
            .task_id,
        t.id
    );
}
#[test]
fn backward_clock_releases_unacked_lease_but_not_before_due() {
    let d = Dir::new();
    let s = d.store();
    s.create(fields("clock", 100)).unwrap();
    s.claim_due(1000).unwrap();
    let a = s.lease_delivery(DELIVERY_SOURCE, 1000).unwrap().unwrap();
    assert!(s.lease_delivery(DELIVERY_SOURCE, 99).unwrap().is_none());
    let b = s.lease_delivery(DELIVERY_SOURCE, 100).unwrap().unwrap();
    assert_eq!(a.key, b.key);
    assert!(!s.ack_delivery(DELIVERY_SOURCE, &a).unwrap());
    assert!(s.ack_delivery(DELIVERY_SOURCE, &b).unwrap());
}
#[test]
fn pending_edits_rearm_latest_revision_completion_delete_and_late_ack_are_rechecked() {
    let d = Dir::new();
    let s = d.store();
    let t = s.create(fields("old", 100)).unwrap();
    s.claim_due(200).unwrap();
    let a = s.lease_delivery(DELIVERY_SOURCE, 200).unwrap().unwrap();
    let latest = s.get(&t.id).unwrap();
    let edited = s
        .update(&t.id, latest.revision, fields("new", 100))
        .unwrap();
    assert!(!s.ack_delivery(DELIVERY_SOURCE, &a).unwrap());
    let b = s.claim_due(200).unwrap();
    assert_eq!(b.items.len(), 1);
    assert_eq!(b.items[0].revision, edited.revision);
    assert_eq!(b.items[0].title, "new");
    let a = s.lease_delivery(DELIVERY_SOURCE, 200).unwrap().unwrap();
    let t = s.get(&t.id).unwrap();
    let done = s.set_completed(&t.id, t.revision, true).unwrap();
    assert!(!s.ack_delivery(DELIVERY_SOURCE, &a).unwrap());
    s.claim_due(300).unwrap();
    assert!(s.lease_delivery(DELIVERY_SOURCE, 300).unwrap().is_none());
    s.delete(&done.id, done.revision).unwrap();
    assert!(s.claim_due(1000).unwrap().items.is_empty());
}
#[test]
fn corrupt_outbox_is_preserved_and_empty_reads_do_not_create_profile() {
    let d = Dir::new();
    let s = d.store();
    assert!(s.deliveries().unwrap().is_empty());
    assert!(s.lease_delivery(DELIVERY_SOURCE, 100).unwrap().is_none());
    assert!(!d.0.exists());
    assert!(s.lease_delivery("music", 100).is_err());
    s.create(fields("x", 10)).unwrap();
    s.claim_due(20).unwrap();
    let path = d.0.join("tasks-v1.json");
    let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    v["deliveries"][0]["key"]["revision"] = 0.into();
    let bytes = serde_json::to_vec(&v).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert!(s.claim_due(100).is_err());
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn simultaneous_processes_claim_once_and_reserve_once() {
    use std::process::{Command, Stdio};
    let d = Dir::new();
    let s = d.store();
    s.create(fields("race", 10)).unwrap();
    let mut children = vec![];
    for n in 0..2 {
        let stdout = fs::File::create(d.0.join(format!("child{n}.out"))).unwrap();
        let stderr = fs::File::create(d.0.join(format!("child{n}.err"))).unwrap();
        children.push(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "delivery_child",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("D09_DELIVERY_CHILD", &d.0)
                .env("D09_CHILD_NUMBER", n.to_string())
                .stdout(Stdio::from(stdout))
                .stderr(Stdio::from(stderr))
                .spawn()
                .unwrap(),
        );
    }
    let start = std::time::Instant::now();
    while !(0..2).all(|n| d.0.join(format!("ready{n}")).exists()) {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    fs::write(d.0.join("go"), b"go").unwrap();
    for c in &mut children {
        loop {
            if let Some(e) = c.try_wait().unwrap() {
                assert!(e.success(), "child logs at {:?}", d.0);
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    let results: Vec<serde_json::Value> = (0..2)
        .map(|n| {
            serde_json::from_slice(&fs::read(d.0.join(format!("result{n}.json"))).unwrap()).unwrap()
        })
        .collect();
    assert_eq!(
        results
            .iter()
            .map(|v| v["claimed"].as_u64().unwrap())
            .sum::<u64>(),
        1
    );
    assert_eq!(results.iter().filter(|v| v["reserved"] == true).count(), 1);
    assert_eq!(s.deliveries().unwrap().len(), 1);
}
#[test]
fn delivery_child() {
    let Some(p) = std::env::var_os("D09_DELIVERY_CHILD") else {
        return;
    };
    let p = PathBuf::from(p);
    let n = std::env::var("D09_CHILD_NUMBER").unwrap();
    fs::write(p.join(format!("ready{n}")), b"ready").unwrap();
    let start = std::time::Instant::now();
    while !p.join("go").exists() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let s = Store::open(&p).unwrap();
    let count = s.claim_due(100).unwrap().items.len();
    let reserved = s.lease_delivery(DELIVERY_SOURCE, 100).unwrap().is_some();
    fs::write(
        p.join(format!("result{n}.json")),
        serde_json::to_vec(&serde_json::json!({"claimed":count,"reserved":reserved})).unwrap(),
    )
    .unwrap();
}
