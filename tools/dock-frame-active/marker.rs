//! Fixed physical-pixel, opaque protocol. This file also builds with rustc --test.
pub const MAGIC: u16 = 0xd726;
pub const CONTROL: u32 = 0xa65c39d2;
pub const GUARD: u32 = 0x607080;
pub const ZERO: u32 = 0x202020;
pub const ONE: u32 = 0xe0e0e0;
pub const MARKER_SIZE: [i32; 2] = [264, 12];
pub const CONTROL_SIZE: [i32; 2] = [72, 12];
pub const PIXELS: usize = 4032;
pub const FILL_COUNT: usize = 162;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect(pub [i32; 4]);
impl Rect {
    pub fn width(self) -> i32 { self.0[2] - self.0[0] }
    pub fn height(self) -> i32 { self.0[3] - self.0[1] }
    pub fn inside(self, w: i32, h: i32) -> bool {
        self.0[0] >= 0 && self.0[1] >= 0 && self.width() > 0 && self.height() > 0
            && self.0[2] <= w && self.0[3] <= h
    }
}

pub fn layout(w: i32, h: i32, oy: i32, dpi: u32) -> Result<[Rect; 2], &'static str> {
    let y = oy + (112.0 * dpi as f64 / 96.0).round() as i32;
    let x = w / 2;
    let boxes = [Rect([x-132, y, x+132, y+12]), Rect([x-36, y+16, x+36, y+28])];
    if !boxes.iter().all(|r| r.inside(w, h)) { return Err("marker_outside_client"); }
    Ok(boxes)
}

pub fn crc(bytes: &[u8]) -> u16 {
    let mut c = 0xffffu16;
    for b in bytes {
        c ^= (*b as u16) << 8;
        for _ in 0..8 { c = if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 }; }
    }
    c
}
pub fn packet(nonce: u64, sequence: u32) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[..2].copy_from_slice(&MAGIC.to_be_bytes());
    bytes[2..10].copy_from_slice(&nonce.to_be_bytes());
    bytes[10..14].copy_from_slice(&sequence.to_be_bytes());
    let check = crc(&bytes[..14]);
    bytes[14..].copy_from_slice(&check.to_be_bytes());
    bytes
}
pub fn fills(rect: Rect, bytes: &[u8]) -> Vec<(Rect, u32)> {
    assert_eq!(rect.width(), bytes.len() as i32 * 16 + 8);
    assert_eq!(rect.height(), 12);
    let mut out = vec![(rect, GUARD)];
    for (i, bit) in bytes.iter().flat_map(|b| (0..8).rev().map(move |s| (b >> s) & 1)).enumerate() {
        let x = rect.0[0] + 4 + i as i32 * 2;
        out.push((Rect([x, rect.0[1]+2, x+2, rect.0[1]+10]), if bit == 0 { ZERO } else { ONE }));
    }
    out
}
pub fn reference(bytes: &[u8]) -> Vec<u32> {
    let rect = Rect([0,0,bytes.len() as i32*16+8,12]);
    let mut pixels = vec![0; (rect.width()*rect.height()) as usize];
    for (r, color) in fills(rect, bytes) {
        for y in r.0[1]..r.0[3] { for x in r.0[0]..r.0[2] {
            pixels[(y*rect.width()+x) as usize] = color;
        }}
    }
    pixels
}
fn near(a: u32, b: u32) -> bool {
    [0,8,16].iter().all(|s| (((a >> s)&255) as i32 - ((b >> s)&255) as i32).abs() <= 1)
}
pub fn decode(pixels: &[u32], byte_count: usize) -> Result<Vec<u8>, &'static str> {
    let width = byte_count * 16 + 8;
    if pixels.len() != width*12 { return Err("wrong_pixel_count"); }
    let mut bytes = vec![0; byte_count];
    for i in 0..byte_count*8 {
        let value = pixels[2*width+4+i*2];
        let bit = if near(value, ZERO) {0} else if near(value, ONE) {1} else {return Err("unknown_bit_color")};
        bytes[i/8] |= bit << (7-i%8);
    }
    if !pixels.iter().zip(reference(&bytes)).all(|(&a,b)| near(a,b)) {
        return Err("guard_or_cell_mismatch");
    }
    Ok(bytes)
}
pub fn identify(pixels: &[u32]) -> Result<(u64,u32), &'static str> {
    let b = decode(pixels,16)?;
    if b[..2] != MAGIC.to_be_bytes() {return Err("wrong_magic");}
    if crc(&b[..14]) != u16::from_be_bytes(b[14..16].try_into().unwrap()) {return Err("bad_crc");}
    Ok((u64::from_be_bytes(b[2..10].try_into().unwrap()),u32::from_be_bytes(b[10..14].try_into().unwrap())))
}
pub fn control(pixels: &[u32]) -> bool {
    decode(pixels,4).is_ok_and(|b| b == CONTROL.to_be_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn crc_reference() { assert_eq!(crc(b"123456789"),0x29b1); }
    #[test] fn packet_roundtrip() {for n in [0,1,0xffffffff] {for s in [1,15,256,0xffffffff] {
        assert_eq!(identify(&reference(&packet(n,s))),Ok((n,s)));
    }}}
    #[test] fn static_control() {assert!(control(&reference(&CONTROL.to_be_bytes())));}
    #[test] fn wrong_control() {assert!(!control(&reference(&(CONTROL^1).to_be_bytes())));}
    #[test] fn corrupt_guard() {let mut p=reference(&packet(1,2));p[0]=0;assert!(identify(&p).is_err());}
    #[test] fn corrupt_single_pixel() {let mut p=reference(&packet(1,2));p[200*4+15]^=0xff;assert!(identify(&p).is_err());}
    #[test] fn crc_rejects_consistent_changed_cell() {let mut b=packet(1,2);b[13]^=1;assert_eq!(identify(&reference(&b)),Err("bad_crc"));}
    #[test] fn wrong_magic() {let mut b=packet(1,2);b[0]^=1;assert_eq!(identify(&reference(&b)),Err("wrong_magic"));}
    #[test] fn truncated() {assert!(identify(&vec![0;3167]).is_err());}
    #[test] fn exact_work() {let a=fills(Rect([0,0,264,12]),&packet(1,1));let b=fills(Rect([0,0,72,12]),&CONTROL.to_be_bytes());
        assert_eq!(a.len()+b.len(),FILL_COUNT);assert_eq!(264*12+72*12,PIXELS);}
    #[test] fn five_scales_fit() {for dpi in [72,96,120,144,192] {let w=860*dpi/96;let h=144*dpi/96;let oy=h as i32-(172.0*dpi as f64/96.).round() as i32;
        assert!(layout(w as i32,h as i32,oy,dpi).is_ok());}}
    #[test] fn outside_stops() {assert_eq!(layout(199,12,0,96),Err("marker_outside_client"));}
    #[test] fn each_sequence_changes_only_dynamic_marker() {let static_a=reference(&CONTROL.to_be_bytes());
        assert_ne!(reference(&packet(0x1234,1)),reference(&packet(0x1234,2)));assert_eq!(static_a,reference(&CONTROL.to_be_bytes()));}
}
