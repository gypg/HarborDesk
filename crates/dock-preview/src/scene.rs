//! Fixed bottom Dock: animated geometry and hit areas only (no window state).
use harbor_dock_core::surface::{bottom_surface, Surface, SurfaceInput, HEADROOM};
use harbor_dock_core::{
    self as dock, Motion, Rect, Spring, Tile, BAR_HEIGHT, GAP, ICON, ICON_BOTTOM, MAX_SCALE,
    PADDING,
};
pub const WIDTH: usize = 860;
pub const HEIGHT: usize = 260;
pub const KINDS: [Tile; 7] = [
    Tile::Icon,
    Tile::Icon,
    Tile::Icon,
    Tile::Icon,
    Tile::Separator,
    Tile::Icon,
    Tile::Icon,
];
pub const NAMES: [&str; 7] = [
    "开始",
    "外观设置",
    "Edge",
    "音乐文件夹",
    "分隔线",
    "启动台",
    "控制中心",
];
#[derive(Clone)]
pub struct Scene {
    scales: [Spring; 7],
    anchor: Spring,
    pub left: f32,
    pub width: f32,
    pub slots: [Rect; 7],
    pointer: Option<(f32, f32)>,
    pub hot: Option<usize>,
}
impl Default for Scene {
    fn default() -> Self {
        let w = dock::width(&KINDS, GAP);
        let left = (WIDTH as f32 - w) / 2.;
        let mut s = Self {
            scales: [Spring::at(1.); 7],
            anchor: Spring::at(left),
            left,
            width: w,
            slots: [Rect::default(); 7],
            pointer: None,
            hot: None,
        };
        s.layout();
        s
    }
}
impl Scene {
    fn layout(&mut self) {
        self.width = 2. * PADDING
            + GAP * (KINDS.len() - 1) as f32
            + KINDS
                .iter()
                .enumerate()
                .map(|(i, k)| k.width(self.scales[i].value))
                .sum::<f32>();
        self.left = self
            .anchor
            .value
            .clamp(0., (WIDTH as f32 - self.width).max(0.));
        let mut x = PADDING;
        for (i, k) in KINDS.iter().enumerate() {
            let w = k.width(self.scales[i].value);
            let (y, h) = if *k == Tile::Separator {
                (HEADROOM + 12., BAR_HEIGHT - 24.)
            } else {
                (HEADROOM + BAR_HEIGHT - ICON_BOTTOM - w, w)
            };
            self.slots[i] = Rect {
                x: self.left + x,
                y,
                width: w,
                height: h,
            };
            x += w + GAP;
        }
    }
    fn rest_of(&self, x: f32) -> f32 {
        let mut rest = PADDING;
        let q = x - self.left;
        for (i, r) in self.slots.iter().enumerate() {
            let ax = r.x - self.left;
            let rw = KINDS[i].width(1.);
            if q < ax {
                return rest - (ax - q);
            }
            if q < ax + r.width + GAP || i == 6 {
                return rest + (q - ax) / (r.width + GAP) * (rw + GAP);
            }
            rest += rw + GAP;
        }
        q
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if !(HEADROOM - ICON * (MAX_SCALE - 1.)..=HEADROOM + BAR_HEIGHT).contains(&y)
            || x < self.left
            || x > self.left + self.width
        {
            return None;
        }
        self.slots
            .iter()
            .enumerate()
            .position(|(i, r)| i != 4 && x >= r.x - GAP / 2. && x < r.x + r.width + GAP / 2.)
    }
    pub fn pointer(&mut self, pos: Option<(f32, f32)>) -> bool {
        let old = (self.pointer, self.hot);
        self.pointer = pos.filter(|&(x, y)| {
            ((HEADROOM..=HEADROOM + BAR_HEIGHT).contains(&y)
                && x >= self.left
                && x <= self.left + self.width)
                || (self.hot.is_some()
                    && (HEADROOM - ICON * (MAX_SCALE - 1.)..=HEADROOM + BAR_HEIGHT).contains(&y)
                    && x >= self.left
                    && x <= self.left + self.width)
        });
        self.hot = self.pointer.and_then(|(x, y)| self.hit(x, y));
        old != (self.pointer, self.hot)
    }
    pub fn step(&mut self, dt: f32, reduced: bool) -> bool {
        let rest = self.pointer.map(|(x, _)| self.rest_of(x));
        let mut moving = false;
        for (i, k) in KINDS.iter().enumerate() {
            let slot = dock::slot(&KINDS, i, GAP);
            let target = match (rest, k) {
                (Some(x), Tile::Icon) => {
                    dock::magnification((x - slot.x - slot.width / 2.).abs(), GAP)
                }
                _ => 1.,
            };
            moving |= self.scales[i].step(target, dt.clamp(0.0005, 0.05), Motion::Scale, reduced);
        }
        self.layout();
        moving |= self.anchor.step(
            ((WIDTH as f32 - self.width) / 2.).max(0.),
            dt.clamp(0.0005, 0.05),
            Motion::Slide,
            reduced,
        );
        self.layout();
        self.hot = self.pointer.and_then(|(x, y)| self.hit(x, y));
        moving
    }
    pub fn surface(&self, dpi: u32) -> Surface {
        bottom_surface(SurfaceInput {
            origin: [0, 0],
            left: self.left,
            width: self.width,
            dpi,
            radius: 34.,
            icon_scale: 100,
            transparent: false,
            covered: false,
        })
        .expect("valid fixed scene")
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    Rest,
    Hover,
    Return,
}
pub fn recording(p: Pose) -> Scene {
    let mut s = Scene::default();
    if p != Pose::Rest {
        for (x, n) in [(390.5, 24), (520., 12), (350., 4)]
            .into_iter()
            .take(if p == Pose::Hover { 1 } else { 3 })
        {
            s.pointer(Some((x, 120.)));
            for _ in 0..n {
                s.step(1. / 60., false);
            }
        }
    }
    s
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_background_and_duplicate_moves_do_not_restart_the_clock() {
        let mut s = Scene::default();
        assert!(!s.pointer(Some((20., 30.))));
        assert!(s.pointer(Some((390., 120.))));
        assert!(!s.pointer(Some((390., 120.))));
        assert!(s.pointer(None));
        assert!(!s.pointer(None));
    }
    #[test]
    fn rest_width_and_clicks() {
        let s = Scene::default();
        assert_eq!((s.left, s.width), (201.5, 457.));
        for (i, r) in s.slots.iter().enumerate() {
            assert_eq!(s.hit(r.x + r.width / 2., 120.), (i != 4).then_some(i));
        }
        assert_eq!(s.hit(390.5, 20.), None);
    }
    #[test]
    fn motion_keeps_visual_and_hit_together() {
        let mut s = recording(Pose::Hover);
        assert!(s.slots[2].width > 84.);
        assert_eq!(s.hot, Some(2));
        let after = recording(Pose::Return);
        assert_ne!(after.slots, s.slots);
        for (i, r) in after.slots.iter().enumerate() {
            assert_eq!(after.hit(r.x + r.width / 2., 120.), (i != 4).then_some(i));
        }
        s.pointer(None);
        for _ in 0..160 {
            s.step(1. / 60., false);
        }
        assert_eq!(s.slots, Scene::default().slots);
    }
    #[test]
    fn reduced_motion_tracks_immediately_and_stops() {
        let mut s = Scene::default();
        s.pointer(Some((390.5, 120.)));
        assert!(!s.step(1. / 60., true));
        assert_eq!(s.slots[2].width, 87.);
        s.pointer(None);
        assert!(!s.step(1. / 60., true));
        assert_eq!(s.slots, Scene::default().slots);
    }
}
