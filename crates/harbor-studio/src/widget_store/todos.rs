use super::{persistence, store_path, GlassWidgetStoreData};
use harbor_task_series::{Error as SeriesError, ExceptionState, Frequency, ProjectionState, SeriesRule, SeriesStore};
use harbor_todo_core::{CivilDate, Error, Query, Store, Task, TaskFields};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, BTreeSet}, fs, path::Path};

#[derive(Serialize, Deserialize)]
struct Migration {
    original: Value,
    prepared: Vec<Task>,
}

fn describe(error: Error) -> String {
    match error {
        Error::RevisionConflict { .. } | Error::NotFound => "这项待办已在其他窗口更改，请刷新后重试".into(),
        Error::LimitExceeded => "待办数量或内容超出限制，原数据已保留".into(),
        Error::InvalidInput => "请检查日期、提醒时间和标题（最长 256 字）".into(),
        Error::LockTimeout => "待办库正在写入，请稍后重试".into(),
        _ => format!("待办库读写失败，原数据已保留：{error}"),
    }
}

fn migrate(path: &Path, store: &Store, today: CivilDate) -> Result<GlassWidgetStoreData, String> {
    let snapshot = persistence::read_status(path);
    if let Some(warning) = snapshot.warning { return Err(warning); }
    if snapshot.data.todos.as_array().is_some_and(Vec::is_empty) {
        return Ok(snapshot.data);
    }
    persistence::update_in(path, |data| {
        let entries = data.todos.as_array().ok_or("旧待办格式无效")?;
        if entries.is_empty() { return Ok(()); }
        let backup = path.with_extension("todos-before-v1.json");
        let plan: Migration = match fs::symlink_metadata(&backup) {
            Ok(meta) => {
                if !meta.is_file() || meta.len() > harbor_todo_core::MAX_STORE_BYTES * 2 {
                    return Err("旧清单备份异常，已暂停迁移".into());
                }
                let raw = fs::read(&backup).map_err(|error| error.to_string())?;
                serde_json::from_slice(&raw).map_err(|_| "无法读取旧清单备份，已暂停迁移")?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut prepared = Vec::with_capacity(entries.len());
                for entry in entries {
                    let title = entry["text"].as_str().ok_or("旧待办缺少标题，已暂停迁移")?;
                    let done = entry["done"].as_bool().unwrap_or(false);
                    let fields = TaskFields::new(title, "", Some(today), None).map_err(describe)?;
                    prepared.push(Task::prepare_import(fields, done).map_err(describe)?);
                }
                let plan = Migration { original: data.todos.clone(), prepared };
                let bytes = serde_json::to_vec(&plan).map_err(|error| error.to_string())?;
                harbor_app_preferences::write_atomic(&backup, &bytes)?;
                plan
            }
            Err(error) => return Err(format!("无法检查待办备份：{error}")),
        };
        if plan.original != data.todos || entries.len() != plan.prepared.len() {
            return Err("旧清单与迁移备份不同，已保留两份数据".into());
        }
        for (entry, task) in entries.iter().zip(&plan.prepared) {
            if entry["text"] != task.fields.title || entry["done"].as_bool().unwrap_or(false) != task.completed
                || task.fields.reminder_at_ms.is_some() || !task.fields.notes.is_empty() {
                return Err("旧清单备份内容不一致，已暂停迁移".into());
            }
            if let Some(priority @ ("high" | "low")) = entry["priority"].as_str() {
                data.todo_priorities.insert(task.id.clone(), priority.into());
            }
        }
        store.import_prepared(&plan.prepared).map_err(describe)?;
        data.todos = json!([]);
        Ok(())
    })
}

pub(crate) fn list(payload: &Value) -> Result<Value, String> {
    let store = Store::open_default().map_err(describe)?;
    list_in(&store_path().ok_or("缺少组件目录")?, &store, payload)
}

fn describe_series(error: SeriesError) -> String {
    match error {
        SeriesError::RevisionConflict { .. } | SeriesError::NotFound => "重复规则已变更，请刷新后重试".into(),
        SeriesError::InvalidRule | SeriesError::InvalidDate => "请检查重复间隔、起止日期和选中的日程".into(),
        SeriesError::SourceInactive | SeriesError::SourceMissing => "请选择未完成且有日期的待办".into(),
        _ => format!("重复日程读写失败，已保留原数据：{error}"),
    }
}

fn rule_details(rule: &SeriesRule) -> Value {
    let (frequency, interval) = match rule.frequency {
        Frequency::Daily { interval_days } => ("daily", interval_days),
        Frequency::Weekdays => ("weekdays", 1),
        Frequency::Weekly { interval_weeks } => ("weekly", interval_weeks),
        Frequency::Monthly => ("monthly", 1),
    };
    json!({"frequency":frequency, "interval":interval, "end":rule.end, "revision":rule.revision.to_string()})
}

fn optional_date(payload: &Value, field: &str) -> Result<Option<CivilDate>, String> {
    match &payload[field] {
        Value::Null => Ok(None),
        Value::String(day) => day.parse().map(Some).map_err(describe),
        _ => Err("待办日期无效".into()),
    }
}

fn list_in(path: &Path, store: &Store, payload: &Value) -> Result<Value, String> {
    let today: CivilDate = text(payload, "today")?.parse().map_err(describe)?;
    let data = migrate(path, store, today)?;
    let selected = if payload["todayOnly"] == true { Some(today) } else { optional_date(payload, "occurrenceDate")? };
    let series_view = payload["seriesView"] == true;
    let tasks = store.list(Query::All).map_err(describe)?;
    let snapshot = SeriesStore::open(store.directory()).and_then(|series| series.read()).map_err(describe_series)?;
    let rules: BTreeMap<_, _> = snapshot.rules.iter().map(|rule| (rule.source_id.as_str(), rule)).collect();
    let calendar_start = optional_date(payload, "calendarStart")?;
    let mut scheduled = BTreeSet::new();
    let mut occurrences = BTreeMap::new();
    if let Some(day) = selected {
        let from = calendar_start.unwrap_or(day);
        let through = optional_date(payload, "calendarEnd")?.unwrap_or(day);
        let month = |date: CivilDate| u32::from(date.year()) * 12 + u32::from(date.month());
        if from > day || through < day || month(through) > month(from) + 2 {
            return Err("日历范围无效".into());
        }
        snapshot.visit_range(&tasks, from, through, |source, date, _, state| {
            scheduled.insert(date);
            if date == day { occurrences.insert(source.id.clone(), state); }
        }).map_err(describe_series)?;
        if calendar_start.is_some() {
            scheduled.extend(tasks.iter().filter(|task| !rules.contains_key(task.id.as_str()))
                .filter_map(|task| task.fields.due_date).filter(|date| (from..=through).contains(date)));
        }
    }
    let mut rows = Vec::with_capacity(tasks.len());
    for task in tasks {
        let rule = rules.get(task.id.as_str()).copied();
        let occurrence = occurrences.get(&task.id);
        let skipped = selected.zip(rule).is_some_and(|(day, rule)| rule.exceptions.get(&day) == Some(&ExceptionState::Skip));
        if series_view {
            if rule.is_none() && (task.completed || task.fields.due_date.is_none()) { continue; }
        } else if let Some(day) = selected {
            if rule.is_some() && occurrence.is_none() || rule.is_none() && task.fields.due_date != Some(day) { continue; }
        }
        let occurrence_date = selected.filter(|_| occurrence.is_some() || skipped);
        rows.push(json!({
            "priority": data.todo_priorities.get(&task.id).map_or("normal", String::as_str),
            "id":task.id, "revision":task.revision.to_string(), "text":task.fields.title,
            "done":occurrence.map_or(task.completed, |state| *state == ProjectionState::Done),
            "dueDate":task.fields.due_date, "reminderAtMs":task.fields.reminder_at_ms,
            "occurrenceDate":occurrence_date, "skipped":skipped, "rule":rule.map(rule_details),
            "sourceDone":task.completed,
            "claimed":task.reminder_claimed_at_ms.is_some(),
        }));
    }
    if calendar_start.is_some() { return Ok(json!({"rows":rows, "scheduled":scheduled})); }
    Ok(Value::Array(rows))
}

fn text<'a>(payload: &'a Value, field: &str) -> Result<&'a str, String> {
    payload[field].as_str().ok_or_else(|| format!("缺少待办参数：{field}"))
}

fn revision(payload: &Value) -> Result<u64, String> {
    text(payload, "revision")?.parse().map_err(|_| "待办版本无效".into())
}

pub(crate) fn edit(payload: &Value) -> Result<Value, String> {
    edit_in(&Store::open_default().map_err(describe)?, payload)
}

fn edit_series(store: &Store, task: &Task, operation: &str, payload: &Value) -> Result<(), String> {
    let series = SeriesStore::open(store.directory()).map_err(describe_series)?;
    let expected = match &payload["ruleRevision"] {
        Value::Null => None,
        value => Some(value.as_str().and_then(|raw| raw.parse::<u64>().ok()).ok_or("重复规则版本无效")?),
    };
    if operation == "setRule" {
        let interval = || payload["interval"].as_u64().and_then(|value| u16::try_from(value).ok())
            .filter(|value| *value > 0).ok_or("重复间隔需在 1 到 65535 之间");
        let frequency = match text(payload, "frequency")? {
            "daily" => Frequency::Daily { interval_days: interval()? },
            "weekdays" => Frequency::Weekdays,
            "weekly" => Frequency::Weekly { interval_weeks: interval()? },
            "monthly" => Frequency::Monthly,
            _ => return Err("未知重复频率".into()),
        };
        series.set_rule(task, frequency, optional_date(payload, "end")?, expected).map_err(describe_series)?;
        return Ok(());
    }
    let revision = expected.ok_or("缺少重复规则版本")?;
    if operation == "removeRule" {
        return series.remove_rule(task, revision).map_err(describe_series);
    }
    let day = optional_date(payload, "occurrenceDate")?.ok_or("请选择日期")?;
    match text(payload, "state")? {
        "done" => series.set_exception(task, day, ExceptionState::Done, revision),
        "skip" => series.set_exception(task, day, ExceptionState::Skip, revision),
        "pending" => series.clear_exception(task, day, revision),
        _ => return Err("未知日程状态".into()),
    }.map_err(describe_series)?;
    Ok(())
}

fn edit_in(store: &Store, payload: &Value) -> Result<Value, String> {
    let operation = text(payload, "operation")?;
    let date = || optional_date(payload, "dueDate");
    if operation == "add" {
        let fields = TaskFields::new(text(payload, "text")?.trim(), "", date()?, None).map_err(describe)?;
        let task = store.create(fields).map_err(describe)?;
        return Ok(json!({"id":task.id}));
    }
    if operation == "clearDone" {
        let mut rows = Vec::new();
        for row in payload["rows"].as_array().ok_or("缺少已完成清单")? {
            rows.push((text(row, "id")?.to_owned(), revision(row)?));
        }
        store.delete_completed(&rows).map_err(describe)?;
        return Ok(Value::Null);
    }
    let id = text(payload, "id")?;
    let mut task = store.get(id).map_err(describe)?;
    if task.deleted || task.revision != revision(payload)? {
        return Err("待办已变更，请刷新后重试".into());
    }
    let children = store.subtasks();
    let completed = || payload["done"].as_bool().ok_or("缺少完成状态");
    match operation {
        "setRule" | "removeRule" | "setOccurrence" => edit_series(store, &task, operation, payload)?,
        "update" => {
            task.fields.title = text(payload, "text")?.trim().into();
            let due = date()?;
            if due != task.fields.due_date {
                let rules = SeriesStore::open(store.directory()).and_then(|series| series.read()).map_err(describe_series)?;
                if let Some(rule) = rules.rules.iter().find(|rule| rule.source_id == id) {
                    if due.is_none_or(|start| rule.end.is_some_and(|end| start > end)) {
                        return Err("重复日程需要起始日期，且不能晚于截止日期".into());
                    }
                }
            }
            task.fields.due_date = due;
            task.fields.reminder_at_ms = match &payload["reminderAtMs"] {
                Value::Null => None,
                value => Some(value.as_i64().ok_or("提醒时间无效")?),
            };
            store.update(id, task.revision, task.fields).map_err(describe)?;
        }
        "complete" => { store.set_completed(id, task.revision, completed()?).map_err(describe)?; }
        "delete" => { store.delete(id, task.revision).map_err(describe)?; }
        "priority" => {
            let path = store_path().ok_or("缺少组件目录")?;
            persistence::update_in(&path, |data| {
                let previous = data.todo_priorities.get(id).map_or("normal", String::as_str);
                if previous != text(payload, "previous")? { return Err("优先级已更改，请刷新后重试".into()); }
                match previous {
                    "normal" => data.todo_priorities.insert(id.into(), "high".into()),
                    "high" => data.todo_priorities.insert(id.into(), "low".into()),
                    _ => data.todo_priorities.remove(id),
                };
                Ok(())
            })?;
        }
        "children" | "addChild" | "checkChild" | "removeChild" => {
            let child = &payload["child"];
            match operation {
                "addChild" => { children.create(id, text(payload, "text")?.trim()).map_err(describe)?; }
                "checkChild" => {
                    children.set_completed(id, text(child, "id")?, revision(child)?, completed()?).map_err(describe)?;
                }
                "removeChild" => { children.remove(id, text(child, "id")?, revision(child)?).map_err(describe)?; }
                _ => {}
            }
            let items: Vec<_> = children.list(id).map_err(describe)?.into_iter().map(|item| json!({
                "id":item.id,"revision":item.revision.to_string(),"text":item.title,"done":item.completed,
            })).collect();
            return Ok(Value::Array(items));
        }
        _ => return Err("未知待办操作".into()),
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use persistence::tests::isolated;

    #[test]
    fn legacy_import_retries_after_interruption_without_duplicating_or_reviving() {
        isolated(|path| {
            let store = Store::open(path.parent().unwrap()).unwrap();
            let legacy = json!({"todos":[
                {"id":"t0","text":"整理本周工作与学习计划","done":true,"priority":"high"},
                {"id":"t1","text":"整理本周工作与学习计划","done":false,"priority":"low"}
            ],"calendarNotes":{"2026-12-31":"保留"}});
            let original = serde_json::to_vec(&legacy).unwrap();
            fs::write(path, &original).unwrap();
            fs::create_dir(path.with_extension("json.bak")).unwrap();
            let query = json!({"today":"2026-12-31","todayOnly":true});
            assert!(list_in(path, &store, &query).is_err());
            assert_eq!(fs::read(path).unwrap(), original);
            fs::remove_dir(path.with_extension("json.bak")).unwrap();
            let tasks = store.list(Query::All).unwrap();
            assert_eq!(tasks.len(), 2);
            let removed = tasks.iter().find(|task| !task.completed).unwrap();
            store.delete(&removed.id, removed.revision).unwrap();
            let next = json!({"today":"2027-01-01","todayOnly":true});
            assert_eq!(list_in(path, &store, &next).unwrap(), json!([]));
            let result = list_in(path, &store, &query).unwrap();
            assert_eq!(result.as_array().unwrap().len(), 1);
            assert_eq!(result[0]["priority"], "high");
            assert_eq!(result[0]["done"], true);
            assert_eq!(store.list(Query::Deleted).unwrap().len(), 1);
            let data = persistence::read_status(path).data;
            assert_eq!(data.todos, json!([]));
            assert_eq!(data.calendar_notes["2026-12-31"], "保留");
            let plan: Migration = serde_json::from_slice(&fs::read(path.with_extension("todos-before-v1.json")).unwrap()).unwrap();
            assert_eq!(plan.original, legacy["todos"]);
        });
    }

    #[test]
    fn invalid_legacy_rows_and_broken_backups_do_not_replace_data() {
        isolated(|path| {
            let store = Store::open(path.parent().unwrap()).unwrap();
            let today = "2026-12-31".parse().unwrap();
            for title in [" ".to_owned(), "长".repeat(257)] {
                let raw = json!({"todos":[{"text":"正常"},{"text":title}]}).to_string();
                fs::write(path, &raw).unwrap();
                assert!(migrate(path, &store, today).is_err());
                assert_eq!(fs::read_to_string(path).unwrap(), raw);
            }
            fs::write(path.with_extension("todos-before-v1.json"), b"{").unwrap();
            fs::write(path, br#"{"todos":[{"text":"ok"}]}"#).unwrap();
            assert!(migrate(path, &store, today).is_err());
            assert!(store.list(Query::All).unwrap().is_empty());
        });
    }

    #[test]
    fn calendar_today_and_all_share_revisions_subtasks_and_one_reminder() {
        isolated(|path| {
            let store = Store::open(path.parent().unwrap()).unwrap();
            let day = "2028-02-29";
            let today = json!({"today":day,"todayOnly":true});
            let all = json!({"today":day});
            let old = store.create(TaskFields::new("甲", "原生备注", None, None).unwrap()).unwrap();
            assert_eq!(list_in(path, &store, &today).unwrap(), json!([]));
            assert_eq!(list_in(path, &store, &all).unwrap()[0]["id"], old.id);
            let schedule = json!({"operation":"update","text":"新标题","id":old.id,"revision":"1","dueDate":day,"reminderAtMs":17});
            edit_in(&store, &schedule).unwrap();
            assert!(edit_in(&store, &schedule).is_err());
            let task = &list_in(path, &store, &today).unwrap()[0];
            assert_eq!(task["text"], "新标题");
            assert_eq!(task["dueDate"], day);
            let calendar = store.list(Query::Date(day.parse().unwrap())).unwrap();
            assert_eq!(task["id"], calendar[0].id);
            assert_eq!(calendar[0].fields.notes, "原生备注");
            let children = edit_in(&store, &json!({"operation":"addChild","id":old.id,"revision":"2","text":"步骤"})).unwrap();
            let done = json!({"operation":"checkChild","id":old.id,"revision":"2","child":children[0],"done":true});
            assert_eq!(edit_in(&store, &done).unwrap()[0]["done"], true);
            assert!(edit_in(&store, &done).is_err());
            drop(store);
            let reopened = Store::open(path.parent().unwrap()).unwrap();
            assert_eq!(reopened.claim_due(17).unwrap().items.len(), 1);
            assert!(reopened.claim_due(18).unwrap().items.is_empty());
        });
    }

    #[test]
    fn calendar_and_today_toggle_only_the_selected_leap_day() {
        isolated(|path| {
            let store = Store::open(path.parent().unwrap()).unwrap();
            let create = json!({"operation":"add","text":"月末对账","dueDate":"2028-01-31"});
            let source = edit_in(&store, &create).unwrap();
            let rule = json!({"operation":"setRule","id":source["id"],"revision":"1","frequency":"monthly","end":"2028-03-31"});
            edit_in(&store, &rule).unwrap();
            assert!(edit_in(&store, &rule).is_err());
            let anchor = json!({"today":"2028-01-31","todayOnly":true});
            assert_eq!(list_in(path, &store, &anchor).unwrap().as_array().unwrap().len(), 1);
            let today = json!({"today":"2028-02-29","todayOnly":true});
            let calendar = json!({"today":"2028-02-29","occurrenceDate":"2028-02-29","calendarStart":"2028-01-31","calendarEnd":"2028-03-12"});
            let month = list_in(path, &store, &calendar).unwrap();
            assert_eq!(month["scheduled"], json!(["2028-01-31","2028-02-29"]));
            assert_eq!(month["rows"], list_in(path, &store, &today).unwrap());
            let mut toggle = json!({"operation":"setOccurrence","id":source["id"],"revision":"1",
                "ruleRevision":month["rows"][0]["rule"]["revision"],"occurrenceDate":"2028-02-29","state":"done"});
            edit_in(&store, &toggle).unwrap();
            assert!(edit_in(&store, &toggle).is_err());
            let leap = list_in(path, &store, &today).unwrap();
            assert_eq!(leap[0]["done"], true);
            assert_eq!(leap[0]["occurrenceDate"], "2028-02-29");
            assert_eq!(leap[0]["dueDate"], "2028-01-31");
            assert_eq!(list_in(path, &store, &anchor).unwrap()[0]["done"], false);
            let all = list_in(path, &store, &json!({"today":"2028-02-29"})).unwrap();
            assert_eq!(all.as_array().unwrap().len(), 1);
            assert_eq!(all[0]["done"], false);
            toggle["state"] = json!("skip");
            toggle["ruleRevision"] = leap[0]["rule"]["revision"].clone();
            edit_in(&store, &toggle).unwrap();
            assert_eq!(list_in(path, &store, &today).unwrap(), json!([]));
            assert_eq!(list_in(path, &store, &calendar).unwrap()["scheduled"], json!(["2028-01-31"]));
            let series = list_in(path, &store, &json!({"today":"2028-02-29","seriesView":true,"occurrenceDate":"2028-02-29"})).unwrap();
            assert_eq!(series[0]["skipped"], true);
            toggle["state"] = json!("pending");
            toggle["ruleRevision"] = series[0]["rule"]["revision"].clone();
            edit_in(&store, &toggle).unwrap();
            assert_eq!(list_in(path, &store, &today).unwrap()[0]["done"], false);
            assert_eq!(list_in(path, &store, &json!({"today":"2028-04-30","todayOnly":true})).unwrap(), json!([]));
        });
    }

    #[test]
    fn recurring_rules_round_trip_native_intervals_and_guard_source_changes() {
        isolated(|path| {
            let store = Store::open(path.parent().unwrap()).unwrap();
            let task = store.create(TaskFields::new("复盘", "", Some("2026-12-28".parse().unwrap()), None).unwrap()).unwrap();
            let series = SeriesStore::open(store.directory()).unwrap();
            let native = series.set_rule(&task, Frequency::Weekly { interval_weeks: 2 }, None, None).unwrap();
            let rows = list_in(path, &store, &json!({"today":"2027-01-11","todayOnly":true})).unwrap();
            assert_eq!(rows[0]["rule"]["interval"], 2);
            assert_eq!(rows[0]["rule"]["frequency"], "weekly");
            assert_eq!(list_in(path, &store, &json!({"today":"2027-01-04","todayOnly":true})).unwrap(), json!([]));
            let mut change = json!({"operation":"setRule","id":task.id,"revision":"1","frequency":"weekdays","ruleRevision":native.revision.to_string()});
            edit_in(&store, &change).unwrap();
            assert_eq!(series.read().unwrap().rules[0].frequency, Frequency::Weekdays);
            let update = json!({"operation":"update","id":task.id,"revision":"1","text":"复盘","dueDate":null});
            assert!(edit_in(&store, &update).is_err());
            change["operation"] = json!("removeRule");
            assert!(edit_in(&store, &change).is_err());
            change["ruleRevision"] = json!(series.read().unwrap().rules[0].revision.to_string());
            edit_in(&store, &change).unwrap();
            assert!(series.read().unwrap().rules.is_empty());
            assert_eq!(store.get(&task.id).unwrap(), task);
        });
    }

    #[test]
    fn clear_done_is_atomic_and_scoped_to_selected_rows() {
        isolated(|path| {
            let store = Store::open(path.parent().unwrap()).unwrap();
            let mut rows = Vec::new();
            for title in ["第一条", "第二条", "其他日期"] {
                let created = edit_in(&store, &json!({"operation":"add","text":title})).unwrap();
                edit_in(&store, &json!({"operation":"complete","id":created["id"],"revision":"1","done":true})).unwrap();
                rows.push(json!({"id":created["id"],"revision":"2"}));
            }
            let mut clear = json!({"operation":"clearDone","rows":&rows[..2]});
            clear["rows"][1]["revision"] = json!("1");
            assert!(edit_in(&store, &clear).is_err());
            assert_eq!(store.list(Query::All).unwrap().len(), 3);
            clear["rows"][1]["revision"] = json!("2");
            edit_in(&store, &clear).unwrap();
            assert_eq!(store.list(Query::All).unwrap().len(), 1);
            assert_eq!(store.list(Query::Deleted).unwrap().len(), 2);
        });
    }
}
