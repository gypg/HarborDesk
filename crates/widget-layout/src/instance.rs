//! Profile-local single-instance ownership for native widget windows.
//!
//! Pass the widget's absolute data directory and a stable filename to [`acquire`].
//! The lock file is intentionally persistent: exclusivity comes from the open
//! handle's Windows share mode, so closing the handle (including process exit
//! or a crash) releases ownership without deleting the file.

use std::{fs::File, path::Path};

/// The caller either owns the process-wide writer lock or found another owner.
pub enum Instance {
    /// Keep this file alive for as long as the widget owns its window/state.
    Owner(File),
    /// Another process already owns the lock; no state was written by this call.
    Existing,
}

/// Claim the instance, or bring the existing owner's window on this desktop
/// forward. Two profiles may run the same widget at once. The OS releases the
/// lock after a process crash; an existing file does not imply a live owner.
pub fn acquire(dir: &Path, filename: &str, class: &str) -> Result<Instance, String> {
    use std::{fs::OpenOptions, io::Write, os::windows::fs::OpenOptionsExt};
    use windows_sys::Win32::{
        Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION},
        Storage::FileSystem::FILE_SHARE_READ,
    };

    if !dir.is_absolute()
        || !filename.ends_with(".lock")
        || !filename.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        || class.is_empty()
    {
        return Err("无效的组件单实例目录、文件名或窗口类".into());
    }
    let lock_path = dir.join(filename);
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("创建单实例目录 {} 失败: {error}", dir.display()))?;

    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(true)
        // Other processes may read the owner PID, but cannot open the file for
        // writing or deleting while this handle is alive.
        .share_mode(FILE_SHARE_READ);

    let until = std::time::Instant::now() + std::time::Duration::from_millis(750);
    loop {
        match options.open(&lock_path) {
            Ok(mut file) => {
                // This process won the share-mode race. Only the winner updates the
                // PID; contenders never truncate or otherwise modify the lock file.
                file.set_len(0).map_err(|error| {
                    format!("清空单实例锁文件 {} 失败: {error}", lock_path.display())
                })?;
                writeln!(file, "{}", std::process::id())
                    .and_then(|()| file.sync_all())
                    .map_err(|error| {
                        format!("写入单实例 PID {} 失败: {error}", lock_path.display())
                    })?;
                return Ok(Instance::Owner(file));
            }
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(code)
                        if code == ERROR_SHARING_VIOLATION as i32
                            || code == ERROR_LOCK_VIOLATION as i32
                ) =>
            {
                // The owner may be starting *or leaving*. Retry the lock as well as
                // looking for the HWND: a closing process must not swallow a reopen.
                if read_owner_pid(&lock_path).is_some_and(|pid| activate_window_for_pid(pid, class))
                    || std::time::Instant::now() >= until
                {
                    return Ok(Instance::Existing);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => {
                return Err(format!(
                    "打开单实例锁文件 {} 失败: {error}",
                    lock_path.display()
                ))
            }
        }
    }
}

#[cfg(windows)]
fn read_owner_pid(lock_path: &Path) -> Option<u32> {
    use std::io::Read;
    let mut contents = String::new();
    File::open(lock_path)
        .ok()?
        .take(32)
        .read_to_string(&mut contents)
        .ok()?;
    contents.trim().parse().ok().filter(|pid| *pid != 0)
}

#[cfg(windows)]
fn activate_window_for_pid(pid: u32, class_name: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::{BOOL, HWND, LPARAM},
        UI::WindowsAndMessaging::EnumWindows,
    };

    struct Search {
        pid: u32,
        class_name: Vec<u16>,
        found: bool,
    }

    unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> BOOL {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
            SetForegroundWindow, ShowWindowAsync, SW_RESTORE,
        };

        // `EnumWindows` calls this synchronously with the pointer supplied below.
        let search = unsafe { &mut *(param as *mut Search) };
        let mut window_pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut window_pid) };
        if window_pid != search.pid || unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }

        let mut class_name = [0u16; 256];
        let length =
            unsafe { GetClassNameW(hwnd, class_name.as_mut_ptr(), class_name.len() as i32) };
        if length <= 0 || class_name[..length as usize] != search.class_name {
            return 1;
        }

        search.found = true;
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindowAsync(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
        0
    }

    let mut search = Search {
        pid,
        class_name: class_name.encode_utf16().collect(),
        found: false,
    };
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    search.found
}

#[cfg(all(test, windows))]
mod tests {
    use super::Instance;
    use std::path::{Path, PathBuf};

    fn acquire(dir: &Path) -> Result<Instance, String> {
        super::acquire(
            dir,
            "clock-widget.instance.lock",
            "HarborDesk.Test.Instance",
        )
    }

    #[test]
    fn unrelated_components_can_share_a_directory_without_sharing_ownership() {
        let dir = TempDir::new();
        let a = super::acquire(dir.path(), "one.lock", "HarborDesk.Test.One").unwrap();
        let b = super::acquire(dir.path(), "two.lock", "HarborDesk.Test.Two").unwrap();
        assert!(matches!((a, b), (Instance::Owner(_), Instance::Owner(_))));
    }

    #[test]
    fn invalid_inputs_never_create_an_instance_file() {
        let dir = TempDir::new();
        for name in ["", "..", "../bad.lock", "bad:stream.lock", ".lock"] {
            assert!(super::acquire(dir.path(), name, "Valid.Class").is_err());
        }
        assert!(super::acquire(dir.path(), "valid.lock", "").is_err());
        assert!(super::acquire(Path::new("relative"), "valid.lock", "Valid.Class").is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let root = std::env::temp_dir();
            let prefix = format!("harbordesk-clock-instance-{}", std::process::id());
            for attempt in 0u64.. {
                let path = root.join(format!("{prefix}-{attempt}"));
                match std::fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create isolated test directory: {error}"),
                }
            }
            unreachable!("the test directory suffix space is exhausted")
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn lock_lives_with_owner_handle_and_reopens_after_drop() {
        let dir = TempDir::new();
        let lock_path = dir.path().join("clock-widget.instance.lock");

        let owner = acquire(dir.path()).expect("first acquisition");
        assert!(matches!(&owner, Instance::Owner(_)));
        assert!(lock_path.is_file());
        let owner_pid = std::fs::read_to_string(&lock_path).expect("read owner PID");
        assert!(matches!(
            acquire(dir.path()).expect("contending acquisition"),
            Instance::Existing
        ));
        assert_eq!(
            std::fs::read_to_string(&lock_path).expect("owner PID remains unchanged"),
            owner_pid
        );

        drop(owner);
        assert!(
            lock_path.is_file(),
            "the persistent lock file is not deleted"
        );
        assert!(matches!(
            acquire(dir.path()).expect("reacquire after handle close"),
            Instance::Owner(_)
        ));
    }

    #[test]
    fn different_directories_have_independent_owners() {
        let first_dir = TempDir::new();
        let second_dir = TempDir::new();

        let first = acquire(first_dir.path()).expect("first directory acquisition");
        let second = acquire(second_dir.path()).expect("second directory acquisition");
        assert!(matches!(&first, Instance::Owner(_)));
        assert!(matches!(&second, Instance::Owner(_)));

        assert!(matches!(
            acquire(first_dir.path()).expect("first directory remains locked"),
            Instance::Existing
        ));
        assert!(matches!(
            acquire(second_dir.path()).expect("second directory remains locked"),
            Instance::Existing
        ));
    }

    #[test]
    fn reopen_while_previous_window_is_closing_eventually_takes_ownership() {
        let dir = TempDir::new();
        let old = acquire(dir.path()).unwrap();
        let closing = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(70));
            drop(old);
        });
        let next = acquire(dir.path()).unwrap();
        closing.join().unwrap();
        assert!(
            matches!(next, Instance::Owner(_)),
            "last owner closed during reopen"
        );
    }
}
