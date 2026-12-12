use crate::{Error, Result};
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
pub struct Avatar {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
pub fn validate(bytes: Vec<u8>) -> Result<Avatar> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::AvatarTooLarge);
    }
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.len() >= 16
        && &bytes[..4] == b"RIFF"
        && &bytes[8..12] == b"WEBP"
        && u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize == bytes.len() - 8
    {
        "image/webp"
    } else {
        return Err(Error::InvalidAvatar);
    };
    let (width, height, pixels) = decode(&bytes)?;
    Ok(Avatar {
        bytes,
        mime: mime.into(),
        width,
        height,
        pixels,
    })
}
#[cfg(windows)]
fn decode(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    use windows::{
        core::Interface,
        Win32::{Graphics::Imaging::*, System::Com::*},
    };
    let run = || -> windows::core::Result<(u32, u32, Vec<u8>)> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            struct Apartment(bool);
            impl Drop for Apartment {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe { CoUninitialize() }
                    }
                }
            }
            let _apt = Apartment(hr.is_ok());
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = factory.CreateStream()?;
            stream.InitializeFromMemory(bytes)?;
            let decoder = factory.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnLoad,
            )?;
            if decoder.GetFrameCount()? != 1 {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    0x80070057u32 as i32,
                )));
            }
            let frame = decoder.GetFrame(0)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height)?;
            if width == 0
                || height == 0
                || width > 4096
                || height > 4096
                || width as u64 * height as u64 > 16 * 1024 * 1024
            {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    0x80070057u32 as i32,
                )));
            }
            let converter = factory.CreateFormatConverter()?;
            converter.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            let mut pixels = vec![0; (width * height * 4) as usize];
            converter.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
            let _ = stream.cast::<windows::Win32::System::Com::IStream>()?;
            Ok((width, height, pixels))
        }
    };
    run().map_err(|_| Error::InvalidAvatar)
}
#[cfg(not(windows))]
fn decode(_: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    Err(Error::InvalidAvatar)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wic_forces_full_decode_and_size_limits() {
        let png=crate::crypto::unb64("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8_x8AAwMCAO-aXx8AAAAASUVORK5CYII").unwrap();
        let a = validate(png.clone()).unwrap();
        assert_eq!((a.width, a.height, a.pixels.len()), (1, 1, 4));
        assert_eq!(
            validate(png[..20].to_vec()).err(),
            Some(Error::InvalidAvatar)
        );
        assert_eq!(
            validate(vec![0; MAX_BYTES + 1]).err(),
            Some(Error::AvatarTooLarge)
        );
    }
}
