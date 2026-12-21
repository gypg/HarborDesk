use crate::Pin;
use std::ffi::{c_void, OsStr, OsString};
use std::fs;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::slice;
use std::thread;
use windows_sys::core::{GUID, HRESULT};
use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetFileAttributesW, GetVolumePathNameW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES,
};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::WindowsProgramming::{
    DRIVE_NO_ROOT_DIR, DRIVE_REMOTE, DRIVE_UNKNOWN,
};
use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

const BASE_ERROR: &str =
    "只接受本地常规 msedge.exe、chrome.exe 或 firefox.exe 文件，或指向它们的 .lnk 快捷方式。";

const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x0002_1401_0000_0000_c000_0000_0000_0046);
const IID_ISHELL_LINK_W: GUID = GUID::from_u128(0x0002_14f9_0000_0000_c000_0000_0000_0046);
const IID_IPERSIST_FILE: GUID = GUID::from_u128(0x0000_010b_0000_0000_c000_0000_0000_0046);

const RPC_E_CHANGED_MODE: HRESULT = 0x8001_0106u32 as i32;
const STGM_READ: u32 = 0;

#[repr(C)]
#[allow(dead_code)]
pub(super) struct IUnknownVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
#[allow(dead_code)]
struct ShellLinkVtbl {
    unknown: IUnknownVtbl,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> HRESULT,
    get_id_list: *const c_void,
    set_id_list: *const c_void,
    get_description: *const c_void,
    set_description: *const c_void,
    get_working_directory: *const c_void,
    set_working_directory: *const c_void,
    get_arguments: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> HRESULT,
    set_arguments: *const c_void,
    get_hotkey: *const c_void,
    set_hotkey: *const c_void,
    get_show_cmd: *const c_void,
    set_show_cmd: *const c_void,
    get_icon_location: *const c_void,
    set_icon_location: *const c_void,
    set_relative_path: *const c_void,
    resolve: *const c_void,
    set_path: *const c_void,
}

#[repr(C)]
#[allow(dead_code)]
struct PersistFileVtbl {
    unknown: IUnknownVtbl,
    get_class_id: *const c_void,
    is_dirty: *const c_void,
    load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT,
    save: *const c_void,
    save_completed: *const c_void,
    get_cur_file: *const c_void,
}

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn init() -> Result<Self, HRESULT> {
        let hr = unsafe {
            CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        if hr >= 0 {
            Ok(Self { uninit: true })
        } else {
            Err(hr)
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

pub(super) struct ComPtr {
    ptr: *mut c_void,
}

impl ComPtr {
    pub(super) fn new(ptr: *mut c_void) -> Self {
        Self { ptr }
    }

    pub(super) fn ptr(&self) -> *mut c_void {
        self.ptr
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                let vtbl = *(self.ptr as *const *const IUnknownVtbl);
                ((*vtbl).release)(self.ptr);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Browser {
    Edge,
    Chrome,
    Firefox,
}

impl Browser {
    fn index(self) -> usize {
        match self {
            Self::Edge => 0,
            Self::Chrome => 1,
            Self::Firefox => 2,
        }
    }

    fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Edge),
            1 => Some(Self::Chrome),
            2 => Some(Self::Firefox),
            _ => None,
        }
    }

    fn display(self) -> &'static str {
        match self {
            Self::Edge => "Edge（msedge.exe）",
            Self::Chrome => "Chrome（chrome.exe）",
            Self::Firefox => "Firefox（firefox.exe）",
        }
    }
}

pub(crate) fn resolve_drop(input: &Path) -> Result<(usize, Pin), String> {
    let extension = input.extension().and_then(OsStr::to_str);
    match extension {
        Some(ext) if ext.eq_ignore_ascii_case("lnk") => {
            let local = local_file(input)?;
            let (target_raw, args_raw) = with_sta(&local, parse_shortcut_in_apartment)?;
            if target_raw.trim().is_empty() {
                return Err(
                    "快捷方式没有可读取的本地 exe 目标（可能是打包应用别名或已损坏）。".to_string(),
                );
            }
            if url_like(&target_raw) {
                return Err(
                    "快捷方式指向的是网址，不是本地浏览器 exe；请改为本地 msedge.exe、chrome.exe 或 firefox.exe。"
                        .to_string(),
                );
            }
            if looks_like_packaged_alias_target(&target_raw) {
                return Err(alias_error());
            }
            if looks_like_alias_arguments(&args_raw) {
                return Err(alias_error());
            }

            let target_path = Path::new(&target_raw);
            if browser_from_filename(target_path).is_none()
                && target_raw.to_ascii_lowercase().contains("\\windowsapps\\")
            {
                return Err(alias_error());
            }

            let (browser, path) = validate_shortcut_target(target_path)?;
            let args = parse_arguments(&args_raw)?;
            validate_args_for_browser(browser, &args, "快捷方式")?;
            Ok((browser.index(), Pin { path, args }))
        }
        Some(ext) if ext.eq_ignore_ascii_case("exe") => {
            let (browser, path) = validate_direct_exe(input)?;
            Ok((
                browser.index(),
                Pin {
                    path,
                    args: Vec::new(),
                },
            ))
        }
        _ => Err(BASE_ERROR.to_string()),
    }
}

fn validate_direct_exe(input: &Path) -> Result<(Browser, PathBuf), String> {
    ensure_path_syntax(input)?;
    ensure_local_volume(input)?;
    ensure_regular_file(input)?;
    let browser = browser_from_filename(input).ok_or_else(|| BASE_ERROR.to_string())?;
    let path = canonical_plain(input)?;
    Ok((browser, path))
}

fn validate_shortcut_target(target: &Path) -> Result<(Browser, PathBuf), String> {
    ensure_path_syntax(target).map_err(|error| format!("快捷方式指向的路径无效：{error}"))?;
    let browser = browser_from_filename(target)
        .ok_or_else(|| "快捷方式指向的不是受支持的浏览器。".to_string())?;
    ensure_local_volume(target).map_err(|error| format!("快捷方式指向的路径无效：{error}"))?;
    ensure_regular_file(target).map_err(|error| format!("快捷方式指向的文件无效：{error}"))?;
    let path =
        canonical_plain(target).map_err(|error| format!("快捷方式指向的路径无效：{error}"))?;
    Ok((browser, path))
}

pub(crate) fn validate_pin_for_slot(
    path: &Path,
    slot: usize,
) -> Result<(Browser, PathBuf), String> {
    checked_slot(path, slot, false)
}

pub(crate) fn validate_stored_pin_for_slot(
    path: &Path,
    slot: usize,
) -> Result<(Browser, PathBuf), String> {
    checked_slot(path, slot, true)
}

fn checked_slot(
    path: &Path,
    slot: usize,
    allow_missing: bool,
) -> Result<(Browser, PathBuf), String> {
    let expected = Browser::from_index(slot).ok_or_else(|| "配置槽位索引越界。".to_string())?;
    let actual = browser_from_filename(path).ok_or_else(|| {
        format!(
            "配置槽位 {} 不是受支持的浏览器；只接受 msedge.exe、chrome.exe 或 firefox.exe。",
            slot + 1
        )
    })?;
    if actual != expected {
        return Err(format!(
            "配置槽位 {} 应为 {}，实际为 {}。",
            slot + 1,
            expected.display(),
            actual.display()
        ));
    }

    ensure_path_syntax(path)
        .map_err(|error| format!("配置槽位 {} 的路径无效：{error}", slot + 1))?;
    ensure_local_volume(path)
        .map_err(|error| format!("配置槽位 {} 的路径无效：{error}", slot + 1))?;
    if allow_missing
        && matches!(fs::symlink_metadata(path),Err(ref e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("缺失目标的路径含上级目录".into());
        }
        // A removed local browser is an unavailable row, not a damaged layout. When the
        // target reappears, every actual launch must resolve and validate the file anew.
        return Ok((actual, path.to_path_buf()));
    }
    ensure_regular_file(path)
        .map_err(|error| format!("配置槽位 {} 的浏览器文件无效：{error}", slot + 1))?;
    let canonical = canonical_plain(path)
        .map_err(|error| format!("配置槽位 {} 的路径无效：{error}", slot + 1))?;
    Ok((actual, canonical))
}

pub(crate) fn validate_args_for_browser(
    browser: Browser,
    args: &[String],
    context: &str,
) -> Result<(), String> {
    for arg in args {
        if arg.chars().any(char::is_control) {
            return Err(format!(
                "{context}包含控制字符的参数「{}」，不能写入或启动。",
                short_for_error(arg)
            ));
        }
        if url_like(arg) {
            return Err(format!(
                "{context}包含网址参数「{}」，不能静默丢弃；请去掉网址后重试。",
                short_for_error(arg)
            ));
        }
    }

    match browser {
        Browser::Edge | Browser::Chrome => {
            if args.iter().any(|arg| arg.starts_with("--user-data-dir=")) {
                let mut root = false;
                let mut profile = false;
                for arg in args {
                    if let Some(value) = arg.strip_prefix("--user-data-dir=") {
                        if root { return Err(format!("{context}包含重复的用户数据目录")); }
                        crate::sessions::local_absolute(Path::new(value))?;
                        root = true;
                    } else if let Some(value) = arg.strip_prefix("--profile-directory=") {
                        if profile { return Err(format!("{context}包含重复的配置名")); }
                        crate::sessions::component(value)?;
                        profile = true;
                    } else { return Err(unknown_argument(context, arg)); }
                }
                return Ok(());
            }
            if args.is_empty() {
                return Ok(());
            }
            if args.len() == 1 {
                if let Some(value) = args[0].strip_prefix("--profile-directory=") {
                    if value.trim().is_empty() {
                        return Err(format!("{context}的 --profile-directory= 配置名不能为空。"));
                    }
                    return Ok(());
                }
                if args[0].starts_with("--profile-directory") {
                    return Err(format!(
                        "{context}的 Chrome/Edge 配置参数必须写成 --profile-directory=<配置名>。"
                    ));
                }
                return Err(unknown_argument(context, &args[0]));
            }
            if args[0].starts_with("--profile-directory") {
                return Err(format!(
                    "{context}只允许一个 --profile-directory=<配置名> 参数，不能包含额外的「{}」。",
                    short_for_error(&args[1])
                ));
            }
            Err(unknown_argument(context, &args[0]))
        }
        Browser::Firefox => {
            if args.len() == 2 && args[0] == "-profile" {
                crate::sessions::local_absolute(Path::new(&args[1]))?;
                return Ok(());
            }
            if args.is_empty() {
                return Ok(());
            }
            if args.len() == 1 && args[0] == "-P" {
                return Err(format!(
                    "{context}的 Firefox 参数在 -P 后缺少配置名，格式为 -P <配置名>。"
                ));
            }
            if args.len() == 2 && args[0] == "-P" {
                if args[1].trim().is_empty() {
                    return Err(format!("{context}的 Firefox 配置名不能为空。"));
                }
                return Ok(());
            }
            if args.len() > 2 && args[0] == "-P" {
                if args[1].trim().is_empty() {
                    return Err(format!("{context}的 Firefox 配置名不能为空。"));
                }
                return Err(format!(
                    "{context}的 Firefox 参数只支持 -P <配置名>，不能包含额外的「{}」。",
                    short_for_error(&args[2])
                ));
            }
            Err(unknown_argument(context, &args[0]))
        }
    }
}

fn unknown_argument(context: &str, arg: &str) -> String {
    format!(
        "{context}包含不支持的参数「{}」；只保留 Chrome/Edge 的 --profile-directory=... 或 Firefox 的 -P <配置名>。",
        short_for_error(arg)
    )
}

fn url_like(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    lower.contains("://")
        || lower.starts_with("www.")
        || lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("file:")
        || lower.starts_with("ftp:")
        || lower.starts_with("mailto:")
        || lower.contains("=www.")
        || lower.contains("=http:")
}

fn short_for_error(arg: &str) -> String {
    let mut out = String::new();
    for (index, ch) in arg.chars().enumerate() {
        if index >= 120 {
            out.push('…');
            break;
        }
        out.push(if ch.is_control() { '?' } else { ch });
    }
    out
}

fn alias_error() -> String {
    "这是打包应用别名（AppsFolder/shell 路径），不是本地浏览器 exe 快捷方式。".to_string()
}

fn looks_like_alias_arguments(args: &str) -> bool {
    let lower = args.to_ascii_lowercase();
    lower.contains("shell:appsfolder") || lower.starts_with("shell:")
}

fn looks_like_packaged_alias_target(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    lower.ends_with("\\explorer.exe")
        || lower.ends_with("\\applicationframehost.exe")
        || lower.contains("\\windowsapps\\")
}

fn browser_from_filename(path: &Path) -> Option<Browser> {
    let name = path.file_name()?.to_str()?;
    if name.eq_ignore_ascii_case("msedge.exe") {
        Some(Browser::Edge)
    } else if name.eq_ignore_ascii_case("chrome.exe") {
        Some(Browser::Chrome)
    } else if name.eq_ignore_ascii_case("firefox.exe") {
        Some(Browser::Firefox)
    } else {
        None
    }
}

fn ensure_path_syntax(path: &Path) -> Result<(), String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.is_empty() {
        return Err("路径为空。".to_string());
    }
    if wide.contains(&0) {
        return Err("路径包含 NUL 字符。".to_string());
    }
    if wide.iter().any(|&ch| ch < 0x20) {
        return Err("路径包含控制字符。".to_string());
    }
    if !path.is_absolute() {
        return Err("只接受本地绝对路径。".to_string());
    }
    if wide.len() >= 2 && is_slash(wide[0]) && is_slash(wide[1]) {
        return Err("只接受本地绝对路径，不接受 UNC、设备或 verbatim 路径。".to_string());
    }
    let has_drive = wide.len() >= 2
        && wide[1] == b':' as u16
        && ((wide[0] >= b'A' as u16 && wide[0] <= b'Z' as u16)
            || (wide[0] >= b'a' as u16 && wide[0] <= b'z' as u16));
    if !has_drive {
        return Err("只接受带盘符的本地绝对路径。".to_string());
    }
    // A colon after the drive prefix denotes an alternate data stream, not a
    // normal file path. Reject it instead of letting Win32 resolve a stream.
    if wide[2..].contains(&(b':' as u16)) {
        return Err("路径包含备用数据流（ADS），不是常规文件路径。".to_string());
    }
    Ok(())
}

fn is_slash(ch: u16) -> bool {
    ch == b'\\' as u16 || ch == b'/' as u16
}

pub(super) fn to_wide_nul(path: &Path) -> Result<Vec<u16>, String> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err("路径包含 NUL 字符。".to_string());
    }
    wide.push(0);
    Ok(wide)
}

fn ensure_local_volume(path: &Path) -> Result<(), String> {
    let wide = to_wide_nul(path)?;
    let mut volume = vec![0u16; 32_768];
    let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) };
    if ok == 0 {
        return Err(format!(
            "无法确认路径所在磁盘：{}（{}）。",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }

    let drive = unsafe { GetDriveTypeW(volume.as_ptr()) };
    if drive == DRIVE_REMOTE {
        return Err("只接受本地磁盘上的文件，不接受网络共享或映射网络驱动器。".to_string());
    }
    if drive == DRIVE_UNKNOWN || drive == DRIVE_NO_ROOT_DIR {
        return Err("无法确认路径位于本地磁盘。".to_string());
    }
    Ok(())
}

fn ensure_regular_file(path: &Path) -> Result<(), String> {
    let wide = to_wide_nul(path)?;
    let attributes = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attributes == INVALID_FILE_ATTRIBUTES {
        return Err(format!(
            "文件不存在或无法访问：{}（{}）。",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!(
            "只接受本地常规文件，不支持符号链接或重解析点：{}。",
            path.display()
        ));
    }
    if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Err(format!(
            "只接受本地常规文件（不是目录）：{}。",
            path.display()
        ));
    }
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("无法读取文件属性 {}：{}", path.display(), error))?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "只接受本地常规文件，不支持符号链接或重解析点：{}。",
            path.display()
        ));
    }
    if !metadata.is_file() {
        return Err(format!("只接受本地常规文件：{}。", path.display()));
    }
    Ok(())
}

fn canonical_plain(path: &Path) -> Result<PathBuf, String> {
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("无法解析路径 {}：{}", path.display(), error))?;
    let plain = strip_verbatim_prefix(&canonical);
    if !plain.is_absolute() {
        return Err("解析后的路径不是本地绝对路径。".to_string());
    }
    let wide: Vec<u16> = plain.as_os_str().encode_wide().collect();
    if wide.len() >= 2 && is_slash(wide[0]) && is_slash(wide[1]) {
        return Err("解析后的路径是网络或设备路径，只接受本地路径。".to_string());
    }
    // Re-check the resolved path's volume: a parent junction can redirect a
    // nominal drive-letter path onto a mapped network volume.
    ensure_local_volume(&plain)?;
    Ok(plain)
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.len() >= 4
        && wide[0] == b'\\' as u16
        && wide[1] == b'\\' as u16
        && wide[2] == b'?' as u16
        && wide[3] == b'\\' as u16
    {
        let rest = &wide[4..];
        if rest.len() >= 4
            && (rest[0] == b'U' as u16 || rest[0] == b'u' as u16)
            && (rest[1] == b'N' as u16 || rest[1] == b'n' as u16)
            && (rest[2] == b'C' as u16 || rest[2] == b'c' as u16)
            && rest[3] == b'\\' as u16
        {
            let mut output = Vec::with_capacity(rest.len() + 2);
            output.push(b'\\' as u16);
            output.push(b'\\' as u16);
            output.extend_from_slice(&rest[4..]);
            return PathBuf::from(OsString::from_wide(&output));
        }
        return PathBuf::from(OsString::from_wide(rest));
    }
    path.to_path_buf()
}

pub(super) fn local_file(path: &Path) -> Result<PathBuf, String> {
    ensure_path_syntax(path)?;
    ensure_local_volume(path)?;
    ensure_regular_file(path)?;
    canonical_plain(path)
}

pub(super) fn with_sta<T: Send + 'static>(
    path: &Path,
    read: fn(&Path) -> Result<T, String>,
) -> Result<T, String> {
    match ComGuard::init() {
        Ok(_guard) => read(path),
        Err(hr) if hr == RPC_E_CHANGED_MODE => {
            let owned = path.to_path_buf();
            let handle = thread::Builder::new()
                .name("harbor-browser-pin-com".to_string())
                .spawn(move || {
                    let _guard = ComGuard::init().map_err(|hr| com_error("初始化 COM", hr))?;
                    read(&owned)
                })
                .map_err(|error| format!("无法创建快捷方式解析线程：{error}"))?;
            handle
                .join()
                .map_err(|_| "快捷方式解析线程异常退出。".to_string())?
        }
        Err(hr) => Err(com_error("初始化 COM", hr)),
    }
}

fn com_error(what: &str, hr: HRESULT) -> String {
    format!("{what}失败（HRESULT 0x{:08X}）。", hr as u32)
}

fn parse_shortcut_in_apartment(path: &Path) -> Result<(String, String), String> {
    let path_wide = to_wide_nul(path)?;
    let mut raw = null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_SHELL_LINK,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELL_LINK_W,
            &mut raw,
        )
    };
    if hr < 0 || raw.is_null() {
        return Err(com_error("创建 Shell Link COM 对象", hr));
    }
    let link = ComPtr::new(raw);

    let mut persist_raw = null_mut();
    let hr = unsafe {
        let vtbl = *(link.ptr() as *const *const IUnknownVtbl);
        ((*vtbl).query_interface)(link.ptr(), &IID_IPERSIST_FILE, &mut persist_raw)
    };
    if hr < 0 || persist_raw.is_null() {
        return Err(com_error("获取 IPersistFile 接口", hr));
    }
    let persist = ComPtr::new(persist_raw);

    let hr = unsafe {
        let vtbl = *(persist.ptr() as *const *const PersistFileVtbl);
        ((*vtbl).load)(persist.ptr(), path_wide.as_ptr(), STGM_READ)
    };
    if hr < 0 {
        return Err(com_error("读取快捷方式文件", hr));
    }

    let mut target_buffer = vec![0u16; 32_768];
    let hr = unsafe {
        let vtbl = *(link.ptr() as *const *const ShellLinkVtbl);
        ((*vtbl).get_path)(
            link.ptr(),
            target_buffer.as_mut_ptr(),
            target_buffer.len() as i32,
            null_mut(),
            0,
        )
    };
    if hr < 0 {
        return Err(com_error("读取快捷方式目标", hr));
    }

    let mut arguments_buffer = vec![0u16; 32_768];
    let hr = unsafe {
        let vtbl = *(link.ptr() as *const *const ShellLinkVtbl);
        ((*vtbl).get_arguments)(
            link.ptr(),
            arguments_buffer.as_mut_ptr(),
            arguments_buffer.len() as i32,
        )
    };
    if hr < 0 {
        return Err(com_error("读取快捷方式参数", hr));
    }

    let target = wide_buffer_to_string(&target_buffer, "快捷方式目标路径")?;
    let arguments = wide_buffer_to_string(&arguments_buffer, "快捷方式参数")?;
    Ok((target, arguments))
}

fn wide_buffer_to_string(buffer: &[u16], what: &str) -> Result<String, String> {
    let length = buffer
        .iter()
        .position(|&ch| ch == 0)
        .ok_or_else(|| format!("{what}过长或未以 NUL 结尾。"))?;
    String::from_utf16(&buffer[..length]).map_err(|_| format!("{what}包含无效的 UTF-16。"))
}

fn parse_arguments(raw: &str) -> Result<Vec<String>, String> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    if raw.contains('\0') {
        return Err("快捷方式参数包含 NUL 字符。".to_string());
    }

    let command_line = format!("\"harbor-browser-pin\" {raw}");
    let mut wide: Vec<u16> = OsStr::new(&command_line).encode_wide().collect();
    wide.push(0);

    let mut argc = 0i32;
    let argv = unsafe { CommandLineToArgvW(wide.as_ptr(), &mut argc) };
    if argv.is_null() {
        return Err("无法解析快捷方式参数。".to_string());
    }

    let result = (|| {
        if argc < 0 {
            return Err("无法解析快捷方式参数。".to_string());
        }
        if argc <= 1 {
            return Ok(Vec::new());
        }
        let count = argc as usize;
        let pointers = unsafe { slice::from_raw_parts(argv, count) };
        let mut args = Vec::with_capacity(count - 1);
        for &pointer in &pointers[1..] {
            if pointer.is_null() {
                return Err("快捷方式参数包含空指针。".to_string());
            }
            let mut length = 0usize;
            while length < (1 << 20) && unsafe { *pointer.add(length) } != 0 {
                length += 1;
            }
            if length == (1 << 20) {
                return Err("快捷方式参数过长。".to_string());
            }
            let value = String::from_utf16(unsafe { slice::from_raw_parts(pointer, length) })
                .map_err(|_| "快捷方式参数包含无效的 UTF-16。".to_string())?;
            args.push(value);
        }
        Ok(args)
    })();

    unsafe {
        LocalFree(argv as HLOCAL);
    }
    result
}
