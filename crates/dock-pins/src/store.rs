//! Commit an explicitly edited layout. Never migrate, truncate, or repair the user's v2 Edge file.
use crate::Layout;
use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_DELETE_ON_CLOSE,
};

pub const FILE: &str = "dock-pins-v3.json";
const MAX_BYTES: u64 = 256 * 1024;
pub fn directory() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|x| x.is_absolute())
        .map(|x| x.join("HarborDesk/InteractiveDock"))
        .ok_or_else(|| "找不到用户的本地配置目录。".into())
}
fn err(e: impl std::fmt::Display) -> String {
    format!("固定项配置：{e}")
}
pub fn load(dir: &Path) -> Result<Layout, String> {
    if !dir.is_absolute() {
        return Err(err("配置目录必须是绝对路径"));
    }
    let path = dir.join(FILE);
    let meta = match fs::symlink_metadata(&path) {
        Ok(v) => v,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Layout::default()),
        Err(e) => return Err(err(e)),
    };
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || meta.len() > MAX_BYTES
    {
        return Err(err("文件类型或大小不正确"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(err)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(err("配置过大"));
    }
    let layout: Layout = serde_json::from_slice(&bytes).map_err(err)?;
    layout.validate()?;
    Ok(layout)
}

/// Compare and replace under a per-directory Win32 sharing lock. A stale window must reload.
pub fn commit(dir: &Path, previous: &Layout, next: &Layout) -> Result<(), String> {
    next.validate()?;
    if !dir.is_absolute() {
        return Err(err("配置目录必须是绝对路径"));
    }
    fs::create_dir_all(dir).map_err(err)?;
    let _lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(dir.join("dock-pins-v3.lock"))
        .map_err(|e| format!("暂时无法锁定固定项配置：{e}"))?;
    if load(dir)? != *previous {
        return Err("另一个窗口已经更改布局，请重新加载后再操作。".into());
    }
    if previous == next {
        return Ok(());
    }
    let mut data = serde_json::to_vec_pretty(next).map_err(err)?;
    data.push(b'\n');
    if data.len() as u64 > MAX_BYTES {
        return Err(err("配置过大"));
    }
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let (path, mut f) = loop {
        let tmp = dir.join(format!(
            ".dock-pins-{}-{}.tmp",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new().create_new(true).write(true).open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(err(e)),
        }
    };
    let res = (|| {
        f.write_all(&data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&path, dir.join(FILE))
    })();
    if res.is_err() {
        let _ = fs::remove_file(path);
    }
    res.map_err(err)
}
