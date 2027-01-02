mod capsule;
pub(super) mod custom;
mod layout_paint;
#[cfg(test)]
mod layout_scene_tests;
pub(crate) mod layout_tween;
mod modules;
pub(crate) mod plates;
pub(crate) mod progress;
#[cfg(test)]
mod progress_scene_tests;
pub(crate) use capsule::{Capsule, Card, Choice};
use super::{Rect, Scene, WIDTH};
use crate::chrome::View;
use crate::pin_art::PinArt;
use harbor_app_preferences::smooth_layout::{Item, Module, Order, Section};
#[cfg(test)]
use harbor_app_preferences::smooth_layout::DEFAULT_ITEMS;
use harbor_dock_pins::Program;
use harbor_studio::tray_popup::favorites::Favorite;

pub(crate) struct Pin {
    pub favorite: Favorite,
    pub artwork: Option<(Program, PinArt)>,
    pub glyph: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StatusKind {
    #[default]
    Idle,
    Media,
    Download,
    Focus,
    Alert,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Status {
    pub kind: StatusKind,
    pub text: String,
    pub short: String,
    pub progress: Option<u8>,
    pub active: bool,
    pub beat: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Readings {
    pub clock: String,
    pub weather: String,
    pub cpu: String,
    pub memory: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Zone {
    Edit,
    Launcher,
    Search,
    Overview,
    Tray,
    Favorite(usize),
    Overflow(usize),
    Activity,
    Controls,
    Apps,
    Clock,
    Weather,
    Resources,
    Wallpaper,
    Desktops,
    More,
}

pub(crate) struct Areas {
    pub islands: [Rect; 3],
    pub buttons: [(Zone, Rect); 6],
    pub can_expand: bool,
    pub entry: Option<Rect>,
    extra: [Option<(Zone, Rect)>; 7],
    pins: [Option<(Zone, Rect)>; VISIBLE + 1],
}

impl Areas {
    pub(crate) fn all(&self) -> impl Iterator<Item = (Zone, Rect)> + '_ {
        self.buttons.iter().copied().filter(|(_, area)| area.width > 0.)
            .chain(self.extra.iter().flatten().copied())
            .chain(self.pins.iter().flatten().copied())
    }

    #[cfg(test)]
    fn hit(&self, along: f32, depth: f32) -> Option<Zone> {
        plates::geometry(self, false).target_at(along, depth)
    }
}

pub(crate) const VISIBLE: usize = 4;
const CLEARANCE: f32 = 84.;

impl Scene {
    fn smooth_span(&self) -> f32 {
        if self.strip.span > 0. { self.strip.span } else { WIDTH as f32 }
    }

    fn left_wing(&self) -> f32 {
        (self.smooth_span() * 0.14).clamp(104., 138.).min(self.smooth_span() * 0.20)
    }

    fn right_wing(&self) -> f32 {
        (self.smooth_span() * 0.22).clamp(164., 236.).min(self.smooth_span() * 0.28)
    }

    pub(super) fn smooth_minimum(&self, width: f32) -> f32 {
        if !custom::uses_legacy_geometry(&self.smooth_items) {
            return self.smooth_span().min(56.);
        }
        (width + 2. * self.right_wing() + CLEARANCE).min(self.smooth_span())
    }

    pub(super) fn fit_smooth(&mut self, width: f32, fixed: f32) -> f32 {
        let span = self.smooth_span();
        let requested = if self.strip.size.length == 0 {
            if self.strip.span > 0. { span - 32. } else { span }
        } else {
            self.strip.requested_length()
        };
        self.canvas_width = requested.max(self.smooth_minimum(width)).min(span);
        self.custom = None;
        if !custom::uses_legacy_geometry(&self.smooth_items) {
            return self.fit_modules(width, fixed);
        }
        self.canvas_width - 2. * self.right_wing() - CLEARANCE
    }

    #[cfg(test)]
    pub(crate) fn set_section_order(&mut self, order: Order) {
        self.set_smooth_layout(order, Vec::new(), DEFAULT_ITEMS.to_vec());
    }

    pub(crate) fn set_smooth_layout(&mut self, order: Order, hidden: Vec<Module>, items: Vec<Item>) {
        self.section_order = order;
        self.hidden_modules = hidden;
        self.smooth_items = items;
        if self.smooth.is_some() {
            self.capsule = Capsule::default();
            self.pin_revision = self.pin_revision.wrapping_add(1);
            self.pointer(None);
            self.fit_contents(self.canvas_width);
            self.layout();
        }
    }

    pub(crate) fn shows_module(&self, module: Module) -> bool {
        self.smooth.is_some() && self.smooth_items.iter().any(|item| item.module == module)
            && !self.hidden_modules.contains(&module)
    }

    pub(crate) fn apps_visible(&self) -> bool {
        if let Some(layout) = &self.custom {
            return matches!(layout.apps_frame(self.width, self.width), custom::AppsFrame::Slots { .. });
        }
        self.smooth.is_none() || self.shows_module(Module::Apps)
    }

    pub(super) fn in_app_lane(&self, along: f32) -> bool {
        if let Some(layout) = &self.custom {
            return matches!(layout.apps_frame(self.width, self.width),
                custom::AppsFrame::Slots { lane, .. } if (lane.along..lane.end()).contains(&along));
        }
        self.apps_visible()
    }

    pub(super) fn smooth_apps_left(&self, width: f32, resting: bool) -> f32 {
        if let Some(layout) = &self.custom {
            return match layout.apps_frame(width, self.width) {
                custom::AppsFrame::Slots { rest_start, live_start, .. } => {
                    if resting { rest_start } else { live_start }
                }
                _ => 0.,
            };
        }
        let spare = (self.canvas_width - width).max(0.);
        match self.section_order {
            [Section::Apps, ..] => 0.,
            [.., Section::Apps] => spare,
            _ => spare * 0.5,
        }
    }

    fn wing_left(&self, section: Section, width: f32, app_rest: f32, status_limit: f32) -> f32 {
        let [first, _, last] = self.section_order;
        let span = (self.canvas_width - width).max(0.);
        if first == section {
            return 0.;
        }
        if last == section {
            return span;
        }
        let reserve = |wing| match wing {
            Section::Apps => app_rest + CLEARANCE - 12.,
            Section::Tools => self.left_wing() + 12.,
            Section::Status => status_limit + 12.,
        };
        (span * 0.5).max(reserve(first)).min(span - reserve(last)).max(0.)
    }

    pub(crate) fn smooth_areas(&self) -> Option<Areas> {
        self.smooth.as_ref()?;
        Some(self.areas_with_pins(self.smooth_pins.len()))
    }

    pub(crate) fn smooth_progress_rail(&self, view: View) -> Option<(progress::Surface, progress::Rail, u8)> {
        let status = self.smooth.as_ref()?;
        let expanded = self.capsule.phase() > 0.;
        let percent = if expanded {
            self.capsule.ready()?.progress?
        } else {
            if !status.active { return None; }
            status.progress?
        };
        let areas = self.smooth_areas()?;
        let (_, area) = areas.all().find(|(zone, _)| *zone == Zone::Activity)?;
        if expanded {
            let panel = self.capsule.panel(view, area);
            let rail = progress::Rail::card([
                panel.x, panel.y, panel.x + panel.width, panel.y + panel.height,
            ]);
            Some((progress::Surface::Card, rail, percent))
        } else {
            let bounds = view.dip_rect(area.x, area.y, area.x + area.width, area.y + area.height);
            let vertical = matches!(view.dock_edge,
                harbor_dock_core::reflection::Edge::Left | harbor_dock_core::reflection::Edge::Right);
            Some((progress::Surface::Compact, progress::Rail::compact(bounds, vertical), percent))
        }
    }

    pub(crate) fn check_capsule_space(&mut self) {
        if (self.capsule.open() || self.capsule.phase() > 0.)
            && !self.smooth_areas().is_some_and(|areas| areas.can_expand)
        {
            self.capsule = Capsule::default();
        }
    }

    fn areas_with_pins(&self, count: usize) -> Areas {
        if let Some(layout) = &self.custom {
            return self.module_areas(layout, count);
        }
        let step = (self.left_wing() - 12.) / 3.;
        let tools = [Module::Launcher, Module::Search, Module::Overview];
        let visible_tools = tools.iter().filter(|module| self.shows_module(**module)).count();
        let left_w = if visible_tools == 0 { 0. } else { 12. + step * visible_tools as f32 };
        let tray_w = if self.shows_module(Module::Tray) { 28. } else { 0. };
        let count = if tray_w > 0. { count } else { 0 };
        let controls_w = if self.shows_module(Module::Controls) { 34. } else { 0. };
        let activity = self.shows_module(Module::Activity);
        let base = self.right_wing();
        let cell = (3200. / self.strip.size.scale.max(1) as f32).clamp(32., 48.);
        let app_rest = self.rest_width();
        let spare = ((self.canvas_width - app_rest - CLEARANCE) * 0.5 - base).max(0.);
        let capacity = ((spare + (base - 164.).max(0.)) / cell).floor() as usize;
        let slots = count.min(capacity).min(VISIBLE + 1);
        let shown = if count > slots || count > VISIBLE { slots.saturating_sub(1) } else { slots };
        let extra = slots as f32 * cell;
        let fixed = tray_w + controls_w + extra;
        let compact = if activity { (base + spare.min(extra) - fixed - 12.).max(1.) } else { 0. };
        let right_rest = if fixed + compact > 0. { fixed + compact + 12. } else { 0. };
        let available = compact + (spare - extra).max(0.);
        let can_expand = activity && available >= 134.;
        let phase = if can_expand { self.capsule.phase() } else { 0. };
        let growth = (available.min(260.) - compact) * phase;
        let right_w = right_rest + growth;
        let outer = self.plate();
        let start = Rect {
            x: self.wing_left(Section::Tools, left_w, app_rest, base + spare),
            width: left_w,
            ..outer
        };
        let apps = Rect { x: self.left, width: if self.apps_visible() { self.width } else { 0. }, ..outer };
        let end = Rect {
            x: self.wing_left(Section::Status, right_w, app_rest, base + spare),
            width: right_w,
            ..outer
        };
        let mut cursor = start.x + 6.;
        let mut tool = |module| {
            let width = if self.shows_module(module) { step } else { 0. };
            let area = Rect { x: cursor, width, ..start };
            cursor += width;
            area
        };
        let message_w = compact + growth;
        let tray = Rect { x: end.x + 6., width: tray_w, ..end };
        let pins = std::array::from_fn(|index| {
            if index >= slots { return None; }
            let zone = if index < shown { Zone::Favorite(index) } else { Zone::Overflow(count - shown) };
            Some((zone, Rect { x: tray.x + tray_w + cell * index as f32, width: cell, ..end }))
        });
        let depth = (138. - end.height) * phase;
        let message = Rect {
            x: end.x + 6. + tray_w + extra,
            y: end.y - depth,
            width: message_w,
            height: end.height + depth,
        };
        let controls = Rect { x: message.x + message_w, width: controls_w, ..end };
        let mut areas = Areas {
            islands: [start, apps, end],
            entry: None,
            extra: [None; 7],
            pins,
            can_expand,
            buttons: [
                (Zone::Launcher, tool(Module::Launcher)),
                (Zone::Search, tool(Module::Search)),
                (Zone::Overview, tool(Module::Overview)),
                (Zone::Tray, tray),
                (Zone::Activity, message),
                (Zone::Controls, controls),
            ],
        };
        if areas.islands.iter().all(|area| area.width == 0.) {
            let width = self.canvas_width.min(56.);
            let edit = Rect { x: (self.canvas_width - width) * 0.5, width, ..outer };
            areas.islands[0] = edit;
            areas.buttons[0] = (Zone::Edit, edit);
        }
        areas
    }

    pub(crate) fn smooth_hit(&self, along: f32, depth: f32) -> Option<Zone> {
        let areas = self.smooth_areas()?;
        match plates::geometry(&areas, self.smooth_joined).hit(along, depth) {
            plates::Hit::Target(zone) => Some(zone),
            plates::Hit::Background | plates::Hit::Outside => None,
        }
    }

    pub(crate) fn card_at(&self, view: crate::chrome::View, horizontal: i32, vertical: i32) -> Option<Choice> {
        self.capsule.ready()?;
        let (_, message) = self.smooth_areas()?.all().find(|(zone, _)| *zone == Zone::Activity)?;
        self.capsule.hit(view, message, horizontal, vertical)
    }
}

#[cfg(test)]
fn permutations() -> [Order; 6] {
    use Section::{Apps, Status, Tools};
    [
        [Tools, Apps, Status],
        [Tools, Status, Apps],
        [Apps, Tools, Status],
        [Apps, Status, Tools],
        [Status, Tools, Apps],
        [Status, Apps, Tools],
    ]
}

#[cfg(test)]
impl Areas {
    fn check_order(&self, scene: &Scene) {
        let ordered = scene.section_order.map(|section| match section {
            Section::Tools => self.islands[0],
            Section::Apps => self.islands[1],
            Section::Status => self.islands[2],
        });
        assert!(ordered[0].x.abs() < 0.01);
        assert!((ordered[2].x + ordered[2].width - scene.canvas_width).abs() < 0.01);
        assert!(ordered.windows(2).all(|pair| pair[0].x + pair[0].width < pair[1].x));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::View;
    use crate::scene::sizing::Strip;
    use harbor_app_preferences::shell_state::{DockSize, DockStyle};
    use harbor_app_preferences::smooth_layout::BUILTIN_MODULES;
    use harbor_dock_core::reflection::Edge;

    #[test]
    fn visibility_filters_paint_inputs_and_hits_together_for_every_order() {
        for (span, scale) in [(615., 140), (860., 100), (1920., 50)] {
            let mut scene = Scene::default();
            scene.set_style(DockStyle::Smooth);
            scene.fit_strip(Strip { size: DockSize { scale, length: 0, thickness: 100 }, span });
            let pinned = scene.order.clone();
            for order in permutations() {
                for mask in 0..(1 << DEFAULT_ITEMS.len()) {
                    let hidden = DEFAULT_ITEMS.iter().enumerate()
                        .filter_map(|(index, item)| (mask & (1 << index) != 0).then_some(item.module))
                        .collect();
                    scene.set_smooth_layout(order, hidden, DEFAULT_ITEMS.to_vec());
                    let first = scene.slots[pinned[0]];
                    let along = first.x + first.width * 0.5;
                    let depth = first.y + first.height * 0.5;
                    assert_eq!(scene.hit(along, depth).is_some(), scene.apps_visible());
                    assert_eq!(scene.insertion(along, depth, None).is_some(), scene.apps_visible());
                    scene.pointer(Some((along, depth)));
                    assert_eq!(scene.hot.is_some(), scene.apps_visible());
                    for count in [0, 24] {
                        let areas = scene.areas_with_pins(count);
                        let visible = |zone| areas.all().any(|(candidate, _)| candidate == zone);
                        for (zone, module) in [
                            (Zone::Launcher, Module::Launcher), (Zone::Search, Module::Search),
                            (Zone::Overview, Module::Overview), (Zone::Tray, Module::Tray),
                            (Zone::Activity, Module::Activity), (Zone::Controls, Module::Controls),
                        ] {
                            assert_eq!(visible(zone), !scene.hidden_modules.contains(&module));
                        }
                        assert_eq!(visible(Zone::Edit), mask == 127);
                        assert_eq!(areas.islands[1].width > 0., scene.apps_visible());
                        assert!(visible(Zone::Tray) || areas.pins.iter().all(Option::is_none));
                        assert!(visible(Zone::Activity) || !areas.can_expand);
                        for (zone, area) in areas.all() {
                            let center = area.x + area.width * 0.5;
                            let middle = area.y + area.height * 0.5;
                            assert_eq!(areas.hit(center, middle), Some(zone));
                            assert_eq!(scene.hit(center, middle), None);
                            assert!(area.x >= 0. && area.x + area.width <= scene.canvas_width + 0.01);
                        }
                    }
                    assert_eq!(scene.order, pinned);
                }
            }
        }
    }

    #[test]
    fn hiding_every_module_keeps_only_an_edit_target_and_leaves_other_styles_alone() {
        let mut scene = Scene::default();
        scene.set_style(DockStyle::Smooth);
        scene.set_smooth_layout(permutations()[2], BUILTIN_MODULES.to_vec(), DEFAULT_ITEMS.to_vec());
        for style in [DockStyle::Classic, DockStyle::Fusion] {
            scene.set_style(style);
            assert!(scene.apps_visible());
            assert!(scene.smooth_areas().is_none());
            scene.set_style(DockStyle::Smooth);
            let areas = scene.areas_with_pins(24);
            assert_eq!(areas.all().map(|(zone, _)| zone).collect::<Vec<_>>(), [Zone::Edit]);
            assert_eq!(areas.islands.iter().filter(|area| area.width > 0.).count(), 1);
            assert!(!scene.apps_visible());
        }
    }

    #[test]
    fn moving_sections_keeps_app_targets_and_insertion_aligned() {
        for order in permutations() {
            for span in [615., 860., 1920.] {
                for scale in [50, 100, 140] {
                    let mut scene = Scene::default();
                    scene.set_style(DockStyle::Smooth);
                    scene.fit_strip(Strip { size: DockSize { scale, length: 0, thickness: 100 }, span });
                    scene.set_section_order(order);
                    let first = scene.order[0];
                    let icon = scene.slots[first];
                    let depth = icon.y + icon.height * 0.5;
                    let center = icon.x + icon.width * 0.5;
                    assert_eq!(scene.hit(center, depth), Some(first));
                    assert_eq!(scene.insertion(icon.x, depth, None), Some(0));
                    assert_eq!(scene.insertion(icon.x + icon.width, depth, None), Some(1));
                    scene.pointer(Some((center, depth)));
                    scene.drag_gap_pos = Some(1);
                    scene.drag_gap_open.value = 1.25;
                    for _ in 0..20 {
                        scene.step(1. / 60., false);
                        for count in [0, 4, 24] {
                            let areas = scene.areas_with_pins(count);
                            areas.check_order(&scene);
                            for (zone, area) in areas.all() {
                                let along = area.x + area.width * 0.5;
                                let vertical = area.y + area.height * 0.5;
                                assert_eq!(areas.hit(along, vertical), Some(zone));
                                assert_eq!(scene.hit(along, vertical), None);
                            }
                        }
                    }
                    scene.set_style(DockStyle::Classic);
                    scene.set_style(DockStyle::Fusion);
                    scene.set_style(DockStyle::Smooth);
                    assert_eq!(scene.section_order, order);
                    scene.smooth_areas().unwrap().check_order(&scene);
                }
            }
        }
    }

    #[test]
    fn favorites_use_spare_space_without_crossing_apps_or_moving_on_hover() {
        for span in [615., 860., 1920., 3840.] {
            for length in [0, 25, 80, 100] {
                for scale in [50, 70, 100, 140] {
                    for count in [0, 1, 4, 5, 24] {
                        let mut scene = Scene::default();
                        scene.set_style(DockStyle::Smooth);
                        scene.fit_strip(Strip { size: DockSize { scale, length, thickness: 70 }, span });
                        let areas = scene.areas_with_pins(count);
                        let visible = areas.pins.iter().flatten().filter(|(zone, _)| matches!(zone, Zone::Favorite(_))).count();
                        let overflow = areas.pins.iter().flatten().find_map(|(zone, _)| match zone {
                            Zone::Overflow(total) => Some(*total),
                            _ => None,
                        });
                        assert!(visible <= VISIBLE);
                        if visible > 0 || overflow.is_some() {
                            assert_eq!(visible + overflow.unwrap_or_default(), count);
                        }
                        if span >= 1920. && length != 25 {
                            assert_eq!(visible, count.min(VISIBLE));
                        }
                        let controls: Vec<_> = areas.all().collect();
                        assert!(controls.iter().any(|(zone, _)| *zone == Zone::Tray));
                        for (position, (zone, area)) in controls.iter().enumerate() {
                            for (_, other) in &controls[position + 1..] {
                                assert!(area.x + area.width <= other.x + 0.01 || other.x + other.width <= area.x + 0.01);
                            }
                            for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
                                let factor = scale as f32 / 100.;
                                let pixels = (scene.canvas_width * factor).round() as i32;
                                let depth = (200. * factor).round() as i32;
                                let (width, height) = if matches!(edge, Edge::Top | Edge::Bottom) { (pixels, depth) } else { (depth, pixels) };
                                let view = View::strip_on_width(width, height, edge, scene.canvas_width);
                                let physical = view.rect(area.x, area.y, area.x + area.width, area.y + area.height);
                                let (along, depth) = view.pos((physical.left + physical.right) / 2, (physical.top + physical.bottom) / 2);
                                assert_eq!(areas.hit(along, depth), Some(*zone));
                                assert_eq!(scene.hit(along, depth), None);
                            }
                        }
                        let app = scene.slots[2];
                        scene.pointer(Some((app.x + app.width / 2., app.y + app.height / 2.)));
                        scene.drag_gap_pos = Some(2);
                        scene.drag_gap_open.value = 1.25;
                        for _ in 0..24 {
                            scene.step(1. / 60., false);
                            let [left, apps, right] = scene.areas_with_pins(count).islands;
                            assert!(left.x + left.width < apps.x && apps.x + apps.width < right.x);
                            assert_eq!(right.x, areas.islands[2].x);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn islands_and_hit_targets_survive_rotation_hover_and_status_changes() {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            for (span, length, thickness, scale) in [(615., 25, 70, 140), (860., 80, 100, 100), (1920., 0, 150, 70), (3840., 0, 70, 50)] {
                let mut scene = Scene::default();
                scene.set_style(DockStyle::Smooth);
                scene.fit_strip(Strip { size: DockSize { scale, length, thickness }, span });
                let factor = scale as f32 / 100.;
                let pixels = (scene.canvas_width * factor).round() as i32;
                let depth = (200. * factor).round() as i32;
                let (width, height) = if matches!(edge, Edge::Top | Edge::Bottom) { (pixels, depth) } else { (depth, pixels) };
                let view = View::strip_on_width(width, height, edge, scene.canvas_width);
                for (zone, area) in scene.smooth_areas().unwrap().buttons {
                    let physical = view.rect(area.x, area.y, area.x + area.width, area.y + area.height);
                    let (along, depth) = view.pos((physical.left + physical.right) / 2, (physical.top + physical.bottom) / 2);
                    assert_eq!(scene.smooth_hit(along, depth), Some(zone));
                    assert_eq!(scene.hit(along, depth), None);
                }
                let before = scene.smooth_areas().unwrap().islands;
                let slot = scene.slots[2];
                scene.pointer(Some((slot.x + slot.width / 2., slot.y + slot.height / 2.)));
                scene.smooth.as_mut().unwrap().text = "下载壁纸 36%".into();
                for _ in 0..36 {
                    scene.step(1. / 60., false);
                    let [left, center, right] = scene.smooth_areas().unwrap().islands;
                    assert!(left.x + left.width < center.x && center.x + center.width < right.x);
                    assert!(right.x + right.width <= span + 0.1);
                    assert_eq!(before[2].x, right.x);
                }
                scene.set_style(DockStyle::Fusion);
                assert!(scene.smooth_areas().is_none());
            }
        }
    }
}
