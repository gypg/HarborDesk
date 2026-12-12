//! Explicit isolation for an external probe's never-input desktop.
//!
//! On Windows 10, destroying the last IME-enabled HWND on such a desktop can
//! block in CtfImmLastEnabledWndDestroy waiting for MSCTF's COM monitor. The
//! external probe must register its exact owned desktop, and we verify it here
//! before the first HWND/COM initialization. Normal run() never disables IME,
//! including while the workstation is locked or another desktop is active.
//! Hidden verification workers have no interactive text input of their own.

use super::{error, wide};
use std::{ffi::OsString, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER, HANDLE},
    System::{
        StationsAndDesktops::{
            CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
            DESKTOP_READOBJECTS, UOI_NAME,
        },
        Threading::GetCurrentThreadId,
    },
    UI::Input::Ime::ImmDisableIME,
};

pub(super) const TEST_DESKTOP_ENV: &str = "HARBOR_SETTINGS_QA_DESKTOP";
const TEST_DESKTOP_PREFIX: &str = "HarborSettingsQA-";

fn registered_name(name: &str) -> bool {
    name.strip_prefix(TEST_DESKTOP_PREFIX)
        .is_some_and(|token| token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn verify_registration(expected: &str, actual: &[u16], input: &[u16]) -> Result<(), String> {
    if !registered_name(expected) {
        return Err("设置测试桌面登记格式无效。".to_owned());
    }
    let expected = wide(expected);
    if actual != &expected[..expected.len() - 1] {
        return Err("设置测试登记与当前线程桌面不符。".to_owned());
    }
    if actual == input {
        return Err("设置测试桌面已成为输入桌面，保留输入法并终止测试启动。".to_owned());
    }
    Ok(())
}

fn object_name(handle: HANDLE) -> Result<Vec<u16>, String> {
    let mut bytes = 0u32;
    let first = unsafe { GetUserObjectInformationW(handle, UOI_NAME, null_mut(), 0, &mut bytes) };
    if first != 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
        return Err(error("查询设置测试桌面名称长度"));
    }
    if bytes < 2 || bytes > 65_536 || bytes % size_of::<u16>() as u32 != 0 {
        return Err("设置测试桌面名称长度无效。".to_owned());
    }
    let mut value = vec![0u16; bytes as usize / size_of::<u16>()];
    if unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            value.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        )
    } == 0
    {
        return Err(error("读取设置测试桌面名称"));
    }
    if value.pop() != Some(0) || value.contains(&0) {
        return Err("设置测试桌面名称无效。".to_owned());
    }
    Ok(value)
}

fn prepare_registration(
    expected: Option<OsString>,
    inspect: impl FnOnce() -> Result<(Vec<u16>, Vec<u16>), String>,
    disable: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let Some(expected) = expected else {
        // No desktop queries and no IME calls in an ordinary launch.
        return Ok(());
    };
    let expected = expected
        .into_string()
        .map_err(|_| "设置测试桌面登记不是有效文本。".to_owned())?;
    if !registered_name(&expected) {
        return Err("设置测试桌面登记格式无效。".to_owned());
    }
    let (actual, input) = inspect()?;
    verify_registration(&expected, &actual, &input)?;
    disable()
}

fn inspect_desktops() -> Result<(Vec<u16>, Vec<u16>), String> {
    let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    if desktop == 0 {
        return Err(error("查询设置窗口线程桌面"));
    }
    let actual = object_name(desktop)?;
    let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if input == 0 {
        return Err(error("核对设置测试输入桌面"));
    }
    let input_name = object_name(input);
    let closed = unsafe { CloseDesktop(input) };
    let input_name = input_name?;
    if closed == 0 {
        return Err(error("释放设置测试输入桌面句柄"));
    }
    Ok((actual, input_name))
}

pub(super) fn prepare_registered_test_thread() -> Result<(), String> {
    prepare_registration(
        std::env::var_os(TEST_DESKTOP_ENV),
        inspect_desktops,
        prepare_hidden_worker,
    )
}

/// The hidden self-check passes the handle it created and still owns. The
/// current thread must actually be bound to that exact non-input desktop.
pub(super) fn prepare_owned_test_thread(owned: HANDLE) -> Result<(), String> {
    if owned == 0 || unsafe { GetThreadDesktop(GetCurrentThreadId()) } != owned {
        return Err("设置自检线程不属于已创建的私有桌面。".into());
    }
    let (actual, input) = inspect_desktops()?;
    if actual != object_name(owned)? || actual == input {
        return Err("设置自检桌面归属或未激活条件不符。".into());
    }
    prepare_hidden_worker()
}

pub(super) fn prepare_hidden_worker() -> Result<(), String> {
    // Only the dedicated probe thread, never all process threads (DWORD -1).
    if unsafe { ImmDisableIME(GetCurrentThreadId()) } == 0 {
        return Err(error("隔离设置测试线程输入法窗口"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(value: &str) -> Vec<u16> {
        value.encode_utf16().collect()
    }

    #[test]
    fn only_an_exact_registered_never_input_test_desktop_is_accepted() {
        let name = "HarborSettingsQA-0123456789abcdef0123456789abcdef";
        assert!(verify_registration(name, &units(name), &units("Default")).is_ok());
        assert!(verify_registration(name, &units("Default"), &units("Winlogon")).is_err());
        assert!(verify_registration(name, &units(name), &units(name)).is_err());
        assert!(
            verify_registration(name, &units(&format!("{name}-other")), &units("Default")).is_err()
        );
        for invalid in [
            "Default",
            "Winlogon",
            "",
            "HarborSettingsQA-",
            "HarborSettingsQA-1234",
            "HarborSettingsQA-0123456789abcdef0123456789abcdeg",
            "winsta0\\HarborSettingsQA-0123456789abcdef0123456789abcdef",
        ] {
            assert!(!registered_name(invalid), "accepted {invalid:?}");
        }
    }

    #[test]
    fn ordinary_launch_never_queries_desktops_or_changes_ime() {
        prepare_registration(
            None,
            || panic!("ordinary launch queried another desktop"),
            || panic!("ordinary launch disabled IME"),
        )
        .unwrap();
    }

    #[test]
    fn invalid_registration_or_input_desktop_cannot_disable_ime() {
        prepare_registration(
            Some(OsString::from("Default")),
            || panic!("invalid registration reached desktop APIs"),
            || panic!("invalid registration disabled IME"),
        )
        .unwrap_err();
        let name = "HarborSettingsQA-0123456789abcdef0123456789abcdef";
        for (actual, input) in [("Default", "Winlogon"), (name, name)] {
            prepare_registration(
                Some(OsString::from(name)),
                || Ok((units(actual), units(input))),
                || panic!("unverified or input desktop disabled IME"),
            )
            .unwrap_err();
        }
        let mut disabled = false;
        prepare_registration(
            Some(OsString::from(name)),
            || Ok((units(name), units("Default"))),
            || {
                disabled = true;
                Ok(())
            },
        )
        .unwrap();
        assert!(disabled);
    }

    #[test]
    fn failed_desktop_query_and_non_unicode_registration_keep_ime() {
        use std::os::windows::ffi::OsStringExt;
        let name = "HarborSettingsQA-0123456789abcdef0123456789abcdef";
        let error = prepare_registration(
            Some(OsString::from(name)),
            || Err("injected desktop query failure".to_owned()),
            || panic!("failed desktop query disabled IME"),
        )
        .unwrap_err();
        assert_eq!(error, "injected desktop query failure");
        prepare_registration(
            Some(OsString::from_wide(&[0xd800])),
            || panic!("invalid Unicode reached desktop APIs"),
            || panic!("invalid Unicode disabled IME"),
        )
        .unwrap_err();
    }
}
