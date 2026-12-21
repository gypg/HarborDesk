use crate::RgbaImage;
use std::io::{self, Write};

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const BLOCK_BYTES: usize = 65_535;
const CRC_TABLE: [u32; 256] = crc_table();

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < table.len() {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = (value >> 1) ^ (0xedb8_8320u32 & 0u32.wrapping_sub(value & 1));
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}

/// Stream a standard RGBA8 PNG with filter 0 and stored DEFLATE blocks.
///
/// This deterministic encoder uses at most 65,535 bytes of scratch storage.
/// It preserves every RGBA channel and emits no timestamps, profile or path
/// metadata. Stored blocks favor offline portability over file compression.
/// The caller owns this writer and handles flushing/publication. Use
/// [`crate::save_png_new`] for a transactional filesystem export.
pub fn write_png<W: Write>(image: &RgbaImage, writer: &mut W) -> io::Result<()> {
    writer.write_all(SIGNATURE)?;
    let mut header = [0u8; 13];
    header[..4].copy_from_slice(&image.width().to_be_bytes());
    header[4..8].copy_from_slice(&image.height().to_be_bytes());
    header[8] = 8;
    header[9] = 6; // RGBA
    chunk(writer, b"IHDR", &header)?;

    let row_bytes = image.width() as usize * 4;
    let stride = row_bytes + 1;
    let raw_length = stride * image.height() as usize;
    let blocks = raw_length.div_ceil(BLOCK_BYTES);
    let idat_length = raw_length + blocks * 5 + 6; // zlib header and Adler-32
    writer.write_all(&(idat_length as u32).to_be_bytes())?;
    let mut idat = Chunk {
        writer,
        crc: 0xffff_ffff,
    };
    idat.write(b"IDAT")?;
    idat.write(&[0x78, 0x01])?;

    let mut scratch = [0u8; BLOCK_BYTES];
    let mut raw_offset = 0usize;
    let mut adler_a = 1u32;
    let mut adler_b = 0u32;
    while raw_offset < raw_length {
        let length = (raw_length - raw_offset).min(BLOCK_BYTES);
        let mut filled = 0;
        while filled < length {
            let position = raw_offset + filled;
            let column = position % stride;
            if column == 0 {
                scratch[filled] = 0; // PNG filter byte for each row
                filled += 1;
            } else {
                let count = (stride - column).min(length - filled);
                let source = (position / stride) * row_bytes + column - 1;
                scratch[filled..filled + count]
                    .copy_from_slice(&image.rgba()[source..source + count]);
                filled += count;
            }
        }
        let final_block = u8::from(raw_offset + length == raw_length);
        idat.write(&[final_block])?; // byte-aligned BTYPE=00
        idat.write(&(length as u16).to_le_bytes())?;
        idat.write(&(!(length as u16)).to_le_bytes())?;
        let data = &scratch[..length];
        for bytes in data.chunks(5552) {
            for byte in bytes {
                adler_a += u32::from(*byte);
                adler_b += adler_a;
            }
            adler_a %= 65_521;
            adler_b %= 65_521;
        }
        idat.write(data)?;
        raw_offset += length;
    }
    idat.write(&((adler_b << 16) | adler_a).to_be_bytes())?;
    idat.finish()?;
    chunk(writer, b"IEND", &[])
}

fn chunk<W: Write>(writer: &mut W, kind: &[u8; 4], data: &[u8]) -> io::Result<()> {
    writer.write_all(&(data.len() as u32).to_be_bytes())?;
    let mut chunk = Chunk {
        writer,
        crc: 0xffff_ffff,
    };
    chunk.write(kind)?;
    chunk.write(data)?;
    chunk.finish()
}

struct Chunk<'a, W> {
    writer: &'a mut W,
    crc: u32,
}

impl<W: Write> Chunk<'_, W> {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.writer.write_all(data)?;
        for byte in data {
            self.crc = (self.crc >> 8) ^ CRC_TABLE[((self.crc ^ u32::from(*byte)) & 255) as usize];
        }
        Ok(())
    }

    fn finish(self) -> io::Result<()> {
        self.writer.write_all(&(!self.crc).to_be_bytes())
    }
}
