//! A small set of reusable widget fonts. A font belongs to its window, not
//! its child controls. Replace fonts on every child before dropping the old
//! set, and release the final set when the children are gone.
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{SendMessageW, WM_SETFONT},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum FontRole {
    Body,
    Heading,
    Caption,
    Day,
}

pub struct ControlFonts([HFONT; 4]);

impl ControlFonts {
    pub fn new(scale: f32) -> Self {
        let scale = if scale.is_finite() {
            scale.clamp(0.25, 12.)
        } else {
            1.
        };
        let face = super::wide("Microsoft YaHei UI");
        Self(
            [
                (14., FW_NORMAL),
                (22., FW_SEMIBOLD),
                (12., FW_NORMAL),
                (16., FW_NORMAL),
            ]
            .map(|(dip, weight)| unsafe {
                CreateFontW(
                    -((dip * scale).round() as i32).max(1),
                    0,
                    0,
                    0,
                    weight as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    OUT_DEFAULT_PRECIS as u32,
                    CLIP_DEFAULT_PRECIS as u32,
                    CLEARTYPE_QUALITY as u32,
                    (DEFAULT_PITCH | FF_SWISS) as u32,
                    face.as_ptr(),
                )
            }),
        )
    }

    pub fn get(&self, role: FontRole) -> HFONT {
        let h = self.0[role as usize];
        if h == 0 {
            unsafe { GetStockObject(DEFAULT_GUI_FONT) }
        } else {
            h
        }
    }

    pub fn apply(&self, child: HWND, role: FontRole) {
        if child != 0 {
            unsafe {
                SendMessageW(child, WM_SETFONT, self.get(role) as usize, 1);
            }
        }
    }
}

impl Drop for ControlFonts {
    fn drop(&mut self) {
        for h in self.0.into_iter().filter(|&h| h != 0) {
            unsafe {
                DeleteObject(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{size_of, zeroed};

    fn height(font: HFONT) -> i32 {
        unsafe {
            let mut lf: LOGFONTW = zeroed();
            assert_eq!(
                GetObjectW(font, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as _),
                size_of::<LOGFONTW>() as i32
            );
            -lf.lfHeight
        }
    }

    #[test]
    fn roles_and_component_zoom_produce_distinct_logical_heights() {
        let a = ControlFonts::new(0.75);
        let b = ControlFonts::new(1.50);
        for role in [
            FontRole::Body,
            FontRole::Heading,
            FontRole::Caption,
            FontRole::Day,
        ] {
            assert!((height(a.get(role)) * 2 - height(b.get(role))).abs() <= 1);
        }
        assert!(height(b.get(FontRole::Heading)) > height(b.get(FontRole::Day)));
    }
}
