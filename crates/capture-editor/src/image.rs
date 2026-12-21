use crate::Error;

/// Maximum uncompressed source/output size: 256,000,000 RGBA bytes.
pub const MAX_PIXELS: u64 = 64_000_000;

/// Straight-alpha RGBA color, in the same channel order as [`RgbaImage`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Color {
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self::rgba(red, green, blue, 255)
    }

    pub const fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    pub const fn channels(self) -> [u8; 4] {
        [self.red, self.green, self.blue, self.alpha]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Image-space pixel edges. Right and bottom are exclusive.
///
/// Reverse-drag coordinates are normalized by editing operations before use.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn from_points(first: Point, second: Point) -> Self {
        Self::new(first.x, first.y, second.x, second.y).normalized()
    }

    pub fn normalized(self) -> Self {
        Self::new(
            self.left.min(self.right),
            self.top.min(self.bottom),
            self.left.max(self.right),
            self.top.max(self.bottom),
        )
    }

    pub fn width(self) -> u32 {
        (i64::from(self.right) - i64::from(self.left)).max(0) as u32
    }

    pub fn height(self) -> u32 {
        (i64::from(self.bottom) - i64::from(self.top)).max(0) as u32
    }

    pub(crate) fn intersect(self, other: Self) -> Option<Self> {
        let result = Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (result.left < result.right && result.top < result.bottom).then_some(result)
    }
}

/// Owned, top-down, tightly packed RGBA8 pixels with straight (unassociated)
/// alpha. Row stride is exactly `width * 4`; there is no DPI conversion.
#[derive(Debug, Eq, PartialEq)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    pub(crate) pixels: Vec<u8>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, Error> {
        let expected = byte_count(width, height)?;
        if pixels.len() != expected {
            return Err(Error::InvalidRgbaLength {
                expected,
                actual: pixels.len(),
            });
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn rgba(&self) -> &[u8] {
        &self.pixels
    }
    pub fn into_rgba(self) -> Vec<u8> {
        self.pixels
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = (y as usize * self.width as usize + x as usize) * 4;
        Some(
            self.pixels[offset..offset + 4]
                .try_into()
                .expect("four channels"),
        )
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    pub(crate) fn cropped(&self, crop: Rect) -> Result<Self, Error> {
        let bytes = byte_count(crop.width(), crop.height())?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(bytes)
            .map_err(|_| Error::AllocationFailed)?;
        let stride = self.width as usize * 4;
        let row_bytes = crop.width() as usize * 4;
        for y in crop.top as usize..crop.bottom as usize {
            let start = y * stride + crop.left as usize * 4;
            pixels.extend_from_slice(&self.pixels[start..start + row_bytes]);
        }
        Self::new(crop.width(), crop.height(), pixels)
    }
}

fn byte_count(width: u32, height: u32) -> Result<usize, Error> {
    if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err(Error::InvalidDimensions);
    }
    let count = u64::from(width) * u64::from(height);
    if count > MAX_PIXELS {
        return Err(Error::ImageTooLarge);
    }
    usize::try_from(count * 4).map_err(|_| Error::ImageTooLarge)
}
