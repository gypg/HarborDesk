//! Independent calendar data and presentation records with exact-snapshot writes.
use crate::{BoardView, CalendarPreferences, CalendarTheme, Date};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

const FILE_NAME: &str = "calendar-v1.json";
const PREFERENCES_FILE_NAME: &str = "calendar-preferences-v2.json";
const LIMIT: u64 = 16 * 1024;
const VERSION: u32 = 1;
const PREFERENCES_VERSION: u32 = 2;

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
            return Err("日历配置版本无效".into());
        }
        Ok(Restored {
            selected: Date::new(self.year, self.month, self.day).ok_or("保存的日历日期无效")?,
            position: self.position,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreferencesRecord {
    version: u32,
    theme: CalendarTheme,
    view: BoardView,
    week_start: u8,
}
impl PreferencesRecord {
    fn new(value: CalendarPreferences) -> Self {
        Self {
            version: PREFERENCES_VERSION,
            theme: value.theme,
            view: value.view,
            week_start: value.theme.week_starts_on(),
        }
    }
    fn restored(&self) -> Result<CalendarPreferences, String> {
        if self.version < PREFERENCES_VERSION {
            return Err("日历外观配置版本无效".into());
        }
        if self.week_start != self.theme.week_starts_on() {
            return Err("日历外观配置的主题周起始规则不一致".into());
        }
        Ok(CalendarPreferences {
            theme: self.theme,
            view: self.view,
        })
    }
}

pub(crate) struct SettingsStore {
    dir: PathBuf,
    saved: Option<Record>,
    snapshot: Option<Vec<u8>>,
    read_only: bool,
}
pub(crate) struct PreferencesStore {
    dir: PathBuf,
    saved: Option<PreferencesRecord>,
    snapshot: Option<Vec<u8>>,
    read_only: bool,
}

impl SettingsStore {
    pub(crate) fn config_dir() -> Result<PathBuf, String> {
        let local = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("找不到日历本地配置目录")?;
        Ok(local.join("HarborDesk").join("Calendar"))
    }
    pub(crate) fn open_default() -> Result<(Self, Option<Restored>), String> {
        Self::open_at(Self::config_dir()?)
    }
    pub(crate) fn open_at(dir: impl Into<PathBuf>) -> Result<(Self, Option<Restored>), String> {
        let dir = dir.into();
        let snapshot = read_bytes(&dir.join(FILE_NAME))?;
        let saved: Option<Record> = snapshot
            .as_deref()
            .map(serde_json::from_slice)
            .transpose()
            .map_err(|e| format!("日历配置无效，原文件保持不变：{e}"))?;
        // Accept compatible fields from a future record only for readback.
        if let (Some(record), Some(bytes)) = (&saved, &snapshot) {
            if record.version == VERSION {
                let object: serde_json::Value =
                    serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
                if object.as_object().is_none_or(|o| {
                    o.keys().any(|k| {
                        !["version", "year", "month", "day", "position"].contains(&k.as_str())
                    })
                }) {
                    return Err("日历配置含未知字段，原文件保持不变".into());
                }
            }
        }
        let restored = saved.as_ref().map(Record::restored).transpose()?;
        let read_only = saved.as_ref().is_some_and(|r| r.version > VERSION);
        Ok((
            Self {
                dir,
                saved,
                snapshot,
                read_only,
            },
            restored,
        ))
    }
    pub(crate) fn save_if_changed(&mut self, value: Restored) -> Result<bool, String> {
        if self.read_only {
            return Err("日历配置来自更新版本，已只读保留".into());
        }
        if !value.selected.is_valid() {
            return Err("拒绝保存无效的日历日期".into());
        }
        let next = Record::new(value);
        let changed = self.saved.as_ref() != Some(&next);
        let bytes = save_record(
            &self.dir,
            FILE_NAME,
            self.snapshot.as_deref(),
            &next,
            changed,
        )?;
        if let Some(bytes) = bytes {
            self.snapshot = Some(bytes);
            self.saved = Some(next);
        }
        Ok(changed)
    }
}
impl PreferencesStore {
    pub(crate) fn open_default() -> Result<(Self, Option<CalendarPreferences>), String> {
        Self::open_at(SettingsStore::config_dir()?)
    }
    pub(crate) fn open_at(
        dir: impl Into<PathBuf>,
    ) -> Result<(Self, Option<CalendarPreferences>), String> {
        let dir = dir.into();
        let snapshot = read_bytes(&dir.join(PREFERENCES_FILE_NAME))?;
        let saved: Option<PreferencesRecord> = snapshot
            .as_deref()
            .map(serde_json::from_slice)
            .transpose()
            .map_err(|e| format!("日历外观配置无效，原文件保持不变：{e}"))?;
        let restored = saved
            .as_ref()
            .map(PreferencesRecord::restored)
            .transpose()?;
        let read_only = saved
            .as_ref()
            .is_some_and(|r| r.version > PREFERENCES_VERSION);
        Ok((
            Self {
                dir,
                saved,
                snapshot,
                read_only,
            },
            restored,
        ))
    }
    pub(crate) fn save_if_changed(&mut self, value: CalendarPreferences) -> Result<bool, String> {
        if self.read_only {
            return Err("日历外观配置来自更新版本，已只读保留".into());
        }
        let next = PreferencesRecord::new(value);
        let changed = self.saved.as_ref() != Some(&next);
        let bytes = save_record(
            &self.dir,
            PREFERENCES_FILE_NAME,
            self.snapshot.as_deref(),
            &next,
            changed,
        )?;
        if let Some(bytes) = bytes {
            self.snapshot = Some(bytes);
            self.saved = Some(next);
        }
        Ok(changed)
    }
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读取日历配置失败：{e}")),
    };
    if !meta.is_file() || meta.len() > LIMIT || meta.file_type().is_symlink() {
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
        .map_err(|e| format!("读取日历配置失败：{e}"))?;
    if bytes.len() as u64 > LIMIT {
        return Err("日历配置超过大小上限".into());
    }
    Ok(Some(bytes))
}

// Persistent OS lock: the handle's close/process exit releases it, including
// crash recovery. The two independent files serialize only during commits.
struct WriterLock(File);
impl WriterLock {
    fn acquire(dir: &Path) -> Result<Self, String> {
        let path = dir.join(".calendar.writer");
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
            options.share_mode(FILE_SHARE_READ);
            let until = std::time::Instant::now() + std::time::Duration::from_millis(300);
            loop {
                match options.open(&path) {
                    Ok(file) => return Ok(Self(file)),
                    Err(e)
                        if matches!(e.raw_os_error(), Some(32 | 33))
                            && std::time::Instant::now() < until =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(5))
                    }
                    Err(e) => return Err(format!("锁定日历配置失败：{e}")),
                }
            }
        }
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let file = options.open(path).map_err(|e| e.to_string())?;
            let result = unsafe { unix_lock::flock(file.as_raw_fd(), 2 | 4) };
            if result != 0 {
                return Err("日历配置正在由其他进程写入".into());
            }
            Ok(Self(file))
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = options;
            Err("平台不支持配置互斥锁".into())
        }
    }
}
impl Drop for WriterLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            unsafe {
                unix_lock::flock(self.0.as_raw_fd(), 8);
            }
        }
        // Retain the Windows handle until the guard leaves scope.
        let _ = &self.0;
    }
}
#[cfg(unix)]
mod unix_lock {
    unsafe extern "C" {
        pub fn flock(fd: std::ffi::c_int, operation: std::ffi::c_int) -> std::ffi::c_int;
    }
}

fn save_record(
    dir: &Path,
    name: &str,
    expected: Option<&[u8]>,
    next: &impl Serialize,
    changed: bool,
) -> Result<Option<Vec<u8>>, String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建日历配置目录失败：{e}"))?;
    let _lock = WriterLock::acquire(dir)?;
    let target = dir.join(name);
    if read_bytes(&target)?.as_deref() != expected {
        return Err("日历配置已被其他进程更改；原文件保持不变".into());
    }
    if !changed {
        return Ok(None);
    }
    let mut bytes = serde_json::to_vec_pretty(next).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    let (temporary, mut file) = create_temporary(dir)?;
    let result = (|| {
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        // Check the exact bytes once more after syncing, including unknown
        // fields, deletion, whitespace-only edits and empty damaged records.
        if read_bytes(&target)?.as_deref() != expected {
            return Err("日历配置在提交前发生变化；原文件保持不变".into());
        }
        replace_file(&temporary, &target).map_err(|e| format!("提交日历配置失败：{e}"))
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(temporary);
        return Err(e);
    }
    Ok(Some(bytes))
}
fn create_temporary(dir: &Path) -> Result<(PathBuf, File), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for attempt in 0..128 {
        let path = dir.join(format!(
            ".calendar-{attempt}-{}-{nonce}.tmp",
            std::process::id()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("创建临时日历配置失败：{e}")),
        }
    }
    Err("日历配置临时文件名耗尽".into())
}
#[cfg(windows)]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let from: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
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
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(source, target)
}

pub(crate) fn self_check() -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "harbor-calendar-self-check-{}-{}",
        std::process::id(),
        nonce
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
        let (mut preferences, restored_preferences) = PreferencesStore::open_at(&root)?;
        if restored_preferences.is_some() {
            return Err("全新日历外观自检配置应为空".into());
        }
        let chosen = CalendarPreferences {
            theme: CalendarTheme::Split,
            view: BoardView::Week,
        };
        if !preferences.save_if_changed(chosen)? {
            return Err("日历外观首次变更没有写入".into());
        }
        if PreferencesStore::open_at(&root)?.1 != Some(chosen) {
            return Err("保存后的日历外观没有正确恢复".into());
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

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "harbor-calendar-settings-test-{}-{}",
                std::process::id(),
                nonce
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
    fn preferences_are_independent_from_v1_selection_and_position() {
        let temp = TempDir::new();
        let old = sample(29, Some((12, 34)));
        let (mut legacy, _) = SettingsStore::open_at(&temp.0).unwrap();
        legacy.save_if_changed(old).unwrap();
        let old_bytes = fs::read(temp.0.join(FILE_NAME)).unwrap();

        let chosen = CalendarPreferences {
            theme: CalendarTheme::Island,
            view: BoardView::Month,
        };
        let (mut preferences, _) = PreferencesStore::open_at(&temp.0).unwrap();
        assert!(preferences.save_if_changed(chosen).unwrap());
        assert_eq!(SettingsStore::open_at(&temp.0).unwrap().1, Some(old));
        assert_eq!(fs::read(temp.0.join(FILE_NAME)).unwrap(), old_bytes);
        assert_eq!(PreferencesStore::open_at(&temp.0).unwrap().1, Some(chosen));
    }

    #[test]
    fn future_or_corrupt_preferences_are_never_replaced() {
        let temp = TempDir::new();
        let path = temp.0.join(PREFERENCES_FILE_NAME);
        let future = br#"{"version":3,"theme":"grid","view":"day","week_start":0}"#;
        fs::write(&path, future).unwrap();
        let (mut store, restored) = PreferencesStore::open_at(&temp.0).unwrap();
        assert_eq!(
            restored,
            Some(CalendarPreferences {
                theme: CalendarTheme::Grid,
                view: BoardView::Day,
            })
        );
        assert!(store
            .save_if_changed(CalendarPreferences::default())
            .is_err());
        assert_eq!(fs::read(&path).unwrap(), future);

        fs::write(&path, b"broken preferences").unwrap();
        assert!(PreferencesStore::open_at(&temp.0).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken preferences");
    }

    #[test]
    fn stale_preference_snapshot_rejects_concurrent_old_writer() {
        let temp = TempDir::new();
        let (mut first, _) = PreferencesStore::open_at(&temp.0).unwrap();
        let (mut stale, _) = PreferencesStore::open_at(&temp.0).unwrap();
        let first_value = CalendarPreferences {
            theme: CalendarTheme::Countdown,
            view: BoardView::Day,
        };
        assert!(first.save_if_changed(first_value).unwrap());
        assert!(stale
            .save_if_changed(CalendarPreferences {
                theme: CalendarTheme::Remaining,
                view: BoardView::All,
            })
            .is_err());
        assert_eq!(
            PreferencesStore::open_at(&temp.0).unwrap().1,
            Some(first_value)
        );
    }

    #[test]
    fn self_check_is_deterministic() {
        self_check().unwrap();
    }

    #[test]
    fn every_theme_view_combination_survives_close_and_reopen() {
        let temp = TempDir::new();
        let (mut store, _) = PreferencesStore::open_at(&temp.0).unwrap();
        for theme in CalendarTheme::ALL {
            for view in BoardView::ALL {
                let value = CalendarPreferences { theme, view };
                store.save_if_changed(value).unwrap();
                assert_eq!(PreferencesStore::open_at(&temp.0).unwrap().1, Some(value));
            }
        }
        assert!(!temp.0.join(FILE_NAME).exists());
    }

    #[test]
    fn unknown_fields_empty_records_and_invalid_week_origin_are_protected() {
        let temp = TempDir::new();
        for bytes in [
            b"".as_slice(),
            b"{}",
            b"null",
            br#"{"version":2,"theme":"island","view":"week","week_start":0}"#,
            br#"{"version":2,"theme":"grid","view":"day","week_start":0,"extra":1}"#,
            br#"{"version":38,"theme":"future","new_data":[1,2]}"#,
        ] {
            fs::write(temp.0.join(PREFERENCES_FILE_NAME), bytes).unwrap();
            assert!(PreferencesStore::open_at(&temp.0).is_err());
            assert_eq!(fs::read(temp.0.join(PREFERENCES_FILE_NAME)).unwrap(), bytes);
        }
        fs::write(
            temp.0.join(FILE_NAME),
            br#"{"version":1,"year":2024,"month":2,"day":29,"position":null,"extra":1}"#,
        )
        .unwrap();
        assert!(SettingsStore::open_at(&temp.0).is_err());
    }

    #[test]
    fn byte_edits_deletion_and_corruption_reject_even_unchanged_saves() {
        let temp = TempDir::new();
        let value = CalendarPreferences::default();
        let (mut prefs, _) = PreferencesStore::open_at(&temp.0).unwrap();
        prefs.save_if_changed(value).unwrap();
        let path = temp.0.join(PREFERENCES_FILE_NAME);
        let old = fs::read(&path).unwrap();
        let mut edited = old.clone();
        edited.push(b' ');
        fs::write(&path, &edited).unwrap();
        assert!(prefs.save_if_changed(value).is_err());
        assert_eq!(fs::read(&path).unwrap(), edited);
        fs::remove_file(&path).unwrap();
        assert!(prefs.save_if_changed(value).is_err());
        assert!(!path.exists());
        fs::write(&path, b"").unwrap();
        assert!(prefs.save_if_changed(value).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"");
        let (mut legacy, _) = SettingsStore::open_at(&temp.0).unwrap();
        legacy.save_if_changed(sample(29, None)).unwrap();
        let old = fs::read(temp.0.join(FILE_NAME)).unwrap();
        let mut edited = old;
        edited.push(b' ');
        fs::write(temp.0.join(FILE_NAME), &edited).unwrap();
        assert!(legacy.save_if_changed(sample(28, None)).is_err());
        assert_eq!(fs::read(temp.0.join(FILE_NAME)).unwrap(), edited);
    }

    #[test]
    fn simultaneous_stale_writers_have_one_winner_per_independent_record() {
        let temp = TempDir::new();
        let (mut a, _) = PreferencesStore::open_at(&temp.0).unwrap();
        let (mut b, _) = PreferencesStore::open_at(&temp.0).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let second = barrier.clone();
        let first = std::thread::spawn(move || {
            barrier.wait();
            a.save_if_changed(CalendarPreferences {
                theme: CalendarTheme::Tile,
                view: BoardView::Day,
            })
        });
        let second = std::thread::spawn(move || {
            second.wait();
            b.save_if_changed(CalendarPreferences {
                theme: CalendarTheme::Island,
                view: BoardView::Month,
            })
        });
        let results = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let (mut a, _) = SettingsStore::open_at(&temp.0).unwrap();
        let (mut b, _) = SettingsStore::open_at(&temp.0).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let second = barrier.clone();
        let first = std::thread::spawn(move || {
            barrier.wait();
            a.save_if_changed(sample(28, None))
        });
        let second = std::thread::spawn(move || {
            second.wait();
            b.save_if_changed(sample(29, None))
        });
        let results = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    }

    #[test]
    fn persistent_writer_lock_releases_on_close_and_fails_without_overwrite() {
        let temp = TempDir::new();
        let (mut prefs, _) = PreferencesStore::open_at(&temp.0).unwrap();
        let lock = WriterLock::acquire(&temp.0).unwrap();
        assert!(prefs
            .save_if_changed(CalendarPreferences::default())
            .is_err());
        assert!(!temp.0.join(PREFERENCES_FILE_NAME).exists());
        drop(lock);
        assert!(temp.0.join(".calendar.writer").exists());
        assert!(prefs
            .save_if_changed(CalendarPreferences::default())
            .unwrap());
    }
}
