//! Edit an already acquired, tightly packed straight-alpha RGBA image.
//!
//! All coordinates refer to physical pixels of the original image, including
//! after a crop. Rectangles are left/top inclusive and right/bottom exclusive.
//! The source never changes. Crop and annotation edits share bounded undo/redo
//! history. [`Editor::render`] returns the current crop with annotations applied.
//!
//! [`save_png_new`] publishes a complete PNG only at a new absolute local path.
//! It refuses every existing target, protecting source files without needing
//! their names. This crate has no screen, window, clipboard, or network API.
//!
//! ```
//! use harbor_capture_editor::{Color, Editor, Point, Rect, RgbaImage, Stroke};
//!
//! let image = RgbaImage::new(12, 10, vec![255; 12 * 10 * 4])?;
//! let mut editor = Editor::new(image);
//! editor.set_crop(Rect::new(1, 1, 11, 9))?;
//! let red = Stroke::new(Color::rgb(239, 68, 68), 2)?;
//! editor.add_rectangle(Rect::new(2, 2, 10, 8), red)?;
//! editor.add_arrow(Point::new(3, 6), Point::new(8, 3), red)?;
//! assert!(editor.undo());
//! assert!(editor.redo());
//! let result = editor.render()?;
//! assert_eq!(result.dimensions(), (10, 8));
//! // editor.save_png_new(&absolute_new_png_path)?;
//! # Ok::<(), harbor_capture_editor::Error>(())
//! ```

mod editor;
mod image;
mod png;
mod raster;
mod save;

pub use editor::{
    Annotation, Editor, Stroke, TextStamp, MAX_ANNOTATIONS, MAX_PATH_POINTS, MAX_STROKE_WIDTH,
    MAX_TEXT_PIXELS, MAX_TEXT_UNITS, MAX_UNDO_STEPS,
};
pub use image::{Color, Point, Rect, RgbaImage, MAX_PIXELS};
pub use png::write_png;
pub use save::save_png_new;

use std::{fmt, io};

/// Operation that failed during a transactional PNG save.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveStage {
    CheckTarget,
    CreateTemporary,
    Encode,
    Flush,
    Sync,
    Publish,
}

/// Typed errors for a panel to report without discarding its editor session.
#[derive(Debug)]
pub enum Error {
    InvalidDimensions,
    ImageTooLarge,
    InvalidRgbaLength { expected: usize, actual: usize },
    AllocationFailed,
    EmptySelection,
    InvalidStrokeWidth,
    DegenerateArrow,
    AnnotationLimit,
    InvalidPath,
    InvalidMosaicSize,
    InvalidText,
    InvalidTextMask,
    InvalidOutputPath,
    AlreadyExists,
    Io { stage: SaveStage, source: io::Error },
}

impl Error {
    pub(crate) fn io(stage: SaveStage, source: io::Error) -> Self {
        if source.kind() == io::ErrorKind::AlreadyExists {
            Self::AlreadyExists
        } else {
            Self::Io { stage, source }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimensions => f.write_str("图像宽高必须是有效的正整数。"),
            Self::ImageTooLarge => f.write_str("图像超过 64,000,000 像素上限。"),
            Self::InvalidRgbaLength { expected, actual } => {
                write!(
                    f,
                    "RGBA 数据长度不符：需要 {expected} 字节，收到 {actual} 字节。"
                )
            }
            Self::AllocationFailed => f.write_str("图像内存分配失败。"),
            Self::EmptySelection => f.write_str("裁切选区与图像没有非空交集。"),
            Self::InvalidStrokeWidth => f.write_str("标注线宽须在 1 至 128 像素之间。"),
            Self::DegenerateArrow => f.write_str("箭头起点和终点须不同。"),
            Self::AnnotationLimit => f.write_str("标注已达 256 项上限。"),
            Self::InvalidPath => f.write_str("笔迹须包含 1 至 8192 个点。"),
            Self::InvalidMosaicSize => f.write_str("马赛克块大小须在 2 至 128 像素之间。"),
            Self::InvalidText => {
                f.write_str("请输入非空文字，最多 4096 个 UTF-16 单元，且不含空字符。")
            }
            Self::InvalidTextMask => f.write_str("文字遮罩尺寸或数据无效，最多 4,000,000 像素。"),
            Self::InvalidOutputPath => f.write_str("请指定一个有效的绝对本地输出文件路径。"),
            Self::AlreadyExists => f.write_str("目标已存在，请另存为新文件。"),
            Self::Io { stage, source } => write!(f, "PNG 保存失败（{stage:?}）：{source}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
