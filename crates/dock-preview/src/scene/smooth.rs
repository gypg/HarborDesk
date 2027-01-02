mod capsule;
pub(crate) use capsule::{Capsule, Card, Choice};
use super::{Rect, Scene, WIDTH};
use crate::pin_art::PinArt;
use harbor_app_preferences::smooth_layout::{Order, Section};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Zone {
    Launcher,
    Search,
    Overview,
    Tray,
    Favorite(usize),
    Overflow(usize),
    Activity,
    Controls,
}

pub(crate) struct Areas {
    pub islands: [Rect; 3],
    pub buttons: [(Zone, Rect); 6],
    pub can_expand: bool,
    pins: [Option<(Zone, Rect)>; VISIBLE + 1],
}

impl Areas {
    pub(crate) fn all(&self) -> impl Iterator<Item = (Zone, Rect)> + '_ {
        self.buttons.iter().copied().chain(self.pins.iter().flatten().copied())
    }

    fn hit(&self, along: f32, depth: f32) -> Option<Zone> {
        self.all().find_map(|(zone, area)| {
            ((area.x..area.x + area.width).contains(&along)
                && (area.y..area.y + area.height).contains(&depth))
            .then_some(zone)
        })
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
        (width + 2. * self.right_wing() + CLEARANCE).min(self.smooth_span())
    }

    pub(super) fn fit_smooth(&mut self, width: f32) -> f32 {
        let span = self.smooth_span();
        let requested = if self.strip.size.length == 0 {
            if self.strip.span > 0. { span - 32. } else { span }
        } else {
            self.strip.requested_length()
        };
        self.canvas_width = requested.max(self.smooth_minimum(width)).min(span);
        self.canvas_width - 2. * self.right_wing() - CLEARANCE
    }

    pub(crate) fn set_section_order(&mut self, order: Order) {
        self.section_order = order;
        if self.smooth.is_some() {
            self.capsule = Capsule::default();
            self.pointer(None);
            self.layout();
        }
    }

    pub(super) fn smooth_apps_left(&self, width: f32) -> f32 {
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

    pub(crate) fn check_capsule_space(&mut self) {
        if (self.capsule.open() || self.capsule.phase() > 0.)
            && !self.smooth_areas().is_some_and(|areas| areas.can_expand)
        {
            self.capsule = Capsule::default();
        }
    }

    fn areas_with_pins(&self, count: usize) -> Areas {
        let left_w = self.left_wing();
        let base = self.right_wing();
        let cell = (3200. / self.strip.size.scale.max(1) as f32).clamp(32., 48.);
        let app_rest = self.rest_width();
        let spare = ((self.canvas_width - app_rest - CLEARANCE) * 0.5 - base).max(0.);
        let capacity = ((spare + (base - 164.).max(0.)) / cell).floor() as usize;
        let slots = count.min(capacity).min(VISIBLE + 1);
        let shown = if count > slots || count > VISIBLE { slots.saturating_sub(1) } else { slots };
        let extra = slots as f32 * cell;
        let tray_w = 28.;
        let controls_w = 34.;
        let right_rest = base + spare.min(extra);
        let compact = (right_rest - tray_w - controls_w - 12. - extra).max(1.);
        let available = compact + (spare - extra).max(0.);
        let can_expand = available >= 134.;
        let phase = if can_expand { self.capsule.phase() } else { 0. };
        let growth = (available.min(260.) - compact) * phase;
        let right_w = right_rest + growth;
        let outer = self.plate();
        let start = Rect {
            x: self.wing_left(Section::Tools, left_w, app_rest, base + spare),
            width: left_w,
            ..outer
        };
        let apps = Rect { x: self.left, width: self.width, ..outer };
        let end = Rect {
            x: self.wing_left(Section::Status, right_w, app_rest, base + spare),
            width: right_w,
            ..outer
        };
        let step = (left_w - 12.) / 3.;
        let tool = |index: f32| Rect { x: start.x + 6. + index * step, width: step, ..start };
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
        Areas {
            islands: [start, apps, end],
            pins,
            can_expand,
            buttons: [
                (Zone::Launcher, tool(0.)),
                (Zone::Search, tool(1.)),
                (Zone::Overview, tool(2.)),
                (Zone::Tray, tray),
                (Zone::Activity, message),
                (Zone::Controls, controls),
            ],
        }
    }

    pub(crate) fn smooth_hit(&self, along: f32, depth: f32) -> Option<Zone> {
        self.smooth_areas()?.hit(along, depth)
    }

    pub(crate) fn card_at(&self, view: crate::chrome::View, horizontal: i32, vertical: i32) -> Option<Choice> {
        self.capsule.ready()?;
        let message = self.smooth_areas()?.buttons[4].1;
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
    use harbor_dock_core::reflection::Edge;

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
