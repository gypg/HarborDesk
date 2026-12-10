//! Lume `dock_popup_bounds.h`: reserve the dock edge, then clamp the popup origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Bounds {
    pub fn width(self) -> i32 {
        self.right.saturating_sub(self.left).max(0)
    }
    pub fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top).max(0)
    }
    pub fn empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Left,
    Right,
    Bottom,
}
pub fn inside(mut work: Bounds, anchor: Bounds, edge: Edge, gap: i32) -> Bounds {
    if anchor.empty() || work.empty() {
        return work;
    }
    match edge {
        Edge::Top => {
            work.top = anchor
                .bottom
                .saturating_add(gap)
                .clamp(work.top, work.bottom)
        }
        Edge::Left => {
            work.left = anchor
                .right
                .saturating_add(gap)
                .clamp(work.left, work.right)
        }
        Edge::Right => work.right = anchor.left.saturating_sub(gap).clamp(work.left, work.right),
        Edge::Bottom => work.bottom = anchor.top.saturating_sub(gap).clamp(work.top, work.bottom),
    }
    work
}
pub fn origin(space: Bounds, a: Bounds, edge: Edge, w: i32, h: i32) -> (i32, i32) {
    let x = match edge {
        Edge::Left => space.left,
        Edge::Right => space.right.saturating_sub(w),
        _ => a.left.saturating_add((a.width() - w.max(0)) / 2),
    };
    let y = match edge {
        Edge::Top => space.top,
        Edge::Bottom => space.bottom.saturating_sub(h),
        _ => a.top.saturating_add((a.height() - h.max(0)) / 2),
    };
    (
        x.clamp(space.left, space.left.max(space.right.saturating_sub(w))),
        y.clamp(space.top, space.top.max(space.bottom.saturating_sub(h))),
    )
}
/// A preview window can be in the middle of the desktop. Prefer above, then
/// below. If neither fits, use the monitor work area instead of hiding buttons.
pub fn place(work: Bounds, a: Bounds, width: i32, height: i32, gap: i32) -> Bounds {
    let above = inside(work, a, Edge::Bottom, gap);
    let below = inside(work, a, Edge::Top, gap);
    let (space, edge) = if above.height() >= height {
        (above, Edge::Bottom)
    } else if below.height() >= height {
        (below, Edge::Top)
    } else {
        (work, Edge::Bottom)
    };
    let w = width.clamp(1, space.width().max(1));
    let h = height.clamp(1, space.height().max(1));
    let (left, top) = origin(space, a, edge, w, h);
    Bounds {
        left,
        top,
        right: left.saturating_add(w),
        bottom: top.saturating_add(h),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn r(l: i32, t: i32, r: i32, b: i32) -> Bounds {
        Bounds {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }
    #[test]
    fn original_lume_cases_include_negative_displays_and_oversize() {
        let work = r(0, 0, 1000, 800);
        for (work, a, edge, g, w, h, xy) in [
            (
                work,
                r(480, 740, 580, 800),
                Edge::Bottom,
                10,
                200,
                150,
                (430, 580),
            ),
            (work, r(0, 0, 80, 30), Edge::Top, 6, 280, 80, (0, 36)),
            (
                r(-1000, -100, 0, 700),
                r(-1000, 50, -950, 150),
                Edge::Left,
                8,
                220,
                100,
                (-942, 50),
            ),
            (
                work,
                r(940, 700, 1000, 790),
                Edge::Right,
                4,
                200,
                200,
                (736, 600),
            ),
            (
                work,
                r(480, 740, 580, 800),
                Edge::Bottom,
                10,
                1600,
                1600,
                (0, 0),
            ),
        ] {
            assert_eq!(origin(inside(work, a, edge, g), a, edge, w, h), xy)
        }
        assert_eq!(inside(work, Bounds::default(), Edge::Bottom, 10), work);
    }
    #[test]
    fn anchor_near_top_flips_and_short_monitor_keeps_close_visible() {
        let w = r(-800, 50, 0, 650);
        assert_eq!(
            place(w, r(-120, 80, -60, 130), 480, 360, 8),
            r(-480, 138, 0, 498)
        );
        assert_eq!(place(w, r(-120, 400, -60, 490), 1200, 750, 8), w);
    }
}
