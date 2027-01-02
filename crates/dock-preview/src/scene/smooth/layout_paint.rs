use super::layout_tween::{Map, Node};
use super::plates::{self, INSET};
use super::{Areas, Scene, Zone};
use crate::chrome::View;
use harbor_dock_core::reflection::Edge;
use harbor_dock_core::Rect;

fn view_map(view: View) -> Map {
    let scale = view.dpi as f32 / 96.0;
    Map {
        scale: 1.0,
        origin: [view.ox as f32 / scale, view.oy as f32 / scale],
        edge: if view.edge {
            view.dock_edge
        } else {
            Edge::Bottom
        },
        edge_dock: view.edge,
    }
}

fn resize(area: Rect, inset: f32) -> Rect {
    Rect {
        x: area.x + inset,
        y: area.y + inset,
        width: area.width - inset * 2.,
        height: area.height - inset * 2.,
    }
}

fn legacy_entry(areas: &Areas) -> bool {
    areas.entry.is_none() && areas.all().any(|(zone, _)| zone == Zone::Edit)
}

impl Scene {
    pub(crate) fn smooth_layout_targets(&self, view: View) -> Option<[Option<Rect>; 5]> {
        let areas = self.smooth_areas()?;
        let entry = legacy_entry(&areas);
        let activity = (self.capsule.phase() > 0.0)
            .then(|| areas.all().find(|(zone, _)| *zone == Zone::Activity))
            .flatten()
            .map(|(_, area)| view_map(view).logical(self.capsule.panel(view, area)));
        if self.smooth_joined {
            let band = plates::geometry(&areas, true).backgrounds().next().map(|plate| plate.bounds);
            return Some([band, None, None, None, activity]);
        }
        Some([
            (!entry).then(|| resize(areas.islands[0], INSET)),
            Some(resize(areas.islands[1], INSET)),
            Some(resize(areas.islands[2], INSET)),
            areas
                .entry
                .or_else(|| entry.then_some(areas.islands[0]))
                .map(|area| resize(area, INSET)),
            activity,
        ])
    }

    pub(crate) fn smooth_paint_areas(&self) -> Option<Areas> {
        let mut areas = self.smooth_areas()?;
        self.position_glass(&mut areas);
        Some(areas)
    }

    pub(crate) fn position_glass(&self, areas: &mut Areas) {
        if !self.smooth_layout_tween.moving() {
            return;
        }
        let visual = |node, area| {
            let pose = self.smooth_layout_tween.rect(node, resize(area, INSET));
            resize(pose, -INSET)
        };
        if self.smooth_joined {
            let band = plates::geometry(areas, true).backgrounds().next();
            if let Some(plate) = band {
                let pose = self.smooth_layout_tween.rect(Node::Tools, plate.bounds);
                areas.islands = [resize(pose, -INSET), Rect::default(), Rect::default()];
                areas.entry = None;
            }
            return;
        }
        let tools = if legacy_entry(areas) {
            Node::Entry
        } else {
            Node::Tools
        };
        for (index, node) in [tools, Node::Apps, Node::Status].into_iter().enumerate() {
            areas.islands[index] = visual(node, areas.islands[index]);
        }
        areas.entry = areas.entry.map(|area| visual(Node::Entry, area));
    }

    pub(crate) fn smooth_paint_panel(&self, view: View, area: Rect) -> Rect {
        let fallback = view_map(view).logical(self.capsule.panel(view, area));
        let visual = self.smooth_layout_tween.rect(Node::Activity, fallback);
        let [left, top, right, bottom] = view.dip_rect(
            visual.x,
            visual.y,
            visual.x + visual.width,
            visual.y + visual.height,
        );
        Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    }
}
