//! Explicit clipboard publication. Allocate both payloads before opening the
//! clipboard; each successful SetClipboardData transfers its HGLOBAL to Windows.
use super::*;
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER, HANDLE},
    System::{
        DataExchange::*,
        Memory::*,
        StationsAndDesktops::{
            GetProcessWindowStation, GetThreadDesktop, GetUserObjectInformationW, UOI_FLAGS,
            UOI_NAME, USEROBJECTFLAGS,
        },
        Threading::GetCurrentThreadId,
    },
};

const CF_DIB: u32 = 8;
const TEST_STATION_ENV: &str = "HARBOR_CAPTURE_TEST_STATION";
const TEST_DESKTOP_ENV: &str = "HARBOR_CAPTURE_TEST_DESKTOP";
const TEST_STATION_PREFIX: &str = "HarborCaptureQAStation-";
const TEST_DESKTOP_PREFIX: &str = "HarborCaptureQA-";
const WSF_VISIBLE: u32 = 0x0001;
struct Block(HGLOBAL);
impl Block {
    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let block = Self(unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) });
        if block.0.is_null() {
            return Err(system_error("分配剪贴板内存"));
        }
        let target = unsafe { GlobalLock(block.0) };
        if target.is_null() {
            return Err(system_error("锁定剪贴板内存"));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast::<u8>(), bytes.len());
            GlobalUnlock(block.0);
        }
        Ok(block)
    }
    fn publish(mut self, format: u32) -> Result<(), String> {
        if unsafe { SetClipboardData(format, self.0 as HANDLE) } == 0 {
            return Err(system_error("写入图像剪贴板"));
        }
        self.0 = std::ptr::null_mut();
        Ok(())
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { GlobalFree(self.0) };
        }
    }
}
struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

fn dib(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(40 + image.rgba().len())
        .map_err(|_| "剪贴板内存不足。")?;
    result.extend_from_slice(&40u32.to_le_bytes());
    result.extend_from_slice(&(image.width() as i32).to_le_bytes());
    result.extend_from_slice(&(image.height() as i32).to_le_bytes()); // bottom-up CF_DIB
    result.extend_from_slice(&1u16.to_le_bytes());
    result.extend_from_slice(&32u16.to_le_bytes());
    result.extend_from_slice(&0u32.to_le_bytes());
    result.extend_from_slice(&(image.rgba().len() as u32).to_le_bytes());
    result.extend_from_slice(&[0u8; 16]);
    for row in image.rgba().chunks_exact(image.width() as usize * 4).rev() {
        for p in row.chunks_exact(4) {
            let over_white = |c: u8| {
                ((u32::from(c) * u32::from(p[3]) + 255 * (255 - u32::from(p[3])) + 127) / 255) as u8
            };
            result.extend_from_slice(&[over_white(p[2]), over_white(p[1]), over_white(p[0]), 255]);
        }
    }
    Ok(result)
}

pub(super) fn copy(owner: HWND, image: &RgbaImage) -> Result<(), String> {
    let dib = Block::from_bytes(&dib(image)?)?;
    let mut png = Vec::new();
    harbor_capture_editor::write_png(image, &mut png)
        .map_err(|e| format!("编码剪贴板 PNG：{e}"))?;
    let png = Block::from_bytes(&png)?;
    let format = unsafe { RegisterClipboardFormatW(wide("PNG").as_ptr()) };
    if format == 0 {
        return Err(system_error("登记 PNG 剪贴板格式"));
    }
    if unsafe { OpenClipboard(owner) } == 0 {
        return Err("剪贴板正被占用，请再次点击复制。".to_owned());
    }
    let _open = Open;
    if unsafe { EmptyClipboard() } == 0 {
        return Err(system_error("准备图像剪贴板"));
    }
    dib.publish(CF_DIB)?;
    // DIB is already available if a second-format publication fails.
    png.publish(format)
        .map_err(|e| format!("图像 DIB 已复制，PNG 格式写入失败：{e}"))
}

fn guid_suffix<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    let suffix = name.strip_prefix(prefix)?;
    (suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(suffix)
}

fn verify_isolation(
    expected_station: &str,
    expected_desktop: &str,
    actual_station: &str,
    actual_desktop: &str,
    station_flags: u32,
) -> Result<(), String> {
    let station_guid = guid_suffix(expected_station, TEST_STATION_PREFIX);
    let desktop_guid = guid_suffix(expected_desktop, TEST_DESKTOP_PREFIX);
    if !station_guid
        .zip(desktop_guid)
        .is_some_and(|(station, desktop)| station.eq_ignore_ascii_case(desktop))
    {
        return Err("剪贴板自检的 Window Station/Desktop 登记名或 GUID 无效。".to_owned());
    }
    if actual_station != expected_station || actual_desktop != expected_desktop {
        return Err("剪贴板自检实际 Window Station/Desktop 与 runner 登记不符。".to_owned());
    }
    if station_flags & WSF_VISIBLE != 0 {
        return Err("剪贴板自检 Window Station 是交互式可见 Station。".to_owned());
    }
    Ok(())
}

fn object_name(handle: HANDLE, action: &str) -> Result<String, String> {
    let mut bytes = 0u32;
    if unsafe { GetUserObjectInformationW(handle, UOI_NAME, std::ptr::null_mut(), 0, &mut bytes) }
        != 0
        || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER
    {
        return Err(system_error(action));
    }
    if bytes < 2 || bytes % std::mem::size_of::<u16>() as u32 != 0 || bytes > 65_536 {
        return Err("剪贴板自检 Windows 对象名称长度无效。".to_owned());
    }
    let mut value = vec![0u16; bytes as usize / std::mem::size_of::<u16>()];
    let mut returned = bytes;
    if unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            value.as_mut_ptr().cast(),
            bytes,
            &mut returned,
        )
    } == 0
    {
        return Err(system_error(action));
    }
    if value.pop() != Some(0) || value.contains(&0) {
        return Err("剪贴板自检 Windows 对象名称不是有效 UTF-16。".to_owned());
    }
    String::from_utf16(&value)
        .map_err(|_| "剪贴板自检 Windows 对象名称不是有效 UTF-16。".to_owned())
}

fn verify_current_isolation() -> Result<(), String> {
    let expected_station = std::env::var(TEST_STATION_ENV)
        .map_err(|_| "剪贴板自检缺少独立 Window Station 登记。".to_owned())?;
    let expected_desktop = std::env::var(TEST_DESKTOP_ENV)
        .map_err(|_| "剪贴板自检缺少独立 Desktop 登记。".to_owned())?;
    let station = unsafe { GetProcessWindowStation() };
    let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    if station == 0 || desktop == 0 {
        return Err(system_error("核对剪贴板测试 Station/Desktop"));
    }
    let actual_station = object_name(station as HANDLE, "读取剪贴板测试 Station 名称")?;
    let actual_desktop = object_name(desktop as HANDLE, "读取剪贴板测试 Desktop 名称")?;
    let mut flags = USEROBJECTFLAGS {
        fInherit: 0,
        fReserved: 0,
        dwFlags: 0,
    };
    let mut returned = 0u32;
    if unsafe {
        GetUserObjectInformationW(
            station as HANDLE,
            UOI_FLAGS,
            (&mut flags as *mut USEROBJECTFLAGS).cast(),
            std::mem::size_of::<USEROBJECTFLAGS>() as u32,
            &mut returned,
        )
    } == 0
    {
        return Err(system_error("核对剪贴板测试 Station 可见性"));
    }
    verify_isolation(
        &expected_station,
        &expected_desktop,
        &actual_station,
        &actual_desktop,
        flags.dwFlags,
    )?;
    println!(
        "{{\"isolation_guard\":\"pass\",\"actual_station\":\"{actual_station}\",\"actual_desktop\":\"{actual_desktop}\",\"station_flags\":{},\"matching_guid\":true}}",
        flags.dwFlags
    );
    Ok(())
}

pub(super) fn verify_test_isolation() -> Result<(), String> {
    verify_current_isolation()
}

pub(crate) fn isolated_self_check() -> Result<(), String> {
    // Fail closed before creating an owner HWND or opening/emptying any clipboard.
    verify_current_isolation()?;
    crate::win32::verification::native_edit_exercise()?;
    // This thread is on a verified private, noninteractive station; no query of
    // or binding to the user's input desktop is needed for the generated fixture.
    ime::prepare_hidden_worker()?;
    let owner = unsafe {
        CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("Owned clipboard fixture").as_ptr(),
            0,
            0,
            0,
            1,
            1,
            0,
            0,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if owner == 0 {
        return Err(system_error("创建剪贴板测试所有者"));
    }
    let result = (|| {
        let image = RgbaImage::new(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 0, 255, 255, 10, 20, 30, 128, 40, 50, 60, 0,
            ],
        )
        .unwrap();
        copy(owner, &image)?;
        if unsafe { OpenClipboard(owner) } == 0 {
            return Err(system_error("回读图像剪贴板"));
        }
        let _open = Open;
        let mut png = Vec::new();
        harbor_capture_editor::write_png(&image, &mut png).unwrap();
        for (format, expected) in [
            (CF_DIB, dib(&image)?),
            (
                unsafe { RegisterClipboardFormatW(wide("PNG").as_ptr()) },
                png,
            ),
        ] {
            let handle = unsafe { GetClipboardData(format) } as HGLOBAL;
            if handle.is_null() {
                return Err("剪贴板缺少预期图像格式。".to_owned());
            }
            let size = unsafe { GlobalSize(handle) };
            let ptr = unsafe { GlobalLock(handle) };
            if ptr.is_null() {
                return Err(system_error("回读剪贴板数据"));
            }
            let matches = size >= expected.len()
                && unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), expected.len()) }
                    == expected;
            unsafe { GlobalUnlock(handle) };
            if !matches {
                return Err("剪贴板方向、RGBA 或 PNG 字节与生成输入不符。".to_owned());
            }
        }
        Ok(())
    })();
    unsafe { DestroyWindow(owner) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_isolation_requires_matching_guid_station_and_desktop_names() {
        let station = "HarborCaptureQAStation-0123456789abcdef0123456789abcdef";
        let desktop = "HarborCaptureQA-0123456789abcdef0123456789abcdef";
        assert_eq!(
            verify_isolation(station, desktop, station, desktop, 0),
            Ok(())
        );
        assert!(verify_isolation(station, desktop, "WinSta0", desktop, 0).is_err());
        assert!(verify_isolation(station, desktop, station, "Default", 0).is_err());
        assert!(verify_isolation(station, desktop, station, desktop, WSF_VISIBLE).is_err());
        assert!(verify_isolation(
            "HarborCaptureQAStation-0123456789abcdef0123456789abcdeg",
            desktop,
            station,
            desktop,
            0,
        )
        .is_err());
        assert!(verify_isolation(
            station,
            "HarborCaptureQA-fedcba9876543210fedcba9876543210",
            station,
            desktop,
            0,
        )
        .is_err());
    }

    #[test]
    fn clipboard_dib_has_bottom_up_bgra_and_white_alpha_fallback() {
        let image = RgbaImage::new(1, 2, vec![255, 0, 0, 255, 0, 0, 255, 128]).unwrap();
        let bytes = dib(&image).unwrap();
        assert_eq!(bytes.len(), 48);
        assert_eq!(&bytes[40..], &[255, 127, 127, 255, 0, 0, 255, 255]);
        assert_eq!(i32::from_le_bytes(bytes[8..12].try_into().unwrap()), 2);
    }
}
