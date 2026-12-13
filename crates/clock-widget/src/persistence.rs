//! Exact-snapshot compare under a persistent OS writer lock, then atomic replace.
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
pub(crate) trait Validate {
    fn validate(&self) -> Result<(), String>;
}
impl Validate for crate::appearance::Preferences {
    fn validate(&self) -> Result<(), String> {
        self.validate()
    }
}
pub(crate) struct Journal<T> {
    dir: PathBuf,
    name: String,
    snapshot: Option<Vec<u8>>,
    pub value: Option<T>,
}
pub(crate) fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let m = match fs::symlink_metadata(path) {
        Ok(v) => v,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !m.is_file() || m.len() > 128 * 1024 {
        return Err("配置不是普通文件或超过大小限制".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("配置是重解析点".into());
        }
    }
    let mut b = Vec::new();
    File::open(path)
        .and_then(|f| f.take(128 * 1024 + 1).read_to_end(&mut b))
        .map_err(|e| e.to_string())?;
    if b.len() > 128 * 1024 {
        return Err("配置过大".into());
    }
    Ok(Some(b))
}
impl<T: Serialize + DeserializeOwned + Clone + PartialEq + Validate> Journal<T> {
    pub fn open(dir: &Path, name: &str) -> Result<Self, String> {
        let snapshot = read_bytes(&dir.join(name))?;
        let value = match &snapshot {
            Some(b) => {
                let v: T = serde_json::from_slice(b).map_err(|e| e.to_string())?;
                v.validate()?;
                Some(v)
            }
            None => None,
        };
        Ok(Self {
            dir: dir.to_owned(),
            name: name.into(),
            snapshot,
            value,
        })
    }
    pub fn save(&mut self, value: T) -> Result<(), String> {
        value.validate()?;
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let lock = self.dir.join(format!(".{}.writer.lock", self.name));
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        // Never unlink this lock: Windows releases exclusivity when this handle closes.
        let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
        let _guard = loop {
            match options.open(&lock) {
                Ok(f) => break f,
                Err(e)
                    if matches!(e.raw_os_error(), Some(32 | 33))
                        && std::time::Instant::now() < until =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(e) => return Err(format!("配置写入锁：{e}")),
            }
        };
        let target = self.dir.join(&self.name);
        if read_bytes(&target)? != self.snapshot {
            return Err("配置已被其他写入者更改，请重新打开时钟".into());
        }
        if self.value.as_ref() == Some(&value) {
            return Ok(());
        }
        let mut bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let (temp, mut file) = (0..1024)
            .find_map(|n| {
                let p = self.dir.join(format!(
                    ".{}-{}-{stamp}-{n}.tmp",
                    self.name,
                    std::process::id()
                ));
                match OpenOptions::new().write(true).create_new(true).open(&p) {
                    Ok(f) => Some(Ok((p, f))),
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => None,
                    Err(e) => Some(Err(e.to_string())),
                }
            })
            .ok_or("临时配置文件已用尽")??;
        let result = (|| -> Result<(), String> {
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
            drop(file);
            if read_bytes(&target)? != self.snapshot {
                return Err("配置在提交前发生变化".into());
            }
            replace(&temp, &target, self.snapshot.is_some())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result?;
        self.snapshot = Some(bytes);
        self.value = Some(value);
        Ok(())
    }
}
#[cfg(windows)]
fn replace(from: &Path, to: &Path, existing: bool) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    // Rust file I/O accepts ordinary long paths. Match it at the raw Win32
    // rename boundary without changing writer locks, snapshots or flags.
    let from = fs::canonicalize(from).map_err(|e| e.to_string())?;
    let parent = fs::canonicalize(to.parent().ok_or("配置目标缺少目录")?)
        .map_err(|e| e.to_string())?;
    let to = parent.join(to.file_name().ok_or("配置目标缺少文件名")?);
    let a: Vec<u16> = from.as_os_str().encode_wide().chain([0]).collect();
    let b: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
    if unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_WRITE_THROUGH
                | if existing {
                    MOVEFILE_REPLACE_EXISTING
                } else {
                    0
                },
        )
    } == 0
    {
        Err(std::io::Error::last_os_error().to_string())
    } else {
        Ok(())
    }
}
#[cfg(not(windows))]
fn replace(from: &Path, to: &Path, _: bool) -> Result<(), String> {
    fs::rename(from, to).map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests;
