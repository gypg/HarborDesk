use harbor_capture_editor::{
    Annotation, Color, Editor, Error, Point, Rect, RgbaImage, Stroke, TextStamp, MAX_PATH_POINTS,
};

fn source() -> RgbaImage {
    let mut pixels = Vec::new();
    for y in 0..24 {
        for x in 0..32 {
            pixels.extend_from_slice(&[x * 7, y * 9, 80, 255]);
        }
    }
    RgbaImage::new(32, 24, pixels).unwrap()
}
fn red(width: u16) -> Stroke {
    Stroke::new(Color::rgb(255, 0, 0), width).unwrap()
}

#[test]
fn pen_continuous_polyline_single_dot_and_one_step_history() {
    let mut e = Editor::new(source());
    let path = [Point::new(2, 4), Point::new(20, 4), Point::new(20, 18)];
    e.add_pen(&path, red(3)).unwrap();
    let committed = e.render().unwrap();
    for x in 2..=20 {
        assert_eq!(committed.pixel(x, 4), Some([255, 0, 0, 255]));
    }
    for y in 4..=18 {
        assert_eq!(committed.pixel(20, y), Some([255, 0, 0, 255]));
    }
    assert_eq!(committed.pixel(2, 18), source().pixel(2, 18));
    assert!(e.undo());
    assert_eq!(e.render().unwrap(), source());
    assert!(!e.undo());
    assert!(e.redo());
    assert_eq!(e.render().unwrap(), committed);
    e.add_pen(&[Point::new(31, 23)], red(1)).unwrap();
    assert_eq!(e.render().unwrap().pixel(31, 23), Some([255, 0, 0, 255]));
}

#[test]
fn highlighter_unions_crossing_and_duplicate_segments_but_new_strokes_layer() {
    let white = RgbaImage::new(32, 24, vec![255; 32 * 24 * 4]).unwrap();
    let mut e = Editor::new(white);
    let path = [
        Point::new(3, 10),
        Point::new(27, 10),
        Point::new(3, 10),
        Point::new(15, 10),
    ];
    e.add_highlighter(&path, red(6)).unwrap();
    let once = e.render().unwrap();
    assert_eq!(once.pixel(15, 10), Some([255, 170, 170, 255]));
    assert_eq!(once.pixel(5, 10), once.pixel(15, 10));
    e.add_highlighter(&[Point::new(15, 10)], red(6)).unwrap();
    assert_eq!(
        e.render().unwrap().pixel(15, 10),
        Some([255, 113, 113, 255])
    );
    assert!(e.undo());
    assert_eq!(e.render().unwrap(), once);
}

#[test]
fn eraser_restores_exact_source_including_alpha_and_can_itself_be_undone() {
    let image = RgbaImage::new(32, 24, [4, 9, 18, 77].repeat(32 * 24)).unwrap();
    let original = image.rgba().to_vec();
    let mut e = Editor::new(image);
    e.add_pen(&[Point::new(2, 10), Point::new(28, 10)], red(8))
        .unwrap();
    let ink = e.render().unwrap();
    e.erase(&[Point::new(12, 5), Point::new(12, 15)], 4)
        .unwrap();
    let erased = e.render().unwrap();
    assert_eq!(erased.pixel(12, 10), Some([4, 9, 18, 77]));
    assert_eq!(erased.pixel(5, 10), Some([255, 0, 0, 255]));
    assert_eq!(e.source().rgba(), original);
    assert!(e.undo());
    assert_eq!(e.render().unwrap(), ink);
    assert!(e.redo());
    assert_eq!(e.render().unwrap(), erased);
}

#[test]
fn mosaic_averages_composed_cells_and_crop_does_not_change_grid_or_samples() {
    let mut e = Editor::new(source());
    e.add_mosaic(&[Point::new(12, 12)], 20, 8).unwrap();
    let full = e.render().unwrap();
    // Cell (8..16,8..16), rounded average of the immutable gradient.
    assert_eq!(full.pixel(10, 10), Some([81, 104, 80, 255]));
    assert_eq!(full.pixel(14, 14), full.pixel(10, 10));
    assert_eq!(full.pixel(0, 0), source().pixel(0, 0));
    e.set_crop(Rect::new(10, 10, 20, 20)).unwrap();
    let crop = e.render().unwrap();
    for y in 0..10 {
        for x in 0..10 {
            assert_eq!(crop.pixel(x, y), full.pixel(x + 10, y + 10));
        }
    }
    e.reset_crop();
    assert_eq!(e.render().unwrap(), full);
    e.add_pen(&[Point::new(4, 4)], red(8)).unwrap();
    e.add_mosaic(&[Point::new(4, 4)], 8, 4).unwrap();
    let p = e.render().unwrap().pixel(4, 4).unwrap();
    assert!(p[0] > 100, "mosaic must sample preceding ink");
}

#[test]
fn mosaic_averages_premultiplied_color_without_leaking_invisible_rgb() {
    let mut e = Editor::new(RgbaImage::new(2, 1, vec![255, 0, 0, 0, 0, 0, 255, 255]).unwrap());
    e.add_mosaic(&[Point::new(0, 0)], 8, 2).unwrap();
    let result = e.render().unwrap();
    assert_eq!(result.pixel(0, 0), Some([0, 0, 255, 128]));
    assert_eq!(result.pixel(1, 0), Some([0, 0, 255, 128]));
}

#[test]
fn unicode_stamp_uses_coverage_once_and_preserves_geometry_across_crop_and_erase() {
    let stamp = TextStamp::new(
        "中文🖼 e\u{301}".to_owned(),
        3,
        2,
        vec![255, 128, 0, 0, 255, 128],
    )
    .unwrap();
    assert_eq!(stamp.text(), "中文🖼 e\u{301}");
    let mut e = Editor::new(RgbaImage::new(8, 8, vec![255; 8 * 8 * 4]).unwrap());
    e.add_text(Point::new(3, 2), stamp, Color::rgb(0, 0, 0))
        .unwrap();
    let full = e.render().unwrap();
    assert_eq!(full.pixel(3, 2), Some([0, 0, 0, 255]));
    assert_eq!(full.pixel(4, 2), Some([127, 127, 127, 255]));
    assert_eq!(full.pixel(5, 2), Some([255, 255, 255, 255]));
    e.set_crop(Rect::new(4, 2, 8, 8)).unwrap();
    assert_eq!(e.render().unwrap().pixel(0, 0), Some([127, 127, 127, 255]));
    e.erase(&[Point::new(4, 2)], 1).unwrap();
    assert_eq!(e.render().unwrap().pixel(0, 0), Some([255, 255, 255, 255]));
    assert!(e.undo());
    assert_eq!(e.render().unwrap().pixel(0, 0), Some([127, 127, 127, 255]));
}

#[test]
fn preview_is_identical_to_commit_for_all_extended_rasters_and_keeps_redo() {
    let cases = [
        Annotation::Pen {
            points: vec![Point::new(1, 2), Point::new(25, 20)].into(),
            stroke: red(3),
        },
        Annotation::Highlighter {
            points: vec![Point::new(1, 2), Point::new(25, 20)].into(),
            stroke: red(8),
        },
        Annotation::Mosaic {
            points: vec![Point::new(1, 2), Point::new(25, 20)].into(),
            width: 10,
            block_size: 8,
        },
        Annotation::Eraser {
            points: vec![Point::new(1, 2), Point::new(25, 20)].into(),
            width: 6,
        },
    ];
    for a in cases {
        let mut e = Editor::new(source());
        e.add_pen(&[Point::new(1, 2), Point::new(25, 20)], red(8))
            .unwrap();
        e.set_crop(Rect::new(2, 3, 29, 22)).unwrap();
        e.undo();
        let before = e.render().unwrap();
        let preview = e.render_preview(a.clone()).unwrap();
        assert_eq!(e.render().unwrap(), before);
        assert!(e.can_redo());
        e.add(a).unwrap();
        assert_eq!(e.render().unwrap(), preview);
        assert!(!e.can_redo());
    }
}

#[test]
fn invalid_paths_masks_and_transparent_noops_preserve_redo() {
    let mut e = Editor::new(source());
    e.set_crop(Rect::new(1, 1, 20, 20)).unwrap();
    e.undo();
    assert!(matches!(e.add_pen(&[], red(2)), Err(Error::InvalidPath)));
    assert!(e
        .add_pen(&vec![Point::new(1, 1); MAX_PATH_POINTS + 1], red(2))
        .is_err());
    assert!(e.add_mosaic(&[Point::new(1, 1)], 2, 1).is_err());
    assert!(e.erase(&[Point::new(1, 1)], 0).is_err());
    assert!(!e.erase(&[Point::new(1, 1)], 2).unwrap());
    assert!(!e
        .add_pen(
            &[Point::new(1, 1)],
            Stroke::new(Color::rgba(1, 2, 3, 0), 2).unwrap()
        )
        .unwrap());
    assert!(TextStamp::new(" ".to_owned(), 1, 1, vec![255]).is_err());
    assert!(TextStamp::new("汉".to_owned(), 2, 1, vec![255]).is_err());
    assert!(e.can_redo());
    assert_eq!(e.render().unwrap(), source());
}

#[test]
fn path_clipping_with_extreme_coordinates_is_bounded_and_does_not_overflow() {
    let mut e = Editor::new(source());
    for path in [
        vec![Point::new(i32::MIN, 10), Point::new(i32::MAX, 10)],
        vec![
            Point::new(i32::MIN, i32::MAX),
            Point::new(i32::MAX, i32::MIN),
        ],
    ] {
        e.add_pen(&path, red(2)).unwrap();
        e.render().unwrap();
    }
    assert_eq!(e.render().unwrap().pixel(25, 10), Some([255, 0, 0, 255]));
}
