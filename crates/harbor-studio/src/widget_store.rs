//! Local atomic persistence for HarborDock glass desktop widgets
//! (`%LOCALAPPDATA%\HarborDesk\glass-widgets-state.json`).

use harbor_app_preferences::local_app_data_from_env;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

const WIDGET_STORE_FILE: &str = "glass-widgets-state.json";
static STORE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WidgetPlacement {
    pub x: Option<i32>,
    pub y: Option<i32>,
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
    pub open_widgets: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_restore_widgets: bool,
    pub todos: Value,
    pub countdowns: Value,
    pub habits: Value,
    pub calendar_notes: BTreeMap<String, String>,
    pub weather_city: String,
    pub weather_lat: f64,
    pub weather_lon: f64,
    pub pomodoro_sessions: u32,
    pub clock_style: String,
    pub spectrum_style: String,
    pub moment_photos: Vec<String>,
    pub organizer_boxes: Vec<OrganizerBox>,
}

impl Default for GlassWidgetStoreData {
    fn default() -> Self {
        Self {
            placements: BTreeMap::new(),
            open_widgets: Vec::new(),
            auto_restore_widgets: true,
            todos: json!([
                { "id": "t1", "text": "整理本周工作与学习计划", "done": false, "priority": "high" },
                { "id": "t2", "text": "完成 2 个专注番茄钟", "done": false, "priority": "normal" },
                { "id": "t3", "text": "体验 HarborDock 玻璃桌面组件", "done": true, "priority": "low" }
            ]),
            countdowns: json!([
                { "id": "c1", "title": "2027 元旦", "date": "2027-01-01", "accent": "#38bdf8" },
                { "id": "c2", "title": "农历春节", "date": "2027-02-06", "accent": "#f43f5e" },
                { "id": "c3", "title": "五一假期", "date": "2027-05-01", "accent": "#10b981" }
            ]),
            habits: json!([
                { "id": "h1", "title": "早起喝一杯温水", "days": [true, true, true, true, false, true, true] },
                { "id": "h2", "title": "深度专注 45 分钟", "days": [true, false, true, true, true, true, false] },
                { "id": "h3", "title": "晚间拉伸与护眼", "days": [true, true, false, true, true, false, true] }
            ]),
            calendar_notes: BTreeMap::new(),
            weather_city: "上海".to_string(),
            weather_lat: 31.2304,
            weather_lon: 121.4737,
            pomodoro_sessions: 0,
            clock_style: "minimal".to_string(),
            spectrum_style: "bars".to_string(),
            moment_photos: Vec::new(),
            organizer_boxes: Vec::new(),
        }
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

pub fn normalize_widget_kind(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "clock" | "--clock" => "clock",
        "calendar" | "--calendar" => "calendar",
        "weather" | "--weather" => "weather",
        "todo" | "todo-today" | "--todo" | "--todo-today" => "todo",
        "pomodoro" | "--pomodoro" => "pomodoro",
        "almanac" | "--almanac" => "almanac",
        "countdown" | "countdown-days" | "--countdown-days" => "countdown",
        "recurring" | "series" | "--recurring" => "recurring",
        "moments" | "--moments" => "moments",
        "spectrum" | "--spectrum" => "spectrum",
        "performance" | "perf" | "--performance" => "performance",
        _ => "clock",
    }
}

pub fn all_widget_kinds() -> &'static [&'static str] {
    &[
        "clock",
        "calendar",
        "weather",
        "todo",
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
        "pomodoro" => "HarborDock · 番茄钟",
        "almanac" => "HarborDock · 传统黄历",
        "countdown" => "HarborDock · 倒数日",
        "recurring" => "HarborDock · 习惯打卡",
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
        "todo" => (324, 362),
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
    local_app_data_from_env().map(|root| root.join("HarborDesk").join(WIDGET_STORE_FILE))
}

pub fn load() -> GlassWidgetStoreData {
    let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(path) = store_path() else {
        return GlassWidgetStoreData::default();
    };
    load_from_path(&path)
}

fn load_from_path(path: &Path) -> GlassWidgetStoreData {
    let Ok(bytes) = fs::read(path) else {
        return GlassWidgetStoreData::default();
    };
    if bytes.len() > 262_144 {
        return GlassWidgetStoreData::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn update(mutate: impl FnOnce(&mut GlassWidgetStoreData)) -> Result<GlassWidgetStoreData, String> {
    let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = store_path().ok_or("LOCALAPPDATA 未设置")?;
    let mut data = load_from_path(&path);
    mutate(&mut data);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建组件配置目录失败：{e}"))?;
    }
    let payload = serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &payload).map_err(|e| format!("写入组件配置失败：{e}"))?;
    let _ = fs::remove_file(&path);
    fs::rename(&tmp, &path).map_err(|e| format!("保存组件配置失败：{e}"))?;
    Ok(data)
}

pub fn save_placement(kind: &str, x: i32, y: i32, topmost: Option<bool>) {
    let key = canonical_widget_key(kind);
    let _ = update(|d| {
        let entry = d.placements.entry(key).or_default();
        entry.x = Some(x);
        entry.y = Some(y);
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
        if !is_collapsed_org && clamped_h >= 160 {
            if let Some(bid) = organizer_box_id(&key) {
                if let Some(b) = d.organizer_boxes.iter_mut().find(|b| b.id == bid) {
                    b.expanded_height = Some(clamped_h);
                }
            }
        }
    });
}

pub fn reset_placement_size(kind: &str) {
    let key = canonical_widget_key(kind);
    let _ = update(|d| {
        let entry = d.placements.entry(key).or_default();
        entry.width = None;
        entry.height = None;
        entry.scale_percent = 100;
    });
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

    #[test]
    fn normalizes_all_widget_flags_and_kinds() {
        assert_eq!(normalize_widget_kind("--clock"), "clock");
        assert_eq!(normalize_widget_kind("--todo-today"), "todo");
        assert_eq!(normalize_widget_kind("--countdown-days"), "countdown");
        assert_eq!(normalize_widget_kind("--performance"), "performance");
        assert_eq!(all_widget_kinds().len(), 11);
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
