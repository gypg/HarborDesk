//! Independent versioned pomodoro persistence with conservative corruption handling.

use crate::model::{Session, Settings, Snapshot, Status};
#[cfg(test)]
use crate::Timer;
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

const FILE_NAME: &str = "pomodoro-v1.json";
const MAX_FILE_BYTES: u64 = 32 * 1024;
static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

pub fn data_directory() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|root| root.join("HarborDesk").join("Pomodoro"))
        .ok_or_else(|| "找不到有效的 LOCALAPPDATA 配置目录".into())
}

fn sidecar(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

fn read_raw(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取番茄钟记录失败：{error}")),
    };
    if !metadata.file_type().is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err("番茄钟记录的类型或大小无效；原文件保持不变".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err("番茄钟记录不能是重解析点；原文件保持不变".into());
        }
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("读取番茄钟记录失败：{error}"))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("番茄钟记录超过大小限制；原文件保持不变".into());
    }
    Ok(Some(bytes))
}

fn decode(bytes: &[u8]) -> Result<Snapshot, String> {
    let snapshot: Snapshot = serde_json::from_slice(bytes)
        .map_err(|error| format!("番茄钟记录损坏或包含未知字段：{error}"))?;
    snapshot.validate()?;
    Ok(snapshot)
}

#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    snapshot: Option<Vec<u8>>,
    pub record: Snapshot,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        if !dir.is_absolute() {
            return Err("番茄钟数据目录必须是绝对路径".into());
        }
        let raw = read_raw(&sidecar(dir))?;
        let record = raw.as_deref().map(decode).transpose()?.unwrap_or_default();
        Ok(Self {
            dir: dir.to_owned(),
            snapshot: raw,
            record,
        })
    }

    pub fn save(&mut self, next: Snapshot) -> Result<bool, String> {
        next.validate()?;
        if next == self.record {
            return Ok(false);
        }

        fs::create_dir_all(&self.dir)
            .map_err(|error| format!("创建番茄钟数据目录失败：{error}"))?;
        let target = sidecar(&self.dir);
        let actual = read_raw(&target)?;
        if actual != self.snapshot {
            return Err("番茄钟记录已被其他写入者更改；原文件保持不变".into());
        }

        let mut bytes = serde_json::to_vec_pretty(&next)
            .map_err(|error| format!("序列化番茄钟记录失败：{error}"))?;
        bytes.push(b'\n');
        let temp = write_temp(&self.dir, &bytes)?;
        if read_raw(&target)? != self.snapshot {
            let _ = fs::remove_file(&temp);
            return Err("番茄钟记录在保存时发生更改；原文件保持不变".into());
        }
        if let Err(error) = replace(&temp, &target) {
            let _ = fs::remove_file(&temp);
            return Err(format!("原子保存番茄钟记录失败：{error}"));
        }
        self.record = next;
        self.snapshot = Some(bytes);
        Ok(true)
    }
}

fn write_temp(dir: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    loop {
        let path = dir.join(format!(
            ".pomodoro-{}-{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let result = file.write_all(bytes).and_then(|()| file.sync_all());
                if let Err(error) = result {
                    let _ = fs::remove_file(&path);
                    return Err(format!("暂存番茄钟记录失败：{error}"));
                }
                return Ok(path);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("创建番茄钟暂存文件失败：{error}")),
        }
    }
}

#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    if unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}

/// Construct a model snapshot with the exact persisted v1 schema.
#[cfg(test)]
pub(crate) fn record(timer: &mut Timer, wall_now_ms: i64, monotonic_now_ms: i64) -> Snapshot {
    timer.snapshot(wall_now_ms, monotonic_now_ms)
}

/// Ensure corrupt, future-version, and unknown-field data are never overwritten.
pub fn self_check() -> Result<(), String> {
    let nonce = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "HarborPomodoroSelfCheck-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&dir).map_err(|error| format!("番茄钟存储自检初始化失败：{error}"))?;
    let result = (|| {
        let path = sidecar(&dir);
        let mut store = Store::open(&dir)?;
        if store.record != Snapshot::default() || path.exists() {
            return Err("番茄钟缺省记录自检失败".into());
        }
        let running = Snapshot {
            version: Snapshot::VERSION,
            settings: Settings::default(),
            session: Session {
                phase: crate::Phase::Focus,
                round: 1,
                completed_focus: 0,
                status: Status::Running,
                remaining_ms: 1_000_000,
                due_unix_ms: Some(900_000),
            },
        };
        if !store.save(running.clone())? {
            return Err("番茄钟首次持久化没有写入记录".into());
        }
        if Store::open(&dir)?.record != running {
            return Err("番茄钟完整记录没有往返保存".into());
        }
        for damaged in [
            br"{".as_slice(),
            br##"{"version":2,"settings":{},"session":{}}"##.as_slice(),
            br##"{"version":1,"unknown":true}"##.as_slice(),
        ] {
            fs::write(&path, damaged)
                .map_err(|error| format!("写入番茄钟存储自检样本失败：{error}"))?;
            let before =
                fs::read(&path).map_err(|error| format!("读取番茄钟存储自检样本失败：{error}"))?;
            if Store::open(&dir).is_ok() {
                return Err("番茄钟记录接受了损坏、未知版本或未知字段".into());
            }
            if fs::read(&path).ok().as_deref() != Some(before.as_slice()) {
                return Err("拒绝的番茄钟记录被意外改写".into());
            }
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "HarborPomodoroTest-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn default_is_not_eagerly_written_and_saved_schema_round_trips() {
        let temp = TempDir::new();
        let mut store = Store::open(&temp.0).unwrap();
        let path = sidecar(&temp.0);
        assert_eq!(store.record, Snapshot::default());
        assert!(!path.exists());
        let mut timer = Timer::new(Settings::default());
        timer.start_pause(100);
        let next = record(&mut timer, 1_800_000, 5_100);
        assert!(store.save(next.clone()).unwrap());
        let json = fs::read_to_string(path).unwrap();
        assert!(json.contains("\"focus_minutes\": 25"));
        assert!(json.contains("\"phase\": \"focus\""));
        assert_eq!(Store::open(&temp.0).unwrap().record, next);
    }

    #[test]
    fn corrupt_unknown_fields_and_future_version_are_preserved() {
        let temp = TempDir::new();
        let path = sidecar(&temp.0);
        for bytes in [
            br"{not-json}".as_slice(),
            br##"{"version":2,"settings":{},"session":{}}"##.as_slice(),
            br##"{"version":1,"settings":{"focus_minutes":25,"short_break_minutes":5,"long_break_minutes":15,"rounds":4,"auto_start":true,"unexpected":1},"session":{}}"##.as_slice(),
        ] {
            fs::write(&path, bytes).unwrap();
            let before = fs::read(&path).unwrap();
            assert!(Store::open(&temp.0).is_err());
            assert_eq!(fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    fn stale_store_cannot_overwrite_an_external_record_change() {
        let temp = TempDir::new();
        let mut first = Store::open(&temp.0).unwrap();
        let mut stale = Store::open(&temp.0).unwrap();
        let mut timer = Timer::new(Settings::default());
        timer.start_pause(0);
        first.save(record(&mut timer, 200_000, 100_000)).unwrap();
        let before = fs::read(sidecar(&temp.0)).unwrap();
        timer.start_pause(100_000);
        assert!(stale.save(record(&mut timer, 300_000, 100_001)).is_err());
        assert_eq!(fs::read(sidecar(&temp.0)).unwrap(), before);
    }

    #[test]
    fn store_self_check_is_independent_from_user_configuration() {
        self_check().unwrap();
    }
}
