use super::{Rect, Scene, WIDTH};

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
    Activity,
    Controls,
}

pub(crate) struct Areas {
    pub islands: [Rect; 3],
    pub buttons: [(Zone, Rect); 6],
}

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
        (width + self.left_wing() + self.right_wing() + CLEARANCE).min(self.smooth_span())
    }

    pub(super) fn fit_smooth(&mut self, width: f32) -> f32 {
        let span = self.smooth_span();
        let requested = if self.strip.size.length == 0 {
            if self.strip.span > 0. { span - 32. } else { span }
        } else {
            self.strip.requested_length()
        };
        self.canvas_width = requested.max(self.smooth_minimum(width)).min(span);
        self.canvas_width - self.left_wing() - self.right_wing() - CLEARANCE
    }

    pub(crate) fn smooth_areas(&self) -> Option<Areas> {
        self.smooth.as_ref()?;
        let left_w = self.left_wing();
        let right_w = self.right_wing();
        let outer = self.plate();
        let start = Rect { width: left_w, ..outer };
        let apps = Rect { x: self.left, width: self.width, ..outer };
        let end = Rect { x: self.canvas_width - right_w, width: right_w, ..outer };
        let step = (left_w - 12.) / 3.;
        let tool = |index: f32| Rect { x: 6. + index * step, width: step, ..start };
        let tray_w = 28.;
        let controls_w = 34.;
        let message_w = (right_w - tray_w - controls_w - 12.).max(40.);
        let tray = Rect { x: end.x + 6., width: tray_w, ..end };
        let message = Rect { x: tray.x + tray_w, width: message_w, ..end };
        let controls = Rect { x: message.x + message_w, width: controls_w, ..end };
        Some(Areas {
            islands: [start, apps, end],
            buttons: [
                (Zone::Launcher, tool(0.)),
                (Zone::Search, tool(1.)),
                (Zone::Overview, tool(2.)),
                (Zone::Tray, tray),
                (Zone::Activity, message),
                (Zone::Controls, controls),
            ],
        })
    }

    pub(crate) fn smooth_hit(&self, along: f32, depth: f32) -> Option<Zone> {
        self.smooth_areas()?.buttons.into_iter().find_map(|(zone, area)| {
            ((area.x..area.x + area.width).contains(&along)
                && (area.y..area.y + area.height).contains(&depth))
            .then_some(zone)
        })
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
    fn islands_and_hit_targets_survive_rotation_hover_and_status_changes() {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            for (span, length, thickness, scale) in [(615., 25, 70, 140), (860., 80, 100, 100), (1920., 0, 150, 70)] {
                let mut scene = Scene::default();
                scene.set_style(DockStyle::Smooth);
                scene.fit_strip(Strip { size: DockSize { scale, length, thickness }, span });
                let pixels = (scene.canvas_width * 1.75).round() as i32;
                let (width, height) = if matches!(edge, Edge::Top | Edge::Bottom) { (pixels, 350) } else { (350, pixels) };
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
