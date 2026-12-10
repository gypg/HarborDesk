#![cfg(windows)]

use harbor_moments_media::{PhotoDecoder, VideoReader};
use std::{env, path::PathBuf, time::Duration};

fn fixture(name: &str) -> PathBuf {
    env::var_os("MOMENTS_MEDIA_FIXTURE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"))
        .join(name)
}

fn pixel(frame: &harbor_moments_media::MediaFrame, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * frame.width() + x) * 4) as usize;
    frame.pixels_bgra()[offset..offset + 4]
        .try_into()
        .expect("one BGRA pixel")
}

#[test]
fn decodes_synthetic_png_and_exif_oriented_jpeg() {
    let png = PhotoDecoder::decode(fixture("quadrants.png")).unwrap();
    assert_eq!(png.duration_100ns(), None, "photos have no sample duration");
    assert_eq!((png.width(), png.height()), (64, 32));
    let left = pixel(&png, 16, 16);
    let right = pixel(&png, 48, 16);
    assert!(
        left[2] > 220 && left[0] < 50,
        "left pixel should be red: {left:?}"
    );
    assert!(
        right[0] > 220 && right[2] < 50,
        "right pixel should be blue: {right:?}"
    );

    let jpeg = PhotoDecoder::decode(fixture("oriented.jpg")).unwrap();
    assert_eq!((jpeg.width(), jpeg.height()), (40, 80));
    let top = pixel(&jpeg, 20, 12);
    let bottom = pixel(&jpeg, 20, 68);
    assert!(
        top[2] > 180 && top[0] < 100,
        "EXIF top should be red: {top:?}"
    );
    assert!(
        bottom[0] > 180 && bottom[2] < 100,
        "EXIF bottom should be blue: {bottom:?}"
    );

    let cover = jpeg.cover(80, 40).unwrap();
    assert_eq!((cover.width(), cover.height()), (80, 40));
    assert!(cover
        .pixels_bgra()
        .iter()
        .skip(3)
        .step_by(4)
        .all(|a| *a == 255));
}

#[test]
fn decodes_real_mf_video_timestamps_eof_seek_and_replay() {
    let mut reader = VideoReader::open(fixture("color-bars.avi")).unwrap();
    assert_eq!((reader.info().width, reader.info().height), (16, 8));

    let first = reader.read_frame().unwrap().expect("red frame");
    let first_pixel = pixel(&first, 8, 4);
    assert!(
        first_pixel[2] > 200 && first_pixel[0] < 80,
        "decoded frame should be red: {first_pixel:?}"
    );
    let t0 = first.timestamp_100ns().expect("MF timestamp");
    let first_duration = first.duration_100ns();
    let cover = first.cover(8, 8).unwrap();
    assert_eq!(cover.duration_100ns(), first_duration);

    let second = reader.read_frame().unwrap().expect("blue frame");
    let second_pixel = pixel(&second, 8, 4);
    assert!(
        second_pixel[0] > 200 && second_pixel[2] < 80,
        "decoded frame should be blue: {second_pixel:?}"
    );
    let t1 = second.timestamp_100ns().expect("MF timestamp");
    assert!(t1 > t0, "timestamps should increase: {t0} then {t1}");

    let third = reader.read_frame().unwrap().expect("green frame");
    let third_pixel = pixel(&third, 8, 4);
    assert!(
        third_pixel[1] > 180 && third_pixel[2] < 80 && third_pixel[0] < 100,
        "decoded frame should be green: {third_pixel:?}"
    );
    assert!(reader.read_frame().unwrap().is_none(), "first EOF");
    assert!(reader.read_frame().unwrap().is_none(), "stable EOF");

    reader.seek(Duration::from_millis(500)).unwrap();
    let seeked = reader.read_frame().unwrap().expect("seeked video frame");
    assert!(
        seeked.timestamp_100ns().unwrap() >= 5_000_000,
        "seeked timestamp should be at or after 500 ms"
    );
    let seeked_pixel = pixel(&seeked, 8, 4);
    assert!(
        seeked_pixel[0] > 200 && seeked_pixel[2] < 80,
        "seeked frame should be blue: {seeked_pixel:?}"
    );

    reader.replay().unwrap();
    let replay = reader.read_frame().unwrap().expect("replayed frame");
    assert_eq!(replay.timestamp_100ns(), Some(0));
    let replay_pixel = pixel(&replay, 8, 4);
    assert!(replay_pixel[2] > 200 && replay_pixel[0] < 80);
}
