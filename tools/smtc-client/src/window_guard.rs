//! Test-only, thread-scoped CBT hook. Installed on a suspended process that the
//! Python harness just created; never installed globally or on an existing app.
//! It prevents the owned process from activating a window during hidden testing.

#[cfg(windows)]
mod native {
    use std::{ffi::c_void, sync::atomic::{AtomicU32, Ordering}};
    use windows::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        UI::WindowsAndMessaging::{CallNextHookEx, CBT_CREATEWNDW},
    };

    const MAGIC: u32 = 0x534D5443;
    const WS_CHILD: i32 = 0x40000000;
    const WS_VISIBLE: i32 = 0x10000000;
    const WS_EX_NOACTIVATE: u32 = 0x08000000;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn GetEnvironmentVariableW(name: *const u16, value: *mut u16, size: u32) -> u32;
        fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        fn MapViewOfFile(mapping: *mut c_void, access: u32, high: u32, low: u32, size: usize) -> *mut c_void;
        fn UnmapViewOfFile(address: *const c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    // Each process has its own randomly named, 32-byte audit mapping. An exact
    // PID is written by the parent before ResumeThread; no path is exchanged.
    unsafe fn count(index: usize) {
        let key: Vec<u16> = "HARBOR_SMTC_GUARD_MAP\0".encode_utf16().collect();
        let mut name = [0u16; 160];
        let size = GetEnvironmentVariableW(key.as_ptr(), name.as_mut_ptr(), name.len() as u32);
        if size == 0 || size as usize >= name.len() {
            return;
        }
        let mapping = OpenFileMappingW(6, 0, name.as_ptr());
        if mapping.is_null() {
            return;
        }
        let view = MapViewOfFile(mapping, 6, 0, 0, 32);
        if !view.is_null() {
            let values = view.cast::<AtomicU32>();
            if (*values).load(Ordering::Acquire) == MAGIC
                && (*values.add(1)).load(Ordering::Acquire) == GetCurrentProcessId()
            {
                (*values.add(index)).fetch_add(1, Ordering::Relaxed);
            }
            UnmapViewOfFile(view);
        }
        CloseHandle(mapping);
    }

    pub(super) fn denied_event(code: i32, show_command: isize) -> Option<usize> {
        match code {
            5 => Some(2), // HCBT_ACTIVATE: reject before activation occurs.
            9 => Some(3), // HCBT_SETFOCUS: hidden controls must not acquire focus.
            1 if show_command != 0 => Some(4), // HCBT_MINMAX, except SW_HIDE.
            _ => None,
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn HarborSmtcCbt(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0 {
            count(6);
            if let Some(counter) = denied_event(code, lp.0) {
                count(counter);
                return LRESULT(1);
            }
            if code == 3 && lp.0 != 0 { // HCBT_CREATEWND
                let created = &mut *(lp.0 as *mut CBT_CREATEWNDW);
                if let Some(window) = created.lpcs.as_mut() {
                    if window.style & WS_CHILD == 0 {
                        window.style &= !WS_VISIBLE;
                        window.dwExStyle |= WS_EX_NOACTIVATE;
                        count(5);
                    }
                }
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn activation_and_focus_are_vetoed_but_hide_and_normal_messages_continue() {
            assert_eq!(denied_event(5, 0), Some(2));
            assert_eq!(denied_event(9, 0), Some(3));
            for show in [1, 2, 3, 4, 6, 7, 8, 9, 10, 11] {
                assert_eq!(denied_event(1, show), Some(4));
            }
            assert_eq!(denied_event(1, 0), None);
            assert_eq!(denied_event(-1, 1), None);
            assert_eq!(denied_event(3, 1), None);
            assert_eq!(denied_event(6, 1), None);
        }
    }
}
