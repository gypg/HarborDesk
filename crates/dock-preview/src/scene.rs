//! Bottom Dock geometry. Built-in artwork keeps its logical handle as items move visually.
use harbor_dock_core::surface::{bottom_surface, Surface, SurfaceInput, HEADROOM};
use harbor_dock_core::{
    self as dock, Motion, Rect, Spring, Tile, BAR_HEIGHT, GAP, ICON, ICON_BOTTOM, MAX_SCALE,
    PADDING,
};
use harbor_dock_pins::{Builtin, Key, Layout};
use crate::pin_art::PinArt;
pub const WIDTH: usize = 860;
pub const HEIGHT: usize = 260;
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
    scales: Vec<Spring>,
    pub order: Vec<usize>,
    keys: Vec<Key>,
    names: Vec<String>,
    pin_art: Vec<Option<PinArt>>,
    kinds: Vec<Tile>,
    rest: Vec<Rect>,
    anchor: Spring,
    pub left: f32,
    pub width: f32,
    pub slots: Vec<Rect>,
    pointer: Option<(f32, f32)>,
    pub hot: Option<usize>,
    pub drag_marker: Option<f32>,
}
impl Default for Scene {
    fn default() -> Self {
        Self::from_layout(&Layout::default())
    }
}
impl Scene {
    pub fn from_layout(layout: &Layout) -> Self {
        Self::from_cached_layout(layout,&[])
    }
    pub(crate) fn artwork_for(&self,layout:&Layout)->Vec<(Key,harbor_dock_pins::Program,PinArt)> {
        self.keys.iter().enumerate().filter_map(|(i,&k)| Some((k,layout.program(k)?.clone(),self.pin_art(i)?.clone()))).collect()
    }
    pub(crate) fn from_cached_layout(layout:&Layout, cache:&[(Key,harbor_dock_pins::Program,PinArt)])->Self {
        let mut keys: Vec<_> = Builtin::ALL.into_iter().map(Key::Builtin).collect();
        let mut user: Vec<_> = layout
            .order()
            .iter()
            .filter_map(|k| {
                if let Key::App(id) = k {
                    Some(*id)
                } else {
                    None
                }
            })
            .collect();
        user.sort_unstable();
        keys.extend(user.into_iter().map(Key::App));
        let order: Vec<_> = layout
            .order()
            .iter()
            .map(|k| keys.iter().position(|v| v == k).expect("validated layout"))
            .collect();
        let kinds: Vec<_> = order
            .iter()
            .map(|&i| if i == 4 { Tile::Separator } else { Tile::Icon })
            .collect();
        let rest = (0..order.len())
            .map(|i| dock::slot(&kinds, i, GAP))
            .collect();
        let names = keys
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                NAMES
                    .get(i)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| layout.program(k).expect("validated app").title())
            })
            .collect();
        let pin_art = keys
            .iter()
            .map(|&key| {
                layout
                    .program(key)
                    .map(|p| cache.iter().find(|(k,program,_)|*k==key && program==p).map(|(_,_,a)|a.clone()).unwrap_or_else(||crate::pin_art::load(p)))
            })
            .collect();
        let w = dock::width(&kinds, GAP);
        let left = (WIDTH as f32 - w) / 2.;
        let mut s = Self {
            scales: vec![Spring::at(1.); keys.len()],
            anchor: Spring::at(left),
            left,
            width: w,
            slots: vec![Rect::default(); keys.len()],
            order,
            keys,
            kinds,
            rest,
            names,
            pin_art,
            pointer: None,
            hot: None,
            drag_marker: None,
        };
        s.layout();
        s
    }
    pub fn key(&self, id: usize) -> Option<Key> {
        self.keys.get(id).copied()
    }
    pub fn handle(&self, key: Key) -> Option<usize> {
        self.keys.iter().position(|k| *k == key)
    }
    pub fn name(&self, id: usize) -> &str {
        self.names.get(id).map(String::as_str).unwrap_or("")
    }
    pub(crate) fn pin_art(&self, id: usize) -> Option<&PinArt> {
        self.pin_art.get(id).and_then(Option::as_ref)
    }
    /// Slot for a keyboard step in visible order; the separator never holds focus.
    pub fn navigate(&self, selected: Option<usize>, back: bool) -> usize {
        let n = self.order.len();
        let mut p = selected
            .and_then(|k| self.order.iter().position(|v| *v == k))
            .unwrap_or(if back { 0 } else { n - 1 });
        loop {
            p = (p + if back { n - 1 } else { 1 }) % n;
            if self.order[p] != 4 {
                return self.order[p];
            }
        }
    }
    pub fn insertion(&self, x: f32, y: f32, skip: Option<usize>) -> Option<usize> {
        if !(self.left - 8.0..=self.left + self.width + 8.0).contains(&x)
            || !(HEADROOM - ICON * (MAX_SCALE - 1.0)..=HEADROOM + BAR_HEIGHT).contains(&y)
        {
            return None;
        }
        Some(
            self.order
                .iter()
                .filter(|id| Some(**id) != skip)
                .take_while(|&&id| {
                    let r = self.slots[id];
                    x >= r.x + r.width / 2.
                })
                .count(),
        )
    }
    fn layout(&mut self) {
        self.width = 2. * PADDING
            + GAP * (self.order.len() - 1) as f32
            + self
                .order
                .iter()
                .zip(&self.kinds)
                .map(|(&id, k)| k.width(self.scales[id].value))
                .sum::<f32>();
        self.left = self
            .anchor
            .value
            .clamp(0., (WIDTH as f32 - self.width).max(0.));
        let mut x = PADDING;
        for (&i, k) in self.order.iter().zip(&self.kinds) {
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
        for (position, &id) in self.order.iter().enumerate() {
            let r = self.slots[id];
            let ax = r.x - self.left;
            let rw = self.rest[position].width;
            if q < ax {
                return rest - (ax - q);
            }
            if q < ax + r.width + GAP || position + 1 == self.order.len() {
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
        self.order.iter().copied().find(|&i| {
            let r = self.slots[i];
            i != 4 && x >= r.x - GAP / 2. && x < r.x + r.width + GAP / 2.
        })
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
        for (p, &i) in self.order.iter().enumerate() {
            let k = self.kinds[p];
            let slot = self.rest[p];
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
mod motion_parity;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_edge_across_divider_preserves_identity_visual_hit_and_keyboard_order() {
        let mut l = Layout::default();
        let key = Key::Builtin(Builtin::Edge);
        assert!(l.move_to(key, 6));
        let mut s = Scene::from_layout(&l);
        assert_eq!(s.handle(key), Some(2));
        assert_eq!(s.key(2), Some(key));
        assert_eq!(s.order.last(), Some(&2));
        assert_eq!(s.navigate(Some(6), false), 2);
        assert_eq!(s.navigate(Some(2), false), 0);
        assert_eq!(s.navigate(Some(5), true), 3);
        let mid = s.slots[2].x + s.slots[2].width / 2.;
        assert_eq!(s.hit(mid, 120.), Some(2));
        s.pointer(Some((mid, 120.)));
        for _ in 0..50 {
            s.step(1. / 60., false);
        }
        assert_eq!(s.hot, Some(2));
        let r = s.slots[4];
        assert_eq!(s.hit(r.x + r.width / 2., 120.), None);
        assert_eq!(s.insertion(3., 2., Some(2)), None);
        assert_eq!(s.insertion(s.left + 1., 120., Some(2)), Some(0));
        assert_eq!(s.insertion(s.left + s.width - 1., 120., Some(2)), Some(6));
    }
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

    #[test]
    fn missing_local_executable_gets_cached_app_badge_without_changing_builtins() {
        let root = std::env::temp_dir().join(format!(
            "harbordesk-pin-art-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("missing-icon.exe");
        std::fs::write(&exe, []).unwrap();

        let program = harbor_dock_pins::Program::resolve(&exe).unwrap();
        let mut layout = Layout::default();
        let key = layout.pin(program, 0).unwrap();
        let scene = Scene::from_layout(&layout);

        assert_eq!(scene.key(0), Some(Key::Builtin(Builtin::Start)));
        assert_eq!(scene.handle(key), Some(7));
        let art = scene.pin_art(7).expect("user app always owns cached artwork");
        assert!(art.is_badge());
        assert_eq!(scene.drag_marker, None);

        std::fs::remove_dir_all(root).unwrap();
    }
}
