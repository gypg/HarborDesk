use super::{Areas, Rect, Zone};

pub(super) const INSET: f32 = 2.0;
const PLATE_COUNT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Plate {
    pub bounds: Rect,
    pub radius: f32,
}

impl Plate {
    fn from_bounds(bounds: Rect) -> Option<Self> {
        valid_rect(bounds).then_some(Self {
            bounds,
            radius: bounds.width.min(bounds.height) * 0.5,
        })
    }

    fn from_area(area: Rect) -> Option<Self> {
        if !valid_rect(area) {
            return None;
        }
        Self::from_bounds(Rect {
            x: area.x + INSET,
            y: area.y + INSET,
            width: area.width - 2.0 * INSET,
            height: area.height - 2.0 * INSET,
        })
    }

    pub(crate) fn contains(self, along: f32, depth: f32) -> bool {
        if !rect_contains(self.bounds, along, depth) {
            return false;
        }
        let radius = f64::from(self.radius);
        let local_along = f64::from(along) - f64::from(self.bounds.x);
        let local_depth = f64::from(depth) - f64::from(self.bounds.y);
        let closest_along = local_along.clamp(radius, f64::from(self.bounds.width) - radius);
        let closest_depth = local_depth.clamp(radius, f64::from(self.bounds.height) - radius);
        (local_along - closest_along).hypot(local_depth - closest_depth) <= radius
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hit {
    Target(Zone),
    Background,
    Outside,
}

pub(crate) struct Geometry<'areas> {
    plates: [Option<Plate>; PLATE_COUNT],
    areas: &'areas Areas,
}

impl Geometry<'_> {
    pub(crate) fn backgrounds(&self) -> impl Iterator<Item = Plate> + '_ {
        self.plates.iter().flatten().copied()
    }

    pub(crate) fn contains_background(&self, along: f32, depth: f32) -> bool {
        self.backgrounds().any(|plate| plate.contains(along, depth))
    }

    pub(crate) fn target_at(&self, along: f32, depth: f32) -> Option<Zone> {
        self.areas
            .all()
            .find_map(|(zone, area)| rect_contains(area, along, depth).then_some(zone))
    }

    pub(crate) fn hit(&self, along: f32, depth: f32) -> Hit {
        if let Some(zone) = self.target_at(along, depth) {
            Hit::Target(zone)
        } else if self.contains_background(along, depth) {
            Hit::Background
        } else {
            Hit::Outside
        }
    }
}

pub(crate) fn geometry(areas: &Areas, joined: bool) -> Geometry<'_> {
    let mut plates = [None; PLATE_COUNT];
    let sources = areas.islands.iter().copied().chain(areas.entry);
    for (slot, area) in plates.iter_mut().zip(sources) {
        *slot = Plate::from_area(area);
    }
    if joined {
        let envelope = plates
            .iter()
            .flatten()
            .map(|plate| plate.bounds)
            .reduce(enclose);
        if let Some(plate) = envelope.and_then(Plate::from_bounds) {
            plates = [Some(plate), None, None, None];
        }
    }
    Geometry { plates, areas }
}

fn enclose(first: Rect, second: Rect) -> Rect {
    let left = first.x.min(second.x);
    let top = first.y.min(second.y);
    let right = (first.x + first.width).max(second.x + second.width);
    let bottom = (first.y + first.height).max(second.y + second.height);
    Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

fn valid_rect(area: Rect) -> bool {
    area.x.is_finite()
        && area.y.is_finite()
        && area.width.is_finite()
        && area.height.is_finite()
        && area.width > 0.0
        && area.height > 0.0
        && (area.x + area.width).is_finite()
        && (area.y + area.height).is_finite()
        && area.x + area.width > area.x
        && area.y + area.height > area.y
}

fn rect_contains(area: Rect, along: f32, depth: f32) -> bool {
    valid_rect(area)
        && (area.x..area.x + area.width).contains(&along)
        && (area.y..area.y + area.height).contains(&depth)
}

#[cfg(test)]
#[path = "plates_tests.rs"]
mod tests;
