//! Production-only public Win32 AppBar adapter. Tests inject AppBar instead.
use crate::{
    guarded::{AppBar, Guarded},
    journal::{FileJournal, Lease, RootLock},
    Error, Identity, Snapshot,
};
use std::path::PathBuf;
use windows_sys::Win32::{
    Foundation::*,
    System::{
        Com::CoTaskMemFree, RemoteDesktop::ProcessIdToSessionId,
        SystemInformation::GetWindowsDirectoryW, Threading::*,
    },
    UI::{Shell::*, WindowsAndMessaging::*},
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

unsafe fn identity(hwnd: HWND) -> Result<Identity, Error> {
    let mut class = [0u16; 64];
    let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
    if n <= 0 || String::from_utf16_lossy(&class[..n as usize]) != "Shell_TrayWnd" {
        return Err(Error::new("shell_unavailable"));
    }
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let process = OpenProcess(
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
        0,
        pid,
    );
    if process == 0 {
        return Err(Error::new("shell_unavailable"));
    }
    let result = (|| {
        let mut path = [0u16; 32768];
        let mut size = path.len() as u32;
        let mut windows = [0u16; 32768];
        let n = GetWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32);
        let mut birth: FILETIME = std::mem::zeroed();
        let mut exit = birth;
        let mut kernel = birth;
        let mut user = birth;
        let mut session = 0;
        let mut our_session = 0;
        if QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut size) == 0
            || n == 0
            || n as usize >= windows.len()
            || GetProcessTimes(process, &mut birth, &mut exit, &mut kernel, &mut user) == 0
            || ProcessIdToSessionId(pid, &mut session) == 0
            || ProcessIdToSessionId(GetCurrentProcessId(), &mut our_session) == 0
            || session != our_session
            || WaitForSingleObject(process, 0) != WAIT_TIMEOUT
        {
            return Err(Error::new("shell_unavailable"));
        }
        let expected = format!(
            "{}\\explorer.exe",
            String::from_utf16_lossy(&windows[..n as usize])
        );
        if !String::from_utf16_lossy(&path[..size as usize]).eq_ignore_ascii_case(&expected) {
            return Err(Error::new("shell_unavailable"));
        }
        Ok(Identity {
            hwnd: hwnd as u64,
            pid,
            created: ((birth.dwHighDateTime as u64) << 32) | birth.dwLowDateTime as u64,
            session,
        })
    })();
    CloseHandle(process);
    result
}

pub struct NativeAppBar {
    calls: u64,
}
impl NativeAppBar {
    pub(crate) fn new() -> Self {
        Self { calls: 0 }
    }
}
impl AppBar for NativeAppBar {
    fn snapshot(&mut self) -> Result<Snapshot, Error> {
        unsafe {
            let class = wide("Shell_TrayWnd");
            let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
            if hwnd == 0 {
                return Err(Error::new("shell_unavailable"));
            }
            let before = identity(hwnd)?;
            // Do not confuse an unavailable/hung Shell with flags == 0.
            let mut response = 0;
            if SendMessageTimeoutW(
                hwnd,
                WM_NULL,
                0,
                0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                300,
                &mut response,
            ) == 0
            {
                return Err(Error::new("shell_unavailable"));
            }
            let mut data: APPBARDATA = std::mem::zeroed();
            data.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
            data.hWnd = hwnd;
            let flags = SHAppBarMessage(ABM_GETSTATE, &mut data);
            if flags > u32::MAX as usize
                || identity(hwnd)? != before
                || FindWindowW(class.as_ptr(), std::ptr::null()) != hwnd
            {
                return Err(Error::new("explorer_changed"));
            }
            Ok(Snapshot {
                identity: before,
                flags: flags as u32,
            })
        }
    }
    fn set_flags(&mut self, expected: &Snapshot, flags: u32) -> Result<(), Error> {
        let final_state = self.snapshot()?;
        if final_state.identity != expected.identity {
            return Err(Error::new("explorer_changed"));
        }
        if final_state.flags != expected.flags {
            return Err(Error::new("state_raced"));
        }
        if (flags ^ final_state.flags) & !1 != 0 {
            return Err(Error::new("bit_scope"));
        }
        unsafe {
            let mut data: APPBARDATA = std::mem::zeroed();
            data.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
            data.hWnd = expected.identity.hwnd as HWND;
            data.lParam = flags as LPARAM;
            // ABM_SETSTATE has no reliable success value. Guarded confirms GETSTATE.
            crate::context::require_interactive()?;
            self.calls += 1;
            SHAppBarMessage(ABM_SETSTATE, &mut data);
        }
        Ok(())
    }
    fn setter_calls(&self) -> u64 {
        self.calls
    }
}

/// Session-wide mutex is acquired before any profile WAL, including across
/// different profiles. Abandonment grants the lock, never permission to restore.
pub struct ProductLock {
    mutex: HANDLE,
    owned: bool,
    _root: RootLock,
}
impl Lease for ProductLock {
    fn enter(&mut self) -> Result<(), Error> {
        let result = unsafe { WaitForSingleObject(self.mutex, 0) };
        if ![WAIT_OBJECT_0, WAIT_ABANDONED].contains(&result) {
            return Err(Error::new("busy"));
        }
        self.owned = true;
        Ok(())
    }
}
impl Drop for ProductLock {
    fn drop(&mut self) {
        unsafe {
            if self.owned {
                ReleaseMutex(self.mutex);
            }
            CloseHandle(self.mutex);
        }
    }
}
pub(crate) fn profile_root() -> Result<PathBuf, Error> {
    unsafe {
        let mut path = std::ptr::null_mut();
        if SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, 0, &mut path) < 0 || path.is_null() {
            return Err(Error::new("storage_unavailable"));
        }
        let mut n = 0;
        while n < 32768 && *path.add(n) != 0 {
            n += 1;
        }
        let result = if n == 32768 {
            Err(Error::new("storage_unavailable"))
        } else {
            use std::os::windows::ffi::OsStringExt;
            Ok(
                PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(
                    path, n,
                )))
                .join("HarborDesk")
                .join("TaskbarPreview"),
            )
        };
        CoTaskMemFree(path.cast());
        result
    }
}
pub(crate) fn lease_at(root: &std::path::Path, name: &str) -> Result<ProductLock, Error> {
    unsafe {
        let name = wide(name);
        let mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if mutex == 0 {
            return Err(Error::new("busy"));
        }
        let result = RootLock::acquire(root).map(|lock| ProductLock {
            mutex,
            owned: false,
            _root: lock,
        });
        if result.is_err() {
            CloseHandle(mutex);
        }
        result
    }
}
pub fn open_product() -> Result<(Guarded<NativeAppBar>, FileJournal, ProductLock), Error> {
    crate::context::require_interactive()?;
    let root = profile_root()?;
    let lease = lease_at(&root, "Local\\HarborDesk.TaskbarPreview.AutoHide.Owner.v1")?;
    Ok((
        Guarded::new(NativeAppBar::new()),
        FileJournal::new(&root),
        lease,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_lease_blocks_second_profile_and_releases_on_worker() {
        // Own named kernel objects and temporary files only; no AppBar instance.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harbor-taskbar34-lease-{}-{nonce}",
            std::process::id()
        ));
        let name = format!(
            "Local\\HarborDesk.Taskbar34.TestLease.{}.{nonce}",
            std::process::id()
        );
        let mut first = lease_at(&root.join("one"), &name).unwrap();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (end_tx, end_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            first.enter().unwrap();
            ready_tx.send(()).unwrap();
            end_rx.recv().unwrap();
        });
        ready_rx.recv().unwrap();
        let mut second = lease_at(&root.join("two"), &name).unwrap();
        assert_eq!(second.enter().unwrap_err().code, "busy");
        end_tx.send(()).unwrap();
        worker.join().unwrap();
        second.enter().unwrap();
        drop(second);
        std::fs::remove_dir_all(root).unwrap();
    }
}
