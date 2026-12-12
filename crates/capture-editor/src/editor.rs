use crate::{raster, save_png_new, Color, Error, Point, Rect, RgbaImage};
use std::path::Path;
use std::sync::Arc;

pub const MAX_ANNOTATIONS: usize = 256;
pub const MAX_UNDO_STEPS: usize = 64;
pub const MAX_STROKE_WIDTH: u16 = 128;
pub const MAX_PATH_POINTS: usize = 8192;
pub const MAX_TEXT_UNITS: usize = 4096;
pub const MAX_TEXT_PIXELS: u64 = 4_000_000;

/// Unicode text shaped by the host's native text renderer. Coverage is a
/// top-down grayscale alpha mask, independent of color and source pixels.
/// Sharing immutable paths/masks keeps undo snapshots small.
#[derive(Debug, Eq, PartialEq)]
pub struct TextStamp {
    text: String,
    width: u32,
    height: u32,
    coverage: Vec<u8>,
}

impl TextStamp {
    pub fn new(text: String, width: u32, height: u32, coverage: Vec<u8>) -> Result<Self, Error> {
        if text.trim().is_empty()
            || text.contains('\0')
            || text.encode_utf16().count() > MAX_TEXT_UNITS
        {
            return Err(Error::InvalidText);
        }
        if width == 0
            || height == 0
            || u64::from(width) * u64::from(height) > MAX_TEXT_PIXELS
            || coverage.len() as u64 != u64::from(width) * u64::from(height)
        {
            return Err(Error::InvalidTextMask);
        }
        Ok(Self {
            text,
            width,
            height,
            coverage,
        })
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn coverage(&self) -> &[u8] {
        &self.coverage
    }
}

/// Physical-pixel stroke. Rectangle outlines grow inward; arrow shafts are
/// centered on their segment. Rendering uses deterministic integer coverage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stroke {
    pub color: Color,
    pub width: u16,
}

impl Stroke {
    pub fn new(color: Color, width: u16) -> Result<Self, Error> {
        let result = Self { color, width };
        result.validate()?;
        Ok(result)
    }

    fn validate(self) -> Result<(), Error> {
        if self.width == 0 || self.width > MAX_STROKE_WIDTH {
            Err(Error::InvalidStrokeWidth)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Annotation {
    Rectangle {
        rect: Rect,
        stroke: Stroke,
    },
    Arrow {
        from: Point,
        to: Point,
        stroke: Stroke,
    },
    Pen {
        points: Arc<[Point]>,
        stroke: Stroke,
    },
    /// Width is the actual physical-pixel diameter. Alpha is capped at 85/255;
    /// coverage is unioned so a crossing in one stroke is blended only once.
    Highlighter {
        points: Arc<[Point]>,
        stroke: Stroke,
    },
    Mosaic {
        points: Arc<[Point]>,
        width: u16,
        block_size: u16,
    },
    Text {
        origin: Point,
        stamp: Arc<TextStamp>,
        color: Color,
    },
    /// Restore immutable source pixels under the entire brush path.
    Eraser {
        points: Arc<[Point]>,
        width: u16,
    },
}

impl Annotation {
    fn normalized(self) -> Result<Self, Error> {
        match self {
            Self::Rectangle { rect, stroke } => {
                stroke.validate()?;
                let rect = rect.normalized();
                if rect.width() == 0 || rect.height() == 0 {
                    return Err(Error::EmptySelection);
                }
                Ok(Self::Rectangle { rect, stroke })
            }
            Self::Arrow { from, to, stroke } => {
                stroke.validate()?;
                if from == to {
                    return Err(Error::DegenerateArrow);
                }
                Ok(self)
            }
            Self::Pen { ref points, stroke } | Self::Highlighter { ref points, stroke } => {
                validate_path(points, stroke.width)?;
                Ok(self)
            }
            Self::Mosaic {
                ref points,
                width,
                block_size,
            } => {
                validate_path(points, width)?;
                if !(2..=128).contains(&block_size) {
                    return Err(Error::InvalidMosaicSize);
                }
                Ok(self)
            }
            Self::Eraser { ref points, width } => {
                validate_path(points, width)?;
                Ok(self)
            }
            Self::Text { .. } => Ok(self),
        }
    }

    fn transparent(&self) -> bool {
        match self {
            Self::Rectangle { stroke, .. }
            | Self::Arrow { stroke, .. }
            | Self::Pen { stroke, .. }
            | Self::Highlighter { stroke, .. } => stroke.color.alpha == 0,
            Self::Text { color, stamp, .. } => {
                color.alpha == 0 || stamp.coverage.iter().all(|&a| a == 0)
            }
            _ => false,
        }
    }
}

fn validate_path(points: &[Point], width: u16) -> Result<(), Error> {
    Stroke::new(Color::rgb(0, 0, 0), width)?;
    if points.is_empty() || points.len() > MAX_PATH_POINTS {
        return Err(Error::InvalidPath);
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct State {
    crop: Rect,
    annotations: Vec<Annotation>,
}

/// An in-memory edit session. A crop is a viewport over the immutable source;
/// changing it never re-bases coordinates or discards hidden annotations.
///
/// Up to 64 edits are undoable. The oldest state is retired when that bound is
/// exceeded. A real edit after undo clears redo; rejected/no-op edits retain it.
pub struct Editor {
    source: RgbaImage,
    states: Vec<State>,
    index: usize,
}

impl Editor {
    pub fn new(source: RgbaImage) -> Self {
        let initial = State {
            crop: source.bounds(),
            annotations: Vec::new(),
        };
        Self {
            source,
            states: vec![initial],
            index: 0,
        }
    }

    fn state(&self) -> &State {
        &self.states[self.index]
    }
    pub fn source(&self) -> &RgbaImage {
        &self.source
    }
    pub fn crop(&self) -> Rect {
        self.state().crop
    }
    pub fn annotations(&self) -> &[Annotation] {
        &self.state().annotations
    }
    pub fn can_undo(&self) -> bool {
        self.index > 0
    }
    pub fn can_redo(&self) -> bool {
        self.index + 1 < self.states.len()
    }

    /// Normalize a reverse drag, clamp to source bounds and commit it.
    /// One-pixel crops are valid. Empty/outside selections leave history intact.
    pub fn set_crop(&mut self, rect: Rect) -> Result<bool, Error> {
        let crop = rect
            .normalized()
            .intersect(self.source.bounds())
            .ok_or(Error::EmptySelection)?;
        let mut next = self.state().clone();
        next.crop = crop;
        Ok(self.commit(next))
    }

    pub fn reset_crop(&mut self) -> bool {
        let mut next = self.state().clone();
        next.crop = self.source.bounds();
        self.commit(next)
    }

    /// Commit a validated annotation, preserving source-space geometry even
    /// outside the current crop. Fully transparent annotations are no-ops.
    pub fn add(&mut self, annotation: Annotation) -> Result<bool, Error> {
        let annotation = annotation.normalized()?;
        if annotation.transparent()
            || (matches!(&annotation, Annotation::Eraser { .. }) && self.annotations().is_empty())
        {
            return Ok(false);
        }
        if self.annotations().len() >= MAX_ANNOTATIONS {
            return Err(Error::AnnotationLimit);
        }
        let mut next = self.state().clone();
        next.annotations.push(annotation);
        Ok(self.commit(next))
    }

    pub fn add_rectangle(&mut self, rect: Rect, stroke: Stroke) -> Result<bool, Error> {
        self.add(Annotation::Rectangle { rect, stroke })
    }

    pub fn add_arrow(&mut self, from: Point, to: Point, stroke: Stroke) -> Result<bool, Error> {
        self.add(Annotation::Arrow { from, to, stroke })
    }

    pub fn add_pen(&mut self, points: &[Point], stroke: Stroke) -> Result<bool, Error> {
        self.add(Annotation::Pen {
            points: points.into(),
            stroke,
        })
    }
    pub fn add_highlighter(&mut self, points: &[Point], stroke: Stroke) -> Result<bool, Error> {
        self.add(Annotation::Highlighter {
            points: points.into(),
            stroke,
        })
    }
    pub fn add_mosaic(
        &mut self,
        points: &[Point],
        width: u16,
        block_size: u16,
    ) -> Result<bool, Error> {
        self.add(Annotation::Mosaic {
            points: points.into(),
            width,
            block_size,
        })
    }
    pub fn add_text(
        &mut self,
        origin: Point,
        stamp: TextStamp,
        color: Color,
    ) -> Result<bool, Error> {
        self.add(Annotation::Text {
            origin,
            stamp: Arc::new(stamp),
            color,
        })
    }
    pub fn erase(&mut self, points: &[Point], width: u16) -> Result<bool, Error> {
        self.add(Annotation::Eraser {
            points: points.into(),
            width,
        })
    }

    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        self.index -= 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        self.index += 1;
        true
    }

    /// Render the current crop, with annotations in insertion order.
    pub fn render(&self) -> Result<RgbaImage, Error> {
        self.render_pending(None)
    }

    /// Render an uncommitted drag without changing history or the source.
    pub fn render_preview(&self, pending: Annotation) -> Result<RgbaImage, Error> {
        let pending = pending.normalized()?;
        self.render_pending(Some(&pending))
    }

    fn render_pending(&self, pending: Option<&Annotation>) -> Result<RgbaImage, Error> {
        // Mosaic cells sample the composed image, including pixels outside the
        // viewport. Render before cropping so a crop never changes their grid
        // or average, even with multiple differently sized mosaic operations.
        let mosaic = self
            .annotations()
            .iter()
            .chain(pending)
            .any(|a| matches!(a, Annotation::Mosaic { .. }));
        let viewport = if mosaic {
            self.source.bounds()
        } else {
            self.crop()
        };
        let mut output = self.source.cropped(viewport)?;
        for annotation in self.annotations().iter().chain(pending) {
            raster::draw(&mut output, &self.source, viewport, annotation)?;
        }
        if viewport == self.crop() {
            Ok(output)
        } else {
            output.cropped(self.crop())
        }
    }

    /// Export the current view to a new absolute local path. Existing files,
    /// including the original input file and aliases, are never replaced.
    /// Save failure leaves the editor and its undo/redo history unchanged.
    pub fn save_png_new(&self, path: &Path) -> Result<(), Error> {
        save_png_new(&self.render()?, path)
    }

    fn commit(&mut self, next: State) -> bool {
        if &next == self.state() {
            return false;
        }
        self.states.truncate(self.index + 1);
        self.states.push(next);
        if self.states.len() > MAX_UNDO_STEPS + 1 {
            self.states.remove(0);
        }
        self.index = self.states.len() - 1;
        true
    }
}
