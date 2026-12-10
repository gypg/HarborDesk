use harbor_dock_core::surface::{bottom_surface, SurfaceInput};
fn base() -> SurfaceInput {
    SurfaceInput {
        origin: [0, 0],
        left: 12.,
        width: 200.,
        dpi: 96,
        radius: 34.,
        icon_scale: 100,
        transparent: false,
        covered: false,
    }
}
#[test]
fn dpi_edges() {
    for (dpi, expected) in [
        (96, [12, 72, 212, 172]),
        (120, [15, 90, 265, 215]),
        (144, [18, 108, 318, 258]),
    ] {
        assert_eq!(
            bottom_surface(SurfaceInput { dpi, ..base() })
                .unwrap()
                .bounds,
            expected
        );
    }
}
#[test]
fn rounding_and_zoom() {
    let s = bottom_surface(SurfaceInput {
        origin: [-40, 27],
        left: 0.4,
        width: 1.4,
        radius: 80.,
        icon_scale: 150,
        ..base()
    })
    .unwrap();
    assert_eq!(s.bounds, [-40, 99, -38, 199]);
    assert_eq!(s.radius_dip, 50.);
    assert_eq!(s.material_radius, 75.);
}
#[test]
fn skip_material_keeps_bounds() {
    for (transparent, covered) in [(true, false), (false, true), (true, true), (false, false)] {
        let s = bottom_surface(SurfaceInput {
            transparent,
            covered,
            ..base()
        })
        .unwrap();
        assert_eq!(s.submit_material, !transparent && !covered);
        assert_eq!(s.bounds, [12, 72, 212, 172]);
    }
    assert!(bottom_surface(SurfaceInput { dpi: 0, ..base() }).is_none());
}
