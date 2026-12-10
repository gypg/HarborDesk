//! Two explicitly clicked Shell operations. No tray enumeration or Explorer internals.
use super::*;
use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, Shell::ShellExecuteW};

pub(super) fn settings(hwnd: HWND, uri: &str) -> Result<(), String> {
    let value = unsafe {
        ShellExecuteW(
            hwnd,
            wide("open").as_ptr(),
            wide(uri).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if value <= 32 {
        Err(format!("Windows 设置未打开（代码 {value}）"))
    } else {
        Ok(())
    }
}

pub(super) fn focus_tray(hwnd: HWND) -> Result<(), String> {
    // Do not send a chord into an unrelated foreground app or interfere with held keys.
    unsafe {
        if GetForegroundWindow() != hwnd
            || [VK_MENU, VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN, 0x42]
                .iter()
                .any(|v| GetAsyncKeyState(i32::from(*v)) < 0)
        {
            return Err("请松开修饰键，或直接按 Win+B 进入通知区域。".into());
        }
        fn key(vk: u16, up: bool) -> INPUT {
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }
        }
        let keys = [
            key(VK_LWIN, false),
            key(0x42, false),
            key(0x42, true),
            key(VK_LWIN, true),
        ];
        let n = SendInput(4, keys.as_ptr(), size_of::<INPUT>() as i32);
        if n == 4 {
            return Ok(());
        }
        // Undo only the keys we pressed if Windows inserted a partial sequence.
        if n > 0 {
            let ups = if n == 2 { &keys[2..] } else { &keys[3..] };
            SendInput(ups.len() as u32, ups.as_ptr(), size_of::<INPUT>() as i32);
        }
        Err("系统未接收完整快捷键。请手动按 Win+B。".into())
    }
}
