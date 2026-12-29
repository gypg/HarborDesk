//! Local atomic persistence for HarborDock glass desktop widgets

use harbor_app_preferences::{default_data_root, local_app_data_from_env, resolve_data_root};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
};

mod history;
mod persistence;
mod references;
mod screens;
pub(crate) mod almanac;
pub(crate) mod timers;
pub(crate) mod todos;
pub(crate) mod weather;
pub(crate) use persistence::{decode as decode_snapshot, load_status, restore_backup, save_patch};
pub(crate) use history::{edit_placement, replay_placement};

const WIDGET_STORE_FILE: &str = "glass-widgets-state.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WidgetPlacement {
    pub x: Option<i32>,
    pub y: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_anchor: Option<(String, i32, i32)>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub topmost: bool,
    #[serde(default = "default_scale_percent")]
    pub scale_percent: u16,
    pub locked: bool,
    pub material_override: Option<String>,
}

impl Default for WidgetPlacement {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            display_anchor: None,
            width: None,
            height: None,
            topmost: false,
            scale_percent: 100,
            locked: false,
            material_override: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OrganizerBox {
    pub id: String,
    pub title: String,
    pub category: String,
    pub accent: String,
    pub paths: Vec<String>,
    pub view_mode: String,
    pub collapsed: bool,
    pub expanded_height: Option<i32>,
}

impl Default for OrganizerBox {
    fn default() -> Self {
        Self {
            id: "box-apps".to_string(),
            title: "常用应用".to_string(),
            category: "apps".to_string(),
            accent: "#38bdf8".to_string(),
            paths: Vec::new(),
            view_mode: "icons".to_string(),
            collapsed: false,
            expanded_height: None,
        }
    }
}

fn default_scale_percent() -> u16 {
    100
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GlassWidgetStoreData {
    pub placements: BTreeMap<String, WidgetPlacement>,
    #[serde(skip_serializing_if = "history::LayoutHistory::empty")]
    layout_history: history::LayoutHistory,
    pub open_widgets: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_restore_widgets: bool,
    pub todos: Value,
    pub todo_priorities: BTreeMap<String, String>,
    pub countdowns: Value,
    pub habits: Value,
    pub calendar_notes: BTreeMap<String, String>,
    pub weather_city: String,
    pub weather_lat: f64,
    pub weather_lon: f64,
    pub weather_location_imported: bool,
    pub pomodoro_sessions: u32,
    pub pomodoro_timer: Option<harbor_pomodoro_widget::Snapshot>,
    pub clock_timer: Option<harbor_clock_widget::rules::SavedTimer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clock_total_ms: Option<u64>,
    pub clock_style: String,
    pub spectrum_style: String,
    pub moment_photos: Vec<String>,
    pub organizer_boxes: Vec<OrganizerBox>,
    pub organizer_single_window: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organizer_auto_new: Option<BTreeSet<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    organizer_undo: Option<references::ReferenceUndo>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for GlassWidgetStoreData {
    fn default() -> Self {
        Self {
            placements: BTreeMap::new(),
            layout_history: history::LayoutHistory::default(),
            open_widgets: Vec::new(),
            auto_restore_widgets: true,
            todos: json!([]),
            todo_priorities: BTreeMap::new(),
            countdowns: json!([]),
            habits: json!([]),
            calendar_notes: BTreeMap::new(),
            weather_city: "上海".to_string(),
            weather_lat: 31.2304,
            weather_lon: 121.4737,
            weather_location_imported: false,
            pomodoro_sessions: 0,
            pomodoro_timer: None,
            clock_timer: None,
            clock_total_ms: None,
            clock_style: "minimal".to_string(),
            spectrum_style: "bars".to_string(),
            moment_photos: Vec::new(),
            organizer_boxes: Vec::new(),
            organizer_single_window: false,
            organizer_auto_new: None,
            organizer_undo: None,
            extra: BTreeMap::new(),
        }
    }
}

impl GlassWidgetStoreData {
    pub(crate) fn retain_organizer_host(&mut self, host: Option<&str>) {
        if self.organizer_single_window {
            self.open_widgets.retain(|key| !is_organizer_kind(key) || Some(key.as_str()) == host);
        }
    }

    pub(crate) fn saved_organizer_host(&self) -> Option<String> {
        self.open_widgets.iter().find(|key| organizer_box_id(key).is_some_and(|id|
            self.organizer_boxes.iter().any(|entry| entry.id == id)
        )).cloned()
    }

    pub(crate) fn restore_keys(mut self) -> Vec<String> {
        let host = self.saved_organizer_host();
        self.retain_organizer_host(host.as_deref());
        self.open_widgets
    }
}

pub fn is_organizer_kind(kind: &str) -> bool {
    kind.trim().to_ascii_lowercase().starts_with("organizer:")
}

pub fn organizer_box_id(kind: &str) -> Option<&str> {
    let trimmed = kind.trim();
    if trimmed.len() > "organizer:".len()
        && trimmed[..10].eq_ignore_ascii_case("organizer:")
    {
        let id = trimmed[10..].trim();
        if !id.is_empty() {
            return Some(id);
        }
    }
    None
}

pub fn canonical_widget_key(raw: &str) -> String {
    if let Some(id) = organizer_box_id(raw) {
        let safe: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(40)
            .collect();
        if !safe.is_empty() {
            return format!("organizer:{safe}");
        }
    }
    normalize_widget_kind(raw).to_string()
}

pub(crate) fn kind_for_flag(flag: &str) -> Option<&'static str> {
    match flag {
        "--clock" => Some("clock"),
        "--calendar" => Some("calendar"),
        "--weather" => Some("weather"),
        "--todo-today" => Some("todo"),
        "--todo" => Some("todo-all"),
        "--pomodoro" => Some("pomodoro"),
        "--almanac" => Some("almanac"),
        "--countdown-days" => Some("countdown"),
        "--recurring" => Some("recurring"),
        "--moments" => Some("moments"),
        "--spectrum" => Some("spectrum"),
        "--performance" => Some("performance"),
        _ => None,
    }
}

pub fn normalize_widget_kind(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "todo-today" => "todo",
        "countdown-days" => "countdown",
        "series" => "recurring",
        "perf" => "performance",
        key => kind_for_flag(key)
            .or_else(|| all_widget_kinds().iter().copied().find(|&kind| kind == key))
            .unwrap_or("clock"),
    }
}

pub fn all_widget_kinds() -> &'static [&'static str] {
    &[
        "clock",
        "calendar",
        "weather",
        "todo",
        "todo-all",
        "pomodoro",
        "almanac",
        "countdown",
        "recurring",
        "moments",
        "spectrum",
        "performance",
    ]
}

pub fn widget_window_class(kind: &str) -> String {
    let key = canonical_widget_key(kind).replace(':', "_");
    format!("HarborDesk.GlassWidget.{key}.v1")
}

pub fn widget_display_title(kind: &str) -> &'static str {
    if is_organizer_kind(kind) {
        return "HarborDock · 桌面收纳盒";
    }
    match normalize_widget_kind(kind) {
        "clock" => "HarborDock · 时钟",
        "calendar" => "HarborDock · 日历",
        "weather" => "HarborDock · 天气",
        "todo" => "HarborDock · 今日待办",
        "todo-all" => "HarborDock · 全部待办",
        "pomodoro" => "HarborDock · 番茄钟",
        "almanac" => "HarborDock · 传统黄历",
        "countdown" => "HarborDock · 倒数日",
        "recurring" => "HarborDock · 重复日程与习惯",
        "moments" => "HarborDock · 时光相册",
        "spectrum" => "HarborDock · 音频频谱",
        "performance" => "HarborDock · 性能监控",
        _ => "HarborDock · 桌面组件",
    }
}

pub fn widget_default_size(kind: &str) -> (i32, i32) {
    if is_organizer_kind(kind) {
        return (520, 372);
    }
    match normalize_widget_kind(kind) {
        "clock" => (264, 176),
        "calendar" => (332, 394),
        "weather" => (336, 316),
        "todo" | "todo-all" => (324, 362),
        "pomodoro" => (300, 318),
        "almanac" => (322, 316),
        "countdown" => (322, 304),
        "recurring" => (326, 348),
        "moments" => (332, 276),
        "spectrum" => (376, 196),
        "performance" => (400, 224),
        _ => (316, 220),
    }
}

pub fn widget_min_size(kind: &str) -> (i32, i32) {
    if is_organizer_kind(kind) {
        return (236, 48);
    }
    match normalize_widget_kind(kind) {
        "clock" => (196, 132),
        "weather" => (264, 232),
        "spectrum" => (256, 148),
        "performance" => (308, 192),
        _ => (240, 210),
    }
}

pub fn clamp_widget_scale(scale_percent: u16) -> u16 {
    match scale_percent {
        0 => 100,
        1..=92 => 85,
        93..=107 => 100,
        108..=122 => 115,
        _ => 130,
    }
}

pub fn widget_scaled_size(kind: &str, scale_percent: u16) -> (i32, i32) {
    let (bw, bh) = widget_default_size(kind);
    let s = clamp_widget_scale(scale_percent) as f32 / 100.0;
    (((bw as f32) * s).round() as i32, ((bh as f32) * s).round() as i32)
}

pub const SNAP_EDGE_LEFT: u8 = 1;
pub const SNAP_EDGE_RIGHT: u8 = 2;
pub const SNAP_EDGE_TOP: u8 = 4;
pub const SNAP_EDGE_BOTTOM: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl SnapRect {
    pub fn from_ltrb(rect: [i32; 4]) -> Self {
        Self {
            x: rect[0] as f32,
            y: rect[1] as f32,
            width: (rect[2] - rect[0]).max(1) as f32,
            height: (rect[3] - rect[1]).max(1) as f32,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapMatch {
    pub active: bool,
    pub origin: f32,
    pub delta: f32,
    pub gap: f32,
    pub center: f32,
    pub priority: i32,
    pub edge: u8,
    pub target: Option<usize>,
    pub target_edge: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapState {
    pub horizontal: SnapMatch,
    pub vertical: SnapMatch,
}

pub fn snap_spacing_for_dpi(dpi: u32) -> f32 {
    let effective_dpi = if dpi == 0 { 96 } else { dpi };
    (8.0 * (effective_dpi as f32) / 96.0).round()
}

fn orthogonal_gap(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    (b0 - a1).max(a0 - b1).max(0.0)
}

fn match_axis(
    source: SnapRect,
    targets: &[SnapRect],
    area: Option<SnapRect>,
    horizontal: bool,
    edges: u8,
    threshold: f32,
    spacing: f32,
) -> SnapMatch {
    let mut best = SnapMatch::default();
    let origin = if horizontal { source.x } else { source.y };
    let length = if horizontal { source.width } else { source.height };
    let first = if horizontal { SNAP_EDGE_LEFT } else { SNAP_EDGE_TOP };
    let second = if horizontal { SNAP_EDGE_RIGHT } else { SNAP_EDGE_BOTTOM };

    let mut consider = |coordinate: f32,
                        trailing: bool,
                        priority: i32,
                        other: SnapRect,
                        edge: u8,
                        target: Option<usize>,
                        target_edge: u8| {
        let (a, b) = if horizontal {
            (source.y, source.height)
        } else {
            (source.x, source.width)
        };
        let (c, d) = if horizontal {
            (other.y, other.height)
        } else {
            (other.x, other.width)
        };
        let candidate = SnapMatch {
            active: true,
            origin: coordinate - if trailing { length } else { 0.0 },
            delta: (origin + if trailing { length } else { 0.0 } - coordinate).abs(),
            gap: orthogonal_gap(a, a + b, c, c + d),
            center: (a + b * 0.5 - (c + d * 0.5)).abs(),
            priority,
            edge,
            target,
            target_edge,
        };
        if candidate.delta > threshold || (priority != 2 && candidate.gap > spacing + 2.0) {
            return;
        }
        let better = !best.active
            || (
                candidate.delta,
                candidate.priority,
                candidate.gap,
                candidate.center,
            ) < (best.delta, best.priority, best.gap, best.center);
        if better {
            best = candidate;
        }
    };

    for edge in [first, second] {
        if (edges & edge) == 0 {
            continue;
        }
        let trailing = edge == second;
        for (index, target) in targets.iter().copied().enumerate() {
            let other = if horizontal { target.x } else { target.y };
            let length_other = if horizontal { target.width } else { target.height };
            consider(
                other + if trailing { length_other } else { 0.0 },
                trailing,
                0,
                target,
                edge,
                Some(index),
                edge,
            );
            consider(
                if trailing {
                    other - spacing
                } else {
                    other + length_other + spacing
                },
                trailing,
                1,
                target,
                edge,
                Some(index),
                if trailing { first } else { second },
            );
        }
        if let Some(work) = area {
            let coord = (if horizontal { work.x } else { work.y })
                + if trailing {
                    if horizontal { work.width } else { work.height }
                } else {
                    0.0
                };
            consider(coord, trailing, 2, source, edge, None, 0);
        }
    }
    best
}

pub fn resolve_widget_move(
    mut source: SnapRect,
    targets: &[SnapRect],
    work_area: SnapRect,
    state: &mut SnapState,
    spacing: f32,
) -> SnapRect {
    if !state.horizontal.active || (source.x - state.horizontal.origin).abs() > 12.0 {
        state.horizontal = match_axis(source, targets, Some(work_area), true, 15, 8.0, spacing);
    }
    if state.horizontal.active {
        source.x = state.horizontal.origin;
    }
    if !state.vertical.active || (source.y - state.vertical.origin).abs() > 12.0 {
        state.vertical = match_axis(source, targets, Some(work_area), false, 15, 8.0, spacing);
    }
    if state.vertical.active {
        source.y = state.vertical.origin;
    }
    source
}

pub fn detect_widget_resize(
    source: SnapRect,
    edges: u8,
    targets: &[SnapRect],
    spacing: f32,
) -> SnapState {
    SnapState {
        horizontal: match_axis(source, targets, None, true, edges, 2.0, spacing),
        vertical: match_axis(source, targets, None, false, edges, 2.0, spacing),
    }
}

pub fn snap_edges_from_state(state: &SnapState) -> (u8, Vec<(usize, u8)>) {
    let mut self_edges = 0u8;
    let mut target_edges: Vec<(usize, u8)> = Vec::new();
    for item in [&state.horizontal, &state.vertical] {
        if !item.active {
            continue;
        }
        self_edges |= item.edge;
        if let Some(idx) = item.target {
            if let Some(existing) = target_edges.iter_mut().find(|(i, _)| *i == idx) {
                existing.1 |= item.target_edge;
            } else {
                target_edges.push((idx, item.target_edge));
            }
        }
    }
    (self_edges, target_edges)
}

pub fn clamp_widget_to_work(rect: [i32; 4], work: [i32; 4]) -> (i32, i32) {
    let w = (rect[2] - rect[0]).max(60);
    let h = (rect[3] - rect[1]).max(60);
    let max_x = (work[2] - w).max(work[0]);
    let max_y = (work[3] - h).max(work[1]);
    (rect[0].clamp(work[0], max_x), rect[1].clamp(work[1], max_y))
}

pub fn widget_default_slot_offset(kind: &str) -> (i32, i32) {
    if let Some(box_id) = organizer_box_id(kind) {
        let idx = match box_id {
            "box-apps" => 0,
            "box-docs" => 1,
            "box-media" => 2,
            "box-folders" => 3,
            _ => box_id.bytes().fold(0usize, |acc, b| acc.wrapping_add(b as usize)) % 6,
        };
        let col = (idx % 2) as i32;
        let row = (idx / 2) as i32;
        return (44 + col * 536, 52 + row * 388);
    }
    match normalize_widget_kind(kind) {
        "clock" => (44, 52),
        "weather" => (44, 244),
        "moments" => (44, 576),
        "calendar" => (396, 52),
        "todo" => (396, 462),
        "todo-all" => (1424, 504),
        "pomodoro" => (744, 52),
        "almanac" => (744, 386),
        "countdown" => (1082, 52),
        "recurring" => (1082, 372),
        "performance" => (1424, 52),
        "spectrum" => (1424, 292),
        _ => (80, 80),
    }
}

fn store_path() -> Option<PathBuf> {
    let local = local_app_data_from_env()?;
    Some(widget_path(&resolve_data_root(&local), &default_data_root(&local)))
}

pub(crate) fn widget_path(active_root: &Path, default_root: &Path) -> PathBuf {
    let active = active_root.join(WIDGET_STORE_FILE);
    if active_root == default_root { return active; }
    let has_state = |path: &Path| {
        ["json", "json.bak", "todos-before-v1.json"].iter().any(|extension| {
            !matches!(path.with_extension(extension).symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        })
    };
    let legacy = default_root.join(WIDGET_STORE_FILE);
    if !has_state(&active) && has_state(&legacy) { legacy } else { active }
}

pub fn load() -> GlassWidgetStoreData {
    load_status().data
}

pub fn update(mutate: impl FnOnce(&mut GlassWidgetStoreData)) -> Result<GlassWidgetStoreData, String> {
    try_update(|data| {
        mutate(data);
        Ok(())
    })
}

pub(crate) fn try_update(
    mutate: impl FnOnce(&mut GlassWidgetStoreData) -> Result<(), String>,
) -> Result<GlassWidgetStoreData, String> {
    persistence::update_in(&store_path().ok_or("LOCALAPPDATA 未设置")?, mutate)
}

const MAX_ORGANIZER_DROP: usize = 256;

pub(crate) fn organizer_path_key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

fn validate_box_title(boxes: &[OrganizerBox], id: &str, title: &str) -> Result<String, String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 24 || title.chars().any(char::is_control) {
        return Err("收纳盒名称需为 1 至 24 个字符，不能包含换行".into());
    }
    let normalized = title.to_lowercase();
    if boxes.iter().any(|entry| entry.id != id && entry.title.trim().to_lowercase() == normalized) {
        return Err(format!("已有名为「{title}」的收纳盒，请换个名称"));
    }
    Ok(title.into())
}

fn unused_box_title(boxes: &[OrganizerBox], base: &str) -> String {
    let mut title = base.to_owned();
    let mut suffix = 2;
    while boxes.iter().any(|entry| entry.title.trim() == title) {
        title = format!("{base} {suffix}");
        suffix += 1;
    }
    title
}

impl GlassWidgetStoreData {
    pub(crate) fn create_box(&mut self, title: &str, accent: String) -> Result<(), String> {
        let title = if title.trim().is_empty() {
            unused_box_title(&self.organizer_boxes, "新建收纳盒")
        } else {
            validate_box_title(&self.organizer_boxes, "", title)?
        };
        self.organizer_boxes.push(OrganizerBox {
            id: format!("box-{}", harbor_update_installer::nonce()),
            category: "custom".into(),
            title,
            accent,
            ..Default::default()
        });
        Ok(())
    }

    pub(crate) fn edit_box(&mut self, id: &str, title: Option<&str>) -> Result<&mut OrganizerBox, String> {
        let title = title.map(|name| validate_box_title(&self.organizer_boxes, id, name)).transpose()?;
        let target = self.organizer_boxes.iter_mut().find(|entry| entry.id == id)
            .ok_or("收纳盒已经删除，请刷新后重试")?;
        if let Some(name) = title {
            target.title = name;
        }
        Ok(target)
    }
}

fn games_box_index(boxes: &[OrganizerBox]) -> Option<usize> {
    boxes.iter().position(|entry| entry.category == "games" || entry.id == "box-games")
        .or_else(|| boxes.iter().position(|entry| {
            entry.category == "custom" && matches!(entry.title.trim(), "游戏" | "游戏库" | "我的游戏")
        }))
}

pub(crate) fn games_target_title(boxes: &[OrganizerBox]) -> Option<&str> {
    games_box_index(boxes).map(|index| boxes[index].title.as_str())
}

fn append_references(target: &mut OrganizerBox, paths: Vec<String>) -> usize {
    let mut known: HashSet<_> = target.paths.iter().map(|path| organizer_path_key(path)).collect();
    let previous = target.paths.len();
    target.paths.extend(paths.into_iter().filter(|path| known.insert(organizer_path_key(path))));
    target.paths.len() - previous
}

pub(crate) fn collect_games(boxes: &mut Vec<OrganizerBox>, mut incoming: OrganizerBox) -> (String, usize) {
    if let Some(index) = games_box_index(boxes) {
        let target = &mut boxes[index];
        target.category = incoming.category;
        let added = append_references(target, incoming.paths);
        (target.title.clone(), added)
    } else {
        incoming.title = unused_box_title(boxes, &incoming.title);
        let result = (incoming.title.clone(), incoming.paths.len());
        boxes.push(incoming);
        result
    }
}

pub(crate) fn merge_auto_organizer_boxes(boxes: &mut Vec<OrganizerBox>, scanned: Vec<OrganizerBox>) {
    let mut known: HashSet<_> = boxes.iter().flat_map(|entry| &entry.paths)
        .map(|path| organizer_path_key(path)).collect();
    for mut incoming in scanned {
        incoming.paths.retain(|path| known.insert(organizer_path_key(path)));
        if incoming.paths.is_empty() && !boxes.is_empty() {
            continue;
        }
        if incoming.category == "games" {
            collect_games(boxes, incoming);
        } else if let Some(existing) = boxes.iter_mut().find(|entry| entry.id == incoming.id) {
            existing.paths.extend(incoming.paths);
        } else {
            incoming.title = unused_box_title(boxes, &incoming.title);
            boxes.push(incoming);
        }
    }
}

pub(crate) fn check_organizer_count(count: usize) -> Result<(), String> {
    if !(1..=MAX_ORGANIZER_DROP).contains(&count) {
        return Err(format!("请一次拖入 1 至 {MAX_ORGANIZER_DROP} 个文件或文件夹"));
    }
    Ok(())
}

fn add_organizer_paths_in(store: &Path, box_id: &str, paths: Vec<String>) -> Result<usize, String> {
    check_organizer_count(paths.len())?;
    for raw in &paths {
        let path = Path::new(raw);
        if !path.is_absolute() || path.file_name().is_none()
            || !path.metadata().is_ok_and(|meta| meta.is_file() || meta.is_dir())
        {
            return Err("有项目已移走或无法访问，请重新选择".into());
        }
    }
    let mut added = 0;
    persistence::update_in(store, |data| {
        data.track_additions("加入", |boxes| {
            let target = boxes.iter_mut().find(|entry| entry.id == box_id)
                .ok_or("目标收纳盒已删除，请重新选择")?;
            added = append_references(target, paths);
            Ok(())
        })
    })?;
    Ok(added)
}

pub(crate) fn add_organizer_paths(box_id: &str, paths: Vec<String>) -> Result<usize, String> {
    add_organizer_paths_in(&store_path().ok_or("LOCALAPPDATA 未设置")?, box_id, paths)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizerMove {
    pub(crate) box_id: String,
    visible: Vec<String>,
    from: usize,
    to: usize,
    #[serde(skip)]
    expected: Option<Vec<String>>,
}

impl OrganizerMove {
    pub(crate) fn can_undo(&self, target: &OrganizerBox) -> bool {
        self.box_id == target.id && self.expected.as_ref() == Some(&target.paths)
    }

    fn save_in(self, store: &Path) -> Result<Option<Self>, String> {
        let Self { box_id, mut visible, from, to, expected } = self;
        if from >= visible.len() || to >= visible.len() {
            return Err("收纳盒内的拖放位置无效".into());
        }
        if from == to { return Ok(None); }
        let mut undo = None;
        persistence::update_in(store, |data| {
            let target = data.organizer_boxes.iter_mut().find(|entry| entry.id == box_id)
                .ok_or("目标收纳盒已删除，请重新选择")?;
            if expected.as_ref().is_some_and(|paths| paths != &target.paths) {
                return Err("收纳盒内容已变化，无法撤销上次排序".into());
            }
            let mut positions = Vec::with_capacity(visible.len());
            for (index, path) in target.paths.iter().enumerate() {
                if visible.get(positions.len()) == Some(path) {
                    positions.push(index);
                }
            }
            if positions.len() != visible.len() {
                return Err("收纳盒内容已变化，请刷新后重新拖动".into());
            }
            let moved = visible.remove(from);
            visible.insert(to, moved);
            for (index, path) in positions.into_iter().zip(&visible) {
                target.paths[index].clone_from(path);
            }
            if expected.is_none() {
                undo = Some(Self {
                    box_id, visible, from: to, to: from, expected: Some(target.paths.clone()),
                });
            }
            Ok(())
        })?;
        Ok(undo)
    }

    pub(crate) fn save(self) -> Result<Option<Self>, String> {
        self.save_in(&store_path().ok_or("LOCALAPPDATA 未设置")?)
    }
}

pub fn save_placement(kind: &str, x: i32, y: i32, topmost: Option<bool>) {
    let key = canonical_widget_key(kind);
    let _ = update(|d| {
        let entry = d.placements.entry(key).or_default();
        entry.x = Some(x);
        entry.y = Some(y);
        entry.remember_display();
        if let Some(tm) = topmost {
            entry.topmost = tm;
        }
    });
}

pub fn save_placement_bounds(kind: &str, x: i32, y: i32, width: i32, height: i32) {
    let key = canonical_widget_key(kind);
    let (min_w, min_h) = widget_min_size(&key);
    let _ = update(|d| {
        let is_collapsed_org = organizer_box_id(&key)
            .and_then(|bid| d.organizer_boxes.iter().find(|b| b.id == bid))
            .map(|b| b.collapsed)
            .unwrap_or(false);
        let entry = d.placements.entry(key.clone()).or_default();
        entry.x = Some(x);
        entry.y = Some(y);
        entry.width = Some(width.clamp(min_w, 1280));
        let clamped_h = height.clamp(min_h, 960);
        entry.height = Some(clamped_h);
        entry.remember_display();
        if !is_collapsed_org && clamped_h >= 160 {
            if let Some(bid) = organizer_box_id(&key) {
                if let Some(b) = d.organizer_boxes.iter_mut().find(|b| b.id == bid) {
                    b.expanded_height = Some(clamped_h);
                }
            }
        }
    });
}

pub fn reset_placement_size(kind: &str) -> Result<(), String> {
    let key = canonical_widget_key(kind);
    update(|d| {
        let entry = d.placements.entry(key).or_default();
        entry.width = None;
        entry.height = None;
        entry.scale_percent = 100;
    })?;
    Ok(())
}

pub fn get_placement(kind: &str) -> WidgetPlacement {
    let data = load();
    let key = canonical_widget_key(kind);
    let mut p = data
        .placements
        .get(&key)
        .cloned()
        .unwrap_or_default();
    if p.scale_percent == 0 {
        p.scale_percent = 100;
    }
    p
}

pub fn mark_widget_open(kind: &str) {
    let key = canonical_widget_key(kind);
    let _ = update(|d| {
        if is_organizer_kind(&key) {
            d.retain_organizer_host(Some(&key));
        }
        if !d.open_widgets.iter().any(|k| k == &key) {
            d.open_widgets.push(key);
        }
    });
}

pub fn mark_widget_closed(kind: &str) {
    let key = canonical_widget_key(kind);
    let _ = update(|d| {
        d.open_widgets.retain(|k| k != &key);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn single_window_restore_keeps_one_valid_host_and_other_widgets() {
        let mut data: GlassWidgetStoreData = serde_json::from_str(r#"{"openWidgets":["clock","organizer:gone","organizer:box-apps","organizer:work"]}"#).unwrap();
        data.organizer_boxes = vec![OrganizerBox::default(), OrganizerBox { id: "work".into(), ..Default::default() }];
        assert!(!data.organizer_single_window);
        assert_eq!(data.clone().restore_keys().len(), 4);
        data.organizer_single_window = true;
        assert_eq!(data.clone().restore_keys(), ["clock", "organizer:box-apps"]);
        data.retain_organizer_host(Some("organizer:work"));
        let saved = serde_json::to_vec(&data).unwrap();
        let reloaded: GlassWidgetStoreData = serde_json::from_slice(&saved).unwrap();
        assert!(reloaded.organizer_single_window);
        assert_eq!(reloaded.organizer_boxes.len(), 2);
        assert_eq!(reloaded.restore_keys(), ["clock", "organizer:work"]);
    }

    #[test]
    fn organizer_titles_are_distinct_and_renaming_keeps_identity_and_order() {
        let mut data = GlassWidgetStoreData::default();
        data.create_box("", "#34d399".into()).unwrap();
        data.create_box("", "#38bdf8".into()).unwrap();
        assert_eq!(data.organizer_boxes[0].title, "新建收纳盒");
        assert_eq!(data.organizer_boxes[1].title, "新建收纳盒 2");
        let id = data.organizer_boxes[1].id.clone();
        assert_ne!(id, data.organizer_boxes[0].id);
        assert_eq!(canonical_widget_key(&format!("organizer:{id}")), format!("organizer:{id}"));
        data.organizer_boxes[1].paths = vec!["乙".into(), "甲".into()];
        data.edit_box(&id, Some("  游戏库  ")).unwrap();
        assert!(data.create_box("游戏库", String::new()).is_err());
        for invalid in [" ", "新建收纳盒", "a\nb", &"长".repeat(25)] {
            assert!(data.edit_box(&id, Some(invalid)).is_err());
        }
        assert!(data.edit_box("deleted", Some("新名字")).is_err());
        let saved = &data.organizer_boxes[1];
        assert_eq!(saved.title, "游戏库");
        assert_eq!(saved.id, id);
        assert_eq!(saved.paths, ["乙", "甲"]);
        assert_eq!(saved.accent, "#38bdf8");
    }

    #[test]
    fn organizer_games_can_be_collected_from_apps_without_moving_manual_items() {
        let mut boxes = vec![
            OrganizerBox { paths: vec!["C:/race.url".into()], ..Default::default() },
            OrganizerBox {
                id: "personal".into(), category: "custom".into(), title: "游戏".into(),
                paths: vec!["C:/攻略.txt".into()], ..Default::default()
            },
        ];
        let incoming = OrganizerBox {
            id: "box-games".into(), category: "games".into(), title: "游戏".into(),
            paths: vec![r"c:\Race.URL".into(), "C:/steam.exe".into()], ..Default::default()
        };
        assert_eq!(collect_games(&mut boxes, incoming.clone()), ("游戏".into(), 2));
        boxes[1].title = "休闲时间".into();
        assert_eq!(collect_games(&mut boxes, incoming.clone()), ("休闲时间".into(), 0));
        merge_auto_organizer_boxes(&mut boxes, vec![OrganizerBox {
            paths: vec!["C:/新游戏.url".into()], ..incoming
        }]);
        assert_eq!(boxes.len(), 2);
        assert_eq!(boxes[0].paths, ["C:/race.url"]);
        assert_eq!(boxes[1].paths, ["C:/攻略.txt", r"c:\Race.URL", "C:/steam.exe", "C:/新游戏.url"]);
    }

    #[test]
    fn organizer_rescan_only_adds_unfiled_items_and_preserves_personal_settings() {
        let personal = OrganizerBox {
            id: "work".into(), category: "custom".into(), title: "工作".into(),
            paths: vec!["D:/Desktop/工具.lnk".into()], ..Default::default()
        };
        let apps = OrganizerBox {
            title: "常用程序".into(), view_mode: "list".into(), collapsed: true,
            expanded_height: Some(340), paths: vec!["F:/收藏/游戏.exe".into()], ..Default::default()
        };
        let mut boxes = vec![personal, apps];
        let scanned = vec![
            OrganizerBox {
                paths: vec![r"d:\desktop\工具.LNK".into(), "D:/Desktop/App.exe".into()],
                ..Default::default()
            },
            OrganizerBox {
                id: "box-docs".into(), category: "docs".into(),
                paths: vec!["D:/Desktop/计划.txt".into()], ..Default::default()
            },
        ];
        for _ in 0..2 {
            merge_auto_organizer_boxes(&mut boxes, scanned.clone());
            assert_eq!(boxes.len(), 3);
            assert_eq!(boxes[0].paths, ["D:/Desktop/工具.lnk"]);
            assert_eq!(boxes[1].title, "常用程序");
            assert_eq!(boxes[1].view_mode, "list");
            assert!(boxes[1].collapsed);
            assert_eq!(boxes[1].expanded_height, Some(340));
            assert_eq!(boxes[1].paths, ["F:/收藏/游戏.exe", "D:/Desktop/App.exe"]);
            assert_eq!(boxes[2].paths, ["D:/Desktop/计划.txt"]);
        }
    }

    #[test]
    fn organizer_empty_scan_keeps_empty_custom_boxes_and_previous_references() {
        let mut boxes = Vec::new();
        merge_auto_organizer_boxes(&mut boxes, vec![OrganizerBox::default()]);
        assert_eq!(boxes[0].id, "box-apps");
        boxes[0].id = "personal".into();
        boxes[0].category = "custom".into();
        boxes.push(OrganizerBox {
            id: "box-docs".into(), paths: vec!["D:/Desktop/计划.txt".into()], ..Default::default()
        });
        let before = serde_json::to_value(&boxes).unwrap();
        merge_auto_organizer_boxes(&mut boxes, vec![OrganizerBox::default()]);
        assert_eq!(serde_json::to_value(&boxes).unwrap(), before);
    }

    #[test]
    fn organizer_drop_persists_only_new_references_in_the_chosen_box() {
        persistence::tests::isolated(|store| {
            let shortcut = store.with_file_name("中文程序.lnk");
            fs::write(&shortcut, b"original").unwrap();
            let link = shortcut.display().to_string();
            let folder = store.parent().unwrap().display().to_string();
            persistence::update_in(store, |data| {
                for id in ["work", "games"] {
                    data.organizer_boxes.push(OrganizerBox { id: id.into(), ..Default::default() });
                }
                Ok(())
            }).unwrap();
            let drop_paths = vec![link.clone(), folder.clone(), link.clone()];
            assert_eq!(add_organizer_paths_in(store, "games", drop_paths.clone()), Ok(2));
            assert_eq!(add_organizer_paths_in(store, "games", drop_paths), Ok(0));
            #[cfg(windows)]
            assert_eq!(add_organizer_paths_in(store, "games", vec![link.to_uppercase()]), Ok(0));
            let boxes = persistence::read_status(store).data.organizer_boxes;
            assert!(boxes[0].paths.is_empty());
            assert_eq!(boxes[1].paths, [link, folder]);
            assert_eq!(fs::read(shortcut).unwrap(), b"original");
        });
    }

    #[test]
    #[cfg(windows)]
    fn organizer_move_and_undo_preserve_open_read_snapshots() {
        use std::{io::Read, os::windows::fs::OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

        persistence::tests::isolated(|store| {
            let visible = ["甲.txt", "乙.txt"].map(String::from).to_vec();
            persistence::update_in(store, |data| {
                data.organizer_boxes.push(OrganizerBox {
                    id: "box-work".into(), paths: visible.clone(), ..Default::default()
                });
                Ok(())
            }).unwrap();
            let reorder = || OrganizerMove {
                box_id: "box-work".into(), visible: visible.clone(), from: 0, to: 1, expected: None,
            }.save_in(store);
            let read_snapshot = |mut reader: fs::File| {
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).unwrap();
                bytes
            };
            let backup = store.with_extension("json.bak");
            let original = fs::read(store).unwrap();
            let first_reader = fs::File::open(store).unwrap();
            let undo = reorder().unwrap().unwrap();
            assert_eq!(read_snapshot(first_reader), original);
            let moved = fs::read(store).unwrap();
            assert_eq!(persistence::decode(&moved).unwrap().organizer_boxes[0].paths, ["乙.txt", "甲.txt"]);
            let current_reader = fs::File::open(store).unwrap();
            let backup_reader = fs::File::open(&backup).unwrap();
            undo.save_in(store).unwrap();
            assert_eq!(read_snapshot(current_reader), moved);
            assert_eq!(read_snapshot(backup_reader), original);
            assert_eq!(fs::read(&backup).unwrap(), moved);
            assert_eq!(fs::read(store).unwrap(), original);

            let exclusive = fs::File::options().read(true).share_mode(FILE_SHARE_READ).open(store).unwrap();
            assert!(reorder().is_err());
            assert_eq!(read_snapshot(exclusive), original);
            assert_eq!(fs::read(store).unwrap(), original);
            assert!(reorder().unwrap().is_some());
        });
    }

    #[test]
    fn organizer_move_preserves_filtered_slots_other_boxes_and_rescan_order() {
        persistence::tests::isolated(|store| {
            let original = ["甲.txt", "未显示", "乙.txt", "丙.txt"];
            let visible = ["甲.txt", "乙.txt", "丙.txt"];
            persistence::update_in(store, |data| {
                for id in ["box-work", "box-more"] {
                    data.organizer_boxes.push(OrganizerBox {
                        id: id.into(), paths: original.map(String::from).to_vec(), ..Default::default()
                    });
                }
                Ok(())
            }).unwrap();
            let reorder = |items: [&str; 3], from, to| OrganizerMove {
                box_id: "box-work".into(), visible: items.map(String::from).to_vec(), from, to, expected: None,
            }.save_in(store);
            assert!(reorder(visible, 0, 0).unwrap().is_none());
            let undo = reorder(visible, 0, 2).unwrap().unwrap();
            let mut boxes = persistence::read_status(store).data.organizer_boxes;
            assert_eq!(boxes[0].paths, ["乙.txt", "未显示", "丙.txt", "甲.txt"]);
            assert_eq!(boxes[1].paths, original);
            assert!(undo.can_undo(&boxes[0]));
            assert!(!undo.can_undo(&boxes[1]));
            merge_auto_organizer_boxes(&mut boxes, vec![OrganizerBox {
                id: "box-work".into(), paths: vec!["甲.txt".into(), "新增".into()], ..Default::default()
            }]);
            assert_eq!(boxes[0].paths, ["乙.txt", "未显示", "丙.txt", "甲.txt", "新增"]);
            assert!(!undo.can_undo(&boxes[0]));
            let before = fs::read(store).unwrap();
            assert!(reorder(visible, 1, 0).is_err());
            assert!(reorder(["乙.txt", "缺失", "甲.txt"], 1, 0).is_err());
            assert!(reorder(["乙.txt", "乙.txt", "甲.txt"], 1, 0).is_err());
            assert!(reorder(["乙.txt", "丙.txt", "甲.txt"], 0, 3).is_err());
            assert_eq!(before, fs::read(store).unwrap());
            assert!(undo.save_in(store).unwrap().is_none());
            assert_eq!(persistence::read_status(store).data.organizer_boxes[0].paths, original);
            let stale = reorder(visible, 2, 0).unwrap().unwrap();
            persistence::update_in(store, |data| {
                data.organizer_boxes[0].paths[1] = "筛选外的新引用".into();
                Ok(())
            }).unwrap();
            let updated = fs::read(store).unwrap();
            assert!(stale.save_in(store).is_err());
            assert_eq!(fs::read(store).unwrap(), updated);
        });
    }

    #[test]
    fn organizer_drop_rejects_missing_box_or_invalid_batch_without_writing() {
        persistence::tests::isolated(|store| {
            let file = store.with_file_name("test.txt");
            fs::write(&file, b"test").unwrap();
            let item = file.display().to_string();
            persistence::update_in(store, |data| {
                data.organizer_boxes.push(OrganizerBox::default());
                Ok(())
            }).unwrap();
            let before = fs::read(store).unwrap();
            assert!(add_organizer_paths_in(store, "removed", vec![item.clone()]).is_err());
            for batch in [vec![], vec![item.clone(), "missing.lnk".into()], vec![item; MAX_ORGANIZER_DROP + 1]] {
                assert!(add_organizer_paths_in(store, "box-apps", batch).is_err());
            }
            assert_eq!(fs::read(store).unwrap(), before);
        });
    }

    #[test]
    fn migrated_profile_uses_its_own_state_without_hiding_a_lone_legacy_copy() {
        persistence::tests::isolated(|legacy| {
            let default_root = legacy.parent().unwrap();
            let active_root = default_root.join("moved");
            let active = active_root.join(WIDGET_STORE_FILE);
            assert_eq!(widget_path(&active_root, default_root), active);
            fs::write(legacy, b"{}").unwrap();
            assert_eq!(widget_path(&active_root, default_root), legacy);
            fs::create_dir(&active_root).unwrap();
            let backup = active.with_extension("json.bak");
            fs::write(&backup, b"{}").unwrap();
            assert_eq!(widget_path(&active_root, default_root), active);
            assert!(persistence::read_status(&active).can_restore);
            fs::remove_file(backup).unwrap();
            fs::remove_dir(active_root).unwrap();
        });
    }

    #[test]
    fn legacy_oversized_store_keeps_real_records() {
        let root = std::env::temp_dir().join(format!("harbor-widget-legacy-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join(WIDGET_STORE_FILE);
        let payload = json!({"todos":[{"text":"自己的任务"}], "calendarNotes":{"2026-12-25":"a".repeat(262_144)}});
        fs::write(&path, payload.to_string()).unwrap();
        let store = persistence::read_status(&path).data;
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
        assert_eq!(store.todos, payload["todos"]);
    }

    #[test]
    fn normalizes_all_widget_flags_and_kinds() {
        assert_eq!(normalize_widget_kind("--clock"), "clock");
        assert_eq!(normalize_widget_kind("--todo-today"), "todo");
        assert_eq!(normalize_widget_kind("--todo"), "todo-all");
        assert_eq!(normalize_widget_kind("--countdown-days"), "countdown");
        assert_eq!(normalize_widget_kind("--performance"), "performance");
        assert_eq!(all_widget_kinds().len(), 12);
        for &key in all_widget_kinds() {
            assert_eq!(normalize_widget_kind(key), key);
            assert_eq!(kind_for_flag(key), None);
        }
    }

    #[test]
    fn default_placement_scale_is_100_and_zero_clamps_to_100() {
        assert_eq!(WidgetPlacement::default().scale_percent, 100);
        assert_eq!(clamp_widget_scale(0), 100);
        assert_eq!(clamp_widget_scale(85), 85);
        assert_eq!(clamp_widget_scale(100), 100);
        assert_eq!(clamp_widget_scale(115), 115);
        assert_eq!(clamp_widget_scale(130), 130);
    }

    #[test]
    fn default_widget_slots_do_not_overlap() {
        let kinds = all_widget_kinds();
        let rects: Vec<(&str, i32, i32, i32, i32)> = kinds
            .iter()
            .map(|&k| {
                let (x, y) = widget_default_slot_offset(k);
                let (w, h) = widget_default_size(k);
                (k, x, y, x + w, y + h)
            })
            .collect();
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (ka, ax1, ay1, ax2, ay2) = rects[i];
                let (kb, bx1, by1, bx2, by2) = rects[j];
                let overlap = ax1 < bx2 && bx1 < ax2 && ay1 < by2 && by1 < ay2;
                assert!(!overlap, "default slots overlap: {ka} and {kb}");
            }
        }
    }

    #[test]
    fn hysteresis_snap_attaches_within_8px_releases_past_12px_and_ignores_far_neighbors() {
        let work = SnapRect::from_ltrb([0, 28, 1920, 1040]);
        let neighbor = SnapRect { x: 40.0, y: 60.0, width: 320.0, height: 200.0 };
        let mut state = SnapState::default();

        let moved = resolve_widget_move(
            SnapRect { x: 373.0, y: 65.0, width: 300.0, height: 180.0 },
            &[neighbor],
            work,
            &mut state,
            8.0,
        );
        assert_eq!((moved.x.round() as i32, moved.y.round() as i32), (368, 60));
        let (self_edges, target_edges) = snap_edges_from_state(&state);
        assert_eq!(self_edges, SNAP_EDGE_LEFT | SNAP_EDGE_TOP);
        assert_eq!(target_edges, vec![(0, SNAP_EDGE_RIGHT | SNAP_EDGE_TOP)]);

        let freed = resolve_widget_move(
            SnapRect { x: 382.0, y: 65.0, width: 300.0, height: 180.0 },
            &[neighbor],
            work,
            &mut state,
            8.0,
        );
        assert_eq!(freed.x.round() as i32, 382);

        let mut far_state = SnapState::default();
        let far = resolve_widget_move(
            SnapRect { x: 44.0, y: 500.0, width: 300.0, height: 180.0 },
            &[neighbor],
            work,
            &mut far_state,
            8.0,
        );
        assert_eq!(far.x.round() as i32, 44);
    }
}
