//! Resolve only the explicitly chosen local file. Shell link resolution does not search or update it.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt, process::CommandExt},
    path::{Component, Path, PathBuf, Prefix},
    process::{Child, Command},
};
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::Com::*,
        UI::Shell::{IShellLinkW, ShellLink},
    },
};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows_sys::Win32::{
    Foundation::{CloseHandle, BOOL, HWND, LPARAM},
    System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowTextLengthW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
        GWL_EXSTYLE, GW_OWNER, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WS_EX_TOOLWINDOW,
    },
};

#[derive(Debug)]
pub enum ActivateOutcome {
    Activated,
    Minimized,
    Launched(Child),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowDecision {
    Minimize(HWND),
    BringForward(HWND),
}

fn choose_window_action(windows: &[HWND], foreground: HWND) -> Option<WindowDecision> {
    let first = *windows.first()?;
    if let Some(pos) = windows.iter().position(|&hwnd| hwnd == foreground) {
        if windows.len() == 1 {
            return Some(WindowDecision::Minimize(foreground));
        }
        let next = windows.get(pos + 1).copied().unwrap_or(first);
        return Some(WindowDecision::BringForward(next));
    }
    Some(WindowDecision::BringForward(first))
}

fn process_image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle == 0 {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        use std::os::windows::ffi::OsStringExt;
        Some(PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize])))
    }
}

fn find_running_windows(target_exe: &Path) -> Vec<HWND> {
    struct Collect<'a> {
        target: &'a Path,
        found: Vec<HWND>,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut Collect<'_>);
        if IsWindowVisible(hwnd) == 0 || GetWindow(hwnd, GW_OWNER) != 0 {
            return 1;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        if GetWindowTextLengthW(hwnd) == 0 && IsIconic(hwnd) == 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return 1;
        }
        if let Some(image) = process_image_path(pid) {
            if same(&image, ctx.target) {
                ctx.found.push(hwnd);
            }
        }
        1
    }
    let mut state = Collect {
        target: target_exe,
        found: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(enum_proc), (&mut state as *mut Collect<'_>) as LPARAM);
    }
    state.found
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    source: PathBuf,
    exe: PathBuf,
    arguments: String,
    working_dir: Option<PathBuf>,
}

pub(super) fn local_syntax(p: &Path) -> Result<u8, String> {
    let s = p.to_str().ok_or("路径包含无法保存的字符。")?;
    let mut parts = p.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err("请选择本地磁盘上的绝对路径。".into());
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err("请选择本地盘符路径。".into());
    };
    if !p.is_absolute()
        || s.encode_utf16().count() > 32760
        || s.chars().any(char::is_control)
        || s[2..].contains(':')
        || parts.any(|v| v == Component::ParentDir)
    {
        return Err("本地路径格式不正确。".into());
    }
    Ok(letter)
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn local_drive(p: &Path) -> Result<(), String> {
    let letter = local_syntax(p)?;
    let root = [u16::from(letter), 58, 92, 0];
    if matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6) {
        Ok(())
    } else {
        Err("请选择本机磁盘上的程序。".into())
    }
}
fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|v| v.eq_ignore_ascii_case(ext))
}
pub(super) fn local(p: &Path, directory: bool) -> Result<PathBuf, String> {
    local_drive(p)?;
    let m = fs::symlink_metadata(p).map_err(|e| format!("无法访问 {}：{e}", p.display()))?;
    if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (if directory { !m.is_dir() } else { !m.is_file() })
    {
        return Err(format!(
            "路径不是可用的本地{}：{}",
            if directory { "目录" } else { "文件" },
            p.display()
        ));
    }
    let full = fs::canonicalize(p).map_err(|e| e.to_string())?;
    let s = full.to_str().ok_or("路径无法保存")?;
    let plain = PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(s));
    local_drive(&plain)?;
    Ok(plain)
}
fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}
fn read_str(v: &[u16]) -> Result<String, String> {
    let end = v
        .iter()
        .position(|&c| c == 0)
        .filter(|n| n + 1 < v.len())
        .ok_or("快捷方式字段过长。")?;
    String::from_utf16(&v[..end]).map_err(|_| "快捷方式包含无效文字。".into())
}
type Fields = (PathBuf, String, Option<PathBuf>);
fn link_fields(path: &Path) -> Result<Fields, String> {
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    if hr == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
        let path = path.to_owned();
        return std::thread::Builder::new()
            .name("dock-shortcut-sta".into())
            .spawn(move || link_fields(&path))
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "读取快捷方式的线程已退出。".to_owned())?;
    }
    hr.ok().map_err(|e| e.to_string())?;
    let _apt = Com;
    let read = || -> windows::core::Result<_> {
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let file: IPersistFile = link.cast()?;
            let name = wide(path);
            file.Load(PCWSTR(name.as_ptr()), STGM_READ)?;
            let mut exe = vec![0; 32768];
            let mut args = vec![0; 32768];
            let mut cwd = vec![0; 32768];
            link.GetPath(&mut exe, std::ptr::null_mut(), 0)?;
            link.GetArguments(&mut args)?;
            link.GetWorkingDirectory(&mut cwd)?;
            Ok((exe, args, cwd))
        }
    };
    let (exe, args, cwd) = read().map_err(|e| format!("无法读取快捷方式：{e}"))?;
    let dir = read_str(&cwd)?;
    Ok((
        PathBuf::from(read_str(&exe)?),
        read_str(&args)?,
        if dir.is_empty() {
            None
        } else {
            Some(PathBuf::from(dir))
        },
    ))
}
impl Program {
    /// For a user drop, or for revalidation immediately before an explicit launch.
    pub fn resolve(path: &Path) -> Result<Self, String> {
        let source = local(path, false)?;
        let (exe, arguments, working_dir) = if has_ext(&source, "lnk") {
            let (p, args, d) = link_fields(&source)?;
            if !has_ext(&p, "exe") {
                return Err("快捷方式没有指向本地应用程序（.exe）。".into());
            }
            (
                local(&p, false)?,
                args,
                d.map(|p| local(&p, true)).transpose()?,
            )
        } else if has_ext(&source, "exe") {
            (source.clone(), String::new(), None)
        } else {
            return Err("请选择本地 .exe 或应用快捷方式 .lnk。".into());
        };
        let item = Self {
            source,
            exe,
            arguments,
            working_dir,
        };
        item.validate()?;
        Ok(item)
    }
    pub fn source(&self) -> &Path {
        &self.source
    }
    pub fn executable(&self) -> &Path {
        &self.exe
    }
    /// Icons are resources of the originally selected local executable. Do not
    /// resolve the .lnk, its optional remote icon location or a Shell search.
    pub fn local_icon_executable(&self) -> Option<PathBuf> {
        if !has_ext(&self.exe, "exe") {
            return None;
        }
        local(&self.exe, false)
            .ok()
            .filter(|found| same(found, &self.exe))
    }
    pub fn arguments(&self) -> &str {
        &self.arguments
    }
    pub fn working_directory(&self) -> Option<&Path> {
        self.working_dir.as_deref()
    }
    pub fn title(&self) -> String {
        self.source
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or("应用")
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .take(96)
            .collect()
    }
    pub(super) fn validate(&self) -> Result<(), String> {
        local_syntax(&self.source)?;
        local_syntax(&self.exe)?;
        if let Some(d) = &self.working_dir {
            local_syntax(d)?;
        }
        if !has_ext(&self.exe, "exe")
            || !(has_ext(&self.source, "lnk") || has_ext(&self.source, "exe"))
            || self.arguments.contains('\0')
            || self.arguments.encode_utf16().count() > 32760
        {
            return Err("固定项的文件类型或启动参数无效。".into());
        }
        if has_ext(&self.source, "exe")
            && (!same(&self.exe, &self.source)
                || !self.arguments.is_empty()
                || self.working_dir.is_some())
        {
            return Err("直接固定的 EXE 与存储的启动目标不一致。".into());
        }
        Ok(())
    }
    pub(super) fn same_source(&self, other: &Self) -> bool {
        same(&self.source, &other.source)
    }
    pub(super) fn same_launch(&self, other: &Self) -> bool {
        same(&self.exe, &other.exe)
            && self.arguments == other.arguments
            && match (&self.working_dir, &other.working_dir) {
                (None, None) => true,
                (Some(a), Some(b)) => same(a, b),
                _ => false,
            }
    }
    /// Do not follow a changed shortcut, guess an executable, or dispatch through a shell.
    pub fn launch(&self) -> Result<Child, String> {
        let live = Self::resolve(&self.source)?;
        if !live.same_launch(self) {
            return Err("快捷方式的目标、参数或启动目录已改变，请重新固定。".into());
        }
        let mut cmd = Command::new(&live.exe);
        if !live.arguments.is_empty() {
            cmd.raw_arg(&live.arguments);
        }
        if let Some(d) = live.working_directory().or_else(|| live.exe.parent()) {
            cmd.current_dir(d);
        }
        cmd.spawn()
            .map_err(|e| format!("未能打开 {}：{e}", self.title()))
    }

    /// Restore or cycle an already-running window of this pinned executable before spawning a new process.
    pub fn activate_or_launch(&self) -> Result<ActivateOutcome, String> {
        let live = Self::resolve(&self.source)?;
        if !live.same_launch(self) {
            return Err("快捷方式的目标、参数或启动目录已改变，请重新固定。".into());
        }
        let running = find_running_windows(&live.exe);
        if let Some(decision) = choose_window_action(&running, unsafe { GetForegroundWindow() }) {
            match decision {
                WindowDecision::Minimize(hwnd) => {
                    unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
                    return Ok(ActivateOutcome::Minimized);
                }
                WindowDecision::BringForward(hwnd) => {
                    unsafe {
                        if IsIconic(hwnd) != 0 {
                            ShowWindow(hwnd, SW_RESTORE);
                        } else {
                            ShowWindow(hwnd, SW_SHOW);
                        }
                        SetForegroundWindow(hwnd);
                    }
                    return Ok(ActivateOutcome::Activated);
                }
            }
        }
        self.launch().map(ActivateOutcome::Launched)
    }
}

#[cfg(test)]
mod activate_tests {
    use super::*;

    #[test]
    fn choose_window_action_restores_cycles_and_minimizes() {
        assert_eq!(choose_window_action(&[], 10), None);
        assert_eq!(
            choose_window_action(&[100], 999),
            Some(WindowDecision::BringForward(100))
        );
        assert_eq!(
            choose_window_action(&[100], 100),
            Some(WindowDecision::Minimize(100))
        );
        assert_eq!(
            choose_window_action(&[100, 200, 300], 100),
            Some(WindowDecision::BringForward(200))
        );
        assert_eq!(
            choose_window_action(&[100, 200, 300], 300),
            Some(WindowDecision::BringForward(100))
        );
    }
}
