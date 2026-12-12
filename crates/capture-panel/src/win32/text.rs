//! Rasterize UTF-16 with the system's Unicode shaping/font fallback. The
//! resulting grayscale coverage is shared by preview, PNG and clipboard.
use super::*;
use harbor_capture_editor::{TextStamp, MAX_TEXT_PIXELS, MAX_TEXT_UNITS};

pub(super) fn stamp(value: String, size: u16, max_width: u32) -> Result<TextStamp, String> {
    if value.trim().is_empty()
        || value.contains('\0')
        || value.encode_utf16().count() > MAX_TEXT_UNITS
    {
        return Err("请输入非空文字，最多 4096 个 UTF-16 单元。".to_owned());
    }
    let units: Vec<u16> = value.encode_utf16().collect();
    let dc = backend::MemoryDc(unsafe { CreateCompatibleDC(0) });
    if dc.0 == 0 {
        return Err(system_error("创建文字绘图上下文"));
    }
    let font = backend::Bitmap(unsafe {
        CreateFontW(
            -i32::from(size),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        )
    });
    if font.0 == 0 {
        return Err(system_error("创建文字字体"));
    }
    let _font = backend::Selected::new(dc.0, font.0)?;
    let flags = DT_NOPREFIX | DT_WORDBREAK | DT_EDITCONTROL | DT_EXPANDTABS;
    let mut measured = RECT {
        left: 0,
        top: 0,
        right: max_width.clamp(1, 4096) as i32,
        bottom: 0,
    };
    if unsafe {
        DrawTextW(
            dc.0,
            units.as_ptr(),
            units.len() as i32,
            &mut measured,
            flags | DT_CALCRECT,
        )
    } == 0
    {
        return Err(system_error("测量 Unicode 文字"));
    }
    let width = (measured.right - measured.left).max(1) as u32;
    let height = (measured.bottom - measured.top).max(1) as u32;
    if u64::from(width) * u64::from(height) > MAX_TEXT_PIXELS {
        return Err("文字排版超过 4,000,000 像素；请减小字号或分次添加。".to_owned());
    }
    let mut bits = std::ptr::null_mut();
    let bitmap = backend::Bitmap(unsafe {
        CreateDIBSection(
            dc.0,
            &backend::bitmap_info(width, height),
            DIB_RGB_COLORS,
            &mut bits,
            0,
            0,
        )
    });
    if bitmap.0 == 0 || bits.is_null() {
        return Err(system_error("创建文字遮罩"));
    }
    let _bitmap = backend::Selected::new(dc.0, bitmap.0)?;
    unsafe {
        std::ptr::write_bytes(bits.cast::<u8>(), 0, width as usize * height as usize * 4);
        SetBkMode(dc.0, TRANSPARENT as i32);
        SetTextColor(dc.0, 0x00ff_ffff);
    }
    let mut area = RECT {
        left: 0,
        top: 0,
        right: width as i32,
        bottom: height as i32,
    };
    if unsafe { DrawTextW(dc.0, units.as_ptr(), units.len() as i32, &mut area, flags) } == 0
        || unsafe { GdiFlush() } == 0
    {
        return Err(system_error("绘制 Unicode 文字"));
    }
    let pixels = unsafe {
        std::slice::from_raw_parts(bits.cast::<u8>(), width as usize * height as usize * 4)
    };
    let coverage = pixels
        .chunks_exact(4)
        .map(|p| p[0].max(p[1]).max(p[2]))
        .collect();
    TextStamp::new(value, width, height, coverage).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_shaping_produces_reusable_coverage_for_multiline_text() {
        for value in ["HarborDock", "截图中文", "中文 Aé e\u{301}\nالعربية 🖼"] {
            let s = stamp(value.to_owned(), 24, 260).unwrap();
            assert_eq!(s.text(), value);
            assert!(s.coverage().iter().any(|&a| a > 0));
            assert!(s.coverage().iter().any(|&a| a == 0));
        }
        let one = stamp("一行".to_owned(), 24, 260).unwrap();
        let two = stamp("一行\n二行".to_owned(), 24, 260).unwrap();
        assert!(two.dimensions().1 > one.dimensions().1);
        assert!(stamp(" \n".to_owned(), 24, 260).is_err());
    }
}
