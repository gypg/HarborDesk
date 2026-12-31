use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

mod names;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OnlineQuery {
    pub source: String,
    #[serde(default)]
    pub media_type: String,
    pub query: String,
    pub category: String,
    pub resolution: String,
    pub sort: String,
    pub page: u32,
}

impl OnlineQuery {
    pub fn normalized(
        source: &str,
        query: &str,
        category: &str,
        resolution: &str,
        sort: &str,
        page: u32,
    ) -> Self {
        let src = match source.trim().to_ascii_lowercase().as_str() {
            "wallpaperwaves" => "wallpaperwaves",
            "loopwalls" => "loopwalls",
            "wallhaven" => "wallhaven",
            "motionbgs" => "motionbgs",
            "bing" => "bing",
            "safebooru" => "safebooru",
            _ => "all",
        };
        let res = match resolution.trim().to_ascii_lowercase().as_str() {
            "4k" => "4k",
            "all" | "any" => "all",
            _ => "2k",
        };
        let srt = match sort.trim().to_ascii_lowercase().as_str() {
            "latest" | "newest" => "latest",
            _ => "popular",
        };
        let cat = if crate::wallpaper_storage::CATEGORIES.contains(&category.trim()) {
            category.trim()
        } else {
            "all"
        };
        Self {
            source: src.to_string(),
            media_type: "all".into(),
            query: query.trim().chars().take(80).collect(),
            category: cat.to_string(),
            resolution: res.to_string(),
            sort: srt.to_string(),
            page: page.max(1).min(50),
        }
    }

    fn with_media_type(mut self, kind: &str) -> Self {
        self.media_type = match kind {
            "static" | "live" => kind,
            _ => "all",
        }.into();
        if self.source != "all" && !self.accepts_source(&self.source) {
            self.source = "all".into();
        }
        self
    }

    fn accepts_source(&self, source: &str) -> bool {
        let live = matches!(source, "motionbgs" | "wallpaperwaves" | "loopwalls");
        match self.media_type.as_str() {
            "live" => live,
            "static" => !live,
            _ => true,
        }
    }

    fn cache_key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}|{}",
            self.source, self.media_type, self.query, self.category, self.resolution, self.sort, self.page
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineWallpaperItem {
    pub id: String,
    pub source: String,
    pub source_label: String,
    pub title: String,
    pub category: String,
    pub kind: String,
    pub resolution: String,
    pub size_bytes: u64,
    pub thumbnail_url: String,
    #[serde(default)]
    pub preview_url: String,
    pub media_url: String,
    pub page_url: String,
    pub file_ext: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    pub downloaded: bool,
    pub local_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineDownloadStatus {
    pub active: bool,
    pub task_id: String,
    pub item_id: String,
    pub title: String,
    pub source_label: String,
    pub status: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub connections: u8,
    pub resumed: bool,
    pub target_path: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineCatalogSnapshot {
    pub query: OnlineQuery,
    pub loading: bool,
    pub initialized: bool,
    pub error: String,
    pub source_notes: Vec<String>,
    pub items: Vec<OnlineWallpaperItem>,
    pub favorites: Vec<OnlineWallpaperItem>,
    pub has_more: bool,
    pub download: OnlineDownloadStatus,
}

struct OnlineRuntimeState {
    query: OnlineQuery,
    loading: bool,
    initialized: bool,
    error: String,
    source_notes: Vec<String>,
    items: Vec<OnlineWallpaperItem>,
    has_more: bool,
    request_seq: u64,
    cache: HashMap<String, (Vec<OnlineWallpaperItem>, bool, Vec<String>)>,
    known_items: HashMap<String, OnlineWallpaperItem>,
}

impl Default for OnlineRuntimeState {
    fn default() -> Self {
        Self {
            query: OnlineQuery::normalized("all", "", "all", "2k", "popular", 1),
            loading: false,
            initialized: false,
            error: String::new(),
            source_notes: Vec::new(),
            items: Vec::new(),
            has_more: true,
            request_seq: 0,
            cache: HashMap::new(),
            known_items: HashMap::new(),
        }
    }
}

fn runtime_state() -> &'static Mutex<OnlineRuntimeState> {
    static STATE: OnceLock<Mutex<OnlineRuntimeState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(OnlineRuntimeState::default()))
}

fn download_state() -> &'static Mutex<OnlineDownloadStatus> {
    static DL: OnceLock<Mutex<OnlineDownloadStatus>> = OnceLock::new();
    DL.get_or_init(|| {
        Mutex::new(OnlineDownloadStatus {
            status: "idle".to_string(),
            ..Default::default()
        })
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TaskStructureKey {
    id: String,
    item_id: String,
    title: String,
    source: String,
    source_label: String,
    category: String,
    kind: String,
    thumbnail_url: String,
    page_url: String,
    media_url: String,
    referer: String,
    target_path: String,
    status: String,
    resumed: bool,
    auto_apply: bool,
    error: String,
}

impl TaskStructureKey {
    fn from_record(task: &crate::wallpaper_downloader::DownloadTaskRecord) -> Self {
        Self {
            id: task.id.clone(),
            item_id: task.item_id.clone(),
            title: task.title.clone(),
            source: task.source.clone(),
            source_label: task.source_label.clone(),
            category: task.category.clone(),
            kind: task.kind.clone(),
            thumbnail_url: task.thumbnail_url.clone(),
            page_url: task.page_url.clone(),
            media_url: task.media_url.clone(),
            referer: task.referer.clone(),
            target_path: task.target_path.clone(),
            status: task.status.clone(),
            resumed: task.resumed,
            auto_apply: task.auto_apply,
            error: task.error.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TaskProgressFields {
    received_bytes: u64,
    total_bytes: u64,
    speed_bytes_per_sec: u64,
    connections: u8,
    stage: String,
    updated_at: u64,
}

impl TaskProgressFields {
    fn from_record(task: &crate::wallpaper_downloader::DownloadTaskRecord) -> Self {
        Self {
            received_bytes: task.received_bytes,
            total_bytes: task.total_bytes,
            speed_bytes_per_sec: task.speed_bytes_per_sec,
            connections: task.connections,
            stage: task.stage.clone(),
            updated_at: task.updated_at,
        }
    }
}

#[derive(Default)]
struct ProgressTracker {
    seq: u64,
    structure_seq: u64,
    baseline_seq: Option<u64>,
    structure: Vec<TaskStructureKey>,
    progress: Vec<TaskProgressFields>,
    last_online: Option<OnlineDownloadStatus>,
}

impl ProgressTracker {
    fn reset_baseline(&mut self) {
        self.baseline_seq = None;
        self.structure.clear();
        self.progress.clear();
        self.last_online = None;
    }

    fn build_payload(
        &mut self,
        snapshot: &crate::wallpaper_downloader::DownloadCenterSnapshot,
        online: &OnlineDownloadStatus,
    ) -> serde_json::Value {
        let next_structure: Vec<TaskStructureKey> = snapshot
            .tasks
            .iter()
            .map(TaskStructureKey::from_record)
            .collect();
        let next_progress: Vec<TaskProgressFields> = snapshot
            .tasks
            .iter()
            .map(TaskProgressFields::from_record)
            .collect();
        self.seq = self.seq.saturating_add(1);
        let seq = self.seq;

        let needs_full = self.baseline_seq.is_none() || self.structure != next_structure;
        if needs_full {
            self.structure_seq = self.structure_seq.saturating_add(1);
            self.baseline_seq = Some(seq);
            self.structure = next_structure;
            self.progress = next_progress;
            self.last_online = Some(online.clone());
            return serde_json::json!({
                "type": "downloadProgress",
                "seq": seq,
                "structureSeq": self.structure_seq,
                "downloadCenter": snapshot,
                "onlineDownload": online,
            });
        }

        let base_seq = self.baseline_seq.unwrap_or(seq);
        let mut delta = Vec::new();
        for (idx, task) in snapshot.tasks.iter().enumerate() {
            let prev = &self.progress[idx];
            let curr = &next_progress[idx];
            if prev == curr {
                continue;
            }
            let mut item = serde_json::Map::new();
            item.insert("id".into(), serde_json::json!(task.id));
            if prev.received_bytes != curr.received_bytes {
                item.insert("receivedBytes".into(), serde_json::json!(curr.received_bytes));
            }
            if prev.total_bytes != curr.total_bytes {
                item.insert("totalBytes".into(), serde_json::json!(curr.total_bytes));
            }
            if prev.speed_bytes_per_sec != curr.speed_bytes_per_sec {
                item.insert("speedBytesPerSec".into(), serde_json::json!(curr.speed_bytes_per_sec));
            }
            if prev.connections != curr.connections {
                item.insert("connections".into(), serde_json::json!(curr.connections));
            }
            if prev.stage != curr.stage {
                item.insert("stage".into(), serde_json::json!(curr.stage));
            }
            if prev.updated_at != curr.updated_at {
                item.insert("updatedAt".into(), serde_json::json!(curr.updated_at));
            }
            delta.push(serde_json::Value::Object(item));
        }
        let online_changed = self.last_online.as_ref() != Some(online);
        self.baseline_seq = Some(seq);
        self.progress = next_progress;
        let mut payload = serde_json::json!({
            "type": "downloadProgress",
            "seq": seq,
            "baseSeq": base_seq,
            "structureSeq": self.structure_seq,
            "delta": delta,
        });
        if online_changed {
            self.last_online = Some(online.clone());
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("onlineDownload".into(), serde_json::json!(online));
            }
        }
        payload
    }
}

fn progress_tracker() -> &'static Mutex<ProgressTracker> {
    static TRACKER: OnceLock<Mutex<ProgressTracker>> = OnceLock::new();
    TRACKER.get_or_init(|| Mutex::new(ProgressTracker::default()))
}

pub fn reset_download_progress_baseline() {
    if let Ok(mut tracker) = progress_tracker().lock() {
        tracker.reset_baseline();
    }
}

pub fn download_progress_payload_json() -> serde_json::Value {
    let dl = download_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let snapshot = crate::wallpaper_downloader::download_center_snapshot();
    if let Ok(mut tracker) = progress_tracker().lock() {
        tracker.build_payload(&snapshot, &dl)
    } else {
        serde_json::json!({
            "type": "downloadProgress",
            "downloadCenter": snapshot,
            "onlineDownload": dl,
        })
    }
}

fn favorites_store_path() -> Option<PathBuf> {
    harbor_app_preferences::resolve_data_root_from_env()
        .map(|root| root.join("Wallpaper").join("online_favorites.json"))
}

fn favorites_state() -> &'static Mutex<Vec<OnlineWallpaperItem>> {
    static FAVS: OnceLock<Mutex<Vec<OnlineWallpaperItem>>> = OnceLock::new();
    FAVS.get_or_init(|| {
        let initial = favorites_store_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Vec<OnlineWallpaperItem>>(&s).ok())
            .unwrap_or_default();
        Mutex::new(initial)
    })
}

fn persist_favorites(list: &[OnlineWallpaperItem]) {
    let Some(path) = favorites_store_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(list) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub fn toggle_online_favorite(item_id: &str) -> Result<bool, String> {
    let target_id = item_id.trim();
    if target_id.is_empty() {
        return Err("缺少壁纸 ID".into());
    }
    let candidate = runtime_state().lock().ok().and_then(|st| {
        st.items
            .iter()
            .find(|i| i.id == target_id)
            .cloned()
            .or_else(|| st.known_items.get(target_id).cloned())
    });
    let now_fav = {
        let mut favs = favorites_state()
            .lock()
            .map_err(|_| "收藏状态锁异常".to_string())?;
        if let Some(pos) = favs.iter().position(|f| f.id == target_id) {
            favs.remove(pos);
            persist_favorites(&favs);
            false
        } else if let Some(mut item) = candidate {
            item.favorite = true;
            favs.insert(0, item);
            favs.truncate(200);
            persist_favorites(&favs);
            true
        } else {
            return Err("未找到该在线壁纸，请刷新列表后再试".into());
        }
    };
    crate::notify_studio_state_changed();
    Ok(now_fav)
}

fn url_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        let safe = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut idx = 0usize;
    while idx < chars.len() {
        if chars[idx] == '&' {
            if let Some(rel_end) = chars[idx + 1..].iter().take(12).position(|&c| c == ';') {
                let entity: String = chars[idx + 1..idx + 1 + rel_end].iter().collect();
                let decoded = match entity.as_str() {
                    "amp" => Some("&".to_string()),
                    "lt" => Some("<".to_string()),
                    "gt" => Some(">".to_string()),
                    "quot" => Some("\"".to_string()),
                    "apos" => Some("'".to_string()),
                    "nbsp" => Some(" ".to_string()),
                    "ndash" => Some("-".to_string()),
                    "mdash" => Some("-".to_string()),
                    "rsquo" | "lsquo" => Some("'".to_string()),
                    "rdquo" | "ldquo" => Some("\"".to_string()),
                    _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                        u32::from_str_radix(&entity[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string())
                    }
                    _ if entity.starts_with('#') => entity[1..]
                        .parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| match c {
                            '\u{2013}' | '\u{2014}' => "-".to_string(),
                            '\u{2018}' | '\u{2019}' => "'".to_string(),
                            '\u{201C}' | '\u{201D}' => "\"".to_string(),
                            '\u{00A0}' => " ".to_string(),
                            other => other.to_string(),
                        }),
                    _ => None,
                };
                if let Some(val) = decoded {
                    out.push_str(&val);
                    idx += rel_end + 2;
                    continue;
                }
            }
        }
        out.push(chars[idx]);
        idx += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_title_for_filename(title: &str, fallback: &str) -> String {
    let trimmed = decode_html_entities(title);
    let safe = crate::wallpaper_storage::sanitize_segment(&trimmed, fallback);
    let compact: String = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    let limited: String = compact.chars().take(92).collect();
    let final_stem = limited.trim().trim_matches('.').trim().to_string();
    if final_stem.is_empty() {
        fallback.to_string()
    } else {
        final_stem
    }
}

pub fn target_path_for_online_item(storage_root: &Path, item: &OnlineWallpaperItem) -> PathBuf {
    let cat = crate::wallpaper_storage::sanitize_segment(
        if item.category.trim().is_empty() {
            "其他"
        } else {
            item.category.trim()
        },
        "其他",
    );
    let ext = item
        .file_ext
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    let ext = if ext.is_empty() {
        if item.kind == "video" { "mp4" } else { "jpg" }
    } else {
        ext.as_str()
    };
    let fallback = crate::wallpaper_storage::sanitize_segment(&item.id, "wallpaper");
    let mut stem = clean_title_for_filename(&item.title, &fallback);
    if let Some(number) = item.id.strip_prefix("sb:").filter(|value| value.bytes().all(|byte| byte.is_ascii_digit())) {
        if !stem.ends_with(&format!("#{number}")) {
            stem.push_str(&format!(" #{number}"));
        }
    }
    storage_root.join(cat).join(format!("{stem}.{ext}"))
}

struct LocalFiles {
    downloaded: HashMap<String, PathBuf>,
    saved: std::sync::Arc<HashMap<String, PathBuf>>,
    indexed: std::sync::Arc<HashMap<String, PathBuf>>,
}

impl LocalFiles {
    fn for_library(root: &Path) -> Self {
        let downloaded = crate::wallpaper_downloader::download_center_snapshot().tasks
            .into_iter().filter(|task| task.status == "done" && Path::new(&task.target_path).starts_with(root))
            .map(|task| (task.item_id, PathBuf::from(task.target_path))).collect();
        Self { downloaded, saved: names::snapshot(), indexed: crate::wallpaper_storage::cached_names(root) }
    }
}

fn match_existing_local_path(
    storage_root: &Path,
    item: &OnlineWallpaperItem,
    files: &LocalFiles,
) -> Option<PathBuf> {
    let saved = files.saved.get(&item.id)
        .filter(|path| path.parent().and_then(Path::parent) == Some(storage_root));
    for path in [saved, files.downloaded.get(&item.id), files.indexed.get(&item.id)].into_iter().flatten() {
        if crate::wallpaper_storage::is_supported_wallpaper_path(path) {
            return Some(path.clone());
        }
    }
    let primary = target_path_for_online_item(storage_root, item);
    crate::wallpaper_storage::is_supported_wallpaper_path(&primary).then_some(primary)
}

fn find_existing_local_path(storage_root: &Path, item: &OnlineWallpaperItem) -> Option<PathBuf> {
    match_existing_local_path(storage_root, item, &LocalFiles::for_library(storage_root))
}

fn annotate_online_local_presence(storage_root: &Path, items: &mut [OnlineWallpaperItem], files: &LocalFiles) {
    let fav_ids: std::collections::HashSet<String> = favorites_state()
        .lock()
        .map(|g| g.iter().map(|i| i.id.clone()).collect())
        .unwrap_or_default();
    for item in items.iter_mut() {
        item.favorite = fav_ids.contains(&item.id);
        if item.source == "safebooru" {
            item.title = names::anime_title(&item.tags);
            item.tags = names::labels(&item.tags);
        }
        if let Some(found) = match_existing_local_path(storage_root, item, files) {
            item.downloaded = true;
            if files.saved.get(&item.id) == Some(&found) && target_path_for_online_item(storage_root, item) != found {
                if let Some(name) = found.file_stem().and_then(|stem| stem.to_str()) {
                    item.title = name.to_string();
                }
            }
            item.local_path = found.to_string_lossy().to_string();
        } else {
            item.downloaded = false;
            item.local_path.clear();
        }
    }
}

fn detect_resolution_hint(text: &str) -> String {
    let low = text.to_ascii_lowercase();
    if low.contains("7680x4320") || low.contains("8k") {
        "8K".to_string()
    } else if low.contains("3840x2160") || low.contains("4k") {
        "4K (3840x2160)".to_string()
    } else if low.contains("2560x1440") || low.contains("2k") || low.contains("1440p") {
        "2K (2560x1440)".to_string()
    } else if low.contains("1920x1080") || low.contains("1080p") {
        "1080P".to_string()
    } else {
        "高清动态".to_string()
    }
}

fn map_wallpaperwaves_category(cat_ids: &[u64]) -> &'static str {
    for &cid in cat_ids {
        match cid {
            149 | 250 => return "动漫二次元",
            203 | 209 => return "游戏",
            211 | 202 | 252 => return "科幻赛博朋克",
            269 | 196 => return "自然风景",
            197 => return "汽车",
            195 => return "科技抽象",
            _ => {}
        }
    }
    "其他"
}

fn wallpaperwaves_cat_filter(category: &str) -> Option<&'static str> {
    match category {
        "动漫二次元" => Some("149,250"),
        "游戏" => Some("203,209"),
        "科幻赛博朋克" => Some("211,202,252"),
        "自然风景" => Some("269,196"),
        "汽车" => Some("197"),
        "科技抽象" => Some("195"),
        "其他" => Some("331,324"),
        _ => None,
    }
}

fn map_keywords_to_category(text: &str) -> &'static str {
    let low = text.to_ascii_lowercase();
    if low.contains("anime")
        || low.contains("manga")
        || low.contains("genshin")
        || low.contains("honkai")
        || low.contains("jujutsu")
        || low.contains("naruto")
        || low.contains("demon slayer")
        || low.contains("one piece")
        || low.contains("chainsaw")
        || low.contains("miku")
    {
        "动漫二次元"
    } else if low.contains("game")
        || low.contains("gaming")
        || low.contains("league of legends")
        || low.contains("valorant")
        || low.contains("elden")
        || low.contains("zelda")
        || low.contains("minecraft")
        || low.contains("call of duty")
        || low.contains("hollow knight")
    {
        "游戏"
    } else if low.contains("cyberpunk")
        || low.contains("sci-fi")
        || low.contains("space")
        || low.contains("galaxy")
        || low.contains("black hole")
        || low.contains("neon")
        || low.contains("futuristic")
    {
        "科幻赛博朋克"
    } else if low.contains("car")
        || low.contains("bmw")
        || low.contains("porsche")
        || low.contains("ferrari")
        || low.contains("gtr")
        || low.contains("lamborghini")
        || low.contains("supra")
        || low.contains("drift")
    {
        "汽车"
    } else if low.contains("landscape")
        || low.contains("nature")
        || low.contains("mountain")
        || low.contains("forest")
        || low.contains("ocean")
        || low.contains("sunset")
        || low.contains("sunrise")
        || low.contains("river")
        || low.contains("rain")
        || low.contains("snow")
        || low.contains("koi")
    {
        "自然风景"
    } else if low.contains("abstract")
        || low.contains("minimal")
        || low.contains("fluid")
        || low.contains("geometry")
        || low.contains("wave")
    {
        "科技抽象"
    } else {
        "其他"
    }
}

fn extract_featured_thumb(post: &Value) -> String {
    if let Some(url) = post
        .pointer("/_embedded/wp:featuredmedia/0/media_details/sizes/medium_large/source_url")
        .or_else(|| post.pointer("/_embedded/wp:featuredmedia/0/source_url"))
        .and_then(Value::as_str)
    {
        if url.starts_with("http") {
            return url.to_string();
        }
    }
    String::new()
}

fn extract_loopwalls_download_url(html: &str) -> Option<String> {
    let marker = "https://loopwalls.com/download/";
    let start = html.find(marker)?;
    let rest = &html[start..];
    let end = rest
        .find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\n' | '\r'))
        .unwrap_or(rest.len());
    let raw = decode_html_entities(&rest[..end]);
    if raw.starts_with(marker) {
        Some(raw)
    } else {
        None
    }
}

pub(crate) fn parse_wallpaperwaves_posts(raw_json: &str) -> Result<Vec<OnlineWallpaperItem>, String> {
    let arr: Vec<Value> = serde_json::from_str(raw_json)
        .map_err(|e| format!("解析 WallpaperWaves 列表失败：{e}"))?;
    let mut out = Vec::with_capacity(arr.len());
    for post in arr {
        let Some(post_id) = post.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let raw_title = post
            .pointer("/title/rendered")
            .and_then(Value::as_str)
            .unwrap_or("");
        let title = decode_html_entities(raw_title);
        if title.is_empty() {
            continue;
        }
        let page_url = post
            .get("link")
            .and_then(Value::as_str)
            .unwrap_or("https://wallpaperwaves.com/")
            .to_string();
        let cat_ids: Vec<u64> = post
            .get("categories")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        let category = map_wallpaperwaves_category(&cat_ids).to_string();
        let content = post
            .pointer("/content/rendered")
            .and_then(Value::as_str)
            .unwrap_or("");
        let resolution = detect_resolution_hint(&format!("{title} {content}"));
        let thumbnail_url = extract_featured_thumb(&post);
        let media_url = format!("https://wallpaperwaves.com/ww2-download.php?post={post_id}");
        out.push(OnlineWallpaperItem {
            id: format!("ww:{post_id}"),
            source: "wallpaperwaves".to_string(),
            source_label: "WallpaperWaves".to_string(),
            title,
            category,
            kind: "video".to_string(),
            resolution,
            size_bytes: 0,
            preview_url: thumbnail_url.clone(),
            thumbnail_url,
            media_url,
            page_url,
            file_ext: "mp4".to_string(),
            author: String::new(),
            tags: Vec::new(),
            favorite: false,
            downloaded: false,
            local_path: String::new(),
        });
    }
    Ok(out)
}

pub(crate) fn parse_loopwalls_posts(raw_json: &str) -> Result<Vec<OnlineWallpaperItem>, String> {
    let arr: Vec<Value> = serde_json::from_str(raw_json)
        .map_err(|e| format!("解析 LoopWalls 列表失败：{e}"))?;
    let mut out = Vec::with_capacity(arr.len());
    for post in arr {
        let Some(post_id) = post.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let raw_title = post
            .pointer("/title/rendered")
            .and_then(Value::as_str)
            .unwrap_or("");
        let title = decode_html_entities(raw_title);
        if title.is_empty() {
            continue;
        }
        let page_url = post
            .get("link")
            .and_then(Value::as_str)
            .unwrap_or("https://loopwalls.com/")
            .to_string();
        let content = post
            .pointer("/content/rendered")
            .and_then(Value::as_str)
            .unwrap_or("");
        let media_url = extract_loopwalls_download_url(content).unwrap_or_default();
        let cat_ids: Vec<u64> = post
            .get("categories")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        let category = if cat_ids.contains(&9) || cat_ids.contains(&42) {
            "动漫二次元"
        } else if cat_ids.contains(&7) || cat_ids.contains(&246) {
            "汽车"
        } else {
            map_keywords_to_category(&title)
        }
        .to_string();
        let resolution = detect_resolution_hint(&format!("{title} {content}"));
        let thumbnail_url = extract_featured_thumb(&post);
        out.push(OnlineWallpaperItem {
            id: format!("lw:{post_id}"),
            source: "loopwalls".to_string(),
            source_label: "LoopWalls".to_string(),
            title,
            category,
            kind: "video".to_string(),
            resolution,
            size_bytes: 0,
            preview_url: thumbnail_url.clone(),
            thumbnail_url,
            media_url,
            page_url,
            file_ext: "mp4".to_string(),
            author: String::new(),
            tags: Vec::new(),
            favorite: false,
            downloaded: false,
            local_path: String::new(),
        });
    }
    Ok(out)
}

fn wallhaven_category_query(category: &str) -> (&'static str, &'static str) {
    match category {
        "动漫二次元" => ("010", ""),
        "游戏" => ("110", "game"),
        "科幻赛博朋克" => ("110", "cyberpunk scifi"),
        "自然风景" => ("100", "landscape nature"),
        "汽车" => ("100", "car"),
        "科技抽象" => ("100", "abstract minimal"),
        _ => ("110", ""),
    }
}

pub(crate) fn parse_wallhaven_search(
    raw_json: &str,
    hint_category: &str,
    hint_query: &str,
) -> Result<(Vec<OnlineWallpaperItem>, bool), String> {
    let val: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("解析 Wallhaven 数据失败：{e}"))?;
    let arr = val
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "Wallhaven 响应缺少 data 数组".to_string())?;
    let current_page = val
        .pointer("/meta/current_page")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let last_page = val
        .pointer("/meta/last_page")
        .and_then(Value::as_u64)
        .unwrap_or(1);

    let mut out = Vec::with_capacity(arr.len());
    for row in arr {
        let Some(wid) = row.get("id").and_then(Value::as_str) else {
            continue;
        };
        let media_url = row
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !media_url.starts_with("http") {
            continue;
        }
        let resolution = row
            .get("resolution")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let file_type = row
            .get("file_type")
            .and_then(Value::as_str)
            .unwrap_or("image/jpeg");
        let file_ext = if file_type.contains("png") || media_url.ends_with(".png") {
            "png"
        } else if file_type.contains("webp") || media_url.ends_with(".webp") {
            "webp"
        } else {
            "jpg"
        };
        let raw_cat = row
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("general");
        let category = if hint_category != "all" && !hint_category.is_empty() {
            hint_category.to_string()
        } else if raw_cat == "anime" {
            "动漫二次元".to_string()
        } else if !hint_query.trim().is_empty() {
            map_keywords_to_category(hint_query).to_string()
        } else {
            "自然风景".to_string()
        };
        let cat_label = match raw_cat {
            "anime" => "动漫精选",
            "people" => "人像精选",
            _ => "高清精选",
        };
        let title = if !hint_query.trim().is_empty() {
            format!("{} {} ({})", hint_query.trim(), resolution, wid)
        } else {
            format!("Wallhaven {} {} ({})", cat_label, resolution, wid)
        };
        let thumbnail_url = row
            .pointer("/thumbs/large")
            .or_else(|| row.pointer("/thumbs/small"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let page_url = row
            .get("url")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("https://wallhaven.cc/w/{wid}"));
        out.push(OnlineWallpaperItem {
            id: format!("wh:{wid}"),
            source: "wallhaven".to_string(),
            source_label: "Wallhaven".to_string(),
            title,
            category,
            kind: "image".to_string(),
            resolution,
            size_bytes: row.get("file_size").and_then(Value::as_u64).unwrap_or(0),
            preview_url: media_url.clone(),
            thumbnail_url,
            media_url,
            page_url,
            file_ext: file_ext.to_string(),
            author: String::new(),
            tags: Vec::new(),
            favorite: false,
            downloaded: false,
            local_path: String::new(),
        });
    }
    Ok((out, current_page < last_page))
}

pub(crate) fn parse_motionbgs_html(
    html: &str,
    category_hint: &str,
) -> Vec<OnlineWallpaperItem> {
    let mut out = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for segment in html.split("<div class=tmb>").skip(1) {
        let block = if segment.len() > 1400 {
            &segment[..1400]
        } else {
            segment
        };
        let title = extract_attr_value(block, "title=\"", "\"")
            .or_else(|| extract_attr_value(block, "alt=\"", "\""))
            .map(|t| decode_html_entities(&t))
            .map(|t| {
                t.trim_end_matches(" live wallpaper")
                    .trim_end_matches(" Live Wallpaper")
                    .trim()
                    .to_string()
            })
            .unwrap_or_default();
        let href = extract_attr_value(block, "href=/", ">")
            .or_else(|| extract_attr_value(block, "href=\"/", "\""))
            .map(|s| s.split_whitespace().next().unwrap_or("").trim_matches('"').to_string())
            .unwrap_or_default();
        let Some(media_pos) = block.find("media/") else {
            continue;
        };
        let media_rest = &block[media_pos + 6..];
        let media_end = media_rest
            .find(|c: char| c == ' ' || c == '>' || c == '"' || c == '\'')
            .unwrap_or(media_rest.len());
        let media_rel = &media_rest[..media_end];
        let Some((id_part, file_part)) = media_rel.split_once('/') else {
            continue;
        };
        if id_part.is_empty() || !id_part.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if !seen_ids.insert(id_part.to_string()) {
            continue;
        }
        let file_clean = file_part.trim_end_matches(".webp");
        let slug = file_clean
            .split('.')
            .next()
            .unwrap_or(href.trim_matches('/'))
            .trim();
        if slug.is_empty() {
            continue;
        }
        let resolution = detect_resolution_hint(file_clean);
        let resolution = if resolution.is_empty() {
            "4K (3840x2160)".to_string()
        } else {
            resolution
        };
        let final_title = if title.is_empty() {
            slug.replace('-', " ")
        } else {
            title
        };
        let category = if !category_hint.is_empty() && category_hint != "all" {
            category_hint.to_string()
        } else {
            map_keywords_to_category(&final_title).to_string()
        };
        let thumbnail_url = format!("https://motionbgs.com/i/c/546x308/media/{id_part}/{file_clean}");
        let preview_url = format!("https://motionbgs.com/media/{id_part}/{slug}.960x540.mp4");
        let media_url = format!("https://motionbgs.com/dl/4k/{id_part}/");
        let page_url = if href.is_empty() {
            format!("https://motionbgs.com/{slug}")
        } else {
            format!("https://motionbgs.com/{}", href.trim_start_matches('/'))
        };
        out.push(OnlineWallpaperItem {
            id: format!("mb:{id_part}"),
            source: "motionbgs".to_string(),
            source_label: "MotionBGS".to_string(),
            title: final_title,
            category,
            kind: "video".to_string(),
            resolution,
            size_bytes: 0,
            thumbnail_url,
            preview_url,
            media_url,
            page_url,
            file_ext: "mp4".to_string(),
            author: String::new(),
            tags: Vec::new(),
            favorite: false,
            downloaded: false,
            local_path: String::new(),
        });
    }
    out
}

fn extract_attr_value(haystack: &str, prefix: &str, end_delim: &str) -> Option<String> {
    let start = haystack.find(prefix)? + prefix.len();
    let rest = &haystack[start..];
    let end = rest.find(end_delim)?;
    let val = rest[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

pub(crate) fn parse_bing_uhd_json(raw: &str) -> Result<Vec<OnlineWallpaperItem>, String> {
    let parsed: Value =
        serde_json::from_str(raw).map_err(|e| format!("解析 Bing 壁纸数据失败：{e}"))?;
    let rows = parsed
        .get("images")
        .and_then(Value::as_array)
        .ok_or_else(|| "Bing 壁纸响应缺少 images 列表".to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let urlbase = row
            .get("urlbase")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if urlbase.is_empty() {
            continue;
        }
        let startdate = row
            .get("startdate")
            .and_then(Value::as_str)
            .unwrap_or("daily");
        let raw_title = row
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let copyright = row
            .get("copyright")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let (desc_part, author_part) = match copyright.rsplit_once('(') {
            Some((d, a)) => (d.trim(), a.trim_end_matches(')').trim()),
            None => (copyright, ""),
        };
        let title = if !raw_title.is_empty() {
            raw_title.to_string()
        } else if !desc_part.is_empty() {
            desc_part.to_string()
        } else {
            format!("Bing 每日壁纸 {startdate}")
        };
        let category = map_keywords_to_category(&format!("{title} {desc_part}")).to_string();
        let category = if category == "其他" {
            "自然风景".to_string()
        } else {
            category
        };
        let thumbnail_url = format!("https://www.bing.com{urlbase}_800x480.jpg");
        let preview_url = format!("https://www.bing.com{urlbase}_1920x1080.jpg");
        let media_url = format!("https://www.bing.com{urlbase}_UHD.jpg");
        let page_url = row
            .get("copyrightlink")
            .and_then(Value::as_str)
            .filter(|s| s.starts_with("http"))
            .unwrap_or("https://www.bing.com/")
            .to_string();
        out.push(OnlineWallpaperItem {
            id: format!("bing:{startdate}"),
            source: "bing".to_string(),
            source_label: "Bing 每日4K".to_string(),
            title,
            category,
            kind: "image".to_string(),
            resolution: "4K UHD".to_string(),
            size_bytes: 0,
            thumbnail_url,
            preview_url,
            media_url,
            page_url,
            file_ext: "jpg".to_string(),
            author: author_part.to_string(),
            tags: vec!["Bing".into(), "4K UHD".into()],
            favorite: false,
            downloaded: false,
            local_path: String::new(),
        });
    }
    Ok(out)
}

pub(crate) fn parse_safebooru_json(
    raw: &str,
    category_hint: &str,
) -> Result<Vec<OnlineWallpaperItem>, String> {
    let rows: Vec<Value> =
        serde_json::from_str(raw).map_err(|e| format!("解析 Safebooru 数据失败：{e}"))?;
    let mut out = Vec::new();
    for row in rows {
        let id = row.get("id").and_then(Value::as_u64).unwrap_or(0);
        let width = row.get("width").and_then(Value::as_u64).unwrap_or(0);
        let height = row.get("height").and_then(Value::as_u64).unwrap_or(0);
        if id == 0 || width < 1600 || height < 900 || width <= height {
            continue;
        }
        let dir = row
            .get("directory")
            .and_then(|v| v.as_u64().map(|n| n.to_string()).or_else(|| v.as_str().map(str::to_string)))
            .unwrap_or_default();
        let image = row.get("image").and_then(Value::as_str).unwrap_or("").trim();
        let hash = row.get("hash").and_then(Value::as_str).unwrap_or("").trim();
        if dir.is_empty() || image.is_empty() || hash.is_empty() {
            continue;
        }
        let ext = image
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .filter(|e| matches!(e.as_str(), "jpg" | "jpeg" | "png" | "webp"))
            .unwrap_or_else(|| "jpg".to_string());
        let tags_raw = row.get("tags").and_then(Value::as_str).unwrap_or("");
        let tags: Vec<String> = tags_raw
            .split_whitespace()
            .filter(|tag| tag.len() >= 3 && tag.len() < 80 && !tag.ends_with("highres"))
            .take(100)
            .map(|t| t.replace('_', " "))
            .collect();
        let title = names::anime_title(&tags);
        let has_sample = row.get("sample").is_some_and(|value| value == true || value == 1 || value == "1");
        let thumbnail_url = format!("https://safebooru.org/thumbnails/{dir}/thumbnail_{hash}.jpg");
        let media_url = format!("https://safebooru.org/images/{dir}/{image}");
        let preview_url = if has_sample {
            format!("https://safebooru.org/samples/{dir}/sample_{hash}.jpg")
        } else {
            media_url.clone()
        };
        let category = if !category_hint.is_empty() && category_hint != "all" {
            category_hint.to_string()
        } else {
            "动漫二次元".to_string()
        };
        out.push(OnlineWallpaperItem {
            id: format!("sb:{id}"),
            source: "safebooru".to_string(),
            source_label: "Safebooru".to_string(),
            title,
            category,
            kind: "image".to_string(),
            resolution: format!("{width}x{height}"),
            size_bytes: 0,
            thumbnail_url,
            preview_url,
            media_url,
            page_url: format!("https://safebooru.org/index.php?page=post&s=view&id={id}"),
            file_ext: if ext == "jpeg" { "jpg".into() } else { ext },
            author: row
                .get("owner")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            tags,
            favorite: false,
            downloaded: false,
            local_path: String::new(),
        });
    }
    Ok(out)
}

fn build_search_keyword(q: &OnlineQuery) -> String {
    if !q.query.trim().is_empty() {
        return names::search(&q.query, false);
    }
    let (_, extra) = wallhaven_category_query(&q.category);
    extra.to_string()
}

fn fetch_motionbgs(q: &OnlineQuery, limit: usize) -> Result<(Vec<OnlineWallpaperItem>, bool), String> {
    let kw = build_search_keyword(q);
    let url = if !kw.is_empty() {
        let enc = url_encode_component(&kw);
        if q.page > 1 {
            format!("https://motionbgs.com/search/{}?q={enc}", q.page)
        } else {
            format!("https://motionbgs.com/search?q={enc}")
        }
    } else if q.page > 1 {
        format!("https://motionbgs.com/{}", q.page)
    } else {
        "https://motionbgs.com/".to_string()
    };
    let html = crate::wallpaper_storage::win_net::http_get_text_with_timeout(
        &url,
        Some("https://motionbgs.com/"),
        3 * 1024 * 1024,
        6500,
        10000,
    )?;
    let mut items = parse_motionbgs_html(&html, &q.category);
    let has_more = items.len() >= 12;
    items.truncate(limit);
    Ok((items, has_more))
}

fn fetch_bing_uhd(q: &OnlineQuery) -> Result<(Vec<OnlineWallpaperItem>, bool), String> {
    let idx = (q.page.saturating_sub(1)) * 8;
    if idx > 8 {
        return Ok((Vec::new(), false));
    }
    let cn_url = format!(
        "https://cn.bing.com/HPImageArchive.aspx?format=js&idx={idx}&n=8&mkt=zh-CN"
    );
    let raw = match crate::wallpaper_storage::win_net::http_get_text_with_timeout(
        &cn_url,
        Some("https://cn.bing.com/"),
        512 * 1024,
        5000,
        8000,
    ) {
        Ok(text) => text,
        Err(_) => {
            let global_url = format!(
                "https://www.bing.com/HPImageArchive.aspx?format=js&idx={idx}&n=8&mkt=zh-CN"
            );
            crate::wallpaper_storage::win_net::http_get_text_with_timeout(
                &global_url,
                Some("https://www.bing.com/"),
                512 * 1024,
                6000,
                9000,
            )?
        }
    };
    let mut items = parse_bing_uhd_json(&raw)?;
    if !q.query.trim().is_empty() {
        let needle = q.query.trim().to_ascii_lowercase();
        items.retain(|it| {
            it.title.to_ascii_lowercase().contains(&needle)
                || it.author.to_ascii_lowercase().contains(&needle)
                || it.category.to_ascii_lowercase().contains(&needle)
        });
    }
    Ok((items, idx == 0))
}

fn fetch_safebooru(q: &OnlineQuery, limit: usize) -> Result<(Vec<OnlineWallpaperItem>, bool), String> {
    let mut tag_terms = vec!["highres".to_string()];
    let kw = if q.query.is_empty() { build_search_keyword(q) } else { names::search(&q.query, true) };
    for word in kw.split_whitespace().take(3) {
        let clean: String = word
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':'))
            .collect();
        if !clean.is_empty() {
            tag_terms.push(clean.to_ascii_lowercase());
        }
    }
    if !kw.is_empty() && tag_terms.len() == 1 {
        return Err("Safebooru 没有匹配的中文标签，请尝试英文关键词或其他来源".into());
    }
    let tags_param = url_encode_component(&tag_terms.join(" "));
    let pid = q.page.saturating_sub(1);
    let url = format!(
        "https://safebooru.org/index.php?page=dapi&s=post&q=index&json=1&limit=40&pid={pid}&tags={tags_param}"
    );
    let raw = crate::wallpaper_storage::win_net::http_get_text_with_timeout(
        &url,
        Some("https://safebooru.org/"),
        2 * 1024 * 1024,
        6500,
        10000,
    )?;
    let mut items = parse_safebooru_json(&raw, &q.category)?;
    let has_more = items.len() >= 6;
    items.truncate(limit);
    Ok((items, has_more))
}

pub(crate) fn build_wallhaven_semantic_title(
    detail_json: &str,
    resolution: &str,
    wid: &str,
) -> Option<String> {
    let val: Value = serde_json::from_str(detail_json).ok()?;
    let tags = val.pointer("/data/tags")?.as_array()?;
    let mut picked: Vec<String> = Vec::new();
    for tag in tags {
        if let Some(name) = tag.get("name").and_then(Value::as_str) {
            let clean = name.trim();
            if !clean.is_empty() && clean.len() <= 28 {
                picked.push(clean.to_string());
                if picked.len() >= 24 {
                    break;
                }
            }
        }
    }
    if picked.is_empty() {
        return None;
    }
    let chinese = names::labels(&picked);
    let joined = if chinese.is_empty() {
        picked[..picked.len().min(3)].join(" - ")
    } else {
        chinese[..chinese.len().min(3)].join(" · ")
    };
    if resolution.is_empty() {
        Some(format!("{joined} ({wid})"))
    } else {
        Some(format!("{joined} [{resolution}] ({wid})"))
    }
}

#[cfg(windows)]
fn fetch_wallpaperwaves(q: &OnlineQuery, per_page: u32) -> Result<(Vec<OnlineWallpaperItem>, bool), String> {
    let mut url = format!(
        "https://wallpaperwaves.com/wp-json/wp/v2/posts?per_page={per_page}&page={}&_embed=1",
        q.page
    );
    if !q.query.is_empty() {
        url.push_str("&search=");
        url.push_str(&url_encode_component(&names::search(&q.query, false)));
    }
    if let Some(cat_ids) = wallpaperwaves_cat_filter(&q.category) {
        url.push_str("&categories=");
        url.push_str(cat_ids);
    }
    let raw = crate::wallpaper_storage::win_net::http_get_text_with_timeout(
        &url,
        Some("https://wallpaperwaves.com/"),
        4 * 1024 * 1024,
        6500,
        10000,
    )?;
    let items = parse_wallpaperwaves_posts(&raw)?;
    let has_more = items.len() >= (per_page as usize).saturating_sub(2);
    Ok((items, has_more))
}

#[cfg(windows)]
fn fetch_loopwalls(q: &OnlineQuery, per_page: u32) -> Result<(Vec<OnlineWallpaperItem>, bool), String> {
    let mut url = format!(
        "https://loopwalls.com/wp-json/wp/v2/posts?per_page={per_page}&page={}&_embed=1",
        q.page
    );
    if !q.query.is_empty() {
        url.push_str("&search=");
        url.push_str(&url_encode_component(&names::search(&q.query, false)));
    }
    if q.category == "动漫二次元" {
        url.push_str("&categories=9");
    } else if q.category == "汽车" {
        url.push_str("&categories=7");
    }
    let raw = crate::wallpaper_storage::win_net::http_get_text_with_timeout(
        &url,
        Some("https://loopwalls.com/"),
        4 * 1024 * 1024,
        6000,
        9000,
    )?;
    let mut items = parse_loopwalls_posts(&raw)?;
    if q.category != "all" && q.category != "动漫二次元" && q.category != "汽车" {
        items.retain(|it| it.category == q.category);
    }
    let has_more = items.len() >= (per_page as usize).saturating_sub(3);
    Ok((items, has_more))
}

#[cfg(windows)]
fn fetch_wallhaven(q: &OnlineQuery) -> Result<(Vec<OnlineWallpaperItem>, bool), String> {
    let (cats, cat_kw) = wallhaven_category_query(&q.category);
    let combined_q = match (q.query.trim().is_empty(), cat_kw.is_empty()) {
        (true, true) => String::new(),
        (false, true) => names::search(&q.query, false),
        (true, false) => cat_kw.to_string(),
        (false, false) => format!("{} {}", names::search(&q.query, false), cat_kw),
    };
    let sorting = if q.sort == "latest" {
        "date_added"
    } else {
        "toplist"
    };
    let mut url = format!(
        "https://wallhaven.cc/api/v1/search?purity=100&categories={cats}&sorting={sorting}&page={}",
        q.page
    );
    if q.resolution == "4k" {
        url.push_str("&atleast=3840x2160");
    } else if q.resolution == "2k" {
        url.push_str("&atleast=2560x1440");
    }
    if !combined_q.is_empty() {
        url.push_str("&q=");
        url.push_str(&url_encode_component(&combined_q));
    }
    let raw = crate::wallpaper_storage::win_net::http_get_text_with_timeout(
        &url,
        Some("https://wallhaven.cc/"),
        4 * 1024 * 1024,
        6500,
        10000,
    )?;
    parse_wallhaven_search(&raw, &q.category, &q.query)
}

#[cfg(windows)]
pub(crate) fn execute_online_query(q: &OnlineQuery) -> Result<(Vec<OnlineWallpaperItem>, bool, Vec<String>), String> {
    let mut notes = Vec::new();
    match q.source.as_str() {
        "wallpaperwaves" => {
            let (items, more) = fetch_wallpaperwaves(q, 18)?;
            notes.push(format!("WallpaperWaves 已加载 {} 个免费动态壁纸", items.len()));
            Ok((items, more, notes))
        }
        "loopwalls" => {
            let (items, more) = fetch_loopwalls(q, 18)?;
            notes.push(format!("LoopWalls 已加载 {} 个 4K 动态壁纸", items.len()));
            Ok((items, more, notes))
        }
        "wallhaven" => {
            let (items, more) = fetch_wallhaven(q)?;
            notes.push(format!("Wallhaven 已加载 {} 张高清静态壁纸", items.len()));
            Ok((items, more, notes))
        }
        "motionbgs" => {
            let (items, more) = fetch_motionbgs(q, 20)?;
            notes.push(format!("MotionBGS 已加载 {} 个 4K 动态壁纸", items.len()));
            Ok((items, more, notes))
        }
        "bing" => {
            let (items, more) = fetch_bing_uhd(q)?;
            notes.push(format!("Bing 每日4K 已加载 {} 张国内直连壁纸", items.len()));
            Ok((items, more, notes))
        }
        "safebooru" => {
            let (items, more) = fetch_safebooru(q, 20)?;
            notes.push(format!("Safebooru 已加载 {} 张高清二次元壁纸", items.len()));
            Ok((items, more, notes))
        }
        _ => {
            let q1 = q.clone();
            let q2 = q.clone();
            let q3 = q.clone();
            let q4 = q.clone();
            let q5 = q.clone();
            let q6 = q.clone();
            let h1 = std::thread::spawn(move || fetch_motionbgs(&q1, 8));
            let h2 = std::thread::spawn(move || fetch_bing_uhd(&q2));
            let h3 = std::thread::spawn(move || fetch_wallhaven(&q3));
            let h4 = std::thread::spawn(move || fetch_wallpaperwaves(&q4, 6));
            let h5 = std::thread::spawn(move || fetch_loopwalls(&q5, 4));
            let h6 = std::thread::spawn(move || fetch_safebooru(&q6, 6));

            let r1 = h1.join().unwrap_or_else(|_| Err("MotionBGS 线程异常".into()));
            let r2 = h2.join().unwrap_or_else(|_| Err("Bing 线程异常".into()));
            let r3 = h3.join().unwrap_or_else(|_| Err("Wallhaven 线程异常".into()));
            let r4 = h4.join().unwrap_or_else(|_| Err("WallpaperWaves 线程异常".into()));
            let r5 = h5.join().unwrap_or_else(|_| Err("LoopWalls 线程异常".into()));
            let r6 = h6.join().unwrap_or_else(|_| Err("Safebooru 线程异常".into()));

            let mut buckets: Vec<Vec<OnlineWallpaperItem>> = Vec::new();
            let mut any_more = false;
            let mut err_msgs = Vec::new();

            for (label, res, cap) in [
                ("MotionBGS", r1, 8usize),
                ("Bing 4K", r2, 6usize),
                ("Wallhaven", r3, 8usize),
                ("WallpaperWaves", r4, 6usize),
                ("LoopWalls", r5, 4usize),
                ("Safebooru", r6, 6usize),
            ] {
                match res {
                    Ok((mut list, more)) => {
                        list.truncate(cap);
                        if !list.is_empty() {
                            notes.push(format!("{label} ({})", list.len()));
                            buckets.push(list);
                        }
                        any_more |= more;
                    }
                    Err(e) => {
                        err_msgs.push(format!("{label}: {e}"));
                    }
                }
            }

            let max_len = buckets.iter().map(|b| b.len()).max().unwrap_or(0);
            let mut merged = Vec::new();
            for i in 0..max_len {
                for b in &buckets {
                    if let Some(it) = b.get(i) {
                        merged.push(it.clone());
                    }
                }
            }
            if merged.is_empty() && !err_msgs.is_empty() {
                return Err(err_msgs.join("；"));
            }
            Ok((merged, any_more, notes))
        }
    }
}

#[cfg(windows)]
fn merge_source_buckets(
    slots: &[Option<(&'static str, Vec<OnlineWallpaperItem>, bool)>],
) -> (Vec<OnlineWallpaperItem>, bool, Vec<String>) {
    let mut buckets: Vec<&Vec<OnlineWallpaperItem>> = Vec::new();
    let mut notes = Vec::new();
    let mut any_more = false;
    for (label, list, more) in slots.iter().flatten() {
        if !list.is_empty() {
            notes.push(format!("{label} ({})", list.len()));
            buckets.push(list);
        }
        any_more |= *more;
    }
    let max_len = buckets.iter().map(|b| b.len()).max().unwrap_or(0);
    let mut merged = Vec::new();
    for i in 0..max_len {
        for b in &buckets {
            if let Some(it) = b.get(i) {
                merged.push(it.clone());
            }
        }
    }
    (merged, any_more, notes)
}

#[cfg(windows)]
fn run_streaming_all_query(q: &OnlineQuery, key: &str, seq: u64) {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    type SourceRes = (usize, &'static str, usize, Result<(Vec<OnlineWallpaperItem>, bool), String>);
    let (tx, rx) = mpsc::channel::<SourceRes>();
    let specs: [(usize, &'static str, usize); 6] = [
        (0, "MotionBGS", 8),
        (1, "Bing 4K", 6),
        (2, "Wallhaven", 8),
        (3, "WallpaperWaves", 6),
        (4, "LoopWalls", 4),
        (5, "Safebooru", 6),
    ];
    let sources = ["motionbgs", "bing", "wallhaven", "wallpaperwaves", "loopwalls", "safebooru"];
    let mut expected = 0;
    for (idx, label, cap) in specs {
        if !q.accepts_source(sources[idx]) {
            continue;
        }
        expected += 1;
        let tx_c = tx.clone();
        let qc = q.clone();
        let _ = std::thread::Builder::new()
            .name(format!("harbor-wp-src-{idx}"))
            .spawn(move || {
                let res = match idx {
                    0 => fetch_motionbgs(&qc, cap),
                    1 => fetch_bing_uhd(&qc),
                    2 => fetch_wallhaven(&qc),
                    3 => fetch_wallpaperwaves(&qc, cap as u32),
                    4 => fetch_loopwalls(&qc, cap as u32),
                    _ => fetch_safebooru(&qc, cap),
                };
                let _ = tx_c.send((idx, label, cap, res));
            });
    }
    drop(tx);

    let mut slots: [Option<(&'static str, Vec<OnlineWallpaperItem>, bool)>; 6] =
        Default::default();
    let mut err_msgs: Vec<String> = Vec::new();
    let mut received = 0usize;
    let started = Instant::now();
    let hard_deadline = Duration::from_secs(12);
    let soft_deadline = Duration::from_secs(8);

    while received < expected {
        let elapsed = started.elapsed();
        let has_any = slots
            .iter()
            .any(|s| s.as_ref().map(|(_, l, _)| !l.is_empty()).unwrap_or(false));
        let limit = if has_any { soft_deadline } else { hard_deadline };
        if elapsed >= limit {
            break;
        }
        let wait = (limit - elapsed).min(Duration::from_millis(600));
        match rx.recv_timeout(wait) {
            Ok((idx, label, cap, res)) => {
                received += 1;
                match res {
                    Ok((mut list, more)) => {
                        list.truncate(cap);
                        slots[idx] = Some((label, list, more));
                    }
                    Err(e) => {
                        err_msgs.push(format!("{label}: {e}"));
                    }
                }
                let (merged, any_more, notes) = merge_source_buckets(&slots);
                let still_loading = received < specs.len();
                let mut changed = false;
                if let Ok(mut st) = runtime_state().lock() {
                    if st.request_seq != seq {
                        return;
                    }
                    if !merged.is_empty() {
                        for it in &merged {
                            st.known_items.insert(it.id.clone(), it.clone());
                        }
                        st.items = merged;
                        st.has_more = any_more;
                        st.source_notes = notes;
                        st.error.clear();
                        st.loading = still_loading;
                        changed = true;
                    }
                }
                if changed {
                    crate::notify_studio_state_changed();
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let (merged, any_more, notes) = merge_source_buckets(&slots);
    if let Ok(mut st) = runtime_state().lock() {
        if st.request_seq != seq {
            return;
        }
        st.loading = false;
        if merged.is_empty() {
            st.items.clear();
            st.source_notes.clear();
            st.has_more = false;
            st.error = if slots.iter().any(Option::is_some) {
                "未找到匹配的壁纸，请更换关键词或筛选条件".to_string()
            } else if err_msgs.is_empty() {
                "所有在线壁纸源响应超时，请检查网络连接或系统代理后重试".to_string()
            } else {
                err_msgs.join("；")
            };
            harbor_app_preferences::runtime_log::warn(
                "wallpaper-online",
                format!("在线壁纸聚合拉取失败：{}", st.error),
            );
        } else {
            for it in &merged {
                st.known_items.insert(it.id.clone(), it.clone());
            }
            if st.cache.len() > 24 {
                st.cache.clear();
            }
            st.cache
                .insert(key.to_string(), (merged.clone(), any_more, notes.clone()));
            st.items = merged;
            st.has_more = any_more;
            st.source_notes = notes;
            st.error.clear();
        }
    }
    crate::notify_studio_state_changed();
}

pub fn current_snapshot() -> OnlineCatalogSnapshot {
    let storage_root = crate::wallpaper_storage::resolve_storage_dir();
    let dl = download_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let favs = favorites_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let Ok(st) = runtime_state().lock() else {
        return OnlineCatalogSnapshot {
            favorites: favs,
            download: dl,
            ..Default::default()
        };
    };
    let mut snapshot = OnlineCatalogSnapshot {
        query: st.query.clone(),
        loading: st.loading,
        initialized: st.initialized,
        error: st.error.clone(),
        source_notes: st.source_notes.clone(),
        items: st.items.clone(),
        favorites: favs,
        has_more: st.has_more,
        download: dl,
    };
    drop(st);
    if !snapshot.items.is_empty() || !snapshot.favorites.is_empty() {
        let files = LocalFiles::for_library(&storage_root);
        annotate_online_local_presence(&storage_root, &mut snapshot.favorites, &files);
        annotate_online_local_presence(&storage_root, &mut snapshot.items, &files);
    }
    snapshot
}

pub fn browse_online_wallpapers(
    source: &str,
    media_type: &str,
    query: &str,
    category: &str,
    resolution: &str,
    sort: &str,
    page: u32,
    force_refresh: bool,
) -> OnlineCatalogSnapshot {
    let q = OnlineQuery::normalized(source, query, category, resolution, sort, page).with_media_type(media_type);
    let key = q.cache_key();
    let seq = {
        let Ok(mut st) = runtime_state().lock() else {
            return current_snapshot();
        };
        st.request_seq = st.request_seq.wrapping_add(1);
        if !force_refresh {
            if let Some((cached_items, cached_more, cached_notes)) = st.cache.get(&key).cloned() {
                st.query = q;
                st.loading = false;
                st.initialized = true;
                st.error.clear();
                st.items = cached_items;
                st.has_more = cached_more;
                st.source_notes = cached_notes;
                drop(st);
                return current_snapshot();
            }
        }
        if st.query.cache_key() != key {
            st.items.clear();
            st.source_notes.clear();
        }
        st.query = q.clone();
        st.loading = true;
        st.initialized = true;
        st.error.clear();
        st.request_seq
    };

    #[cfg(windows)]
    {
        let key_clone = key.clone();
        let _ = std::thread::Builder::new()
            .name("harbor-online-wp-browse".into())
            .spawn(move || {
                if q.source == "all" {
                    run_streaming_all_query(&q, &key_clone, seq);
                    return;
                }
                let res = execute_online_query(&q);
                if let Ok(mut st) = runtime_state().lock() {
                    if st.request_seq != seq {
                        return;
                    }
                    st.loading = false;
                    match res {
                        Ok((items, more, notes)) => {
                            for it in &items {
                                st.known_items.insert(it.id.clone(), it.clone());
                            }
                            if st.cache.len() > 24 {
                                st.cache.clear();
                            }
                            st.cache
                                .insert(key_clone, (items.clone(), more, notes.clone()));
                            st.items = items;
                            st.has_more = more;
                            st.source_notes = notes;
                            st.error.clear();
                        }
                        Err(e) => {
                            harbor_app_preferences::runtime_log::warn(
                                "wallpaper-online",
                                format!("在线壁纸源拉取失败：{e}"),
                            );
                            st.error = e;
                        }
                    }
                }
                crate::notify_studio_state_changed();
            });
    }

    current_snapshot()
}

fn known_item(item_id: &str) -> Result<OnlineWallpaperItem, String> {
    let current = runtime_state().lock().ok().and_then(|state| {
        state.items.iter().find(|item| item.id == item_id)
            .or_else(|| state.known_items.get(item_id)).cloned()
    });
    current.or_else(|| favorites_state().lock().ok()?.iter().find(|item| item.id == item_id).cloned())
        .ok_or_else(|| format!("未找到该在线壁纸：{item_id}"))
}

fn is_safebooru_cover(url: &str) -> bool {
    let Some((directory, hash)) = url.strip_prefix("https://safebooru.org/thumbnails/")
        .and_then(|tail| tail.strip_suffix(".jpg"))
        .and_then(|tail| tail.split_once("/thumbnail_")) else { return false };
    !directory.is_empty() && directory.bytes().all(|byte| byte.is_ascii_digit())
        && hash.len() == 32 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(windows)]
pub(crate) fn load_online_cover(item_id: &str) -> Result<String, String> {
    let item = known_item(item_id)?;
    if item.source != "safebooru" || !is_safebooru_cover(&item.thumbnail_url) {
        return Err("此来源不支持备用封面".into());
    }
    let bytes = crate::wallpaper_storage::win_net::http_get_bytes_with_timeout(
        &item.thumbnail_url, Some("https://safebooru.org/"), 192 * 1024, 2400, 4000,
    )?;
    let mime = if bytes.starts_with(b"\xff\xd8\xff") {
        "jpeg"
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else {
        return Err("来源未返回有效的封面".into());
    };
    Ok(format!("data:image/{mime};base64,{}", crate::apps::base64_encode(&bytes)))
}

pub fn start_online_download(item_id: &str, auto_apply: bool, name: &str) -> Result<OnlineDownloadStatus, String> {
    let mut item = known_item(item_id)?;

    if item.source == "safebooru" {
        item.title = names::anime_title(&item.tags);
    }
    let storage_root = crate::wallpaper_storage::resolve_storage_dir();
    if let Some(existing) = find_existing_local_path(&storage_root, &item) {
        let existing_str = existing.to_string_lossy().to_string();
        crate::wallpaper_storage::remember_downloaded_wallpaper(&existing_str);
        let apply_error = crate::static_wallpaper::apply_download(&existing_str, auto_apply);
        crate::notify_studio_state_changed();
        return Ok(OnlineDownloadStatus {
            active: false,
            task_id: String::new(),
            item_id: item.id,
            title: item.title,
            source_label: item.source_label,
            status: "done".to_string(),
            received_bytes: item.size_bytes,
            total_bytes: item.size_bytes,
            speed_bytes_per_sec: 0,
            connections: 0,
            resumed: false,
            target_path: existing_str,
            error: apply_error.unwrap_or_default(),
        });
    }

    if let Some(existing_task) = crate::wallpaper_downloader::find_active_or_paused_by_item(&item.id)
    {
        if existing_task.status == "downloading" {
            return Err(format!("《{}》正在下载中，可在下载中心查看进度", existing_task.title));
        }
        if existing_task.status == "paused" {
            return resume_online_download(&existing_task.id);
        }
    }

    let task_id = crate::wallpaper_downloader::make_task_id("wp");
    let mut target = target_path_for_online_item(&storage_root, &item);
    let custom = !name.trim().is_empty();
    if custom {
        target = names::custom_path(&target, name)?;
        item.title = target.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    }
    crate::wallpaper_storage::prepare_target(&storage_root, &target)?;
    let initial_dest = target.to_string_lossy().to_string();
    let record = crate::wallpaper_downloader::DownloadTaskRecord {
        id: task_id.clone(),
        item_id: item.id.clone(),
        title: item.title.clone(),
        source: item.source.clone(),
        source_label: item.source_label.clone(),
        category: item.category.clone(),
        kind: item.kind.clone(),
        thumbnail_url: item.thumbnail_url.clone(),
        page_url: item.page_url.clone(),
        media_url: item.media_url.clone(),
        referer: item.page_url.clone(),
        target_path: initial_dest.clone(),
        status: "downloading".to_string(),
        received_bytes: 0,
        total_bytes: item.size_bytes,
        speed_bytes_per_sec: 0,
        connections: 0,
        resumed: false,
        auto_apply,
        stage: "正在准备壁纸下载".into(),
        error: String::new(),
        updated_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };
    spawn_download_task(record, (!custom).then_some(item))
}

pub fn resume_online_download(task_id: &str) -> Result<OnlineDownloadStatus, String> {
    let mut rec = crate::wallpaper_downloader::find_task_by_id(task_id)
        .ok_or_else(|| format!("未找到下载任务：{task_id}"))?;
    if rec.status == "downloading" {
        return Err(format!("《{}》已在下载中", rec.title));
    }
    if rec.status == "done" && Path::new(&rec.target_path).is_file() {
        crate::wallpaper_storage::remember_downloaded_wallpaper(&rec.target_path);
        return Ok(OnlineDownloadStatus {
            active: false,
            task_id: rec.id,
            item_id: rec.item_id,
            title: rec.title,
            source_label: rec.source_label,
            status: "done".into(),
            received_bytes: rec.total_bytes,
            total_bytes: rec.total_bytes,
            speed_bytes_per_sec: 0,
            connections: 0,
            resumed: false,
            target_path: rec.target_path,
            error: String::new(),
        });
    }
    rec.status = "downloading".to_string();
    rec.error.clear();
    rec.stage = "正在准备继续下载".into();
    rec.speed_bytes_per_sec = 0;
    rec.connections = 0;
    spawn_download_task(rec, None)
}

fn spawn_download_task(
    mut rec: crate::wallpaper_downloader::DownloadTaskRecord,
    mut maybe_item: Option<OnlineWallpaperItem>,
) -> Result<OnlineDownloadStatus, String> {
    let ctrl = crate::wallpaper_downloader::DownloadControl::for_task(&rec.id);
    crate::wallpaper_downloader::register_or_update_task(rec.clone(), Some(ctrl.clone()))?;
    {
        let mut st = download_state()
            .lock()
            .map_err(|_| "下载状态锁异常".to_string())?;
        *st = OnlineDownloadStatus {
            active: true,
            task_id: rec.id.clone(),
            item_id: rec.item_id.clone(),
            title: rec.title.clone(),
            source_label: rec.source_label.clone(),
            status: "downloading".to_string(),
            received_bytes: rec.received_bytes,
            total_bytes: rec.total_bytes,
            speed_bytes_per_sec: 0,
            connections: rec.connections,
            resumed: rec.resumed,
            target_path: rec.target_path.clone(),
            error: String::new(),
        };
    }
    crate::notify_studio_state_changed();

    #[cfg(windows)]
    {
        let storage_root = crate::wallpaper_storage::resolve_storage_dir();
        let task_id = rec.id.clone();
        std::thread::Builder::new()
            .name("harbor-online-wp-dl".into())
            .spawn(move || {
                if rec.source == "wallhaven" && maybe_item.is_some() {
                    if let Some(wid) = rec.item_id.strip_prefix("wh:") {
                        let detail_url = format!("https://wallhaven.cc/api/v1/w/{wid}");
                        if let Ok(raw) = crate::wallpaper_storage::win_net::http_get_text_with_timeout(
                            &detail_url,
                            Some("https://wallhaven.cc/"),
                            512 * 1024,
                            2400,
                            3500,
                        ) {
                            let res_hint = maybe_item
                                .as_ref()
                                .map(|i| i.resolution.as_str())
                                .unwrap_or("");
                            if let Some(pretty) =
                                build_wallhaven_semantic_title(&raw, res_hint, wid)
                            {
                                if let Some(ref mut it) = maybe_item {
                                    it.title = pretty.clone();
                                    let mut proposed = rec.clone();
                                    proposed.target_path = target_path_for_online_item(&storage_root, it).to_string_lossy().to_string();
                                    proposed.title = pretty.clone();
                                    if crate::wallpaper_downloader::register_or_update_task(proposed.clone(), None).is_ok() {
                                        rec = proposed;
                                    }
                                }
                                if let Ok(mut st) = download_state().lock() {
                                    if st.task_id == rec.id {
                                        st.title = rec.title.clone();
                                        st.target_path = rec.target_path.clone();
                                    }
                                }
                                crate::notify_studio_state_changed();
                            }
                        }
                    }
                }

                if rec.source == "loopwalls" && rec.media_url.trim().is_empty() {
                    if let Ok(html) = crate::wallpaper_storage::win_net::http_get_text_with_timeout(
                        &rec.page_url,
                        Some("https://loopwalls.com/"),
                        1024 * 1024,
                        4000,
                        6000,
                    ) {
                        if let Some(dl_url) = extract_loopwalls_download_url(&html) {
                            rec.media_url = dl_url;
                            let _ = crate::wallpaper_downloader::register_or_update_task(rec.clone(), None);
                        }
                    }
                }

                if rec.media_url.trim().is_empty() {
                    let msg = "未能解析出该壁纸的原文件公开下载直链".to_string();
                    crate::wallpaper_downloader::finish_task(
                        &rec.id,
                        "error",
                        None,
                        None,
                        None,
                        Some(msg.clone()),
                    );
                    if let Ok(mut st) = download_state().lock() {
                        if st.task_id == rec.id {
                            st.active = false;
                            st.status = "error".to_string();
                            harbor_app_preferences::runtime_log::error(
                                "wallpaper-online",
                                format!("在线壁纸下载失败（{}）：{msg}", rec.title),
                            );
                            st.error = msg;
                        }
                    }
                    crate::notify_studio_state_changed();
                    return;
                }

                let dest = PathBuf::from(&rec.target_path);
                let referer = if !rec.referer.trim().is_empty() {
                    Some(rec.referer.as_str())
                } else {
                    None
                };

                let mut last_notify = std::time::Instant::now();
                let res = crate::wallpaper_downloader::download_file_accelerated(
                    &rec.media_url,
                    referer,
                    &dest,
                    &ctrl,
                    |prog| {
                        crate::wallpaper_downloader::update_task_progress(&rec.id, &prog);
                        if let Ok(mut st) = download_state().lock() {
                            if st.task_id == rec.id {
                                st.received_bytes = prog.received_bytes;
                                if prog.total_bytes > 0 {
                                    st.total_bytes = prog.total_bytes;
                                }
                                st.speed_bytes_per_sec = prog.speed_bytes_per_sec;
                                st.connections = prog.connections;
                                st.resumed = prog.resumed;
                            }
                        }
                        if last_notify.elapsed() >= std::time::Duration::from_millis(400) {
                            last_notify = std::time::Instant::now();
                            crate::notify_studio_download_progress();
                        }
                    },
                );

                match res {
                    Ok(crate::wallpaper_downloader::DownloadOutcome::Completed(saved_path)) => {
                        let final_path = saved_path.to_string_lossy().to_string();
                        let final_size = std::fs::metadata(&saved_path).map(|m| m.len()).unwrap_or(0);
                        crate::wallpaper_storage::remember_downloaded_wallpaper(&final_path);
                        names::remember(&rec.item_id, &saved_path);
                        let apply_error = crate::static_wallpaper::apply_download(&final_path, rec.auto_apply);
                        crate::wallpaper_downloader::finish_task(
                            &rec.id,
                            "done",
                            Some(final_path.clone()),
                            Some(final_size),
                            Some(final_size),
                            apply_error.clone(),
                        );
                        if let Ok(mut st) = runtime_state().lock() {
                            if let Some(found) = st.items.iter_mut().find(|i| i.id == rec.item_id) {
                                found.title = rec.title.clone();
                                found.downloaded = true;
                                found.local_path = final_path.clone();
                            }
                            if let Some(found) = st.known_items.get_mut(&rec.item_id) {
                                found.title = rec.title.clone();
                                found.downloaded = true;
                                found.local_path = final_path.clone();
                            }
                        }
                        if let Ok(mut favs) = favorites_state().lock() {
                            if let Some(found) = favs.iter_mut().find(|i| i.id == rec.item_id) {
                                found.downloaded = true;
                                found.local_path = final_path.clone();
                            }
                        }
                        if let Ok(mut st) = download_state().lock() {
                            if st.task_id == rec.id {
                                st.active = false;
                                st.status = "done".to_string();
                                st.speed_bytes_per_sec = 0;
                                st.received_bytes = final_size;
                                if final_size > 0 {
                                    st.total_bytes = final_size;
                                }
                                st.target_path = final_path.clone();
                                st.error = apply_error.unwrap_or_default();
                            }
                        }
                    }
                    Ok(crate::wallpaper_downloader::DownloadOutcome::Paused {
                        received_bytes,
                        total_bytes,
                    }) => {
                        crate::wallpaper_downloader::finish_task(
                            &rec.id,
                            "paused",
                            None,
                            Some(received_bytes),
                            Some(total_bytes),
                            None,
                        );
                        if let Ok(mut st) = download_state().lock() {
                            if st.task_id == rec.id {
                                st.active = false;
                                st.status = "paused".to_string();
                                st.speed_bytes_per_sec = 0;
                                st.received_bytes = received_bytes;
                                if total_bytes > 0 {
                                    st.total_bytes = total_bytes;
                                }
                                st.error.clear();
                            }
                        }
                    }
                    Ok(crate::wallpaper_downloader::DownloadOutcome::Canceled) => {
                        crate::wallpaper_downloader::finish_task(
                            &rec.id,
                            "canceled",
                            None,
                            None,
                            None,
                            None,
                        );
                        if let Ok(mut st) = download_state().lock() {
                            if st.task_id == rec.id {
                                st.active = false;
                                st.status = "canceled".to_string();
                                st.speed_bytes_per_sec = 0;
                                st.error.clear();
                            }
                        }
                    }
                    Err(err) => {
                        crate::wallpaper_downloader::finish_task(
                            &rec.id,
                            "error",
                            None,
                            None,
                            None,
                            Some(err.clone()),
                        );
                        if let Ok(mut st) = download_state().lock() {
                            if st.task_id == rec.id {
                                st.active = false;
                                st.status = "error".to_string();
                                st.speed_bytes_per_sec = 0;
                                st.error = err;
                            }
                        }
                    }
                }
                crate::notify_studio_state_changed();
            })
            .map_err(|error| {
                let message = format!("启动在线壁纸下载线程失败：{error}");
                crate::wallpaper_downloader::finish_task(&task_id, "error", None, None, None, Some(message.clone()));
                if let Ok(mut state) = download_state().lock() {
                    if state.task_id == task_id {
                        state.active = false;
                        state.status = "error".into();
                        state.error = message.clone();
                    }
                }
                crate::notify_studio_state_changed();
                message
            })?;
    }

    Ok(download_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default())
}

pub fn pause_online_download(task_id: &str) -> Result<crate::wallpaper_downloader::DownloadCenterSnapshot, String> {
    if let Ok(mut st) = download_state().lock() {
        if st.task_id == task_id {
            st.active = false;
            st.status = "paused".to_string();
            st.speed_bytes_per_sec = 0;
        }
    }
    crate::wallpaper_downloader::pause_task(task_id)
}

pub fn cancel_online_download(task_id: &str) -> Result<crate::wallpaper_downloader::DownloadCenterSnapshot, String> {
    if let Ok(mut st) = download_state().lock() {
        if st.task_id == task_id {
            st.active = false;
            st.status = "canceled".to_string();
            st.speed_bytes_per_sec = 0;
        }
    }
    crate::wallpaper_downloader::cancel_task(task_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_html_entities_in_webpage_titles() {
        assert_eq!(
            decode_html_entities("Lucy &amp; David &#8211; Cyberpunk&#8217;s Night 4K"),
            "Lucy & David - Cyberpunk's Night 4K"
        );
    }

    #[test]
    fn parses_wallpaperwaves_and_preserves_webpage_title_for_filename() {
        let sample = r#"[
            {
                "id": 32891,
                "link": "https://wallpaperwaves.com/landscape/girl-on-bamboo-raft/",
                "title": { "rendered": "Girl on Bamboo Raft: Misty River Sunrise 4K &amp; Rain" },
                "categories": [269],
                "content": { "rendered": "<p>3840x2160 live wallpaper</p>" },
                "_embedded": {
                    "wp:featuredmedia": [
                        { "source_url": "https://wallpaperwaves.com/thumb.webp" }
                    ]
                }
            }
        ]"#;
        let items = parse_wallpaperwaves_posts(sample).expect("parse ww");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "ww:32891");
        assert_eq!(items[0].category, "自然风景");
        assert_eq!(
            items[0].media_url,
            "https://wallpaperwaves.com/ww2-download.php?post=32891"
        );
        let path = target_path_for_online_item(Path::new(r"F:\Wallpapers"), &items[0]);
        assert!(path
            .to_string_lossy()
            .ends_with(r"自然风景\Girl on Bamboo Raft_ Misty River Sunrise 4K & Rain.mp4"));
    }

    #[test]
    fn parses_loopwalls_inline_download_url() {
        let sample = r#"[
            {
                "id": 1860,
                "link": "https://loopwalls.com/choso-blood-awakening-live-wallpaper-4k/",
                "title": { "rendered": "Choso Blood Awakening Live Wallpaper 4K" },
                "categories": [9],
                "content": { "rendered": "<a href=\"https://loopwalls.com/download/1855/?tmstv=1797\">Download</a>" },
                "_embedded": {
                    "wp:featuredmedia": [
                        { "source_url": "https://loopwalls.com/thumb.webp" }
                    ]
                }
            }
        ]"#;
        let items = parse_loopwalls_posts(sample).expect("parse lw");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].category, "动漫二次元");
        assert_eq!(
            items[0].media_url,
            "https://loopwalls.com/download/1855/?tmstv=1797"
        );
    }

    #[test]
    fn builds_semantic_wallhaven_title_from_tags() {
        let detail = r#"{
            "data": {
                "id": "7jmkgy",
                "tags": [
                    { "name": "cyberpunk" },
                    { "name": "neon city" },
                    { "name": "rain" },
                    { "name": "night" }
                ]
            }
        }"#;
        let pretty = build_wallhaven_semantic_title(detail, "3840x2160", "7jmkgy")
            .expect("semantic title");
        assert_eq!(pretty, "赛博朋克 · 霓虹都市 · 雨景 [3840x2160] (7jmkgy)");
    }

    #[test]
    fn parses_motionbgs_bing_and_safebooru_sources() {
        let mb_html = r#"<div class=tmb><a title="Marin Kitagawa Dark Elegance live wallpaper" href=/marin-dark-elegance><figure><picture><source srcset=/i/c/546x308/media/10536/marin-dark-elegance.3840x2160.jpg type=image/jpeg></picture></figure></a></div>"#;
        let mb_items = parse_motionbgs_html(mb_html, "all");
        assert_eq!(mb_items.len(), 1);
        assert_eq!(mb_items[0].id, "mb:10536");
        assert_eq!(
            mb_items[0].preview_url,
            "https://motionbgs.com/media/10536/marin-dark-elegance.960x540.mp4"
        );
        assert_eq!(mb_items[0].media_url, "https://motionbgs.com/dl/4k/10536/");

        let bing_json = r#"{"images":[{"startdate":"20261222","urlbase":"/th?id=OHR.EdinburghHoliday_ZH-CN6209444620","title":"爱丁堡冬夜","copyright":"爱丁堡圣诞集市 (© Photographer)","copyrightlink":"https://www.bing.com/search?q=Edinburgh"}]}"#;
        let bing_items = parse_bing_uhd_json(bing_json).expect("bing parse");
        assert_eq!(bing_items.len(), 1);
        assert_eq!(bing_items[0].title, "爱丁堡冬夜");
        assert_eq!(bing_items[0].author, "© Photographer");
        assert!(bing_items[0].media_url.ends_with("_UHD.jpg"));

        let sb_json = r#"[{"id":7445646,"width":3840,"height":2160,"hash":"abc123","directory":3938,"image":"abc123.png","owner":"artist","sample":true,"tags":"cyberpunk neon_city highres"}]"#;
        let sb_items = parse_safebooru_json(sb_json, "all").expect("safebooru parse");
        assert_eq!(sb_items.len(), 1);
        assert_eq!(sb_items[0].resolution, "3840x2160");
        assert_eq!(sb_items[0].file_ext, "png");
        assert_eq!(sb_items[0].title, "赛博朋克 · 霓虹都市");
        assert!(target_path_for_online_item(Path::new("library"), &sb_items[0])
            .ends_with("赛博朋克 · 霓虹都市 #7445646.png"));
        assert!(sb_items[0].preview_url.contains("/samples/3938/sample_abc123.jpg"));
    }

    #[test]
    fn cover_retry_accepts_thumbnails_only() {
        let thumb = "https://safebooru.org/thumbnails/1234/thumbnail_0123456789abcdef0123456789abcdef.jpg";
        assert!(is_safebooru_cover(thumb));
        for invalid in [thumb.replace("/1234/", "/../"), thumb.replace("thumbnails", "images"),
            thumb.replace("safebooru.org/", "safebooru.org.example/"), format!("{thumb}?redirect=1")] {
            assert!(!is_safebooru_cover(&invalid));
        }
    }

    #[test]
    fn media_filters_have_distinct_pages_and_disjoint_sources() {
        let all = OnlineQuery::normalized("all", "", "all", "all", "latest", 2);
        let photos = all.clone().with_media_type("static");
        let videos = all.clone().with_media_type("live");
        assert_ne!(photos.cache_key(), videos.cache_key());
        assert_ne!(all.cache_key(), photos.cache_key());
        for source in ["bing", "safebooru", "wallhaven", "motionbgs", "loopwalls", "wallpaperwaves"] {
            assert_ne!(photos.accepts_source(source), videos.accepts_source(source));
        }
        assert!(photos.accepts_source("safebooru") && videos.accepts_source("motionbgs"));
        assert_eq!(OnlineQuery::normalized("bing", "", "all", "all", "latest", 1)
            .with_media_type("live").source, "all");
    }

    #[cfg(windows)]
    #[test]
    #[ignore]
    fn live_online_sources_smoke() {
        let q = OnlineQuery::normalized("all", "", "all", "2k", "popular", 1);
        let (items, _more, notes) = execute_online_query(&q).expect("live online aggregate");
        println!("notes = {notes:?}, count = {}", items.len());
        assert!(!items.is_empty(), "expected live online wallpapers");
        let has_ww = items.iter().any(|i| i.source == "wallpaperwaves");
        let has_lw = items.iter().any(|i| i.source == "loopwalls");
        let has_wh = items.iter().any(|i| i.source == "wallhaven");
        println!("sources: ww={has_ww}, lw={has_lw}, wh={has_wh}");
        for it in items.iter().take(6) {
            println!("  [{}] {} | {} | {}", it.source, it.title, it.category, it.resolution);
        }
        assert!(has_ww || has_lw || has_wh);

        // Verify Wallhaven semantic naming from live detail endpoint
        if let Some(wh) = items.iter().find(|i| i.source == "wallhaven") {
            let wid = wh.id.strip_prefix("wh:").unwrap();
            let detail_url = format!("https://wallhaven.cc/api/v1/w/{wid}");
            if let Ok(raw) = crate::wallpaper_storage::win_net::http_get_text_with_headers(
                &detail_url,
                Some("https://wallhaven.cc/"),
                512 * 1024,
            ) {
                let pretty = build_wallhaven_semantic_title(&raw, &wh.resolution, wid);
                println!("wallhaven semantic title for {wid}: {pretty:?}");
            }
        }
    }

    #[test]
    fn local_presence_ignores_part_and_resume_files() {
        let base = std::env::temp_dir().join(format!(
            "harbor-online-part-test-{}",
            std::process::id()
        ));
        let cat = base.join("动漫二次元");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&cat).unwrap();
        let part_file = cat.join("Memero (3qggv6).jpg.part");
        let resume_file = cat.join("Memero (3qggv6).jpg.resume.json");
        std::fs::write(&part_file, b"partial-bytes").unwrap();
        std::fs::write(&resume_file, b"{}").unwrap();

        let item = OnlineWallpaperItem {
            id: "wh:3qggv6".to_string(),
            source: "wallhaven".to_string(),
            title: "Memero (3qggv6)".to_string(),
            category: "动漫二次元".to_string(),
            kind: "image".to_string(),
            file_ext: "jpg".to_string(),
            ..Default::default()
        };
        assert!(
            find_existing_local_path(&base, &item).is_none(),
            ".part and .resume.json must never match as downloaded wallpaper"
        );

        let real_file = cat.join("Memero (3qggv6).jpg");
        std::fs::write(&real_file, b"valid-jpeg-payload").unwrap();
        let matched = find_existing_local_path(&base, &item);
        assert_eq!(matched.as_deref(), Some(real_file.as_path()));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn download_progress_delta_shrinks_60_task_payload() {
        use crate::wallpaper_downloader::{DownloadCenterSnapshot, DownloadTaskRecord};
        let make_snapshot = |received: u64, speed: u64, first_status: &str| {
            let tasks: Vec<DownloadTaskRecord> = (0..60)
                .map(|i| DownloadTaskRecord {
                    id: format!("task-{i}"),
                    item_id: format!("wh:item-{i}"),
                    title: format!("Wallpaper Number {i} Ultra HD 4K Landscape"),
                    source: "wallhaven".into(),
                    source_label: "Wallhaven".into(),
                    category: "自然风景".into(),
                    kind: "image".into(),
                    thumbnail_url: format!("https://example.invalid/thumb-{i}.jpg"),
                    page_url: format!("https://example.invalid/page-{i}"),
                    media_url: format!("https://example.invalid/media-{i}.jpg"),
                    referer: "https://wallhaven.cc/".into(),
                    target_path: format!("D:\\Wallpapers\\自然风景\\wallpaper-{i}.jpg"),
                    status: if i == 0 { first_status.into() } else { "done".into() },
                    received_bytes: if i == 0 { received } else { 4_000_000 },
                    total_bytes: 4_000_000,
                    speed_bytes_per_sec: if i == 0 { speed } else { 0 },
                    connections: if i == 0 { 4 } else { 0 },
                    updated_at: 1_700_000_000 + i as u64,
                    ..Default::default()
                })
                .collect();
            DownloadCenterSnapshot {
                tasks,
                active_count: usize::from(first_status == "downloading"),
                paused_count: usize::from(first_status == "paused"),
                done_count: if first_status == "done" { 60 } else { 59 },
            }
        };

        let mut tracker = ProgressTracker::default();
        let online = OnlineDownloadStatus {
            active: true,
            task_id: "task-0".into(),
            status: "downloading".into(),
            ..Default::default()
        };

        let full = tracker.build_payload(&make_snapshot(100_000, 50_000, "downloading"), &online);
        let full_bytes = serde_json::to_vec(&full).unwrap().len();
        assert!(full.get("downloadCenter").is_some());
        assert!(full_bytes > 25 * 1024, "expected 60-task full payload > 25 KiB, got {full_bytes}");
        let seq1 = full["seq"].as_u64().unwrap();
        let struct_seq1 = full["structureSeq"].as_u64().unwrap();

        let delta = tracker.build_payload(&make_snapshot(200_000, 80_000, "downloading"), &online);
        let delta_bytes = serde_json::to_vec(&delta).unwrap().len();
        assert!(delta.get("downloadCenter").is_none());
        assert!(delta.get("onlineDownload").is_none());
        assert_eq!(delta["baseSeq"], seq1);
        assert_eq!(delta["structureSeq"], struct_seq1);
        assert_eq!(delta["delta"].as_array().unwrap().len(), 1);
        assert_eq!(delta["delta"][0]["id"], "task-0");
        assert_eq!(delta["delta"][0]["receivedBytes"], 200_000);
        assert!(delta_bytes < 512, "expected 1-task delta < 512 B, got {delta_bytes}");

        let status_change = tracker.build_payload(&make_snapshot(200_000, 0, "paused"), &online);
        assert!(status_change.get("downloadCenter").is_some());
        assert!(status_change["structureSeq"].as_u64().unwrap() > struct_seq1);

        tracker.reset_baseline();
        let after_reset = tracker.build_payload(&make_snapshot(200_000, 0, "paused"), &online);
        assert!(after_reset.get("downloadCenter").is_some());
    }
}
