use windows_sys::{
    core::w,
    Win32::{
        Foundation::{GetLastError, SetLastError, HWND},
        UI::WindowsAndMessaging::{
            GetLayeredWindowAttributes, GetPropW, GetWindowLongW, IsWindowVisible, RemovePropW,
            SetLayeredWindowAttributes, SetPropW, SetWindowLongW, ShowWindowAsync, GWL_EXSTYLE,
            LWA_ALPHA, SW_HIDE, SW_SHOWNA, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        },
    },
};

const MASK: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT;
const ORIGINAL: *const u16 = w!("HarborDock.Taskbar.OriginalStyle.v1");
const LAYER: *const u16 = w!("HarborDock.Taskbar.OriginalLayer.v1");
const COLOR: *const u16 = w!("HarborDock.Taskbar.OriginalColor.v1");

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

fn remember(hwnd: HWND) -> Result<(), String> {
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
        if SetPropW(hwnd, ORIGINAL, (style & MASK) as isize + 1) == 0 {
            RemovePropW(hwnd, COLOR);
            RemovePropW(hwnd, LAYER);
            return Err("无法保存原任务栏窗口样式".into());
        }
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
        if IsWindowVisible(hwnd) != 0 && ShowWindowAsync(hwnd, SW_HIDE) == 0 {
            return Err("无法收起任务栏窗口".into());
        }
    }
    Ok(())
}

fn restore(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let saved = GetPropW(hwnd, ORIGINAL);
        if saved != 0 {
            let style = (saved - 1) as u32;
            set_style(hwnd, style)?;
            if style & WS_EX_LAYERED != 0 {
                let color = GetPropW(hwnd, COLOR);
                let layer = GetPropW(hwnd, LAYER);
                if layer == 0 || color == 0 {
                    return Err("任务栏透明度恢复记录不完整".into());
                }
                let values = (layer - 1) as u32;
                if SetLayeredWindowAttributes(hwnd, (color - 1) as u32, values as u8, values >> 8)
                    == 0
                {
                    return Err("无法恢复原任务栏透明度".into());
                }
            }
            RemovePropW(hwnd, ORIGINAL);
            RemovePropW(hwnd, COLOR);
            RemovePropW(hwnd, LAYER);
        }
        if (saved != 0 || IsWindowVisible(hwnd) == 0) && ShowWindowAsync(hwnd, SW_SHOWNA) == 0 {
            return Err("无法重新显示任务栏窗口".into());
        }
    }
    Ok(())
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
        CreateWindowExW, DestroyWindow, LWA_COLORKEY, WS_EX_TOOLWINDOW, WS_POPUP,
    };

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
            DestroyWindow(hwnd);
        }
    }
}
