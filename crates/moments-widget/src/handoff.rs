//! Bounded, profile-local handoff of explicitly selected local paths.
//!
//! The sender reads the persistent instance PID file without modifying it,
//! then locates the exact Moments window owned by that PID and class on the
//! current desktop. WM_COPYDATA carries only a versioned UTF-16 path list;
//! the receiver validates and returns paths for the existing import path.

use std::{
    ffi::{c_void, OsString},
    fs::File,
    io::Read,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    slice,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{GetLastError, SetLastError, ERROR_TIMEOUT, HWND, LPARAM},
    UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId, SendMessageTimeoutW,
        SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT, WM_COPYDATA,
    },
};

const INSTANCE_FILE: &str = "moments-widget.instance.lock";
const OWNER_CLASS: &str = "HarborDesk.Moments.v1";
const COPYDATA_TAG: usize = 0x4D4F_4D31; // "MOM1"
const MAGIC: &[u8; 8] = b"HDMOMENT";
const VERSION: u16 = 1;
const HEADER_BYTES: usize = 12;
const MAX_FILES: usize = 60;
const MAX_PATH_UTF16_UNITS: usize = 32_767;
const MAX_COPYDATA_BYTES: usize = 64 * 1024;
const MAX_PID_FILE_BYTES: usize = 32;
const SEND_TIMEOUT_MS: u32 = 2_500;

/// ABI-compatible with Win32 COPYDATASTRUCT, kept local so this module uses
/// only the windows-sys features already enabled by moments-widget.
#[repr(C)]
struct CopyDataStruct {
    dw_data: usize,
    cb_data: u32,
    lp_data: *mut c_void,
}

/// Forward an explicitly selected list to the live Moments owner for `profile`.
///
/// This function never opens, executes, or otherwise acts on any selected file.
pub(super) fn forward(profile: &Path, files: &[PathBuf]) -> Result<(), String> {
    let payload = encode_paths(files)?;
    let pid = read_owner_pid(profile)?;
    let hwnd = find_owner_window(pid)?;

    // The PID file can be replaced between enumeration and dispatch if an
    // owner exits. Refuse to send if the profile identity changed meanwhile.
    if read_owner_pid(profile)? != pid {
        return Err("时光相册单实例所有者在转交期间发生变化，请重新打开文件".into());
    }

    let copy_data = CopyDataStruct {
        dw_data: COPYDATA_TAG,
        cb_data: u32::try_from(payload.len())
            .map_err(|_| "转交数据超出 Windows 消息长度范围".to_string())?,
        lp_data: payload.as_ptr() as *mut c_void,
    };
    let mut receiver_result = 0usize;
    unsafe { SetLastError(0) };
    // WM_COPYDATA is synchronously marshalled by Windows. `payload` and
    // `copy_data` stay alive until SendMessageTimeoutW returns.
    let started = Instant::now();
    let delivered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            &copy_data as *const CopyDataStruct as LPARAM,
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            SEND_TIMEOUT_MS,
            &mut receiver_result,
        )
    };
    if delivered == 0 {
        let error = unsafe { GetLastError() };
        if error == ERROR_TIMEOUT
            || started.elapsed() >= Duration::from_millis(SEND_TIMEOUT_MS as u64)
        {
            return Err(format!(
                "转交时光相册超时（{} ms）；接收窗口未确认请求",
                SEND_TIMEOUT_MS
            ));
        }
        return Err(format!(
            "发送时光相册文件转交消息失败（Win32 错误 {error}）"
        ));
    }
    if receiver_result == 0 {
        return Err("时光相册窗口拒绝了文件转交请求".into());
    }
    Ok(())
}

/// Parse a WM_COPYDATA LPARAM into validated paths without acting on them.
///
/// # Safety contract
///
/// `lparam` must be the LPARAM supplied by Windows for a currently dispatched
/// WM_COPYDATA message. It must point to a readable, correctly aligned
/// COPYDATASTRUCT, and a non-null `lp_data` must point to `cb_data` readable
/// bytes for the duration of this call. The caller must not retain either raw
/// pointer after returning. The function treats all payload bytes as untrusted
/// and copies validated path values before returning.
pub(super) unsafe fn receive(lparam: LPARAM) -> Result<Vec<PathBuf>, String> {
    if lparam == 0 {
        return Err("WM_COPYDATA 缺少消息数据".into());
    }
    // SAFETY: upheld by this function's caller contract.
    let copy_data = unsafe { &*(lparam as *const CopyDataStruct) };
    if copy_data.dw_data != COPYDATA_TAG {
        return Err("不支持的时光相册转交消息标识".into());
    }
    let length = copy_data.cb_data as usize;
    if !(HEADER_BYTES..=MAX_COPYDATA_BYTES).contains(&length) {
        return Err("时光相册转交消息长度无效或超出限制".into());
    }
    if copy_data.lp_data.is_null() {
        return Err("时光相册转交消息数据为空".into());
    }
    // SAFETY: upheld by this function's caller contract; `length` has been
    // bounded before creating the slice.
    let payload = unsafe { slice::from_raw_parts(copy_data.lp_data.cast::<u8>(), length) };
    decode_paths(payload)
}

fn encode_paths(files: &[PathBuf]) -> Result<Vec<u8>, String> {
    if files.is_empty() {
        return Err("没有可转交的文件路径".into());
    }
    if files.len() > MAX_FILES {
        return Err(format!("一次最多转交 {MAX_FILES} 个文件"));
    }

    let mut payload = Vec::with_capacity(HEADER_BYTES + files.len() * 16);
    payload.extend_from_slice(MAGIC);
    payload.extend_from_slice(&VERSION.to_le_bytes());
    payload.extend_from_slice(&(files.len() as u16).to_le_bytes());

    for (index, path) in files.iter().enumerate() {
        let units = path.as_os_str().encode_wide().collect::<Vec<_>>();
        validate_path_units(path, &units)
            .map_err(|reason| format!("第 {} 个文件路径无效：{reason}", index + 1))?;
        if units.len() > MAX_PATH_UTF16_UNITS {
            return Err(format!("第 {} 个文件路径超过 UTF-16 长度限制", index + 1));
        }
        let encoded_len = units
            .len()
            .checked_mul(2)
            .and_then(|size| size.checked_add(4))
            .and_then(|size| payload.len().checked_add(size))
            .ok_or_else(|| "时光相册转交消息长度溢出".to_string())?;
        if encoded_len > MAX_COPYDATA_BYTES {
            return Err(format!(
                "文件路径列表超出 {} 字节的转交消息上限",
                MAX_COPYDATA_BYTES
            ));
        }
        let count = u32::try_from(units.len())
            .map_err(|_| format!("第 {} 个文件路径长度超出协议范围", index + 1))?;
        payload.extend_from_slice(&count.to_le_bytes());
        for unit in units {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
    }
    Ok(payload)
}

fn decode_paths(payload: &[u8]) -> Result<Vec<PathBuf>, String> {
    if payload.len() < HEADER_BYTES || payload.len() > MAX_COPYDATA_BYTES {
        return Err("时光相册转交载荷长度无效".into());
    }
    if &payload[..MAGIC.len()] != MAGIC {
        return Err("时光相册转交载荷标识无效".into());
    }
    let version = u16::from_le_bytes([payload[8], payload[9]]);
    if version != VERSION {
        return Err(format!("不支持的时光相册转交协议版本 {version}"));
    }
    let count = u16::from_le_bytes([payload[10], payload[11]]) as usize;
    if count == 0 || count > MAX_FILES {
        return Err(format!("时光相册转交文件数必须在 1..={MAX_FILES} 范围内"));
    }

    let mut cursor = HEADER_BYTES;
    let mut paths = Vec::with_capacity(count);
    for index in 0..count {
        let length_bytes = payload
            .get(cursor..cursor + 4)
            .ok_or_else(|| format!("第 {} 个路径缺少长度字段", index + 1))?;
        let unit_count =
            u32::from_le_bytes(length_bytes.try_into().expect("four-byte slice")) as usize;
        cursor += 4;
        if unit_count == 0 || unit_count > MAX_PATH_UTF16_UNITS {
            return Err(format!("第 {} 个路径 UTF-16 长度无效", index + 1));
        }
        let byte_count = unit_count
            .checked_mul(2)
            .ok_or_else(|| format!("第 {} 个路径长度溢出", index + 1))?;
        let path_bytes = payload
            .get(cursor..cursor + byte_count)
            .ok_or_else(|| format!("第 {} 个路径数据不完整", index + 1))?;
        cursor += byte_count;
        let units = path_bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        let path = PathBuf::from(OsString::from_wide(&units));
        validate_path_units(&path, &units)
            .map_err(|reason| format!("第 {} 个文件路径无效：{reason}", index + 1))?;
        paths.push(path);
    }
    if cursor != payload.len() {
        return Err("时光相册转交载荷含有多余数据".into());
    }
    Ok(paths)
}

fn validate_path_units(path: &Path, units: &[u16]) -> Result<(), &'static str> {
    if units.is_empty() || units.contains(&0) {
        return Err("路径为空或包含 NUL 字符");
    }
    if units.len() > MAX_PATH_UTF16_UNITS {
        return Err("UTF-16 路径过长");
    }
    let mut components = path.components();
    match components.next() {
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)) => {}
        _ => return Err("仅接受盘符开头的本地绝对路径，不接受 URL、UNC 或设备路径"),
    }
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err("路径必须是盘符根目录下的绝对路径");
    }
    if components.any(|component| matches!(component, Component::ParentDir)) {
        return Err("路径不能包含 .. 段");
    }
    Ok(())
}

fn parse_owner_pid(bytes: &[u8]) -> Result<u32, String> {
    if bytes.is_empty() || bytes.len() > MAX_PID_FILE_BYTES {
        return Err("时光相册单实例 PID 文件为空或超出读取上限".into());
    }
    let mut digits = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    digits = digits.strip_suffix(b"\r").unwrap_or(digits);
    if digits.is_empty() || digits.len() > 10 || !digits.iter().all(u8::is_ascii_digit) {
        return Err("时光相册单实例 PID 文件不是有效的十进制 PID".into());
    }
    let pid = std::str::from_utf8(digits)
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|pid| *pid != 0)
        .ok_or_else(|| "时光相册单实例 PID 超出有效范围".to_string())?;
    Ok(pid)
}

fn read_owner_pid(profile: &Path) -> Result<u32, String> {
    let profile_units = profile.as_os_str().encode_wide().collect::<Vec<_>>();
    validate_path_units(profile, &profile_units)
        .map_err(|reason| format!("时光相册 profile 路径无效：{reason}"))?;
    let lock_path = profile.join(INSTANCE_FILE);
    let file = File::open(&lock_path).map_err(|error| {
        format!(
            "读取时光相册单实例 PID 文件 {} 失败：{error}",
            lock_path.display()
        )
    })?;
    let mut bytes = Vec::with_capacity(MAX_PID_FILE_BYTES + 1);
    file.take((MAX_PID_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取时光相册单实例 PID 失败：{error}"))?;
    if bytes.len() > MAX_PID_FILE_BYTES {
        return Err("时光相册单实例 PID 文件超出读取上限".into());
    }
    parse_owner_pid(&bytes)
}

fn find_owner_window(pid: u32) -> Result<HWND, String> {
    struct Search {
        pid: u32,
        class_name: Vec<u16>,
        hwnd: HWND,
        matches: usize,
    }

    unsafe extern "system" fn visit(hwnd: HWND, parameter: LPARAM) -> i32 {
        // SAFETY: EnumWindows invokes the callback synchronously with the
        // pointer passed below, which remains alive until enumeration ends.
        let search = unsafe { &mut *(parameter as *mut Search) };
        let mut window_pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut window_pid) };
        if window_pid != search.pid {
            return 1;
        }

        let mut class_name = [0u16; 256];
        let length =
            unsafe { GetClassNameW(hwnd, class_name.as_mut_ptr(), class_name.len() as i32) };
        if length <= 0 || class_name[..length as usize] != search.class_name {
            return 1;
        }
        search.hwnd = hwnd;
        search.matches = search.matches.saturating_add(1);
        1
    }

    let mut search = Search {
        pid,
        class_name: OWNER_CLASS.encode_utf16().collect(),
        hwnd: 0,
        matches: 0,
    };
    unsafe { SetLastError(0) };
    let enumerated = unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    if enumerated == 0 {
        let error = unsafe { GetLastError() };
        return Err(format!(
            "枚举当前桌面时光相册窗口失败（Win32 错误 {error}）"
        ));
    }
    match search.matches {
        0 => Err(format!(
            "当前 profile 的 Moments owner（PID {pid}，类 {OWNER_CLASS}）不在当前桌面"
        )),
        1 => Ok(search.hwnd),
        _ => Err(format!(
            "PID {pid} 存在多个 {OWNER_CLASS} 窗口，拒绝向不确定的窗口转交"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> PathBuf {
        PathBuf::from(value)
    }

    #[test]
    fn versioned_utf16_paths_roundtrip_unicode_and_spaces() {
        let files = vec![
            path(r"C:\Pictures\中文\午后 阳光.png"),
            path(r"D:\Videos\中文\节选 01.avi"),
        ];
        let payload = encode_paths(&files).unwrap();
        assert_eq!(&payload[..8], MAGIC);
        assert_eq!(u16::from_le_bytes([payload[8], payload[9]]), VERSION);
        assert_eq!(decode_paths(&payload).unwrap(), files);
    }

    #[test]
    fn accepts_sixty_paths_and_rejects_sixty_one() {
        let files = (0..MAX_FILES)
            .map(|index| path(&format!(r"C:\media\{index:02}.png")))
            .collect::<Vec<_>>();
        assert_eq!(decode_paths(&encode_paths(&files).unwrap()).unwrap(), files);
        let too_many = (0..=MAX_FILES)
            .map(|index| path(&format!(r"C:\media\{index:02}.png")))
            .collect::<Vec<_>>();
        assert!(encode_paths(&too_many).unwrap_err().contains("60"));
    }

    #[test]
    fn rejects_empty_relative_url_unc_and_device_paths() {
        assert!(encode_paths(&[]).is_err());
        for invalid in [
            "relative.png",
            r"C:relative.png",
            "https://example.invalid/photo.png",
            r"\\server\share\photo.png",
            r"\\?\C:\device-style.png",
            r"C:\media\..\outside.png",
        ] {
            assert!(
                encode_paths(&[path(invalid)]).is_err(),
                "accepted invalid path {invalid:?}"
            );
        }
    }

    #[test]
    fn rejects_nul_and_oversized_paths_and_payloads() {
        let nul = OsString::from_wide(&[b'C' as u16, b':' as u16, b'\\' as u16, 0, b'x' as u16]);
        assert!(encode_paths(&[PathBuf::from(nul)]).is_err());

        let long = format!(r"C:\{}", "x".repeat(MAX_PATH_UTF16_UNITS));
        assert!(encode_paths(&[path(&long)]).is_err());

        let wide_paths = (0..MAX_FILES)
            .map(|index| path(&format!(r"C:\{}-{index}", "x".repeat(600))))
            .collect::<Vec<_>>();
        assert!(encode_paths(&wide_paths).unwrap_err().contains("消息上限"));
    }

    #[test]
    fn rejects_malformed_headers_lengths_and_trailing_bytes() {
        let valid = encode_paths(&[path(r"C:\media\one.png")]).unwrap();

        let mut bad_magic = valid.clone();
        bad_magic[0] ^= 1;
        assert!(decode_paths(&bad_magic).unwrap_err().contains("标识"));

        let mut bad_version = valid.clone();
        bad_version[8] = VERSION.wrapping_add(1) as u8;
        assert!(decode_paths(&bad_version).unwrap_err().contains("版本"));

        let mut bad_count = valid.clone();
        bad_count[10] = 0;
        bad_count[11] = 0;
        assert!(decode_paths(&bad_count).unwrap_err().contains("文件数"));

        let mut truncated = valid.clone();
        truncated.pop();
        assert!(decode_paths(&truncated).unwrap_err().contains("不完整"));

        let mut trailing = valid;
        trailing.push(0);
        assert!(decode_paths(&trailing).unwrap_err().contains("多余"));
    }

    #[test]
    fn pid_file_parser_accepts_only_bounded_decimal_pid_lines() {
        assert_eq!(parse_owner_pid(b"12345\n").unwrap(), 12345);
        assert_eq!(parse_owner_pid(b"4294967295\r\n").unwrap(), u32::MAX);
        for invalid in [
            &b""[..],
            &b"0"[..],
            &b"-1"[..],
            &b"12x"[..],
            &b" 12\n"[..],
            &b"4294967296"[..],
            &[b'1'; MAX_PID_FILE_BYTES + 1][..],
        ] {
            assert!(parse_owner_pid(invalid).is_err(), "accepted {invalid:?}");
        }
    }

    #[test]
    fn unsafe_receive_copies_only_validated_wm_copydata_bytes() {
        let expected = vec![path(r"C:\media\one.png")];
        let payload = encode_paths(&expected).unwrap();
        let copy_data = CopyDataStruct {
            dw_data: COPYDATA_TAG,
            cb_data: payload.len() as u32,
            lp_data: payload.as_ptr() as *mut c_void,
        };
        let lparam = &copy_data as *const CopyDataStruct as LPARAM;
        // SAFETY: the test constructs the Windows copy-data layout and keeps
        // both referenced payload and structure alive for the call.
        assert_eq!(unsafe { receive(lparam) }.unwrap(), expected);

        let wrong_tag = CopyDataStruct {
            dw_data: COPYDATA_TAG + 1,
            ..copy_data
        };
        // SAFETY: same valid pointer contract as the preceding invocation.
        assert!(
            unsafe { receive(&wrong_tag as *const CopyDataStruct as LPARAM) }
                .unwrap_err()
                .contains("标识")
        );
    }
}
