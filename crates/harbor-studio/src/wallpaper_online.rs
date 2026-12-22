use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OnlineQuery {
    pub source: String,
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
        let cat = match category.trim() {
            "动漫二次元" | "游戏" | "科幻赛博朋克" | "自然风景" | "汽车" | "科技抽象"
            | "其他" => category.trim(),
            _ => "all",
        };
        Self {
            source: src.to_string(),
            query: query.trim().chars().take(80).collect(),
            category: cat.to_string(),
            resolution: res.to_string(),
            sort: srt.to_string(),
            page: page.max(1).min(50),
        }
    }

    fn cache_key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}",
            self.source, self.query, self.category, self.resolution, self.sort, self.page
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
    pub media_url: String,
    pub page_url: String,
    pub file_ext: String,
    pub downloaded: bool,
    pub local_path: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineDownloadStatus {
    pub active: bool,
    pub item_id: String,
    pub title: String,
    pub source_label: String,
    pub status: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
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
    let stem = clean_title_for_filename(&item.title, &fallback);
    storage_root.join(cat).join(format!("{stem}.{ext}"))
}

fn find_existing_local_path(storage_root: &Path, item: &OnlineWallpaperItem) -> Option<PathBuf> {
    let primary = target_path_for_online_item(storage_root, item);
    if primary.is_file() {
        return Some(primary);
    }
    if item.source == "wallhaven" {
        if let Some(raw_id) = item.id.strip_prefix("wh:") {
            let needle_a = format!("wallhaven-{raw_id}");
            let needle_b = format!("#{raw_id}");
            let needle_c = format!("({raw_id})");
            if let Ok(entries) = std::fs::read_dir(storage_root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        if let Ok(sub) = std::fs::read_dir(&p) {
                            for fe in sub.flatten() {
                                let fp = fe.path();
                                if fp.is_file() {
                                    let name = fp
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("")
                                        .to_ascii_lowercase();
                                    if name.contains(&needle_a)
                                        || name.contains(&needle_b)
                                        || name.contains(&needle_c)
                                    {
                                        return Some(fp);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn annotate_online_local_presence(storage_root: &Path, items: &mut [OnlineWallpaperItem]) {
    for item in items.iter_mut() {
        if let Some(found) = find_existing_local_path(storage_root, item) {
            item.downloaded = true;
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
            thumbnail_url,
            media_url,
            page_url,
            file_ext: "mp4".to_string(),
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
            thumbnail_url,
            media_url,
            page_url,
            file_ext: "mp4".to_string(),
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
            thumbnail_url,
            media_url,
            page_url,
            file_ext: file_ext.to_string(),
            downloaded: false,
            local_path: String::new(),
        });
    }
    Ok((out, current_page < last_page))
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
                if picked.len() >= 3 {
                    break;
                }
            }
        }
    }
    if picked.is_empty() {
        return None;
    }
    let joined = picked.join(" - ");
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
        url.push_str(&url_encode_component(&q.query));
    }
    if let Some(cat_ids) = wallpaperwaves_cat_filter(&q.category) {
        url.push_str("&categories=");
        url.push_str(cat_ids);
    }
    let raw = crate::wallpaper_storage::win_net::http_get_text_with_headers(
        &url,
        Some("https://wallpaperwaves.com/"),
        4 * 1024 * 1024,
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
        url.push_str(&url_encode_component(&q.query));
    }
    if q.category == "动漫二次元" {
        url.push_str("&categories=9");
    } else if q.category == "汽车" {
        url.push_str("&categories=7");
    }
    let raw = crate::wallpaper_storage::win_net::http_get_text_with_headers(
        &url,
        Some("https://loopwalls.com/"),
        4 * 1024 * 1024,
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
        (false, true) => q.query.trim().to_string(),
        (true, false) => cat_kw.to_string(),
        (false, false) => format!("{} {}", q.query.trim(), cat_kw),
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
    let raw = crate::wallpaper_storage::win_net::http_get_text_with_headers(
        &url,
        Some("https://wallhaven.cc/"),
        4 * 1024 * 1024,
    )?;
    parse_wallhaven_search(&raw, &q.category, &q.query)
}

#[cfg(windows)]
fn execute_online_query(q: &OnlineQuery) -> Result<(Vec<OnlineWallpaperItem>, bool, Vec<String>), String> {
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
        _ => {
            let q1 = q.clone();
            let q2 = q.clone();
            let q3 = q.clone();
            let h1 = std::thread::spawn(move || fetch_wallpaperwaves(&q1, 8));
            let h2 = std::thread::spawn(move || fetch_loopwalls(&q2, 6));
            let h3 = std::thread::spawn(move || fetch_wallhaven(&q3));

            let r1 = h1.join().unwrap_or_else(|_| Err("WallpaperWaves 线程异常".into()));
            let r2 = h2.join().unwrap_or_else(|_| Err("LoopWalls 线程异常".into()));
            let r3 = h3.join().unwrap_or_else(|_| Err("Wallhaven 线程异常".into()));

            let mut v1 = Vec::new();
            let mut v2 = Vec::new();
            let mut v3 = Vec::new();
            let mut any_more = false;
            let mut err_msgs = Vec::new();

            match r1 {
                Ok((list, more)) => {
                    notes.push(format!("WallpaperWaves ({} 个动态)", list.len()));
                    v1 = list;
                    any_more |= more;
                }
                Err(e) => {
                    notes.push("WallpaperWaves 暂不可达".to_string());
                    err_msgs.push(format!("WallpaperWaves: {e}"));
                }
            }
            match r2 {
                Ok((list, more)) => {
                    notes.push(format!("LoopWalls ({} 个4K动态)", list.len()));
                    v2 = list;
                    any_more |= more;
                }
                Err(e) => {
                    notes.push("LoopWalls 暂不可达".to_string());
                    err_msgs.push(format!("LoopWalls: {e}"));
                }
            }
            match r3 {
                Ok((mut list, more)) => {
                    list.truncate(10);
                    notes.push(format!("Wallhaven ({} 张高清静态)", list.len()));
                    v3 = list;
                    any_more |= more;
                }
                Err(e) => {
                    notes.push("Wallhaven 暂不可达".to_string());
                    err_msgs.push(format!("Wallhaven: {e}"));
                }
            }

            let mut merged = Vec::with_capacity(v1.len() + v2.len() + v3.len());
            let max_len = v1.len().max(v2.len()).max(v3.len());
            for i in 0..max_len {
                if let Some(it) = v1.get(i) {
                    merged.push(it.clone());
                }
                if let Some(it) = v2.get(i) {
                    merged.push(it.clone());
                }
                if let Some(it) = v3.get(i) {
                    merged.push(it.clone());
                }
            }
            if merged.is_empty() && !err_msgs.is_empty() {
                return Err(err_msgs.join("；"));
            }
            Ok((merged, any_more, notes))
        }
    }
}

pub fn current_snapshot() -> OnlineCatalogSnapshot {
    let storage_root = crate::wallpaper_storage::resolve_storage_dir();
    let dl = download_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let Ok(st) = runtime_state().lock() else {
        return OnlineCatalogSnapshot {
            download: dl,
            ..Default::default()
        };
    };
    let mut items = st.items.clone();
    annotate_online_local_presence(&storage_root, &mut items);
    OnlineCatalogSnapshot {
        query: st.query.clone(),
        loading: st.loading,
        initialized: st.initialized,
        error: st.error.clone(),
        source_notes: st.source_notes.clone(),
        items,
        has_more: st.has_more,
        download: dl,
    }
}

pub fn browse_online_wallpapers(
    source: &str,
    query: &str,
    category: &str,
    resolution: &str,
    sort: &str,
    page: u32,
    force_refresh: bool,
) -> OnlineCatalogSnapshot {
    let q = OnlineQuery::normalized(source, query, category, resolution, sort, page);
    let key = q.cache_key();
    let seq = {
        let Ok(mut st) = runtime_state().lock() else {
            return current_snapshot();
        };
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
        st.request_seq = st.request_seq.wrapping_add(1);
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
                            st.error = e;
                        }
                    }
                }
                crate::notify_studio_state_changed();
            });
    }

    current_snapshot()
}

pub fn start_online_download(item_id: &str, auto_apply: bool) -> Result<OnlineDownloadStatus, String> {
    let mut item = {
        let st = runtime_state()
            .lock()
            .map_err(|_| "在线壁纸状态锁异常".to_string())?;
        st.items
            .iter()
            .find(|i| i.id == item_id)
            .cloned()
            .or_else(|| st.known_items.get(item_id).cloned())
            .ok_or_else(|| format!("未找到该在线壁纸：{item_id}"))?
    };

    let storage_root = crate::wallpaper_storage::resolve_storage_dir();
    if let Some(existing) = find_existing_local_path(&storage_root, &item) {
        let existing_str = existing.to_string_lossy().to_string();
        if auto_apply {
            if crate::live_wallpaper::is_live_wallpaper_path(&existing_str) {
                let _ = crate::live_wallpaper::start_live_wallpaper(&existing_str, true);
            } else {
                let _ = crate::live_wallpaper::stop_live_wallpaper();
                let _ = crate::desktop_tools::apply_wallpaper_file(&existing_str);
            }
        }
        return Ok(OnlineDownloadStatus {
            active: false,
            item_id: item.id,
            title: item.title,
            source_label: item.source_label,
            status: "done".to_string(),
            received_bytes: item.size_bytes,
            total_bytes: item.size_bytes,
            target_path: existing_str,
            error: String::new(),
        });
    }

    {
        let mut st = download_state()
            .lock()
            .map_err(|_| "下载状态锁异常".to_string())?;
        if st.active {
            return Err(format!("正在下载《{}》，请等待当前任务完成", st.title));
        }
        *st = OnlineDownloadStatus {
            active: true,
            item_id: item.id.clone(),
            title: item.title.clone(),
            source_label: item.source_label.clone(),
            status: "downloading".to_string(),
            received_bytes: 0,
            total_bytes: item.size_bytes,
            target_path: target_path_for_online_item(&storage_root, &item)
                .to_string_lossy()
                .to_string(),
            error: String::new(),
        };
    }
    crate::notify_studio_state_changed();

    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("harbor-online-wp-dl".into())
            .spawn(move || {
                if item.source == "wallhaven" {
                    if let Some(wid) = item.id.strip_prefix("wh:") {
                        let detail_url = format!("https://wallhaven.cc/api/v1/w/{wid}");
                        if let Ok(raw) = crate::wallpaper_storage::win_net::http_get_text_with_headers(
                            &detail_url,
                            Some("https://wallhaven.cc/"),
                            512 * 1024,
                        ) {
                            if let Some(pretty) =
                                build_wallhaven_semantic_title(&raw, &item.resolution, wid)
                            {
                                item.title = pretty.clone();
                                if let Ok(mut st) = download_state().lock() {
                                    st.title = pretty;
                                }
                                crate::notify_studio_state_changed();
                            }
                        }
                    }
                }

                if item.source == "loopwalls" && item.media_url.trim().is_empty() {
                    if let Ok(html) = crate::wallpaper_storage::win_net::http_get_text_with_headers(
                        &item.page_url,
                        Some("https://loopwalls.com/"),
                        1024 * 1024,
                    ) {
                        if let Some(dl_url) = extract_loopwalls_download_url(&html) {
                            item.media_url = dl_url;
                        }
                    }
                }

                if item.media_url.trim().is_empty() {
                    if let Ok(mut st) = download_state().lock() {
                        st.active = false;
                        st.status = "error".to_string();
                        st.error = "未能解析出该壁纸的原文件公开下载直链".to_string();
                    }
                    crate::notify_studio_state_changed();
                    return;
                }

                let dest = target_path_for_online_item(&storage_root, &item);
                let referer = if !item.page_url.is_empty() {
                    Some(item.page_url.as_str())
                } else {
                    None
                };

                let mut last_notify = std::time::Instant::now();
                let res = crate::wallpaper_storage::win_net::http_download_to_file_ex(
                    &item.media_url,
                    referer,
                    &dest,
                    |rec, tot| {
                        if let Ok(mut st) = download_state().lock() {
                            st.received_bytes = rec;
                            if tot > 0 {
                                st.total_bytes = tot;
                            }
                        }
                        if last_notify.elapsed() >= std::time::Duration::from_millis(400) {
                            last_notify = std::time::Instant::now();
                            crate::notify_studio_state_changed();
                        }
                    },
                );

                match res {
                    Ok(saved_path) => {
                        let final_path = saved_path.to_string_lossy().to_string();
                        if let Ok(mut st) = runtime_state().lock() {
                            if let Some(found) = st.items.iter_mut().find(|i| i.id == item.id) {
                                found.title = item.title.clone();
                                found.downloaded = true;
                                found.local_path = final_path.clone();
                            }
                            if let Some(found) = st.known_items.get_mut(&item.id) {
                                found.title = item.title.clone();
                                found.downloaded = true;
                                found.local_path = final_path.clone();
                            }
                        }
                        if let Ok(mut st) = download_state().lock() {
                            st.active = false;
                            st.status = "done".to_string();
                            st.target_path = final_path.clone();
                            st.error.clear();
                        }
                        if auto_apply {
                            if crate::live_wallpaper::is_live_wallpaper_path(&final_path) {
                                let _ = crate::live_wallpaper::start_live_wallpaper(&final_path, true);
                            } else {
                                let _ = crate::live_wallpaper::stop_live_wallpaper();
                                let _ = crate::desktop_tools::apply_wallpaper_file(&final_path);
                            }
                        }
                    }
                    Err(err) => {
                        if let Ok(mut st) = download_state().lock() {
                            st.active = false;
                            st.status = "error".to_string();
                            st.error = err;
                        }
                    }
                }
                crate::notify_studio_state_changed();
            })
            .map_err(|e| format!("启动在线壁纸下载线程失败：{e}"))?;
    }

    Ok(download_state()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default())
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
        assert_eq!(pretty, "cyberpunk - neon city - rain [3840x2160] (7jmkgy)");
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
}
