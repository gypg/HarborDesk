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
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, IsWindow, WS_POPUP};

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
