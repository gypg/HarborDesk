//! 统一 DIP 布局同时用于绘制、命中和 QA。
use crate::{Collection, Layout, Mode};
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}
#[derive(Debug, Clone)]
pub struct Geometry {
    pub tabs: Vec<Rect>,
    pub cells: Vec<(usize, Rect)>,
    pub viewport: Rect,
    pub max_scroll: i32,
}
pub fn layout(
    width: i32,
    height: i32,
    c: &Collection,
    titles: &[String],
    visible: &[usize],
    scroll: i32,
) -> Geometry {
    let mut x = 46;
    let tabs = titles
        .iter()
        .map(|title| {
            let w = (title
                .chars()
                .map(|c| if c as u32 >= 0x2e80 { 13 } else { 7 })
                .sum::<i32>()
                + 24)
                .clamp(56, (width - 101).max(56));
            let r = Rect { x, y: 17, w, h: 38 };
            x += w + 4;
            r
        })
        .collect();
    let viewport = Rect {
        x: 21,
        y: 65,
        w: (width - 42).max(1),
        h: (height - 83).max(1),
    };
    if c.mode == Mode::Collapsed {
        return Geometry {
            tabs,
            cells: Vec::new(),
            viewport,
            max_scroll: 0,
        };
    }
    let scale = c.appearance.icon_scale as f32 / 100.;
    let list = c.layout == Layout::List;
    let cw = if list {
        viewport.w
    } else {
        (44. * scale) as i32
    };
    let ch = if list {
        (42. * scale).max(42.) as i32
    } else if c.appearance.show_names {
        (52.5 * scale + 54.) as i32
    } else {
        cw
    };
    let gap = c.appearance.icon_spacing as i32 / if list { 2 } else { 1 };
    let cols = if list {
        1
    } else {
        ((viewport.w + gap) / (cw + gap)).max(1) as usize
    };
    let rows = visible.len().div_ceil(cols);
    let max_scroll = ((rows as i32) * (ch + gap) - gap + 6 - viewport.h).max(0);
    let left = viewport.x
        + if list {
            0
        } else {
            (viewport.w - (cols as i32 * cw + (cols as i32 - 1) * gap)).max(0) / 2
        };
    let cells = visible
        .iter()
        .enumerate()
        .map(|(n, i)| {
            (
                *i,
                Rect {
                    x: left + (n % cols) as i32 * (cw + gap),
                    y: 67 + (n / cols) as i32 * (ch + gap) - scroll.clamp(0, max_scroll),
                    w: cw,
                    h: ch,
                },
            )
        })
        .collect();
    Geometry {
        tabs,
        cells,
        viewport,
        max_scroll,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DropAction {
    None,
    Reorder {
        host: String,
        tab: String,
        to: usize,
    },
    Detach {
        tab: String,
        x: i32,
        y: i32,
    },
    Merge {
        source: String,
        target: String,
        tab_only: bool,
    },
}
#[derive(Debug, Clone)]
pub struct Drag {
    pub host: String,
    pub tab: String,
    pub start: (i32, i32),
    pub lifted: bool,
    pub whole_group: bool,
}
impl Drag {
    pub fn release(
        &self,
        at: (i32, i32),
        target: Option<&str>,
        slot: Option<usize>,
        inside: bool,
    ) -> DropAction {
        if !self.lifted {
            return DropAction::None;
        }
        if let Some(target) = target.filter(|v| *v != self.host) {
            return DropAction::Merge {
                source: if self.whole_group {
                    self.host.clone()
                } else {
                    self.tab.clone()
                },
                target: target.into(),
                tab_only: !self.whole_group,
            };
        }
        if !self.whole_group {
            if let Some(to) = slot {
                return DropAction::Reorder {
                    host: self.host.clone(),
                    tab: self.tab.clone(),
                    to,
                };
            }
            if !inside {
                return DropAction::Detach {
                    tab: self.tab.clone(),
                    x: at.0 - 80,
                    y: at.1 - 20,
                };
            }
        }
        DropAction::None
    }
}
