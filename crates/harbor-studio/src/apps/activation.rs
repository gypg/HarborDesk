use super::{Program, SHARED_CATALOG};
use crate::tray_popup::{process_exe_path, recall_program};
use std::{
    mem::{size_of, zeroed},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    },
    UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, IsWindowVisible, MessageBoxW, MB_ICONINFORMATION, MB_OK,
    },
};

type PreviousWindow = (HWND, u32);

fn aliases(path: &Path) -> &'static [&'static str] {
    let stem = path.file_stem().and_then(|name| name.to_str()).unwrap_or_default();
    match stem.to_ascii_lowercase().as_str() {
        "steam" => &["steam"],
        "steam++" | "watt toolkit" | "watttoolkit" => &["steam++", "watt toolkit", "watttoolkit"],
        "qq" | "qqnt" => &["qq", "腾讯qq", "qqnt"],
        "wechat" | "weixin" => &["微信", "wechat", "weixin"],
        _ => &[],
    }
}

fn matches_path(pid: u32, path: &Path) -> bool {
    pid != 0 && process_exe_path(pid)
        .is_some_and(|image| image.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
}

fn resident_pids(path: &Path) -> Result<(Vec<u32>, bool), String> {
    let name = path.file_name().and_then(|file| file.to_str()).unwrap_or_default();
    let family = aliases(path);
    let mut pids = Vec::new();
    let mut ambiguous = false;
    let mut inaccessible = false;
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err("Windows 暂时无法核对后台应用，请稍后重试。".into());
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let end = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
            let filename = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if filename.eq_ignore_ascii_case(name) {
                match process_exe_path(entry.th32ProcessID) {
                    Some(image) if image.as_os_str().eq_ignore_ascii_case(path.as_os_str()) => pids.push(entry.th32ProcessID),
                    Some(_) => ambiguous = true,
                    None => inaccessible = true,
                }
            } else if !family.is_empty() && aliases(Path::new(&filename)) == family {
                ambiguous = true;
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    if inaccessible && pids.is_empty() {
        return Err("无法核对同名后台程序的路径，请从「后台托盘」选择图标。".into());
    }
    Ok((pids, ambiguous || inaccessible))
}

enum LaunchSource {
    Recent(Option<PreviousWindow>),
    Pinned,
    Launcher,
}

fn recall(program: &Program, source: LaunchSource) -> Result<bool, String> {
    let previous = match source {
        LaunchSource::Recent(target) => target,
        _ => None,
    };
    let path = program.executable();
    if program.activate_visible_with_hint(matches!(source, LaunchSource::Pinned), previous)?.is_some() {
        return Ok(true);
    }
    let names = aliases(path);
    let last_pid = previous.map(|(_, pid)| pid).filter(|pid| matches_path(*pid, path));
    let (pids, ambiguous) = if names.is_empty() {
        (last_pid.into_iter().collect(), false)
    } else {
        resident_pids(path)?
    };
    if pids.is_empty() {
        return Ok(false);
    }
    let invoke = || recall_program(path, &pids, last_pid, if ambiguous { &[] } else { names });
    let recent_resident = matches!(source, LaunchSource::Recent(_)) && !names.is_empty();
    let mut invoked = invoke()?;
    if !invoked && recent_resident {
        std::thread::sleep(Duration::from_millis(280));
        if program.activate_visible_with_hint(false, previous)?.is_some() {
            return Ok(true);
        }
        invoked = invoke()?;
    }
    if invoked {
        if recent_resident && names != ["steam"] {
            for delay in [40, 100, 200, 350, 600] {
                std::thread::sleep(Duration::from_millis(delay));
                if program.has_visible_window() {
                    return Ok(true);
                }
            }
            return Err(format!("{} 暂未恢复可操作的窗口，请从「后台托盘」打开。", program.title()));
        }
        return Ok(true);
    }
    if !names.is_empty() {
        return Err(format!("{} 仍在后台，请从「后台托盘」选择对应图标。", program.title()));
    }
    Ok(false)
}

fn matching_shortcut(path: &Path) -> Option<Program> {
    let catalog = SHARED_CATALOG.get()?.lock().ok()?;
    let mut matches = catalog.as_ref()?.iter().map(|entry| &entry.program).filter(|program| {
        program.source() != program.executable()
            && program.executable().as_os_str().eq_ignore_ascii_case(path.as_os_str())
    });
    let only = matches.next()?;
    (matches.next().is_none() && only.arguments().is_empty()).then(|| only.clone())
}

fn steam_client(path: &Path) -> Option<PathBuf> {
    if !path.file_name()?.eq_ignore_ascii_case("steamwebhelper.exe") { return None; }
    let directory = path.ancestors().skip(1).take(5).find(|dir| {
        dir.file_name().is_some_and(|name| name.eq_ignore_ascii_case("bin"))
    })?;
    Some(directory.parent()?.join("steam.exe"))
}

fn open_recent_target(path: &Path, previous: Option<PreviousWindow>) -> Result<(), String> {
    let executable = harbor_dock_pins::checked_item(path, false)?;
    let program = Program::resolve(&executable)?;
    if executable.file_name().is_some_and(|name| name.eq_ignore_ascii_case("steamwebhelper.exe")) {
        if program.activate_visible_with_hint(false, previous)?.is_some() {
            return Ok(());
        }
        if let Some(client) = steam_client(&executable) {
            if let Some(shortcut) = matching_shortcut(&client) {
                return open_launcher_entry(&shortcut);
            }
            if let Ok(running) = Program::resolve(&client) {
                if recall(&running, LaunchSource::Recent(None))? { return Ok(()); }
            }
        }
        return Err("Steam 辅助窗口已关闭，请从启动台打开 Steam。".into());
    }
    if recall(&program, LaunchSource::Recent(previous))? {
        return Ok(());
    }
    matching_shortcut(&executable).unwrap_or(program).open_interactive()
}

pub fn open_launcher_entry(program: &Program) -> Result<(), String> {
    if program.arguments().is_empty() && !aliases(program.executable()).is_empty()
        && recall(program, LaunchSource::Launcher)?
    {
        return Ok(());
    }
    program.open_interactive()
}

static OPENING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

struct Opening(PathBuf);

impl Drop for Opening {
    fn drop(&mut self) {
        if let Ok(mut pending) = OPENING.lock() {
            pending.retain(|path| path != &self.0);
        }
    }
}

fn dispatch(host: HWND, source: PathBuf, open: impl FnOnce() -> Result<(), String> + Send + 'static) -> Result<(), String> {
    let guard = {
        let mut pending = OPENING.lock().map_err(|_| "启动队列不可用")?;
        if pending.iter().any(|path| path.as_os_str().eq_ignore_ascii_case(source.as_os_str())) {
            return Ok(());
        }
        pending.push(source.clone());
        Opening(source)
    };
    std::thread::Builder::new().name("harbor-open-app".into()).spawn(move || {
        let _guard = guard;
        if let Err(error) = open() {
            let message: Vec<_> = error.encode_utf16().chain([0]).collect();
            let title: Vec<_> = "HarborDock".encode_utf16().chain([0]).collect();
            let mut owner = 0;
            unsafe {
                GetWindowThreadProcessId(host, &mut owner);
                if owner == std::process::id() && IsWindowVisible(host) != 0 {
                    MessageBoxW(host, message.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
                }
            }
        }
    }).map(drop).map_err(|error| error.to_string())
}

pub fn open_recent(host: HWND, path: PathBuf, previous: Option<PreviousWindow>) -> Result<(), String> {
    dispatch(host, path.clone(), move || open_recent_target(&path, previous))
}

pub fn open_pinned(host: HWND, program: &Program) -> Result<(), String> {
    let program = program.clone();
    dispatch(host, program.source().to_owned(), move || {
        if recall(&program, LaunchSource::Pinned)? {
            return Ok(());
        }
        program.open_interactive()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resident_aliases_are_exact_and_steam_helper_never_names_a_new_client() {
        assert_ne!(aliases(Path::new("Steam.exe")), aliases(Path::new("Steam++.exe")));
        assert_eq!(aliases(Path::new("WattToolkit.exe")), aliases(Path::new("STEAM++.EXE")));
        assert!(aliases(Path::new("Weixin.exe")).contains(&"微信"));
        assert!(aliases(Path::new("QQMusic.exe")).is_empty());
        let helper = Path::new(r"C:\Games\Steam\bin\cef\cef.win7x64\steamwebhelper.exe");
        assert_eq!(steam_client(helper), Some(PathBuf::from(r"C:\Games\Steam\steam.exe")));
        assert!(steam_client(Path::new(r"C:\Tools\steamwebhelper.exe")).is_none());
        assert!(steam_client(Path::new(r"C:\Tools\bin\Steam++.exe")).is_none());
    }

    #[test]
    #[ignore = "Requires an owned resident window on an isolated desktop under HARBORDOCK_RESIDENT_FIXTURE"]
    fn resident_recall_probe() {
        use std::{fs, time::Instant};
        let root = PathBuf::from(std::env::var_os("HARBORDOCK_RESIDENT_FIXTURE").unwrap());
        assert!(root.is_absolute());
        assert_eq!(std::env::var_os("LOCALAPPDATA").unwrap(), root.join("local").as_os_str());
        assert_eq!(std::env::var_os("USERPROFILE").unwrap(), root.as_os_str());
        let receipt = root.join("recent-result.log");
        assert!(!receipt.exists());
        let qq = root.join("Desktop").join("QQ.exe");
        let test_qq = qq.is_file();
        let path = if test_qq { qq } else { root.join("Desktop").join("Steam++.exe") };
        let log = fs::read_to_string(root.join("fixture.log")).unwrap();
        let ready = log.lines().find_map(|line| line.strip_prefix("ready=")).unwrap();
        let (owner, window) = ready.split_once(':').unwrap();
        let previous = (window.parse::<HWND>().unwrap(), owner.parse::<u32>().unwrap());
        assert!(matches_path(previous.1, &path));
        let mut live_pid = 0;
        unsafe { GetWindowThreadProcessId(previous.0, &mut live_pid); }
        assert_eq!(live_pid, previous.1);
        let wait = |visible: bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while (unsafe { IsWindowVisible(previous.0) } != 0) != visible {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let command = |action: &str| {
            let ack = format!("ack={action}");
            let received = || fs::read_to_string(root.join("fixture.log")).unwrap().lines()
                .filter(|line| *line == ack).count();
            let before = received();
            fs::write(root.join("command.txt"), action).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while received() == before {
                assert!(Instant::now() < deadline, "{action}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait(false);
        if test_qq {
            assert!(matches_path(previous.1, &path));
            assert_eq!(unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetShellWindow() }, 0);
            let nested = harbor_tray_bridge::read_items().unwrap().into_iter()
                .find(|item| item.name == "NestedApp").unwrap();
            harbor_tray_bridge::invoke_default(nested.identity.as_ref().unwrap()).unwrap();
        }
        open_recent_target(&path, Some(previous)).unwrap();
        wait(true);
        if test_qq {
            command("use");
            assert!(fs::read_to_string(root.join("fixture.log")).unwrap().contains("input=accepted"));
        }
        open_recent_target(&path, Some(previous)).unwrap();
        let log = fs::read_to_string(root.join("fixture.log")).unwrap();
        assert_eq!(log.matches("clicked=103").count(), 1);
        command("hide");
        wait(false);
        command("replace");
        let program = Program::resolve(&path).unwrap();
        assert!(program.activate_visible_with_hint(false, Some((previous.0, 0))).unwrap().is_none());
        let missing = open_recent_target(&path, Some(previous));
        std::thread::sleep(Duration::from_millis(180));
        assert_eq!(unsafe { IsWindowVisible(previous.0) }, 0, "{missing:?}");
        assert!(missing.is_err());
        if test_qq {
            command("late");
            open_recent_target(&path, Some(previous)).unwrap();
            wait(true);
            command("use");
            assert_eq!(fs::read_to_string(root.join("fixture.log")).unwrap().matches("input=accepted").count(), 2);
            command("hide");
            wait(false);
            command("ignore");
            assert!(open_recent_target(&path, None).unwrap_err().contains("暂未恢复"));
            assert_eq!(unsafe { IsWindowVisible(previous.0) }, 0);
            command("second");
            assert!(open_recent_target(&path, Some(previous)).unwrap_err().contains("多个"));
            assert_eq!(unsafe { IsWindowVisible(previous.0) }, 0);
        }
        let log = fs::read_to_string(root.join("fixture.log")).unwrap();
        if test_qq {
            assert_eq!(log.matches("clicked=105").count(), 1);
        }
        assert_eq!(log.matches("clicked=").count(), if test_qq { 4 } else { 1 });
        assert!(!log.contains("launched="));
        fs::write(receipt, "recent: tray, visible, stale pid, no forced hidden window = done").unwrap();
    }
}
