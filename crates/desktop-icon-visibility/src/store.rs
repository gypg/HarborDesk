use crate::model::{Journal, MAX_RECORD_BYTES};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

pub const RECORD_NAME: &str = "desktop-icons-recovery-v1.json";
pub struct FileJournal {
    path: PathBuf,
    _profile_lock: File,
}
impl FileJournal {
    pub fn open(profile: &Path) -> Result<Self, String> {
        if !profile.is_absolute() {
            return Err("配置目录必须为绝对路径".into());
        }
        std::fs::create_dir_all(profile).map_err(|e| format!("配置目录不可用: {e}"))?;
        let canonical = profile.canonicalize().map_err(|e| e.to_string())?;
        let lock = canonical.join("desktop-icons.instance.lock");
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let file = options
            .open(lock)
            .map_err(|e| format!("配置已被另一管理窗口持有或无法加锁: {e}"))?;
        Ok(Self {
            path: canonical.join(RECORD_NAME),
            _profile_lock: file,
        })
    }
}
impl Journal for FileJournal {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        let file = match File::open(&self.path) {
            Ok(value) => value,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("读取恢复记录失败: {error}")),
        };
        if self
            .path
            .symlink_metadata()
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("恢复记录为链接，暂停使用".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_RECORD_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        // Retain the bounded oversized input so the model can display read-only.
        Ok(Some(bytes))
    }
    fn replace(&mut self, expected: &Option<Vec<u8>>, next: &[u8]) -> Result<(), String> {
        if &self.load()? != expected {
            return Err("恢复记录被外部改变，保留外部内容".into());
        }
        if next.len() > MAX_RECORD_BYTES {
            return Err("恢复记录超出大小限制".into());
        }
        if let Ok(value)=serde_json::from_slice::<serde_json::Value>(next) {
            if value.get("version").and_then(|v|v.as_u64())==Some(1) {
                let record=value.get("record").filter(|v|!v.is_null()).map(|v|serde_json::from_value::<crate::model::Record>(v.clone())).transpose().map_err(|e|e.to_string())?;
                let root=self.path.parent().ok_or("profile_path")?;
                let mut proof=crate::policy::ProofStore::open(root)?;
                proof.save(record)?;
            }
        }
        atomic_write(&self.path, next)
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let parent = path.parent().ok_or("缺少文件目录")?;
    let tmp = parent.join(format!(
        ".desktop-icons-{}-{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut created = false;
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        created = true;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::{
                MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
            };
            let from: Vec<_> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
            let to: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            if unsafe {
                MoveFileExW(
                    from.as_ptr(),
                    to.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            } == 0
            {
                return Err(format!("原子保存失败: {}", std::io::Error::last_os_error()));
            }
        }
        #[cfg(not(windows))]
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if result.is_err() && created {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

/// Kernel-held per-target lease, independent of profile. A process crash closes
/// the handle. Named events avoid the same-thread recursive mutex loophole.
#[cfg(windows)]
pub struct TargetLease(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl TargetLease {
    pub fn acquire(scope: &str) -> Result<Self, String> {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS},
            System::Threading::CreateEventW,
        };
        // Two independent hashes keep the name bounded. A collision refuses
        // ownership rather than allowing concurrent writers.
        fn hash(bytes: &[u8], seed: u64) -> u64 {
            bytes
                .iter()
                .fold(seed, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
        }
        let name = format!(
            "Local\\HarborDesk.DesktopIcons.v1.{:016x}{:016x}",
            hash(scope.as_bytes(), 0xcbf29ce484222325),
            hash(scope.as_bytes(), 0x84222325cbf29ce4)
        );
        let name: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
        unsafe { windows_sys::Win32::Foundation::SetLastError(0) };
        let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
        if handle == 0 {
            return Err(format!(
                "桌面所有权登记失败: {}",
                std::io::Error::last_os_error()
            ));
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe { CloseHandle(handle) };
            return Err("此桌面已被另一个配置或管理窗口持有".into());
        }
        Ok(Self(handle))
    }
}
#[cfg(windows)]
impl Drop for TargetLease {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
