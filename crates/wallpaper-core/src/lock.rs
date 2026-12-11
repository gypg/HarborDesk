use crate::store::Error;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(10);

/// Profile-level cross-process writer lock, released when its handle closes.
pub(crate) struct WriterLock {
    file: File,
    #[cfg(windows)]
    overlapped: Overlapped,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: isize,
}

impl WriterLock {
    pub(crate) fn acquire(path: &Path) -> Result<Self, Error> {
        let deadline = Instant::now() + LOCK_TIMEOUT;
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;

            const FILE_SHARE_READ: u32 = 0x1;
            loop {
                let file = match OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .share_mode(FILE_SHARE_READ)
                    .open(path)
                {
                    Ok(file) => file,
                    Err(error) if is_lock_conflict(&error) => {
                        if Instant::now() >= deadline {
                            return Err(Error::Busy);
                        }
                        thread::sleep(LOCK_POLL);
                        continue;
                    }
                    Err(error) => return Err(Error::Io(error.to_string())),
                };
                let mut overlapped = Overlapped::default();
                match windows_try_lock(&file, &mut overlapped) {
                    Ok(()) => return Ok(Self { file, overlapped }),
                    Err(error) if is_lock_conflict(&error) => {
                        drop(file);
                        if Instant::now() >= deadline {
                            return Err(Error::Busy);
                        }
                        thread::sleep(LOCK_POLL);
                    }
                    Err(error) => return Err(Error::Io(error.to_string())),
                }
            }
        }

        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;

            const LOCK_EX: i32 = 2;
            const LOCK_NB: i32 = 4;
            unsafe extern "C" {
                fn flock(fd: i32, operation: i32) -> i32;
            }

            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?;
            loop {
                if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
                    return Ok(Self { file });
                }
                let error = io::Error::last_os_error();
                if !matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::PermissionDenied
                ) {
                    return Err(Error::Io(error.to_string()));
                }
                if Instant::now() >= deadline {
                    return Err(Error::Busy);
                }
                thread::sleep(LOCK_POLL);
            }
        }

        #[cfg(not(any(unix, windows)))]
        {
            let _ = (path, deadline);
            Err(Error::Io(
                "cross-process wallpaper locking is unsupported on this platform".into(),
            ))
        }
    }
}

#[cfg(windows)]
fn is_lock_conflict(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33))
}

#[cfg(windows)]
fn windows_try_lock(file: &File, overlapped: &mut Overlapped) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;

    unsafe extern "system" {
        fn LockFileEx(
            file: isize,
            flags: u32,
            reserved: u32,
            bytes_low: u32,
            bytes_high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }

    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x2;
    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x1;
    if unsafe {
        LockFileEx(
            file.as_raw_handle() as isize,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            overlapped,
        )
    } != 0
    {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
impl Drop for WriterLock {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;

        unsafe extern "system" {
            fn UnlockFileEx(
                file: isize,
                reserved: u32,
                bytes_low: u32,
                bytes_high: u32,
                overlapped: *mut Overlapped,
            ) -> i32;
        }

        let _ = unsafe {
            UnlockFileEx(
                self.file.as_raw_handle() as isize,
                0,
                1,
                0,
                &mut self.overlapped,
            )
        };
    }
}
