use super::{Edge, View};

pub(super) struct Slide {
    position: f32,
    target: f32,
}

impl Slide {
    pub fn visible() -> Self {
        Self {
            position: 1.0,
            target: 1.0,
        }
    }

    pub fn retarget(&mut self, visible: bool, animated: bool) {
        self.target = if visible { 1.0 } else { 0.0 };
        if !animated {
            self.position = self.target;
        }
    }

    pub fn moving(&self) -> bool {
        self.position != self.target
    }

    pub fn advance(&mut self, seconds: f32, reduced: bool, classic: bool) -> bool {
        let duration = if classic { 0.22 } else { 0.17 };
        let amount = if reduced {
            1.0
        } else {
            seconds.max(0.0) / duration
        };
        self.position = if self.target > self.position {
            (self.position + amount).min(self.target)
        } else {
            (self.position - amount).max(self.target)
        };
        self.moving()
    }

    pub fn view(&self, mut view: View) -> View {
        let progress = self.position;
        let depth = match view.dock_edge {
            Edge::Top | Edge::Bottom => view.h,
            Edge::Left | Edge::Right => view.w,
        };
        let travel = (depth - view.px(18.)).max(view.px(126.));
        let offset = ((1.0 - progress * progress * (3.0 - 2.0 * progress)) * travel as f32).round() as i32;
        match view.dock_edge {
            Edge::Bottom => view.oy += offset,
            Edge::Top => view.oy -= offset,
            Edge::Left => view.ox -= offset,
            Edge::Right => view.ox += offset,
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_reversal_keeps_the_displayed_position_and_input_on_all_edges() {
        for edge in [Edge::Top, Edge::Left, Edge::Right, Edge::Bottom] {
            for classic in [false, true] {
                let vertical = matches!(edge, Edge::Left | Edge::Right);
                let size = if vertical { (240, 1290) } else { (1290, 240) };
                let view = View::strip_on(size.0, size.1, edge);
                let mut slide = Slide::visible();
                for _ in 0..5 {
                    slide.retarget(false, true);
                    assert!(slide.advance(0.07, false, classic));
                    let partial = slide.view(view);
                    assert_ne!((partial.ox, partial.oy), (view.ox, view.oy));
                    let bounds = partial.rect(420., 95., 460., 135.);
                    let (along, depth) = partial.pos(
                        (bounds.left + bounds.right) / 2,
                        (bounds.top + bounds.bottom) / 2,
                    );
                    assert!((along - 440.0).abs() < 1.0 && (depth - 115.0).abs() < 1.0);
                    slide.retarget(true, true);
                    let reversed = slide.view(view);
                    assert_eq!((partial.ox, partial.oy), (reversed.ox, reversed.oy));
                    assert!(!slide.advance(0.08, false, classic));
                    let settled = slide.view(view);
                    assert_eq!((settled.ox, settled.oy), (view.ox, view.oy));
                }
            }
        }
    }

    #[test]
    fn fullscreen_interrupt_and_reduced_motion_cancel_in_flight_frames() {
        let mut slide = Slide::visible();
        slide.retarget(false, true);
        slide.advance(0.04, false, true);
        slide.retarget(true, true);
        slide.advance(0.01, false, true);
        slide.retarget(false, false);
        assert!(!slide.advance(0.3, false, true));
        assert_eq!(slide.position, 0.0);
        slide.retarget(true, true);
        assert!(!slide.advance(0.01, true, true));
        assert_eq!(slide.position, 1.0);
    }
}
