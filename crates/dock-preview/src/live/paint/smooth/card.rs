use super::*;
use crate::scene::smooth::Choice;
use harbor_activity_island::MusicAction;
use harbor_dock_core::Rect;

impl Painter {
    pub(super) unsafe fn smooth_card(
        &self,
        view: View,
        chrome: &Chrome<'_>,
        area: Rect,
        style: SmoothInk,
    ) -> Result<()> {
        let capsule = &chrome.scene.capsule;
        let panel = capsule.panel(view, area);
        let moving = chrome.scene.smooth_layout_tween.moving();
        let decoration = if moving { chrome.scene.smooth_paint_panel(view, area) } else { panel };
        let left = panel.x;
        let top = panel.y;
        let right = left + panel.width;
        let bottom = top + panel.height;
        let middle = (left + right) * 0.5;
        let shape = rect(decoration.x, decoration.y,
            decoration.x + decoration.width, decoration.y + decoration.height);
        let phase = capsule.phase();
        let contrast = style.high_contrast;
        let radius = (decoration.height.min(decoration.width) * 0.46).min(18. + phase * 4.);
        let opacity = if contrast { 1. } else { 0.97 };
        let base = BackgroundBounds::UNKNOWN.over_opacity(style.base, opacity);
        self.rounded(shape, radius, style.base, opacity);
        let background = if contrast { base } else {
            self.rounded(shape, radius, style.accent, 0.16 - 0.1 * phase);
            ink::opacity_range(base, style.accent, 0.06, 0.16)
        };
        let background = if moving { BackgroundBounds::UNKNOWN } else { background };
        let surface = style.resolve(background, 0., [style.text_role(), Role::KeyIcon]);
        let [ink, accent] = surface.foregrounds;
        let guard_radius = (panel.height.min(panel.width) * 0.46).min(18. + phase * 4.);
        self.smooth_guard(rect(left, top, right, bottom), guard_radius, surface);
        self.rounded_stroke(shape, radius, accent, if contrast { 1. } else { 0.48 }, 1.);
        let Some(card) = capsule.ready() else {
            let center = (top + bottom) * 0.5;
            for (offset, size) in [(-6., 3.), (0., 6.), (6., 4.)] {
                let height = (1.5 + size * phase).min(panel.height * 0.35);
                self.rounded(
                    rect(middle + offset - 1.5, center - height, middle + offset + 1.5, center + height),
                    1.5, accent, 1.,
                );
            }
            return Ok(());
        };
        let narrow = panel.width < 196.;
        let inset = if narrow { 10. } else { 39. };
        let header = if narrow { 35. } else { 4. };
        let space = panel.height - header - if card.progress.is_some() { 51. } else { 44. };
        let row = (space * 0.5).min(32.);
        let title = top + header + if narrow { space * 0.5 - row } else { 0. };
        let time_only = chrome.scene.smooth.as_ref().filter(|status| {
            !status.active && matches!(card.actions[1], Some(Choice::Focus(_)))
                && panel.width - inset * 2. < 8. * text_size(view.dpi, 14., row) as f32
        });
        let heading = time_only.map_or(&card.title, |status| &status.short);
        self.smooth_label(view, rect(left + inset, title, right - inset, title + row), heading, 4, ink)?;
        self.smooth_label(view, rect(left + 11., title + row, right - 11., title + row * 2.), &card.subtitle, 1, ink)?;
        if let Some(progress) = card.progress {
            let rail = Rail::card([left, top, right, bottom]);
            self.smooth_track(rail, progress, chrome.scene.smooth_progress.value_dip(view.dpi), style, surface);
        }
        if card.actions.iter().all(Option::is_none) {
            self.smooth_label(view, rect(left + 9., bottom - 42., right - 9., bottom - 8.), &card.caption, 0, ink)?;
        }
        for (choice, bounds) in card.buttons(panel) {
            let center = bounds.x + bounds.width * 0.5;
            let row = bounds.y + bounds.height * 0.5;
            let hot = capsule.hover == Some(choice);
            let selected = capsule.selected == Some(choice);
            let primary = matches!(choice, Choice::Media(_, MusicAction::Pause | MusicAction::Resume) | Choice::Open(_) | Choice::Focus(_));
            let half = if matches!(choice, Choice::Open(_) | Choice::Focus(_)) {
                bounds.width * 0.5 - 2.
            } else {
                (bounds.width * 0.5 - 2.).min(17.)
            };
            let extent = (bounds.height * 0.5 - 2.).min(half);
            let tile = rect(center - half, row - extent, center + half, row + extent);
            let background = if hot || primary {
                let alpha = if hot { 0.31 } else { 0.18 };
                self.rounded(tile, extent, accent, alpha);
                ink::wash(surface.background, accent, alpha)
            } else { surface.background };
            let role = if matches!(choice, Choice::Open(_) | Choice::Focus(_)) { style.text_role() } else { Role::KeyIcon };
            let button = style.resolve(background, 0., [role, Role::KeyIcon]);
            self.smooth_guard(tile, extent, button);
            let ink = button.foregrounds[0];
            if selected || (contrast && (primary || hot)) {
                self.rounded_stroke(tile, extent, ink, 1., 1.5);
            }
            match choice {
                Choice::Open(_) | Choice::Focus(_) => self.smooth_label(view, tile, &card.caption, 1, ink)?,
                Choice::More => {
                    for offset in [-5., 0., 5.] {
                        let dot = center + offset;
                        self.rounded(rect(dot - 1.4, row - 1.4, dot + 1.4, row + 1.4), 1.4, ink, 1.);
                    }
                }
                Choice::Collapse => {
                    let (along, depth) = match view.dock_edge {
                        Edge::Bottom => (0., 1.),
                        Edge::Top => (0., -1.),
                        Edge::Right => (1., 0.),
                        Edge::Left => (-1., 0.),
                    };
                    for offset in [-5., 5.] {
                        self.line(
                            (center + depth * offset - along * 2., row + along * offset - depth * 2.),
                            (center + along * 3., row + depth * 3.),
                            1.8, ink, 1.,
                        );
                    }
                }
                Choice::Media(_, MusicAction::Pause) => {
                    for offset in [-3.5, 3.5] {
                        self.rounded(rect(center + offset - 1.7, row - 6., center + offset + 1.7, row + 6.), 1., ink, 1.);
                    }
                }
                Choice::Media(_, action) => {
                    let direction = if action == MusicAction::Previous { -1. } else { 1. };
                    let skip = action != MusicAction::Resume;
                    let start = center - direction * if skip { 5. } else { 4. };
                    let tip = center + direction * if skip { 3. } else { 6. };
                    for offset in [-5.5, 5.5] {
                        self.line((start, row + offset), (tip, row), 1.85, ink, 1.);
                    }
                    let bar = if skip { center + direction * 6. } else { start };
                    self.line((bar, row - 6.), (bar, row + 6.), 2., ink, 1.);
                }
            }
        }
        Ok(())
    }
}
