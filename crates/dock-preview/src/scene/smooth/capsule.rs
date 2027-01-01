use super::Rect;
use crate::chrome::View;
use harbor_activity_island::MusicAction;
use harbor_dock_core::{Motion, Spring};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Media(u64, MusicAction),
    Focus(bool),
    Open(u32),
    More,
    Collapse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub title: String,
    pub subtitle: String,
    pub progress: Option<u8>,
    pub actions: [Option<Choice>; 3],
    pub caption: String,
}

impl Card {
    fn choices(&self) -> impl Iterator<Item = Choice> + Clone + '_ {
        self.actions
            .iter()
            .flatten()
            .copied()
            .chain([Choice::More, Choice::Collapse])
    }

    pub(crate) fn buttons(&self, panel: Rect) -> impl Iterator<Item = (Choice, Rect)> + '_ {
        let count = self.actions.iter().flatten().count();
        let cell = ((panel.width - 12.) / count.max(1) as f32).min(49.);
        let header = Rect {
            x: panel.x + 5.,
            y: panel.y + 3.,
            width: 32.,
            height: 32.,
        };
        let close = Rect {
            x: panel.x + panel.width - 37.,
            ..header
        };
        self.actions
            .iter()
            .flatten()
            .enumerate()
            .map(move |(index, &action)| {
                let width = match action {
                    Choice::Media(..) => cell,
                    _ => (panel.width - 24.).min(156.),
                };
                let offset = index as f32 - count as f32 * 0.5;
                let bounds = Rect {
                    x: panel.x + panel.width * 0.5 + offset * width,
                    y: panel.y + panel.height - 44.,
                    width,
                    height: 38.,
                };
                (action, bounds)
            })
            .chain([(Choice::More, header), (Choice::Collapse, close)])
    }
}

#[derive(Clone)]
pub(crate) struct Capsule {
    motion: Spring,
    card: Option<Card>,
    pub hover: Option<Choice>,
    pub selected: Option<Choice>,
}

impl Default for Capsule {
    fn default() -> Self {
        Self {
            motion: Spring::at(0.),
            card: None,
            hover: None,
            selected: None,
        }
    }
}

impl Capsule {
    pub(crate) fn open(&self) -> bool {
        self.card.is_some()
    }

    pub(crate) fn phase(&self) -> f32 {
        self.motion.value / 100.
    }

    pub(crate) fn step(&mut self, elapsed: f32, reduced: bool) -> bool {
        let goal = if self.open() { 100. } else { 0. };
        if self.motion.value == goal && self.motion.velocity == 0. {
            return false;
        }
        let moving = self.motion.step(goal, elapsed, Motion::Slide, reduced);
        if self.motion.value <= 0. || self.motion.value >= 100. {
            self.motion = Spring::at(self.motion.value.clamp(0., 100.));
            return self.motion.value != goal;
        }
        moving
    }

    pub(crate) fn show(&mut self, card: Card) -> bool {
        if self.card.as_ref() == Some(&card) {
            return false;
        }
        if self.card.as_ref().is_none_or(|old| old.actions != card.actions) {
            self.hover = None;
            self.selected = None;
        }
        self.card = Some(card);
        true
    }

    pub(crate) fn close(&mut self) -> bool {
        self.selected = None;
        self.hover = None;
        self.card.take().is_some()
    }

    pub(crate) fn ready(&self) -> Option<&Card> {
        self.card.as_ref().filter(|_| self.phase() == 1.)
    }

    pub(crate) fn navigate(&mut self, backwards: bool) {
        let Some(card) = &self.card else { return };
        let mut choices = card.choices();
        let count = choices.clone().count();
        let current = choices.clone().position(|choice| self.selected == Some(choice));
        let next = match (current, backwards) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(index), false) => (index + 1) % count,
            (Some(index), true) => (index + count - 1) % count,
        };
        self.hover = None;
        self.selected = choices.nth(next);
    }

    pub(crate) fn panel(&self, view: View, area: Rect) -> Rect {
        let [left, top, right, bottom] =
            view.dip_rect(area.x, area.y, area.x + area.width, area.y + area.height);
        let width = right - left;
        let height = bottom - top;
        use harbor_dock_core::reflection::Edge;
        let vertical = matches!(view.dock_edge, Edge::Left | Edge::Right);
        let (inset, margin) = if vertical { (4., 4.) } else { (3., 7.) };
        let inset = inset + (5. - inset) * self.phase();
        let margin = margin + (5. - margin) * self.phase();
        Rect {
            x: left + inset,
            y: top + margin,
            width: width - 2. * inset,
            height: height - 2. * margin,
        }
    }

    pub(crate) fn hit(&self, view: View, area: Rect, horizontal: i32, vertical: i32) -> Option<Choice> {
        let card = self.ready()?;
        let factor = 96. / view.dpi as f32;
        let along = horizontal as f32 * factor;
        let depth = vertical as f32 * factor;
        card.buttons(self.panel(view, area)).find_map(|(choice, bounds)| {
            ((bounds.x..bounds.x + bounds.width).contains(&along)
                && (bounds.y..bounds.y + bounds.height).contains(&depth))
            .then_some(choice)
        })
    }
}
