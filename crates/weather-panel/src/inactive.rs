//! Runs window checks on a fresh thread attached to an unactivated desktop.

use std::ptr::null;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::System::{
    StationsAndDesktops::{
        CloseDesktop, CreateDesktopW, GetThreadDesktop, SetThreadDesktop, DESKTOP_CREATEWINDOW,
        DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
    },
    Threading::GetCurrentThreadId,
};

pub fn run<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    std::thread::spawn(move || unsafe {
        let previous = GetThreadDesktop(GetCurrentThreadId());
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name: Vec<u16> = format!("HarborWeatherCheck-{}-{stamp}", std::process::id())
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
        if SetThreadDesktop(desktop) == 0 {
            let error = std::io::Error::last_os_error();
            CloseDesktop(desktop);
            return Err(format!("附加测试桌面失败：{error}"));
        }
        // No SwitchDesktop call: this desktop never becomes the input desktop.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
        let restored = SetThreadDesktop(previous);
        let closed = CloseDesktop(desktop);
        if restored == 0 || closed == 0 {
            return Err(format!(
                "释放测试桌面失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        result.unwrap_or_else(|panic| {
            let text = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("window check panicked");
            Err(text.to_owned())
        })
    })
    .join()
    .map_err(|_| "测试桌面线程异常退出".to_owned())?
}
