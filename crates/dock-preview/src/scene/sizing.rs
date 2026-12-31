use super::{Rect, Scene, BAR_HEIGHT, HEADROOM, ICON, WIDTH};
use harbor_app_preferences::shell_state::DockSize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditMode {
    Overall,
    Plate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grip {
    Scale,
    Thickness,
    Start,
    End,
}

impl Grip {
    pub(crate) fn along(self) -> bool {
        matches!(self, Self::Start | Self::End)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Strip {
    pub size: DockSize,
    pub span: f32,
}

impl Strip {
    pub(super) fn content_canvas(self, width: f32, fallback: f32) -> f32 {
        let natural = width + 120.;
        if self.span <= 0. {
            return natural.clamp(WIDTH as f32, fallback.max(WIDTH as f32));
        }
        let minimum = self.span.min(WIDTH as f32);
        natural.clamp(minimum, (self.span - 40.).clamp(minimum, 1560.))
    }

    pub(super) fn requested_length(self) -> f32 {
        self.span * (self.size.length as f32 / 100.)
    }
}

impl Scene {
    pub(crate) fn grips(&self) -> impl Iterator<Item = (Grip, Rect)> {
        let plate = self.plate();
        let split = self.edit == Some(EditMode::Plate);
        let inner = if split { Grip::Thickness } else { Grip::Scale };
        let center = Rect {
            x: plate.x + plate.width * 0.5 - 26.,
            y: plate.y - 18.,
            width: 52.,
            height: 16.,
        };
        let start = Rect {
            x: plate.x,
            y: plate.y + plate.height * 0.5 - 17.,
            width: 14.,
            height: 34.,
        };
        let end = Rect {
            x: plate.x + plate.width - start.width,
            ..start
        };
        let count = match self.edit {
            None => 0,
            Some(EditMode::Overall) => 1,
            Some(EditMode::Plate) => 3,
        };
        [(inner, center), (Grip::Start, start), (Grip::End, end)]
            .into_iter()
            .take(count)
    }

    pub(crate) fn grip_at(&self, along: f32, depth: f32) -> Option<Grip> {
        self.grips().find_map(|(grip, area)| {
            ((area.x..area.x + area.width).contains(&along)
                && (area.y..area.y + area.height).contains(&depth))
            .then_some(grip)
        })
    }

    pub(crate) fn fit_strip(&mut self, strip: Strip) {
        if self.strip == strip {
            return;
        }
        self.strip = strip;
        self.fit_contents(WIDTH as f32);
        self.layout();
        self.hot = self
            .pointer
            .and_then(|(along, depth)| self.hit(along, depth));
    }

    pub(crate) fn plate(&self) -> Rect {
        if self.smooth.is_some() {
            return Rect { x: 0., y: self.bar_top(), width: self.canvas_width, height: self.bar_height() };
        }
        let length = self.strip.requested_length();
        let (start, end) = if length <= self.rest_width() {
            (self.left, self.left + self.width)
        } else {
            (
                self.left.min((self.canvas_width - length) * 0.5),
                (self.left + self.width).max((self.canvas_width + length) * 0.5),
            )
        };
        Rect {
            x: start,
            y: self.bar_top(),
            width: end - start,
            height: self.bar_height(),
        }
    }

    pub(crate) fn minimum_length(&self) -> u8 {
        let minimum = if self.smooth.is_some() {
            self.smooth_minimum(self.rest_width())
        } else {
            self.rest_width()
        };
        (100. * minimum / self.strip.span.max(1.))
            .ceil()
            .clamp(1., 100.) as u8
    }

    pub(crate) fn bar_height(&self) -> f32 {
        let base = if self.smooth.is_some() { 54. } else if self.macos_style { 64. } else { BAR_HEIGHT };
        base * self.strip.size.thickness as f32 / 100.
    }

    pub(super) fn full_icon_size(&self) -> f32 {
        if self.smooth.is_some() {
            (self.bar_height() - 16.).min(34.)
        } else if self.macos_style {
            46.
        } else {
            ICON
        }
    }

    pub(super) fn icon_inset(&self) -> f32 {
        let offset = if self.macos_style { 2. } else { 0. };
        ((self.bar_height() - self.full_icon_size()) * 0.5 + offset).max(8.)
    }

    pub(crate) fn reflection_start(&self) -> f32 {
        HEADROOM + BAR_HEIGHT - self.icon_inset() + 1.
    }

    pub(crate) fn indicator_offset(&self) -> f32 {
        if self.smooth.is_some() {
            return 6.5;
        }
        let standard = if self.macos_style { 11. } else { 21. };
        (standard - self.icon_inset()) * if self.macos_style { 0.49 } else { 0.61 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running_apps::RunningApp;
    use harbor_dock_pins::Layout;

    #[test]
    fn content_limits_survive_app_changes_and_magnification() {
        let layout = Layout::default();
        let app = RunningApp {
            key: "example.exe".into(),
            exe_path: "C:\\example.exe".into(),
            title: "Example".into(),
            art: crate::pin_art::folder(false),
        };
        let apps: Vec<_> = (0..28)
            .map(|index| RunningApp {
                key: format!("sample-{index}"),
                ..app.clone()
            })
            .collect();
        for classic in [false, true] {
            let mut scene = Scene::from_layout(&layout);
            scene.set_macos_style(classic);
            let strip = Strip {
                span: 620.,
                size: DockSize {
                    scale: 140,
                    length: 42,
                    thickness: 94,
                },
            };
            scene.fit_strip(strip);
            let initial = scene.minimum_length();
            scene.edit = Some(EditMode::Plate);
            scene.sync_running(&layout, &apps, &[], Default::default(), classic.then_some(("废纸篓", 0)), WIDTH as f32);
            assert_eq!(scene.strip, strip);
            assert_eq!(scene.edit, Some(EditMode::Plate));
            assert!(scene.minimum_length() >= initial);
            assert!(scene.plate().width > strip.requested_length());
            let icon = scene.slots[2];
            scene.pointer(Some((
                icon.x + icon.width * 0.5,
                icon.y + icon.height * 0.5,
            )));
            scene.step(0.016, true);
            assert_eq!(scene.hot, Some(2));
            assert!(scene.slots[2].width > icon.width);
            assert!(scene.left + scene.width <= scene.canvas_width);
            scene.pointer(None);
            scene.step(0.016, true);
            scene.sync_running(&layout, &[], &[], Default::default(), classic.then_some(("废纸篓", 0)), WIDTH as f32);
            assert_eq!(scene.strip, strip);
            assert!(scene.plate().width + 0.01 >= scene.width);
        }
    }
}
