//! Only user transitions, completed moves, and expiry are written; never write on a clock tick alone.
use crate::rules::{SavedTimer, TimerState};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

const NAME: &str = "clock-v1.json";
const LIMIT: u64 = 16 * 1024;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub version: u32,
    pub timer: SavedTimer,
    pub last_seconds: f64,
    pub position: Option<(i32, i32)>,
}
impl Record {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("尚不支持时钟配置版本 {}", self.version));
        }
        if !(1.0..=86_400.0).contains(&self.last_seconds) {
            return Err("默认时长超出范围".into());
        }
        TimerState::restore(&self.timer)?;
        Ok(())
    }
}

pub(crate) fn directory() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("HarborDesk/Clock"))
        .ok_or_else(|| "找不到时钟配置目录".into())
}

pub(crate) struct Store {
    dir: PathBuf,
    pub saved: Option<Record>,
}

fn read(path: &Path) -> Result<Option<Record>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() || meta.len() > LIMIT {
        return Err("时钟配置的类型或大小不正确".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err("时钟配置不是普通文件".into());
        }
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("时钟配置过大".into());
    }
    let r: Record = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    r.validate()?;
    Ok(Some(r))
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let saved = read(&dir.join(NAME))?;
        Ok(Self {
            dir: dir.to_owned(),
            saved,
        })
    }
    /// Called by the process holding the per-directory instance handle. A newer file wins over stale UI.
    pub fn save(&mut self, record: Record) -> Result<(), String> {
        record.validate()?;
        let target = self.dir.join(NAME);
        if read(&target)? != self.saved {
            return Err("配置已被其他程序更改，请重新打开时钟".into());
        }
        if self.saved.as_ref() == Some(&record) {
            return Ok(());
        }
        let mut bytes = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let (tmp, mut f) = loop {
            let tmp = self.dir.join(format!(
                ".clock-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match OpenOptions::new().write(true).create_new(true).open(&tmp) {
                Ok(f) => break (tmp, f),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        };
        let res = (|| {
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, &target)
        })();
        if let Err(e) = res {
            let _ = fs::remove_file(tmp);
            return Err(e.to_string());
        }
        self.saved = Some(record);
        Ok(())
    }
}
