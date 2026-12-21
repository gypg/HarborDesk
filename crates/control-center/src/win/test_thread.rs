//! Isolation only for a registered, never-input test thread before its first HWND.
//! Normal product code does not compile this module or alter the user's IME.
use std::{ffi::OsString, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND},
    System::{
        StationsAndDesktops::{
            CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
            DESKTOP_READOBJECTS, UOI_NAME,
        },
        Threading::GetCurrentThreadId,
    },
    UI::{
        Input::Ime::{
            ImmAssociateContextEx, ImmDisableIME, ImmGetContext, ImmGetDefaultIMEWnd,
            ImmReleaseContext, IACE_CHILDREN,
        },
        WindowsAndMessaging::GetWindowThreadProcessId,
    },
};

const REGISTRATION: &str = "HARBOR_ALMANAC_QA_DESKTOP";
const PREFIX: &str = "HarborAlmanacQA-";

fn registered_name(value: &str) -> bool {
    value.strip_prefix(PREFIX).is_some_and(|suffix| {
        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn verify(expected: &str, actual: &[u16], input: &[u16]) -> Result<(), String> {
    if !registered_name(expected) {
        return Err("控制中心测试桌面登记格式无效".into());
    }
    if actual != expected.encode_utf16().collect::<Vec<_>>() {
        return Err("控制中心测试登记与当前线程桌面不符".into());
    }
    if actual == input {
        return Err("控制中心测试桌面已成为输入桌面，保留输入法并终止测试".into());
    }
    Ok(())
}

fn prepare(
    expected: Option<OsString>,
    inspect: impl FnOnce() -> Result<(Vec<u16>, Vec<u16>), String>,
    disable: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let expected = expected
        .into_string()
        .map_err(|_| "控制中心测试桌面登记不是有效文本")?;
    if !registered_name(&expected) {
        return Err("控制中心测试桌面登记格式无效".into());
    }
    let (actual, input) = inspect()?;
    verify(&expected, &actual, &input)?;
    disable()
}

fn name(handle: HANDLE) -> Result<Vec<u16>, String> {
    let mut bytes = 0;
    if unsafe { GetUserObjectInformationW(handle, UOI_NAME, null_mut(), 0, &mut bytes) } != 0
        || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER
        || !(2..=1024).contains(&bytes)
        || bytes as usize % size_of::<u16>() != 0
    {
        return Err("控制中心测试无法读取桌面名称长度".into());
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
        || value.pop() != Some(0)
        || value.contains(&0)
    {
        return Err("控制中心测试无法读取桌面名称".into());
    }
    Ok(value)
}

fn inspect() -> Result<(Vec<u16>, Vec<u16>), String> {
    let current = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    if current == 0 {
        return Err("控制中心测试无法核对线程桌面".into());
    }
    let actual = name(current)?;
    let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if input == 0 {
        return Err("控制中心测试无法核对输入桌面".into());
    }
    let input_name = name(input);
    let closed = unsafe { CloseDesktop(input) };
    let input_name = input_name?;
    if closed == 0 {
        return Err("控制中心测试输入桌面句柄释放失败".into());
    }
    Ok((actual, input_name))
}

pub(super) fn prepare_registered() -> Result<bool, String> {
    let expected = std::env::var_os(REGISTRATION);
    let registered = expected.is_some();
    prepare(expected, inspect, || {
        // Never use DWORD -1: only this verified test thread is isolated.
        if unsafe { ImmDisableIME(GetCurrentThreadId()) } == 0 {
            return Err("控制中心测试线程输入法隔离失败".into());
        }
        Ok(())
    })?;
    Ok(registered)
}

#[allow(dead_code)]
pub(super) fn isolate_controls(hwnd: HWND, registered: bool) -> Result<(), String> {
    if !registered {
        return Ok(());
    }
    let expected = std::env::var(REGISTRATION).map_err(|_| "控制中心测试桌面登记已丢失")?;
    let (actual, input) = inspect()?;
    verify(&expected, &actual, &input)?;
    if unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) }
        != unsafe { GetCurrentThreadId() }
    {
        return Err("控制中心测试控件不属于当前测试线程".into());
    }
    // ImmDisableIME alone does not stop a focused EDIT's context activating TSF.
    // Only this verified worker's synthetic controls lose their input contexts.
    if unsafe { ImmAssociateContextEx(hwnd, 0, IACE_CHILDREN) } == 0 {
        return Err("控制中心测试控件输入上下文隔离失败".into());
    }
    Ok(())
}

#[allow(dead_code)]
pub(super) fn verify_controls(controls: &[HWND], registered: bool) -> Result<(), String> {
    if !registered {
        return Ok(());
    }
    for &control in controls {
        let context = unsafe { ImmGetContext(control) };
        if context != 0 {
            unsafe { ImmReleaseContext(control, context) };
            return Err("控制中心测试控件仍有输入上下文".into());
        }
        if unsafe { ImmGetDefaultIMEWnd(control) } != 0 {
            return Err("控制中心测试线程仍有默认输入法窗口".into());
        }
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
    fn unregistered_thread_never_inspects_desktops_or_disables_ime() {
        prepare(
            None,
            || panic!("unregistered thread inspected desktops"),
            || panic!("unregistered thread disabled IME"),
        )
        .unwrap();
    }

    #[test]
    fn malformed_registration_never_reaches_desktop_or_ime_apis() {
        for invalid in [
            "Default",
            "Winlogon",
            "",
            "HarborAlmanacQA-",
            "HarborAlmanacQA-0123456789abcdef0123456789abcdeg",
            "winsta0\\HarborAlmanacQA-0123456789abcdef0123456789abcdef",
        ] {
            prepare(
                Some(invalid.into()),
                || panic!("invalid registration inspected desktops"),
                || panic!("invalid registration disabled IME"),
            )
            .unwrap_err();
        }
    }

    #[test]
    fn mismatched_or_input_desktop_preserves_ime() {
        let expected = "HarborAlmanacQA-0123456789abcdef0123456789abcdef";
        for (actual, input) in [("Default", "Winlogon"), (expected, expected)] {
            prepare(
                Some(expected.into()),
                || Ok((units(actual), units(input))),
                || panic!("unverified thread disabled IME"),
            )
            .unwrap_err();
        }
        prepare(
            Some(expected.into()),
            || Err("cannot inspect input desktop".into()),
            || panic!("inspection failure disabled IME"),
        )
        .unwrap_err();
    }

    #[test]
    fn only_verified_never_input_registration_can_isolate_current_thread() {
        let expected = "HarborAlmanacQA-0123456789abcdef0123456789abcdef";
        let mut calls = 0;
        prepare(
            Some(expected.into()),
            || Ok((units(expected), units("Default"))),
            || {
                calls += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
    }
}
