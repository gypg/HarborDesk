use super::*;

#[derive(Clone, Copy)]
struct ExtraLayout {
    icon: Option<D2D_RECT_F>,
    rows: [Option<D2D_RECT_F>; 4],
    split_clock: bool,
}

fn extra_reading(value: &str) -> &str {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        "--"
    } else {
        trimmed
    }
}

fn extra_units(text: &str) -> f32 {
    text.chars()
        .map(|character| match character {
            '0'..='9' => 0.67,
            ':' | '.' => 0.4,
            '%' => 1.,
            '°' => 0.55,
            character if character.is_whitespace() => 0.36,
            character if character.is_ascii() => 0.85,
            _ => 1.1,
        })
        .sum::<f32>()
        .max(1.)
}

fn extra_font(dpi: u32, base: f32, area: D2D_RECT_F, text: &str) -> u32 {
    let height = area.bottom - area.top;
    let width = (area.right - area.left - 1.).max(0.);
    let fit = (width / extra_units(text)).floor().max(1.) as u32;
    text_size(dpi.max(1), base, height).min(fit).min((height * 0.85).floor().max(1.) as u32)
}

fn extra_center(area: D2D_RECT_F, width: f32, height: f32) -> D2D_RECT_F {
    let width = width.min(area.right - area.left);
    let height = height.min(area.bottom - area.top);
    let left = area.left + (area.right - area.left - width) * 0.5;
    let top = area.top + (area.bottom - area.top - height) * 0.5;
    rect(left, top, left + width, top + height)
}

fn extra_layout(
    bounds: D2D_RECT_F,
    zone: Zone,
    vertical: bool,
    dpi: u32,
    clock: &str,
) -> Option<ExtraLayout> {
    if !matches!(
        zone,
        Zone::Apps
            | Zone::Clock
            | Zone::Weather
            | Zone::Resources
            | Zone::Wallpaper
            | Zone::Desktops
            | Zone::More
    ) {
        return None;
    }
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    if [bounds.left, bounds.top, bounds.right, bounds.bottom, width, height]
        .iter()
        .any(|value| !value.is_finite())
        || width.min(height) < 4.
    {
        return None;
    }
    let inset = 4.0_f32.min(width.min(height) * 0.2);
    let area = rect(bounds.left + inset, bounds.top + inset, bounds.right - inset, bounds.bottom - inset);
    let width = area.right - area.left;
    let height = area.bottom - area.top;
    let along = if vertical { height } else { width };
    let mut layout =
        ExtraLayout { icon: Some(extra_center(area, 20., 20.)), rows: [None; 4], split_clock: false };
    match zone {
        Zone::Clock if along >= 40. => {
            layout.icon = None;
            let clock = extra_reading(clock);
            let em = text_size(dpi.max(1), 14., height.min(28.)) as f32;
            layout.split_clock = vertical
                && extra_units(clock) * em > width - 1.
                && clock
                    .split_once(':')
                    .is_some_and(|(hours, minutes)| !hours.is_empty() && !minutes.is_empty());
            if layout.split_clock {
                let group = extra_center(area, width, 58.);
                let middle = group.top + (group.bottom - group.top) * 0.5;
                layout.rows[0] = Some(rect(group.left, group.top, group.right, middle - 1.));
                layout.rows[1] = Some(rect(group.left, middle + 1., group.right, group.bottom));
            } else {
                layout.rows[0] = Some(extra_center(area, width, 28.));
            }
        }
        Zone::Weather if along >= 56. => {
            if vertical {
                let group = extra_center(area, width, 54.);
                layout.icon =
                    Some(extra_center(rect(group.left, group.top, group.right, group.top + 20.), 20., 20.));
                layout.rows[0] = Some(rect(group.left, group.top + 26., group.right, group.bottom));
            } else {
                let group = extra_center(area, 92., height.min(28.));
                layout.icon =
                    Some(extra_center(rect(group.left, group.top, group.left + 20., group.bottom), 20., 20.));
                layout.rows[0] = Some(rect(group.left + 26., group.top, group.right, group.bottom));
            }
        }
        Zone::Resources if along >= 72. => {
            if vertical {
                layout.icon = None;
                let group = extra_center(area, width, 88.);
                let row_height = (group.bottom - group.top) * 0.25;
                for (index, row) in layout.rows.iter_mut().enumerate() {
                    let top = group.top + index as f32 * row_height;
                    *row = Some(rect(group.left, top + 0.5, group.right, top + row_height - 0.5));
                }
            } else {
                let group = extra_center(area, 144., height.min(42.));
                layout.icon =
                    Some(extra_center(rect(group.left, group.top, group.left + 20., group.bottom), 20., 20.));
                let middle = group.top + (group.bottom - group.top) * 0.5;
                layout.rows[0] = Some(rect(group.left + 26., group.top, group.right, middle));
                layout.rows[1] = Some(rect(group.left + 26., middle, group.right, group.bottom));
            }
        }
        _ => {}
    }
    Some(layout)
}

impl Painter {
    pub(super) unsafe fn smooth_extra(
        &self,
        view: View,
        chrome: &Chrome<'_>,
        zone: Zone,
        bounds: D2D_RECT_F,
        ink: u32,
        accent: u32,
    ) -> Result<()> {
        let vertical = matches!(view.dock_edge, Edge::Left | Edge::Right);
        let readings = &chrome.scene.readings;
        let Some(layout) = extra_layout(bounds, zone, vertical, view.dpi, &readings.clock) else {
            return Ok(());
        };
        self.ctx.PushAxisAlignedClip(&bounds, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let result = (|| {
            if let Some(icon) = layout.icon {
                self.smooth_extra_icon(zone, icon, ink, accent);
            }
            match zone {
                Zone::Clock => {
                    let value = extra_reading(&readings.clock);
                    if layout.split_clock {
                        if let Some((hours, minutes)) = value.split_once(':') {
                            self.smooth_extra_label(view, layout.rows[0], hours, 14., ink)?;
                            self.smooth_extra_label(view, layout.rows[1], minutes, 14., ink)?;
                        }
                    } else {
                        self.smooth_extra_label(view, layout.rows[0], value, 14., ink)?;
                    }
                }
                Zone::Weather => {
                    self.smooth_extra_label(
                        view,
                        layout.rows[0],
                        extra_reading(&readings.weather),
                        14.,
                        ink,
                    )?;
                }
                Zone::Resources if layout.rows[0].is_some() => {
                    let cpu = extra_reading(&readings.cpu);
                    let memory = extra_reading(&readings.memory);
                    if vertical {
                        self.smooth_extra_label(view, layout.rows[0], "CPU", 10., ink)?;
                        self.smooth_extra_label(view, layout.rows[1], cpu, 12., accent)?;
                        self.smooth_extra_label(view, layout.rows[2], "RAM", 10., ink)?;
                        self.smooth_extra_label(view, layout.rows[3], memory, 12., ink)?;
                    } else {
                        self.smooth_extra_label(view, layout.rows[0], &format!("CPU {cpu}"), 11., accent)?;
                        self.smooth_extra_label(view, layout.rows[1], &format!("RAM {memory}"), 11., ink)?;
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        self.ctx.PopAxisAlignedClip();
        result
    }

    unsafe fn smooth_extra_label(
        &self,
        view: View,
        area: Option<D2D_RECT_F>,
        text: &str,
        base: f32,
        ink: u32,
    ) -> Result<()> {
        let Some(area) = area else { return Ok(()) };
        if area.right <= area.left || area.bottom <= area.top {
            return Ok(());
        }
        self.label_at(area, text, 0, ink, extra_font(view.dpi, base, area, text))
    }

    unsafe fn smooth_extra_icon(&self, zone: Zone, area: D2D_RECT_F, ink: u32, accent: u32) {
        let scale = (area.right - area.left).min(area.bottom - area.top) / 20.;
        let horizontal = area.left + (area.right - area.left) * 0.5;
        let vertical = area.top + (area.bottom - area.top) * 0.5;
        let point = |along: f32, depth: f32| (horizontal + along * scale, vertical + depth * scale);
        let tile = |left: f32, top: f32, right: f32, bottom: f32| {
            rect(
                horizontal + left * scale,
                vertical + top * scale,
                horizontal + right * scale,
                vertical + bottom * scale,
            )
        };
        match zone {
            Zone::Apps => {
                for row in [-6., 0., 6.] {
                    self.rounded(tile(-8., row - 1.8, -4.4, row + 1.8), scale, accent, 1.);
                    self.line(point(-1.5, row), point(8., row), 1.6 * scale, ink, 1.);
                }
            }
            Zone::Clock => {
                self.rounded_stroke(tile(-8., -8., 8., 8.), 8. * scale, ink, 1., 1.6 * scale);
                self.line(point(0., -4.5), point(0., 0.), 1.6 * scale, ink, 1.);
                self.line(point(0., 0.), point(4., 2.), 1.6 * scale, accent, 1.);
            }
            Zone::Weather => {
                self.rounded_stroke(tile(-3., -8., 3., 5.), 3. * scale, ink, 1., 1.5 * scale);
                self.rounded(tile(-4., 1., 4., 9.), 4. * scale, accent, 1.);
                self.line(point(0., -3.5), point(0., 4.), 1.8 * scale, accent, 1.);
                for row in [-5., -1.] {
                    self.line(point(5.5, row), point(8., row), 1.4 * scale, ink, 1.);
                }
            }
            Zone::Resources => {
                self.rounded_stroke(tile(-5., -5., 5., 5.), 1.5 * scale, ink, 1., 1.5 * scale);
                self.rounded(tile(-2.5, -2.5, 2.5, 2.5), scale, accent, 1.);
                for position in [-3., 0., 3.] {
                    for direction in [-1., 1.] {
                        self.line(
                            point(position, direction * 5.5),
                            point(position, direction * 8.),
                            1.4 * scale,
                            ink,
                            1.,
                        );
                        self.line(
                            point(direction * 5.5, position),
                            point(direction * 8., position),
                            1.4 * scale,
                            ink,
                            1.,
                        );
                    }
                }
            }
            Zone::Wallpaper => {
                self.rounded_stroke(tile(-9., -7., 9., 7.), 2. * scale, ink, 1., 1.5 * scale);
                self.rounded(tile(2., -4.5, 5., -1.5), 1.5 * scale, accent, 1.);
                self.line(point(-7., 4.5), point(-2., -1.), 1.5 * scale, ink, 1.);
                self.line(point(-2., -1.), point(2., 4.5), 1.5 * scale, ink, 1.);
                self.line(point(1., 3.), point(4., 0.), 1.5 * scale, accent, 1.);
                self.line(point(4., 0.), point(7., 4.5), 1.5 * scale, accent, 1.);
            }
            Zone::Desktops => {
                self.rounded_stroke(tile(-9., -5., -1.5, 5.), 1.5 * scale, accent, 1., 1.5 * scale);
                self.rounded_stroke(tile(1.5, -5., 9., 5.), 1.5 * scale, ink, 1., 1.5 * scale);
                self.line(point(-7., 8.), point(-3.5, 8.), 1.5 * scale, accent, 1.);
                self.line(point(3.5, 8.), point(7., 8.), 1.5 * scale, ink, 1.);
            }
            Zone::More => {
                for position in [-6., 0., 6.] {
                    self.rounded(tile(position - 1.6, -1.6, position + 1.6, 1.6), 1.6 * scale, ink, 1.);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_inside(outer: D2D_RECT_F, inner: D2D_RECT_F) {
        assert!(inner.left >= outer.left - 0.001 && inner.top >= outer.top - 0.001);
        assert!(inner.right <= outer.right + 0.001 && inner.bottom <= outer.bottom + 0.001);
        assert!(inner.right > inner.left && inner.bottom > inner.top);
    }

    #[test]
    fn four_edges_scales_and_widths_keep_every_part_inside() {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            for dpi in [48, 96, 134] {
                let view = View { w: 1920, h: 1080, dpi, ox: 320, oy: 240, edge: true, dock_edge: edge };
                for width in [32., 40., 56., 64., 80., 104., 112., 240.] {
                    let [left, top, right, bottom] = view.dip_rect(24., 48., 24. + width, 96.);
                    let bounds = rect(left, top, right, bottom);
                    let vertical = matches!(edge, Edge::Left | Edge::Right);
                    for zone in [
                        Zone::Apps,
                        Zone::Clock,
                        Zone::Weather,
                        Zone::Resources,
                        Zone::Wallpaper,
                        Zone::Desktops,
                        Zone::More,
                    ] {
                        let layout = extra_layout(bounds, zone, vertical, dpi, "12:34").unwrap();
                        for part in layout.icon.into_iter().chain(layout.rows.into_iter().flatten()) {
                            assert_inside(bounds, part);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn compact_modules_use_icons_and_tray_overflow_stays_separate() {
        for vertical in [false, true] {
            let bounds = if vertical { rect(0., 0., 48., 32.) } else { rect(0., 0., 32., 48.) };
            for zone in [
                Zone::Apps,
                Zone::Clock,
                Zone::Weather,
                Zone::Resources,
                Zone::Wallpaper,
                Zone::Desktops,
                Zone::More,
            ] {
                let layout = extra_layout(bounds, zone, vertical, 96, "12:34").unwrap();
                assert!(layout.icon.is_some());
                assert!(layout.rows.iter().all(Option::is_none));
            }
            assert!(extra_layout(bounds, Zone::Overflow(3), vertical, 96, "12:34").is_none());
        }
    }

    #[test]
    fn automatic_reading_widths_show_values_and_vertical_clock_splits() {
        for (zone, width) in [(Zone::Clock, 80.), (Zone::Weather, 104.), (Zone::Resources, 112.)] {
            let horizontal = extra_layout(rect(0., 0., width, 48.), zone, false, 96, "12:34").unwrap();
            assert!(horizontal.rows[0].is_some());
            let vertical = extra_layout(rect(0., 0., 48., width), zone, true, 48, "12:34").unwrap();
            assert!(vertical.rows[0].is_some());
            if zone == Zone::Resources {
                assert!(horizontal.rows[1].is_some());
                assert!(vertical.rows.iter().all(Option::is_some));
            }
            if zone == Zone::Clock {
                assert!(vertical.split_clock);
                assert!(vertical.rows[1].is_some());
            }
        }
    }

    #[test]
    fn invalid_and_tiny_bounds_are_safe() {
        for bounds in [
            rect(0., 0., 0., 48.),
            rect(4., 0., 3., 48.),
            rect(0., 0., 32., 3.),
            rect(f32::NAN, 0., 32., 48.),
            rect(0., 0., f32::INFINITY, 48.),
            rect(-f32::MAX, 0., f32::MAX, 48.),
        ] {
            assert!(extra_layout(bounds, Zone::More, false, 96, "").is_none());
        }
        let bounds = rect(0., 0., 4., 4.);
        assert_inside(bounds, extra_layout(bounds, Zone::More, false, 96, "").unwrap().icon.unwrap());
    }

    #[test]
    fn missing_readings_and_fitted_fonts_preserve_the_contract() {
        assert_eq!(extra_reading(""), "--");
        assert_eq!(extra_reading("  \n"), "--");
        assert_eq!(extra_reading(" -- "), "--");
        assert_eq!(extra_reading(" 18° "), "18°");
        assert_eq!(extra_reading("100%"), "100%");
        let wide = rect(0., 0., 96., 28.);
        let narrow = rect(0., 0., 24., 28.);
        assert!(extra_font(48, 14., wide, "12:34") >= extra_font(96, 14., wide, "12:34"));
        assert!(extra_font(96, 14., narrow, "12:34") < extra_font(96, 14., wide, "12:34"));
        assert_eq!(extra_font(0, 14., rect(0., 0., 1., 1.), "--"), 1);
        let missing = extra_layout(rect(0., 0., 48., 80.), Zone::Clock, true, 48, "").unwrap();
        assert!(!missing.split_clock);
        assert!(missing.rows[0].is_some());
    }
}
