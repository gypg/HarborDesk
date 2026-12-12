use super::Times;
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
pub const FILE_NAME: &str = "calendar-schedule-v1.json";
const LIMIT: u64 = 2 * 1024 * 1024;
pub struct TimeStore {
    pub(crate) dir: PathBuf,
    snapshot: Option<Vec<u8>>,
    times: Times,
}
impl TimeStore {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let snapshot = read(&dir.join(FILE_NAME))?;
        let times = match &snapshot {
            None => Times::empty(),
            Some(b) => serde_json::from_slice::<Times>(b)
                .map_err(|e| format!("时间记录损坏，保留原字节：{e}"))?,
        };
        times.validate()?;
        Ok(Self {
            dir: dir.into(),
            snapshot,
            times,
        })
    }
    pub fn times(&self) -> &Times {
        &self.times
    }
    pub fn assert_current(&self) -> Result<(), String> {
        if read(&self.dir.join(FILE_NAME))? != self.snapshot {
            return Err("日程时间已变更，旧快照拒写；重载版本后可保留草稿重试".into());
        }
        Ok(())
    }
    pub fn save(&mut self, next: &Times) -> Result<(), String> {
        self.save_with(next, || Ok(()))
    }
    pub(super) fn save_with(
        &mut self,
        next: &Times,
        before: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        next.validate()?;
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let lockpath = self.dir.join(".calendar-schedule.writer");
        regular(&lockpath)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lockpath)
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|e| format!("日程时间写锁忙：{e}"))?;
        self.assert_current()?;
        if next.tasks == self.times.tasks && self.snapshot.is_some() {
            return Ok(());
        }
        let mut next = next.clone();
        next.generation = self
            .times
            .generation
            .checked_add(1)
            .ok_or("日程版本计数到达上限")?;
        let mut bytes = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp = self.dir.join(format!(
            ".calendar-schedule-{}-{nonce}.tmp",
            std::process::id()
        ));
        let result = (|| {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp)
                .map_err(|e| e.to_string())?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
            drop(file);
            before()?;
            self.assert_current()?;
            replace(&temp, &self.dir.join(FILE_NAME))?;
            Ok(())
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(temp);
            return Err(e);
        }
        self.times = next;
        self.snapshot = Some(bytes);
        Ok(())
    }
}
fn regular(path: &Path) -> Result<(), String> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    if !m.is_file() || m.file_type().is_symlink() || m.len() > LIMIT {
        return Err("日程记录不是有界普通文件".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("日程记录为重解析点".into());
        }
    }
    Ok(())
}
fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    regular(path)?;
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut b = Vec::new();
    f.take(LIMIT + 1)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.len() as u64 > LIMIT {
        return Err("日程记录过长".into());
    }
    Ok(Some(b))
}
#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let a: Vec<_> = from.as_os_str().encode_wide().chain([0]).collect();
    let b: Vec<_> = to.as_os_str().encode_wide().chain([0]).collect();
    if unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(std::io::Error::last_os_error().to_string())
    } else {
        Ok(())
    }
}
#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> Result<(), String> {
    fs::rename(from, to).map_err(|e| e.to_string())
}
