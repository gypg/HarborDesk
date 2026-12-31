use super::*;
use crate::scene::smooth::{Status, Zone};

impl Painter {
    pub(super) unsafe fn smooth_plates(&self, chrome: &Chrome<'_>, light: bool) {
        let Some(areas) = chrome.scene.smooth_areas() else { return };
        let contrast = chrome.palette.is_some_and(|palette| palette.high_contrast);
        let base = chrome.palette.map_or(0x121520, |palette| palette.plate);
        let opacity = if contrast { 1. } else {
            match chrome.mode {
                Mode::Solid => 1.,
                Mode::Frosted => 0.91,
                Mode::Liquid => 0.79,
                Mode::Transparent => 0.52,
            }
        };
        for area in areas.islands {
            let radius = (area.height - 4.) / 2.;
            let plate = rect(area.x + 2., area.y + 2., area.x + area.width - 2., area.y + area.height - 2.);
            let shadow = rect(plate.left - 1., plate.top + 1., plate.right + 1., plate.bottom + 2.);
            self.rounded(shadow, radius + 1., 0x05091b, if light { 0.12 } else { 0.24 });
            self.rounded(plate, radius, base, opacity);
            let border = if contrast { chrome.palette.unwrap().text } else if light { 0x202741 } else { 0xffffff };
            self.rounded_stroke(plate, radius, border, if contrast { 1. } else { 0.19 }, 1.);
            if chrome.mode == Mode::Liquid && !contrast {
                self.rounded_stroke(rect(plate.left + 1., plate.top + 1., plate.right - 1., plate.bottom - 2.),
                    radius - 1., 0xffffff, if light { 0.55 } else { 0.08 }, 1.);
            }
        }
    }

    pub(super) unsafe fn smooth_controls(&self, view: View, chrome: &Chrome<'_>) -> Result<()> {
        let Some(areas) = chrome.scene.smooth_areas() else { return Ok(()) };
        let Some(status) = &chrome.scene.smooth else { return Ok(()) };
        let ink = chrome.palette.map_or(0xf6f8ff, |palette| palette.text);
        let accent = chrome.palette.map_or(0x8fe5ce, |palette| if palette.high_contrast { palette.text } else { palette.active });
        for (zone, area) in areas.buttons {
            let [left, top, right, bottom] = view.dip_rect(area.x, area.y, area.x + area.width, area.y + area.height);
            let center = ((left + right) * 0.5, (top + bottom) * 0.5);
            let radius = ((right - left).min(bottom - top) * 0.5 - 4.).clamp(8., 19.);
            let (mut horizontal, mut vertical) = center;
            if zone == Zone::Controls {
                if matches!(view.dock_edge, Edge::Left | Edge::Right) {
                    vertical -= 3.;
                } else {
                    horizontal -= 3.;
                }
            }
            let bounds = |start: f32, upper: f32, end: f32, lower: f32| {
                rect(horizontal + start, vertical + upper, horizontal + end, vertical + lower)
            };
            let hover = chrome.scene.smooth_hover == Some(zone);
            if zone == Zone::Activity {
                if hover {
                    self.rounded(rect(left + 6., top + 6., right - 6., bottom - 6.), radius, ink, 0.12);
                }
                self.smooth_message(rect(left, top, right, bottom), status, ink, accent)?;
                continue;
            }
            if hover || zone == Zone::Launcher {
                self.rounded(bounds(-radius, -radius, radius, radius), radius, accent, if hover { 0.32 } else { 0.15 });
            }
            match zone {
                Zone::Launcher => {
                    for start in [-7.5, 1.] {
                        for upper in [-7.5, 1.] {
                            self.rounded(bounds(start, upper, start + 6.5, upper + 6.5), 1.85, accent, 1.);
                        }
                    }
                }
                Zone::Search => {
                    self.rounded_stroke(bounds(-8., -8., 4.5, 4.5), 6.25, ink, 1., 1.8);
                    self.line((horizontal + 3., vertical + 3.), (horizontal + 8., vertical + 8.), 2., ink, 1.);
                }
                Zone::Overview => {
                    self.rounded_stroke(bounds(-8.5, -6.5, 2., 3.5), 2.5, ink, 0.76, 1.5);
                    self.rounded(bounds(-2., -3.5, 8.5, 6.5), 2.5, ink, 1.);
                }
                Zone::Controls => {
                    for (row, position) in [(-4.5, 3.), (4.5, -3.)] {
                        self.line((horizontal - 8., vertical + row), (horizontal + 8., vertical + row), 1.6, ink, 0.88);
                        self.rounded(bounds(position - 2.8, row - 2.8, position + 2.8, row + 2.8), 2.8, ink, 1.);
                    }
                }
                Zone::Activity => {}
            }
        }
        Ok(())
    }

    unsafe fn smooth_message(&self, area: D2D_RECT_F, status: &Status, ink: u32, accent: u32) -> Result<()> {
        let width = area.right - area.left;
        let height = area.bottom - area.top;
        let center = (area.top + area.bottom) * 0.5;
        if !status.active {
            let stacked = height >= 48. && width >= 48.;
            let baseline = if stacked { center - 7. } else { center };
            self.label(rect(area.left + 2., baseline - 10., area.right, baseline + 10.),
                &status.short, if width < 54. { 0 } else { 4 }, ink)?;
            if stacked {
                self.label(rect(area.left + 2., center + 2., area.right, center + 17.), &status.text, 0, ink)?;
            }
            return Ok(());
        }
        let short = width < 92.;
        let title = if short { &status.short } else { &status.text };
        let limit = ((width - 14.) / 12.).max(2.) as usize;
        let mut units = 0;
        let shortened: String = title.chars().take_while(|item| {
            units += if item.is_ascii() { 1 } else { 2 };
            units <= limit * 2
        }).collect();
        let baseline = if status.progress.is_some() { center - 3. } else { center };
        self.label(rect(area.left + 3., baseline - 10., area.right - 1., baseline + 10.), &shortened, 0, ink)?;
        if let Some(progress) = status.progress {
            let start = area.left + 12.;
            let end = area.right - 10.;
            let fill = (end - start) * (progress as f32 / 100.);
            self.rounded(rect(start, center + 7., end, center + 10.), 1.5, ink, 0.19);
            if fill > 0. {
                self.rounded(rect(start, center + 7., start + fill, center + 10.), 1.5, accent, 1.);
            }
        }
        Ok(())
    }
}
