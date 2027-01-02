#![cfg(all(windows, feature = "content-qa"))]

use serde::Deserialize;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::{ffi::OsStrExt, fs::MetadataExt, fs::OpenOptionsExt},
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, HWND},
    Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    System::{
        StationsAndDesktops::{
            CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
            DESKTOP_READOBJECTS, UOI_NAME,
        },
        Threading::{GetCurrentProcess, GetCurrentThreadId, GetProcessTimes},
    },
    UI::WindowsAndMessaging::{
        FindWindowW, GetClassNameW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    },
};

const ENVIRONMENT_KEY: &str = "HARBORDOCK_QA_PRIVATE_WALLPAPER";
const SCHEMA: &str = "harbordock-private-wallpaper-v1";
const MAX_JSON: usize = 16 * 1024;
const MAX_PNG: usize = 4 * 1024 * 1024;
const REPARSE_POINT: u32 = 0x400;
const DOCK_CLASS: &str = "HarborDesk.IndependentDock.Interactive";

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptOpenAlgorithmProvider(
        algorithm: *mut isize,
        name: *const u16,
        implementation: *const u16,
        flags: u32,
    ) -> i32;
    fn BCryptHash(
        algorithm: isize,
        secret: *const u8,
        secret_length: u32,
        input: *const u8,
        input_length: u32,
        output: *mut u8,
        output_length: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(algorithm: isize, flags: u32) -> i32;
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    schema: String,
    revision: u64,
    path: PathBuf,
    ack_path: PathBuf,
    expected_sha256: String,
    fallback: bool,
}

struct Input {
    request: Request,
    _file: File,
    fingerprint: Option<u64>,
    ack_attempted: bool,
}

struct Frame {
    window: HWND,
    fingerprint: u64,
    texture_drawn: bool,
}

struct Session {
    desktop: String,
    thread: u32,
    created: u64,
    request_path: PathBuf,
    case_root: PathBuf,
    label_root: PathBuf,
    last_revision: u64,
    input: Option<Input>,
    frame: Option<Frame>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn io_error(error: std::io::Error) -> String {
    format!("私有壁纸 QA：{error}")
}

fn reject(message: &str) -> String {
    format!("私有壁纸 QA：{message}")
}

fn local_syntax(path: &Path) -> bool {
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_)))
        || components.next() != Some(Component::RootDir)
    {
        return false;
    }
    components.all(|component| {
        let Component::Normal(part) = component else {
            return false;
        };
        let Some(text) = part.to_str() else {
            return false;
        };
        let stem = text.split('.').next().unwrap_or("").to_ascii_uppercase();
        !text.is_empty()
            && !text.ends_with(['.', ' '])
            && !text
                .chars()
                .any(|character| character < ' ' || "<>:\"|?*".contains(character))
            && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !(stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    })
}

fn checked_path(path: &Path, missing_leaf: bool) -> Result<PathBuf, String> {
    if !local_syntax(path) {
        return Err(reject("路径必须是 C/F 的普通绝对路径"));
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if !current.is_absolute() {
            continue;
        }
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_attributes() & REPARSE_POINT != 0
                    || (current != path && !metadata.is_dir())
                {
                    return Err(reject("拒绝重解析点或非目录父路径"));
                }
            }
            Err(error)
                if missing_leaf
                    && current == path
                    && error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(error)),
        }
    }
    Ok(path.to_path_buf())
}

fn read_locked(path: &Path, maximum: usize) -> Result<(File, Vec<u8>), String> {
    checked_path(path, false)?;
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_file() || metadata.len() > maximum as u64 {
        return Err(reject("输入不是有界普通文件"));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    (&mut file)
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > maximum {
        return Err(reject("输入超过大小上限"));
    }
    checked_path(path, false)?;
    Ok((file, bytes))
}

fn sha256(bytes: &[u8]) -> Result<String, String> {
    struct Provider(isize);
    impl Drop for Provider {
        fn drop(&mut self) {
            unsafe { BCryptCloseAlgorithmProvider(self.0, 0) };
        }
    }
    let mut algorithm = 0;
    let name = wide(std::ffi::OsStr::new("SHA256"));
    if unsafe { BCryptOpenAlgorithmProvider(&mut algorithm, name.as_ptr(), null(), 0) } < 0 {
        return Err(reject("无法打开 Windows SHA-256 提供者"));
    }
    let provider = Provider(algorithm);
    let mut digest = [0u8; 32];
    if unsafe {
        BCryptHash(
            provider.0,
            null(),
            0,
            bytes.as_ptr(),
            bytes.len() as u32,
            digest.as_mut_ptr(),
            digest.len() as u32,
        )
    } < 0
    {
        return Err(reject("Windows SHA-256 计算失败"));
    }
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn png_bounds(bytes: &[u8]) -> bool {
    if bytes.len() < 33 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return false;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    bytes[8..12] == [0, 0, 0, 13]
        && (1..=2048).contains(&width)
        && (1..=2048).contains(&height)
        && u64::from(width) * u64::from(height) <= 1_048_576
}

fn desktop_name(desktop: isize) -> Result<String, String> {
    let mut bytes = 0;
    unsafe { GetUserObjectInformationW(desktop, UOI_NAME, null_mut(), 0, &mut bytes) };
    if !(2..=1024).contains(&bytes) || bytes % 2 != 0 {
        return Err(reject("无法读取桌面名"));
    }
    let mut units = vec![0u16; bytes as usize / 2];
    if unsafe {
        GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            units.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        )
    } == 0
        || units.pop() != Some(0)
        || units.contains(&0)
    {
        return Err(reject("桌面名无效"));
    }
    String::from_utf16(&units).map_err(|_| reject("桌面名编码无效"))
}

fn private_name(name: &str) -> bool {
    name.strip_prefix("HarborRecheck-").is_some_and(|token| {
        token.len() == 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn private_desktop(expected: Option<&str>) -> Result<String, String> {
    let current = desktop_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) })?;
    let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if input == 0 {
        return Err(reject("无法核对输入桌面"));
    }
    let input_name = desktop_name(input);
    unsafe { CloseDesktop(input) };
    if !private_name(&current)
        || current.eq_ignore_ascii_case(&input_name?)
        || expected.is_some_and(|name| name != current)
    {
        return Err(reject("只允许本轮 HarborRecheck 非输入桌面"));
    }
    for class in ["Progman", "Shell_TrayWnd", "SHELLDLL_DefView"] {
        if unsafe { FindWindowW(wide(std::ffi::OsStr::new(class)).as_ptr(), null()) } != 0 {
            return Err(reject("测试桌面存在真实 Shell 窗口"));
        }
    }
    Ok(current)
}

fn creation_filetime() -> Result<u64, String> {
    let (mut created, mut exited, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
        unsafe { std::mem::zeroed() };
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

fn guard(session: &Session, window: Option<HWND>) -> Result<(), String> {
    if unsafe { GetCurrentThreadId() } != session.thread {
        return Err(reject("调用线程不是登记的 Dock 线程"));
    }
    private_desktop(Some(&session.desktop))?;
    if let Some(window) = window {
        let mut process = 0;
        let mut class = [0u16; 128];
        let thread = unsafe { GetWindowThreadProcessId(window, &mut process) };
        let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
        if process != std::process::id()
            || thread != session.thread
            || length <= 0
            || String::from_utf16_lossy(&class[..length as usize]) != DOCK_CLASS
        {
            return Err(reject("窗口不是本进程登记的真实 Dock"));
        }
    }
    Ok(())
}

fn parse_request(bytes: &[u8]) -> Result<Request, String> {
    let request: Request =
        serde_json::from_slice(bytes).map_err(|error| reject(&error.to_string()))?;
    if request.schema != SCHEMA
        || request.revision == 0
        || request.fallback
        || request.expected_sha256.len() != 64
        || !request
            .expected_sha256
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(reject(
            "合同、revision、摘要或 fallback 无效；supportsFallback=false",
        ));
    }
    Ok(request)
}

fn load_input(session: &Session) -> Result<Input, String> {
    let (_request_file, bytes) = read_locked(&session.request_path, MAX_JSON)?;
    let request = parse_request(&bytes)?;
    if request.ack_path != session.case_root.join("material-ack.json")
        || request.path.parent() != Some(session.label_root.as_path())
        || !matches!(
            request.path.file_name().and_then(|name| name.to_str()),
            Some("wallpaper-bright.png" | "wallpaper-dark.png" | "wallpaper-mixed.png")
        )
    {
        return Err(reject("输入图或回执越出本轮 label/case"));
    }
    checked_path(&request.ack_path, true)?;
    let (file, bytes) = read_locked(&request.path, MAX_PNG)?;
    if !png_bounds(&bytes) || sha256(&bytes)? != request.expected_sha256 {
        return Err(reject("PNG 尺寸或 SHA-256 不符"));
    }
    Ok(Input {
        request,
        _file: file,
        fingerprint: None,
        ack_attempted: false,
    })
}

pub(crate) fn arm_from_env() -> Result<(), String> {
    let Some(value) = std::env::var_os(ENVIRONMENT_KEY) else {
        return Ok(());
    };
    let request_path = checked_path(Path::new(&value), false)?;
    let case_root = request_path
        .parent()
        .ok_or_else(|| reject("缺少 case"))?
        .to_path_buf();
    if std::env::current_dir().map_err(io_error)? != case_root {
        return Err(reject("请求不属于当前隔离目录"));
    }
    let label_root = case_root
        .parent()
        .ok_or_else(|| reject("缺少 label"))?
        .to_path_buf();
    let label = label_root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if request_path.file_name().and_then(|name| name.to_str()) != Some("material-request.json")
        || !matches!(
            case_root.file_name().and_then(|name| name.to_str()),
            Some("default" | "custom")
        )
        || label.is_empty()
        || label.len() > 64
        || !label.as_bytes()[0].is_ascii_alphanumeric()
        || !label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || label_root
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            != Some("s4-glass-qa")
    {
        return Err(reject("请求必须来自 s4-glass-qa/<label>/<default|custom>"));
    }
    for key in [
        "LOCALAPPDATA",
        "APPDATA",
        "USERPROFILE",
        "PUBLIC",
        "PROGRAMDATA",
        "TEMP",
        "TMP",
    ] {
        let value = std::env::var_os(key).ok_or_else(|| reject("缺少隔离数据目录"))?;
        let directory = checked_path(Path::new(&value), false)?;
        if directory == case_root || !directory.starts_with(&case_root) || !directory.is_dir() {
            return Err(reject("数据目录越出本轮 case"));
        }
    }
    let mut session = Session {
        desktop: private_desktop(None)?,
        thread: unsafe { GetCurrentThreadId() },
        created: creation_filetime()?,
        request_path,
        case_root,
        label_root,
        last_revision: 0,
        input: None,
        frame: None,
    };
    let input = load_input(&session)?;
    session.last_revision = input.request.revision;
    session.input = Some(input);
    let mut slot = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    if slot.is_some() {
        return Err(reject("本进程已经登记材质请求"));
    }
    *slot = Some(session);
    Ok(())
}

pub(crate) fn armed() -> bool {
    SESSION
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .is_some()
}

pub(crate) fn path_override() -> Option<Option<PathBuf>> {
    let mut slot = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    let session = slot.as_mut()?;
    if guard(session, None).is_err() {
        session.input = None;
        session.frame = None;
    }
    Some(
        session
            .input
            .as_ref()
            .map(|input| input.request.path.clone()),
    )
}

pub(crate) fn fingerprint(path: &Path, base: u64) -> u64 {
    let mut slot = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    let Some(session) = slot.as_mut() else {
        return base;
    };
    let Some(input) = session
        .input
        .as_mut()
        .filter(|input| input.request.path == path)
    else {
        return base;
    };
    let tagged = base ^ input.request.revision.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    input.fingerprint = Some(tagged);
    tagged
}

pub(crate) fn reload_owned(window: HWND) -> Result<bool, String> {
    let mut slot = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    let Some(session) = slot.as_mut() else {
        return Ok(false);
    };
    session.frame = None;
    let result = guard(session, Some(window)).and_then(|()| load_input(session));
    match result {
        Ok(input)
            if session
                .input
                .as_ref()
                .is_some_and(|old| old.request == input.request) =>
        {
            Ok(true)
        }
        Ok(input) if input.request.revision > session.last_revision => {
            session.last_revision = input.request.revision;
            session.input = Some(input);
            Ok(true)
        }
        other => {
            session.input = None;
            Err(other
                .err()
                .unwrap_or_else(|| reject("revision 必须严格递增")))
        }
    }
}

pub(crate) fn begin_frame(window: HWND, fingerprint: Option<u64>) {
    let mut slot = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    let Some(session) = slot.as_mut() else { return };
    session.frame = None;
    if guard(session, Some(window)).is_err() {
        session.input = None;
        return;
    }
    let Some(input) = session.input.as_ref() else {
        return;
    };
    if let Some(fingerprint) = fingerprint.filter(|value| Some(*value) == input.fingerprint) {
        session.frame = Some(Frame {
            window,
            fingerprint,
            texture_drawn: false,
        });
    }
}

pub(crate) fn texture_drawn() {
    let mut slot = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(frame) = slot.as_mut().and_then(|session| session.frame.as_mut()) {
        frame.texture_drawn = true;
    }
}

fn atomic_ack(session: &Session, request: &Request) -> Result<(), String> {
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema": "harbordock-private-wallpaper-ack-v1",
        "pid": std::process::id(),
        "creationFiletime": session.created,
        "revision": request.revision,
        "sha256": request.expected_sha256,
        "privateDesktop": session.desktop,
        "systemWallpaperTouched": false,
        "ready": true,
        "fallback": false,
        "consumer": "edge-wallpaper-texture"
    }))
    .map_err(|error| reject(&error.to_string()))?;
    if bytes.len() > MAX_JSON {
        return Err(reject("回执超过 16 KiB"));
    }
    let temporary = session.case_root.join(format!(
        ".material-ack-{}-{}.tmp",
        std::process::id(),
        request.revision
    ));
    checked_path(&temporary, true)?;
    checked_path(&request.ack_path, true)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(io_error)?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(io_error)?;
    drop(file);
    checked_path(&temporary, false)?;
    checked_path(&request.ack_path, true)?;
    let moved = unsafe {
        MoveFileExW(
            wide(temporary.as_os_str()).as_ptr(),
            wide(request.ack_path.as_os_str()).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    Ok(())
}

pub(crate) fn presented(window: HWND) -> Result<(), String> {
    let mut slot = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    let Some(session) = slot.as_mut() else {
        return Ok(());
    };
    let Some(frame) = session.frame.take() else {
        return Ok(());
    };
    if frame.window != window || !frame.texture_drawn {
        return Ok(());
    }
    guard(session, Some(window))?;
    if unsafe { IsWindowVisible(window) } == 0 || unsafe { IsIconic(window) } != 0 {
        return Ok(());
    }
    let Some(input) = session.input.as_mut() else {
        return Ok(());
    };
    if input.ack_attempted || input.fingerprint != Some(frame.fingerprint) {
        return Ok(());
    }
    input.ack_attempted = true;
    atomic_ack(session, &session.input.as_ref().unwrap().request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> serde_json::Value {
        serde_json::json!({
            "schema": SCHEMA,
            "revision": 1,
            "path": "C:/fixture/s4-glass-qa/check/wallpaper-bright.png",
            "ackPath": "C:/fixture/s4-glass-qa/check/default/material-ack.json",
            "expectedSha256": "a".repeat(64),
            "fallback": false
        })
    }

    #[test]
    fn request_requires_exact_types_and_supported_capability() {
        let original = request();
        assert!(parse_request(&serde_json::to_vec(&original).unwrap()).is_ok());
        for (field, value) in [
            ("revision", serde_json::json!(0)),
            ("revision", serde_json::json!(-1)),
            ("revision", serde_json::json!(true)),
            ("revision", serde_json::json!(1.0)),
            ("fallback", serde_json::json!(true)),
            ("fallback", serde_json::json!("false")),
            ("expectedSha256", serde_json::json!("A".repeat(64))),
            ("unexpected", serde_json::json!(1)),
        ] {
            let mut changed = original.clone();
            changed[field] = value;
            assert!(
                parse_request(&serde_json::to_vec(&changed).unwrap()).is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn local_paths_exclude_devices_streams_and_traversal() {
        assert!(local_syntax(Path::new("C:/fixture/中文/material-request.json")));
        for path in [
            "relative.json",
            "C:input.png",
            "C:/fixture/../input.png",
            "C:/fixture/input.png:stream",
            "C:/fixture/NUL",
            "C:/fixture/COM1.png",
            "C:/fixture/trailing. ",
            "//server/share/input.png",
            "//?/C:/fixture/input.png",
        ] {
            assert!(!local_syntax(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn desktop_identity_and_png_dimensions_are_bounded() {
        assert!(private_name(&format!("HarborRecheck-{}", "a".repeat(32))));
        assert!(!private_name("Default"));
        assert!(!private_name("HarborRecheck-"));
        let mut header = vec![0; 33];
        header[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        header[8..12].copy_from_slice(&13u32.to_be_bytes());
        header[12..16].copy_from_slice(b"IHDR");
        header[16..20].copy_from_slice(&768u32.to_be_bytes());
        header[20..24].copy_from_slice(&432u32.to_be_bytes());
        assert!(png_bounds(&header));
        header[16..20].copy_from_slice(&16384u32.to_be_bytes());
        assert!(!png_bounds(&header));
        assert!(!png_bounds(&[]));
    }
}
