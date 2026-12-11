//! Native shared todo windows and their stable automation control identifiers.

use harbor_todo_core::{CivilDate, Store};
use std::path::PathBuf;
use std::process::Command;

#[cfg(any(windows, test))]
mod checklist_badge;
pub mod control_ids;
mod model;

#[cfg(windows)]
mod keyboard;

#[cfg(windows)]
mod win32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum View {
    All,
    Today(CivilDate),
    Date(CivilDate),
}

impl View {
    fn label(self) -> String {
        match self {
            Self::All => "全部待办".to_owned(),
            Self::Today(_) => "今日待办".to_owned(),
            Self::Date(date) => format!("{} 待办", date),
        }
    }

    fn class(self) -> &'static str {
        match self {
            Self::All => "HarborDesk.Todo.v1",
            Self::Today(_) => "HarborDesk.TodayTodo.v1",
            Self::Date(_) => "HarborDesk.DayTodo.v1",
        }
    }

    fn instance_lock(self) -> String {
        match self {
            Self::All => "todo-all.instance.lock".to_owned(),
            Self::Today(_) => "todo-today.instance.lock".to_owned(),
            // The window class is intentionally shared by all date views.  The
            // lock is date-qualified so an A window does not suppress a request
            // for B, while a second request for A still activates A's owner.
            Self::Date(date) => format!("todo-date-{}.instance.lock", date.as_iso()),
        }
    }
}

pub(crate) fn profile_directory() -> Result<PathBuf, String> {
    let Some(path) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return Err("HarborDesk 用户配置目录不可用".to_owned());
    };
    if !path.is_absolute() {
        return Err("HarborDesk 用户配置目录不可用".to_owned());
    }
    Ok(path.join("HarborDesk").join("Todo"))
}

fn run(view: View) -> Result<(), String> {
    let store = Store::open_default().map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        win32::run(view, store, profile_directory()?)
    }
    #[cfg(not(windows))]
    {
        let _ = (view, store);
        Err("HarborDesk Todo 窗口需要 Windows 桌面环境".to_owned())
    }
}

/// Build the shell-free command used by the native editor's recurring-task
/// button. The recurring series window owns its own projection/editor state.
pub(crate) fn recurring_command(executable: PathBuf, view: View) -> Command {
    let mut command = Command::new(executable);
    match view {
        View::All => {
            command.arg("--recurring");
        }
        View::Today(date) | View::Date(date) => {
            command.arg("--recurring-date").arg(date.as_iso());
        }
    }
    command
}

#[cfg(windows)]
fn launch_recurring(view: View) -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    recurring_command(executable, view)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("重复待办未能打开：{error}"))
}

/// Only a saved, active parent from this profile may open the checklist.
/// The command carries its stable ID, not the draft title, list index, or note.
fn subtasks_command(executable: PathBuf, store: &Store, id: &str) -> Result<Command, String> {
    let task = store.get(id).map_err(|e| match e {
        harbor_todo_core::Error::NotFound => "所选待办已移除，请先恢复或重新选择。".to_owned(),
        _ => "所选待办暂时无法读取，请重新加载。".to_owned(),
    })?;
    let mut cmd = Command::new(executable);
    cmd.arg("--subtasks").arg(task.id);
    Ok(cmd)
}

/// Open the process-shared, profile-local all-todos window.
pub fn run_all() -> Result<(), String> {
    run(View::All)
}

/// Open the local-calendar-day todo view. New tasks default to today's date.
pub fn run_today() -> Result<(), String> {
    let date = model::local_today()?;
    run(View::Today(date))
}

/// Open the todo view for one strictly validated `YYYY-MM-DD` Gregorian date.
pub fn run_date(date: &str) -> Result<(), String> {
    let date: CivilDate = date
        .parse()
        .map_err(|_| "日期必须是有效的 YYYY-MM-DD 公历日期".to_owned())?;
    run(View::Date(date))
}

/// Check deterministic workflow, profile isolation, and stable native IDs
/// without touching the user's Todo profile or creating an instance lock.
pub fn self_check() -> Result<(), String> {
    model::self_check()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn public_view_window_classes_and_instance_locks_are_independent() {
        let all = View::All;
        let today = View::Today("2026-12-11".parse().unwrap());
        let date = View::Date("2026-12-11".parse().unwrap());
        assert_eq!(all.class(), "HarborDesk.Todo.v1");
        assert_eq!(today.class(), "HarborDesk.TodayTodo.v1");
        assert_eq!(date.class(), "HarborDesk.DayTodo.v1");
        let classes = [all.class(), today.class(), date.class()];
        let mut unique = HashSet::new();
        assert!(classes.into_iter().all(|value| unique.insert(value)));
        let locks = [
            all.instance_lock(),
            today.instance_lock(),
            date.instance_lock(),
        ];
        assert!(locks.iter().all(|value| unique.insert(value.as_str())));
        assert_eq!(
            View::Date("2026-12-11".parse().unwrap()).instance_lock(),
            "todo-date-2026-12-11.instance.lock"
        );
        assert_ne!(
            View::Date("2026-12-11".parse().unwrap()).instance_lock(),
            View::Date("2026-12-12".parse().unwrap()).instance_lock()
        );
    }

    #[test]
    fn exported_control_ids_are_unique_and_within_native_command_range() {
        let values = control_ids::ALL;
        let unique: HashSet<u32> = values.iter().copied().collect();
        assert_eq!(unique.len(), values.len());
        assert!(values.iter().all(|id| (0x5100..=0x51ff).contains(id)));
        assert_eq!(control_ids::RECURRING_TASK, 0x5117);
        assert!(values.contains(&control_ids::RECURRING_TASK));
        assert_eq!(control_ids::SUBTASKS, 0x5118);
        assert!(values.contains(&control_ids::SUBTASKS));
    }

    #[test]
    fn checklist_uses_saved_id_and_rejects_recycled_or_unknown_parents() {
        let folder = std::env::temp_dir().join(format!(
            "harbor-checklist-command-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let store = Store::open(&folder).unwrap();
        let exe = PathBuf::from(r"C:\Program Files\HarborDesk\HarborDock.exe");
        let fields = harbor_todo_core::TaskFields::new("同名待办", "", None, None).unwrap();
        let a = store.create(fields.clone()).unwrap();
        let b = store.create(fields).unwrap();
        for row in [&a, &b] {
            let cmd = subtasks_command(exe.clone(), &store, &row.id).unwrap();
            assert_eq!(cmd.get_program(), exe);
            let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
            assert_eq!(args, ["--subtasks", &row.id]);
        }
        let removed = store.delete(&a.id, a.revision).unwrap();
        assert!(subtasks_command(exe.clone(), &store, &a.id).is_err());
        assert!(subtasks_command(exe.clone(), &store, "not-a-saved-id").is_err());
        assert!(subtasks_command(exe.clone(), &store, &b.id).is_ok());
        store.restore(&a.id, removed.revision).unwrap();
        assert!(subtasks_command(exe, &store, &a.id).is_ok());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn recurring_button_builds_shell_free_commands_for_each_todo_view() {
        let executable = PathBuf::from(r"C:\Program Files\HarborDesk\HarborDock.exe");
        let all = recurring_command(executable.clone(), View::All);
        assert_eq!(all.get_program(), executable);
        assert_eq!(
            all.get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["--recurring"]
        );

        let today = recurring_command(
            executable.clone(),
            View::Today("2024-02-29".parse().unwrap()),
        );
        assert_eq!(
            today
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["--recurring-date", "2024-02-29"]
        );

        let date = recurring_command(executable, View::Date("2026-12-11".parse().unwrap()));
        assert_eq!(
            date.get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["--recurring-date", "2026-12-11"]
        );
    }

    #[cfg(windows)]
    mod cross_process_date_instance_contract {
        use super::*;
        use harbor_widget_layout::instance::{acquire, Instance};
        use std::{
            fs,
            path::{Path, PathBuf},
            process::{Child, Command},
            thread,
            time::{Duration, Instant},
        };

        const DIR: &str = "HARBOR_TODO_WIDGET_DATE_LOCK_DIR";
        const LOCK: &str = "HARBOR_TODO_WIDGET_DATE_LOCK_NAME";
        const READY: &str = "HARBOR_TODO_WIDGET_DATE_LOCK_READY";
        const RELEASE: &str = "HARBOR_TODO_WIDGET_DATE_LOCK_RELEASE";

        fn temp_dir() -> PathBuf {
            let root = std::env::temp_dir();
            let prefix = format!("harbordesk-todo-date-lock-{}", std::process::id());
            for attempt in 0_u64.. {
                let path = root.join(format!("{prefix}-{attempt}"));
                match fs::create_dir(&path) {
                    Ok(()) => return path,
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create date lock test directory: {error}"),
                }
            }
            unreachable!()
        }

        fn spawn_owner(dir: &Path, lock: &str) -> (Child, PathBuf, PathBuf) {
            let ready = dir.join(format!("{lock}.ready"));
            let release = dir.join(format!("{lock}.release"));
            let child = Command::new(std::env::current_exe().expect("current test executable"))
                .arg("--exact")
                .arg("tests::cross_process_date_instance_contract::date_lock_child")
                .arg("--nocapture")
                // Keep the child harness's own test-count line out of the parent
                // workspace report. Its exit status and stderr remain observable.
                .stdout(std::process::Stdio::null())
                .env(DIR, dir)
                .env(LOCK, lock)
                .env(READY, &ready)
                .env(RELEASE, &release)
                .spawn()
                .expect("spawn date lock owner");
            (child, ready, release)
        }

        struct ChildOwner {
            child: Option<Child>,
            ready: PathBuf,
            release: PathBuf,
        }

        impl ChildOwner {
            fn spawn(dir: &Path, lock: &str) -> Self {
                let (child, ready, release) = spawn_owner(dir, lock);
                Self {
                    child: Some(child),
                    ready,
                    release,
                }
            }

            fn wait_ready(&self) {
                wait_for(&self.ready);
            }

            fn finish(mut self) {
                fs::write(&self.release, b"release").expect("release child lock owner");
                let mut child = self.child.take().expect("live child handle");
                let status = child.wait().expect("wait for date lock owner");
                assert!(status.success(), "date lock owner exited with {status}");
                // `wait` reaps the process; dropping Child also closes the
                // retained process handle before callers remove its directory.
                drop(child);
            }
        }

        impl Drop for ChildOwner {
            fn drop(&mut self) {
                if let Some(mut child) = self.child.take() {
                    let _ = fs::write(&self.release, b"release");
                    let _ = child.wait();
                    drop(child);
                }
            }
        }

        fn wait_for(path: &Path) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !path.is_file() {
                assert!(
                    Instant::now() < deadline,
                    "date lock child did not become ready"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }

        #[test]
        fn date_lock_child() {
            let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) else {
                return;
            };
            let lock = std::env::var(LOCK).expect("child lock name");
            let ready = PathBuf::from(std::env::var(READY).expect("child ready path"));
            let release = PathBuf::from(std::env::var(RELEASE).expect("child release path"));
            let owner = acquire(&dir, &lock, "HarborDesk.DayTodo.v1").expect("child acquire");
            assert!(matches!(owner, Instance::Owner(_)));
            fs::write(&ready, b"ready").expect("signal child ownership");
            let deadline = Instant::now() + Duration::from_secs(10);
            while !release.is_file() {
                assert!(
                    Instant::now() < deadline,
                    "parent did not release date lock test"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }

        #[test]
        fn different_dates_can_run_while_same_date_stays_single_instance() {
            let dir = temp_dir();
            let first = View::Date("2026-12-11".parse().unwrap()).instance_lock();
            let second = View::Date("2026-12-12".parse().unwrap()).instance_lock();
            let child = ChildOwner::spawn(&dir, &first);
            child.wait_ready();

            let same_date = acquire(&dir, &first, "HarborDesk.DayTodo.v1").unwrap();
            assert!(matches!(same_date, Instance::Existing));
            let other_date = acquire(&dir, &second, "HarborDesk.DayTodo.v1").unwrap();
            assert!(matches!(other_date, Instance::Owner(_)));

            drop(other_date);
            child.finish();
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn hidden_native_controls_and_shared_core_self_check() {
        self_check().unwrap();
    }
}
