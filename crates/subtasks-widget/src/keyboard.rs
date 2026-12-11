//! Route only checklist shortcuts. Text editing, Tab and native button Space keep their USER32 behavior.
use crate::control_ids as ids;
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{
            GetKeyState, IsWindowEnabled, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_MENU, VK_RETURN,
            VK_SHIFT, VK_SPACE,
        },
        WindowsAndMessaging::{
            GetDlgCtrlID, GetDlgItem, IsChild, SendMessageW, BM_CLICK, MSG, WM_KEYDOWN,
        },
    },
};

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Click(u32),
    Escape,
    ConsumeRepeat,
}

fn shortcut(
    target: u32,
    key: u16,
    ctrl: bool,
    alt: bool,
    shift: bool,
    repeat: bool,
) -> Option<Action> {
    if alt || shift {
        return None;
    }
    let action = match (ctrl, key, target) {
        (true, 0x4E, _) => Action::Click(ids::NEW_DRAFT),
        (true, 0x53, _) => Action::Click(ids::SAVE),
        (false, VK_RETURN, ids::EDIT) => Action::Click(ids::SAVE),
        (
            false,
            VK_RETURN,
            ids::NEW_DRAFT | ids::SAVE | ids::TOGGLE | ids::REMOVE | ids::RELOAD,
        ) => Action::Click(target),
        (false, VK_SPACE, ids::LIST) => Action::Click(ids::TOGGLE),
        (false, VK_DELETE, ids::LIST) => Action::Click(ids::REMOVE),
        (false, VK_ESCAPE, _) => Action::Escape,
        _ => return None,
    };
    Some(if repeat {
        Action::ConsumeRepeat
    } else {
        action
    })
}

pub(crate) fn handle(window: HWND, msg: &MSG, escape: impl FnOnce()) -> bool {
    if msg.message != WM_KEYDOWN
        || (msg.hwnd != window && unsafe { IsChild(window, msg.hwnd) } == 0)
    {
        return false;
    }
    let Ok(key) = u16::try_from(msg.wParam) else {
        return false;
    };
    let target = if msg.hwnd == window {
        0
    } else {
        unsafe { GetDlgCtrlID(msg.hwnd) as u32 }
    };
    let down = |k: u16| unsafe { GetKeyState(i32::from(k)) < 0 };
    match shortcut(
        target,
        key,
        down(VK_CONTROL),
        down(VK_MENU),
        down(VK_SHIFT),
        msg.lParam & (1 << 30) != 0,
    ) {
        Some(Action::Click(id)) => {
            let button = unsafe { GetDlgItem(window, id as i32) };
            if button != 0 && unsafe { IsWindowEnabled(button) } != 0 {
                unsafe {
                    SendMessageW(button, BM_CLICK, 0, 0);
                }
            }
            true
        }
        Some(Action::Escape) => {
            escape();
            true
        }
        Some(Action::ConsumeRepeat) => true,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_TAB;

    #[test]
    fn only_the_list_uses_space_and_delete_as_mutations() {
        for (target, key, action) in [
            (ids::LIST, VK_SPACE, ids::TOGGLE),
            (ids::LIST, VK_DELETE, ids::REMOVE),
            (ids::EDIT, VK_RETURN, ids::SAVE),
        ] {
            assert_eq!(
                shortcut(target, key, false, false, false, false),
                Some(Action::Click(action))
            );
            assert_eq!(
                shortcut(target, key, false, false, false, true),
                Some(Action::ConsumeRepeat)
            );
        }
        for key in [VK_SPACE, VK_DELETE, VK_TAB] {
            assert_eq!(shortcut(ids::EDIT, key, false, false, false, false), None);
        }
        assert_eq!(
            shortcut(ids::SAVE, VK_SPACE, false, false, false, false),
            None
        );
    }

    #[test]
    fn enter_activates_the_actual_focused_button_and_hold_does_not_repeat() {
        for target in [
            ids::NEW_DRAFT,
            ids::TOGGLE,
            ids::REMOVE,
            ids::SAVE,
            ids::RELOAD,
        ] {
            assert_eq!(
                shortcut(target, VK_RETURN, false, false, false, false),
                Some(Action::Click(target))
            );
            assert_eq!(
                shortcut(target, VK_RETURN, false, false, false, true),
                Some(Action::ConsumeRepeat)
            );
        }
        assert_eq!(
            shortcut(ids::EDIT, VK_ESCAPE, false, false, false, true),
            Some(Action::ConsumeRepeat)
        );
    }

    #[test]
    fn ctrl_shortcuts_leave_modified_text_and_altgr_to_the_native_control() {
        for (key, action) in [(0x4E, ids::NEW_DRAFT), (0x53, ids::SAVE)] {
            assert_eq!(
                shortcut(ids::EDIT, key, true, false, false, false),
                Some(Action::Click(action))
            );
            for (ctrl, alt, shift) in [
                (false, false, false),
                (true, true, false),
                (true, false, true),
            ] {
                assert_eq!(shortcut(ids::EDIT, key, ctrl, alt, shift, false), None);
            }
        }
    }
}
