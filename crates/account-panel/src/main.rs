#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
fn main() {
    if let Err(error) = harbor_account_panel::run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        let message = harbor_account_core::crypto::wide(&format!("账号面板启动失败：{error}"));
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                0,
                message.as_ptr(),
                harbor_account_core::crypto::wide("HarborDock 账号").as_ptr(),
                0x10,
            );
        }
        std::process::exit(1);
    }
}
#[cfg(not(windows))]
fn main() {
    eprintln!("HarborDock account panel requires Windows");
    std::process::exit(1);
}
