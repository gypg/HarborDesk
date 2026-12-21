//! Dock geometry in DIPs across all four screen edges. Screen edges are rounded independently (Lume ScreenRect).
use crate::{reflection::Edge, BAR_HEIGHT};
pub const HEADROOM: f32 = 72.;
/// Default physical strip cross-axis depth matching `HEADROOM + BAR_HEIGHT` (`152` DIPs).
pub const STRIP_DEPTH: f32 = HEADROOM + BAR_HEIGHT;
#[derive(Clone, Copy, Debug)]
pub struct SurfaceInput {
    pub origin: [i32; 2],
    pub left: f32,
    pub width: f32,
    pub dpi: u32,
    pub radius: f32,
    pub icon_scale: u32,
    pub transparent: bool,
    pub covered: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    pub bounds: [i32; 4],
    pub radius_dip: f32,
    pub material_radius: f32,
    pub submit_material: bool,
}
pub fn bottom_surface(i: SurfaceInput) -> Option<Surface> {
    edge_surface(i, Edge::Bottom, STRIP_DEPTH)
}

/// Computes physical Dock bar bounds for any of the four screen edges using
/// Lume's `Physical(slot)` coordinate mapping.
pub fn edge_surface(i: SurfaceInput, edge: Edge, surface_depth: f32) -> Option<Surface> {
    if i.dpi == 0
        || i.width <= 0.
        || i.radius < 0.
        || surface_depth < HEADROOM + BAR_HEIGHT
        || ![i.left, i.width, i.radius, surface_depth]
            .iter()
            .all(|v| v.is_finite())
    {
        return None;
    }
    let px = |v: f32, o: i32| {
        let n = (v * i.dpi as f32 / 96.).round() as f64;
        if !(i32::MIN as f64..=i32::MAX as f64).contains(&n) {
            None
        } else {
            o.checked_add(n as i32)
        }
    };
    let (l, t, r, b) = match edge {
        Edge::Bottom => (i.left, HEADROOM, i.left + i.width, HEADROOM + BAR_HEIGHT),
        Edge::Top => (
            i.left,
            surface_depth - (HEADROOM + BAR_HEIGHT),
            i.left + i.width,
            surface_depth - HEADROOM,
        ),
        Edge::Left => (
            surface_depth - (HEADROOM + BAR_HEIGHT),
            i.left,
            surface_depth - HEADROOM,
            i.left + i.width,
        ),
        Edge::Right => (HEADROOM, i.left, HEADROOM + BAR_HEIGHT, i.left + i.width),
    };
    let radius_dip = i.radius.min(BAR_HEIGHT / 2.);
    Some(Surface {
        bounds: [
            px(l, i.origin[0])?,
            px(t, i.origin[1])?,
            px(r, i.origin[0])?,
            px(b, i.origin[1])?,
        ],
        radius_dip,
        material_radius: radius_dip * i.icon_scale as f32 / 100.,
        submit_material: !i.transparent && !i.covered,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SurfaceInput {
        SurfaceInput {
            origin: [0, 0],
            left: 100.,
            width: 400.,
            dpi: 96,
            radius: 34.,
            icon_scale: 100,
            transparent: false,
            covered: false,
        }
    }

    #[test]
    fn edge_surface_maps_all_four_edges_consistently() {
        let i = sample();
        let bottom = bottom_surface(i).unwrap();
        assert_eq!(bottom.bounds, [100, 72, 500, 172]);
        let top = edge_surface(i, Edge::Top, STRIP_DEPTH).unwrap();
        assert_eq!(top.bounds, [100, 0, 500, 100]);
        let left = edge_surface(i, Edge::Left, STRIP_DEPTH).unwrap();
        assert_eq!(left.bounds, [0, 100, 100, 500]);
        let right = edge_surface(i, Edge::Right, STRIP_DEPTH).unwrap();
        assert_eq!(right.bounds, [72, 100, 172, 500]);
    }
}
