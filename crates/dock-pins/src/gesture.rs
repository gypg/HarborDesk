//! Pointer samples are client pixels, not DIPs. A latched drag never becomes a click again.
use crate::Key;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Cancel,
    Click(Key),
    Move { key: Key, to: usize },
}
#[derive(Default, Debug)]
pub struct Gesture(Option<Press>);
#[derive(Debug)]
struct Press {
    key: Key,
    at: [i32; 2],
    slop: [u32; 2],
    drag: bool,
}
impl Gesture {
    pub fn begin(&mut self, key: Key, at: [i32; 2], system_slop: [i32; 2]) {
        self.0 = Some(Press {
            key,
            at,
            slop: system_slop.map(|v| v.max(1) as u32),
            drag: false,
        })
    }
    pub fn moved(&mut self, pt: [i32; 2]) -> Option<Key> {
        let p = self.0.as_mut()?;
        p.drag |= pt[0].abs_diff(p.at[0]) >= p.slop[0] || pt[1].abs_diff(p.at[1]) >= p.slop[1];
        p.drag.then_some(p.key)
    }
    pub fn dragging(&self) -> Option<Key> {
        self.0.as_ref().filter(|p| p.drag).map(|p| p.key)
    }
    pub fn cancel(&mut self) -> bool {
        self.0.take().is_some()
    }
    pub fn release(&mut self, hit: Option<Key>, to: Option<usize>) -> End {
        match self.0.take() {
            Some(p) if p.drag => to.map_or(End::Cancel, |to| End::Move { key: p.key, to }),
            Some(p) if hit == Some(p.key) => End::Click(p.key),
            _ => End::Cancel,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn returning_to_origin_after_threshold_never_launches() {
        let mut g = Gesture::default();
        let k = Key::App(7);
        g.begin(k, [23, 18], [4, 6]);
        assert_eq!(g.moved([26, 23]), None);
        assert_eq!(g.moved([27, 18]), Some(k));
        assert_eq!(g.moved([23, 18]), Some(k));
        assert_eq!(g.release(Some(k), Some(0)), End::Move { key: k, to: 0 });
        assert_eq!(g.release(Some(k), None), End::Cancel);
    }
    #[test]
    fn clicks_crossed_slots_escape_capture_loss_and_outside_drop() {
        let mut g = Gesture::default();
        let k = Key::App(1);
        let start = |g: &mut Gesture| g.begin(k, [0, 0], [4, 4]);
        start(&mut g);
        assert_eq!(g.release(Some(k), None), End::Click(k));
        start(&mut g);
        assert_eq!(g.release(Some(Key::App(2)), Some(2)), End::Cancel);
        start(&mut g);
        g.moved([0, 4]);
        assert_eq!(g.release(None, None), End::Cancel);
        start(&mut g);
        g.moved([5, 0]);
        assert!(g.cancel());
        assert_eq!(g.release(Some(k), Some(1)), End::Cancel);
    }
}
