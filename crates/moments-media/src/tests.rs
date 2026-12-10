use super::*;

#[test]
fn bounds_clamp_to_the_library_hard_caps() {
    assert_eq!(
        DecodeLimits {
            max_dimension: u32::MAX,
            max_pixels: u64::MAX,
        }
        .bounded()
        .unwrap(),
        DecodeLimits {
            max_dimension: HARD_MAX_DIMENSION,
            max_pixels: HARD_MAX_PIXELS,
        }
    );
    assert!(DecodeLimits {
        max_dimension: 0,
        max_pixels: 1,
    }
    .bounded()
    .is_err());
}

#[test]
fn cover_preserves_aspect_ratio_and_crops_center() {
    let mut source = MediaFrame::allocate(4, 1, 4).unwrap();
    source.timestamp_100ns = Some(123);
    source.duration_100ns = Some(456);
    source.bgra.copy_from_slice(&[
        0, 0, 255, 255, // red
        0, 255, 0, 255, // green
        0, 255, 0, 255, // green
        255, 0, 0, 255, // blue
    ]);
    let cover = source.cover(2, 1).unwrap();
    assert_eq!((cover.width(), cover.height()), (2, 1));
    assert_eq!(cover.timestamp_100ns(), Some(123));
    assert_eq!(cover.duration_100ns(), Some(456));
    assert_eq!(&cover.pixels_bgra()[0..4], &[0, 255, 0, 255]);
    assert_eq!(&cover.pixels_bgra()[4..8], &[0, 255, 0, 255]);
}

#[test]
fn oversized_output_is_rejected_before_allocation() {
    assert!(matches!(
        MediaFrame::allocate(HARD_MAX_DIMENSION + 1, 1, HARD_MAX_PIXELS),
        Err(MediaError::AllocationLimit { .. })
    ));
}
