//! Built only against the unchanged product50-5 todo-core in the QA copy.
use harbor_todo_core::{Query, Store, TaskFields};
use std::path::PathBuf;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let root = PathBuf::from(&args[2]);
    assert!(root.is_absolute());
    let store = Store::open(root.join("HarborDesk/Todo")).unwrap();
    match args[1].as_str() {
        "probe" => {
            let task = store
                .create(TaskFields::new("原问题领取后退出", "", None, Some(1)).unwrap())
                .unwrap();
            assert_eq!(store.claim_due(100).unwrap().items.len(), 1);
            let reopened = Store::open(root.join("HarborDesk/Todo")).unwrap();
            assert!(reopened.claim_due(1000).unwrap().items.is_empty());
            let value: serde_json::Value = serde_json::from_slice(
                &std::fs::read(root.join("HarborDesk/Todo/tasks-v1.json")).unwrap(),
            )
            .unwrap();
            assert!(value.get("deliveries").is_none());
            assert_eq!(value["tasks"][0]["reminder_claimed_at_ms"], 100);
            println!(
                "{}",
                serde_json::json!({"problem_reproduced":true,"uuid":task.id,"claim_count":1,"reopen_claim_count":0,"outbox":false,"ack":false})
            );
        }
        "read" => println!(
            "{}",
            serde_json::to_string(&store.list(Query::All).unwrap()).unwrap()
        ),
        "reject-new" => {
            assert!(store.list(Query::All).is_err());
            println!("original parser rejected upgraded document without writing");
        }
        _ => panic!("explicit replay mode required"),
    }
}
