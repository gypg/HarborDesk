use super::*;
use crate::{
    geometry::{layout, Viewport},
    model::{Session, Tool, COLORS},
};
use harbor_capture_editor::{Color, Point, Rect};

fn image() -> RgbaImage {
    let mut bytes = Vec::new();
    for y in 0..16 {
        for x in 0..24 {
            bytes.extend_from_slice(&[x, y, 40, 255]);
        }
    }
    RgbaImage::new(24, 16, bytes).unwrap()
}

fn session() -> Session {
    let mut s = Session::new();
    s.accept_capture(image());
    s
}

#[test]
fn initial_state_has_no_image_or_export() {
    let mut s = Session::new();
    assert!(s.editor.is_none());
    assert!(s.render().unwrap().is_none());
    assert!(!s.begin(Point::new(0, 0)));
    assert!(!s.undo());
    assert!(!s.redo());
}

#[test]
fn reverse_crop_and_later_marks_use_original_pixels() {
    let mut s = session();
    s.begin(Point::new(20, 14));
    s.finish(Point::new(4, 2)).unwrap();
    assert_eq!(s.editor.as_ref().unwrap().crop(), Rect::new(4, 2, 20, 14));
    s.choose_tool(Tool::Rectangle);
    s.begin(Point::new(5, 3));
    s.finish(Point::new(12, 10)).unwrap();
    let output = s.render().unwrap().unwrap();
    assert_eq!(output.dimensions(), (16, 12));
    assert_eq!(output.pixel(1, 1), Some(COLORS[0].1.channels()));
    assert_eq!(
        s.editor.as_ref().unwrap().source().pixel(5, 3),
        Some([5, 3, 40, 255])
    );
}

#[test]
fn live_annotation_then_cancel_retains_history_and_pixels() {
    let mut s = session();
    s.choose_tool(Tool::Rectangle);
    s.begin(Point::new(2, 2));
    s.motion(Point::new(18, 14));
    assert_eq!(
        s.render().unwrap().unwrap().pixel(2, 2),
        Some(COLORS[0].1.channels())
    );
    assert!(!s.editor.as_ref().unwrap().can_undo());
    assert!(s.cancel());
    assert!(!s.cancel());
    assert_eq!(s.render().unwrap().unwrap(), image());
}

#[test]
fn crop_outline_is_uncommitted_until_release() {
    let mut s = session();
    s.begin(Point::new(4, 4));
    s.motion(Point::new(8, 8));
    assert_eq!(s.render().unwrap().unwrap().dimensions(), (24, 16));
    assert_eq!(s.editor.as_ref().unwrap().crop(), Rect::new(0, 0, 24, 16));
    assert!(s.finish(Point::new(8, 8)).unwrap());
    assert_eq!(s.render().unwrap().unwrap().dimensions(), (4, 4));
}

#[test]
fn empty_drag_is_noop_and_keeps_redo() {
    let mut s = session();
    s.begin(Point::new(1, 1));
    s.finish(Point::new(8, 8)).unwrap();
    s.undo();
    s.begin(Point::new(4, 4));
    assert!(!s.finish(Point::new(4, 4)).unwrap());
    assert!(s.redo());
    assert_eq!(s.editor.as_ref().unwrap().crop(), Rect::new(1, 1, 8, 8));
}

#[test]
fn undo_redo_and_branching_share_crop_and_annotation_history() {
    let mut s = session();
    s.choose_tool(Tool::Arrow);
    s.begin(Point::new(1, 1));
    s.finish(Point::new(20, 12)).unwrap();
    s.choose_tool(Tool::Crop);
    s.begin(Point::new(3, 3));
    s.finish(Point::new(12, 12)).unwrap();
    assert!(s.undo());
    assert_eq!(s.editor.as_ref().unwrap().annotations().len(), 1);
    assert!(s.undo());
    assert_eq!(s.editor.as_ref().unwrap().annotations().len(), 0);
    assert!(s.redo());
    assert!(s.redo());
    assert!(s.undo());
    s.choose_tool(Tool::Rectangle);
    s.begin(Point::new(2, 2));
    s.finish(Point::new(10, 10)).unwrap();
    assert!(!s.redo());
    assert_eq!(s.editor.as_ref().unwrap().annotations().len(), 2);
}

#[test]
fn arrows_clamp_to_last_pixel_and_style_is_frozen_for_gesture() {
    let mut s = session();
    s.choose_tool(Tool::Arrow);
    s.begin(Point::new(-20, -20));
    s.motion(Point::new(999, 999));
    s.color = 2;
    s.width = 4;
    s.finish(Point::new(999, 999)).unwrap();
    match s.editor.as_ref().unwrap().annotations()[0] {
        harbor_capture_editor::Annotation::Arrow { from, to, stroke } => {
            assert_eq!(from, Point::new(0, 0));
            assert_eq!(to, Point::new(23, 15));
            assert_eq!(stroke.color, COLORS[0].1);
            assert_eq!(stroke.width, 3);
        }
        _ => panic!("expected arrow"),
    }
}

#[test]
fn reset_crop_preserves_marks_and_is_undoable() {
    let mut s = session();
    s.choose_tool(Tool::Rectangle);
    s.begin(Point::new(1, 1));
    s.finish(Point::new(8, 8)).unwrap();
    s.choose_tool(Tool::Crop);
    s.begin(Point::new(4, 4));
    s.finish(Point::new(12, 12)).unwrap();
    assert!(s.reset_crop());
    assert_eq!(s.render().unwrap().unwrap().dimensions(), (24, 16));
    assert_eq!(s.editor.as_ref().unwrap().annotations().len(), 1);
    assert!(s.undo());
    assert_eq!(s.render().unwrap().unwrap().dimensions(), (8, 8));
}

#[test]
fn viewport_letterboxes_and_rejects_outside_start() {
    let view = Viewport::fit(400, 300, 10, Rect::new(4, 2, 24, 12)).unwrap();
    assert_eq!(view.destination, Rect::new(10, 55, 390, 245));
    assert!(!view.contains(Point::new(200, 54)));
    assert!(!view.contains(Point::new(390, 100)));
    assert_eq!(view.image_edge(Point::new(-999, 999)), Point::new(4, 12));
    assert_eq!(view.image_edge(Point::new(200, 150)), Point::new(14, 7));
    assert_eq!(view.canvas_edge(Point::new(14, 7)), Point::new(200, 150));
}

#[test]
fn viewport_keeps_exact_crop_edges_at_five_scales() {
    for scale in [75, 100, 125, 150, 200] {
        let view = Viewport::fit(
            600 * scale / 100,
            400 * scale / 100,
            10,
            Rect::new(10, 20, 1610, 920),
        )
        .unwrap();
        assert_eq!(
            view.image_edge(Point::new(view.destination.left, view.destination.top)),
            Point::new(10, 20)
        );
        assert_eq!(
            view.image_edge(Point::new(view.destination.right, view.destination.bottom)),
            Point::new(1610, 920)
        );
        assert!(view.destination.width() > 0 && view.destination.height() > 0);
    }
    assert!(Viewport::fit(1, 1, 10, Rect::new(0, 0, 10, 10)).is_none());
}

#[test]
fn toolbar_canvas_status_and_help_do_not_overlap_or_escape_at_five_scales() {
    for scale in [75, 100, 125, 150, 200] {
        for (width, height) in [(640, 500), (900, 680), (1600, 1000)] {
            let rects = layout(width, height);
            for &(id, r) in &rects {
                assert!(
                    r.left >= 0 && r.top >= 0 && r.right <= width && r.bottom <= height,
                    "{id} {r:?}"
                );
                assert!(r.width() > 0 && r.height() > 0);
                let scaled = |n: i32| (n * scale + 50) / 100;
                assert!(scaled(r.right) <= scaled(width) && scaled(r.bottom) <= scaled(height));
            }
            for (i, (_, a)) in rects.iter().enumerate() {
                for (_, b) in &rects[i + 1..] {
                    assert!(
                        a.right <= b.left
                            || b.right <= a.left
                            || a.bottom <= b.top
                            || b.bottom <= a.top,
                        "{a:?} {b:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn preview_bgra_preserves_order_and_composites_straight_alpha_once() {
    let image =
        RgbaImage::new(3, 1, vec![255, 0, 0, 255, 0, 0, 255, 255, 0, 128, 255, 128]).unwrap();
    assert_eq!(
        geometry::bgra(&image).unwrap(),
        [0, 0, 255, 255, 255, 0, 0, 255, 255, 191, 127, 255]
    );
    assert_eq!(Color::rgb(1, 2, 3).channels(), [1, 2, 3, 255]);
}

#[test]
fn monitor_rect_supports_negative_origin_and_rejects_invalid_or_oversized_bounds() {
    assert_eq!(
        ScreenRect {
            left: -1920,
            top: -200,
            right: 0,
            bottom: 880
        }
        .dimensions()
        .unwrap(),
        (1920, 1080)
    );
    for r in [
        ScreenRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 20,
        },
        ScreenRect {
            left: 10,
            top: 0,
            right: 0,
            bottom: 20,
        },
        ScreenRect {
            left: i32::MIN,
            top: 0,
            right: i32::MAX,
            bottom: 20,
        },
        ScreenRect {
            left: 0,
            top: 0,
            right: 100000,
            bottom: 100000,
        },
    ] {
        assert!(r.dimensions().is_err());
    }
}

#[test]
fn replacing_capture_resets_previous_edits_and_pending_gesture() {
    let mut s = session();
    s.begin(Point::new(2, 2));
    s.finish(Point::new(9, 9)).unwrap();
    s.begin(Point::new(3, 3));
    s.motion(Point::new(8, 8));
    s.accept_capture(image());
    assert!(s.gesture.is_none());
    assert_eq!(s.render().unwrap().unwrap(), image());
    assert!(!s.undo());
}

#[test]
fn region_selection_maps_negative_origin_high_dpi_and_reverse_drags() {
    let display = Display {
        bounds: ScreenRect {
            left: -1920,
            top: -200,
            right: -1896,
            bottom: -184,
        },
        primary: false,
    };
    let mut region = crate::region::RegionSelection::new(display, image()).unwrap();
    assert_eq!(
        region.physical_to_local(Point::new(-1916, -198)),
        Point::new(4, 2)
    );
    assert_eq!(
        region.local_to_physical(Point::new(4, 2)),
        Point::new(-1916, -198)
    );
    // Reverse drag from bottom-right to top-left with out-of-bounds clamp.
    region.begin(Point::new(30, 20));
    assert!(region.motion(Point::new(6, 3)));
    let rect = region.finish(Point::new(6, 3)).unwrap();
    assert_eq!(rect, Rect::new(6, 3, 24, 16));
    assert_eq!(
        region.selection_physical(),
        Some(ScreenRect {
            left: -1914,
            top: -197,
            right: -1896,
            bottom: -184,
        })
    );
    // Nudge left/up stays clamped inside display bounds.
    assert!(region.nudge(-2, -1, false));
    assert_eq!(region.selection_local(), Some(Rect::new(4, 2, 22, 15)));
    let (cropped, phys) = region.extract(region.selection_local()).unwrap();
    assert_eq!(cropped.dimensions(), (18, 13));
    assert_eq!(cropped.pixel(0, 0), Some([4, 2, 40, 255]));
    assert_eq!(cropped.pixel(17, 12), Some([21, 14, 40, 255]));
    assert_eq!(
        phys,
        ScreenRect {
            left: -1916,
            top: -198,
            right: -1898,
            bottom: -185,
        }
    );
}

#[test]
fn region_zero_area_drag_and_dimming_factor_are_exact() {
    let display = Display {
        bounds: ScreenRect {
            left: 0,
            top: 0,
            right: 24,
            bottom: 16,
        },
        primary: true,
    };
    let mut region = crate::region::RegionSelection::new(display, image()).unwrap();
    region.begin(Point::new(5, 5));
    assert_eq!(region.finish(Point::new(5, 5)), None);
    assert!(region.selection_local().is_none());
    let dimmed = crate::region::dimmed_bgra(&[255, 100, 0, 255]).unwrap();
    assert_eq!(dimmed, vec![145, 56, 0, 255]);
}

#[cfg(windows)]
#[test]
fn hidden_native_workflow_generated_input_and_cross_thread_exit() {
    super::self_check().unwrap();
}
