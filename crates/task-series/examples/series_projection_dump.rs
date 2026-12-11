//! Print the production store's projected rows as JSONL for the independent
//! Python date oracle. Only writes to an explicitly named *new* fixture dir.

use harbor_task_series::{ExceptionState, Frequency, ProjectionState, SeriesStore};
use harbor_todo_core::{CivilDate, Task, TaskFields};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    io::{self, Write},
    path::PathBuf,
};

fn month_offset(anchor: CivilDate, step: i32) -> Option<(u16, u8)> {
    let index = (i32::from(anchor.year()) - 1) * 12 + i32::from(anchor.month()) - 1 + step;
    if !(0..9999 * 12).contains(&index) {
        return None;
    }
    Some(((index / 12 + 1) as u16, (index % 12 + 1) as u8))
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 1 {
        return Err("usage: series_projection_dump <new fixture directory>".into());
    }
    let dir = PathBuf::from(&args[0]);
    fs::create_dir(&dir)?;
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    let mut cases = 0;
    let mut count = 0;
    let anchors = [
        "0001-01-01",
        "1899-12-31",
        "1900-02-28",
        "1999-12-31",
        "2000-02-29",
        "2024-01-30",
        "2024-01-31",
        "2024-02-24",
        "2024-02-29",
        "2026-12-12",
        "2099-12-31",
        "2100-02-28",
        "9999-11-30",
        "9999-12-31",
    ];
    for (i, &seed) in anchors.iter().enumerate() {
        let start: CivilDate = seed.parse()?;
        let freqs = [
            (
                Frequency::Daily { interval_days: 1 },
                json!({"kind":"daily","interval_days":1}),
            ),
            (
                Frequency::Daily { interval_days: 3 },
                json!({"kind":"daily","interval_days":3}),
            ),
            (Frequency::Weekdays, json!("weekdays")),
            (
                Frequency::Weekly { interval_weeks: 1 },
                json!({"kind":"weekly","interval_weeks":1}),
            ),
            (
                Frequency::Weekly { interval_weeks: 3 },
                json!({"kind":"weekly","interval_weeks":3}),
            ),
            (Frequency::Monthly, json!("monthly")),
        ];
        for (j, (frequency, rule_json)) in freqs.into_iter().enumerate() {
            let id = format!("00000000-0000-4000-8000-{:012x}", i * 8 + j + 1);
            let source = Task {
                id: id.clone(),
                revision: 1,
                fields: TaskFields::new("synthetic", "", Some(start), None)?,
                completed: false,
                deleted: false,
                reminder_claimed_at_ms: None,
            };
            let store = SeriesStore::open(dir.join(&id))?;
            let tasks = std::slice::from_ref(&source);
            let end = if (i + j) % 3 == 1 {
                month_offset(start, 4)
                    .map(|(y, m)| CivilDate::new(y, m, 17))
                    .transpose()?
            } else {
                None
            };
            let rule = store.set_rule(&source, frequency, end, None)?;
            let mut revision = rule.revision;
            let mut exceptions = BTreeMap::new();
            // Mark one actual date done and skip one, when there are two valid
            // occurrences. Expected projection dates are independently derived
            // by the Python oracle, not copied from this preliminary lookup.
            let mut dates = Vec::new();
            for step in 0..=2 {
                if let Some((y, m)) = month_offset(start, step) {
                    dates.extend(
                        store
                            .project_month(tasks, y, m)?
                            .into_iter()
                            .map(|r| r.date),
                    );
                }
            }
            for (day, (state, word)) in dates.into_iter().take(2).zip([
                (ExceptionState::Done, "done"),
                (ExceptionState::Skip, "skip"),
            ]) {
                revision = store.set_exception(&source, day, state, revision)?.revision;
                exceptions.insert(day.as_iso(), word);
            }
            let saved = fs::read(store.path())?;
            for step in -1..=15 {
                let Some((y, m)) = month_offset(start, step) else {
                    continue;
                };
                let first = CivilDate::new(y, m, 1)?;
                let last = (28..=31)
                    .rev()
                    .find_map(|d| CivilDate::new(y, m, d).ok())
                    .unwrap();
                let actual:Vec<Value>=store.project_month(tasks,y,m)?.into_iter().map(|r|json!({
                    "date":r.date.as_iso(),"occurrence_id":r.occurrence_id,"is_anchor":r.is_anchor,
                    "state":match r.state {ProjectionState::Done=>"done",ProjectionState::Pending=>"pending"}})).collect();
                let line = json!({"case":format!("{seed}-{j}-{y:04}-{m:02}"),"rule":{"source_id":id,"start":seed,"end":end.map(|d|d.as_iso()),
                    "frequency":rule_json,"exceptions":exceptions},"window":{"from":first.as_iso(),"through":last.as_iso()},"actual":actual});
                serde_json::to_writer(&mut stdout, &line)?;
                stdout.write_all(b"\n")?;
                cases += 1;
                count += actual.len();
            }
            assert_eq!(
                fs::read(store.path())?,
                saved,
                "projection rewrote a fixture rule"
            );
        }
    }
    stdout.flush()?;
    eprintln!("SERIES_EXPORT_PASS: {cases} date windows; {count} emitted occurrence rows");
    Ok(())
}
