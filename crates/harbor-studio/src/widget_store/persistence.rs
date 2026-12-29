use super::{store_path, GlassWidgetStoreData};
use harbor_app_preferences::write_atomic;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: usize = 4 * 1024 * 1024;
const TOO_LARGE: &str = "组件存档超过 4 MiB，请先备份并精简数据，原文件已保留";

#[derive(Default)]
pub(crate) struct Snapshot {
    pub data: GlassWidgetStoreData,
    pub warning: Option<String>,
    pub can_restore: bool,
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match path.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("无法检查组件存档：{error}")),
        Ok(meta) if !meta.is_file() => return Err("组件存档不是普通文件".into()),
        Ok(meta) if meta.len() > MAX_BYTES as u64 => return Err(TOO_LARGE.into()),
        _ => {}
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("无法读取组件存档：{error}"))?;
    if bytes.len() > MAX_BYTES {
        return Err(TOO_LARGE.into());
    }
    Ok(Some(bytes))
}

fn validate(data: &GlassWidgetStoreData) -> Result<(), String> {
    if let Some(snapshot) = &data.pomodoro_timer {
        snapshot.validate()?;
    }
    if let Some(snapshot) = &data.clock_timer {
        harbor_clock_widget::TimerState::restore(snapshot)?;
    }
    for records in [&data.todos, &data.countdowns, &data.habits] {
        if !records.as_array().is_some_and(|list| list.iter().all(Value::is_object)) {
            return Err("组件列表格式错误，原文件已保留".into());
        }
    }
    Ok(())
}

pub(crate) fn decode(bytes: &[u8]) -> Result<GlassWidgetStoreData, String> {
    if bytes.len() > MAX_BYTES {
        return Err("组件存档超过容量上限".into());
    }
    let data = serde_json::from_slice(bytes).map_err(|error| format!("组件存档损坏：{error}"))?;
    validate(&data)?;
    Ok(data)
}

fn read_primary(path: &Path) -> Result<(GlassWidgetStoreData, Option<Vec<u8>>), String> {
    match read_bytes(path)? {
        Some(bytes) => Ok((decode(&bytes)?, Some(bytes))),
        None if read_bytes(&path.with_extension("json.bak"))?.is_some() => {
            Err("组件主存档缺失".into())
        }
        None => Ok((GlassWidgetStoreData::default(), None)),
    }
}

pub(super) fn read_status(path: &Path) -> Snapshot {
    match read_primary(path) {
        Ok((data, _)) => Snapshot { data, ..Snapshot::default() },
        Err(error) => {
            let backup = read_bytes(&path.with_extension("json.bak"))
                .ok().flatten().and_then(|bytes| decode(&bytes).ok());
            let can_restore = backup.is_some() && read_bytes(path).is_ok();
            let mode = if backup.is_some() { "正只读显示备份" } else { "已暂停保存" };
            Snapshot {
                data: backup.unwrap_or_default(),
                warning: Some(format!("{error}，{mode}")),
                can_restore,
            }
        }
    }
}

pub(crate) fn load_status() -> Snapshot {
    store_path().as_deref().map(read_status).unwrap_or_else(|| Snapshot {
        warning: Some("LOCALAPPDATA 未设置，无法读写组件存档".into()),
        ..Snapshot::default()
    })
}

fn writer_lock(path: &Path) -> Result<File, String> {
    fs::create_dir_all(path.parent().ok_or("缺少组件存档目录")?)
        .map_err(|error| format!("无法创建组件目录：{error}"))?;
    let lock = File::options().read(true).write(true).create(true).truncate(false)
        .open(path.with_extension("json.lock"))
        .map_err(|error| format!("无法打开组件写锁：{error}"))?;
    lock.lock().map_err(|error| format!("无法锁定组件存档：{error}"))?;
    Ok(lock)
}

fn restore_in(path: &Path) -> Result<(), String> {
    let _lock = writer_lock(path)?;
    let backup = read_bytes(&path.with_extension("json.bak"))?.ok_or("备份已不存在")?;
    decode(&backup)?;
    if let Some(original) = read_bytes(path)? {
        if decode(&original).is_ok() {
            return Err("主存档已可读取，请重新加载".into());
        }
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let archive = path.with_extension(format!("json.damaged-{stamp}"));
        File::create_new(archive).and_then(|mut file| {
            file.write_all(&original)?;
            file.sync_all()
        }).map_err(|error| format!("无法保留损坏的原件：{error}"))?;
    }
    write_atomic(path, &backup)
}

pub(crate) fn restore_backup() -> Result<(), String> {
    restore_in(&store_path().ok_or("LOCALAPPDATA 未设置")?)
}

pub(super) fn update_in(
    path: &Path,
    mutate: impl FnOnce(&mut GlassWidgetStoreData) -> Result<(), String>,
) -> Result<GlassWidgetStoreData, String> {
    let _lock = writer_lock(path)?;
    let (mut data, original) = read_primary(path)?;
    mutate(&mut data)?;
    validate(&data)?;
    let payload = serde_json::to_vec(&data).map_err(|error| error.to_string())?;
    if payload.len() > MAX_BYTES {
        return Err(TOO_LARGE.into());
    }
    if let Some(bytes) = original {
        if bytes == payload {
            return Ok(data);
        }
        write_atomic(&path.with_extension("json.bak"), &bytes)
            .map_err(|error| format!("组件备份失败，原件未改动：{error}"))?;
    }
    write_atomic(path, &payload).map_err(|error| format!("保存组件存档失败：{error}"))?;
    Ok(data)
}

fn apply_patch(data: &mut GlassWidgetStoreData, patch: &Value, base: &Value) -> Result<(), String> {
    let mut current = serde_json::to_value(&*data).map_err(|error| error.to_string())?;
    let changes = patch.as_object().filter(|fields| !fields.is_empty()).ok_or("缺少组件更改")?;
    for (key, next) in changes {
        if !matches!(key.as_str(), "countdowns" | "habits" | "calendarNotes"
            | "weatherCity" | "weatherLat" | "weatherLon" | "clockStyle"
            | "spectrumStyle" | "momentPhotos") {
            return Err("不支持的组件字段".into());
        }
        let expected = base.get(key).ok_or("缺少组件原始值，请重新加载")?;
        let same = |value: &Value| current[key] == *value
            || (current[key].is_number() && current[key].as_f64() == value.as_f64());
        if !same(expected) && !same(next) {
            return Err("另一个窗口已修改同一项，草稿保留在本窗口，请核对后重新加载".into());
        }
        current[key] = next.clone();
    }
    *data = serde_json::from_value(current).map_err(|error| format!("组件字段格式错误：{error}"))?;
    Ok(())
}

pub(crate) fn save_patch(patch: &Value, base: &Value) -> Result<(), String> {
    update_in(&store_path().ok_or("LOCALAPPDATA 未设置")?, |data| apply_patch(data, patch, base))?;
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    pub(in crate::widget_store) fn isolated(check: impl FnOnce(&Path)) {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("harbor-widget-{}-{stamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        check(&root.join(super::super::WIDGET_STORE_FILE));
        for entry in fs::read_dir(&root).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn first_launch_is_empty_and_older_records_survive_placement_writes() {
        isolated(|path| {
            let empty = read_status(path);
            assert!(empty.warning.is_none());
            assert_eq!(empty.data.todos, json!([]));
            assert_eq!(empty.data.habits, json!([]));
            assert_eq!(empty.data.countdowns, json!([]));
            let old = json!({
                "todos":[{"id":"t1","text":"整理本周工作与学习计划","done":true}],
                "momentPhotos":["family.png"], "organizerBoxes":[{"paths":["draft.txt"]}],
                "laterField": 42
            });
            let original = old.to_string();
            fs::write(path, &original).unwrap();
            update_in(path, |data| {
                data.placements.entry("clock".into()).or_default().x = Some(10);
                Ok(())
            }).unwrap();
            let data = read_status(path).data;
            assert_eq!(data.todos, old["todos"]);
            assert_eq!(data.moment_photos, ["family.png"]);
            assert_eq!(data.organizer_boxes[0].paths, ["draft.txt"]);
            assert_eq!(data.extra["laterField"], 42);
            assert_eq!(fs::read_to_string(path.with_extension("json.bak")).unwrap(), original);
        });
    }

    #[test]
    fn damaged_or_missing_primary_requires_explicit_restore_and_retains_original() {
        isolated(|path| {
            let backup = path.with_extension("json.bak");
            let good = br#"{"momentPhotos":["old.png"]}"#;
            fs::write(&backup, good).unwrap();
            for damaged in [None, Some("{\"todos\":"), Some("{\"habits\":null}")] {
                if let Some(raw) = damaged {
                    fs::write(path, raw).unwrap();
                }
                let status = read_status(path);
                assert!(status.can_restore && status.warning.is_some());
                assert_eq!(status.data.moment_photos, ["old.png"]);
                assert!(update_in(path, |_| panic!("never write from fallback")).is_err());
                assert_eq!(fs::read_to_string(path).ok().as_deref(), damaged);
                restore_in(path).unwrap();
                assert_eq!(fs::read(path).unwrap(), good);
                assert_eq!(fs::read(&backup).unwrap(), good);
                assert!(restore_in(path).is_err());
                if let Some(raw) = damaged {
                    assert!(fs::read_dir(path.parent().unwrap()).unwrap().any(|entry| {
                        fs::read_to_string(entry.unwrap().path()).unwrap() == raw
                    }));
                }
            }
        });
    }

    #[test]
    fn size_limits_io_errors_and_invalid_updates_keep_last_good_copy() {
        isolated(|path| {
            let good = br#"{"todos":[{"text":"old"}]}"#;
            fs::write(path, good).unwrap();
            assert!(update_in(path, |data| {
                data.calendar_notes.insert("today".into(), "-".repeat(MAX_BYTES));
                Ok(())
            }).is_err());
            assert!(update_in(path, |data| { data.todos = Value::Null; Ok(()) }).is_err());
            let backup = path.with_extension("json.bak");
            fs::create_dir(&backup).unwrap();
            assert!(update_in(path, |data| { data.open_widgets.push("clock".into()); Ok(()) }).is_err());
            fs::remove_dir(&backup).unwrap();
            assert_eq!(fs::read(path).unwrap(), good);
            fs::write(&backup, good).unwrap();
            fs::write(path, vec![b' '; MAX_BYTES + 1]).unwrap();
            assert!(update_in(path, |_| Ok(())).is_err());
            assert!(!read_status(path).can_restore);
            assert!(restore_in(path).is_err());
            assert_eq!(fs::metadata(path).unwrap().len(), (MAX_BYTES + 1) as u64);
            assert_eq!(fs::read(backup).unwrap(), good);
        });
    }

    #[cfg(windows)]
    #[test]
    fn concurrent_snapshots_do_not_report_missing_data_during_replacement() {
        isolated(|path| {
            let save = |index: usize| update_in(path, |data| {
                data.moment_photos = vec![format!("{index}.png")];
                Ok(())
            }).unwrap();
            save(0);
            std::thread::scope(|scope| {
                let writer = scope.spawn(|| {
                    for index in 1..=24 {
                        let reader = File::open(path).unwrap();
                        save(index);
                        drop(reader);
                    }
                });
                while !writer.is_finished() {
                    let snapshot = read_status(path);
                    assert!(snapshot.warning.is_none(), "{:?}", snapshot.warning);
                    assert_eq!(snapshot.data.moment_photos.len(), 1);
                }
            });
            assert_eq!(read_status(path).data.moment_photos, ["24.png"]);
        });
    }

    #[test]
    fn concurrent_windows_merge_different_fields_reject_stale_same_field() {
        isolated(|path| {
            let base = json!({"calendarNotes":{}, "momentPhotos":[]});
            std::thread::scope(|scope| {
                for change in [json!({"calendarNotes":{"2026-12-26":"meeting"}}), json!({"momentPhotos":["new.png"]})] {
                    let initial = &base;
                    scope.spawn(move || update_in(path, |data| apply_patch(data, &change, initial)).unwrap());
                }
            });
            let stale = json!({"calendarNotes":{"2026-12-26":"stale"}});
            assert!(update_in(path, |data| apply_patch(data, &stale, &base)).is_err());
            let latest = read_status(path).data;
            assert_eq!(latest.calendar_notes["2026-12-26"], "meeting");
            assert_eq!(latest.moment_photos, ["new.png"]);
        });
    }
}
