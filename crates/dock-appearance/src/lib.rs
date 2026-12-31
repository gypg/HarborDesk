//! 用户主动选定的 Dock 启动材质。缺少偏好时由产品沿用自身默认值。
//!
//! 打开和读取不创建目录。显式保存使用 profile 内的操作系统互斥锁、原始
//! 字节快照比较与同目录原子替换；损坏、未来版本及重解析路径均拒绝写入。

mod storage;

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Component, Path, PathBuf};

/// 本模块唯一的偏好文件。
pub const FILE_NAME: &str = "dock-v1.json";
pub const VERSION: u64 = 1;

/// 用户可选的启动材质；不表达自动回退或材质渲染能力。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Transparent,
    Frosted,
    Liquid,
    Solid,
}

/// 显式用户偏好。`None` 表示沿用产品默认，而非指定某一种材质。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preferences(pub Preset);

/// 可供 UI 按类别显示的存储错误。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    MissingLocalAppData,
    ProfileDirectoryMustBeAbsolute,
    InvalidProfileDirectory,
    UnsafePath,
    CorruptConfig,
    UnsupportedVersion(u64),
    ReadOnly,
    Busy,
    Conflict,
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingLocalAppData => formatter.write_str("找不到 LOCALAPPDATA 配置目录"),
            Self::ProfileDirectoryMustBeAbsolute => {
                formatter.write_str("外观配置目录必须是绝对路径")
            }
            Self::InvalidProfileDirectory => {
                formatter.write_str("外观配置目录包含不支持的路径成分")
            }
            Self::UnsafePath => formatter.write_str("外观配置路径包含重解析点或文件类型不正确"),
            Self::CorruptConfig => formatter.write_str("外观配置已损坏或包含未知字段，保留原文件"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "不支持的外观配置版本：{version}")
            }
            Self::ReadOnly => formatter.write_str("外观配置为只读，保留原文件"),
            Self::Busy => formatter.write_str("外观配置正忙，请稍后重试"),
            Self::Conflict => formatter.write_str("其他写入者已更改外观配置，请重新读取后再保存"),
            Self::Io(message) => write!(formatter, "外观配置读写失败：{message}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u64,
    // deserialize_with 使字段必须出现；显式 null 才代表已清除。
    #[serde(deserialize_with = "required_preset")]
    preset: Option<Preset>,
}

fn required_preset<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Preset>, D::Error> {
    Option::<Preset>::deserialize(deserializer)
}

fn decode(bytes: &[u8]) -> Result<Option<Preferences>, Error> {
    #[derive(Deserialize)]
    struct Header {
        version: u64,
    }

    // 先识别版本，使未来格式即使改变字段也能得到明确的版本错误。
    let header: Header = serde_json::from_slice(bytes).map_err(|_| Error::CorruptConfig)?;
    if header.version != VERSION {
        return Err(Error::UnsupportedVersion(header.version));
    }
    let document: Document = serde_json::from_slice(bytes).map_err(|_| Error::CorruptConfig)?;
    Ok(document.preset.map(Preferences))
}

fn encode(preferences: Option<Preferences>) -> Result<Vec<u8>, Error> {
    let document = Document {
        version: VERSION,
        preset: preferences.map(|preferences| preferences.0),
    };
    let mut bytes = serde_json::to_vec_pretty(&document).map_err(|_| Error::CorruptConfig)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn validate_directory(directory: &Path) -> Result<(), Error> {
    if !directory.is_absolute() {
        return Err(Error::ProfileDirectoryMustBeAbsolute);
    }
    for component in directory.components() {
        match component {
            Component::ParentDir | Component::CurDir => return Err(Error::InvalidProfileDirectory),
            Component::Normal(name) => {
                if name.to_string_lossy().contains('\0') {
                    return Err(Error::InvalidProfileDirectory);
                }
                #[cfg(windows)]
                {
                    let name = name.to_string_lossy();
                    // 拒绝 Win32 与 verbatim 路径解释不一致的目录成分。
                    if name.ends_with(['.', ' '])
                        || name.contains([':', '*', '?', '<', '>', '|', '"'])
                    {
                        return Err(Error::InvalidProfileDirectory);
                    }
                }
            }
            #[cfg(windows)]
            Component::Prefix(prefix) => {
                use std::path::Prefix;
                if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
                    return Err(Error::InvalidProfileDirectory);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// 缓存已验证的偏好及其原始文件快照。
///
/// `save`/`clear` 失败时缓存保持原样。收到 [`Error::Conflict`] 后，调用
/// [`Store::read`] 显式重新读取，再由用户决定是否提交。
#[derive(Debug)]
pub struct Store {
    directory: PathBuf,
    preferences: Option<Preferences>,
    snapshot: Option<Vec<u8>>,
}

impl Store {
    /// 打开 `%LOCALAPPDATA%/HarborDesk/Appearance/dock-v1.json`，不创建目录。
    pub fn open() -> Result<Self, Error> {
        Self::open_profile(false)
    }

    pub fn open_profile(profile: impl Into<harbor_app_preferences::shell_state::DockProfile>) -> Result<Self, Error> {
        let local = harbor_app_preferences::runtime::profile_path().ok_or(Error::MissingLocalAppData)?;
        validate_directory(&local)?;
        let root = local.join("HarborDesk").join("Appearance");
        Self::open_in(profile.into().directory(root))
    }

    /// `directory` 是专用 Appearance 目录的绝对路径，不自动追加目录层级。
    pub fn open_in(directory: impl AsRef<Path>) -> Result<Self, Error> {
        let directory = directory.as_ref();
        validate_directory(directory)?;
        let current = storage::read_snapshot(directory)?;
        let preferences = current.preferences()?;
        Ok(Self {
            directory: directory.to_owned(),
            preferences,
            snapshot: current.bytes,
        })
    }

    /// 返回打开、成功读取或成功保存后的缓存值，不访问磁盘。
    pub const fn prefs(&self) -> Option<Preferences> {
        self.preferences
    }

    /// 重新读取并刷新快照。读取失败保留缓存；缺失文件返回 `None`。
    pub fn read(&mut self) -> Result<Option<Preferences>, Error> {
        let current = storage::read_snapshot(&self.directory)?;
        let preferences = current.preferences()?;
        self.preferences = preferences;
        self.snapshot = current.bytes;
        Ok(preferences)
    }

    /// 显式保存启动预设。同值不写；即使同值也会核对磁盘是否已被更改。
    pub fn save(&mut self, preferences: Preferences) -> Result<(), Error> {
        self.update(Some(preferences))
    }

    /// 清除本模块偏好，恢复由产品选择默认值。
    ///
    /// 已有文件原子更新为 `preset: null`；缺失文件不创建目录或锁。
    pub fn clear(&mut self) -> Result<(), Error> {
        self.update(None)
    }

    fn update(&mut self, preferences: Option<Preferences>) -> Result<(), Error> {
        let current = storage::read_snapshot(&self.directory)?;
        let current_preferences = current.preferences()?;
        if current.bytes != self.snapshot {
            return Err(Error::Conflict);
        }
        if current_preferences == preferences {
            return Ok(());
        }
        if current.read_only {
            return Err(Error::ReadOnly);
        }

        let _directory = storage::DirectoryGuard::open(&self.directory, true)?;
        let _lock = match storage::WriterLock::acquire(&self.directory) {
            Ok(lock) => lock,
            Err(Error::Busy) => {
                // A writer may have committed while still holding its lock.
                // Keep the old cache and classify the now-stale snapshot.
                let current = storage::read_snapshot(&self.directory)?;
                current.preferences()?;
                return Err(if current.bytes != self.snapshot {
                    Error::Conflict
                } else {
                    Error::Busy
                });
            }
            Err(error) => return Err(error),
        };
        let bytes = encode(preferences)?;
        storage::commit_atomic(&self.directory, &bytes, self.snapshot.as_deref())?;
        self.preferences = preferences;
        self.snapshot = Some(bytes);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
