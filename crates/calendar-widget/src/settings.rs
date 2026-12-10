//! Calendar-only fixed settings. The calendar state file is isolated from the
//! clock widget and is written only after a selected-date or position change.
use crate::Date;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

const FILE_NAME: &str = "calendar-v1.json";
const LIMIT: u64 = 16 * 1024;
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Restored {
    pub selected: Date,
    pub position: Option<(i32, i32)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Record {
    version: u32,
    year: i32,
    month: u8,
    day: u8,
    position: Option<(i32, i32)>,
}

impl Record {
    fn new(value: Restored) -> Self {
        Self {
            version: VERSION,
            year: value.selected.year,
            month: value.selected.month,
            day: value.selected.day,
            position: value.position,
        }
    }

    fn restored(&self) -> Result<Restored, String> {
        if self.version < VERSION {
            return Err(format!("尚不支持日历配置版本 {}", self.version));
        }
        let selected = Date::new(self.year, self.month, self.day)
            .ok_or_else(|| "保存的日历日期无效".to_owned())?;
        Ok(Restored {
            selected,
            position: self.position,
        })
    }
}

pub(crate) struct SettingsStore {
    dir: PathBuf,
    saved: Option<Record>,
    read_only: bool,
}

impl SettingsStore {
    pub(crate) fn config_dir() -> Result<PathBuf, String> {
        let local = std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| "找不到日历本地配置目录".to_owned())?;
        Ok(local.join("HarborDesk").join("Calendar"))
    }

    pub(crate) fn open_default() -> Result<(Self, Option<Restored>), String> {
        Self::open_at(Self::config_dir()?)
    }

    fn open_at(dir: impl Into<PathBuf>) -> Result<(Self, Option<Restored>), String> {
        let dir = dir.into();
        let target = dir.join(FILE_NAME);
        let saved = read_record(&target)?;
        let restored = saved.as_ref().map(Record::restored).transpose()?;
        let read_only = saved
            .as_ref()
            .is_some_and(|record| record.version > VERSION);
        Ok((
            Self {
                dir,
                saved,
                read_only,
            },
            restored,
        ))
    }

    /// Store the current UI selection and position only if a user action
    /// changed either value. `Ok(false)` means the persisted state was already
    /// identical and no disk write was performed.
    pub(crate) fn save_if_changed(&mut self, value: Restored) -> Result<bool, String> {
        if self.read_only {
            return Err("日历配置来自更新版本，已只读保留".into());
        }
        if !value.selected.is_valid() {
            return Err("拒绝保存无效的日历日期".into());
        }
        let next = Record::new(value);
        if self.saved.as_ref() == Some(&next) {
            return Ok(false);
        }
        fs::create_dir_all(&self.dir).map_err(|error| format!("创建日历配置目录失败：{error}"))?;
        let target = self.dir.join(FILE_NAME);
        if read_record(&target)? != self.saved {
            return Err("日历配置已被其他进程更改；原文件保持不变".into());
        }
        let bytes = serde_json::to_vec_pretty(&next).map_err(|error| error.to_string())?;
        let temporary = create_temporary(&self.dir)?;
        let (temporary_path, mut file) = temporary;
        let write_result = (|| {
            file.write_all(&bytes)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            replace_file(&temporary_path, &target)
        })();
        if let Err(error) = write_result {
            let _ = fs::remove_file(&temporary_path);
            return Err(format!("保存日历设置失败：{error}"));
        }
        self.saved = Some(next);
        Ok(true)
    }
}

fn read_record(path: &Path) -> Result<Option<Record>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取日历配置失败：{error}")),
    };
    if !meta.is_file() || meta.len() > LIMIT {
        return Err("日历配置的类型或大小不正确；原文件保持不变".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err("日历配置不是普通文件；原文件保持不变".into());
        }
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("读取日历配置失败：{error}"))?;
    if bytes.len() as u64 > LIMIT {
        return Err("日历配置超过大小上限；原文件保持不变".into());
    }
    let record: Record = serde_json::from_slice(&bytes)
        .map_err(|error| format!("日历配置无效，原文件保持不变：{error}"))?;
    record.restored()?;
    Ok(Some(record))
}

fn create_temporary(dir: &Path) -> Result<(PathBuf, File), String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    for _ in 0..128 {
        let path = dir.join(format!(
            ".calendar-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("创建临时日历配置失败：{error}")),
        }
    }
    Err("创建临时日历配置失败：文件名空间已耗尽".into())
}

#[cfg(windows)]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let from: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
    let ok = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(source, target)
}

pub(crate) fn self_check() -> Result<(), String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "harbor-calendar-self-check-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let temp_root = std::env::temp_dir();
    if !root.starts_with(&temp_root) || root == temp_root {
        return Err("日历自检临时目录校验失败".into());
    }
    fs::create_dir(&root).map_err(|error| format!("创建日历自检目录失败：{error}"))?;
    let result = (|| {
        let (mut store, restored) = SettingsStore::open_at(&root)?;
        if restored.is_some() {
            return Err("全新日历自检配置应为空".into());
        }
        let first = Restored {
            selected: Date::new(2024, 2, 29).expect("known Gregorian leap day"),
            position: Some((-1280, 240)),
        };
        if !store.save_if_changed(first)? {
            return Err("日历设置首次变更没有写入".into());
        }
        if store.save_if_changed(first)? {
            return Err("未变化的日历设置再次写盘".into());
        }
        drop(store);
        let (mut reopened, saved) = SettingsStore::open_at(&root)?;
        if saved != Some(first) {
            return Err("关闭重开后未恢复日期与位置".into());
        }
        let second = Restored {
            selected: Date::new(2025, 1, 1).expect("known Gregorian date"),
            position: first.position,
        };
        if !reopened.save_if_changed(second)? {
            return Err("日历日期变更没有保存".into());
        }
        if SettingsStore::open_at(&root)?.1 != Some(second) {
            return Err("保存后的日历日期没有正确恢复".into());
        }
        Ok(())
    })();
    let remove_result = fs::remove_dir_all(&root);
    if let Err(error) = result {
        let _ = remove_result;
        return Err(error);
    }
    remove_result.map_err(|error| format!("清理日历自检临时文件失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "harbor-calendar-settings-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let root = std::env::temp_dir();
            assert!(self.0.starts_with(&root) && self.0 != root);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample(day: u8, position: Option<(i32, i32)>) -> Restored {
        Restored {
            selected: Date::new(2024, 2, day).unwrap(),
            position,
        }
    }

    #[test]
    fn selection_and_position_restore_without_writing_on_open() {
        let temp = TempDir::new();
        let (mut store, restored) = SettingsStore::open_at(&temp.0).unwrap();
        assert_eq!(restored, None);
        assert!(!temp.0.join(FILE_NAME).exists());
        let selected = sample(29, Some((-2000, 72)));
        assert!(store.save_if_changed(selected).unwrap());
        assert_eq!(SettingsStore::open_at(&temp.0).unwrap().1, Some(selected));
    }

    #[test]
    fn unchanged_state_does_not_write_and_next_user_change_does() {
        let temp = TempDir::new();
        let (mut store, _) = SettingsStore::open_at(&temp.0).unwrap();
        let selected = sample(29, Some((20, 40)));
        assert!(store.save_if_changed(selected).unwrap());
        let before = fs::read(temp.0.join(FILE_NAME)).unwrap();
        assert!(!store.save_if_changed(selected).unwrap());
        assert_eq!(fs::read(temp.0.join(FILE_NAME)).unwrap(), before);
        let moved = Restored {
            position: Some((80, -600)),
            ..selected
        };
        assert!(store.save_if_changed(moved).unwrap());
        assert_eq!(SettingsStore::open_at(&temp.0).unwrap().1, Some(moved));
    }

    #[test]
    fn invalid_dates_and_malformed_settings_never_replace_saved_bytes() {
        let temp = TempDir::new();
        let (mut store, _) = SettingsStore::open_at(&temp.0).unwrap();
        let original = sample(29, None);
        store.save_if_changed(original).unwrap();
        let path = temp.0.join(FILE_NAME);
        let bytes = fs::read(&path).unwrap();
        let invalid = Restored {
            selected: Date {
                year: 2023,
                month: 2,
                day: 29,
            },
            position: None,
        };
        assert!(store.save_if_changed(invalid).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::write(&path, b"broken config").unwrap();
        assert!(SettingsStore::open_at(&temp.0).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken config");
    }

    #[test]
    fn persisted_date_limits_are_validated() {
        let temp = TempDir::new();
        fs::write(
            temp.0.join(FILE_NAME),
            br#"{"version":1,"year":10000,"month":1,"day":1,"position":null}"#,
        )
        .unwrap();
        assert!(SettingsStore::open_at(&temp.0).is_err());
        assert!(temp.0.join(FILE_NAME).exists());
    }

    #[test]
    fn newer_settings_are_restored_read_only_and_preserved() {
        let temp = TempDir::new();
        let path = temp.0.join(FILE_NAME);
        let bytes = br#"{"version":2,"year":2024,"month":2,"day":29,"position":[100,200],"future_field":"keep"}"#;
        fs::write(&path, bytes).unwrap();
        let (mut store, restored) = SettingsStore::open_at(&temp.0).unwrap();
        assert_eq!(
            restored,
            Some(Restored {
                selected: Date::new(2024, 2, 29).unwrap(),
                position: Some((100, 200)),
            })
        );
        assert!(store.save_if_changed(sample(28, None)).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn self_check_is_deterministic() {
        self_check().unwrap();
    }
}
