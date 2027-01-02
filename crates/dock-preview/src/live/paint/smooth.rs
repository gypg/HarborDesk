mod card;
mod extras;
mod ink;
use super::contrast::{BackgroundBounds, Foreground, Layer, Resolution, Role};
use super::*;
use crate::scene::smooth::{plates, progress::Rail, Status, StatusKind, Zone};

#[derive(Clone, Copy)]
struct SmoothInk {
    base: u32,
    text: u32,
    accent: u32,
    high_contrast: bool,
}

impl SmoothInk {
    fn new(chrome: &Chrome<'_>) -> Self {
        Self {
            base: chrome.palette.map_or(0x121520, |palette| palette.plate),
            text: chrome.palette.map_or(0xf6f8ff, |palette| palette.text),
            accent: chrome.palette.map_or(0x8fe5ce, |palette| {
                if palette.high_contrast { palette.text } else { palette.active }
            }),
            high_contrast: chrome.palette.is_some_and(|palette| palette.high_contrast),
        }
    }

    fn text_role(self) -> Role {
        if self.high_contrast { Role::HighContrastText } else { Role::Text }
    }

    fn resolve(self, background: BackgroundBounds, opacity: f32, roles: [Role; 2]) -> Resolution<2> {
        ink::cached(background, ink::Request {
            plate: Layer::from_opacity(self.base, opacity),
            foregrounds: [
                Foreground { preferred: self.text, alternative: self.text, role: roles[0] },
                Foreground { preferred: self.accent, alternative: self.text, role: roles[1] },
            ],
        })
    }

    fn glass(self, mode: Mode) -> Resolution<2> {
        let opacity = if self.high_contrast { 1. } else {
            match mode {
                Mode::Solid => 1.,
                Mode::Frosted => 0.91,
                Mode::Liquid => 0.79,
                Mode::Transparent => 0.52,
            }
        };
        self.resolve(BackgroundBounds::UNKNOWN, opacity, [self.text_role(), Role::KeyIcon])
    }
}

fn glass_background(
    view: View,
    geometry: &plates::Geometry<'_>,
    background: BackgroundBounds,
    content: D2D_RECT_F,
) -> BackgroundBounds {
    let covered = geometry.backgrounds().any(|plate| {
        let area = plate.bounds;
        ink::inside_rounded(
            [content.left, content.top, content.right, content.bottom],
            view.dip_rect(area.x, area.y, area.x + area.width, area.y + area.height),
            plate.radius, 2. + 96. / view.dpi as f32,
        )
    });
    if covered { background } else { BackgroundBounds::UNKNOWN }
}

fn text_size(dpi: u32, base: f32, height: f32) -> u32 {
    let minimum = if base >= 14. { 11. } else { 10. };
    base.max(minimum * 96. / dpi as f32).min(height * 0.85).round().max(1.) as u32
}

fn stacked_rows(status: &Status, dpi: u32, vertical: bool, width: f32, height: f32) -> Option<(&str, &str, f32)> {
    if !status.active && dpi >= 88 && height >= 38. && width >= 64. {
        return Some((&status.short, &status.text, 16.));
    }
    if !vertical { return None; }
    let available = width - 4.;
    let em = text_size(dpi, 11., height) as f32;
    let row = (height * 0.5 - 3.).min(28.);
    match status.kind {
        StatusKind::Idle | StatusKind::Focus if available < 3.1 * em => {
            let (upper, lower) = status.short.split_once(':')?;
            Some((upper, lower, row))
        }
        StatusKind::Download if available < 5.3 * em => {
            let (amount, unit) = status.short.split_once(' ')
                .or_else(|| status.short.strip_suffix('%').map(|number| (number, "%")))?;
            let number = if available < amount.len() as f32 * 0.6 * em {
                amount.split_once('.').map_or(amount, |(whole, _)| whole)
            } else { amount };
            let fit = available / (number.len().max(unit.len()) as f32 * 0.55);
            Some((number, unit, row.min(fit)))
        }
        _ => None,
    }
}

fn compact_title(status: &Status, width: f32, em: f32) -> &str {
    let required = match status.kind {
        StatusKind::Download => 9.0f32.max(status.text.chars().count() as f32 * 0.63),
        StatusKind::Focus => 7.,
        _ => 3.,
    };
    if width < required * em { &status.short } else { &status.text }
}

impl Painter {
    unsafe fn smooth_guard(&self, area: D2D_RECT_F, radius: f32, resolved: Resolution<2>) {
        if resolved.plate.alpha > 0 && area.right > area.left && area.bottom > area.top {
            self.rounded(area, radius, resolved.plate.rgb, resolved.plate.opacity());
        }
    }

    unsafe fn smooth_label(&self, view: View, area: D2D_RECT_F, text: &str, kind: usize, ink: u32) -> Result<()> {
        if text.is_empty() || area.right <= area.left || area.bottom <= area.top {
            return Ok(());
        }
        let em = text_size(view.dpi, self.fonts[kind].GetFontSize(), area.bottom - area.top);
        self.label_at(area, text, kind, ink, em)
    }

    pub(super) unsafe fn smooth_plates(
        &self,
        view: View,
        chrome: &Chrome<'_>,
        light: bool,
        wallpaper: Option<&crate::live::Wallpaper>,
    ) {
        let Some(mut areas) = chrome.scene.smooth_areas() else { return };
        let style = SmoothInk::new(chrome);
        let contrast = style.high_contrast;
        let glass_ink = style.glass(chrome.mode);
        let texture = wallpaper.and_then(|image| {
            let brush = image.brush.as_ref()?;
            let size = image.bitmap.GetSize();
            let scale = 96. / view.dpi as f32;
            brush.SetTransform(&Matrix3x2::scale(
                view.w as f32 * scale / size.width,
                view.h as f32 * scale / size.height,
            ));
            brush.SetOpacity(if chrome.mode == Mode::Liquid { 0.82 } else { 0.68 });
            Some(brush)
        });
        if chrome.scene.smooth_layout_tween.moving() {
            for target in plates::geometry(&areas, chrome.scene.smooth_joined).backgrounds() {
                let area = target.bounds;
                let [left, top, right, bottom] = view.dip_rect(
                    area.x, area.y, area.x + area.width, area.y + area.height,
                );
                self.rounded(rect(left, top, right, bottom), target.radius, style.base, 1. / 255.);
            }
            chrome.scene.position_glass(&mut areas);
        }
        let geometry = plates::geometry(&areas, chrome.scene.smooth_joined);
        for glass in geometry.backgrounds() {
            let area = glass.bounds;
            let radius = glass.radius;
            let [left, top, right, bottom] = view.dip_rect(area.x, area.y, area.x + area.width, area.y + area.height);
            let plate = rect(left, top, right, bottom);
            let shadow = rect(plate.left - 1., plate.top + 1., plate.right + 1., plate.bottom + 2.);
            self.rounded(shadow, radius + 1., 0x05091b, if light { 0.12 } else { 0.24 });
            if let Some(brush) = texture {
                self.ctx.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect: plate, radiusX: radius, radiusY: radius },
                    brush,
                );
                #[cfg(feature = "content-qa")]
                crate::private_wallpaper_qa::texture_drawn();
            }
            self.smooth_guard(plate, radius, glass_ink);
            let border = if contrast { glass_ink.foregrounds[0] } else if light { 0x202741 } else { 0xffffff };
            self.rounded_stroke(plate, radius, border, if contrast { 1. } else { 0.19 }, 1.);
            if chrome.mode == Mode::Liquid && !contrast && area.width > 2. && area.height > 3. {
                self.rounded_stroke(rect(plate.left + 1., plate.top + 1., plate.right - 1., plate.bottom - 2.),
                    radius - 1., 0xffffff, if light { 0.55 } else { 0.08 }, 1.);
            }
        }
    }

    pub(super) unsafe fn smooth_controls(&self, view: View, chrome: &Chrome<'_>) -> Result<()> {
        let Some(areas) = chrome.scene.smooth_paint_areas() else { return Ok(()) };
        let Some(status) = &chrome.scene.smooth else { return Ok(()) };
        let style = SmoothInk::new(chrome);
        let contrast = style.high_contrast;
        let geometry = plates::geometry(&areas, chrome.scene.smooth_joined);
        let glass = style.glass(chrome.mode);
        let background_for = |content| glass_background(view, &geometry, glass.background, content);
        for (zone, area) in areas.all() {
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
                if chrome.scene.capsule.phase() > 0. {
                    self.smooth_card(view, chrome, area, style)?;
                } else {
                    let bounds = rect(left, top, right, bottom);
                    let animated = chrome.scene.smooth_progress.value_dip(view.dpi);
                    self.smooth_message(view, bounds, status, animated, style, hover, background_for)?;
                }
                continue;
            }
            let content = match zone {
                Zone::Overflow(_) => {
                    let half = ((right - left) * 0.5 - 1.).min(23.);
                    bounds(-half, -13., half, 13.)
                }
                Zone::Favorite(_) => bounds(-14., -14., 14., 14.),
                Zone::Apps | Zone::Clock | Zone::Weather | Zone::Resources | Zone::Wallpaper
                | Zone::Desktops | Zone::More => {
                    let inset = 4.0_f32.min((right - left).min(bottom - top) * 0.2);
                    rect(left + inset, top + inset, right - inset, bottom - inset)
                }
                _ => bounds(-11., -11., 11., 11.),
            };
            let mut background = background_for(content);
            if hover || matches!(zone, Zone::Launcher | Zone::Edit) {
                let alpha = if hover { 0.30 } else { 0.14 };
                self.rounded(bounds(-radius, -radius, radius, radius), radius, style.accent, alpha);
                background = ink::wash(background, style.accent, alpha);
            }
            let text_role = match zone {
                Zone::Overflow(_) | Zone::Favorite(_) | Zone::Clock | Zone::Weather | Zone::Resources => style.text_role(),
                _ => Role::KeyIcon,
            };
            let accent_role = if zone == Zone::Resources { style.text_role() } else { Role::KeyIcon };
            let resolved = style.resolve(background, 0., [text_role, accent_role]);
            if !matches!(zone, Zone::Favorite(_)) {
                self.smooth_guard(content, 5., resolved);
            }
            let [ink, accent] = resolved.foregrounds;
            match zone {
                Zone::Edit => {
                    self.line((horizontal - 6., vertical + 5.), (horizontal + 4., vertical - 5.), 4., accent, 1.);
                    self.line((horizontal + 5., vertical - 6.), (horizontal + 7., vertical - 8.), 4., ink, 1.);
                    self.line((horizontal - 8., vertical + 8.), (horizontal + 8., vertical + 8.), 1.5, ink, 1.);
                }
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
                    self.rounded_stroke(bounds(-8.5, -6.5, 2., 3.5), 2.5, ink, 1., 1.5);
                    self.rounded(bounds(-2., -3.5, 8.5, 6.5), 2.5, ink, 1.);
                }
                Zone::Tray => {
                    let (p0, mid, p1) = match view.dock_edge {
                        Edge::Bottom => ((horizontal - 5.0, vertical + 2.5), (horizontal, vertical - 2.5), (horizontal + 5.0, vertical + 2.5)),
                        Edge::Top => ((horizontal - 5.0, vertical - 2.5), (horizontal, vertical + 2.5), (horizontal + 5.0, vertical - 2.5)),
                        Edge::Left => ((horizontal - 2.5, vertical - 5.0), (horizontal + 2.5, vertical), (horizontal - 2.5, vertical + 5.0)),
                        Edge::Right => ((horizontal + 2.5, vertical - 5.0), (horizontal - 2.5, vertical), (horizontal + 2.5, vertical + 5.0)),
                    };
                    self.line(p0, mid, 1.75, ink, 1.);
                    self.line(mid, p1, 1.75, ink, 1.);
                    // Subtle live tray indicator dot characteristic of the Smooth overflow pill.
                    self.rounded(rect(horizontal + 5.2, vertical - 8.2, horizontal + 9.2, vertical - 4.2), 2.0, accent, 1.);
                }
                Zone::Favorite(index) => {
                    let Some(pin) = chrome.scene.smooth_pins.get(index) else { continue };
                    let available = pin.favorite.available();
                    let size = ((right - left).min(bottom - top) * 0.36).clamp(9., 14.);
                    let tile = bounds(-size, -size, size, size);
                    if let Some((_, art)) = &pin.artwork {
                        let mut icons = self.favorites.borrow_mut();
                        let image = match icons.entry(art.generation()) {
                            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                            std::collections::hash_map::Entry::Vacant(entry) => {
                                let side = crate::pin_art::SIDE;
                                entry.insert(bitmap(&self.ctx, art.pixels(), side, side)?)
                            }
                        };
                        self.img(image, tile, if available || contrast { 1. } else { 0.48 });
                    } else {
                        let alpha = if available { 0.26 } else { 0.10 };
                        self.rounded(tile, 6., style.accent, alpha);
                        let glyph = style.resolve(ink::wash(background, style.accent, alpha), 0., [style.text_role(), Role::KeyIcon]);
                        self.smooth_guard(tile, 6., glyph);
                        self.smooth_label(view, tile, &pin.glyph, 0, glyph.foregrounds[0])?;
                    }
                    if !available {
                        let (fill, edge) = indicator_colors(false, Some(ink))[0];
                        self.rounded(bounds(size - 9., size - 4., size + 1., size), 2., edge, 1.);
                        self.rounded(bounds(size - 8., size - 3., size, size - 1.), 1., fill, 1.);
                    }
                }
                Zone::Overflow(count) => {
                    self.smooth_label(view, content, &format!("+{count}"), 0, ink)?;
                }
                Zone::Controls => {
                    for (row, position) in [(-4.5, 3.), (4.5, -3.)] {
                        self.line((horizontal - 8., vertical + row), (horizontal + 8., vertical + row), 1.6, ink, 1.);
                        self.rounded(bounds(position - 2.8, row - 2.8, position + 2.8, row + 2.8), 2.8, ink, 1.);
                    }
                }
                Zone::Activity => {}
                Zone::Apps | Zone::Clock | Zone::Weather | Zone::Resources | Zone::Wallpaper
                | Zone::Desktops | Zone::More => {
                    self.smooth_extra(view, chrome, zone, rect(left, top, right, bottom), ink, accent)?;
                }
            }
        }
        Ok(())
    }

    unsafe fn smooth_track(
        &self,
        geometry: Rail,
        percent: u8,
        animated: Option<f32>,
        style: SmoothInk,
        surface: Resolution<2>,
    ) {
        if geometry.width <= 0. { return; }
        let fill = geometry.fill(percent, animated);
        let rail = rect(geometry.left, geometry.top, geometry.left + geometry.width, geometry.top + geometry.height);
        let radius = geometry.height * 0.5;
        let ink = surface.foregrounds[0];
        let background = ink::wash(surface.background, ink, 0.20);
        let track = style.resolve(background, 0., [Role::KeyIcon; 2]);
        self.rounded(rail, radius, ink, 0.20);
        self.smooth_guard(rail, radius, track);
        if fill > 0. {
            let end = (rail.left + fill).min(rail.right);
            self.rounded(rect(rail.left, rail.top, end, rail.bottom), radius, track.foregrounds[1], 1.);
        }
    }

    unsafe fn smooth_message(
        &self,
        view: View,
        area: D2D_RECT_F,
        status: &Status,
        animated: Option<f32>,
        style: SmoothInk,
        hover: bool,
        background_for: impl Fn(D2D_RECT_F) -> BackgroundBounds,
    ) -> Result<()> {
        let center = (area.top + area.bottom) * 0.5;
        let vertical_strip = matches!(view.dock_edge, Edge::Left | Edge::Right);
        let light = ((style.base >> 16) + ((style.base >> 8) & 255) + (style.base & 255)) / 3 > 160;

        let pill = if vertical_strip {
            rect(area.left + 4., area.top + 4., area.right - 4., area.bottom - 4.)
        } else {
            rect(area.left + 3., area.top + 7., area.right - 3., area.bottom - 7.)
        };
        let pill_w = (pill.right - pill.left).max(1.);
        let pill_h = (pill.bottom - pill.top).max(1.);
        let pill_rad = (pill_h.min(pill_w) * 0.45).clamp(7., 18.);

        // Nested Smooth dynamic capsule container so the activity area reads as a live pill.
        let (fill_color, fill_alpha, rim_color, rim_alpha) = if style.high_contrast {
            (style.base, 1.0, style.text, 1.0)
        } else if status.active {
            let tint = match status.kind {
                StatusKind::Alert => 0xf59e0b,
                StatusKind::Focus => 0xa78bfa,
                _ => style.accent,
            };
            (tint, if hover { 0.24 } else { 0.16 }, tint, if hover { 0.72 } else { 0.48 })
        } else {
            let wash = if light { 0x0f172a } else { 0xffffff };
            (wash, if hover { 0.14 } else { 0.08 }, wash, if hover { 0.28 } else { 0.14 })
        };
        let accent = match status.kind {
            StatusKind::Alert if !style.high_contrast => 0xfbbf24,
            StatusKind::Focus if !style.high_contrast => 0xc4b5fd,
            _ => style.accent,
        };
        let style = SmoothInk { accent, ..style };
        let background = background_for(pill).over_opacity(fill_color, fill_alpha);
        let surface = style.resolve(background, 0., [style.text_role(), Role::KeyIcon]);
        let [ink, accent] = surface.foregrounds;
        self.rounded(pill, pill_rad, fill_color, fill_alpha);
        self.smooth_guard(pill, pill_rad, surface);
        self.rounded_stroke(pill, pill_rad, rim_color, rim_alpha, 1.0);

        let text_bottom = pill.bottom - if status.progress.is_some() { 8. } else { 1. };
        let text_height = text_bottom - pill.top;
        let stacked = stacked_rows(status, view.dpi, vertical_strip, pill_w, text_height);
        if let Some((upper, lower, row)) = stacked {
            let middle = (pill.top + text_bottom) * 0.5;
            self.smooth_label(view, rect(pill.left + 2., middle - row - 1., pill.right - 2., middle - 1.), upper, 0, ink)?;
            self.rounded(rect(center_x(pill) - 10., middle + 0.5, center_x(pill) + 10., middle + 1.5), 0.5, ink, 0.14);
            self.smooth_label(view, rect(pill.left + 2., middle + 2., pill.right - 2., middle + row + 2.), lower, 0, ink)?;
        } else if !status.active {
            let kind = if pill_w - 4. < 3.1 * text_size(view.dpi, 14., pill_h) as f32 { 0 } else { 4 };
            self.smooth_label(view, rect(pill.left + 2., pill.top + 1., pill.right - 2., text_bottom),
                &status.short, kind, ink)?;
        }
        if !status.active {
            return Ok(());
        }

        // Active indicator glyph on the left inside the pill (equalizer bars / pulse dot).
        let em = text_size(view.dpi, 11., pill_h) as f32;
        let show_glyph = !vertical_strip && pill_w >= 38. + em * 4.;
        let text_left = if show_glyph {
            let gx = pill.left + 11.;
            match status.kind {
                StatusKind::Media => {
                    let phase = status.beat as f32 * std::f32::consts::TAU / 12.;
                    for (idx, offset) in [0.0, 1.9, 3.6, 5.2].into_iter().enumerate() {
                        let height = 9.0 + (phase + offset).sin() * 4.2;
                        let bx = gx + idx as f32 * 4.0;
                        self.rounded(rect(bx, center - height * 0.5, bx + 2.4, center + height * 0.5), 1.2, accent, 1.);
                    }
                    gx + 21.
                }
                _ => {
                    self.rounded(rect(gx + 1., center - 4.5, gx + 10., center + 4.5), 4.5, accent, 1.);
                    gx + 15.
                }
            }
        } else {
            pill.left + 4.
        };

        if stacked.is_none() {
            let title = compact_title(status, pill.right - text_left - 5., em);
            self.smooth_label(view, rect(text_left, pill.top + 1., pill.right - 5., text_bottom), title, 0, ink)?;
        }
        if let Some(progress) = status.progress {
            let rail = Rail::compact([area.left, area.top, area.right, area.bottom], vertical_strip);
            self.smooth_track(rail, progress, animated, style, surface);
        }
        Ok(())
    }
}

fn center_x(r: D2D_RECT_F) -> f32 {
    (r.left + r.right) * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_glass_and_nested_controls_keep_their_reading_contrast() {
        for (base, text, accent, tint) in [
            (0xe0f2ff, 0x17354b, 0x235b83, 0x0f172a),
            (0x281b49, 0xf6f0ff, 0xc4b5fd, 0xffffff),
            (0x777777, 0x777777, 0x777777, 0x0f172a),
        ] {
            for high_contrast in [false, true] {
                let style = SmoothInk { base, text, accent, high_contrast };
                let glass = style.glass(Mode::Transparent);
                if high_contrast {
                    assert_eq!(glass.plate.alpha, 255);
                } else {
                    assert!(glass.plate.alpha < 255);
                }
                for background in [glass.background, BackgroundBounds::UNKNOWN] {
                    for (color, alpha) in [(tint, 0.08), (tint, 0.14), (accent, 0.24), (0xf59e0b, 0.16)] {
                        let activity = style.resolve(
                            background.over_opacity(color, alpha), 0., [style.text_role(), Role::KeyIcon],
                        );
                        assert!(activity.minimum_ratios[0] >= if high_contrast { 7. } else { 4.5 });
                        assert!(activity.minimum_ratios[1] >= 3.);
                        let track = style.resolve(
                            ink::wash(activity.background, activity.foregrounds[0], 0.20), 0., [Role::KeyIcon; 2],
                        );
                        assert!(track.minimum_ratios[1] >= 3.);
                    }
                }
            }
        }
    }

    #[test]
    fn small_clock_keeps_the_time_and_splits_only_on_narrow_edges() {
        let mut clock = Status { text: "12 / 31".into(), short: "23:59".into(), ..Status::default() };
        assert_eq!(stacked_rows(&clock, 96, false, 156., 39.), Some(("23:59", "12 / 31", 16.)));
        assert_eq!(stacked_rows(&clock, 48, false, 156., 39.), None);
        assert_eq!(stacked_rows(&clock, 48, true, 38., 82.), Some(("23", "59", 28.)));
        assert_eq!(text_size(48, 14., 30.), 22);
        assert_eq!(text_size(96, 14., 30.), 14);
        clock.kind = StatusKind::Focus;
        clock.active = true;
        assert_eq!(stacked_rows(&clock, 48, true, 38., 70.), Some(("23", "59", 28.)));
        clock.kind = StatusKind::Media;
        assert_eq!(stacked_rows(&clock, 48, true, 38., 70.), None);
    }

    #[test]
    fn narrow_download_keeps_the_number_instead_of_only_the_source_or_unit() {
        let mut download = Status {
            text: "↓ 更新 12.5 MB".into(), short: "12.5 MB".into(),
            kind: StatusKind::Download, active: true, ..Status::default()
        };
        assert_eq!(compact_title(&download, 72., 20.), "12.5 MB");
        assert_eq!(compact_title(&download, 140., 11.), "↓ 更新 12.5 MB");
        assert_eq!(stacked_rows(&download, 48, false, 92., 38.), None);
        let (value, unit, _) = stacked_rows(&download, 48, true, 38., 82.).unwrap();
        assert_eq!((value, unit), ("12", "MB"));
        download.short = "99%".into();
        let (value, unit, _) = stacked_rows(&download, 48, true, 38., 82.).unwrap();
        assert_eq!((value, unit), ("99", "%"));
    }
}
