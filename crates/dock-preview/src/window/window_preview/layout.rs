use super::{AppWindow, Edge, WinRect, WinSize, WindowTarget};

pub(super) const HEADER: f32 = 34.0;
pub(super) const PAD: f32 = 8.0;
pub(super) const FOOTER: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Activate,
    Minimize,
    Restore,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Window(WindowTarget, Action),
    Media(WindowTarget, u64, harbor_activity_island::MusicAction),
    Page(usize),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Anchor {
    pub work: WinRect,
    pub icon: WinRect,
    pub scale: f32,
    pub edge: Edge,
    pub macos: bool,
}

pub(super) struct Layout {
    pub anchor: Anchor,
    pub screen: WinRect,
    pub cards: Vec<WinRect>,
    pub page: usize,
    pub pages: usize,
    pub first: usize,
    pub columns: usize,
    pub capacity: usize,
}

pub(super) fn contains(rect: WinRect, horizontal: i32, vertical: i32) -> bool {
    (rect.left..rect.right).contains(&horizontal) && (rect.top..rect.bottom).contains(&vertical)
}

pub(super) fn buttons(width: f32, macos: bool) -> (f32, f32) {
    if macos {
        (40.0, 16.0)
    } else {
        (width - 42.0, width - 17.0)
    }
}

impl Layout {
    pub fn new(anchor: Anchor, total: usize, requested: usize) -> Option<Self> {
        let Anchor {
            work,
            icon,
            scale,
            edge,
            macos,
        } = anchor;
        let pixels = |dip: f32| (dip * scale).round() as i32;
        let gap = pixels(8.0);
        let mut space = WinRect {
            left: work.left + gap,
            top: work.top + gap,
            right: work.right - gap,
            bottom: work.bottom - gap,
        };
        match edge {
            Edge::Bottom => space.bottom = space.bottom.min(icon.top - gap),
            Edge::Top => space.top = space.top.max(icon.bottom + gap),
            Edge::Left => space.left = space.left.max(icon.right + gap),
            Edge::Right => space.right = space.right.min(icon.left - gap),
        }
        let available_width = space.right - space.left;
        let available_height = space.bottom - space.top;
        if total == 0 || available_width < pixels(124.0) || available_height < pixels(90.0) {
            return None;
        }
        let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
        let width = pixels(if macos { 232.0 } else { 258.0 }).min(available_width);
        let height = pixels(if macos { 164.0 } else { 182.0 }).min(available_height);
        let capacity = if horizontal {
            ((available_width + gap) / (width + gap)).clamp(1, 5)
        } else {
            ((available_height + gap) / (height + gap)).clamp(1, 4)
        } as usize;
        let pages = total.div_ceil(capacity);
        let page = requested.min(pages - 1);
        let first = page * capacity;
        let count = (total - first).min(capacity) as i32;
        let footer = if pages > 1 { pixels(FOOTER) } else { 0 };
        let slots = total.min(capacity) as i32;
        let rows = if horizontal { 1 } else { slots };
        let cols = if horizontal { slots } else { 1 };
        let height = height.min((available_height - footer - gap * (rows - 1)) / rows);
        let panel_width = (width + gap) * cols - gap;
        let panel_height = (height + gap) * rows - gap + footer;
        let left = match edge {
            Edge::Left => space.left,
            Edge::Right => space.right - panel_width,
            _ => ((icon.left + icon.right - panel_width) / 2)
                .clamp(space.left, space.right - panel_width),
        };
        let top = match edge {
            Edge::Top => space.top,
            Edge::Bottom => space.bottom - panel_height,
            _ => ((icon.top + icon.bottom - panel_height) / 2)
                .clamp(space.top, space.bottom - panel_height),
        };
        let screen = WinRect {
            left,
            top,
            right: left + panel_width,
            bottom: top + panel_height,
        };
        let cards = (0..count)
            .map(|index| {
                let left =
                    (index % cols) * (width + gap) + (cols - count).max(0) * (width + gap) / 2;
                let top =
                    (index / cols) * (height + gap) + (rows - count).max(0) * (height + gap) / 2;
                WinRect {
                    left,
                    top,
                    right: left + width,
                    bottom: top + height,
                }
            })
            .collect();
        Some(Self {
            anchor,
            screen,
            cards,
            page,
            pages,
            first,
            columns: cols as usize,
            capacity,
        })
    }

    pub fn grid(anchor: Anchor, total: usize, requested: usize) -> Option<Self> {
        let work = anchor.work;
        let pixels = |dip: f32| (dip * anchor.scale).round() as i32;
        let gap = pixels(if anchor.macos { 14.0 } else { 12.0 });
        let available_width = work.right - work.left - 4 * gap;
        let available_height = work.bottom - work.top - 4 * gap - pixels(HEADER + FOOTER);
        if available_width < pixels(128.0) || available_height < pixels(100.0) {
            return None;
        }
        let max_cols = ((available_width + gap) / (pixels(260.0) + gap)).clamp(1, 4);
        let max_rows = ((available_height + gap) / (pixels(172.0) + gap)).clamp(1, 3);
        let slots = total.max(1).min((max_rows * max_cols) as usize);
        let columns = (slots as f32).sqrt().ceil() as usize;
        let columns = columns
            .max(slots.div_ceil(max_rows as usize))
            .min(max_cols as usize);
        let rows = slots.div_ceil(columns);
        let capacity = columns * rows;
        let pages = total.max(1).div_ceil(capacity);
        let page = requested.min(pages - 1);
        let first = page * capacity;
        let count = (total - first).min(capacity);
        let width = ((available_width + gap) / columns as i32 - gap).min(pixels(444.0));
        let height = ((available_height + gap) / rows as i32 - gap).min(width * 2 / 3);
        let panel_width = (width + gap) * columns as i32 + gap;
        let panel_height = (height + gap) * rows as i32 + gap + pixels(HEADER + FOOTER);
        let left = work.left + (work.right - work.left - panel_width) / 2;
        let top = work.top + (work.bottom - work.top - panel_height) / 2;
        let cards = (0..count)
            .map(|index| {
                let row = index / columns;
                let row_size = (count - row * columns).min(columns);
                let inset = (columns - row_size) as i32 * (width + gap) / 2;
                let left = gap + inset + (index % columns) as i32 * (width + gap);
                let top = pixels(HEADER) + gap + row as i32 * (height + gap);
                WinRect {
                    left,
                    top,
                    right: left + width,
                    bottom: top + height,
                }
            })
            .collect();
        Some(Self {
            anchor,
            screen: WinRect {
                left,
                top,
                right: left + panel_width,
                bottom: top + panel_height,
            },
            cards,
            page,
            pages,
            first,
            columns,
            capacity,
        })
    }

    pub fn over_bridge(&self, horizontal: i32, vertical: i32) -> bool {
        let mut bridge = self.screen;
        let icon = self.anchor.icon;
        let pad = (6.0 * self.anchor.scale).round() as i32;
        match self.anchor.edge {
            Edge::Top => bridge.top = icon.bottom - pad,
            Edge::Bottom => bridge.bottom = icon.top + pad,
            Edge::Left => bridge.left = icon.right - pad,
            Edge::Right => bridge.right = icon.left + pad,
        }
        contains(bridge, horizontal, vertical) || contains(icon, horizontal, vertical)
    }

    pub fn page_buttons(&self) -> impl Iterator<Item = (Hit, WinRect)> {
        let scale = self.anchor.scale;
        let width = self.screen.right - self.screen.left;
        let height = self.screen.bottom - self.screen.top;
        let size = (32.0 * scale).round() as i32;
        let bounds = |left| WinRect {
            left,
            top: height - (FOOTER * scale).round() as i32,
            right: left + size,
            bottom: height,
        };
        [
            self.page
                .checked_sub(1)
                .map(|page| (Hit::Page(page), bounds(0))),
            (self.page + 1 < self.pages).then(|| (Hit::Page(self.page + 1), bounds(width - size))),
        ]
        .into_iter()
        .flatten()
    }

    pub fn window_buttons(&self, card: WinRect, window: &AppWindow) -> [(Hit, WinRect); 2] {
        let scale = self.anchor.scale;
        let (minimize, close) = buttons((card.right - card.left) as f32 / scale, self.anchor.macos);
        let bounds = |center: f32| WinRect {
            left: card.left + ((center - 12.0) * scale).floor() as i32 + 1,
            right: card.left + ((center + 12.0) * scale).ceil() as i32,
            top: card.top + ((HEADER / 2.0 - 12.0) * scale).floor() as i32 + 1,
            bottom: card.top + ((HEADER / 2.0 + 12.0) * scale).ceil() as i32,
        };
        let action = if window.minimized {
            Action::Restore
        } else {
            Action::Minimize
        };
        [
            (Hit::Window(window.target, action), bounds(minimize)),
            (Hit::Window(window.target, Action::Close), bounds(close)),
        ]
    }

    pub fn hit(&self, windows: &[AppWindow], horizontal: i32, vertical: i32) -> Option<Hit> {
        let width = self.screen.right - self.screen.left;
        let height = self.screen.bottom - self.screen.top;
        if !(0..width).contains(&horizontal) || !(0..height).contains(&vertical) {
            return None;
        }
        if self.pages > 1 && vertical >= height - (FOOTER * self.anchor.scale).round() as i32 {
            return self
                .page_buttons()
                .find_map(|(hit, area)| contains(area, horizontal, vertical).then_some(hit));
        }
        let index = self
            .cards
            .iter()
            .position(|&card| contains(card, horizontal, vertical))?;
        let card = self.cards[index];
        let window = windows.get(self.first + index)?;
        self.window_buttons(card, window)
            .into_iter()
            .find_map(|(hit, area)| contains(area, horizontal, vertical).then_some(hit))
            .or(Some(Hit::Window(window.target, Action::Activate)))
    }
}

pub(super) fn thumbnail_rect(
    card: WinRect,
    source: WinSize,
    scale: f32,
    minimized: bool,
) -> Option<WinRect> {
    let pad = ((PAD + 2.0) * scale).round() as i32;
    let top = card.top + ((HEADER + 2.0) * scale).round() as i32;
    let bottom = card.bottom
        - pad
        - if minimized {
            (21.0 * scale).round() as i32
        } else {
            0
        };
    let width = card.right - card.left - 2 * pad;
    let height = bottom - top;
    if source.cx < 1 || source.cy < 1 || width < 1 || height < 1 {
        return None;
    }
    let ratio = (width as f32 / source.cx as f32)
        .min(height as f32 / source.cy as f32)
        .min(1.0);
    let fitted_width = ((source.cx as f32 * ratio).round() as i32).max(1);
    let fitted_height = ((source.cy as f32 * ratio).round() as i32).max(1);
    let left = card.left + pad + (width - fitted_width) / 2;
    let top = top + (height - fitted_height) / 2;
    Some(WinRect {
        left,
        top,
        right: left + fitted_width,
        bottom: top + fitted_height,
    })
}
