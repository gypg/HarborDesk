//! Rust port of Lume's DockWindow geometry and DockSpring (AGPL-3.0; see NOTICE.md).
pub mod popup;

pub const ICON: f32 = 58.0;
pub const GAP: f32 = 10.0;
pub const PADDING: f32 = 24.0;
pub const BAR_HEIGHT: f32 = 100.0;
pub const ICON_BOTTOM: f32 = 21.0;
pub const REACH: f32 = 2.8;
pub const MAX_SCALE: f32 = 1.5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tile {
    Icon,
    Separator,
}
impl Tile {
    pub fn width(self, scale: f32) -> f32 {
        if self == Self::Separator {
            1.0
        } else {
            ICON * scale
        }
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub fn width(items: &[Tile], spacing: f32) -> f32 {
    items.iter().enumerate().fold(2.0 * PADDING, |w, (i, t)| {
        w + (t.width(1.0) + if i == 0 { 0.0 } else { spacing })
    })
}
pub fn slot(items: &[Tile], index: usize, spacing: f32) -> Rect {
    let x = items
        .iter()
        .take(index)
        .fold(PADDING, |x, t| x + (t.width(1.0) + spacing));
    Rect {
        x,
        y: BAR_HEIGHT - ICON_BOTTOM - ICON,
        width: items.get(index).map_or(0.0, |t| t.width(1.0)),
        height: ICON,
    }
}
pub fn hit(items: &[Tile], x: f32, y: f32) -> Option<usize> {
    if !(0.0..BAR_HEIGHT).contains(&y) {
        return None;
    }
    // One prefix walk (O(n)) instead of recomputing Slot for each candidate.
    let mut start = PADDING;
    for (i, t) in items.iter().enumerate() {
        let w = t.width(1.0);
        if *t != Tile::Separator && x >= start - GAP / 2.0 && x < start + w + GAP / 2.0 {
            return Some(i);
        }
        start += w + GAP;
    }
    None
}
/// `distance` is the absolute pointer-to-rest-slot-center distance in DIPs.
pub fn magnification(distance: f32, spacing: f32) -> f32 {
    let t = distance / (ICON + spacing) / REACH;
    if t >= 1.0 {
        1.0
    } else {
        let k = 1.0 - t * t;
        1.0 + (MAX_SCALE - 1.0) * (k * k)
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Motion {
    Scale,
    Slide,
}
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
}
impl Spring {
    pub const fn at(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
        }
    }
    /// Same closed-form damped spring as upstream. Changing target must preserve momentum.
    pub fn step(&mut self, target: f32, dt: f32, profile: Motion, reduced: bool) -> bool {
        let (omega, zeta, epsilon): (f32, f32, f32) = match profile {
            Motion::Scale => (24.0, 0.68, 0.0005),
            Motion::Slide => (26.0, 0.78, 0.05),
        };
        if reduced {
            *self = Self::at(target);
            return false;
        }
        if dt <= 0.0 {
            return self.value != target || self.velocity != 0.0;
        }
        let decay = zeta * omega;
        let frequency = omega * (1.0 - zeta * zeta).sqrt();
        let displacement = self.value - target;
        let attenuation = (-decay * dt).exp();
        let (sine, cosine) = (frequency * dt).sin_cos();
        let v = self.velocity;
        self.value = target
            + attenuation * (displacement * cosine + (v + decay * displacement) * sine / frequency);
        self.velocity = attenuation
            * (v * cosine - (decay * v + omega * omega * displacement) * sine / frequency);
        if (self.value - target).abs() <= epsilon && self.velocity.abs() <= epsilon * omega {
            *self = Self::at(target);
            false
        } else {
            true
        }
    }
}

pub mod reflection;
pub mod surface;
