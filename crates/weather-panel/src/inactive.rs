//! Runs window checks on a fresh thread attached to an unactivated desktop.

use std::ptr::null;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::System::{
    StationsAndDesktops::{
        CloseDesktop, CreateDesktopW, SetThreadDesktop, DESKTOP_CREATEWINDOW, DESKTOP_READOBJECTS,
        DESKTOP_WRITEOBJECTS,
    },
    Threading::GetCurrentThreadId,
};
use windows_sys::Win32::UI::Input::Ime::ImmDisableIME;

pub fn run<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (desktop, result) = std::thread::spawn(move || unsafe {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name: Vec<u16> = format!(
            "HarborWeatherCheck-{}-{}-{stamp}",
            std::process::id(),
            GetCurrentThreadId()
        )
        .encode_utf16()
        .chain([0])
        .collect();
        let desktop = CreateDesktopW(
            name.as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            null(),
        );
        if desktop == 0 {
            return Err(format!(
                "创建测试桌面失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let result = if SetThreadDesktop(desktop) == 0 {
            Err(format!(
                "附加测试桌面失败：{}",
                std::io::Error::last_os_error()
            ))
        } else if ImmDisableIME(GetCurrentThreadId()) == 0 {
            // This fresh private worker never takes keyboard input. Its first EDIT
            // must not start a default IME window: destroying the last one can
            // block in CtfImmLastEnabledWndDestroy waiting for a TSF COM server.
            // Use the actual thread ID, never the process-wide -1.
            Err("无法为隐藏天气检查隔离输入法窗口。".to_owned())
        } else {
            // Never switch the input desktop. Preserve the handle for the caller
            // even if the probe panics: USER32 releases thread-owned windows on exit.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(task)).unwrap_or_else(|panic| {
                let text = panic
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| panic.downcast_ref::<&str>().copied())
                    .unwrap_or("window check panicked");
                Err(text.to_owned())
            })
        };
        Ok((desktop, result))
    })
    .join()
    .map_err(|_| "测试桌面线程异常退出".to_owned())??;
    // Closing from the still-attached worker can return ERROR_BUSY for a
    // thread-lifetime window. The parent is not attached; join precedes close.
    if unsafe { CloseDesktop(desktop) } == 0 {
        let error = std::io::Error::last_os_error();
        return Err(match result {
            Err(reason) => format!("{reason}；释放测试桌面失败：{error}"),
            Ok(_) => format!("释放测试桌面失败：{error}"),
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::{
        Input::Ime::ImmGetDefaultIMEWnd,
        WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetWindowTextW, IsWindow, WS_POPUP},
    };

    #[test]
    fn hidden_edit_roundtrips_unicode_without_starting_a_default_ime_window() {
        let (readback, has_ime_window) = run(|| unsafe {
            let class: Vec<_> = "EDIT\0".encode_utf16().collect();
            let value: Vec<_> = "朝阳区\0".encode_utf16().collect();
            let edit = CreateWindowExW(
                0,
                class.as_ptr(),
                value.as_ptr(),
                WS_POPUP,
                0,
                0,
                100,
                30,
                0,
                0,
                0,
                null(),
            );
            if edit == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let has_ime_window = ImmGetDefaultIMEWnd(edit) != 0;
            let mut text = [0u16; 16];
            let n = GetWindowTextW(edit, text.as_mut_ptr(), text.len() as i32);
            if DestroyWindow(edit) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok((
                String::from_utf16_lossy(&text[..n as usize]),
                has_ime_window,
            ))
        })
        .unwrap();
        assert_eq!(readback, "朝阳区");
        assert!(
            !has_ime_window,
            "noninteractive worker started a default IME window"
        );
    }

    #[test]
    fn thread_owned_window_is_released_before_closing_the_private_desktop() {
        // A native control or IME may leave a thread-lifetime helper window.
        // This invisible STATIC deliberately has the same lifetime as its thread.
        let hwnd = run(|| {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    null(),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    0,
                    0,
                    0,
                    null(),
                )
            };
            if hwnd == 0 {
                Err(std::io::Error::last_os_error().to_string())
            } else {
                Ok(hwnd)
            }
        })
        .unwrap();
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
    }

    #[test]
    fn private_worker_keeps_the_probe_error_and_cleans_up_after_panic() {
        assert_eq!(
            run::<()>(|| Err("probe error".into())).unwrap_err(),
            "probe error"
        );
        assert_eq!(
            run::<()>(|| panic!("probe panic")).unwrap_err(),
            "probe panic"
        );
        assert_eq!(run(|| Ok(42)).unwrap(), 42);
    }
}
