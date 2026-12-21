//! Native, explicitly triggered screenshot editing. Opening the panel acquires
//! no screen pixels. `self_check` uses generated images and hidden windows.

mod geometry;
mod model;
pub mod region;

#[cfg(windows)]
mod win32;

use harbor_capture_editor::{RgbaImage, MAX_PIXELS};

pub const WINDOW_CLASS: &str = "HarborDesk.CapturePanel.v1";
pub const REGION_OVERLAY_CLASS: &str = "HarborDesk.CaptureRegion.v1";

/// Physical desktop coordinates; negative monitor origins are valid.
/// There are no device names or persistent monitor identifiers here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub fn dimensions(self) -> Result<(u32, u32), String> {
        let width = i64::from(self.right) - i64::from(self.left);
        let height = i64::from(self.bottom) - i64::from(self.top);
        if width <= 0 || height <= 0 || width > i32::MAX as i64 || height > i32::MAX as i64 {
            return Err("显示器边界无效，请刷新显示器列表。".to_owned());
        }
        if (width as u64) * (height as u64) > MAX_PIXELS {
            return Err("所选显示器超过 64,000,000 像素上限。".to_owned());
        }
        Ok((width as u32, height as u32))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Display {
    pub bounds: ScreenRect,
    pub primary: bool,
}

/// Injectable acquisition port. `displays` returns geometry only. The native
/// window calls `capture` only after an explicit button command, hiding itself
/// and allowing the compositor to refresh. Implementations return top-down,
/// tightly packed straight-alpha RGBA8, with the exact requested dimensions.
pub trait CaptureBackend {
    fn displays(&self) -> Result<Vec<Display>, String>;
    fn capture(&self, display: Display) -> Result<RgbaImage, String>;
}

/// Stable native child IDs for integration and black-box UI checks.
pub mod controls {
    pub const CAPTURE: i32 = 6500;
    pub const DISPLAY: i32 = 6501;
    pub const CROP: i32 = 6502;
    pub const RECTANGLE: i32 = 6503;
    pub const ARROW: i32 = 6504;
    pub const COLOR: i32 = 6505;
    pub const WIDTH: i32 = 6506;
    pub const RESET_CROP: i32 = 6507;
    pub const UNDO: i32 = 6508;
    pub const REDO: i32 = 6509;
    pub const SAVE: i32 = 6510;
    pub const CANVAS: i32 = 6511;
    pub const STATUS: i32 = 6512;
    pub const HELP: i32 = 6513;
    pub const CLOSE: i32 = 6514;
    pub const PEN: i32 = 6515;
    pub const HIGHLIGHTER: i32 = 6516;
    pub const MOSAIC: i32 = 6517;
    pub const TEXT: i32 = 6518;
    pub const ERASER: i32 = 6519;
    pub const COPY: i32 = 6520;
    pub const TEXT_INPUT: i32 = 6521;
    pub const FONT_SIZE: i32 = 6522;
    pub const TEXT_APPLY: i32 = 6523;
    pub const REGION_CAPTURE: i32 = 6524;
}

/// Open an empty, independent native panel and run its owning message loop.
/// It reads screen pixels only in response to “捕获当前屏幕”.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    return win32::run();
    #[cfg(not(windows))]
    Err("截图面板需要 Windows。".to_owned())
}

/// Exercise never-shown real controls using generated images, injected capture and
/// save-dialog ports, and temporary files. Never invokes the screen backend.
pub fn self_check() -> Result<(), String> {
    #[cfg(windows)]
    return win32::self_check();
    #[cfg(not(windows))]
    Err("原生截图面板自检需要 Windows。".to_owned())
}

/// Verify native EDIT copy/save routing on the runner's private station and
/// desktop using generated text only.
pub fn native_edit_self_check() -> Result<(), String> {
    #[cfg(windows)]
    return win32::native_edit_self_check();
    #[cfg(not(windows))]
    Err("原生 EDIT 自检需要 Windows。".to_owned())
}

/// Native clipboard roundtrip for a QA process on a verified private,
/// noninteractive window station and desktop. Copies generated RGBA only after
/// matching their actual names to the GUID-tagged runner environment.
pub fn clipboard_self_check() -> Result<(), String> {
    #[cfg(windows)]
    return win32::clipboard::isolated_self_check();
    #[cfg(not(windows))]
    Err("剪贴板自检需要 Windows。".to_owned())
}

#[cfg(test)]
mod tests;
