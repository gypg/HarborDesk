//! Local-only photo and short-video decoding for Windows native widgets.
//!
//! Photos are decoded with WIC and corrected for EXIF orientation. Videos are
//! read as timestamped BGRA frames with Media Foundation Source Reader. The
//! crate never enumerates libraries, opens capture devices, starts a player, or
//! performs network access.

#![deny(unsafe_op_in_unsafe_fn)]

use std::fmt;

/// Absolute safety ceilings, applied even if a caller requests larger output.
pub const HARD_MAX_DIMENSION: u32 = 4096;
pub const HARD_MAX_PIXELS: u64 = 16_777_216;
pub const DEFAULT_PHOTO_MAX_DIMENSION: u32 = 2560;
pub const DEFAULT_PHOTO_MAX_PIXELS: u64 = 12_000_000;

/// Per-decode output bounds. Aspect ratio is preserved when the source is
/// reduced to these limits. Hard ceilings are always enforced.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodeLimits {
    pub max_dimension: u32,
    pub max_pixels: u64,
}

impl DecodeLimits {
    pub const PHOTO: Self = Self {
        max_dimension: DEFAULT_PHOTO_MAX_DIMENSION,
        max_pixels: DEFAULT_PHOTO_MAX_PIXELS,
    };
    pub const VIDEO: Self = Self {
        max_dimension: HARD_MAX_DIMENSION,
        max_pixels: HARD_MAX_PIXELS,
    };

    fn bounded(self) -> Result<Self, MediaError> {
        if self.max_dimension == 0 || self.max_pixels == 0 {
            return Err(MediaError::InvalidInput(
                "decode limits must be non-zero".into(),
            ));
        }
        Ok(Self {
            max_dimension: self.max_dimension.min(HARD_MAX_DIMENSION),
            max_pixels: self.max_pixels.min(HARD_MAX_PIXELS),
        })
    }
}

/// Decoder failure with a stage and the underlying Windows diagnostic.
#[derive(Debug)]
pub enum MediaError {
    InvalidInput(String),
    UnsupportedPlatform,
    Windows {
        operation: &'static str,
        detail: String,
    },
    AllocationLimit {
        width: u32,
        height: u32,
        limit: u64,
    },
    Decode(String),
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => write!(f, "invalid media input: {message}"),
            Self::UnsupportedPlatform => write!(f, "moments-media requires Windows"),
            Self::Windows { operation, detail } => write!(f, "{operation}: {detail}"),
            Self::AllocationLimit {
                width,
                height,
                limit,
            } => write!(
                f,
                "decoded frame {width}x{height} exceeds pixel allocation limit {limit}"
            ),
            Self::Decode(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for MediaError {}

/// A tightly packed 32-bit BGRA pixel buffer. WIC pixels use premultiplied
/// alpha; video frames are opaque with alpha set to 255.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaFrame {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
    timestamp_100ns: Option<i64>,
    duration_100ns: Option<i64>,
}

impl MediaFrame {
    fn allocate(width: u32, height: u32, limit: u64) -> Result<Self, MediaError> {
        if width == 0 || height == 0 {
            return Err(MediaError::InvalidInput(
                "frame dimensions must be non-zero".into(),
            ));
        }
        if width > HARD_MAX_DIMENSION || height > HARD_MAX_DIMENSION {
            return Err(MediaError::AllocationLimit {
                width,
                height,
                limit: limit.min(HARD_MAX_PIXELS),
            });
        }
        let pixels =
            u64::from(width)
                .checked_mul(u64::from(height))
                .ok_or(MediaError::AllocationLimit {
                    width,
                    height,
                    limit,
                })?;
        if pixels > limit || pixels > HARD_MAX_PIXELS {
            return Err(MediaError::AllocationLimit {
                width,
                height,
                limit: limit.min(HARD_MAX_PIXELS),
            });
        }
        let bytes = pixels
            .checked_mul(4)
            .and_then(|size| usize::try_from(size).ok())
            .ok_or(MediaError::AllocationLimit {
                width,
                height,
                limit,
            })?;
        Ok(Self {
            width,
            height,
            bgra: vec![0; bytes],
            timestamp_100ns: None,
            duration_100ns: None,
        })
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    pub const fn stride(&self) -> usize {
        self.width as usize * 4
    }

    /// Pixels in row-major BGRA byte order.
    pub fn pixels_bgra(&self) -> &[u8] {
        &self.bgra
    }

    /// Source timestamp in Media Foundation 100-nanosecond units; `None` for
    /// photos.
    pub const fn timestamp_100ns(&self) -> Option<i64> {
        self.timestamp_100ns
    }

    /// Source sample duration in Media Foundation 100-nanosecond units;
    /// `None` for photos or when the video sample has no duration metadata.
    pub const fn duration_100ns(&self) -> Option<i64> {
        self.duration_100ns
    }

    /// Crop centrally and resize to the exact target while preserving aspect
    /// ratio (cover behavior). Output allocations obey the hard pixel ceiling.
    pub fn cover(&self, width: u32, height: u32) -> Result<Self, MediaError> {
        let mut out = Self::allocate(width, height, HARD_MAX_PIXELS)?;
        let scale = (width as f64 / self.width as f64).max(height as f64 / self.height as f64);
        let visible_w = width as f64 / scale;
        let visible_h = height as f64 / scale;
        let left = (self.width as f64 - visible_w) / 2.0;
        let top = (self.height as f64 - visible_h) / 2.0;
        for y in 0..height {
            let sy = top + (f64::from(y) + 0.5) * visible_h / f64::from(height) - 0.5;
            for x in 0..width {
                let sx = left + (f64::from(x) + 0.5) * visible_w / f64::from(width) - 0.5;
                sample_bilinear(
                    self,
                    sx,
                    sy,
                    &mut out.bgra[((y * width + x) * 4) as usize..][..4],
                );
            }
        }
        out.timestamp_100ns = self.timestamp_100ns;
        out.duration_100ns = self.duration_100ns;
        Ok(out)
    }
}

fn sample_bilinear(frame: &MediaFrame, x: f64, y: f64, dst: &mut [u8]) {
    let x = x.clamp(0.0, f64::from(frame.width - 1));
    let y = y.clamp(0.0, f64::from(frame.height - 1));
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(frame.width - 1);
    let y1 = (y0 + 1).min(frame.height - 1);
    let fx = x - f64::from(x0);
    let fy = y - f64::from(y0);
    let offsets = [
        ((y0 * frame.width + x0) * 4) as usize,
        ((y0 * frame.width + x1) * 4) as usize,
        ((y1 * frame.width + x0) * 4) as usize,
        ((y1 * frame.width + x1) * 4) as usize,
    ];
    let weights = [
        (1.0 - fx) * (1.0 - fy),
        fx * (1.0 - fy),
        (1.0 - fx) * fy,
        fx * fy,
    ];
    for channel in 0..4 {
        let value = offsets
            .iter()
            .zip(weights)
            .map(|(offset, weight)| f64::from(frame.bgra[offset + channel]) * weight)
            .sum::<f64>();
        dst[channel] = value.round().clamp(0.0, 255.0) as u8;
    }
}

/// Stateless WIC photo entry points. Paths must resolve to a local drive file.
pub struct PhotoDecoder;

impl PhotoDecoder {
    pub fn decode(path: impl AsRef<std::path::Path>) -> Result<MediaFrame, MediaError> {
        Self::decode_with_limits(path, DecodeLimits::PHOTO)
    }

    pub fn decode_with_limits(
        path: impl AsRef<std::path::Path>,
        limits: DecodeLimits,
    ) -> Result<MediaFrame, MediaError> {
        #[cfg(windows)]
        {
            win::decode_photo(path.as_ref(), limits.bounded()?)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, limits);
            Err(MediaError::UnsupportedPlatform)
        }
    }
}

/// Metadata read from a Media Foundation video stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    /// Clockwise source rotation in degrees (0, 90, 180, or 270).
    pub rotation_degrees: u16,
}

/// Synchronous local-file frame reader. The reader is thread-affine and must
/// be created, used, and dropped on the same thread. It has no audio output.
pub struct VideoReader {
    #[cfg(windows)]
    inner: win::VideoReaderInner,
    #[cfg(not(windows))]
    _private: (),
}

impl VideoReader {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, MediaError> {
        Self::open_with_limits(path, DecodeLimits::VIDEO)
    }

    pub fn open_with_limits(
        path: impl AsRef<std::path::Path>,
        limits: DecodeLimits,
    ) -> Result<Self, MediaError> {
        #[cfg(windows)]
        {
            Ok(Self {
                inner: win::VideoReaderInner::open(path.as_ref(), limits.bounded()?)?,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (path, limits);
            Err(MediaError::UnsupportedPlatform)
        }
    }

    pub fn info(&self) -> VideoInfo {
        #[cfg(windows)]
        {
            self.inner.info
        }
        #[cfg(not(windows))]
        {
            unreachable!("VideoReader::open is unavailable off Windows")
        }
    }

    /// Returns the next decoded frame or `None` at end-of-file. The next call
    /// after `None` remains at EOF until `seek` or `replay` is called.
    pub fn read_frame(&mut self) -> Result<Option<MediaFrame>, MediaError> {
        #[cfg(windows)]
        {
            self.inner.read_frame()
        }
        #[cfg(not(windows))]
        {
            Err(MediaError::UnsupportedPlatform)
        }
    }

    /// Seeks to a stream-relative timestamp.
    pub fn seek(&mut self, position: std::time::Duration) -> Result<(), MediaError> {
        #[cfg(windows)]
        {
            self.inner.seek(position)
        }
        #[cfg(not(windows))]
        {
            let _ = position;
            Err(MediaError::UnsupportedPlatform)
        }
    }

    pub fn rewind(&mut self) -> Result<(), MediaError> {
        self.seek(std::time::Duration::ZERO)
    }

    pub fn replay(&mut self) -> Result<(), MediaError> {
        self.rewind()
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::{
        ffi::OsStr,
        marker::PhantomData,
        os::windows::ffi::OsStrExt,
        path::{Component, Path},
        ptr,
        rc::Rc,
        time::Duration,
    };
    use windows::{
        core::{Interface, GUID, PCWSTR},
        Win32::{
            Foundation::{GENERIC_READ, RPC_E_CHANGED_MODE},
            Graphics::Imaging::*,
            Media::MediaFoundation::*,
            Storage::FileSystem::GetDriveTypeW,
            System::{
                Com::StructuredStorage::{
                    PropVariantClear, PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0,
                    PROPVARIANT_0_0_0,
                },
                Com::{
                    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                    COINIT_MULTITHREADED,
                },
                Variant::{VT_I8, VT_UI2},
                WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
            },
        },
    };

    const MAX_SOURCE_DIMENSION: u32 = 32_768;
    const MAX_SOURCE_PIXELS: u64 = 512 * 1024 * 1024;
    const WIC_BGRA_PREMULTIPLIED: GUID = GUID_WICPixelFormat32bppPBGRA;
    const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    struct ComApartment {
        uninitialize: bool,
    }

    impl ComApartment {
        fn enter() -> Result<Self, MediaError> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.0 < 0 && hr != RPC_E_CHANGED_MODE {
                return Err(MediaError::Windows {
                    operation: "CoInitializeEx",
                    detail: format!("HRESULT 0x{:08x}", hr.0 as u32),
                });
            }
            Ok(Self {
                uninitialize: hr.0 >= 0,
            })
        }
    }

    impl Drop for ComApartment {
        fn drop(&mut self) {
            if self.uninitialize {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct MfStartup;

    impl MfStartup {
        fn start() -> Result<Self, MediaError> {
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }
                .map_err(|error| win_error("MFStartup", error))?;
            Ok(Self)
        }
    }

    impl Drop for MfStartup {
        fn drop(&mut self) {
            let _ = unsafe { MFShutdown() };
        }
    }

    fn win_error(operation: &'static str, error: windows::core::Error) -> MediaError {
        MediaError::Windows {
            operation,
            detail: error.to_string(),
        }
    }

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(Some(0)).collect()
    }

    fn media_foundation_wide(path: &Path) -> Vec<u16> {
        let mut encoded = path.as_os_str().encode_wide().collect::<Vec<_>>();
        // MFCreateSourceReaderFromURL treats the extended Win32 prefix as a
        // URL authority. Feed it a normal drive path after local_file has
        // already canonicalized and rejected UNC/device targets.
        if encoded.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16]) {
            encoded.drain(..4);
        }
        encoded.push(0);
        encoded
    }

    /// Only drive-letter absolute paths are passed to WIC/MF. The lexical
    /// gate must run before canonicalize or any other filesystem operation so
    /// network, device, URL, and ADS-shaped inputs are rejected without I/O.
    fn local_file(path: &Path) -> Result<(std::path::PathBuf, Vec<u16>), MediaError> {
        validate_local_path_lexically(path)?;
        let resolved = path.canonicalize().map_err(|error| {
            MediaError::Decode(format!(
                "cannot resolve media file {}: {error}",
                path.display()
            ))
        })?;
        let is_drive = matches!(
            resolved.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))
        );
        if !is_drive || !resolved.is_file() {
            return Err(MediaError::InvalidInput(
                "expected an existing local drive file (UNC and device paths are not accepted)"
                    .into(),
            ));
        }
        let mut root = resolved
            .components()
            .next()
            .expect("drive prefix was checked")
            .as_os_str()
            .encode_wide()
            .collect::<Vec<_>>();
        // Drive prefixes for ordinary paths include the trailing slash;
        // keep one for GetDriveTypeW whether the prefix was verbatim or not.
        if !root.ends_with(&[b'\\' as u16]) {
            root.push(b'\\' as u16);
        }
        root.push(0);
        let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        if !matches!(
            kind,
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK
        ) {
            return Err(MediaError::InvalidInput(
                "media must be stored on a local fixed, removable, optical, or RAM drive".into(),
            ));
        }
        let wide = wide(resolved.as_os_str());
        Ok((resolved, wide))
    }

    /// Pure lexical admission gate for the public media path boundary.
    ///
    /// This deliberately does not call `canonicalize`, inspect metadata, or
    /// query a drive. It accepts only ordinary `X:\...` / `X:/...` paths;
    /// canonicalization may later return a `\\?\X:\...` verbatim path, which
    /// is accepted by `local_file`'s resolved-drive check.
    fn validate_local_path_lexically(path: &Path) -> Result<(), MediaError> {
        let units = path.as_os_str().encode_wide().collect::<Vec<_>>();
        let reject = |reason: &'static str| {
            Err(MediaError::InvalidInput(format!(
                "media path rejected before filesystem access: {reason}"
            )))
        };

        if units.is_empty() || units.contains(&0) {
            return reject("path is empty or contains NUL");
        }
        if units.len() >= 2 && units[0] == b'\\' as u16 && units[1] == b'\\' as u16 {
            return reject("UNC and device paths are not accepted");
        }
        let is_ascii_letter = |unit: u16| matches!(unit, 65..=90 | 97..=122);
        if units.len() < 2 || !is_ascii_letter(units[0]) || units[1] != b':' as u16 {
            return reject("only an absolute drive-letter path is accepted");
        }
        if units.iter().skip(2).any(|unit| *unit == b':' as u16) {
            return reject("URL schemes and alternate data streams are not accepted");
        }

        let mut components = path.components();
        match components.next() {
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), std::path::Prefix::Disk(_)) => {}
            _ => return reject("only an ordinary drive prefix is accepted"),
        }
        if !matches!(components.next(), Some(Component::RootDir)) {
            return reject("drive-relative paths are not accepted");
        }
        Ok(())
    }

    fn factory() -> Result<IWICImagingFactory, MediaError> {
        unsafe {
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|error| win_error("CoCreateInstance(WIC)", error))
        }
    }

    fn exif_orientation(frame: &IWICBitmapFrameDecode) -> u16 {
        let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
            return 1;
        };
        for query in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"] {
            let query = query.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
            let mut value = PROPVARIANT::default();
            let result = unsafe { reader.GetMetadataByName(PCWSTR(query.as_ptr()), &mut value) };
            let orientation = if result.is_ok() {
                unsafe {
                    let prop = &value.Anonymous.Anonymous;
                    if prop.vt == VT_UI2 {
                        prop.Anonymous.uiVal
                    } else {
                        0
                    }
                }
            } else {
                0
            };
            let _ = unsafe { PropVariantClear(&mut value) };
            if (1..=8).contains(&orientation) {
                return orientation;
            }
        }
        1
    }

    fn transform_for_orientation(orientation: u16) -> WICBitmapTransformOptions {
        match orientation {
            2 => WICBitmapTransformFlipHorizontal,
            3 => WICBitmapTransformRotate180,
            4 => WICBitmapTransformFlipVertical,
            5 => WICBitmapTransformOptions(
                WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0,
            ),
            6 => WICBitmapTransformRotate90,
            7 => WICBitmapTransformOptions(
                WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0,
            ),
            8 => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        }
    }

    fn checked_source_size(width: u32, height: u32) -> Result<(), MediaError> {
        let pixels = u64::from(width) * u64::from(height);
        if width == 0
            || height == 0
            || width > MAX_SOURCE_DIMENSION
            || height > MAX_SOURCE_DIMENSION
            || pixels > MAX_SOURCE_PIXELS
        {
            return Err(MediaError::AllocationLimit {
                width,
                height,
                limit: MAX_SOURCE_PIXELS,
            });
        }
        Ok(())
    }

    fn scaled_dimensions(width: u32, height: u32, limits: DecodeLimits) -> (u32, u32) {
        let ratio = (f64::from(limits.max_dimension) / f64::from(width))
            .min(f64::from(limits.max_dimension) / f64::from(height))
            .min((limits.max_pixels as f64 / (f64::from(width) * f64::from(height))).sqrt())
            .min(1.0);
        (
            (f64::from(width) * ratio).floor().max(1.0) as u32,
            (f64::from(height) * ratio).floor().max(1.0) as u32,
        )
    }

    pub(super) fn decode_photo(
        path: &Path,
        limits: DecodeLimits,
    ) -> Result<MediaFrame, MediaError> {
        let _apartment = ComApartment::enter()?;
        let (_resolved, filename) = local_file(path)?;
        let factory = factory()?;
        let decoder = unsafe {
            factory.CreateDecoderFromFilename(
                PCWSTR(filename.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
        }
        .map_err(|error| win_error("WIC open photo", error))?;
        let source_frame = unsafe { decoder.GetFrame(0) }
            .map_err(|error| win_error("WIC read photo frame", error))?;
        let mut width = 0;
        let mut height = 0;
        unsafe { source_frame.GetSize(&mut width, &mut height) }
            .map_err(|error| win_error("WIC read photo dimensions", error))?;
        checked_source_size(width, height)?;

        let transform = transform_for_orientation(exif_orientation(&source_frame));
        let mut source: IWICBitmapSource = source_frame
            .cast()
            .map_err(|error| win_error("WIC source interface", error))?;
        if transform != WICBitmapTransformRotate0 {
            let rotator = unsafe { factory.CreateBitmapFlipRotator() }
                .map_err(|error| win_error("WIC create orientation transform", error))?;
            unsafe { rotator.Initialize(&source, transform) }
                .map_err(|error| win_error("WIC apply EXIF orientation", error))?;
            source = rotator
                .cast()
                .map_err(|error| win_error("WIC transformed source", error))?;
            unsafe { source.GetSize(&mut width, &mut height) }
                .map_err(|error| win_error("WIC oriented dimensions", error))?;
        }

        let (target_width, target_height) = scaled_dimensions(width, height, limits);
        let source = if (target_width, target_height) != (width, height) {
            let scaler = unsafe { factory.CreateBitmapScaler() }
                .map_err(|error| win_error("WIC create photo scaler", error))?;
            unsafe {
                scaler.Initialize(
                    &source,
                    target_width,
                    target_height,
                    WICBitmapInterpolationModeFant,
                )
            }
            .map_err(|error| win_error("WIC scale photo", error))?;
            scaler
                .cast::<IWICBitmapSource>()
                .map_err(|error| win_error("WIC scaled source", error))?
        } else {
            source
        };

        let converter = unsafe { factory.CreateFormatConverter() }
            .map_err(|error| win_error("WIC create BGRA converter", error))?;
        unsafe {
            converter.Initialize(
                &source,
                &WIC_BGRA_PREMULTIPLIED,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
        }
        .map_err(|error| win_error("WIC convert photo to BGRA", error))?;
        let mut output = MediaFrame::allocate(target_width, target_height, limits.max_pixels)?;
        unsafe { converter.CopyPixels(ptr::null(), target_width * 4, &mut output.bgra) }
            .map_err(|error| win_error("WIC copy decoded pixels", error))?;
        Ok(output)
    }

    pub(super) struct VideoReaderInner {
        reader: Option<IMFSourceReader>,
        mf: Option<MfStartup>,
        apartment: Option<ComApartment>,
        pub(super) info: VideoInfo,
        limits: DecodeLimits,
        eof: bool,
        _not_send_or_sync: PhantomData<Rc<()>>,
    }

    impl Drop for VideoReaderInner {
        fn drop(&mut self) {
            self.reader.take();
            self.mf.take();
            self.apartment.take();
        }
    }

    impl VideoReaderInner {
        pub(super) fn open(path: &Path, limits: DecodeLimits) -> Result<Self, MediaError> {
            let apartment = ComApartment::enter()?;
            let (resolved, _) = local_file(path)?;
            let filename = media_foundation_wide(&resolved);
            let mf = MfStartup::start()?;
            let mut attributes = None;
            unsafe { MFCreateAttributes(&mut attributes, 1) }
                .map_err(|error| win_error("MFCreateAttributes", error))?;
            let attributes = attributes.ok_or_else(|| {
                MediaError::Decode("MFCreateAttributes returned no attributes".into())
            })?;
            unsafe { attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1) }
                .map_err(|error| win_error("enable MF video processing", error))?;
            let reader =
                unsafe { MFCreateSourceReaderFromURL(PCWSTR(filename.as_ptr()), &attributes) }
                    .map_err(|error| win_error("MF open local video", error))?;
            let all_streams = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
            unsafe {
                reader
                    .SetStreamSelection(all_streams, false)
                    .map_err(|error| win_error("deselect MF streams", error))?;
                reader
                    .SetStreamSelection(VIDEO_STREAM, true)
                    .map_err(|error| win_error("select MF video stream", error))?;
            }
            let native = unsafe { reader.GetNativeMediaType(VIDEO_STREAM, 0) }
                .map_err(|error| win_error("read native video format", error))?;
            let frame_size = unsafe { native.GetUINT64(&MF_MT_FRAME_SIZE) }
                .map_err(|error| win_error("read video frame size", error))?;
            let width = (frame_size >> 32) as u32;
            let height = frame_size as u32;
            checked_source_size(width, height)?;
            let rotation = unsafe { native.GetUINT32(&MF_MT_VIDEO_ROTATION) }.unwrap_or(0);
            let rotation_degrees = match rotation {
                90 | 180 | 270 => rotation as u16,
                _ => 0,
            };
            let output = unsafe { MFCreateMediaType() }
                .map_err(|error| win_error("MFCreateMediaType(BGRA)", error))?;
            unsafe {
                output
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|error| win_error("set MF video major type", error))?;
                output
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                    .map_err(|error| win_error("set MF RGB32 subtype", error))?;
                reader
                    .SetCurrentMediaType(VIDEO_STREAM, None, &output)
                    .map_err(|error| win_error("set MF BGRA output", error))?;
            }
            let current = unsafe { reader.GetCurrentMediaType(VIDEO_STREAM) }
                .map_err(|error| win_error("read configured video format", error))?;
            let actual_size = unsafe { current.GetUINT64(&MF_MT_FRAME_SIZE) }
                .map_err(|error| win_error("read configured frame size", error))?;
            let width = (actual_size >> 32) as u32;
            let height = actual_size as u32;
            if width > limits.max_dimension || height > limits.max_dimension {
                return Err(MediaError::AllocationLimit {
                    width,
                    height,
                    limit: limits.max_pixels,
                });
            }
            let pixels = u64::from(width) * u64::from(height);
            if pixels > limits.max_pixels {
                return Err(MediaError::AllocationLimit {
                    width,
                    height,
                    limit: limits.max_pixels,
                });
            }
            Ok(Self {
                reader: Some(reader),
                mf: Some(mf),
                apartment: Some(apartment),
                info: VideoInfo {
                    width,
                    height,
                    rotation_degrees,
                },
                limits,
                eof: false,
                _not_send_or_sync: PhantomData,
            })
        }

        fn source_reader(&self) -> Result<&IMFSourceReader, MediaError> {
            self.reader
                .as_ref()
                .ok_or_else(|| MediaError::Decode("video reader is closed".into()))
        }

        pub(super) fn seek(&mut self, position: Duration) -> Result<(), MediaError> {
            let ticks = position.as_nanos() / 100;
            let ticks = i64::try_from(ticks)
                .map_err(|_| MediaError::InvalidInput("seek position is too large".into()))?;
            let mut variant = PROPVARIANT::default();
            variant.Anonymous = PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_I8,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 { hVal: ticks },
                }),
            };
            let result = unsafe {
                self.source_reader()?
                    .SetCurrentPosition(&GUID::zeroed(), &variant)
            }
            .map_err(|error| win_error("seek video", error));
            let _ = unsafe { PropVariantClear(&mut variant) };
            result?;
            self.eof = false;
            Ok(())
        }

        pub(super) fn read_frame(&mut self) -> Result<Option<MediaFrame>, MediaError> {
            if self.eof {
                return Ok(None);
            }
            let reader = self.source_reader()?;
            loop {
                let mut flags = 0;
                let mut timestamp = 0i64;
                let mut sample = None;
                unsafe {
                    reader.ReadSample(
                        VIDEO_STREAM,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                }
                .map_err(|error| win_error("read video sample", error))?;
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err(MediaError::Decode(
                        "Media Foundation source reader reported a stream error".into(),
                    ));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.eof = true;
                    return Ok(None);
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    return Err(MediaError::Decode(
                        "video format changed mid-stream; reopen the reader for the new format"
                            .into(),
                    ));
                }
                let Some(sample) = sample else {
                    continue;
                };
                let duration_100ns = unsafe { sample.GetSampleDuration() }.ok();
                let buffer = unsafe { sample.ConvertToContiguousBuffer() }
                    .map_err(|error| win_error("get decoded video buffer", error))?;
                let mut frame = self.copy_bgra(&buffer)?;
                frame.timestamp_100ns = Some(timestamp.max(0));
                frame.duration_100ns = duration_100ns;
                if self.info.rotation_degrees != 0 {
                    frame = rotate_frame(frame, self.info.rotation_degrees)?;
                }
                return Ok(Some(frame));
            }
        }

        fn copy_bgra(&self, buffer: &IMFMediaBuffer) -> Result<MediaFrame, MediaError> {
            let mut frame =
                MediaFrame::allocate(self.info.width, self.info.height, self.limits.max_pixels)?;
            if let Ok(two_d) = buffer.cast::<IMF2DBuffer>() {
                let mut scan = ptr::null_mut();
                let mut pitch = 0i32;
                if unsafe { two_d.Lock2D(&mut scan, &mut pitch) }.is_ok() {
                    let copied = copy_video_rows(
                        scan,
                        pitch,
                        self.info.width,
                        self.info.height,
                        &mut frame.bgra,
                    );
                    let unlocked = unsafe { two_d.Unlock2D() };
                    copied?;
                    unlocked.map_err(|error| win_error("unlock video buffer", error))?;
                    return Ok(frame);
                }
            }

            let mut data = ptr::null_mut();
            let mut current_length = 0u32;
            unsafe { buffer.Lock(&mut data, None, Some(&mut current_length)) }
                .map_err(|error| win_error("lock video buffer", error))?;
            let stride = self.info.width as usize * 4;
            let needed = stride.checked_mul(self.info.height as usize).ok_or(
                MediaError::AllocationLimit {
                    width: self.info.width,
                    height: self.info.height,
                    limit: self.limits.max_pixels,
                },
            )?;
            let copied = if current_length as usize >= needed {
                unsafe {
                    ptr::copy_nonoverlapping(data, frame.bgra.as_mut_ptr(), needed);
                }
                Ok(())
            } else {
                Err(MediaError::Decode(format!(
                    "decoded video buffer has {} bytes; {needed} required",
                    current_length
                )))
            };
            let unlocked = unsafe { buffer.Unlock() };
            copied?;
            unlocked.map_err(|error| win_error("unlock video buffer", error))?;
            for alpha in frame.bgra.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
            Ok(frame)
        }
    }

    fn copy_video_rows(
        scan: *const u8,
        pitch: i32,
        width: u32,
        height: u32,
        output: &mut [u8],
    ) -> Result<(), MediaError> {
        let row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| MediaError::Decode("video stride overflow".into()))?;
        if scan.is_null() || (pitch.unsigned_abs() as usize) < row_bytes {
            return Err(MediaError::Decode(
                "invalid decoded video row stride".into(),
            ));
        }
        for y in 0..height as usize {
            let source = unsafe { scan.offset((y as isize) * pitch as isize) };
            let destination = &mut output[y * row_bytes..(y + 1) * row_bytes];
            unsafe { ptr::copy_nonoverlapping(source, destination.as_mut_ptr(), row_bytes) };
            for alpha in destination.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
        }
        Ok(())
    }

    fn rotate_frame(frame: MediaFrame, degrees: u16) -> Result<MediaFrame, MediaError> {
        if !matches!(degrees, 90 | 180 | 270) {
            return Ok(frame);
        }
        let (width, height) = if degrees == 90 || degrees == 270 {
            (frame.height, frame.width)
        } else {
            (frame.width, frame.height)
        };
        let mut output = MediaFrame::allocate(width, height, HARD_MAX_PIXELS)?;
        output.timestamp_100ns = frame.timestamp_100ns;
        output.duration_100ns = frame.duration_100ns;
        for y in 0..height {
            for x in 0..width {
                let (sx, sy) = match degrees {
                    90 => (y, frame.height - 1 - x),
                    180 => (frame.width - 1 - x, frame.height - 1 - y),
                    270 => (frame.width - 1 - y, x),
                    _ => unreachable!(),
                };
                let source = ((sy * frame.width + sx) * 4) as usize;
                let target = ((y * width + x) * 4) as usize;
                output.bgra[target..target + 4].copy_from_slice(&frame.bgra[source..source + 4]);
            }
        }
        Ok(output)
    }

    #[cfg(test)]
    mod path_tests {
        use super::*;

        #[test]
        fn lexical_gate_rejects_non_local_shapes_without_filesystem_io() {
            // These paths do not need to exist. The pure gate rejects them
            // before local_file can reach canonicalize, drive inspection, WIC,
            // or Media Foundation.
            for value in [
                r"\\server\share\photo.png",
                r"\\?\C:\device-style.png",
                r"\\.\PhysicalDrive0",
                r"https://example.invalid/photo.png",
                r"file:///C:/photo.png",
                r"C:\Pictures\photo.png:thumb",
                r"C:relative.png",
                r"relative.png",
            ] {
                let error = validate_local_path_lexically(Path::new(value)).unwrap_err();
                assert!(
                    matches!(error, MediaError::InvalidInput(ref message) if message.contains("before filesystem access")),
                    "{value:?} was not rejected by the pure lexical gate: {error}"
                );
            }
        }

        #[test]
        fn lexical_gate_accepts_ordinary_drive_paths_for_later_canonicalize() {
            for value in [
                r"C:\Pictures\中文\photo.png",
                r"D:/Videos/clip.avi",
                r"Z:\nested\..\photo.jpg",
            ] {
                validate_local_path_lexically(Path::new(value)).unwrap();
            }
        }
    }
}

#[cfg(not(windows))]
impl VideoReader {
    pub fn info(&self) -> VideoInfo {
        unreachable!("VideoReader::open is unavailable off Windows")
    }
}

#[cfg(test)]
mod tests;
