use crate::{control_ids, View};
use harbor_todo_core::{CivilDate, Error, Store, Task, TaskFields};
use std::time::SystemTime;
use std::{fs, path::Path};

#[cfg(windows)]
fn file_identity(path: &Path, _: &fs::Metadata) -> Result<(u64, u64), ()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let file = fs::File::open(path).map_err(|_| ())?;
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: `info` is writable output storage and `file` retains the handle.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as isize, info.as_mut_ptr()) } == 0
    {
        return Err(());
    }
    // SAFETY: Windows initialized the structure on success.
    let info = unsafe { info.assume_init() };
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok((u64::from(info.dwVolumeSerialNumber), index))
}

#[cfg(unix)]
fn file_identity(_: &Path, metadata: &fs::Metadata) -> Result<(u64, u64), ()> {
    use std::os::unix::fs::MetadataExt;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(not(any(windows, unix)))]
fn file_identity(_: &Path, _: &fs::Metadata) -> Result<(u64, u64), ()> {
    Err(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    identity: (u64, u64),
}

impl FileStamp {
    pub fn same_time_and_length_but_replaced(&self, other: &Self) -> bool {
        self.len == other.len && self.modified == other.modified && self.identity != other.identity
    }
}

pub(crate) fn file_stamp(path: &Path) -> Result<Option<FileStamp>, String> {
    match fs::metadata(path) {
        Ok(metadata) => {
            let identity =
                file_identity(path, &metadata).map_err(|_| "待办文件身份读取失败".to_owned())?;
            Ok(Some(FileStamp {
                len: metadata.len(),
                modified: metadata.modified().ok(),
                identity,
            }))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("待办文件状态读取失败".to_owned()),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct WindowModel {
    pub view: View,
    pub active: Vec<Task>,
    pub deleted: Vec<Task>,
    pub show_deleted: bool,
    pub selected_id: Option<String>,
    pub draft_id: Option<String>,
    pub expected_revision: u64,
    pub baseline: Option<TaskFields>,
    pub baseline_reminder_text: String,
    pub storage_error: Option<Error>,
    pub stamp: Option<FileStamp>,
    pub status: String,
    pub next_reminder_ms: Option<i64>,
    pub retry_claim_after_ms: i64,
}

impl WindowModel {
    pub fn load(view: View, store: &Store, path: &Path, status: String) -> Self {
        match store.list(harbor_todo_core::Query::All) {
            Ok(active) => {
                let deleted = store
                    .list(harbor_todo_core::Query::Deleted)
                    .unwrap_or_default();
                let stamp = file_stamp(path).ok().flatten();
                Self::from_snapshot(view, active, deleted, stamp, status)
            }
            Err(error) => Self {
                view,
                active: Vec::new(),
                deleted: Vec::new(),
                show_deleted: false,
                selected_id: None,
                draft_id: None,
                expected_revision: 0,
                baseline: None,
                baseline_reminder_text: String::new(),
                storage_error: Some(error),
                stamp: file_stamp(path).ok().flatten(),
                status: "待办文件无法读取；已保留原文件且当前为只读视图。".to_owned(),
                next_reminder_ms: None,
                retry_claim_after_ms: 0,
            },
        }
    }

    fn from_snapshot(
        view: View,
        active: Vec<Task>,
        deleted: Vec<Task>,
        stamp: Option<FileStamp>,
        status: String,
    ) -> Self {
        let next_reminder_ms = next_reminder(&active);
        Self {
            view,
            active,
            deleted,
            show_deleted: false,
            selected_id: None,
            draft_id: None,
            expected_revision: 0,
            baseline: None,
            baseline_reminder_text: String::new(),
            storage_error: None,
            stamp,
            status,
            next_reminder_ms,
            retry_claim_after_ms: 0,
        }
    }

    pub fn visible_tasks(&self) -> Vec<&Task> {
        if self.show_deleted {
            self.deleted.iter().collect()
        } else {
            match self.view {
                View::All => self.active.iter().collect(),
                View::Today(date) | View::Date(date) => self
                    .active
                    .iter()
                    .filter(|task| task.fields.due_date == Some(date))
                    .collect(),
            }
        }
    }

    /// A dirty editor may still have a draft ID after another view recycles its parent.
    pub fn checklist_parent(&self) -> Option<&str> {
        if self.show_deleted || self.storage_error.is_some() {
            return None;
        }
        self.draft_id
            .as_deref()
            .filter(|id| self.active.iter().any(|row| row.id == *id))
    }

    pub fn is_dirty(&self, title: &str, notes: &str, date: &str, reminder: &str) -> bool {
        let Some(baseline) = &self.baseline else {
            return !title.is_empty()
                || !notes.is_empty()
                || date != self.new_task_date().unwrap_or_default()
                || !reminder.is_empty();
        };
        title != baseline.title
            || notes != baseline.notes
            || date
                != baseline
                    .due_date
                    .map_or_else(String::new, |value| value.as_iso())
            || reminder != self.baseline_reminder_text
    }

    pub fn new_task_date(&self) -> Option<String> {
        match self.view {
            View::All => None,
            View::Today(date) | View::Date(date) => Some(date.as_iso()),
        }
    }

    pub fn rollover_today(&mut self, today: CivilDate) -> bool {
        match &mut self.view {
            View::Today(current) if *current != today => {
                *current = today;
                true
            }
            View::All | View::Today(_) | View::Date(_) => false,
        }
    }

    pub fn seed_task(&mut self, task: &Task, reminder_text: String) {
        self.selected_id = Some(task.id.clone());
        self.draft_id = Some(task.id.clone());
        self.expected_revision = task.revision;
        self.baseline = Some(task.fields.clone());
        self.baseline_reminder_text = reminder_text;
    }

    pub fn clear_draft(&mut self) {
        self.selected_id = None;
        self.draft_id = None;
        self.expected_revision = 0;
        self.baseline = None;
        self.baseline_reminder_text.clear();
    }
}

pub(crate) fn next_reminder(tasks: &[Task]) -> Option<i64> {
    tasks
        .iter()
        .filter(|task| !task.completed && !task.deleted && task.reminder_claimed_at_ms.is_none())
        .filter_map(|task| task.fields.reminder_at_ms)
        .min()
}

pub(crate) fn fields_from_editor(
    title: String,
    notes: String,
    date: &str,
    reminder_text: &str,
    original_reminder: Option<i64>,
    baseline_reminder_text: &str,
    now_ms: i64,
) -> Result<TaskFields, String> {
    let title = title.trim().to_owned();
    if title.is_empty() {
        return Err("请填写待办标题。".to_owned());
    }
    let due_date: Option<CivilDate> = if date.trim().is_empty() {
        None
    } else {
        Some(
            date.trim()
                .parse()
                .map_err(|_| "日期必须是有效的 YYYY-MM-DD 公历日期。".to_owned())?,
        )
    };
    let reminder_text = reminder_text.trim();
    let reminder_at_ms = if reminder_text == baseline_reminder_text {
        original_reminder
    } else if reminder_text.is_empty() {
        None
    } else {
        let minutes: i64 = reminder_text
            .parse()
            .map_err(|_| "提醒时间请填写从现在起的分钟数。".to_owned())?;
        if !(1..=525_600).contains(&minutes) {
            return Err("提醒分钟数必须是 1 到 525600。".to_owned());
        }
        Some(
            now_ms
                .checked_add(minutes * 60_000)
                .ok_or_else(|| "提醒时间超出可用范围。".to_owned())?,
        )
    };
    TaskFields::new(title, notes, due_date, reminder_at_ms)
        .map_err(|error| format_fields_error(error))
}

pub(crate) fn current_reminder_text(reminder_at_ms: Option<i64>, now_ms: i64) -> String {
    reminder_at_ms.map_or_else(String::new, |at| {
        let remaining = at.saturating_sub(now_ms).max(0);
        remaining
            .saturating_add(59_999)
            .saturating_div(60_000)
            .to_string()
    })
}

fn format_fields_error(error: Error) -> String {
    match error {
        Error::LimitExceeded => "标题或备注超过待办长度上限。".to_owned(),
        Error::InvalidInput => "请检查标题、备注或提醒时间。".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn local_today() -> Result<CivilDate, String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
        let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut local) };
        CivilDate::new(local.wYear, local.wMonth as u8, local.wDay as u8)
            .map_err(|_| "系统本地日期超出公历范围".to_owned())
    }
    #[cfg(not(windows))]
    {
        Err("本地公历日期需要 Windows 桌面环境".to_owned())
    }
}

#[cfg(any(test, windows))]
pub(crate) fn next_date(date: CivilDate) -> Option<CivilDate> {
    let month_days = match date.month() {
        2 if date.year() % 4 == 0 && (date.year() % 100 != 0 || date.year() % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if date.day() < month_days {
        CivilDate::new(date.year(), date.month(), date.day() + 1).ok()
    } else if date.month() < 12 {
        CivilDate::new(date.year(), date.month() + 1, 1).ok()
    } else {
        CivilDate::new(date.year().checked_add(1)?, 1, 1).ok()
    }
}

pub(crate) fn self_check() -> Result<(), String> {
    let today = "2026-12-11"
        .parse::<CivilDate>()
        .map_err(|error| error.to_string())?;
    let date = "2000-02-29"
        .parse::<CivilDate>()
        .map_err(|error| error.to_string())?;
    if today.to_string() != "2026-12-11" || date.to_string() != "2000-02-29" {
        return Err("待办公历日期检查失败".into());
    }
    if "1900-02-29".parse::<CivilDate>().is_ok() || "2024-02-30".parse::<CivilDate>().is_ok() {
        return Err("待办日期边界检查失败".into());
    }
    if control_ids::ALL
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>()
        .len()
        != control_ids::ALL.len()
    {
        return Err("待办自动化控件 ID 重复".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_todo_core::Task;

    #[test]
    fn reminder_editor_preserves_absolute_deadline_when_other_fields_change() {
        let baseline = current_reminder_text(Some(2_000_000), 1_940_000);
        let fields = fields_from_editor(
            "renamed".to_owned(),
            "changed notes".to_owned(),
            "2026-12-11",
            &baseline,
            Some(2_000_000),
            &baseline,
            1_950_000,
        )
        .unwrap();
        assert_eq!(fields.reminder_at_ms, Some(2_000_000));
    }

    #[test]
    fn reminder_editor_empty_or_changed_offset_has_expected_semantics() {
        let kept = fields_from_editor(
            "title".to_owned(),
            String::new(),
            "",
            "",
            None,
            "",
            1_000_000,
        )
        .unwrap();
        assert_eq!(kept.reminder_at_ms, None);

        let changed = fields_from_editor(
            "title".to_owned(),
            String::new(),
            "",
            "10",
            Some(1_000_000),
            "5",
            1_000_000,
        )
        .unwrap();
        assert_eq!(changed.reminder_at_ms, Some(1_600_000));
    }

    #[test]
    fn untouched_new_draft_can_switch_rows_but_any_edited_field_is_protected() {
        let date = "2024-02-29".parse().unwrap();
        for (view, prefill) in [
            (View::All, ""),
            (View::Today(date), "2024-02-29"),
            (View::Date(date), "2024-02-29"),
        ] {
            let model =
                WindowModel::from_snapshot(view, Vec::new(), Vec::new(), None, String::new());
            assert!(!model.is_dirty("", "", prefill, ""));
            assert!(model.is_dirty("待办", "", prefill, ""));
            assert!(model.is_dirty("", "备注", prefill, ""));
            assert!(model.is_dirty("", "", "2024-03-01", ""));
            assert!(model.is_dirty("", "", prefill, "5"));
        }
    }

    #[test]
    fn view_filters_are_exact_and_new_date_defaults_are_local_to_the_view() {
        let all =
            WindowModel::from_snapshot(View::All, Vec::new(), Vec::new(), None, String::new());
        assert_eq!(all.new_task_date(), None);
        let date: CivilDate = "2026-12-11".parse().unwrap();
        let day = WindowModel::from_snapshot(
            View::Date(date),
            Vec::new(),
            Vec::new(),
            None,
            String::new(),
        );
        assert_eq!(day.new_task_date().as_deref(), Some("2026-12-11"));
    }

    #[test]
    fn today_rollover_changes_only_the_live_today_view_and_preserves_its_draft() {
        let old_day: CivilDate = "2026-12-11".parse().unwrap();
        let new_day: CivilDate = "2026-12-12".parse().unwrap();
        let task = Task {
            id: "00000000-0000-4000-8000-000000000001".to_owned(),
            revision: 9,
            fields: TaskFields::new("Old day", "note", Some(old_day), None).unwrap(),
            completed: false,
            deleted: false,
            reminder_claimed_at_ms: None,
        };
        let mut today = WindowModel::from_snapshot(
            View::Today(old_day),
            vec![task.clone()],
            Vec::new(),
            None,
            String::new(),
        );
        today.seed_task(&task, String::new());

        assert!(today.rollover_today(new_day));
        assert_eq!(today.view, View::Today(new_day));
        assert_eq!(today.new_task_date().as_deref(), Some("2026-12-12"));
        assert!(today.visible_tasks().is_empty());
        assert_eq!(today.draft_id.as_deref(), Some(task.id.as_str()));
        assert_eq!(today.expected_revision, 9);
        assert_eq!(today.baseline.as_ref().unwrap().title, "Old day");
        assert!(today.is_dirty("local draft", "note", "2026-12-11", ""));
        assert!(!today.rollover_today(new_day));

        let mut fixed_date = WindowModel::from_snapshot(
            View::Date(old_day),
            vec![task.clone()],
            Vec::new(),
            None,
            String::new(),
        );
        fixed_date.seed_task(&task, String::new());
        assert!(!fixed_date.rollover_today(new_day));
        assert_eq!(fixed_date.view, View::Date(old_day));
        assert_eq!(fixed_date.new_task_date().as_deref(), Some("2026-12-11"));
        assert_eq!(fixed_date.draft_id.as_deref(), Some(task.id.as_str()));
        assert_eq!(fixed_date.expected_revision, 9);
    }

    #[cfg(windows)]
    #[test]
    fn atomic_replacement_with_equal_length_and_mtime_changes_file_stamp() {
        use std::fs::{File, FileTimes};
        use std::io::Write;

        let directory = std::env::temp_dir().join(format!(
            "harbor-todo-file-stamp-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("tasks-v1.json");
        let replacement = directory.join("replacement.tmp");
        fs::write(&path, b"same length payload").unwrap();
        let before = file_stamp(&path).unwrap().unwrap();
        let modified = before.modified.unwrap();

        let mut file = File::create(&replacement).unwrap();
        file.write_all(b"same length payload").unwrap();
        file.set_times(FileTimes::new().set_modified(modified))
            .unwrap();
        drop(file);
        fs::rename(&replacement, &path).unwrap();

        let after = file_stamp(&path).unwrap().unwrap();
        assert_eq!(before.len, after.len);
        assert_eq!(before.modified, after.modified);
        assert_ne!(
            before, after,
            "the replacement file identity must be observed"
        );
        assert_ne!(before.identity, after.identity);
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn opening_a_different_date_view_leaves_the_first_views_draft_untouched() {
        let date_a: CivilDate = "2026-12-11".parse().unwrap();
        let date_b: CivilDate = "2026-12-12".parse().unwrap();
        let task = Task {
            id: "00000000-0000-4000-8000-000000000001".to_owned(),
            revision: 7,
            fields: TaskFields::new("A task", "original note", Some(date_a), Some(900_000))
                .unwrap(),
            completed: false,
            deleted: false,
            reminder_claimed_at_ms: None,
        };

        let mut window_a = WindowModel::from_snapshot(
            View::Date(date_a),
            vec![task.clone()],
            Vec::new(),
            None,
            String::new(),
        );
        window_a.seed_task(&task, "5".to_owned());
        let window_b = WindowModel::from_snapshot(
            View::Date(date_b),
            Vec::new(),
            Vec::new(),
            None,
            String::new(),
        );

        assert_eq!(window_a.view, View::Date(date_a));
        assert_eq!(window_a.draft_id.as_deref(), Some(task.id.as_str()));
        assert_eq!(window_a.expected_revision, 7);
        assert!(window_a.is_dirty("edited draft", "original note", "2026-12-11", "5"));
        assert_eq!(window_a.baseline.as_ref().unwrap().title, "A task");
        assert_eq!(
            window_a.baseline.as_ref().unwrap().reminder_at_ms,
            Some(900_000)
        );

        assert_eq!(window_b.view, View::Date(date_b));
        assert_eq!(window_b.new_task_date().as_deref(), Some("2026-12-12"));
        assert!(window_b.draft_id.is_none());
    }

    #[test]
    fn next_date_handles_leap_days_and_supported_calendar_edges() {
        assert_eq!(
            next_date("2024-02-28".parse().unwrap()).unwrap().as_iso(),
            "2024-02-29"
        );
        assert_eq!(
            next_date("2024-02-29".parse().unwrap()).unwrap().as_iso(),
            "2024-03-01"
        );
        assert_eq!(
            next_date("2026-12-31".parse().unwrap()).unwrap().as_iso(),
            "2027-01-01"
        );
        assert!(next_date("9999-12-31".parse().unwrap()).is_none());
    }
}
