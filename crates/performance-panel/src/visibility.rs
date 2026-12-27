use windows_sys::Win32::{
    Foundation::HWND,
    System::{
        Power::{
            RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
            POWERBROADCAST_SETTING,
        },
        RemoteDesktop::{
            WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
            NOTIFY_FOR_THIS_SESSION,
        },
        SystemServices::GUID_SESSION_DISPLAY_STATUS,
    },
    UI::WindowsAndMessaging::{
        DEVICE_NOTIFY_WINDOW_HANDLE, PBT_POWERSETTINGCHANGE, WM_POWERBROADCAST,
        WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
    },
};

pub fn session_message(message: u32, reason: usize) -> bool {
    message == WM_WTSSESSION_CHANGE
        || (message == WM_POWERBROADCAST && reason == PBT_POWERSETTINGCHANGE as usize)
}

#[derive(Default)]
pub struct SessionWatch {
    session: HWND,
    power: HPOWERNOTIFY,
    locked: bool,
    display_off: bool,
}

impl SessionWatch {
    pub fn listen(hwnd: HWND) -> Self {
        unsafe {
            let registered = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
            Self {
                session: if registered != 0 { hwnd } else { 0 },
                power: RegisterPowerSettingNotification(
                    hwnd,
                    &GUID_SESSION_DISPLAY_STATUS,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                ),
                ..Self::default()
            }
        }
    }

    pub fn paused(&self) -> bool {
        self.locked || self.display_off
    }

    pub unsafe fn update(&mut self, message: u32, reason: usize, data: isize) -> Option<bool> {
        let before = self.paused();
        match (message, reason as u32) {
            (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => self.locked = true,
            (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => self.locked = false,
            (WM_POWERBROADCAST, PBT_POWERSETTINGCHANGE) if data != 0 => {
                let setting = data as *const POWERBROADCAST_SETTING;
                let id = std::ptr::addr_of!((*setting).PowerSetting).read_unaligned();
                let expected = GUID_SESSION_DISPLAY_STATUS;
                if id.data1 != expected.data1
                    || id.data2 != expected.data2
                    || id.data3 != expected.data3
                    || id.data4 != expected.data4
                    || std::ptr::addr_of!((*setting).DataLength).read_unaligned() != 4
                {
                    return None;
                }
                self.display_off = match std::ptr::addr_of!((*setting).Data)
                    .cast::<u32>()
                    .read_unaligned()
                {
                    0 => true,
                    1 | 2 => false,
                    _ => return None,
                };
            }
            _ => return None,
        }
        (self.paused() != before).then_some(self.paused())
    }
}

impl Drop for SessionWatch {
    fn drop(&mut self) {
        unsafe {
            if self.power != 0 {
                UnregisterPowerSettingNotification(self.power);
            }
            if self.session != 0 {
                WTSUnRegisterSessionNotification(self.session);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrelated_invalid_and_duplicate_settings_do_not_resume_or_restart_sampling() {
        let mut watch = SessionWatch::default();
        let mut notification = [0u32; 6];
        let payload = notification.as_mut_ptr();
        let mut send = || unsafe {
            watch.update(
                WM_POWERBROADCAST,
                PBT_POWERSETTINGCHANGE as usize,
                payload as isize,
            )
        };
        unsafe {
            payload.add(4).write(4);
            assert_eq!(send(), None);
            payload
                .cast::<windows_sys::core::GUID>()
                .write(GUID_SESSION_DISPLAY_STATUS);
            payload.add(4).write(1);
            assert_eq!(send(), None);
            payload.add(4).write(4);
            assert_eq!(send(), Some(true));
            assert_eq!(send(), None);
            payload.add(5).write(256);
            assert_eq!(send(), None);
            payload.add(5).write(2);
            assert_eq!(send(), Some(false));
            assert_eq!(
                watch.update(WM_POWERBROADCAST, PBT_POWERSETTINGCHANGE as usize, 0),
                None
            );
        }
    }
}
