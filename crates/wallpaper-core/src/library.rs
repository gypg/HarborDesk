use crate::model::validate_local_windows_path;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const LIBRARY_FILE: &str = "wallpaper-library-v1.json";
pub const CATALOG_CACHE_FILE: &str = "wallpaper-catalog-cache-v1.json";
pub const LIBRARY_VERSION: u64 = 1;
pub const MAX_HISTORY_ENTRIES: usize = 64;
pub const MAX_FAVORITE_ENTRIES: usize = 128;
pub const MAX_STATIC_ENTRY_BYTES: u64 = 30 * 1024 * 1024;
pub const MAX_VIDEO_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 1024 * 1024;
const MAX_PREFS_BYTES: u64 = 65_536;
static NEXT_TMP: AtomicU32 = AtomicU32::new(0);

/// Media class managed per monitor in D12.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperKind {
    StaticImage,
    DynamicScene,
    Video,
}

impl WallpaperKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::StaticImage => "静态图片",
            Self::DynamicScene => "动态场景",
            Self::Video => "视频壁纸",
        }
    }
}

/// Built-in procedural dynamic wallpaper scenes rendered natively without webview overhead.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DynamicScene {
    Aurora,
    Starfield,
    OceanWaves,
}

impl DynamicScene {
    pub const ALL: &'static [DynamicScene] = &[Self::Aurora, Self::Starfield, Self::OceanWaves];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Aurora => "scene:aurora",
            Self::Starfield => "scene:starfield",
            Self::OceanWaves => "scene:ocean-waves",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Aurora => "极光流光（内置动态）",
            Self::Starfield => "深空星轨（内置动态）",
            Self::OceanWaves => "海洋光波（内置动态）",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "scene:aurora" => Some(Self::Aurora),
            "scene:starfield" => Some(Self::Starfield),
            "scene:ocean-waves" => Some(Self::OceanWaves),
            _ => None,
        }
    }
}

/// Privacy-safe failure taxonomy for D12 catalog, media validation, storage, and dynamic host.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogFailure {
    Offline,
    InvalidManifest,
    ChecksumMismatch,
    SizeExceeded,
    UnsupportedMedia,
    StorageUnavailable,
    ExternalHostConflict,
    RuntimeMissing,
    ProtectedRecord,
}

impl CatalogFailure {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Offline => "无法连接在线壁纸目录，且无可用本地缓存。",
            Self::InvalidManifest => "在线壁纸清单格式或安全校验未通过，已忽略。",
            Self::ChecksumMismatch => "下载文件的 SHA-256 校验不匹配，已拒绝使用。",
            Self::SizeExceeded => "壁纸文件超过大小限制，已拒绝加载。",
            Self::UnsupportedMedia => "不支持的壁纸格式或非本机有效文件路径。",
            Self::StorageUnavailable => "壁纸目录或持久化记录不可读写，已保持原状。",
            Self::ExternalHostConflict => "检测到其他壁纸软件接管桌面层，动态壁纸已主动让位。",
            Self::RuntimeMissing => "当前系统缺少可用的本地视频解码宿主，已切换安全提示而未黑屏。",
            Self::ProtectedRecord => "壁纸库记录损坏或版本较新，原文件已受保护未被覆盖。",
        }
    }
}

/// Validated catalog item (built-in or remote HTTPS manifest entry).
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub kind: WallpaperKind,
    /// HTTPS URL for remote entries, or `scene:*` for built-in dynamic scenes.
    pub source: String,
    /// Expected byte size (0 only for built-in procedural scenes).
    pub size: u64,
    /// Lowercase 64-hex SHA-256 for remote downloadable files; empty for built-in scenes.
    pub sha256: String,
}

impl CatalogEntry {
    pub fn validate(&self) -> Result<(), CatalogFailure> {
        if self.id.is_empty()
            || self.id.len() > 128
            || self.id.chars().any(char::is_control)
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.chars().any(char::is_control)
            || self.category.trim().is_empty()
            || self.category.len() > 64
            || self.category.chars().any(char::is_control)
        {
            return Err(CatalogFailure::InvalidManifest);
        }
        if self.kind == WallpaperKind::DynamicScene {
            if DynamicScene::from_id(&self.source).is_none() || self.size != 0 || !self.sha256.is_empty()
            {
                return Err(CatalogFailure::InvalidManifest);
            }
            return Ok(());
        }
        // Remote downloadable static/video catalog entry
        if !self.source.starts_with("https://")
            || self.source.len() > 1024
            || self.source.chars().any(|c| c.is_control() || c.is_whitespace())
            || self.source.contains("..")
        {
            return Err(CatalogFailure::InvalidManifest);
        }
        let max_bytes = match self.kind {
            WallpaperKind::StaticImage => MAX_STATIC_ENTRY_BYTES,
            WallpaperKind::Video => MAX_VIDEO_ENTRY_BYTES,
            WallpaperKind::DynamicScene => 0,
        };
        if self.size < 8 || self.size > max_bytes {
            return Err(CatalogFailure::SizeExceeded);
        }
        if self.sha256.len() != 64 || !self.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CatalogFailure::InvalidManifest);
        }
        let ext = self
            .source
            .split(['?', '#'])
            .next()
            .and_then(|s| s.rsplit('.').next())
            .map(str::to_ascii_lowercase);
        let valid_ext = match self.kind {
            WallpaperKind::StaticImage => matches!(ext.as_deref(), Some("jpg" | "jpeg" | "png" | "bmp")),
            WallpaperKind::Video => matches!(ext.as_deref(), Some("mp4" | "webm" | "mkv" | "mov")),
            WallpaperKind::DynamicScene => false,
        };
        if !valid_ext {
            return Err(CatalogFailure::UnsupportedMedia);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogManifest {
    pub version: u64,
    pub entries: Vec<CatalogEntry>,
}

/// Built-in offline-safe dynamic scenes always available in the catalog.
pub fn builtin_dynamic_catalog() -> Vec<CatalogEntry> {
    DynamicScene::ALL
        .iter()
        .map(|scene| CatalogEntry {
            id: scene.id().into(),
            name: scene.title().into(),
            category: "内置动态".into(),
            kind: WallpaperKind::DynamicScene,
            source: scene.id().into(),
            size: 0,
            sha256: String::new(),
        })
        .collect()
}

/// Parse and strictly filter an online catalog manifest JSON payload.
pub fn parse_catalog_manifest(json_bytes: &[u8]) -> Result<Vec<CatalogEntry>, CatalogFailure> {
    if json_bytes.len() as u64 > MAX_JSON_BYTES {
        return Err(CatalogFailure::SizeExceeded);
    }
    let manifest: CatalogManifest =
        serde_json::from_slice(json_bytes).map_err(|_| CatalogFailure::InvalidManifest)?;
    if manifest.version != 1 {
        return Err(CatalogFailure::InvalidManifest);
    }
    let mut seen = HashSet::new();
    let mut valid = Vec::new();
    for entry in manifest.entries {
        if entry.validate().is_ok() && seen.insert(entry.id.clone()) {
            valid.push(entry);
        }
    }
    if valid.is_empty() {
        return Err(CatalogFailure::InvalidManifest);
    }
    Ok(valid)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogSource {
    RemoteFresh,
    CachedFallback,
    BuiltinOnly,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogLoadResult {
    pub entries: Vec<CatalogEntry>,
    pub source: CatalogSource,
    pub warning: Option<CatalogFailure>,
}

/// Fetch online catalog using an injectable transport, caching valid manifests
/// atomically and falling back to cache or built-in dynamic scenes on failure.
pub fn load_catalog_with_cache<F>(
    cache_dir: &Path,
    fetcher: F,
) -> Result<CatalogLoadResult, CatalogFailure>
where
    F: FnOnce() -> Result<Vec<u8>, CatalogFailure>,
{
    let mut merged = builtin_dynamic_catalog();
    let cache_path = cache_dir.join(CATALOG_CACHE_FILE);
    match fetcher() {
        Ok(raw) => match parse_catalog_manifest(&raw) {
            Ok(remote) => {
                let _ = write_atomic(&cache_path, &raw);
                append_unique(&mut merged, remote);
                Ok(CatalogLoadResult {
                    entries: merged,
                    source: CatalogSource::RemoteFresh,
                    warning: None,
                })
            }
            Err(err) => fallback_from_cache(&cache_path, merged, err),
        },
        Err(err) => fallback_from_cache(&cache_path, merged, err),
    }
}

fn fallback_from_cache(
    cache_path: &Path,
    mut merged: Vec<CatalogEntry>,
    cause: CatalogFailure,
) -> Result<CatalogLoadResult, CatalogFailure> {
    if let Ok(bytes) = read_bounded(cache_path, MAX_JSON_BYTES) {
        if let Ok(cached) = parse_catalog_manifest(&bytes) {
            append_unique(&mut merged, cached);
            return Ok(CatalogLoadResult {
                entries: merged,
                source: CatalogSource::CachedFallback,
                warning: Some(cause),
            });
        }
    }
    Ok(CatalogLoadResult {
        entries: merged,
        source: CatalogSource::BuiltinOnly,
        warning: Some(cause),
    })
}

fn append_unique(target: &mut Vec<CatalogEntry>, extras: Vec<CatalogEntry>) {
    let mut ids: HashSet<String> = target.iter().map(|e| e.id.clone()).collect();
    for entry in extras {
        if ids.insert(entry.id.clone()) {
            target.push(entry);
        }
    }
}

/// Validate a local video file path and basic container signature without opening external decoders.
pub fn validate_local_video_file(path: &Path) -> Result<(), CatalogFailure> {
    let Some(path_str) = path.to_str() else {
        return Err(CatalogFailure::UnsupportedMedia);
    };
    if !path.is_absolute() || validate_local_windows_path(path_str).is_err() {
        return Err(CatalogFailure::UnsupportedMedia);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if !matches!(ext.as_deref(), Some("mp4" | "webm" | "mkv" | "mov" | "avi")) {
        return Err(CatalogFailure::UnsupportedMedia);
    }
    let meta = fs::metadata(path).map_err(|_| CatalogFailure::UnsupportedMedia)?;
    if !meta.is_file() || meta.len() < 12 {
        return Err(CatalogFailure::UnsupportedMedia);
    }
    if meta.len() > MAX_VIDEO_ENTRY_BYTES {
        return Err(CatalogFailure::SizeExceeded);
    }
    let mut f = File::open(path).map_err(|_| CatalogFailure::UnsupportedMedia)?;
    let mut header = [0u8; 12];
    if f.read(&mut header).unwrap_or(0) < 12 {
        return Err(CatalogFailure::UnsupportedMedia);
    }
    let sig_ok = match ext.as_deref() {
        Some("mp4" | "mov") => &header[4..8] == b"ftyp",
        Some("webm" | "mkv") => header[..4] == [0x1A, 0x45, 0xDF, 0xA3],
        Some("avi") => &header[..4] == b"RIFF" && &header[8..12] == b"AVI ",
        _ => false,
    };
    if !sig_ok {
        return Err(CatalogFailure::UnsupportedMedia);
    }
    Ok(())
}

/// D15-compatible application preferences subset read in read-only mode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WallpaperPreferences {
    pub balanced_mode: bool,
    pub game_mode: bool,
    pub auto_game_mode: bool,
    pub game_programs: Vec<String>,
    pub data_directory: Option<PathBuf>,
    pub wallpaper_directory: Option<PathBuf>,
}

impl Default for WallpaperPreferences {
    fn default() -> Self {
        Self {
            balanced_mode: true,
            game_mode: false,
            auto_game_mode: false,
            game_programs: Vec::new(),
            data_directory: None,
            wallpaper_directory: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EffectiveRuntimePolicy {
    pub balanced_mode: bool,
    pub game_mode_active: bool,
    pub pause_dynamic_wallpapers: bool,
    pub watchdog_interval_ms: u32,
}

impl WallpaperPreferences {
    /// Load D15 `application.json` from `<local_app_data>/HarborDesk/Preferences/application.json`.
    /// Read-only; missing file returns defaults, unreadable/corrupt returns defaults safely.
    pub fn load_readonly(local_app_data: &Path) -> Self {
        let path = local_app_data
            .join("HarborDesk")
            .join("Preferences")
            .join("application.json");
        let Ok(bytes) = read_bounded(&path, MAX_PREFS_BYTES) else {
            return Self::default();
        };
        Self::decode_json(&bytes).unwrap_or_default()
    }

    pub fn decode_json(bytes: &[u8]) -> Result<Self, CatalogFailure> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Inner {
            #[serde(default = "default_true")]
            balanced_mode: bool,
            #[serde(default)]
            game_mode: bool,
            #[serde(default)]
            auto_game_mode: bool,
            #[serde(default)]
            game_programs: Vec<String>,
            #[serde(default)]
            data_directory: String,
            #[serde(default)]
            wallpaper_directory: String,
        }
        #[derive(Deserialize)]
        struct Doc {
            version: u32,
            preferences: Inner,
        }
        fn default_true() -> bool {
            true
        }
        let doc: Doc = serde_json::from_slice(bytes).map_err(|_| CatalogFailure::InvalidManifest)?;
        if doc.version != 2 {
            return Err(CatalogFailure::InvalidManifest);
        }
        let p = doc.preferences;
        let data_directory = parse_opt_local_dir(&p.data_directory)?;
        let wallpaper_directory = parse_opt_local_dir(&p.wallpaper_directory)?;
        Ok(Self {
            balanced_mode: p.balanced_mode,
            game_mode: p.game_mode,
            auto_game_mode: p.auto_game_mode,
            game_programs: p.game_programs,
            data_directory,
            wallpaper_directory,
        })
    }

    /// Resolve effective wallpaper storage directory following D15 convention.
    pub fn resolve_wallpaper_dir(&self, default_profile_dir: &Path) -> PathBuf {
        if let Some(dir) = &self.wallpaper_directory {
            return dir.clone();
        }
        if let Some(data_dir) = &self.data_directory {
            return data_dir.join("Wallpapers");
        }
        default_profile_dir.join("Wallpapers")
    }

    /// Compute D15-aligned runtime policy for dynamic wallpapers.
    pub fn runtime_policy(&self, running_executables: &[&str]) -> EffectiveRuntimePolicy {
        let detected = self.auto_game_mode
            && self.game_programs.iter().any(|game| {
                let norm = game.replace('/', "\\").to_lowercase();
                running_executables
                    .iter()
                    .any(|running| running.replace('/', "\\").to_lowercase() == norm)
            });
        let game_mode_active = self.game_mode || detected;
        EffectiveRuntimePolicy {
            balanced_mode: self.balanced_mode,
            game_mode_active,
            pause_dynamic_wallpapers: game_mode_active,
            watchdog_interval_ms: if game_mode_active {
                2000
            } else if self.balanced_mode {
                1000
            } else {
                500
            },
        }
    }
}

fn parse_opt_local_dir(raw: &str) -> Result<Option<PathBuf>, CatalogFailure> {
    if raw.is_empty() {
        return Ok(None);
    }
    validate_local_windows_path(raw).map_err(|_| CatalogFailure::InvalidManifest)?;
    Ok(Some(PathBuf::from(raw)))
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FavoriteItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub kind: WallpaperKind,
    pub source: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryItem {
    pub id: String,
    pub name: String,
    pub kind: WallpaperKind,
    /// `None` means all monitors; `Some(id)` means a single monitor target.
    pub monitor_id: Option<String>,
    pub source: String,
    pub applied_epoch_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorDynamicAssignment {
    pub monitor_id: String,
    pub kind: WallpaperKind,
    pub source: String,
    pub display_name: String,
    pub manually_paused: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryDocument {
    pub version: u64,
    pub favorites: Vec<FavoriteItem>,
    pub history: Vec<HistoryItem>,
    pub active_dynamic: Vec<MonitorDynamicAssignment>,
}

impl Default for LibraryDocument {
    fn default() -> Self {
        Self {
            version: LIBRARY_VERSION,
            favorites: Vec::new(),
            history: Vec::new(),
            active_dynamic: Vec::new(),
        }
    }
}

/// Durable, atomic store for favorites, history, and per-monitor dynamic session recovery records.
pub struct LibraryStore {
    root: PathBuf,
    path: PathBuf,
    doc: LibraryDocument,
    protected: bool,
}

impl LibraryStore {
    /// Read-only open. Does not create directories or touch disk if absent.
    /// If the existing file is corrupt or has a newer version, marks the store
    /// protected and never overwrites the original bytes.
    pub fn open_in(root: impl AsRef<Path>) -> Result<Self, CatalogFailure> {
        let root = root.as_ref().to_path_buf();
        if !root.is_absolute() {
            return Err(CatalogFailure::StorageUnavailable);
        }
        let path = root.join(LIBRARY_FILE);
        if !path.exists() {
            return Ok(Self {
                root,
                path,
                doc: LibraryDocument::default(),
                protected: false,
            });
        }
        let bytes = read_bounded(&path, MAX_JSON_BYTES)?;
        match serde_json::from_slice::<LibraryDocument>(&bytes) {
            Ok(doc) if doc.version == LIBRARY_VERSION => Ok(Self {
                root,
                path,
                doc,
                protected: false,
            }),
            _ => Ok(Self {
                root,
                path,
                doc: LibraryDocument::default(),
                protected: true,
            }),
        }
    }

    pub fn is_protected(&self) -> bool {
        self.protected
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn favorites(&self) -> &[FavoriteItem] {
        &self.doc.favorites
    }

    pub fn history(&self) -> &[HistoryItem] {
        &self.doc.history
    }

    pub fn active_dynamic(&self) -> &[MonitorDynamicAssignment] {
        &self.doc.active_dynamic
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.doc.favorites.iter().any(|f| f.id == id)
    }

    pub fn toggle_favorite(&mut self, item: FavoriteItem) -> Result<bool, CatalogFailure> {
        self.ensure_writable()?;
        if let Some(pos) = self.doc.favorites.iter().position(|f| f.id == item.id) {
            self.doc.favorites.remove(pos);
            self.persist()?;
            Ok(false)
        } else {
            if self.doc.favorites.len() >= MAX_FAVORITE_ENTRIES {
                self.doc.favorites.pop();
            }
            self.doc.favorites.insert(0, item);
            self.persist()?;
            Ok(true)
        }
    }

    pub fn record_history(&mut self, mut item: HistoryItem) -> Result<(), CatalogFailure> {
        self.ensure_writable()?;
        if item.applied_epoch_ms == 0 {
            item.applied_epoch_ms = now_epoch_ms();
        }
        self.doc
            .history
            .retain(|h| !(h.id == item.id && h.monitor_id == item.monitor_id));
        self.doc.history.insert(0, item);
        if self.doc.history.len() > MAX_HISTORY_ENTRIES {
            self.doc.history.truncate(MAX_HISTORY_ENTRIES);
        }
        self.persist()
    }

    pub fn set_active_dynamic(
        &mut self,
        assignments: Vec<MonitorDynamicAssignment>,
    ) -> Result<(), CatalogFailure> {
        self.ensure_writable()?;
        self.doc.active_dynamic = assignments;
        self.persist()
    }

    pub fn clear_active_dynamic(&mut self) -> Result<(), CatalogFailure> {
        self.ensure_writable()?;
        if self.doc.active_dynamic.is_empty() {
            return Ok(());
        }
        self.doc.active_dynamic.clear();
        self.persist()
    }

    fn ensure_writable(&self) -> Result<(), CatalogFailure> {
        if self.protected {
            Err(CatalogFailure::ProtectedRecord)
        } else {
            Ok(())
        }
    }

    fn persist(&self) -> Result<(), CatalogFailure> {
        let bytes = serde_json::to_vec_pretty(&self.doc)
            .map_err(|_| CatalogFailure::StorageUnavailable)?;
        write_atomic(&self.path, &bytes)
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, CatalogFailure> {
    let meta = fs::symlink_metadata(path).map_err(|_| CatalogFailure::StorageUnavailable)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(CatalogFailure::StorageUnavailable);
    }
    let file = File::open(path).map_err(|_| CatalogFailure::StorageUnavailable)?;
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|_| CatalogFailure::StorageUnavailable)?;
    if buf.len() as u64 > limit {
        return Err(CatalogFailure::SizeExceeded);
    }
    Ok(buf)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CatalogFailure> {
    let Some(parent) = path.parent() else {
        return Err(CatalogFailure::StorageUnavailable);
    };
    fs::create_dir_all(parent).map_err(|_| CatalogFailure::StorageUnavailable)?;
    let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("wallpaper"),
        std::process::id(),
        seq
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .map_err(|_| CatalogFailure::StorageUnavailable)?;
    if file.write_all(bytes).is_err() || file.sync_all().is_err() {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(CatalogFailure::StorageUnavailable);
    }
    drop(file);
    #[cfg(windows)]
    {
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        return Err(CatalogFailure::StorageUnavailable);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "harbor-wallpaper-lib-{}-{}-{tag}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn catalog_manifest_validates_entries_and_caches_fallback() {
        let dir = temp_dir("catalog");
        let sha = "a".repeat(64);
        let valid_json = serde_json::json!({
            "version": 1,
            "entries": [
                {
                    "id": "remote-1",
                    "name": "晨光海面",
                    "category": "风景",
                    "kind": "static_image",
                    "source": "https://example.com/wallpapers/morning.jpg",
                    "size": 10240,
                    "sha256": sha
                },
                {
                    "id": "bad-http",
                    "name": "不安全",
                    "category": "bad",
                    "kind": "static_image",
                    "source": "http://example.com/a.jpg",
                    "size": 100,
                    "sha256": sha
                },
                {
                    "id": "bad-traversal",
                    "name": "穿越",
                    "category": "bad",
                    "kind": "static_image",
                    "source": "https://example.com/../secret.jpg",
                    "size": 100,
                    "sha256": sha
                }
            ]
        })
        .to_string();

        let fresh = load_catalog_with_cache(&dir, || Ok(valid_json.as_bytes().to_vec())).unwrap();
        assert_eq!(fresh.source, CatalogSource::RemoteFresh);
        assert!(fresh.entries.iter().any(|e| e.id == "remote-1"));
        assert!(!fresh.entries.iter().any(|e| e.id == "bad-http"));
        assert!(!fresh.entries.iter().any(|e| e.id == "bad-traversal"));
        assert!(fresh.entries.iter().any(|e| e.id == "scene:aurora"));

        // Offline now falls back to cached remote + built-in scenes
        let offline = load_catalog_with_cache(&dir, || Err(CatalogFailure::Offline)).unwrap();
        assert_eq!(offline.source, CatalogSource::CachedFallback);
        assert_eq!(offline.warning, Some(CatalogFailure::Offline));
        assert!(offline.entries.iter().any(|e| e.id == "remote-1"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn favorites_history_and_dynamic_recovery_survive_restart_and_protect_corrupt() {
        let dir = temp_dir("store");
        {
            let mut store = LibraryStore::open_in(&dir).unwrap();
            assert!(!store.is_protected());
            assert!(store
                .toggle_favorite(FavoriteItem {
                    id: "scene:aurora".into(),
                    name: "极光流光".into(),
                    category: "内置动态".into(),
                    kind: WallpaperKind::DynamicScene,
                    source: "scene:aurora".into(),
                })
                .unwrap());
            store
                .record_history(HistoryItem {
                    id: "scene:aurora".into(),
                    name: "极光流光".into(),
                    kind: WallpaperKind::DynamicScene,
                    monitor_id: Some("MON-1".into()),
                    source: "scene:aurora".into(),
                    applied_epoch_ms: 1700000000000,
                })
                .unwrap();
            store
                .set_active_dynamic(vec![MonitorDynamicAssignment {
                    monitor_id: "MON-1".into(),
                    kind: WallpaperKind::DynamicScene,
                    source: "scene:aurora".into(),
                    display_name: "极光流光".into(),
                    manually_paused: false,
                }])
                .unwrap();
        }
        {
            let reopened = LibraryStore::open_in(&dir).unwrap();
            assert!(reopened.is_favorite("scene:aurora"));
            assert_eq!(reopened.history().len(), 1);
            assert_eq!(reopened.active_dynamic().len(), 1);
            assert_eq!(reopened.active_dynamic()[0].monitor_id, "MON-1");
        }
        // Future version record must stay protected byte-for-byte
        let raw_future = br#"{"version":99,"future":true}"#;
        fs::write(dir.join(LIBRARY_FILE), raw_future).unwrap();
        let mut protected = LibraryStore::open_in(&dir).unwrap();
        assert!(protected.is_protected());
        assert_eq!(
            protected.clear_active_dynamic(),
            Err(CatalogFailure::ProtectedRecord)
        );
        assert_eq!(fs::read(dir.join(LIBRARY_FILE)).unwrap(), raw_future);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn d15_preferences_bridge_reads_directory_and_runtime_policy() {
        let json = br#"{
            "version": 2,
            "preferences": {
                "language": "zh-CN",
                "uiTheme": "dark",
                "interfaceScale": 125,
                "autostart": false,
                "balancedMode": true,
                "gameMode": false,
                "autoGameMode": true,
                "gamePrograms": ["C:\\Games\\Sample.exe"],
                "dataDirectory": "D:\\HarborData",
                "wallpaperDirectory": "D:\\MyWallpapers",
                "updateReminders": true
            }
        }"#;
        let prefs = WallpaperPreferences::decode_json(json).unwrap();
        assert_eq!(
            prefs.resolve_wallpaper_dir(Path::new(r"C:\fallback")),
            PathBuf::from(r"D:\MyWallpapers")
        );
        let normal = prefs.runtime_policy(&[]);
        assert!(!normal.pause_dynamic_wallpapers);
        assert_eq!(normal.watchdog_interval_ms, 1000);
        let in_game = prefs.runtime_policy(&[r"c:\games\sample.exe"]);
        assert!(in_game.game_mode_active);
        assert!(in_game.pause_dynamic_wallpapers);
        assert_eq!(in_game.watchdog_interval_ms, 2000);
    }
}
