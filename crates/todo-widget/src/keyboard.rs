//! Keyboard dispatch local to the task editor. Leave ordinary edit/list keys to USER32.

use crate::control_ids as ids;
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{
            GetKeyState, IsWindowEnabled, SetFocus, VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT,
            VK_TAB,
        },
        WindowsAndMessaging::{
            GetDlgCtrlID, GetDlgItem, GetNextDlgTabItem, IsChild, SendMessageW, BM_CLICK, MSG,
            WM_KEYDOWN,
        },
    },
};

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Tab { backwards: bool },
    Press(u32),
}

fn shortcut(key: u16, target: u32, ctrl: bool, alt: bool, shift: bool) -> Option<Action> {
    if alt {
        return None;
    } // leave system-menu shortcuts and AltGr text input alone
    if ctrl && !shift {
        return match key {
            0x53 => Some(Action::Press(ids::SAVE_TASK)), // Ctrl+S
            0x4e => Some(Action::Press(ids::NEW_TASK)),  // Ctrl+N
            _ => None,
        };
    }
    if !ctrl && key == VK_TAB {
        Some(Action::Tab { backwards: shift })
    } else if !ctrl
        && !shift
        && key == VK_RETURN
        && (ids::NEW_TASK..=ids::RECURRING_TASK).contains(&target)
    {
        Some(Action::Press(target))
    } else {
        None
    }
}

pub(crate) fn handle(window: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN
        || (msg.hwnd != window && unsafe { IsChild(window, msg.hwnd) } == 0)
    {
        return false;
    }
    let Ok(key) = u16::try_from(msg.wParam) else {
        return false;
    };
    let down = |vk: u16| unsafe { GetKeyState(i32::from(vk)) < 0 };
    let target = if msg.hwnd == window {
        0
    } else {
        unsafe { GetDlgCtrlID(msg.hwnd) as u32 }
    };
    match shortcut(key, target, down(VK_CONTROL), down(VK_MENU), down(VK_SHIFT)) {
        Some(Action::Tab { backwards }) => {
            let start = if msg.hwnd == window { 0 } else { msg.hwnd };
            let next = unsafe { GetNextDlgTabItem(window, start, i32::from(backwards)) };
            if next != 0 {
                unsafe {
                    SetFocus(next);
                }
            }
            true
        }
        Some(Action::Press(id)) => {
            // Holding Enter must not toggle a task repeatedly. A read-only
            // store disables Save for keyboard input just as for pointer input.
            let button = unsafe { GetDlgItem(window, id as i32) };
            if msg.lParam & (1 << 30) == 0 && button != 0 && unsafe { IsWindowEnabled(button) } != 0
            {
                unsafe {
                    SendMessageW(button, BM_CLICK, 0, 0);
                }
            }
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_traverses_in_both_directions_without_stealing_ctrl_tab() {
        for reverse in [true, false] {
            assert_eq!(
                shortcut(VK_TAB, ids::NOTES_EDIT, false, false, reverse),
                Some(Action::Tab { backwards: reverse })
            );
        }
        assert_eq!(shortcut(VK_TAB, ids::NOTES_EDIT, true, false, false), None);
    }

    #[test]
    fn plain_enter_belongs_to_notes_but_activates_focused_buttons() {
        assert_eq!(
            shortcut(VK_RETURN, ids::NOTES_EDIT, false, false, false),
            None
        );
        for id in ids::NEW_TASK..=ids::RECURRING_TASK {
            assert_eq!(
                shortcut(VK_RETURN, id, false, false, false),
                Some(Action::Press(id))
            );
        }
    }

    #[test]
    fn space_is_left_to_the_native_button_control() {
        assert_eq!(
            shortcut(0x20, ids::RECURRING_TASK, false, false, false),
            None,
            "the standard BUTTON window handles Space without custom interception"
        );
    }

    #[test]
    fn exact_control_chords_only_no_altgr_or_modified_letter_interception() {
        for (key, id) in [(0x53, ids::SAVE_TASK), (0x4e, ids::NEW_TASK)] {
            assert_eq!(
                shortcut(key, ids::TITLE_EDIT, true, false, false),
                Some(Action::Press(id))
            );
            for (ctrl, alt, shift) in [
                (false, false, false),
                (true, true, false),
                (true, false, true),
            ] {
                assert_eq!(shortcut(key, ids::TITLE_EDIT, ctrl, alt, shift), None);
            }
        }
    }
}
