use windows_sys::{
    core::w,
    Win32::{
        Foundation::{GetLastError, SetLastError, HWND},
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{
            GetLayeredWindowAttributes, GetPropW, GetWindowLongW, GetWindowThreadProcessId,
            IsWindow, IsWindowVisible, RemovePropW, SetLayeredWindowAttributes, SetPropW,
            SetWindowLongW, ShowWindow, ShowWindowAsync, GWL_EXSTYLE,
            LWA_ALPHA, SW_HIDE, SW_SHOWNA, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        },
    },
};

const MASK: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT;
const ORIGINAL: *const u16 = w!("HarborDock.Taskbar.OriginalStyle.v1");
const LAYER: *const u16 = w!("HarborDock.Taskbar.OriginalLayer.v1");
const COLOR: *const u16 = w!("HarborDock.Taskbar.OriginalColor.v1");
const VISIBILITY: *const u16 = w!("HarborDock.Taskbar.OriginalVisibility.v1");

fn set_style(hwnd: HWND, style: u32) -> Result<(), String> {
    unsafe {
        let current = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let next = (current & !MASK) | (style & MASK);
        if current != next {
            SetLastError(0);
            if SetWindowLongW(hwnd, GWL_EXSTYLE, next as i32) == 0 && GetLastError() != 0 {
                return Err("无法调整任务栏窗口样式".into());
            }
        }
    }
    Ok(())
}

fn layer(hwnd: HWND) -> Option<(u32, u8, u32)> {
    let (mut color, mut alpha, mut flags) = (0, 255, 0);
    let ok = unsafe { GetLayeredWindowAttributes(hwnd, &mut color, &mut alpha, &mut flags) };
    (ok != 0).then_some((color, alpha, flags))
}

pub(super) fn is_owned(hwnd: HWND) -> bool {
    unsafe { GetPropW(hwnd, ORIGINAL) != 0 }
}

pub fn taskbar_needs_repair(hwnd: HWND) -> bool {
    unsafe {
        is_owned(hwnd)
            && (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & MASK != MASK
                || !matches!(layer(hwnd), Some((_, 0, LWA_ALPHA))))
    }
}

pub(super) fn remember(hwnd: HWND) -> Result<(), String> {
    unsafe {
        if is_owned(hwnd) {
            return Ok(());
        }
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if style & WS_EX_LAYERED != 0 {
            let (color, alpha, flags) = layer(hwnd).ok_or("无法读取原任务栏透明度")?;
            if SetPropW(hwnd, COLOR, color as isize + 1) == 0
                || SetPropW(hwnd, LAYER, ((flags << 8) | u32::from(alpha)) as isize + 1) == 0
            {
                RemovePropW(hwnd, COLOR);
                return Err("无法保存原任务栏透明度".into());
            }
        }
        let visibility = if IsWindowVisible(hwnd) == 0 { 1 } else { 2 };
        if SetPropW(hwnd, VISIBILITY, visibility) == 0
            || SetPropW(hwnd, ORIGINAL, (style & MASK) as isize + 1) == 0
        {
            RemovePropW(hwnd, VISIBILITY);
            RemovePropW(hwnd, COLOR);
            RemovePropW(hwnd, LAYER);
            return Err("无法保存原任务栏窗口样式".into());
        }
    }
    Ok(())
}

fn set_visibility(hwnd: HWND, visible: bool) -> Result<(), String> {
    let command = if visible { SW_SHOWNA } else { SW_HIDE };
    unsafe {
        if GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) == GetCurrentThreadId() {
            ShowWindow(hwnd, command);
        } else if ShowWindowAsync(hwnd, command) == 0 {
            return Err("无法调整任务栏窗口可见性".into());
        }
    }
    Ok(())
}

pub(super) fn ensure_visible(hwnd: HWND) -> Result<(), String> {
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        set_visibility(hwnd, true)?;
        for _ in 0..10 {
            if unsafe { IsWindowVisible(hwnd) } != 0 {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        return Err("Windows 任务栏仍不可见，请在资源管理器就绪后重试".into());
    }
    Ok(())
}

pub(super) fn hide(hwnd: HWND) -> Result<(), String> {
    remember(hwnd)?;
    set_style(hwnd, MASK)?;
    unsafe {
        if !matches!(layer(hwnd), Some((_, 0, LWA_ALPHA)))
            && SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA) == 0
        {
            return Err("无法隐藏任务栏窗口".into());
        }
        if IsWindowVisible(hwnd) != 0 {
            set_visibility(hwnd, false)?;
        }
    }
    Ok(())
}

fn restore(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let saved = GetPropW(hwnd, ORIGINAL);
        if saved == 0 {
            return Ok(());
        }
        let style = (saved - 1) as u32;
        set_style(hwnd, style)?;
        if style & WS_EX_LAYERED != 0 {
            let color = GetPropW(hwnd, COLOR);
            let encoded = GetPropW(hwnd, LAYER);
            if encoded == 0 || color == 0 {
                return Err("任务栏透明度恢复记录不完整".into());
            }
            let values = (encoded - 1) as u32;
            let original = ((color - 1) as u32, values as u8, values >> 8);
            if SetLayeredWindowAttributes(hwnd, original.0, original.1, original.2) == 0
                || layer(hwnd) != Some(original)
            {
                return Err("无法恢复原任务栏透明度".into());
            }
        }
        let visible = GetPropW(hwnd, VISIBILITY) != 1;
        set_visibility(hwnd, visible)?;
        for _ in 0..10 {
            if IsWindow(hwnd) != 0 && (IsWindowVisible(hwnd) != 0) == visible
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & MASK == style
            {
                RemovePropW(hwnd, ORIGINAL);
                RemovePropW(hwnd, COLOR);
                RemovePropW(hwnd, LAYER);
                RemovePropW(hwnd, VISIBILITY);
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err("Windows 尚未确认任务栏窗口已恢复".into())
    }
}

pub(super) fn restore_all(handles: &[HWND]) -> Result<(), String> {
    let mut result = Ok(());
    for &hwnd in handles {
        result = result.and(restore(hwnd));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, LWA_COLORKEY, PM_REMOVE,
        WS_EX_TOOLWINDOW, WS_POPUP,
    };

    #[test]
    fn delayed_show_keeps_ownership_until_the_window_is_visible() {
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), std::ptr::null(),
                WS_POPUP, -32000, -32000, 1, 1, 0, 0, 0, std::ptr::null());
            assert_ne!(hwnd, 0);
            ShowWindow(hwnd, SW_SHOWNA);
            hide(hwnd).unwrap();
            set_style(hwnd, 0).unwrap();
            assert!(std::thread::spawn(move || restore(hwnd)).join().unwrap().is_err());
            assert!(is_owned(hwnd));
            let mut message = std::mem::zeroed();
            while PeekMessageW(&mut message, hwnd, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
            assert_ne!(IsWindowVisible(hwnd), 0);
            restore(hwnd).unwrap();
            assert!(!is_owned(hwnd));
            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn reapplying_after_a_reveal_restores_preexisting_layer_and_unrelated_style() {
        unsafe {
            let original = WS_EX_LAYERED | WS_EX_TOOLWINDOW;
            let hwnd = CreateWindowExW(
                original,
                w!("STATIC"),
                std::ptr::null(),
                WS_POPUP,
                -32000,
                -32000,
                1,
                1,
                0,
                0,
                0,
                std::ptr::null(),
            );
            assert_ne!(hwnd, 0);
            let flags = LWA_ALPHA | LWA_COLORKEY;
            assert_ne!(SetLayeredWindowAttributes(hwnd, 0x123456, 175, flags), 0);
            let saved = layer(hwnd);
            hide(hwnd).unwrap();
            assert!(is_owned(hwnd));
            assert!(!taskbar_needs_repair(hwnd));
            assert_ne!(SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA), 0);
            assert!(taskbar_needs_repair(hwnd));
            hide(hwnd).unwrap();
            assert_eq!(layer(hwnd).unwrap().1, 0);
            restore_all(&[hwnd]).unwrap();
            assert_eq!(layer(hwnd), saved);
            assert_eq!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32, original);
            assert!(!is_owned(hwnd));
            assert_eq!(IsWindowVisible(hwnd), 0);
            restore_all(&[hwnd]).unwrap();
            assert_eq!(IsWindowVisible(hwnd), 0);
            ensure_visible(hwnd).unwrap();
            assert_ne!(IsWindowVisible(hwnd), 0);
            hide(hwnd).unwrap();
            assert_eq!(IsWindowVisible(hwnd), 0);
            restore_all(&[hwnd]).unwrap();
            assert_ne!(IsWindowVisible(hwnd), 0);
            assert!(!is_owned(hwnd));
            DestroyWindow(hwnd);
        }
    }
}
