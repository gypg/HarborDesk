use super::*;
use crate::scene::smooth::{Status, StatusKind, Zone};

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
        let contrast = chrome.palette.is_some_and(|palette| palette.high_contrast);
        let light = chrome.palette.is_some_and(|p| {
            (((p.plate >> 16) & 0xff) + ((p.plate >> 8) & 0xff) + (p.plate & 0xff)) / 3 > 160
        });
        for (zone, area) in areas.buttons {
            let [left, top, right, bottom] = view.dip_rect(area.x, area.y, area.x + area.width, area.y + area.height);
            let center = ((left + right) * 0.5, (top + bottom) * 0.5);
            let radius = ((right - left).min(bottom - top) * 0.5 - 4.).clamp(8., 19.);
            let (mut horizontal, mut vertical) = center;
            if zone == Zone::Controls {
                if matches!(view.dock_edge, Edge::Left | Edge::Right) {
                    vertical -= 2.;
                } else {
                    horizontal -= 2.;
                }
            }
            let bounds = |start: f32, upper: f32, end: f32, lower: f32| {
                rect(horizontal + start, vertical + upper, horizontal + end, vertical + lower)
            };
            let hover = chrome.scene.smooth_hover == Some(zone);
            if zone == Zone::Activity {
                self.smooth_message(rect(left, top, right, bottom), status, ink, accent, hover, light, contrast)?;
                continue;
            }
            if hover || zone == Zone::Launcher {
                self.rounded(bounds(-radius, -radius, radius, radius), radius, accent, if hover { 0.30 } else { 0.14 });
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
                Zone::Tray => {
                    let (p0, mid, p1) = match view.dock_edge {
                        Edge::Bottom => ((horizontal - 5.0, vertical + 2.5), (horizontal, vertical - 2.5), (horizontal + 5.0, vertical + 2.5)),
                        Edge::Top => ((horizontal - 5.0, vertical - 2.5), (horizontal, vertical + 2.5), (horizontal + 5.0, vertical - 2.5)),
                        Edge::Left => ((horizontal - 2.5, vertical - 5.0), (horizontal + 2.5, vertical), (horizontal - 2.5, vertical + 5.0)),
                        Edge::Right => ((horizontal + 2.5, vertical - 5.0), (horizontal - 2.5, vertical), (horizontal + 2.5, vertical + 5.0)),
                    };
                    self.line(p0, mid, 1.75, ink, 0.92);
                    self.line(mid, p1, 1.75, ink, 0.92);
                    // Subtle live tray indicator dot characteristic of the Smooth overflow pill.
                    self.rounded(rect(horizontal + 5.2, vertical - 8.2, horizontal + 9.2, vertical - 4.2), 2.0, accent, 0.95);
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

    #[allow(clippy::too_many_arguments)]
    unsafe fn smooth_message(
        &self,
        area: D2D_RECT_F,
        status: &Status,
        ink: u32,
        accent: u32,
        hover: bool,
        light: bool,
        contrast: bool,
    ) -> Result<()> {
        let width = area.right - area.left;
        let height = area.bottom - area.top;
        let center = (area.top + area.bottom) * 0.5;
        let vertical_strip = width < height * 0.95;

        let pill = if vertical_strip {
            rect(area.left + 4., area.top + 4., area.right - 4., area.bottom - 4.)
        } else {
            rect(area.left + 3., area.top + 7., area.right - 3., area.bottom - 7.)
        };
        let pill_w = (pill.right - pill.left).max(1.);
        let pill_h = (pill.bottom - pill.top).max(1.);
        let pill_rad = (pill_h.min(pill_w) * 0.45).clamp(7., 18.);

        // Nested Smooth dynamic capsule container so the activity area reads as a live pill.
        let (fill_color, fill_alpha, rim_color, rim_alpha) = if contrast {
            (if light { 0xffffff } else { 0x000000 }, 1.0, ink, 0.9)
        } else if status.active {
            let tint = match status.kind {
                StatusKind::Alert => 0xf59e0b,
                StatusKind::Download => accent,
                StatusKind::Focus => 0xa78bfa,
                StatusKind::Media | StatusKind::Idle => accent,
            };
            (tint, if hover { 0.24 } else { 0.16 }, tint, if hover { 0.72 } else { 0.48 })
        } else {
            let wash = if light { 0x0f172a } else { 0xffffff };
            (wash, if hover { 0.14 } else { 0.08 }, wash, if hover { 0.28 } else { 0.14 })
        };
        self.rounded(pill, pill_rad, fill_color, fill_alpha);
        self.rounded_stroke(pill, pill_rad, rim_color, rim_alpha, 1.0);

        if !status.active {
            let stacked = pill_h >= 38. && pill_w >= 64.;
            if stacked {
                self.label(rect(pill.left + 4., center - 17., pill.right - 4., center - 1.), &status.short, 0, ink)?;
                self.rounded(rect(center_x(pill) - 10., center + 0.5, center_x(pill) + 10., center + 1.5), 0.5, ink, 0.14);
                self.label(rect(pill.left + 4., center + 2.5, pill.right - 4., center + 18.5), &status.text, 0, ink)?;
            } else {
                self.label(rect(pill.left + 2., center - 10., pill.right - 2., center + 10.),
                    &status.short, if pill_w < 54. { 0 } else { 4 }, ink)?;
            }
            return Ok(());
        }

        // Active indicator glyph on the left inside the pill (equalizer bars / pulse dot).
        let show_glyph = !vertical_strip && pill_w >= 76.;
        let text_left = if show_glyph {
            let gx = pill.left + 11.;
            match status.kind {
                StatusKind::Media => {
                    let phase = status.beat as usize % 4;
                    let heights: [[f32; 4]; 4] = [
                        [5., 12., 7., 10.],
                        [11., 6., 13., 7.],
                        [7., 13., 5., 12.],
                        [12., 8., 10., 5.],
                    ];
                    for (idx, h) in heights[phase].into_iter().enumerate() {
                        let bx = gx + idx as f32 * 4.0;
                        self.rounded(rect(bx, center - h * 0.5, bx + 2.4, center + h * 0.5), 1.2, accent, 0.96);
                    }
                    gx + 21.
                }
                StatusKind::Alert => {
                    self.rounded(rect(gx + 1., center - 4.5, gx + 10., center + 4.5), 4.5, 0xfbbf24, 1.0);
                    gx + 15.
                }
                StatusKind::Focus => {
                    self.rounded(rect(gx + 1., center - 4.5, gx + 10., center + 4.5), 4.5, 0xc4b5fd, 0.98);
                    gx + 15.
                }
                StatusKind::Download | StatusKind::Idle => {
                    self.rounded(rect(gx + 1., center - 4.5, gx + 10., center + 4.5), 4.5, accent, 0.98);
                    gx + 15.
                }
            }
        } else {
            pill.left + 4.
        };

        let avail_w = (pill.right - text_left - 6.).max(20.);
        let short = avail_w < 54.;
        let title = if short { &status.short } else { &status.text };
        let limit = (avail_w / 10.5).max(2.) as usize;
        let mut units = 0;
        let shortened: String = title.chars().take_while(|item| {
            units += if item.is_ascii() { 1 } else { 2 };
            units <= limit * 2
        }).collect();
        let baseline = if status.progress.is_some() { center - 3. } else { center };
        self.label(rect(text_left, baseline - 10., pill.right - 5., baseline + 10.), &shortened, 0, ink)?;
        if let Some(progress) = status.progress {
            let start = pill.left + 11.;
            let end = pill.right - 11.;
            if end > start {
                let fill = (end - start) * (progress as f32 / 100.);
                let track_y = pill.bottom - 6.5;
                let bar_color = match status.kind {
                    StatusKind::Focus => 0xc4b5fd,
                    StatusKind::Alert => 0xfbbf24,
                    _ => accent,
                };
                self.rounded(rect(start, track_y, end, track_y + 2.8), 1.4, ink, 0.20);
                if fill > 0. {
                    self.rounded(rect(start, track_y, start + fill, track_y + 2.8), 1.4, bar_color, 1.);
                }
            }
        }
        Ok(())
    }
}

fn center_x(r: D2D_RECT_F) -> f32 {
    (r.left + r.right) * 0.5
}
