//! Pure PNG conformance tests. The reference parser is independent of the
//! production encoder and checks chunk CRCs, zlib blocks, Adler-32 and RGBA.
use harbor_capture_editor::{write_png, RgbaImage};
use std::io::{self, Write};

fn crc32(bytes: &[u8]) -> u32 {
    let mut register = 0xffff_ffffu32;
    for byte in bytes {
        register ^= u32::from(*byte);
        for _ in 0..8 {
            register = if register & 1 == 1 {
                (register >> 1) ^ 0xedb8_8320
            } else {
                register >> 1
            };
        }
    }
    !register
}

fn decode(encoded: &[u8]) -> (u32, u32, Vec<u8>, usize) {
    assert_eq!(&encoded[..8], b"\x89PNG\r\n\x1a\n");
    let mut position = 8;
    let mut types = Vec::new();
    let mut width = 0;
    let mut height = 0;
    let mut zlib = Vec::new();
    while position < encoded.len() {
        let length =
            u32::from_be_bytes(encoded[position..position + 4].try_into().unwrap()) as usize;
        let kind = &encoded[position + 4..position + 8];
        let data = &encoded[position + 8..position + 8 + length];
        let expected = u32::from_be_bytes(
            encoded[position + 8 + length..position + 12 + length]
                .try_into()
                .unwrap(),
        );
        assert_eq!(
            crc32(&encoded[position + 4..position + 8 + length]),
            expected
        );
        types.push(kind.to_vec());
        match kind {
            b"IHDR" => {
                width = u32::from_be_bytes(data[..4].try_into().unwrap());
                height = u32::from_be_bytes(data[4..8].try_into().unwrap());
                assert_eq!(&data[8..], &[8, 6, 0, 0, 0]);
            }
            b"IDAT" => zlib.extend_from_slice(data),
            b"IEND" => assert!(data.is_empty()),
            _ => panic!("unexpected metadata chunk"),
        }
        position += 12 + length;
    }
    assert_eq!(position, encoded.len());
    assert_eq!(
        types,
        [b"IHDR".to_vec(), b"IDAT".to_vec(), b"IEND".to_vec()]
    );
    assert_eq!(zlib[..2], [0x78, 1]);
    assert_eq!(u16::from_be_bytes(zlib[..2].try_into().unwrap()) % 31, 0);
    let mut raw = Vec::new();
    let mut offset = 2;
    let mut blocks = 0;
    loop {
        let header = zlib[offset];
        assert!(
            header == 0 || header == 1,
            "byte-aligned stored blocks only"
        );
        let length = u16::from_le_bytes(zlib[offset + 1..offset + 3].try_into().unwrap());
        let inverse = u16::from_le_bytes(zlib[offset + 3..offset + 5].try_into().unwrap());
        assert_eq!(length, !inverse);
        raw.extend_from_slice(&zlib[offset + 5..offset + 5 + length as usize]);
        offset += 5 + length as usize;
        blocks += 1;
        if header & 1 != 0 {
            break;
        }
    }
    assert_eq!(zlib.len(), offset + 4);
    // Independent per-byte modular sum, rather than the encoder's 5552-byte grouping.
    let (mut a, mut b) = (1u64, 0u64);
    for byte in &raw {
        a = (a + u64::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    assert_eq!(
        ((b << 16) | a) as u32,
        u32::from_be_bytes(zlib[offset..].try_into().unwrap())
    );
    let stride = width as usize * 4 + 1;
    assert_eq!(raw.len(), stride * height as usize);
    let mut rgba = Vec::new();
    for row in raw.chunks_exact(stride) {
        assert_eq!(row[0], 0);
        rgba.extend_from_slice(&row[1..]);
    }
    (width, height, rgba, blocks)
}

fn encoded(image: &RgbaImage) -> Vec<u8> {
    let mut result = Vec::new();
    write_png(image, &mut result).unwrap();
    result
}

#[test]
fn one_pixel_matches_independent_python_zlib_level_zero_golden() {
    // Generated with Python struct + zlib.compress(raw, 0) + zlib.crc32.
    let golden = "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c48900000010494441547801010500faff00ff00008004810180192f85b00000000049454e44ae426082";
    let expected: Vec<u8> = golden
        .as_bytes()
        .chunks_exact(2)
        .map(|bytes| u8::from_str_radix(std::str::from_utf8(bytes).unwrap(), 16).unwrap())
        .collect();
    let image = RgbaImage::new(1, 1, vec![255, 0, 0, 128]).unwrap();
    assert_eq!(encoded(&image), expected);
    let (width, height, pixels, blocks) = decode(&expected);
    assert_eq!((width, height, blocks), (1, 1, 1));
    assert_eq!(pixels, image.rgba());
}

#[test]
fn preserves_channel_order_alpha_and_top_down_rows() {
    let image = RgbaImage::new(
        2,
        2,
        vec![
            255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 17, 33, 65, 200,
        ],
    )
    .unwrap();
    let png = encoded(&image);
    let (width, height, pixels, _) = decode(&png);
    assert_eq!((width, height), image.dimensions());
    assert_eq!(pixels, image.rgba());
    assert_eq!(encoded(&image), png);
}

#[test]
fn blocks_cross_rows_and_include_exact_and_partial_boundaries() {
    for (width, height) in [(1u32, 13_107u32), (16_384, 2), (257, 129), (131, 137)] {
        let bytes: Vec<u8> = (0..width * height * 4)
            .map(|n| (n.wrapping_mul(197) % 256) as u8)
            .collect();
        let image = RgbaImage::new(width, height, bytes).unwrap();
        let (w, h, pixels, blocks) = decode(&encoded(&image));
        assert_eq!((w, h), (width, height));
        assert_eq!(pixels, image.rgba());
        let raw = (width as usize * 4 + 1) * height as usize;
        assert_eq!(blocks, raw.div_ceil(65_535));
    }
}

struct ShortWriter {
    bytes: Vec<u8>,
}
impl Write for ShortWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let length = bytes.len().min(3);
        self.bytes.extend_from_slice(&bytes[..length]);
        Ok(length)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn handles_short_writes_and_propagates_write_zero() {
    let image = RgbaImage::new(2, 1, vec![7; 8]).unwrap();
    let mut short = ShortWriter { bytes: vec![] };
    write_png(&image, &mut short).unwrap();
    assert_eq!(short.bytes, encoded(&image));
    let mut no_space = [0u8; 10];
    let error = write_png(&image, &mut &mut no_space[..]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WriteZero);
}
