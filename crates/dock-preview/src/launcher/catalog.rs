//! Local Start Menu shortcuts and HarborDock's explicitly pinned applications.
//!
//! Discovery reads the APPDATA and PROGRAMDATA environment roots directly. On
//! Windows these reflect the normal shell-folder redirections, and they also
//! let an isolated UI process provide private fixture roots.

use harbor_dock_pins::{store, Layout, Program};
use std::{
    env, fs,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT};

const MAX_DEPTH: usize = 6;
const MAX_SCANNED_ITEMS_PER_ROOT: usize = 4096;
const MAX_SHORTCUTS_PER_ROOT: usize = 1024;

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) name: String,
    pub(super) group: String,
    /// Full shortcut or executable path, for distinguishing same-name entries.
    pub(super) source: String,
    program: Program,
}

impl Entry {
    /// Launches this one selected entry using its saved executable, raw
    /// arguments, and working directory. `Program` revalidates the shortcut
    /// before starting it.
    pub(super) fn launch(&self) -> Result<(), String> {
        harbor_studio::apps::open_launcher_entry(&self.program)
    }
}

/// Reads the two redirected Start Menu folders and the saved HarborDock pins.
/// Invalid individual shortcuts are skipped. A pin-store failure is reported
/// only when neither Start Menu root yielded a usable application.
pub(super) fn discover() -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();

    for (environment, group) in [("APPDATA", "用户开始菜单"), ("PROGRAMDATA", "公共开始菜单")]
    {
        let Some(base) = env::var_os(environment).map(PathBuf::from) else {
            continue;
        };
        let root = base
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        scan_root(&root, group, &mut entries);
    }

    match store::directory().and_then(|pins_dir| store::load(&pins_dir)) {
        Ok(layout) => append_pins(&layout, &mut entries),
        Err(error) if entries.is_empty() => return Err(error),
        Err(_) => {} // A usable Start Menu result keeps the catalog available.
    }

    entries.sort_by(|a, b| {
        a.group
            .to_lowercase()
            .cmp(&b.group.to_lowercase())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.source.to_lowercase().cmp(&b.source.to_lowercase()))
            .then_with(|| a.source.cmp(&b.source))
    });
    Ok(entries)
}

/// Returns matching indices, ranked by exact name, name prefix, name
/// containment, then source/group prefix or containment. Ties retain input
/// order, and the query is always literal text (never a shell expression).
pub(super) fn search(entries: &[Entry], query: &str, limit: usize) -> Vec<usize> {
    if limit == 0 {
        return Vec::new();
    }
    let query = query.trim().to_lowercase();
    let mut ranked = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let name = entry.name.to_lowercase();
            let group = entry.group.to_lowercase();
            let source = entry.source.to_lowercase();
            let rank = if query.is_empty() || name == query {
                0
            } else if name.starts_with(&query) {
                1
            } else if name.contains(&query) {
                2
            } else if group.starts_with(&query) || source.starts_with(&query) {
                3
            } else if group.contains(&query) || source.contains(&query) {
                4
            } else {
                return None;
            };
            Some((rank, index))
        })
        .collect::<Vec<_>>();
    ranked.sort_unstable();
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, index)| index)
        .collect()
}

fn scan_root(root: &Path, group: &str, entries: &mut Vec<Entry>) {
    if !is_local_directory(root) || !has_safe_ancestors(root) {
        return;
    }

    struct Pending {
        path: PathBuf,
        relative: PathBuf,
        depth: usize,
    }

    let mut pending = vec![Pending {
        path: root.to_owned(),
        relative: PathBuf::new(),
        depth: 0,
    }];
    let mut scanned = 0usize;
    let mut shortcuts = 0usize;

    while let Some(current) = pending.pop() {
        if scanned >= MAX_SCANNED_ITEMS_PER_ROOT
            || shortcuts >= MAX_SHORTCUTS_PER_ROOT
            || !is_local_directory(&current.path)
        {
            continue;
        }
        let Ok(read_dir) = fs::read_dir(&current.path) else {
            continue;
        };

        let mut children = Vec::new();
        for result in read_dir {
            if scanned >= MAX_SCANNED_ITEMS_PER_ROOT {
                break;
            }
            scanned += 1;
            if let Ok(item) = result {
                children.push(item);
            }
        }
        children.sort_by(|a, b| {
            a.file_name()
                .to_string_lossy()
                .to_lowercase()
                .cmp(&b.file_name().to_string_lossy().to_lowercase())
                .then_with(|| a.file_name().cmp(&b.file_name()))
        });

        let mut child_directories = Vec::new();
        for child in children {
            let path = child.path();
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
            if metadata.is_dir() {
                if current.depth < MAX_DEPTH {
                    let relative = current.relative.join(child.file_name());
                    child_directories.push(Pending {
                        path,
                        relative,
                        depth: current.depth + 1,
                    });
                }
                continue;
            }
            if !metadata.is_file()
                || !path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
            {
                continue;
            }

            shortcuts += 1;
            let Ok(program) = Program::resolve(&path) else {
                continue;
            };
            let folder = current.relative.to_string_lossy();
            let group = if folder.is_empty() {
                group.to_owned()
            } else {
                format!("{group} · {folder}")
            };
            push_unique(entries, entry_from_program(group, program));
        }

        // A stack keeps traversal bounded and visits child folders in order.
        pending.extend(child_directories.into_iter().rev());
    }
}

fn has_safe_ancestors(path: &Path) -> bool {
    let mut current = Some(path);
    while let Some(directory) = current {
        let Ok(metadata) = fs::symlink_metadata(directory) else {
            return false;
        };
        if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
        current = directory.parent().filter(|parent| *parent != directory);
    }
    true
}

fn is_local_directory(path: &Path) -> bool {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute() || components.any(|part| part == Component::ParentDir) {
        return false;
    }
    let drive_root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    if !matches!(unsafe { GetDriveTypeW(drive_root.as_ptr()) }, 2 | 3 | 5 | 6) {
        return false;
    }
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

fn append_pins(layout: &Layout, entries: &mut Vec<Entry>) {
    for key in layout.order() {
        let Some(program) = layout.program(*key) else {
            continue;
        };
        push_unique(
            entries,
            entry_from_program(
                format!("HarborDock 固定项 · {}", program.source().display()),
                program.clone(),
            ),
        );
    }
}

fn entry_from_program(group: String, program: Program) -> Entry {
    Entry {
        name: program.title(),
        group,
        source: program.source().display().to_string(),
        program,
    }
}

fn push_unique(entries: &mut Vec<Entry>, candidate: Entry) {
    if entries
        .iter()
        .any(|existing| same_profile(&existing.program, &candidate.program))
    {
        return;
    }
    entries.push(candidate);
}

fn same_profile(a: &Program, b: &Program) -> bool {
    same_path(a.source(), b.source())
        && same_path(a.executable(), b.executable())
        && a.arguments() == b.arguments()
        && match (a.working_directory(), b.working_directory()) {
            (None, None) => true,
            (Some(a), Some(b)) => same_path(a, b),
            _ => false,
        }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_dock_pins::Layout;
    use std::{
        ffi::OsString,
        os::windows::ffi::OsStrExt,
        sync::{
            atomic::{AtomicU64, Ordering},
            Mutex,
        },
        thread,
    };
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{
            Foundation::RPC_E_CHANGED_MODE,
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
    };

    static ENV_LOCK: Mutex<()> = Mutex::new(());
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let path = env::temp_dir().join(format!(
                "HarborDock-catalog-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create isolated catalog fixture");
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct EnvGuard(Vec<(&'static str, Option<OsString>)>);

    impl EnvGuard {
        fn set(values: &[(&'static str, &Path)]) -> Self {
            let old = values
                .iter()
                .map(|(key, _)| (*key, env::var_os(key)))
                .collect();
            for (key, value) in values {
                unsafe { env::set_var(key, value) };
            }
            Self(old)
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in self.0.drain(..) {
                if let Some(value) = value {
                    unsafe { env::set_var(key, value) };
                } else {
                    unsafe { env::remove_var(key) };
                }
            }
        }
    }

    struct ComApartment;

    impl Drop for ComApartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    fn create_shortcut(
        shortcut: &Path,
        executable: &Path,
        arguments: &str,
        working_directory: &Path,
    ) -> Result<(), String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr == RPC_E_CHANGED_MODE {
            let shortcut = shortcut.to_owned();
            let executable = executable.to_owned();
            let arguments = arguments.to_owned();
            let working_directory = working_directory.to_owned();
            return thread::Builder::new()
                .name("catalog-link-fixture".into())
                .spawn(move || {
                    create_shortcut(&shortcut, &executable, &arguments, &working_directory)
                })
                .map_err(|error| error.to_string())?
                .join()
                .map_err(|_| "shortcut fixture thread stopped".to_owned())?;
        }
        hr.ok().map_err(|error| error.to_string())?;
        let _apartment = ComApartment;

        let link: IShellLinkW = unsafe {
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|error| error.to_string())?
        };
        let executable = wide(executable);
        let arguments = arguments.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let working_directory = wide(working_directory);
        unsafe {
            link.SetPath(PCWSTR(executable.as_ptr()))
                .map_err(|error| error.to_string())?;
            link.SetArguments(PCWSTR(arguments.as_ptr()))
                .map_err(|error| error.to_string())?;
            link.SetWorkingDirectory(PCWSTR(working_directory.as_ptr()))
                .map_err(|error| error.to_string())?;
        }
        let persist: IPersistFile = link.cast().map_err(|error| error.to_string())?;
        let shortcut = wide(shortcut);
        unsafe {
            persist
                .Save(PCWSTR(shortcut.as_ptr()), true)
                .map_err(|error| error.to_string())
        }
    }

    fn make_link(path: &Path, executable: &Path, arguments: &str, working_directory: &Path) {
        fs::create_dir_all(path.parent().expect("shortcut parent")).unwrap();
        create_shortcut(path, executable, arguments, working_directory)
            .expect("create local .lnk fixture");
    }

    #[test]
    fn isolated_discovery_keeps_profiles_skips_damage_and_never_launches() {
        let _env_lock = ENV_LOCK.lock().unwrap();
        let scratch = Scratch::new();
        let appdata = scratch.0.join("user roaming");
        let programdata = scratch.0.join("shared data");
        let localappdata = scratch.0.join("local state");
        let user_root = appdata.join("Microsoft/Windows/Start Menu/Programs");
        let common_root = programdata.join("Microsoft/Windows/Start Menu/Programs");
        let executable = scratch.0.join("Applications/Shared App.exe");
        let user_working = scratch.0.join("working folders/user profile");
        let public_working = scratch.0.join("working folders/public profile");
        let pinned_working = scratch.0.join("working folders/pinned");
        for directory in [
            executable.parent().unwrap(),
            &user_working,
            &public_working,
            &pinned_working,
        ] {
            fs::create_dir_all(directory).unwrap();
        }
        fs::write(&executable, b"catalog test target; never executed").unwrap();

        let user_link = user_root.join("Utilities/共享 名称.lnk");
        let public_link = common_root.join("Tools/共享 名称.lnk");
        let pinned_link = scratch.0.join("HarborDock/Pinned App.lnk");
        make_link(
            &user_link,
            &executable,
            "--profile \"用户 配置\" --mode=compact",
            &user_working,
        );
        make_link(
            &public_link,
            &executable,
            "--profile \"公共 配置\" --mode=wide",
            &public_working,
        );
        make_link(
            &pinned_link,
            &executable,
            "--profile=pinned",
            &pinned_working,
        );

        let corrupt_link = user_root.join("Damaged.lnk");
        fs::create_dir_all(corrupt_link.parent().unwrap()).unwrap();
        fs::write(&corrupt_link, b"not a Shell Link").unwrap();

        let deep_link = (0..=MAX_DEPTH + 1)
            .fold(user_root.clone(), |path, level| {
                path.join(format!("deep-{level}"))
            })
            .join("Too Deep.lnk");
        make_link(&deep_link, &executable, "--profile=deep", &user_working);

        let program = Program::resolve(&user_link).unwrap();
        let mut layout = Layout::default();
        layout.pin(program, 0).unwrap(); // Same source/profile as the Start Menu row.
        layout
            .pin(Program::resolve(&pinned_link).unwrap(), 1)
            .unwrap();
        let store_dir = localappdata.join("HarborDesk/InteractiveDock");
        store::commit(&store_dir, &Layout::default(), &layout).unwrap();

        let _env = EnvGuard::set(&[
            ("APPDATA", &appdata),
            ("PROGRAMDATA", &programdata),
            ("LOCALAPPDATA", &localappdata),
        ]);
        let entries = discover().expect("discover only from isolated environment roots");

        assert_eq!(
            entries.len(),
            3,
            "two Start Menu links plus one pin-only app"
        );
        assert!(!entries
            .iter()
            .any(|entry| entry.source.contains("Damaged.lnk")));
        assert!(!entries
            .iter()
            .any(|entry| entry.source.contains("Too Deep.lnk")));

        let same_name = entries
            .iter()
            .filter(|entry| entry.name == "共享 名称")
            .collect::<Vec<_>>();
        assert_eq!(
            same_name.len(),
            2,
            "the distinct shortcut profiles remain separate"
        );
        assert_ne!(same_name[0].source, same_name[1].source);
        assert!(same_name
            .iter()
            .any(|entry| entry.group.starts_with("用户开始菜单")));
        assert!(same_name
            .iter()
            .any(|entry| entry.group.starts_with("公共开始菜单")));
        assert!(same_name.iter().any(|entry| {
            entry.program.arguments() == "--profile \"用户 配置\" --mode=compact"
                && entry.program.working_directory() == Some(user_working.as_path())
        }));
        assert!(same_name.iter().any(|entry| {
            entry.program.arguments() == "--profile \"公共 配置\" --mode=wide"
                && entry.program.working_directory() == Some(public_working.as_path())
        }));
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.name == "Pinned App")
                .count(),
            1,
            "pins and Start Menu entries with identical source/profile are de-duplicated"
        );
        let pinned = entries
            .iter()
            .find(|entry| entry.name == "Pinned App")
            .unwrap();
        assert_eq!(pinned.program.arguments(), "--profile=pinned");
        assert_eq!(
            pinned.program.working_directory(),
            Some(pinned_working.as_path())
        );
        assert!(pinned.group.starts_with("HarborDock 固定项"));
    }

    #[test]
    fn damaged_pin_store_preserves_menu_results_and_errors_when_catalog_is_empty() {
        let _env_lock = ENV_LOCK.lock().unwrap();
        let scratch = Scratch::new();
        let appdata = scratch.0.join("redirected user roaming");
        let programdata = scratch.0.join("redirected common data");
        let localappdata = scratch.0.join("redirected local state");
        let user_root = appdata.join("Microsoft/Windows/Start Menu/Programs");
        let common_root = programdata.join("Microsoft/Windows/Start Menu/Programs");
        let executable = scratch.0.join("fixture/Available App.exe");
        let working_directory = scratch.0.join("fixture/work dir");
        fs::create_dir_all(executable.parent().unwrap()).unwrap();
        fs::create_dir_all(&working_directory).unwrap();
        fs::create_dir_all(&common_root).unwrap();
        fs::write(&executable, b"fixture target; never executed").unwrap();
        make_link(
            &user_root.join("Available App.lnk"),
            &executable,
            "--fixture=available",
            &working_directory,
        );

        let pins_dir = localappdata.join("HarborDesk/InteractiveDock");
        fs::create_dir_all(&pins_dir).unwrap();
        fs::write(pins_dir.join(store::FILE), b"{ damaged pin data").unwrap();

        let _env = EnvGuard::set(&[
            ("APPDATA", &appdata),
            ("PROGRAMDATA", &programdata),
            ("LOCALAPPDATA", &localappdata),
        ]);
        let entries = discover().expect("valid Start Menu entry survives damaged pin storage");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Available App");
        assert_eq!(entries[0].program.arguments(), "--fixture=available");

        let empty_appdata = scratch.0.join("empty user roaming");
        let empty_programdata = scratch.0.join("empty common data");
        fs::create_dir_all(empty_appdata.join("Microsoft/Windows/Start Menu/Programs")).unwrap();
        fs::create_dir_all(empty_programdata.join("Microsoft/Windows/Start Menu/Programs"))
            .unwrap();
        unsafe {
            env::set_var("APPDATA", &empty_appdata);
            env::set_var("PROGRAMDATA", &empty_programdata);
        }
        assert!(
            discover().is_err(),
            "empty menu roots report an unreadable fixed-item store"
        );
    }

    #[test]
    fn literal_unicode_space_search_ranks_stably_and_obeys_limit() {
        let scratch = Scratch::new();
        let executable = scratch.0.join("search target.exe");
        fs::write(&executable, b"not launched").unwrap();
        let program = Program::resolve(&executable).unwrap();
        let entries = vec![
            Entry {
                name: "Pro 海港设置".into(),
                group: "用户开始菜单".into(),
                source: "user/海港设置 Pro.lnk".into(),
                program: program.clone(),
            },
            Entry {
                name: "海港设置".into(),
                group: "公共开始菜单".into(),
                source: "public/海港设置.lnk".into(),
                program: program.clone(),
            },
            Entry {
                name: "海港设置工具".into(),
                group: "用户开始菜单".into(),
                source: "user/海港设置工具.lnk".into(),
                program: program.clone(),
            },
            Entry {
                name: "共享 名称".into(),
                group: "用户开始菜单".into(),
                source: "user/共享 名称.lnk".into(),
                program,
            },
        ];

        assert_eq!(search(&entries, "海港设置", 10), vec![1, 2, 0]);
        assert_eq!(search(&entries, " 共享 名称 ", 10), vec![3]);
        assert_eq!(search(&entries, "海港设置", 2), vec![1, 2]);
        assert_eq!(search(&entries, "no match", 10), Vec::<usize>::new());
        assert_eq!(search(&entries, "", 2), vec![0, 1]);
        assert!(search(&entries, "海港设置", 0).is_empty());
    }
}
