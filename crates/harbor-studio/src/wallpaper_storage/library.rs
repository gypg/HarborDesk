use super::{
    bump_wallpaper_library_revision, collect_scan_roots, is_supported_wallpaper_ext,
    normalize_wallpaper_path_str, scan_status_state, wallpaper_library_revision,
    WallpaperLibraryScanStatus, HOME_CAROUSEL_DEFAULT_COUNT, HOME_CAROUSEL_MAX_COUNT,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{hash_map::DefaultHasher, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PAGE_SIZE: usize = 96;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    name: String,
    path: String,
    kind: &'static str,
    ext: String,
    category: String,
    size_bytes: u64,
    modified: String,
}

impl Entry {
    fn read(path: &Path, category: &str) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if !is_supported_wallpaper_ext(ext) {
            return None;
        }
        let metadata = path.metadata().ok()?;
        if !metadata.is_file() || metadata.len() == 0 {
            return None;
        }
        let modified = metadata
            .modified()
            .unwrap_or(UNIX_EPOCH)
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let normalized = normalize_wallpaper_path_str(path);
        Some(Self {
            name: path.file_name()?.to_str()?.to_owned(),
            kind: crate::live_wallpaper::media_kind_for_path(&normalized),
            path: normalized,
            ext: ext.to_ascii_uppercase(),
            category: category.to_owned(),
            size_bytes: metadata.len(),
            modified: format!("{modified:032x}"),
        })
    }
}

#[derive(Default)]
struct Builder {
    seen: HashSet<String>,
    files: Vec<Entry>,
    parts: usize,
}

impl Builder {
    fn push(&mut self, file: Entry) {
        if self.seen.insert(file.path.to_ascii_lowercase()) {
            self.files.push(file);
        }
    }

    fn walk(&mut self, dir: &Path, category: &str, depth: u8) {
        if !super::folders::can_walk(dir) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(metadata) = super::folders::plain_metadata(&path) else { continue };
            if metadata.is_dir() {
                if depth < 4 {
                    let next = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(category);
                    self.walk(&path, next, depth + 1);
                }
            } else if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("part"))
            {
                if self
                    .seen
                    .insert(normalize_wallpaper_path_str(&path).to_ascii_lowercase())
                {
                    self.parts += 1;
                }
            } else if let Some(file) = Entry::read(&path, category) {
                self.push(file);
            }
        }
    }

    fn imports(&mut self, store: &Path, cleanup: bool) -> usize {
        let Ok(raw) = std::fs::read_to_string(store) else {
            return 0;
        };
        let Ok(items) = serde_json::from_str::<Vec<String>>(&raw) else {
            return 0;
        };
        let mut unique = HashSet::new();
        let mut valid = Vec::new();
        for item in &items {
            if let Some(file) = Entry::read(Path::new(item), "本地导入") {
                if unique.insert(file.path.to_ascii_lowercase()) {
                    valid.push(file.path.clone());
                    self.push(file);
                }
            }
        }
        if cleanup && valid.len() < items.len() {
            let _writer = super::IMPORT_WRITER
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if !std::fs::read_to_string(store).is_ok_and(|current| current == raw) {
                return 0;
            }
            if let Ok(text) = serde_json::to_string_pretty(&valid) {
                if std::fs::write(store, text).is_ok() {
                    return items.len() - valid.len();
                }
            }
        }
        0
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Query {
    filter: String,
    category: String,
    search: String,
    selected: Vec<String>,
    carousel_only: bool,
    home_seed: Option<u32>,
    page: usize,
    recheck: bool,
}

pub(super) struct Index {
    pub(super) status: WallpaperLibraryScanStatus,
    files: Vec<Entry>,
    online: Arc<HashMap<String, PathBuf>>,
    categories: Vec<String>,
    revision: u64,
    created: Instant,
}

impl Index {
    pub(super) fn scan(
        primary: &Path,
        roots: &[PathBuf],
        store: Option<&Path>,
        cleanup: bool,
    ) -> Self {
        let revision = wallpaper_library_revision();
        let mut builder = Builder::default();
        for root in roots {
            let start = builder.files.len();
            let category = if root == primary {
                "其他"
            } else {
                "本地壁纸"
            };
            builder.walk(root, category, 0);
            builder.files[start..].sort_unstable_by(|left, right| {
                right
                    .modified
                    .cmp(&left.modified)
                    .then_with(|| left.path.cmp(&right.path))
            });
        }
        let removed = store.map_or(0, |path| builder.imports(path, cleanup));
        let mut categories = Vec::new();
        let mut seen = HashSet::new();
        let mut live_count = 0;
        for entry in &builder.files {
            if seen.insert(&entry.category) {
                categories.push(entry.category.clone());
            }
            live_count += usize::from(entry.kind != "image");
        }
        let mut online = HashMap::new();
        for entry in &builder.files {
            let path = Path::new(&entry.path);
            if path.starts_with(primary) {
                if let Some(id) = legacy_id(path) {
                    online.entry(id).or_insert_with(|| path.to_path_buf());
                }
            }
        }
        let status = WallpaperLibraryScanStatus {
            scanned_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            storage_dir: primary.display().to_string(),
            scanned_roots: roots
                .iter()
                .map(|root| root.display().to_string())
                .collect(),
            total_count: builder.files.len(),
            live_count,
            static_count: builder.files.len() - live_count,
            removed_stale_imported: removed,
            stale_part_files: builder.parts,
        };
        Self {
            status,
            files: builder.files,
            online: Arc::new(online),
            categories,
            revision,
            created: Instant::now(),
        }
    }

    fn page(&self, id: Value, query: Query) -> Value {
        let search = query.search.trim().to_lowercase();
        let selected: HashSet<_> = query
            .selected
            .iter()
            .take(HOME_CAROUSEL_MAX_COUNT)
            .map(|path| path.to_ascii_lowercase())
            .collect();
        let pinned = |file: &Entry| selected.contains(&file.path.to_ascii_lowercase());
        let mut matches: Vec<_> = self
            .files
            .iter()
            .filter(|file| {
                (query.filter != "static" || file.kind == "image")
                    && (query.filter != "live" || file.kind != "image")
                    && (query.category.is_empty()
                        || query.category == "all"
                        || query.category == file.category)
                    && (!query.carousel_only || pinned(file))
                    && (search.is_empty()
                        || file.name.to_lowercase().contains(&search)
                        || file.category.to_lowercase().contains(&search))
            })
            .collect();
        let total = matches.len();
        let page = query.page.min(total.saturating_sub(1) / PAGE_SIZE);
        if let Some(seed) = query.home_seed {
            let pinned_count = matches.iter().filter(|file| pinned(file)).count();
            let target = HOME_CAROUSEL_DEFAULT_COUNT.max(pinned_count).min(total);
            let rank = |file: &&Entry| {
                let mut order = DefaultHasher::new();
                seed.hash(&mut order);
                file.path.hash(&mut order);
                (!pinned(file), order.finish())
            };
            if target < total {
                matches.select_nth_unstable_by_key(target, rank);
                matches.truncate(target);
            }
            matches.sort_unstable_by_key(rank);
        } else {
            matches = matches
                .into_iter()
                .skip(page * PAGE_SIZE)
                .take(PAGE_SIZE)
                .collect();
        }
        json!({
            "type": "result", "replyTo": id, "ok": true,
            "revision": self.revision, "scan": self.status, "categories": self.categories,
            "files": matches, "total": total, "page": page, "pageSize": PAGE_SIZE,
        })
    }
}

static CACHE: Mutex<Option<Arc<Index>>> = Mutex::new(None);

fn legacy_id(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?.to_ascii_lowercase();
    if let Some((_, number)) = stem.rsplit_once('#') {
        if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) {
            return Some(format!("sb:{number}"));
        }
    }
    let code = stem.strip_prefix("wallhaven-")
        .or_else(|| stem.strip_suffix(')')?.rsplit_once('(').map(|pair| pair.1))
        .or_else(|| stem.rsplit_once('#').map(|pair| pair.1))?;
    (code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .then(|| format!("wh:{code}"))
}

pub(crate) fn cached_names(root: &Path) -> Arc<HashMap<String, PathBuf>> {
    CACHE.try_lock().ok().and_then(|cache| cache.as_ref()
        .filter(|current| current.status.storage_dir == root.to_string_lossy())
        .map(|current| current.online.clone())).unwrap_or_default()
}

fn index(force: bool, recheck: bool) -> Arc<Index> {
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let (primary, roots) = collect_scan_roots();
    if force {
        bump_wallpaper_library_revision();
    } else if let Some(current) = cache.as_ref() {
        if current.revision == wallpaper_library_revision()
            && (!recheck || current.created.elapsed() < Duration::from_secs(8))
            && current.status.storage_dir == primary.to_string_lossy()
            && roots.iter().map(|root| root.to_string_lossy()).eq(current
                .status
                .scanned_roots
                .iter()
                .map(String::as_str))
        {
            return current.clone();
        }
    }
    let store = super::resolve_data_root_from_env()
        .map(|root| root.join("Wallpaper/imported_wallpapers.json"));
    let next = Arc::new(Index::scan(&primary, &roots, store.as_deref(), force));
    if let Ok(mut status) = scan_status_state().lock() {
        if next.revision == wallpaper_library_revision() {
            *status = next.status.clone();
        }
    }
    *cache = Some(next.clone());
    next
}

pub fn scan_wallpaper_library_now() -> WallpaperLibraryScanStatus {
    let current = index(true, true);
    let _ = super::load_home_carousel_paths();
    crate::notify_studio_state_changed();
    current.status.clone()
}

pub(crate) fn wallpaper_page(id: Value, payload: Value) -> Value {
    match serde_json::from_value::<Query>(payload) {
        Ok(query) => index(false, query.recheck).page(id, query),
        Err(error) => json!({"type":"result","replyTo":id,"ok":false,"error":error.to_string()}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_filters_full_library_before_paging_and_pins_before_sampling() {
        let files = (0..500)
            .map(|number| Entry {
                name: format!("wall-{number:04}.png"),
                path: format!("gallery/{number}"),
                kind: if number == 499 { "gif" } else { "image" },
                ext: "PNG".into(),
                category: "风景".into(),
                size_bytes: 1,
                modified: String::new(),
            })
            .collect();
        let index = Index {
            online: Default::default(),
            files,
            status: Default::default(),
            categories: vec![],
            revision: 3,
            created: Instant::now(),
        };
        let query = |payload| index.page(Value::Null, serde_json::from_value(payload).unwrap());
        let last = query(json!({"page": 99}));
        assert_eq!(last["total"], 500);
        assert_eq!(last["files"].as_array().unwrap().len(), 500 % PAGE_SIZE);
        let found = query(json!({"search": "WALL-0499", "filter":"live", "category":"风景"}));
        assert_eq!(found["total"], 1);
        assert_eq!(found["files"][0]["path"], "gallery/499");
        assert_eq!(
            query(json!({"filter":"static","search":"风景"}))["total"],
            499
        );
        let pinned = json!({"homeSeed": 1, "selected": ["GALLERY/499"]});
        let home = query(pinned.clone());
        assert_eq!(home, query(pinned));
        assert_eq!(
            home["files"].as_array().unwrap().len(),
            HOME_CAROUSEL_DEFAULT_COUNT
        );
        assert_eq!(home["files"][0]["path"], "gallery/499");
        assert_ne!(
            home["files"],
            query(json!({"homeSeed": 2, "selected": ["gallery/499"]}))["files"]
        );
        assert_eq!(
            query(json!({"carouselOnly":true,"selected":["gallery/401"]}))["total"],
            1
        );
    }

    #[test]
    fn overlapping_roots_and_imports_share_counts_and_only_rescan_prunes() {
        let base = std::env::temp_dir().join(format!("harbor-wp-overlap-{}", std::process::id()));
        let nested = base.join("测试");
        std::fs::create_dir_all(&nested).unwrap();
        let path = nested.join("file.png");
        let external = base.join("video.mp4");
        std::fs::write(&path, b"png").unwrap();
        std::fs::write(&external, b"mp4").unwrap();
        std::fs::write(nested.join("file.part"), b"pending").unwrap();
        let store = base.join("imports.json");
        let original = json!([path, path, external, base.join("missing.png")]).to_string();
        std::fs::write(&store, &original).unwrap();
        let index = Index::scan(&base, &[base.clone(), nested.clone()], Some(&store), false);
        assert_eq!(index.status.total_count, 2);
        assert_eq!(index.status.stale_part_files, 1);
        assert_eq!(std::fs::read_to_string(&store).unwrap(), original);
        let rescanned = Index::scan(&nested, std::slice::from_ref(&nested), Some(&store), true);
        assert_eq!(rescanned.status.removed_stale_imported, 2);
        assert_eq!(rescanned.status.total_count, 2);
        assert_eq!(rescanned.files[1].category, "本地导入");
        std::fs::remove_dir_all(base).unwrap();
    }
}
