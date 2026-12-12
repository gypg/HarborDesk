use crate::{
    scope::{ordinary_chain, ScopedRoot},
    State,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

pub const STORE_FILE_NAME: &str = "collections.json";
pub(crate) const MAX_BYTES: u64 = 32 * 1024 * 1024;
const VERSION: u32 = 2;
static NONCE: AtomicUsize = AtomicUsize::new(0);
pub(crate) fn nonce() -> String {
    format!(
        "{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        NONCE.fetch_add(1, Ordering::Relaxed)
    )
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadStatus {
    Fresh,
    Loaded,
    Recovered,
    CorruptRecovered,
    Protected,
}
#[derive(Debug)]
pub struct StoreError(pub String);
impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for StoreError {}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    root: String,
    state: State,
}
struct Lock {
    _file: File,
    #[cfg(not(windows))]
    path: PathBuf,
}
impl Lock {
    fn acquire(path: &Path) -> Result<Self, String> {
        let mut options = OpenOptions::new();
        options.write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.create(true).share_mode(0).custom_flags(0x0020_0000);
        }
        #[cfg(not(windows))]
        {
            options.create_new(true);
        }
        if path.exists() {
            ordinary_chain(path)?;
        }
        let file = options
            .open(path)
            .map_err(|e| format!("测试根目录已由另一收纳实例占用，或锁不可写：{e}"))?;
        Ok(Self {
            _file: file,
            #[cfg(not(windows))]
            path: path.into(),
        })
    }
}
#[cfg(not(windows))]
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) struct Store {
    path: PathBuf,
    scope: ScopedRoot,
    baseline: Option<Vec<u8>>,
    _lock: Lock,
    pub status: LoadStatus,
    pub detail: String,
    pub protected: bool,
}
impl Store {
    pub fn open(scope: ScopedRoot) -> Result<(Self, State), String> {
        scope.ensure_data()?;
        let lock = Lock::acquire(&scope.data_path().join("session.lock"))?;
        let path = scope.data_path().join(STORE_FILE_NAME);
        let baseline = read_optional(&path)?;
        let mut status = LoadStatus::Fresh;
        let mut detail = "首次使用此测试目录".to_owned();
        let mut protected = false;
        let state = match baseline.as_ref() {
            None => match read_optional(&sidecar(&path, ".bak"))? {
                Some(bytes) => match decode(&bytes, &scope) {
                    Ok(value) => {
                        status = LoadStatus::Recovered;
                        detail = "主状态缺失，使用上次备份".into();
                        value
                    }
                    Err(error) => {
                        status = LoadStatus::Protected;
                        protected = true;
                        detail = format!("备份不可读取：{error}");
                        State::defaults()
                    }
                },
                None => State::defaults(),
            },
            Some(bytes) => match decode(bytes, &scope) {
                Ok(value) => {
                    status = LoadStatus::Loaded;
                    detail = "已恢复集合、页签、顺序与宿主位置".into();
                    value
                }
                Err(DecodeError::Protected(reason)) => {
                    protected = true;
                    status = LoadStatus::Protected;
                    detail = reason;
                    State::defaults()
                }
                Err(DecodeError::Corrupt(reason)) => {
                    match read_optional(&sidecar(&path, ".bak"))? {
                        Some(backup) => match decode(&backup, &scope) {
                            Ok(value) => {
                                status = LoadStatus::Recovered;
                                detail = format!("主状态损坏，已使用备份：{reason}");
                                value
                            }
                            Err(DecodeError::Protected(reason)) => {
                                protected = true;
                                status = LoadStatus::Protected;
                                detail = reason;
                                State::defaults()
                            }
                            Err(_) => {
                                status = LoadStatus::CorruptRecovered;
                                detail =
                                    "主状态和备份损坏，默认布局待显式保存；原字节将独占保留".into();
                                State::defaults()
                            }
                        },
                        None => {
                            status = LoadStatus::CorruptRecovered;
                            detail = format!("主状态损坏，默认布局待显式保存：{reason}");
                            State::defaults()
                        }
                    }
                }
            },
        };
        Ok((
            Self {
                path,
                scope,
                baseline,
                _lock: lock,
                status,
                detail,
                protected,
            },
            state,
        ))
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn check_unchanged(&self) -> Result<(), String> {
        if self.protected {
            return Err(self.detail.clone());
        }
        if read_optional(&self.path)? != self.baseline {
            return Err("磁盘状态已被另一写入者修改；保留双方状态，关闭后重新加载".into());
        }
        Ok(())
    }
    pub fn commit(&mut self, state: &State) -> Result<(), String> {
        self.check_unchanged()?;
        self.scope.validate_state(state)?;
        let bytes = serde_json::to_vec_pretty(&Document {
            version: VERSION,
            root: self.scope.identity(),
            state: state.clone(),
        })
        .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("集合状态超过 32 MiB，未保存".into());
        }
        if self.baseline.as_ref() == Some(&bytes) {
            return Ok(());
        }
        if let Some(previous) = &self.baseline {
            match decode(previous, &self.scope) {
                Ok(_) => {
                    let backup = sidecar(&self.path, ".bak");
                    if let Some(existing) = read_optional(&backup)? {
                        match decode(&existing, &self.scope) {
                            Err(DecodeError::Protected(reason)) => return Err(reason),
                            Err(DecodeError::Corrupt(_)) => preserve(&backup, &existing)?,
                            Ok(_) => {}
                        }
                    }
                    atomic_write(&backup, previous)?;
                }
                Err(DecodeError::Protected(reason)) => return Err(reason),
                Err(DecodeError::Corrupt(_)) => preserve(&self.path, previous)?,
            }
        }
        self.check_unchanged()?;
        atomic_write(&self.path, &bytes)?;
        self.baseline = Some(bytes);
        self.status = LoadStatus::Loaded;
        Ok(())
    }
}
#[derive(Debug)]
enum DecodeError {
    Corrupt(String),
    Protected(String),
}
impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Corrupt(s) | Self::Protected(s) => f.write_str(s),
        }
    }
}
fn decode(bytes: &[u8], scope: &ScopedRoot) -> Result<State, DecodeError> {
    // 先识别未来版本，再执行当前版本的严格 schema，未来布局永不回写。
    let header: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    if header
        .get("version")
        .and_then(|v| v.as_u64())
        .is_some_and(|version| version > u64::from(VERSION))
    {
        return Err(DecodeError::Protected(
            "状态由未来版本创建，本入口只读并保留原文件".into(),
        ));
    }
    let doc: Document =
        serde_json::from_slice(bytes).map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    if doc.version == 0 || doc.version > VERSION {
        return Err(DecodeError::Corrupt("状态版本无效".into()));
    }
    if doc.root != scope.identity() {
        return Err(DecodeError::Protected(
            "状态绑定其他测试根目录，已保护原文件".into(),
        ));
    }
    scope
        .validate_state(&doc.state)
        .map_err(DecodeError::Corrupt)?;
    Ok(doc.state)
}
pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}
pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("状态路径不可访问：{e}")),
        Ok(_) => ordinary_chain(path)?,
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0x1 | 0x4).custom_flags(0x0020_0000);
    }
    let file = options
        .open(path)
        .map_err(|e| format!("读取状态失败：{e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("状态路径不是普通文件".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("状态文件超过 32 MiB，已保护原文件".into());
    }
    Ok(Some(bytes))
}
pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("事务证据超过 32 MiB".into());
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let mut f = options
        .open(path)
        .map_err(|e| format!("创建独占状态文件失败：{e}"))?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())
}
fn preserve(path: &Path, bytes: &[u8]) -> Result<(), String> {
    write_new(&sidecar(path, &format!(".corrupt-{}", nonce())), bytes)
}
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = sidecar(path, &format!(".write-{}", nonce()));
    write_new(&tmp, bytes)?;
    if let Err(e) = atomic_replace(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}
fn atomic_replace(source: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, ReplaceFileW};
        let s: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let t: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        let ok = unsafe {
            if target.exists() {
                ReplaceFileW(
                    t.as_ptr(),
                    s.as_ptr(),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } else {
                MoveFileExW(s.as_ptr(), t.as_ptr(), 0x8)
            }
        };
        if ok == 0 {
            return Err(format!("原子保存失败：{}", std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(source, target).map_err(|e| e.to_string())
    }
}
