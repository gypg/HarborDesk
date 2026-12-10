//! Bottom Dock geometry in DIPs. Screen edges are rounded independently (Lume ScreenRect).
use crate::BAR_HEIGHT;
pub const HEADROOM: f32 = 72.;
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
    if i.dpi == 0
        || i.width <= 0.
        || i.radius < 0.
        || ![i.left, i.width, i.radius].iter().all(|v| v.is_finite())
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
    let radius_dip = i.radius.min(BAR_HEIGHT / 2.);
    Some(Surface {
        bounds: [
            px(i.left, i.origin[0])?,
            px(HEADROOM, i.origin[1])?,
            px(i.left + i.width, i.origin[0])?,
            px(HEADROOM + BAR_HEIGHT, i.origin[1])?,
        ],
        radius_dip,
        material_radius: radius_dip * i.icon_scale as f32 / 100.,
        submit_material: !i.transparent && !i.covered,
    })
}
