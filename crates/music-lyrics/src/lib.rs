//! 本地同名 LRC 读取与可回退的时序查询，使用标准库，不保留文件句柄。
//!
//! ```
//! use harbor_music_lyrics::Lyrics;
//! use std::time::Duration;
//!
//! let lyrics = Lyrics::parse(b"[offset:+200]\n[00:01.000]first\n[00:02]next")?;
//! // 正 offset 延后：实际触发时间 = 标签时间 + offset。
//! let selected = lyrics.at(Duration::from_millis(1_300));
//! assert_eq!(selected.current_line().unwrap().text(), "first");
//! assert_eq!(selected.next_line().unwrap().text(), "next");
//! // 查询无游标状态，向后 seek 也可直接调用。
//! assert!(lyrics.at_ms(0).current.is_empty());
//! # Ok::<(), harbor_music_lyrics::LyricsError>(())
//! ```

pub mod lrclib;
mod parse;
mod qrc;
pub mod sync;
pub mod timed;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const MAX_INPUT_BYTES: usize = 1024 * 1024;
pub const MAX_DECODED_BYTES: usize = 1024 * 1024;
pub const MAX_SOURCE_LINES: usize = 20_000;
pub const MAX_LINE_BYTES: usize = 16 * 1024;
pub const MAX_TAGS_PER_LINE: usize = 64;
pub const MAX_CUES: usize = 50_000;
pub const MAX_DIAGNOSTICS: usize = 128;
pub const MAX_OFFSET_MS: i64 = 86_400_000;
pub const MAX_TIMESTAMP_MS: i64 = 599_999_999; // 9999:59.999
pub const MAX_PATH_UNITS: usize = 32_767;

/// 无 BOM 默认严格 UTF-8；无 BOM 的 UTF-16 可用 `parse_as` / `load_for_track_as`。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Limit {
    InputBytes,
    DecodedBytes,
    SourceLines,
    LineBytes,
    TagsPerLine,
    Cues,
}

/// 错误文本不含路径或歌词。整文件错误不返回部分歌词。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LyricsError {
    InvalidTrackPath,
    NonLocalPath,
    NotRegularFile,
    Io(io::ErrorKind),
    InvalidEncoding(Encoding),
    EncodingMismatch { requested: Encoding, bom: Encoding },
    UnsupportedBom,
    EmbeddedNul,
    Extended { code: timed::ErrorCode, line: usize },
    LimitExceeded { limit: Limit, line: Option<usize> },
}

impl fmt::Display for LyricsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTrackPath => f.write_str("曲目路径须为有效的本地绝对文件路径"),
            Self::NonLocalPath => f.write_str("歌词只从本地磁盘读取"),
            Self::NotRegularFile => f.write_str("同名歌词不是普通文件"),
            Self::Io(kind) => write!(f, "歌词读取失败：{kind:?}"),
            Self::InvalidEncoding(encoding) => write!(f, "歌词编码无效：{encoding:?}"),
            Self::EncodingMismatch { requested, bom } => {
                write!(f, "指定编码 {requested:?} 与 BOM {bom:?} 不一致")
            }
            Self::UnsupportedBom => f.write_str("不支持 UTF-32 歌词"),
            Self::Extended { code, line } => write!(f, "lyrics-{code:?}:line={line}"),
            Self::EmbeddedNul => f.write_str("歌词含 NUL 字符"),
            Self::LimitExceeded { limit, line } => {
                write!(f, "歌词超过输入界限：{limit:?}")?;
                if let Some(line) = line {
                    write!(f, "，第 {line} 行")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for LyricsError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticKind {
    InvalidTimestamp,
    InvalidOffset,
    UnknownTag,
    UnclosedTag,
    UntimedText,
    ControlCharacter,
}

/// 单行问题不会丢弃其他有效行；行号从 1 开始，不包含歌词内容。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub line: usize,
    pub kind: DiagnosticKind,
}

/// 一个时间标签对应一个 cue；同一源行的多个 cue 共享文本分配。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cue {
    timestamp_ms: i64,
    start_ms: i64,
    source_line: usize,
    tag_index: usize,
    text: Arc<str>,
}

impl Cue {
    /// LRC 原始标签时间，未应用 offset。
    pub fn timestamp_ms(&self) -> i64 {
        self.timestamp_ms
    }

    /// 实际媒体时间 = timestamp_ms + offset_ms；保留负数，不把提前句挤到零点。
    pub fn start_ms(&self) -> i64 {
        self.start_ms
    }

    pub fn source_line(&self) -> usize {
        self.source_line
    }

    /// 源行前缀方括号标签的索引，从 0 开始，包括 metadata / 无效标签。
    pub fn tag_index(&self) -> usize {
        self.tag_index
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Lyrics {
    cues: Vec<Cue>,
    encoding: Encoding,
    offset_ms: i64,
    diagnostics: Vec<Diagnostic>,
    suppressed_diagnostics: usize,
}

impl Lyrics {
    /// BOM 优先（UTF-8 / UTF-16 LE / BE），无 BOM 用严格 UTF-8。
    pub fn parse(bytes: &[u8]) -> Result<Self, LyricsError> {
        parse::parse(bytes, None)
    }

    /// 用于已知编码的无 BOM 文件；存在 BOM 时须与指定编码一致。
    pub fn parse_as(bytes: &[u8], encoding: Encoding) -> Result<Self, LyricsError> {
        parse::parse(bytes, Some(encoding))
    }

    pub fn cues(&self) -> &[Cue] {
        &self.cues
    }

    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// 最后一个有效 offset 标签的值，对整个文件只应用一次。
    pub fn offset_ms(&self) -> i64 {
        self.offset_ms
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn suppressed_diagnostics(&self) -> usize {
        self.suppressed_diagnostics
    }

    pub fn at(&self, position: Duration) -> Selection<'_> {
        self.select(position.as_millis().min(i64::MAX as u128) as i64)
    }

    pub fn at_ms(&self, position_ms: u64) -> Selection<'_> {
        self.select(position_ms.min(i64::MAX as u64) as i64)
    }

    fn select(&self, position_ms: i64) -> Selection<'_> {
        let end = self.cues.partition_point(|cue| cue.start_ms <= position_ms);
        let start = if end == 0 {
            0
        } else {
            let time = self.cues[end - 1].start_ms;
            self.cues[..end].partition_point(|cue| cue.start_ms < time)
        };
        let next_end = if let Some(next) = self.cues.get(end) {
            end + self.cues[end..].partition_point(|cue| cue.start_ms == next.start_ms)
        } else {
            end
        };
        Selection {
            current: &self.cues[start..end],
            next: &self.cues[end..next_end],
        }
    }
}

/// 同时刻的多句（例如原文和翻译）按源行／标签顺序完整返回。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection<'a> {
    pub current: &'a [Cue],
    pub next: &'a [Cue],
}

impl<'a> Selection<'a> {
    /// 单行界面取同时刻第一句；要展示翻译可遍历 `current`。
    pub fn current_line(self) -> Option<&'a Cue> {
        self.current.first()
    }

    pub fn next_line(self) -> Option<&'a Cue> {
        self.next.first()
    }

    /// 序奏的显示回退：第一句尚未到达时预览 next，空歌词仍为空。
    /// 空的定时文本是清屏 cue，不跳过它回退到上一句。
    pub fn display_lines(self) -> &'a [Cue] {
        if self.current.is_empty() {
            self.next
        } else {
            self.current
        }
    }

    /// 下一次歌词组切换的媒体位置，可供原生层安排单次唤醒。
    pub fn next_change(self) -> Option<Duration> {
        self.next_line()
            .map(|cue| Duration::from_millis(cue.start_ms as u64))
    }
}

/// 缺少 sidecar 与“文件存在但没有定时歌词”分开表示。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TrackLyrics {
    Missing { sidecar: PathBuf },
    Loaded { sidecar: PathBuf, lyrics: Lyrics },
}

impl TrackLyrics {
    pub fn sidecar(&self) -> &Path {
        match self {
            Self::Missing { sidecar } | Self::Loaded { sidecar, .. } => sidecar,
        }
    }

    pub fn lyrics(&self) -> Option<&Lyrics> {
        match self {
            Self::Missing { .. } => None,
            Self::Loaded { lyrics, .. } => Some(lyrics),
        }
    }
}

/// 仅将曲目最后一个扩展名替换为 `.lrc`，不扫描目录、不打开媒体。
pub fn sidecar_for_track(track: &Path) -> Result<PathBuf, LyricsError> {
    validate_local_path(track)?;
    if track.file_name().is_none() {
        return Err(LyricsError::InvalidTrackPath);
    }
    let mut sidecar = track.to_path_buf();
    sidecar.set_extension("lrc");
    validate_local_path(&sidecar)?;
    Ok(sidecar)
}

pub fn load_for_track(track: &Path) -> Result<TrackLyrics, LyricsError> {
    load(track, None)
}

pub fn load_for_track_as(track: &Path, encoding: Encoding) -> Result<TrackLyrics, LyricsError> {
    load(track, Some(encoding))
}

fn load(track: &Path, encoding: Option<Encoding>) -> Result<TrackLyrics, LyricsError> {
    let sidecar = sidecar_for_track(track)?;
    check_local_drive(&sidecar)?;
    let resolved = match fs::canonicalize(&sidecar) {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(TrackLyrics::Missing { sidecar });
        }
        Err(error) => return Err(LyricsError::Io(error.kind())),
    };
    validate_local_path(&resolved)?;
    check_local_drive(&resolved)?;
    if !fs::metadata(&resolved)
        .map_err(|error| LyricsError::Io(error.kind()))?
        .is_file()
    {
        return Err(LyricsError::NotRegularFile);
    }
    let file = File::open(&resolved).map_err(|error| LyricsError::Io(error.kind()))?;
    let metadata = file
        .metadata()
        .map_err(|error| LyricsError::Io(error.kind()))?;
    if !metadata.is_file() {
        return Err(LyricsError::NotRegularFile);
    }
    if metadata.len() > MAX_INPUT_BYTES as u64 {
        return Err(limit_error(Limit::InputBytes, None));
    }
    let mut bytes = Vec::new();
    // 即使读取期间文件增长，也只读上限 + 1 字节以确认超限。
    file.take(MAX_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| LyricsError::Io(error.kind()))?;
    let lyrics = parse::parse(&bytes, encoding)?;
    Ok(TrackLyrics::Loaded { sidecar, lyrics })
}

fn limit_error(limit: Limit, line: Option<usize>) -> LyricsError {
    LyricsError::LimitExceeded { limit, line }
}

#[cfg(windows)]
fn validate_local_path(path: &Path) -> Result<(), LyricsError> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};
    let mut units = 0;
    for unit in path.as_os_str().encode_wide() {
        units += 1;
        if unit == 0 || units > MAX_PATH_UNITS {
            return Err(LyricsError::InvalidTrackPath);
        }
    }
    if !path.is_absolute() {
        return Err(LyricsError::InvalidTrackPath);
    }
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        return Err(LyricsError::NonLocalPath);
    }
    for component in components {
        if let Component::Normal(name) = component {
            // 不把 NTFS alternate stream 当作同名歌词。
            if name.encode_wide().any(|unit| unit == b':' as u16) {
                return Err(LyricsError::InvalidTrackPath);
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn validate_local_path(path: &Path) -> Result<(), LyricsError> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    if !path.is_absolute() || bytes.contains(&0) || bytes.len() > MAX_PATH_UNITS {
        return Err(LyricsError::InvalidTrackPath);
    }
    if bytes.starts_with(b"//") {
        return Err(LyricsError::NonLocalPath);
    }
    Ok(())
}

#[cfg(windows)]
fn check_local_drive(path: &Path) -> Result<(), LyricsError> {
    use std::path::{Component, Prefix};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root_path: *const u16) -> u32;
    }
    let drive = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
            _ => return Err(LyricsError::NonLocalPath),
        },
        _ => return Err(LyricsError::InvalidTrackPath),
    };
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    // DRIVE_REMOVABLE / FIXED / CDROM / RAMDISK；拒绝映射网络盘。
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        2 | 3 | 5 | 6 => Ok(()),
        4 => Err(LyricsError::NonLocalPath),
        _ => Err(LyricsError::InvalidTrackPath),
    }
}

#[cfg(not(windows))]
fn check_local_drive(_path: &Path) -> Result<(), LyricsError> {
    Ok(())
}

#[cfg(test)]
mod tests;
