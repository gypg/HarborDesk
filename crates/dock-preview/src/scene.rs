//! Bottom Dock geometry. Built-in artwork keeps its logical handle as items move visually.
pub(crate) mod sizing;
pub(crate) mod smooth;
use harbor_app_preferences::shell_state::DockStyle;
use crate::pin_art::PinArt;
use crate::running_apps::{AppWindow, RunningApp, WindowGroups, WindowTarget, EDGE_GROUP};
use harbor_dock_core::surface::{bottom_surface, Surface, SurfaceInput, HEADROOM};
use harbor_dock_core::{
    self as dock, Motion, Rect, Spring, Tile, BAR_HEIGHT, GAP, ICON, MAX_SCALE,
    PADDING,
};
use harbor_dock_pins::{Builtin, Key, Layout};
use std::path::PathBuf;
use windows_sys::Win32::Foundation::HWND;
pub const WIDTH: usize = 860;
pub const HEIGHT: usize = 260;
pub const NAMES: [&str; 7] = [
    "开始",
    "外观设置",
    "Edge",
    "本地音乐",
    "分隔线",
    "启动台",
    "控制中心",
];
#[derive(Clone)]
pub struct Scene {
    scales: Vec<Spring>,
    press_offsets: Vec<f32>,
    bounces: Vec<Option<f32>>,
    launch_mark: Option<usize>,
    attention: Vec<WindowTarget>,
    pressed_id: Option<usize>,
    drag_gap_pos: Option<usize>,
    drag_gap_last_pos: Option<usize>,
    drag_gap_open: Spring,
    drag_source_id: Option<usize>,
    pub order: Vec<usize>,
    keys: Vec<Key>,
    names: Vec<String>,
    pin_art: Vec<Option<PinArt>>,
    kinds: Vec<Tile>,
    rest: Vec<Rect>,
    anchor: Spring,
    pub canvas_width: f32,
    pub(crate) strip: sizing::Strip,
    pub(crate) edit: Option<sizing::EditMode>,
    density: f32,
    running_divider_id: Option<usize>,
    recent_divider_id: Option<usize>,
    windows: WindowGroups,
    preview_keys: Vec<Option<String>>,
    app_paths: Vec<Option<PathBuf>>,
    pub left: f32,
    pub width: f32,
    pub slots: Vec<Rect>,
    pointer: Option<(f32, f32)>,
    pub hot: Option<usize>,
    pub drag_marker: Option<f32>,
    pub macos_style: bool,
    pub(crate) smooth: Option<smooth::Status>,
    pub(crate) smooth_progress: smooth::progress::Progress,
    pub(crate) smooth_layout_tween: smooth::layout_tween::LayoutTween,
    pub(crate) smooth_joined: bool,
    pub(crate) section_order: harbor_app_preferences::smooth_layout::Order,
    pub(crate) hidden_modules: Vec<harbor_app_preferences::smooth_layout::Module>,
    pub(crate) smooth_items: Vec<harbor_app_preferences::smooth_layout::Item>,
    custom: Option<smooth::custom::Geometry>,
    pub(crate) readings: smooth::Readings,
    pub(crate) capsule: smooth::Capsule,
    pub(crate) smooth_hover: Option<smooth::Zone>,
    pub(crate) smooth_pins: std::sync::Arc<[smooth::Pin]>,
    pub(crate) pin_revision: u64,
    trash_id: Option<usize>,
    tray_id: Option<usize>,
    pub trash_count: u64,
}
impl Default for Scene {
    fn default() -> Self {
        Self::from_layout(&Layout::default())
    }
}
impl Scene {
    fn icon_base(&self) -> f32 {
        self.density * self.full_icon_size()
    }
    fn gap_size(&self) -> f32 {
        self.density * if self.compact_strip() { 12. } else if self.macos_style { 7. } else { GAP }
    }
    fn pad_size(&self) -> f32 {
        if self.compact_strip() { 15. } else if self.macos_style { 12. } else { PADDING }
    }
    pub(crate) fn bar_top(&self) -> f32 {
        HEADROOM + BAR_HEIGHT - self.bar_height()
    }
    fn icon_bottom(&self) -> f32 {
        self.icon_inset() + (self.full_icon_size() - self.icon_base()) * 0.5
    }
    fn max_scale(&self) -> f32 {
        if self.smooth.is_some() { 1.18 } else if self.macos_style { 1.56 } else { MAX_SCALE }
    }
    fn tile_width(&self, tile: Tile, scale: f32) -> f32 {
        if tile == Tile::Separator {
            1.0
        } else if self.custom.is_some() {
            self.icon_base() * scale.min(self.max_scale())
        } else {
            self.icon_base() * scale
        }
    }
    fn rest_width(&self) -> f32 {
        let pad = self.pad_size();
        let gap = self.gap_size();
        self.kinds.iter().enumerate().fold(2.0 * pad, |w, (i, &t)| {
            w + (self.tile_width(t, 1.0) + if i == 0 { 0.0 } else { gap })
        })
    }
    fn rest_left(&self) -> f32 {
        let width = self.rest_width();
        if self.smooth.is_some() {
            self.smooth_apps_left(width, true)
        } else {
            ((self.canvas_width - width) / 2.0).max(0.0)
        }
    }
    fn rest_rect_for_id(&self, target_id: usize) -> Option<Rect> {
        let pos = self.order.iter().position(|&id| id == target_id)?;
        let mut rect = *self.rest.get(pos)?;
        rect.x += self.rest_left();
        Some(rect)
    }
    fn rebuild_rest(&mut self) {
        let pad = self.pad_size();
        let gap = self.gap_size();
        let base_y = self.bar_height() - self.icon_bottom() - self.icon_base();
        let mut x = pad;
        self.rest = self
            .kinds
            .iter()
            .map(|&t| {
                let w = self.tile_width(t, 1.0);
                let r = Rect {
                    x,
                    y: base_y,
                    width: w,
                    height: self.icon_base(),
                };
                x += w + gap;
                r
            })
            .collect();
    }
    fn fit_contents(&mut self, limit: f32) {
        self.density = 1.;
        let width = self.rest_width();
        let fixed = 2. * self.pad_size() + self.kinds.iter().filter(|tile| **tile == Tile::Separator).count() as f32;
        let available = if self.smooth.is_some() {
            self.fit_smooth(width, fixed)
        } else {
            let content_canvas = self.strip.content_canvas(width, limit);
            self.canvas_width = content_canvas.max(self.strip.requested_length());
            content_canvas - 120.
        };
        self.density = ((available - fixed) / (width - fixed).max(1.)).clamp(0.01, 1.);
        self.rebuild_rest();
        self.width = self.rest_width();
        self.left = self.rest_left();
        self.anchor = Spring::at(self.left);
        self.check_capsule_space();
    }
    fn refresh_folder_art(&mut self) {
        for (slot, key) in self.keys.iter().enumerate() {
            if matches!(key, Key::Folder(_)) {
                self.pin_art[slot] = Some(crate::pin_art::folder(self.macos_style));
            }
        }
    }
    pub(crate) fn style(&self) -> DockStyle {
        if self.smooth.is_some() { DockStyle::Smooth } else { self.macos_style.into() }
    }
    #[cfg(test)]
    pub fn set_macos_style(&mut self, enabled: bool) {
        self.set_style(enabled.into());
    }
    fn sync_smooth_order(&mut self) {
        if self.smooth.is_some() {
            let tray = self.tray_id;
            self.order.retain(|&id| !matches!(id, 5 | 6) && tray != Some(id));
        } else {
            let insert_at = self
                .order
                .iter()
                .position(|&id| self.tray_id == Some(id) || self.trash_id == Some(id))
                .unwrap_or(self.order.len());
            let mut cursor = insert_at;
            for builtin_id in [5usize, 6usize] {
                if builtin_id < self.keys.len() && !self.order.contains(&builtin_id) {
                    self.order.insert(cursor, builtin_id);
                    cursor += 1;
                }
            }
            if let Some(tray) = self.tray_id {
                if !self.order.contains(&tray) {
                    let pos = self
                        .order
                        .iter()
                        .position(|&id| self.trash_id == Some(id))
                        .unwrap_or(self.order.len());
                    self.order.insert(pos, tray);
                }
            }
        }
        self.kinds = self
            .order
            .iter()
            .map(|&id| {
                if self.is_separator(id) {
                    Tile::Separator
                } else {
                    Tile::Icon
                }
            })
            .collect();
    }
    pub(crate) fn set_style(&mut self, style: DockStyle) {
        if self.style() == style {
            return;
        }
        self.macos_style = style == DockStyle::Classic;
        self.smooth = (style == DockStyle::Smooth).then(smooth::Status::default);
        self.smooth_progress = Default::default();
        self.smooth_layout_tween = Default::default();
        self.custom = None;
        self.readings = Default::default();
        self.capsule = Default::default();
        self.smooth_hover = None;
        self.smooth_pins = Default::default();
        self.pin_revision = self.pin_revision.wrapping_add(1);
        self.sync_smooth_order();
        self.scales.fill(Spring::at(1.));
        self.refresh_folder_art();
        self.fit_contents(self.canvas_width);
        self.layout();
        self.hot = self.pointer.and_then(|(x, y)| self.hit(x, y));
    }
    pub fn from_layout(layout: &Layout) -> Self {
        Self::from_cached_layout(layout, &[])
    }
    pub(crate) fn artwork_for(
        &self,
        layout: &Layout,
    ) -> Vec<(Key, harbor_dock_pins::Program, PinArt)> {
        self.keys
            .iter()
            .enumerate()
            .filter_map(|(i, &k)| Some((k, layout.program(k)?.clone(), self.pin_art(i)?.clone())))
            .collect()
    }
    pub(crate) fn from_cached_layout(
        layout: &Layout,
        cache: &[(Key, harbor_dock_pins::Program, PinArt)],
    ) -> Self {
        let mut keys: Vec<_> = Builtin::ALL.into_iter().map(Key::Builtin).collect();
        let mut user: Vec<_> = layout
            .order()
            .iter()
            .filter_map(|k| {
                match k {
                    Key::App(id) | Key::Folder(id) => Some((*id, *k)),
                    Key::Builtin(_) => None,
                }
            })
            .collect();
        user.sort_unstable_by_key(|entry| entry.0);
        keys.extend(user.into_iter().map(|entry| entry.1));
        let order: Vec<_> = layout
            .order()
            .iter()
            .map(|k| keys.iter().position(|v| v == k).expect("validated layout"))
            .collect();
        let kinds: Vec<_> = order
            .iter()
            .map(|&i| if i == 4 { Tile::Separator } else { Tile::Icon })
            .collect();
        let names = keys
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                NAMES
                    .get(i)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| layout.title(k).expect("validated pin"))
            })
            .collect();
        let pin_art = keys
            .iter()
            .map(|&key| {
                layout.program(key).map(|p| {
                    cache
                        .iter()
                        .find(|(k, program, _)| *k == key && program == p)
                        .map(|(_, _, a)| a.clone())
                        .unwrap_or_else(|| crate::pin_art::load(p))
                })
            })
            .collect();
        let n = keys.len();
        let mut s = Self {
            scales: vec![Spring::at(1.); n],
            press_offsets: vec![0.0; n],
            bounces: vec![None; n],
            launch_mark: None,
            attention: Vec::new(),
            pressed_id: None,
            drag_gap_pos: None,
            drag_gap_last_pos: None,
            drag_gap_open: Spring::at(0.0),
            drag_source_id: None,
            anchor: Spring::at(0.),
            canvas_width: WIDTH as f32,
            strip: sizing::Strip::default(),
            edit: None,
            density: 1.,
            running_divider_id: None,
            recent_divider_id: None,
            windows: WindowGroups::new(),
            preview_keys: vec![None; n],
            app_paths: vec![None; n],
            left: 0.,
            width: 0.,
            slots: vec![Rect::default(); n],
            order,
            keys,
            kinds,
            rest: Vec::new(),
            names,
            pin_art,
            pointer: None,
            hot: None,
            drag_marker: None,
            macos_style: false,
            smooth: None,
            smooth_progress: Default::default(),
            smooth_layout_tween: Default::default(),
            smooth_joined: false,
            section_order: harbor_app_preferences::smooth_layout::DEFAULT_ORDER,
            hidden_modules: Vec::new(),
            smooth_items: harbor_app_preferences::smooth_layout::DEFAULT_ITEMS.to_vec(),
            custom: None,
            readings: Default::default(),
            capsule: Default::default(),
            smooth_hover: None,
            smooth_pins: Default::default(),
            pin_revision: 0,
            trash_id: None,
            tray_id: None,
            trash_count: 0,
        };
        s.refresh_folder_art();
        s.fit_contents(WIDTH as f32);
        s.layout();
        s
    }
    pub fn key(&self, id: usize) -> Option<Key> {
        self.keys.get(id).copied()
    }
    pub fn is_separator(&self, id: usize) -> bool {
        id == 4 || self.running_divider_id == Some(id) || self.recent_divider_id == Some(id)
    }
    pub fn is_trash(&self, id: usize) -> bool {
        self.trash_id == Some(id)
    }
    pub fn is_tray(&self, id: usize) -> bool {
        self.tray_id == Some(id)
    }
    pub fn is_layout_item(&self, id: usize) -> bool {
        id < self.keys.len() && self.trash_id != Some(id)
    }
    pub fn window_count(&self, id: usize) -> usize {
        self.preview(id).map_or(0, |(_, windows)| windows.len())
    }
    pub fn running_hwnd(&self, id: usize) -> Option<HWND> {
        self.running_target(id).map(|target| target.hwnd)
    }
    pub fn running_target(&self, id: usize) -> Option<WindowTarget> {
        let key = self.running_key(id)?;
        Some(self.windows.get(key)?.first()?.target)
    }
    pub fn preview(&self, id: usize) -> Option<(&str, &[AppWindow])> {
        let key = self.preview_keys.get(id)?.as_deref()?;
        let windows = self.windows.get(key)?;
        (!windows.is_empty()).then_some((key, windows))
    }
    pub fn update_windows(&mut self, windows: WindowGroups) -> bool {
        if self.windows == windows {
            return false;
        }
        self.windows = windows;
        self.retain_attention();
        true
    }
    fn retain_attention(&mut self) {
        self.attention.retain(|target| {
            self.windows.values().flatten().any(|window| window.target == *target)
        });
    }
    pub fn notify_window(&mut self, target: WindowTarget, animate: bool) -> bool {
        if self.attention.contains(&target) {
            return false;
        }
        let Some(slot) = self.order.iter().copied().find(|&slot| {
            self.preview(slot).is_some_and(|(_, windows)| {
                windows.iter().any(|window| window.target == target)
            })
        }) else {
            return false;
        };
        self.attention.push(target);
        if animate {
            self.trigger_bounce(slot);
        }
        true
    }
    pub fn acknowledge_window(&mut self, hwnd: HWND) -> bool {
        let count = self.attention.len();
        self.attention.retain(|target| target.hwnd != hwnd);
        count != self.attention.len()
    }
    pub fn needs_attention(&self, slot: usize) -> bool {
        !self.attention.is_empty() && self.preview(slot).is_some_and(|(_, windows)| {
            windows.iter().any(|window| self.attention.contains(&window.target))
        })
    }
    pub fn mark_launch(&mut self, slot: usize, animate: bool) -> bool {
        if slot >= self.slots.len() || self.is_separator(slot) {
            return false;
        }
        self.launch_mark = Some(slot);
        if animate {
            self.trigger_bounce(slot);
        }
        true
    }
    pub fn launching(&self, slot: usize) -> bool {
        self.launch_mark == Some(slot)
    }
    pub fn clear_launch(&mut self) -> bool {
        self.launch_mark.take().is_some()
    }
    pub fn app_path(&self, id: usize) -> Option<&PathBuf> {
        self.app_paths.get(id).and_then(Option::as_ref)
    }
    pub fn is_recent(&self, id: usize) -> bool {
        self.app_path(id).is_some() && self.running_key(id).is_none()
    }
    pub fn running_key(&self, id: usize) -> Option<&str> {
        if self.is_layout_item(id) {
            return None;
        }
        self.preview_keys.get(id)?.as_deref()
    }
    pub fn visible_running_keys(&self) -> Vec<String> {
        self.order
            .iter()
            .filter_map(|&id| self.running_key(id).map(str::to_string))
            .collect()
    }
    pub fn set_pressed(&mut self, id: Option<usize>) -> bool {
        let next = id.filter(|&i| i < self.slots.len() && !self.is_separator(i));
        if self.pressed_id == next {
            return false;
        }
        self.pressed_id = next;
        true
    }
    pub fn trigger_bounce(&mut self, id: usize) -> bool {
        if id < self.bounces.len() && !self.is_separator(id) {
            self.bounces[id] = Some(0.0);
            true
        } else {
            false
        }
    }
    pub fn set_drag_gap(&mut self, source: Option<usize>, order_pos: Option<usize>) -> bool {
        let clamped_pos = order_pos.map(|p| p.min(self.order.len()));
        let changed = self.drag_source_id != source || self.drag_gap_pos != clamped_pos;
        self.drag_source_id = source;
        self.drag_gap_pos = clamped_pos;
        if clamped_pos.is_some() {
            self.drag_gap_last_pos = clamped_pos;
        }
        if changed {
            self.layout();
        }
        changed
    }
    pub fn left_segment_gap_order_pos(&self, left_index: usize) -> usize {
        let mut seen = 0usize;
        for (pos, &id) in self.order.iter().enumerate() {
            if id == 4 {
                return pos;
            }
            if self.is_layout_item(id) {
                if seen == left_index {
                    return pos;
                }
                seen += 1;
            }
        }
        self.order.len()
    }
    pub fn layout_gap_order_pos(&self, layout_index: usize, skip: Option<usize>) -> usize {
        let mut seen = 0usize;
        let mut last_layout_pos = None;
        for (pos, &id) in self.order.iter().enumerate() {
            if self.is_layout_item(id) && Some(id) != skip {
                if seen == layout_index {
                    return pos;
                }
                seen += 1;
                last_layout_pos = Some(pos);
            }
        }
        last_layout_pos.map(|p| p + 1).unwrap_or(0)
    }
    fn bounce_lift(elapsed: f32) -> f32 {
        const HOP1: f32 = 0.34;
        const HOP2: f32 = 0.22;
        if elapsed < 0.0 {
            0.0
        } else if elapsed < HOP1 {
            (elapsed / HOP1 * std::f32::consts::PI).sin() * 11.5
        } else if elapsed < HOP1 + HOP2 {
            ((elapsed - HOP1) / HOP2 * std::f32::consts::PI).sin() * 4.5
        } else {
            0.0
        }
    }
    fn add_slot(&mut self, name: &str, app: Option<&RunningApp>, running: bool) -> usize {
        let slot = self.slots.len();
        self.scales.push(Spring::at(1.));
        self.press_offsets.push(0.);
        self.bounces.push(None);
        self.slots.push(Rect::default());
        self.names.push(name.to_owned());
        self.pin_art.push(app.map(|item| item.art.clone()));
        self.preview_keys.push(app.filter(|_| running).map(|item| item.key.clone()));
        self.app_paths.push(app.map(|item| item.exe_path.clone()));
        self.order.push(slot);
        slot
    }
    fn add_section(&mut self, apps: &[RunningApp], running: bool) -> Option<usize> {
        if apps.is_empty() { return None; }
        for app in apps {
            self.add_slot(&app.title, Some(app), running);
        }
        Some(self.add_slot("分隔线", None, false))
    }
    pub(crate) fn sync_running(
        &mut self,
        layout: &Layout,
        running: &[RunningApp],
        recent: &[RunningApp],
        windows: WindowGroups,
        recycle_bin: Option<(&str, u64)>,
        max_canvas_width: f32,
    ) -> bool {
        let prev_canvas = self.canvas_width;
        let was_macos = self.macos_style;
        let cache = self.artwork_for(layout);
        let mut base = Self::from_cached_layout(layout, &cache);
        base.macos_style = was_macos;
        base.smooth = self.smooth.take();
        base.smooth_progress = std::mem::take(&mut self.smooth_progress);
        base.smooth_layout_tween = std::mem::take(&mut self.smooth_layout_tween);
        base.smooth_layout_tween.reflow();
        base.smooth_joined = self.smooth_joined;
        base.section_order = self.section_order;
        base.hidden_modules = std::mem::take(&mut self.hidden_modules);
        base.smooth_items = std::mem::take(&mut self.smooth_items);
        base.readings = std::mem::take(&mut self.readings);
        base.capsule = std::mem::take(&mut self.capsule);
        base.smooth_hover = self.smooth_hover;
        base.smooth_pins = std::mem::take(&mut self.smooth_pins);
        base.pin_revision = self.pin_revision;
        base.strip = self.strip;
        base.edit = self.edit;

        // Preserve current running indicators on pinned segment (Edge & user pins)
        base.windows = windows;
        base.attention = std::mem::take(&mut self.attention);
        base.retain_attention();
        base.preview_keys[2] = Some(EDGE_GROUP.into());
        for i in 7..base.keys.len() {
            if let Some(prog) = layout.program(base.keys[i]) {
                base.preview_keys[i] = Some(crate::running_apps::path_key(prog.executable()));
            }
        }

        let divider = layout.position(Key::Builtin(Builtin::Divider)).expect("validated layout");
        let tools = base.order.split_off(divider + 1);
        base.running_divider_id = base.add_section(running, true);
        base.recent_divider_id = base.add_section(recent, false);
        base.order.extend(tools);
        if base.smooth.is_some() {
            base.tray_id = None;
            base.order.retain(|&id| !matches!(id, 5 | 6));
        } else {
            base.tray_id = Some(base.add_slot("后台托盘", None, false));
        }
        if base.macos_style {
            base.refresh_folder_art();
        }
        if let Some((label, count)) = recycle_bin {
            let name = if count > 0 { format!("{label} ({count})") } else { label.to_owned() };
            base.trash_id = Some(base.add_slot(&name, None, false));
            base.trash_count = count;
        }
        base.kinds = base
            .order
            .iter()
            .map(|&id| {
                if base.is_separator(id) {
                    Tile::Separator
                } else {
                    Tile::Icon
                }
            })
            .collect();
        base.fit_contents(max_canvas_width.min(1560.0));
        if let Some(previous) = self.launch_mark {
            let current = if let Some(key) = self.keys.get(previous) {
                base.handle(*key)
            } else if self.is_trash(previous) {
                base.trash_id
            } else if self.is_tray(previous) {
                base.tray_id
            } else {
                self.app_path(previous).and_then(|path| {
                    base.order.iter().copied().find(|&slot| base.app_path(slot) == Some(path))
                })
            };
            if let Some(slot) = current {
                base.launch_mark = Some(slot);
                base.bounces[slot] = self.bounces[previous];
            }
        }
        base.pointer = self.pointer;
        base.layout();
        base.hot = base.pointer.and_then(|(x, y)| base.hit(x, y));
        *self = base;
        (self.canvas_width - prev_canvas).abs() > 1.0
    }
    pub fn handle(&self, key: Key) -> Option<usize> {
        self.keys.iter().position(|k| *k == key)
    }
    pub fn name(&self, id: usize) -> &str {
        if self.macos_style {
            match id {
                0 => return "访达",
                1 => return "系统设置",
                3 => return "音乐",
                _ => {}
            }
        }
        self.names.get(id).map(String::as_str).unwrap_or("")
    }
    pub(crate) fn pin_art(&self, id: usize) -> Option<&PinArt> {
        self.pin_art.get(id).and_then(Option::as_ref)
    }
    /// Slot for a keyboard step in visible order; the separator never holds focus.
    pub fn navigate(&self, selected: Option<usize>, back: bool) -> usize {
        let n = self.order.len();
        let mut p = selected
            .and_then(|k| self.order.iter().position(|v| *v == k))
            .unwrap_or(if back { 0 } else { n - 1 });
        loop {
            p = (p + if back { n - 1 } else { 1 }) % n;
            if !self.is_separator(self.order[p]) {
                return self.order[p];
            }
        }
    }
    pub fn insertion(&self, x: f32, y: f32, skip: Option<usize>) -> Option<usize> {
        if !self.in_app_lane(x) { return None; }
        let top_reach = self.bar_top() - self.icon_base() * (self.max_scale() - 1.0);
        let rest_left = self.rest_left();
        let rest_right = rest_left + self.rest_width();
        let min_x = self.left.min(rest_left) - 8.0;
        let max_x = (self.left + self.width).max(rest_right) + 8.0;
        if !(min_x..=max_x).contains(&x)
            || !(top_reach..=HEADROOM + BAR_HEIGHT).contains(&y)
        {
            return None;
        }
        Some(
            self.order
                .iter()
                .filter(|id| self.is_layout_item(**id) && Some(**id) != skip)
                .take_while(|&&id| {
                    let r = self.rest_rect_for_id(id).unwrap_or(self.slots[id]);
                    x >= r.x + r.width / 2.
                })
                .count(),
        )
    }
    /// Insertion index and visual cyan-marker X within the left pinned segment
    /// (strictly before divider `4`). Used when dragging a middle-segment running
    /// app leftward to pin it onto the Dock.
    pub fn left_segment_insertion(&self, x: f32, y: f32) -> Option<(usize, f32)> {
        if !self.in_app_lane(x) { return None; }
        let top_reach = self.bar_top() - self.icon_base() * (self.max_scale() - 1.0);
        let gap = self.gap_size();
        if !(top_reach..=HEADROOM + BAR_HEIGHT).contains(&y) {
            return None;
        }
        let div_slot = self.rest_rect_for_id(4)?;
        let min_x = self.left.min(self.rest_left()) - 8.0;
        let max_x = div_slot.x + div_slot.width * 0.5;
        if !(min_x..=max_x).contains(&x) {
            return None;
        }
        let left_items: Vec<usize> = self
            .order
            .iter()
            .copied()
            .take_while(|&id| id != 4)
            .filter(|&id| self.is_layout_item(id))
            .collect();
        let index = left_items
            .iter()
            .take_while(|&&id| {
                let r = self.rest_rect_for_id(id).unwrap_or(self.slots[id]);
                x >= r.x + r.width / 2.0
            })
            .count();
        let marker = if let Some(&id) = left_items.get(index) {
            self.rest_rect_for_id(id).unwrap_or(self.slots[id]).x - gap / 2.0
        } else if let Some(&last_id) = left_items.last() {
            let r = self.rest_rect_for_id(last_id).unwrap_or(self.slots[last_id]);
            r.x + r.width + gap / 2.0
        } else {
            self.rest_left()
        };
        Some((index, marker))
    }
    /// Running-app insertion index, marker and scene gap position. Both dividers
    /// bound the target so system tools and pinned items keep their own order.
    pub fn running_insertion(&self, x: f32, y: f32, skip: usize) -> Option<(usize, f32, usize)> {
        if !self.in_app_lane(x) { return None; }
        self.running_key(skip)?;
        let end = self.running_divider_id?;
        let left = self.rest_rect_for_id(4)?;
        let right = self.rest_rect_for_id(end)?;
        let top = self.bar_top() - self.icon_base() * (self.max_scale() - 1.0);
        let left_edge = left.x + left.width * 0.5;
        let right_edge = right.x + right.width * 0.5;
        if !(x > left_edge && x <= right_edge)
            || !(top..=HEADROOM + BAR_HEIGHT).contains(&y)
        {
            return None;
        }
        let items: Vec<_> = self.order.iter().copied()
            .filter(|&id| id != skip && self.running_key(id).is_some()).collect();
        let index = items.iter().take_while(|&&id| {
            let r = self.rest_rect_for_id(id).unwrap_or(self.slots[id]);
            x >= r.x + r.width * 0.5
        }).count();
        let target = items.get(index).copied().unwrap_or(end);
        let pos = self.order.iter().position(|&id| id == target)?;
        let target_rect = self.rest_rect_for_id(target).unwrap_or(self.slots[target]);
        Some((index, target_rect.x - self.gap_size() * 0.5, pos))
    }
    fn layout(&mut self) {
        let pad = self.pad_size();
        let gap = self.gap_size();
        let bar_top = self.bar_top();
        let bar_h = self.bar_height();
        let icon_bottom = self.icon_bottom();
        let active_gap_pos = self.drag_gap_pos.or(self.drag_gap_last_pos);
        let gap_extra = if active_gap_pos.is_some() {
            (self.drag_gap_open.value.clamp(0.0, 1.25) * 32.0).max(0.0)
        } else {
            0.0
        };
        self.width = 2. * pad
            + gap * (self.order.len() - 1) as f32
            + gap_extra
            + self
                .order
                .iter()
                .zip(&self.kinds)
                .map(|(&id, &k)| self.tile_width(k, self.scales[id].value))
                .sum::<f32>();
        self.left = if self.smooth.is_some() {
            self.smooth_apps_left(self.width, false)
        } else {
            self.anchor.value.clamp(0., (self.canvas_width - self.width).max(0.))
        };
        let mut x = pad;
        let mut gap_center = None;
        for (pos, (&i, k)) in self.order.iter().zip(&self.kinds).enumerate() {
            if self.drag_gap_pos == Some(pos) {
                gap_center = Some(self.left + x + (gap_extra - gap) * 0.5);
            }
            if gap_extra > 0.05 && active_gap_pos == Some(pos) {
                x += gap_extra;
            }
            let w = self.tile_width(*k, self.scales[i].value);
            let (y, h) = if *k == Tile::Separator {
                if self.macos_style {
                    (bar_top + 10.0, bar_h - 22.0)
                } else {
                    (bar_top + 12., bar_h - 24.)
                }
            } else {
                let press = self.press_offsets.get(i).copied().unwrap_or(0.0);
                let lift = self
                    .bounces
                    .get(i)
                    .and_then(|b| *b)
                    .map(Self::bounce_lift)
                    .unwrap_or(0.0);
                (HEADROOM + BAR_HEIGHT - icon_bottom - w + press - lift, w)
            };
            self.slots[i] = Rect {
                x: self.left + x,
                y,
                width: w,
                height: h,
            };
            x += w + gap;
        }
        if self.drag_gap_pos == Some(self.order.len()) {
            gap_center = Some(self.left + x + (gap_extra - gap) * 0.5);
        }
        self.drag_marker = if self.drag_gap_pos.is_some() && self.apps_visible() {
            gap_center
        } else {
            None
        };
    }
    fn rest_of(&self, x: f32) -> f32 {
        let mut rest = self.pad_size();
        let gap = self.gap_size();
        let q = x - self.left;
        for (position, &id) in self.order.iter().enumerate() {
            let r = self.slots[id];
            let ax = r.x - self.left;
            let rw = self.rest[position].width;
            if q < ax {
                return rest - (ax - q);
            }
            if q < ax + r.width + gap || position + 1 == self.order.len() {
                return rest + (q - ax) / (r.width + gap) * (rw + gap);
            }
            rest += rw + gap;
        }
        q
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if !self.in_app_lane(x) { return None; }
        let top_reach = self.bar_top() - self.icon_base() * (self.max_scale() - 1.);
        let gap = self.gap_size();
        if !(top_reach..=HEADROOM + BAR_HEIGHT).contains(&y)
            || x < self.left
            || x > self.left + self.width
        {
            return None;
        }
        self.order.iter().copied().find(|&i| {
            let r = self.slots[i];
            !self.is_separator(i) && x >= r.x - gap / 2. && x < r.x + r.width + gap / 2.
        })
    }
    pub fn pointer(&mut self, pos: Option<(f32, f32)>) -> bool {
        let old = (self.pointer, self.hot, self.smooth_hover);
        self.smooth_hover = pos.and_then(|(along, depth)| self.smooth_hit(along, depth));
        let pos = pos.filter(|(along, _)| self.in_app_lane(*along));
        let bar_top = self.bar_top();
        let top_reach = bar_top - self.icon_base() * (self.max_scale() - 1.);
        self.pointer = pos.filter(|&(x, y)| {
            ((bar_top..=HEADROOM + BAR_HEIGHT).contains(&y)
                && x >= self.left
                && x <= self.left + self.width)
                || (self.hot.is_some()
                    && (top_reach..=HEADROOM + BAR_HEIGHT).contains(&y)
                    && x >= self.left
                    && x <= self.left + self.width)
        });
        self.hot = self.pointer.and_then(|(x, y)| self.hit(x, y));
        old != (self.pointer, self.hot, self.smooth_hover)
    }
    pub fn step(&mut self, dt: f32, reduced: bool) -> bool {
        let clamped_dt = dt.clamp(0.0005, 0.05);
        let rest = self.pointer.map(|(x, _)| self.rest_of(x));
        let gap = self.gap_size();
        let icon_base = self.icon_base();
        let max_scale = self.max_scale();
        let reach = if self.macos_style { 2.6 } else if self.smooth.is_some() { 1.6 } else { dock::REACH };
        let mut moving = self.capsule.step(clamped_dt, reduced);
        moving |= self.smooth_progress.step(dt, reduced);
        moving |= self.smooth_layout_tween.step(dt, reduced);
        for (p, &i) in self.order.iter().enumerate() {
            let k = self.kinds[p];
            let slot = self.rest[p];
            let target = match (rest, k) {
                (_, Tile::Icon) if self.drag_source_id == Some(i) => 0.84,
                (Some(x), Tile::Icon) => {
                    let dist = (x - slot.x - slot.width / 2.).abs();
                    if self.macos_style || self.compact_strip() {
                        let t = dist / (icon_base + gap) / reach;
                        if t >= 1.0 {
                            1.0
                        } else {
                            let u = 1.0 - t * t;
                            1.0 + (max_scale - 1.0) * (u * u)
                        }
                    } else {
                        dock::magnification(dist / self.density, GAP)
                    }
                }
                _ => 1.,
            };
            moving |= self.scales[i].step(target, clamped_dt, Motion::Scale, reduced);
            if k == Tile::Icon {
                let press_target = if self.pressed_id == Some(i) { 2.6 } else { 0.0 };
                let cur_press = self.press_offsets.get(i).copied().unwrap_or(0.0);
                if reduced {
                    if let Some(slot_press) = self.press_offsets.get_mut(i) {
                        *slot_press = press_target;
                    }
                } else if (cur_press - press_target).abs() > 0.03 {
                    let alpha = 1.0 - (-26.0 * clamped_dt).exp();
                    let next = cur_press + (press_target - cur_press) * alpha;
                    if let Some(slot_press) = self.press_offsets.get_mut(i) {
                        *slot_press = if (next - press_target).abs() <= 0.03 {
                            press_target
                        } else {
                            moving = true;
                            next
                        };
                    }
                } else if let Some(slot_press) = self.press_offsets.get_mut(i) {
                    *slot_press = press_target;
                }
                if let Some(slot_bounce) = self.bounces.get_mut(i) {
                    if let Some(elapsed) = *slot_bounce {
                        if reduced {
                            *slot_bounce = None;
                        } else {
                            let next_t = elapsed + clamped_dt;
                            if next_t >= 0.56 {
                                *slot_bounce = None;
                            } else {
                                *slot_bounce = Some(next_t);
                                moving = true;
                            }
                        }
                    }
                }
            }
        }
        let gap_target = if self.drag_gap_pos.is_some() { 1.0 } else { 0.0 };
        if self.drag_gap_last_pos.is_some() || gap_target > 0.0 {
            let gap_moving =
                self.drag_gap_open
                    .step(gap_target, clamped_dt, Motion::Slide, reduced);
            moving |= gap_moving;
            if !gap_moving && self.drag_gap_pos.is_none() {
                self.drag_gap_last_pos = None;
            }
        }
        self.layout();
        if self.smooth.is_none() {
            moving |= self.anchor.step(
                ((self.canvas_width - self.width) / 2.).max(0.),
                clamped_dt,
                Motion::Slide,
                reduced,
            );
            self.layout();
        }
        self.hot = self.pointer.and_then(|(x, y)| self.hit(x, y));
        moving
    }
    pub fn surface(&self, dpi: u32) -> Surface {
        let plate = self.plate();
        let mut sf = bottom_surface(SurfaceInput {
            origin: [0, 0],
            left: plate.x,
            width: plate.width,
            dpi,
            radius: if self.macos_style { 17.5 } else { 34.0_f32.min(plate.height * 0.5) },
            icon_scale: 100,
            transparent: false,
            covered: false,
        })
        .expect("valid fixed scene");
        sf.bounds[1] = (plate.y * dpi as f32 / 96.0).round() as i32;
        sf
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    Rest,
    Hover,
    Return,
}
pub fn recording(p: Pose) -> Scene {
    let mut s = Scene::default();
    if p != Pose::Rest {
        for (x, n) in [(390.5, 24), (520., 12), (350., 4)]
            .into_iter()
            .take(if p == Pose::Hover { 1 } else { 3 })
        {
            s.pointer(Some((x, 120.)));
            for _ in 0..n {
                s.step(1. / 60., false);
            }
        }
    }
    s
}
#[cfg(test)]
mod motion_parity;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn smooth_joined_defaults_off_and_survives_scene_rebuilds() {
        let layout = Layout::default();
        let mut scene = Scene::from_layout(&layout);
        assert!(!scene.smooth_joined);
        scene.smooth_joined = true;
        for style in [DockStyle::Smooth, DockStyle::Fusion, DockStyle::Classic, DockStyle::Smooth] {
            scene.set_style(style);
            scene.sync_running(&layout, &[], &[], Default::default(), None, WIDTH as f32);
            assert_eq!(scene.style(), style);
            assert!(scene.smooth_joined);
        }
    }

    #[test]
    fn smooth_joined_is_independent_from_the_v2_module_layout() {
        let mut scene = Scene::default();
        let section_order = scene.section_order;
        let hidden_modules = scene.hidden_modules.clone();
        let smooth_items = scene.smooth_items.clone();
        scene.smooth_joined = true;
        scene.set_style(DockStyle::Smooth);
        assert_eq!(scene.section_order, section_order);
        assert_eq!(scene.hidden_modules, hidden_modules);
        assert_eq!(scene.smooth_items, smooth_items);
        scene.set_smooth_layout(section_order, hidden_modules, smooth_items);
        assert!(scene.smooth_joined);
    }

    #[test]
    fn moving_edge_across_divider_preserves_identity_visual_hit_and_keyboard_order() {
        let mut l = Layout::default();
        let key = Key::Builtin(Builtin::Edge);
        assert!(l.move_to(key, 6));
        let mut s = Scene::from_layout(&l);
        assert_eq!(s.handle(key), Some(2));
        assert_eq!(s.key(2), Some(key));
        assert_eq!(s.order.last(), Some(&2));
        assert_eq!(s.navigate(Some(6), false), 2);
        assert_eq!(s.navigate(Some(2), false), 0);
        assert_eq!(s.navigate(Some(5), true), 3);
        let mid = s.slots[2].x + s.slots[2].width / 2.;
        assert_eq!(s.hit(mid, 120.), Some(2));
        s.pointer(Some((mid, 120.)));
        for _ in 0..50 {
            s.step(1. / 60., false);
        }
        assert_eq!(s.hot, Some(2));
        let r = s.slots[4];
        assert_eq!(s.hit(r.x + r.width / 2., 120.), None);
        assert_eq!(s.insertion(3., 2., Some(2)), None);
        assert_eq!(s.insertion(s.left + 1., 120., Some(2)), Some(0));
        assert_eq!(s.insertion(s.left + s.width - 1., 120., Some(2)), Some(6));
    }
    #[test]
    fn idle_background_and_duplicate_moves_do_not_restart_the_clock() {
        let mut s = Scene::default();
        assert!(!s.pointer(Some((20., 30.))));
        assert!(s.pointer(Some((390., 120.))));
        assert!(!s.pointer(Some((390., 120.))));
        assert!(s.pointer(None));
        assert!(!s.pointer(None));
    }
    #[test]
    fn rest_width_and_clicks() {
        let s = Scene::default();
        assert_eq!((s.left, s.width), (201.5, 457.));
        for (i, r) in s.slots.iter().enumerate() {
            assert_eq!(s.hit(r.x + r.width / 2., 120.), (i != 4).then_some(i));
        }
        assert_eq!(s.hit(390.5, 20.), None);
    }
    #[test]
    fn motion_keeps_visual_and_hit_together() {
        let mut s = recording(Pose::Hover);
        assert!(s.slots[2].width > 84.);
        assert_eq!(s.hot, Some(2));
        let after = recording(Pose::Return);
        assert_ne!(after.slots, s.slots);
        for (i, r) in after.slots.iter().enumerate() {
            assert_eq!(after.hit(r.x + r.width / 2., 120.), (i != 4).then_some(i));
        }
        s.pointer(None);
        for _ in 0..160 {
            s.step(1. / 60., false);
        }
        assert_eq!(s.slots, Scene::default().slots);
    }
    #[test]
    fn reduced_motion_tracks_immediately_and_stops() {
        let mut s = Scene::default();
        s.pointer(Some((390.5, 120.)));
        assert!(!s.step(1. / 60., true));
        assert_eq!(s.slots[2].width, 87.);
        s.pointer(None);
        assert!(!s.step(1. / 60., true));
        assert_eq!(s.slots, Scene::default().slots);
    }

    #[test]
    fn missing_local_executable_gets_cached_app_badge_without_changing_builtins() {
        let root = std::env::temp_dir().join(format!(
            "harbordesk-pin-art-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("missing-icon.exe");
        std::fs::write(&exe, []).unwrap();

        let program = harbor_dock_pins::Program::resolve(&exe).unwrap();
        let mut layout = Layout::default();
        let key = layout.pin(program, 0).unwrap();
        let scene = Scene::from_layout(&layout);

        assert_eq!(scene.key(0), Some(Key::Builtin(Builtin::Start)));
        assert_eq!(scene.handle(key), Some(7));
        let art = scene
            .pin_art(7)
            .expect("user app always owns cached artwork");
        assert!(art.is_badge());
        assert_eq!(scene.drag_marker, None);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn left_segment_insertion_accepts_left_pinned_zone_and_rejects_running_segment() {
        let layout = Layout::default();
        let mut scene = Scene::from_layout(&layout);
        let running = vec![RunningApp {
            key: "notepad.exe".into(),
            title: "记事本".into(),
            exe_path: PathBuf::from(r"C:\Windows\notepad.exe"),
            art: crate::pin_art::load_from_path_or_hwnd(
                std::path::Path::new(r"C:\nonexistent\test-notepad.exe"),
                0,
                "记事本",
            ),
        }];
        let windows = vec![AppWindow {
            target: WindowTarget { hwnd: 0x1234, pid: 12 },
            program: "sample.exe".into(),
            title: "Untitled".into(),
            minimized: false,
        }];
        let groups = WindowGroups::from([(running[0].key.clone(), windows)]);
        scene.sync_running(&layout, &running, &[], groups, None, 1400.0);

        let first_slot = scene.slots[scene.order[0]];
        let (idx_start, marker_start) = scene
            .left_segment_insertion(first_slot.x + 2.0, 120.0)
            .expect("left edge should map to index 0");
        assert_eq!(idx_start, 0);
        assert!(marker_start <= first_slot.x);

        let div_slot = scene.slots[4];
        let (idx_end, _) = scene
            .left_segment_insertion(div_slot.x, 120.0)
            .expect("just left of divider should map to end of left segment");
        assert_eq!(idx_end, 4);

        let run_id = *scene
            .order
            .iter()
            .find(|&&id| scene.running_hwnd(id) == Some(0x1234))
            .unwrap();
        let run_slot = scene.slots[run_id];
        assert_eq!(
            scene.left_segment_insertion(run_slot.x + run_slot.width / 2.0, 120.0),
            None
        );
        assert_eq!(scene.running_key(run_id), Some("notepad.exe"));
        assert_eq!(scene.running_insertion(first_slot.x, 120.0, run_id), None);
        let insertion = scene.running_insertion(run_slot.x + run_slot.width / 2.0, 120.0, run_id)
            .expect("middle segment accepts reordering independently from pinning");
        assert_eq!(insertion.0, 0);
        assert_eq!(scene.order[insertion.2], scene.running_divider_id.unwrap());
        let system_slot = scene.slots[5];
        assert_eq!(scene.running_insertion(system_slot.x + system_slot.width, 120.0, run_id), None);
        assert_eq!(scene.running_insertion(run_slot.x, -200.0, run_id), None);
    }
    #[test]
    fn running_insertion_bounds_segments_without_overlap() {
        let layout = Layout::default();
        let mut scene = Scene::from_layout(&layout);
        let running = vec![
            RunningApp {
                key: "app_a.exe".into(),
                title: "A".into(),
                exe_path: PathBuf::from(r"C:\Apps\a.exe"),
                art: crate::pin_art::load_from_path_or_hwnd(
                    std::path::Path::new(r"C:\nonexistent\a.exe"),
                    0,
                    "A",
                ),
            },
            RunningApp {
                key: "app_b.exe".into(),
                title: "B".into(),
                exe_path: PathBuf::from(r"C:\Apps\b.exe"),
                art: crate::pin_art::load_from_path_or_hwnd(
                    std::path::Path::new(r"C:\nonexistent\b.exe"),
                    0,
                    "B",
                ),
            },
        ];
        scene.sync_running(&layout, &running, &[], WindowGroups::new(), None, 1400.0);
        let div_center = scene.slots[4].x + scene.slots[4].width * 0.5;
        let running_ids: Vec<usize> = scene
            .order
            .iter()
            .copied()
            .filter(|&id| scene.running_key(id).is_some())
            .collect();
        assert_eq!(running_ids.len(), 2);
        assert!(scene.left_segment_insertion(div_center, 120.0).is_some());
        assert!(scene.running_insertion(div_center, 120.0, running_ids[0]).is_none());
        assert!(scene.left_segment_insertion(div_center + 1.0, 120.0).is_none());
        let (to_start, _, _) = scene
            .running_insertion(div_center + 1.0, 120.0, running_ids[1])
            .expect("right of divider 4 enters running reorder segment");
        assert_eq!(to_start, 0);
        let right_div = scene.slots[scene.running_divider_id.unwrap()];
        let right_center = right_div.x + right_div.width * 0.5;
        assert!(scene.running_insertion(right_center + 2.0, 120.0, running_ids[0]).is_none());
    }
    #[test]
    fn launch_and_window_attention_stay_visible_without_motion_or_stale_handles() {
        let layout = Layout::default();
        let mut scene = Scene::from_layout(&layout);
        let first = WindowTarget { hwnd: 321, pid: 77 };
        let second = WindowTarget { hwnd: 322, pid: 77 };
        let group = |targets: &[WindowTarget]| WindowGroups::from([(
            EDGE_GROUP.into(),
            targets.iter().copied().map(|target| AppWindow {
                target, program: "msedge.exe".into(), title: "Edge".into(), minimized: false,
            }).collect(),
        )]);
        for classic in [false, true] {
            scene.set_macos_style(classic);
            scene.sync_running(&layout, &[], &[], group(&[first, second]), classic.then_some(("废纸篓", 0)), 1400.0);
            let rest = scene.slots[2].y;
            assert!(scene.mark_launch(2, false));
            assert!(scene.notify_window(second, false));
            assert!(!scene.notify_window(second, true));
            scene.step(0.08, true);
            assert_eq!(scene.slots[2].y, rest);
            assert!(scene.launching(2) && scene.needs_attention(2));
            assert!(!scene.acknowledge_window(first.hwnd));
            assert!(scene.clear_launch() && scene.acknowledge_window(second.hwnd));
            assert!(scene.notify_window(second, true));
            scene.step(0.04, false);
            assert!(scene.slots[2].y < rest);
            scene.sync_running(&layout, &[], &[], group(&[second]), classic.then_some(("废纸篓", 0)), 1024.0);
            assert!(scene.needs_attention(2));
            scene.update_windows(group(&[WindowTarget { pid: 78, ..second }]));
            assert!(!scene.needs_attention(2));
            assert!(!scene.notify_window(second, true));
        }
    }

    #[test]
    fn press_and_bounce_lift_then_settle_cleanly() {
        let mut scene = Scene::default();
        let rest_y = scene.slots[2].y;
        assert!(scene.set_pressed(Some(2)));
        for _ in 0..8 {
            scene.step(1.0 / 60.0, false);
        }
        assert!(scene.slots[2].y > rest_y + 1.5);
        scene.set_pressed(None);
        assert!(scene.trigger_bounce(2));
        let mut lifted = false;
        for _ in 0..45 {
            scene.step(1.0 / 60.0, false);
            if scene.slots[2].y < rest_y - 5.0 {
                lifted = true;
            }
        }
        assert!(lifted);
        assert!((scene.slots[2].y - rest_y).abs() < 0.05);
    }
    #[test]
    fn drag_gap_opens_smoothly_and_closes_back_to_rest_width() {
        let mut scene = Scene::default();
        let rest_w = scene.width;
        let gap_pos = scene.left_segment_gap_order_pos(2);
        assert!(scene.set_drag_gap(Some(1), Some(gap_pos)));
        for _ in 0..30 {
            scene.step(1.0 / 60.0, false);
        }
        assert!(scene.width > rest_w + 18.0);
        assert!(scene.drag_marker.is_some());
        scene.set_drag_gap(None, None);
        assert_eq!(scene.drag_marker, None);
        for _ in 0..45 {
            scene.step(1.0 / 60.0, false);
        }
        assert!((scene.width - rest_w).abs() < 0.2);
    }
    #[test]
    fn running_drag_marker_and_slot_never_oscillate_while_gap_opens() {
        let layout = Layout::default();
        let mut scene = Scene::from_layout(&layout);
        let running = vec![
            RunningApp {
                key: "app_a.exe".into(),
                title: "A".into(),
                exe_path: PathBuf::from(r"C:\Apps\a.exe"),
                art: crate::pin_art::load_from_path_or_hwnd(
                    std::path::Path::new(r"C:\nonexistent\a.exe"),
                    0,
                    "A",
                ),
            },
            RunningApp {
                key: "app_b.exe".into(),
                title: "B".into(),
                exe_path: PathBuf::from(r"C:\Apps\b.exe"),
                art: crate::pin_art::load_from_path_or_hwnd(
                    std::path::Path::new(r"C:\nonexistent\b.exe"),
                    0,
                    "B",
                ),
            },
            RunningApp {
                key: "app_c.exe".into(),
                title: "C".into(),
                exe_path: PathBuf::from(r"C:\Apps\c.exe"),
                art: crate::pin_art::load_from_path_or_hwnd(
                    std::path::Path::new(r"C:\nonexistent\c.exe"),
                    0,
                    "C",
                ),
            },
        ];
        scene.sync_running(&layout, &running, &[], WindowGroups::new(), None, 1400.0);
        let running_ids: Vec<usize> = scene
            .order
            .iter()
            .copied()
            .filter(|&id| scene.running_key(id).is_some())
            .collect();
        let dragged = running_ids[1];
        let probe_x = scene.slots[running_ids[0]].x + scene.slots[running_ids[0]].width * 0.5 + 2.0;
        let (initial_idx, _, initial_pos) = scene
            .running_insertion(probe_x, 120.0, dragged)
            .expect("probe inside running segment");
        assert!(scene.set_drag_gap(Some(dragged), Some(initial_pos)));
        let mut prev_marker = scene.drag_marker.expect("marker ready immediately");
        let mut direction_flips = 0usize;
        let mut prev_delta = 0.0f32;
        for _ in 0..40 {
            scene.step(1.0 / 60.0, false);
            let (idx, _, gap_pos) = scene
                .running_insertion(probe_x, 120.0, dragged)
                .expect("slot stays stable during gap opening");
            assert_eq!(idx, initial_idx);
            assert_eq!(gap_pos, initial_pos);
            assert!(!scene.set_drag_gap(Some(dragged), Some(gap_pos)));
            let next_marker = scene.drag_marker.expect("marker stays present");
            let delta = next_marker - prev_marker;
            if delta.abs() > 0.25 && prev_delta.abs() > 0.25 && delta.signum() != prev_delta.signum() {
                direction_flips += 1;
            }
            if delta.abs() > 0.25 {
                prev_delta = delta;
            }
            prev_marker = next_marker;
        }
        assert!(direction_flips <= 1, "marker oscillated {direction_flips} times");
    }
    #[test]
    fn macos_style_uses_compact_shelf_geometry_and_restores_fusion_cleanly() {
        let mut scene = Scene::default();
        let fusion_width = scene.width;
        let fusion_sf = scene.surface(96);
        let fusion_icon = scene.slots[0].width;
        assert_eq!(scene.name(0), "开始");

        scene.set_macos_style(true);
        let mac_sf = scene.surface(96);
        assert!(scene.width < fusion_width - 40.0);
        assert!((scene.slots[0].width - 46.0).abs() < 0.01);
        assert!(scene.slots[0].width < fusion_icon);
        assert_eq!(mac_sf.bounds[3] - mac_sf.bounds[1], 64);
        assert_eq!(scene.name(0), "访达");
        assert_eq!(scene.name(1), "系统设置");
        assert_eq!(scene.name(3), "音乐");
        let mid = scene.slots[2].x + scene.slots[2].width * 0.5;
        assert_eq!(scene.hit(mid, scene.slots[2].y + 10.0), Some(2));

        scene.set_macos_style(false);
        assert!((scene.width - fusion_width).abs() < 0.01);
        assert_eq!(scene.surface(96).bounds, fusion_sf.bounds);
        assert_eq!(scene.name(0), "开始");
    }
    #[test]
    fn recycle_bin_follows_tray_in_both_styles_and_is_not_a_pin() {
        let layout = Layout::default();
        let mut scene = Scene::from_layout(&layout);
        for (classic, label) in [(true, "废纸篓"), (false, "回收站")] {
            scene.set_macos_style(classic);
            for count in [3, 0] {
                scene.sync_running(&layout, &[], &[], WindowGroups::new(), Some((label, count)), 1400.0);
                let last = *scene.order.last().unwrap();
                assert!(scene.is_tray(scene.order[scene.order.len() - 2]));
                assert!(scene.is_trash(last));
                assert!(!scene.is_layout_item(last) && !scene.is_recent(last));
                assert_eq!(scene.trash_count, count);
                let title = if count > 0 { format!("{label} (3)") } else { label.to_owned() };
                assert_eq!(scene.name(last), title);
            }
            scene.sync_running(&layout, &[], &[], WindowGroups::new(), None, 1400.0);
            assert!(scene.order.iter().all(|&slot| !scene.is_trash(slot)));
            assert!(scene.is_tray(*scene.order.last().unwrap()));
        }
    }
    #[test]
    fn smooth_hides_duplicate_launcher_controls_and_center_tray_then_restores_them() {
        let layout = Layout::default();
        let mut scene = Scene::from_layout(&layout);
        scene.sync_running(&layout, &[], &[], WindowGroups::new(), Some(("回收站", 2)), 1400.0);
        assert!(scene.order.contains(&5));
        assert!(scene.order.contains(&6));
        assert!(scene.tray_id.is_some_and(|id| scene.order.contains(&id)));

        scene.set_style(DockStyle::Smooth);
        assert!(!scene.order.contains(&5));
        assert!(!scene.order.contains(&6));
        assert!(scene.tray_id.is_none_or(|id| !scene.order.contains(&id)));
        assert!(scene.keys.len() >= 7);

        scene.sync_running(&layout, &[], &[], WindowGroups::new(), Some(("回收站", 2)), 1400.0);
        assert!(!scene.order.contains(&5));
        assert!(!scene.order.contains(&6));
        assert!(scene.tray_id.is_none());
        assert!(scene.trash_id.is_some_and(|id| scene.order.last() == Some(&id)));

        scene.set_style(DockStyle::Fusion);
        assert!(scene.order.contains(&5));
        assert!(scene.order.contains(&6));
        scene.sync_running(&layout, &[], &[], WindowGroups::new(), None, 1400.0);
        assert!(scene.tray_id.is_some_and(|id| scene.order.contains(&id)));
    }
}
