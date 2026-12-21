//! Pure synthetic RGBA tests: no OS graphics, screen, or filesystem calls.
use harbor_capture_editor::{
    Annotation, Color, Editor, Error, Point, Rect, RgbaImage, Stroke, MAX_ANNOTATIONS, MAX_PIXELS,
    MAX_UNDO_STEPS,
};

const WHITE: Color = Color::rgb(255, 255, 255);
const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

fn solid(width: u32, height: u32, color: Color) -> RgbaImage {
    RgbaImage::new(
        width,
        height,
        color.channels().repeat((width * height) as usize),
    )
    .unwrap()
}

fn ink(color: Color) -> Stroke {
    Stroke::new(color, 1).unwrap()
}

fn pattern(width: u32, height: u32) -> RgbaImage {
    let mut bytes = Vec::new();
    for y in 0..height {
        for x in 0..width {
            bytes.extend_from_slice(&[x as u8, y as u8, (x + y) as u8, 127]);
        }
    }
    RgbaImage::new(width, height, bytes).unwrap()
}

#[test]
fn validates_dimensions_length_and_resource_bounds() {
    assert!(matches!(
        RgbaImage::new(0, 1, vec![]),
        Err(Error::InvalidDimensions)
    ));
    assert!(matches!(
        RgbaImage::new(1, 0, vec![]),
        Err(Error::InvalidDimensions)
    ));
    assert!(matches!(
        RgbaImage::new(u32::MAX, 1, vec![]),
        Err(Error::InvalidDimensions)
    ));
    assert!(matches!(
        RgbaImage::new(MAX_PIXELS as u32 + 1, 1, vec![]),
        Err(Error::ImageTooLarge)
    ));
    assert!(matches!(
        RgbaImage::new(8_001, 8_000, vec![]),
        Err(Error::ImageTooLarge)
    ));
    assert!(matches!(
        RgbaImage::new(2, 2, vec![0; 15]),
        Err(Error::InvalidRgbaLength {
            expected: 16,
            actual: 15
        })
    ));
    assert!(matches!(
        RgbaImage::new(1, 1, vec![0; 5]),
        Err(Error::InvalidRgbaLength {
            expected: 4,
            actual: 5
        })
    ));
}

#[test]
fn rgba_identity_uses_top_down_straight_alpha_and_keeps_source() {
    let source = pattern(4, 3);
    let expected = source.rgba().to_vec();
    assert_eq!(source.pixel(3, 2), Some([3, 2, 5, 127]));
    assert_eq!(source.pixel(4, 2), None);
    assert_eq!(source.pixel(3, 3), None);
    let mut editor = Editor::new(source);
    assert_eq!(editor.render().unwrap().rgba(), expected);
    editor
        .add_rectangle(Rect::new(0, 0, 2, 2), ink(RED))
        .unwrap();
    assert_eq!(editor.source().rgba(), expected);
    assert_ne!(editor.render().unwrap().rgba(), expected);
}

#[test]
fn reverse_drag_clamps_all_edges_and_copies_exact_rows() {
    let mut editor = Editor::new(pattern(4, 3));
    assert!(editor.set_crop(Rect::new(3, 9, -10, 1)).unwrap());
    assert_eq!(editor.crop(), Rect::new(0, 1, 3, 3));
    let result = editor.render().unwrap();
    assert_eq!(result.dimensions(), (3, 2));
    assert_eq!(
        result.rgba(),
        &[0, 1, 1, 127, 1, 1, 2, 127, 2, 1, 3, 127, 0, 2, 2, 127, 1, 2, 3, 127, 2, 2, 4, 127]
    );
    assert!(editor
        .set_crop(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX))
        .unwrap());
    assert_eq!(editor.render().unwrap(), pattern(4, 3));
}

#[test]
fn one_pixel_crop_at_bottom_right_is_valid() {
    let mut editor = Editor::new(pattern(4, 3));
    editor.set_crop(Rect::new(3, 2, 4, 3)).unwrap();
    let result = editor.render().unwrap();
    assert_eq!(result.dimensions(), (1, 1));
    assert_eq!(result.into_rgba(), [3, 2, 5, 127]);
}

#[test]
fn rejected_or_unchanged_crop_preserves_redo() {
    let mut editor = Editor::new(pattern(4, 3));
    editor.set_crop(Rect::new(0, 0, 2, 2)).unwrap();
    editor.undo();
    for rect in [
        Rect::new(4, 0, 5, 3),
        Rect::new(0, 3, 4, 4),
        Rect::new(-3, -3, 0, 0),
        Rect::new(2, 1, 2, 3),
    ] {
        assert!(matches!(editor.set_crop(rect), Err(Error::EmptySelection)));
    }
    assert!(!editor.set_crop(Rect::new(-100, -100, 100, 100)).unwrap());
    assert!(editor.can_redo());
    assert!(editor.redo());
    assert_eq!(editor.crop(), Rect::new(0, 0, 2, 2));
}

#[test]
fn hollow_rectangle_has_exact_exclusive_edges_and_color() {
    let mut editor = Editor::new(solid(7, 6, WHITE));
    editor
        .add_rectangle(Rect::new(6, 5, 1, 1), ink(RED))
        .unwrap();
    let result = editor.render().unwrap();
    for y in 0..6 {
        for x in 0..7 {
            let inside = (1..6).contains(&x) && (1..5).contains(&y);
            let edge = x == 1 || x == 5 || y == 1 || y == 4;
            assert_eq!(
                result.pixel(x, y).unwrap(),
                if inside && edge { RED } else { WHITE }.channels(),
                "{x},{y}"
            );
        }
    }
}

#[test]
fn thick_rectangle_is_inward_and_small_rectangles_fill() {
    let mut editor = Editor::new(solid(8, 8, WHITE));
    editor
        .add_rectangle(Rect::new(1, 1, 7, 7), Stroke::new(RED, 2).unwrap())
        .unwrap();
    let result = editor.render().unwrap();
    assert_eq!(result.pixel(0, 1), Some(WHITE.channels()));
    assert_eq!(result.pixel(1, 1), Some(RED.channels()));
    assert_eq!(result.pixel(2, 2), Some(RED.channels()));
    assert_eq!(result.pixel(3, 3), Some(WHITE.channels()));
    editor
        .add_rectangle(Rect::new(3, 3, 4, 4), Stroke::new(BLUE, 128).unwrap())
        .unwrap();
    assert_eq!(editor.render().unwrap().pixel(3, 3), Some(BLUE.channels()));
}

#[test]
fn crop_clips_geometry_without_inventing_new_rectangle_edges() {
    let mut editor = Editor::new(solid(8, 8, WHITE));
    editor
        .add_rectangle(Rect::new(0, 0, 8, 8), ink(RED))
        .unwrap();
    editor.set_crop(Rect::new(2, 2, 6, 6)).unwrap();
    assert_eq!(editor.render().unwrap(), solid(4, 4, WHITE));
    editor.reset_crop();
    assert_eq!(editor.render().unwrap().pixel(0, 0), Some(RED.channels()));
}

#[test]
fn horizontal_arrow_has_deterministic_shaft_and_filled_head() {
    let mut editor = Editor::new(solid(9, 7, WHITE));
    editor
        .add_arrow(Point::new(1, 3), Point::new(7, 3), ink(RED))
        .unwrap();
    let result = editor.render().unwrap();
    let mask = [
        ".........",
        "...#.....",
        "...###...",
        ".#######.",
        "...###...",
        "...#.....",
        ".........",
    ];
    for (y, row) in mask.iter().enumerate() {
        for (x, byte) in row.bytes().enumerate() {
            assert_eq!(
                result.pixel(x as u32, y as u32),
                Some(if byte == b'#' { RED } else { WHITE }.channels()),
                "{x},{y}"
            );
        }
    }
    assert_eq!(editor.render().unwrap(), result);
}

#[test]
fn vertical_arrow_is_transpose_of_horizontal_arrow() {
    let mut horizontal = Editor::new(solid(9, 7, WHITE));
    horizontal
        .add_arrow(Point::new(1, 3), Point::new(7, 3), ink(BLUE))
        .unwrap();
    let mut vertical = Editor::new(solid(7, 9, WHITE));
    vertical
        .add_arrow(Point::new(3, 1), Point::new(3, 7), ink(BLUE))
        .unwrap();
    let a = horizontal.render().unwrap();
    let b = vertical.render().unwrap();
    for y in 0..7 {
        for x in 0..9 {
            assert_eq!(a.pixel(x, y), b.pixel(y, x));
        }
    }
}

#[test]
fn arrows_clip_all_directions_and_handle_extreme_coordinates() {
    let mut editor = Editor::new(solid(8, 8, WHITE));
    editor
        .add_arrow(Point::new(i32::MIN, 4), Point::new(i32::MAX, 4), ink(RED))
        .unwrap();
    let row = editor.render().unwrap();
    for x in 0..8 {
        assert_eq!(row.pixel(x, 4), Some(RED.channels()));
        assert_eq!(row.pixel(x, 3), Some(WHITE.channels()));
    }
    editor
        .add_arrow(
            Point::new(i32::MIN, i32::MAX),
            Point::new(i32::MAX, i32::MIN),
            ink(BLUE),
        )
        .unwrap();
    editor.render().unwrap(); // extreme cross products must neither overflow nor loop beyond the crop
    for (from, to) in [
        (Point::new(-3, -3), Point::new(9, 9)),
        (Point::new(9, 9), Point::new(-3, -3)),
        (Point::new(-2, 10), Point::new(10, -2)),
    ] {
        let mut diagonal = Editor::new(solid(8, 8, WHITE));
        diagonal.add_arrow(from, to, ink(RED)).unwrap();
        let result = diagonal.render().unwrap();
        assert!(result.rgba().chunks_exact(4).any(|p| p == RED.channels()));
    }
}

#[test]
fn extreme_rectangle_is_clipped_using_original_edges() {
    let mut editor = Editor::new(solid(2, 2, WHITE));
    editor
        .add_rectangle(
            Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX),
            Stroke::new(RED, 128).unwrap(),
        )
        .unwrap();
    assert_eq!(editor.render().unwrap(), solid(2, 2, WHITE));
}

#[test]
fn source_over_alpha_blends_once_at_corners_and_in_insertion_order() {
    let mut editor = Editor::new(solid(3, 3, WHITE));
    let rect = Rect::new(0, 0, 3, 3);
    editor
        .add_rectangle(rect, ink(Color::rgba(255, 0, 0, 128)))
        .unwrap();
    assert_eq!(
        editor.render().unwrap().pixel(0, 0),
        Some([255, 127, 127, 255])
    );
    editor
        .add_rectangle(rect, ink(Color::rgba(0, 0, 255, 128)))
        .unwrap();
    assert_eq!(
        editor.render().unwrap().pixel(0, 0),
        Some([127, 63, 191, 255])
    );
    assert_eq!(editor.render().unwrap().pixel(1, 1), Some(WHITE.channels()));
}

#[test]
fn straight_alpha_retains_annotation_color_over_transparent_pixels() {
    let mut editor = Editor::new(solid(2, 2, Color::rgba(1, 2, 3, 0)));
    editor
        .add_rectangle(Rect::new(0, 0, 1, 1), ink(Color::rgba(200, 20, 70, 128)))
        .unwrap();
    assert_eq!(
        editor.render().unwrap().pixel(0, 0),
        Some([200, 20, 70, 128])
    );
    assert_eq!(editor.render().unwrap().pixel(1, 1), Some([1, 2, 3, 0]));
}

#[test]
fn undo_redo_roundtrips_crop_and_pixels_exactly() {
    let mut editor = Editor::new(pattern(9, 7));
    let initial = editor.render().unwrap();
    assert!(!editor.undo() && !editor.redo());
    editor.set_crop(Rect::new(1, 1, 8, 6)).unwrap();
    let cropped = editor.render().unwrap();
    editor
        .add_rectangle(Rect::new(2, 2, 7, 5), ink(RED))
        .unwrap();
    let rectangle = editor.render().unwrap();
    editor
        .add_arrow(Point::new(1, 4), Point::new(7, 2), ink(BLUE))
        .unwrap();
    let arrow = editor.render().unwrap();
    for expected in [&rectangle, &cropped, &initial] {
        assert!(editor.undo());
        assert_eq!(&editor.render().unwrap(), expected);
    }
    assert!(!editor.undo());
    for expected in [&cropped, &rectangle, &arrow] {
        assert!(editor.redo());
        assert_eq!(&editor.render().unwrap(), expected);
    }
    assert!(!editor.redo());
}

#[test]
fn crop_coordinates_stay_in_source_space_after_later_annotations() {
    let mut editor = Editor::new(solid(8, 8, WHITE));
    editor.set_crop(Rect::new(4, 4, 8, 8)).unwrap();
    editor
        .add_rectangle(Rect::new(4, 4, 6, 6), ink(RED))
        .unwrap();
    assert_eq!(editor.render().unwrap().pixel(0, 0), Some(RED.channels()));
    editor.reset_crop();
    assert_eq!(editor.render().unwrap().pixel(0, 0), Some(WHITE.channels()));
    assert_eq!(editor.render().unwrap().pixel(4, 4), Some(RED.channels()));
    assert!(editor.undo());
    assert_eq!(editor.crop(), Rect::new(4, 4, 8, 8));
}

#[test]
fn new_branch_clears_redo_but_noops_and_rejections_do_not() {
    let mut editor = Editor::new(solid(8, 8, WHITE));
    editor
        .add_rectangle(Rect::new(1, 1, 7, 7), ink(RED))
        .unwrap();
    editor.undo();
    assert!(!editor.reset_crop());
    assert!(!editor
        .add_rectangle(Rect::new(1, 1, 7, 7), ink(Color::rgba(0, 1, 2, 0)))
        .unwrap());
    assert!(matches!(
        editor.add_arrow(Point::new(1, 1), Point::new(1, 1), ink(RED)),
        Err(Error::DegenerateArrow)
    ));
    assert!(editor.can_redo());
    editor
        .add_arrow(Point::new(0, 0), Point::new(7, 7), ink(BLUE))
        .unwrap();
    assert!(!editor.can_redo());
    assert_eq!(editor.annotations().len(), 1);
}

#[test]
fn preview_does_not_commit_or_change_history() {
    let editor = Editor::new(solid(8, 8, WHITE));
    let before = editor.render().unwrap();
    let preview = editor
        .render_preview(Annotation::Arrow {
            from: Point::new(1, 1),
            to: Point::new(6, 6),
            stroke: ink(RED),
        })
        .unwrap();
    assert_ne!(preview, before);
    assert_eq!(editor.render().unwrap(), before);
    assert!(!editor.can_undo() && !editor.can_redo());
}

#[test]
fn invalid_public_strokes_are_rejected_even_without_constructor() {
    let mut editor = Editor::new(solid(2, 2, WHITE));
    for width in [0, 129, u16::MAX] {
        assert!(matches!(
            Stroke::new(RED, width),
            Err(Error::InvalidStrokeWidth)
        ));
        assert!(matches!(
            editor.add_rectangle(Rect::new(0, 0, 1, 1), Stroke { color: RED, width }),
            Err(Error::InvalidStrokeWidth)
        ));
    }
    assert!(!editor.can_undo());
}

#[test]
fn history_and_document_are_bounded() {
    let mut editor = Editor::new(solid(2, 2, WHITE));
    for _ in 0..70 {
        editor
            .add_rectangle(Rect::new(0, 0, 1, 1), ink(RED))
            .unwrap();
    }
    let mut count = 0;
    while editor.undo() {
        count += 1;
    }
    assert_eq!(count, MAX_UNDO_STEPS);
    assert_eq!(editor.annotations().len(), 70 - MAX_UNDO_STEPS);
    while editor.redo() {}
    for _ in 70..MAX_ANNOTATIONS {
        editor
            .add_rectangle(Rect::new(0, 0, 1, 1), ink(BLUE))
            .unwrap();
    }
    let before = editor.render().unwrap();
    assert!(matches!(
        editor.add_arrow(Point::new(0, 0), Point::new(1, 1), ink(BLUE)),
        Err(Error::AnnotationLimit)
    ));
    assert_eq!(editor.annotations().len(), MAX_ANNOTATIONS);
    assert_eq!(editor.render().unwrap(), before);
}
