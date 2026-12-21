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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WidgetPlacement {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub topmost: bool,
    #[serde(default = "default_scale_percent")]
    pub scale_percent: u16,
    pub locked: bool,
    pub material_override: Option<String>,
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
            clock_style: "hybrid".to_string(),
            spectrum_style: "bars".to_string(),
            moment_photos: Vec::new(),
        }
    }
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
    format!("HarborDesk.GlassWidget.{}.v1", normalize_widget_kind(kind))
}

pub fn widget_display_title(kind: &str) -> &'static str {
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
    match normalize_widget_kind(kind) {
        "clock" => (320, 198),
        "calendar" => (332, 394),
        "weather" => (318, 238),
        "todo" => (324, 362),
        "pomodoro" => (300, 318),
        "almanac" => (322, 316),
        "countdown" => (322, 294),
        "recurring" => (326, 324),
        "moments" => (332, 276),
        "spectrum" => (376, 196),
        "performance" => (342, 288),
        _ => (316, 220),
    }
}

pub fn clamp_widget_scale(scale_percent: u16) -> u16 {
    match scale_percent {
        0..=92 => 85,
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

/// Magnetically snaps a widget rectangle `[left, top, right, bottom]` to:
/// 1) Monitor work-area edges (16px breathing margin within 20px threshold),
/// 2) Neighboring visible glass widgets (aligned edges or clean 12px spacing),
/// 3) Soft 12px desktop grid fallback so layouts always stay crisp.
pub fn snap_widget_position(rect: [i32; 4], work: [i32; 4], neighbors: &[[i32; 4]]) -> (i32, i32) {
    let w = (rect[2] - rect[0]).max(60);
    let h = (rect[3] - rect[1]).max(60);
    let margin = 16;
    let gap = 12;
    let threshold = 18;

    let mut x = rect[0];
    let mut y = rect[1];
    let mut snapped_x = false;
    let mut snapped_y = false;

    // 1. Neighbor edge & gap snapping (highest priority)
    let mut best_dx = threshold + 1;
    let mut best_dy = threshold + 1;
    for nb in neighbors {
        let [nl, nt, nr, nb_b] = *nb;
        // X candidates: align left, align right, snap right-of-neighbor (+gap), snap left-of-neighbor (-gap)
        for cand_x in [nl, nr - w, nr + gap, nl - gap - w] {
            let d = (rect[0] - cand_x).abs();
            if d < best_dx {
                best_dx = d;
                x = cand_x;
                snapped_x = true;
            }
        }
        // Y candidates: align top, align bottom, snap below-neighbor (+gap), snap above-neighbor (-gap)
        for cand_y in [nt, nb_b - h, nb_b + gap, nt - gap - h] {
            let d = (rect[1] - cand_y).abs();
            if d < best_dy {
                best_dy = d;
                y = cand_y;
                snapped_y = true;
            }
        }
    }

    // 2. Monitor work-area edge snapping
    if !snapped_x {
        if (rect[0] - (work[0] + margin)).abs() <= threshold {
            x = work[0] + margin;
            snapped_x = true;
        } else if ((work[2] - margin - w) - rect[0]).abs() <= threshold {
            x = work[2] - margin - w;
            snapped_x = true;
        }
    }
    if !snapped_y {
        if (rect[1] - (work[1] + margin)).abs() <= threshold {
            y = work[1] + margin;
            snapped_y = true;
        } else if ((work[3] - margin - h) - rect[1]).abs() <= threshold {
            y = work[3] - margin - h;
            snapped_y = true;
        }
    }

    // 3. Soft 12px grid alignment
    if !snapped_x {
        x = work[0] + (((x - work[0]) as f32 / 12.0).round() as i32) * 12;
    }
    if !snapped_y {
        y = work[1] + (((y - work[1]) as f32 / 12.0).round() as i32) * 12;
    }

    let max_x = (work[2] - w - 8).max(work[0] + 8);
    let max_y = (work[3] - h - 8).max(work[1] + 8);
    (x.clamp(work[0] + 8, max_x), y.clamp(work[1] + 8, max_y))
}

pub fn widget_default_slot_offset(kind: &str) -> (i32, i32) {
    match normalize_widget_kind(kind) {
        "clock" => (48, 56),
        "weather" => (48, 266),
        "performance" => (48, 508),
        "calendar" => (392, 56),
        "todo" => (392, 452),
        "pomodoro" => (748, 56),
        "almanac" => (748, 388),
        "countdown" => (1092, 56),
        "recurring" => (1092, 362),
        "moments" => (1440, 56),
        "spectrum" => (1440, 352),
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
    let key = normalize_widget_kind(kind).to_string();
    let _ = update(|d| {
        let entry = d.placements.entry(key).or_default();
        entry.x = Some(x);
        entry.y = Some(y);
        if let Some(tm) = topmost {
            entry.topmost = tm;
        }
    });
}

pub fn get_placement(kind: &str) -> WidgetPlacement {
    let data = load();
    let mut p = data
        .placements
        .get(normalize_widget_kind(kind))
        .cloned()
        .unwrap_or_default();
    if p.scale_percent == 0 {
        p.scale_percent = 100;
    }
    p
}

pub fn mark_widget_open(kind: &str) {
    let key = normalize_widget_kind(kind).to_string();
    let _ = update(|d| {
        if !d.open_widgets.iter().any(|k| k == &key) {
            d.open_widgets.push(key);
        }
    });
}

pub fn mark_widget_closed(kind: &str) {
    let key = normalize_widget_kind(kind);
    let _ = update(|d| {
        d.open_widgets.retain(|k| k != key);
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
    fn magnetic_snap_aligns_to_screen_edges_and_neighbors() {
        let work = [0, 28, 1920, 1040];
        // Near left & top work-area edge -> snaps to (16, 44)
        let (sx, sy) = snap_widget_position([24, 52, 344, 250], work, &[]);
        assert_eq!((sx, sy), (16, 44));

        // Near right edge of neighbor [16, 44, 336, 242] -> snaps to 336 + 12 = 348, aligned top = 44
        let (nx, ny) = snap_widget_position([356, 50, 676, 248], work, &[[16, 44, 336, 242]]);
        assert_eq!((nx, ny), (348, 44));
    }
}
