use harbor_capture_editor::{
    Annotation, Color, Editor, Point, Rect, RgbaImage, Stroke, TextStamp, MAX_PATH_POINTS,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Tool {
    Crop,
    Rectangle,
    Arrow,
    Pen,
    Highlighter,
    Mosaic,
    Text,
    Eraser,
}

pub(crate) const COLORS: &[(&str, Color)] = &[
    ("红色", Color::rgb(239, 68, 68)),
    ("橙色", Color::rgb(234, 116, 0)),
    ("蓝色", Color::rgb(30, 104, 230)),
    ("绿色", Color::rgb(16, 150, 75)),
    ("黑色", Color::rgb(0, 0, 0)),
    ("白色", Color::rgb(255, 255, 255)),
    ("黄色", Color::rgb(255, 220, 0)),
];
pub(crate) const WIDTHS: &[u16] = &[2, 3, 5, 8, 12];
pub(crate) const FONT_SIZES: &[u16] = &[16, 24, 32, 48, 72];

#[derive(Clone, Debug)]
pub(crate) struct Gesture {
    pub anchor: Point,
    pub pointer: Point,
    pub tool: Tool,
    stroke: Stroke,
    points: Vec<Point>,
}

impl Gesture {
    pub fn rect(&self) -> Rect {
        Rect::from_points(self.anchor, self.pointer)
    }
    fn annotation(&self) -> Option<Annotation> {
        match self.tool {
            Tool::Rectangle if self.rect().width() > 0 && self.rect().height() > 0 => {
                Some(Annotation::Rectangle {
                    rect: self.rect(),
                    stroke: self.stroke,
                })
            }
            Tool::Arrow if self.anchor != self.pointer => Some(Annotation::Arrow {
                from: self.anchor,
                to: self.pointer,
                stroke: self.stroke,
            }),
            Tool::Pen => Some(Annotation::Pen {
                points: self.points.clone().into(),
                stroke: self.stroke,
            }),
            Tool::Highlighter => Some(Annotation::Highlighter {
                points: self.points.clone().into(),
                stroke: self.stroke,
            }),
            Tool::Mosaic => Some(Annotation::Mosaic {
                points: self.points.clone().into(),
                width: self.stroke.width,
                block_size: 12,
            }),
            Tool::Eraser => Some(Annotation::Eraser {
                points: self.points.clone().into(),
                width: self.stroke.width,
            }),
            _ => None,
        }
    }
}

pub(crate) struct Session {
    pub editor: Option<Editor>,
    pub tool: Tool,
    pub color: usize,
    pub width: usize,
    pub gesture: Option<Gesture>,
    pub status: String,
    pub text_origin: Option<Point>,
    pub font_size: usize,
}

impl Session {
    pub fn new() -> Self {
        Self {
            editor: None,
            tool: Tool::Crop,
            color: 0,
            width: 1,
            gesture: None,
            status: "尚未捕获。选择显示器后点击“捕获当前屏幕”；图像只保留在内存中。".to_owned(),
            text_origin: None,
            font_size: 1,
        }
    }

    pub fn accept_capture(&mut self, image: RgbaImage) {
        let (w, h) = image.dimensions();
        self.editor = Some(Editor::new(image));
        self.gesture = None;
        self.text_origin = None;
        self.status = format!("已捕获 {w} × {h} 像素。拖动预览进行编辑；再次捕获会替换当前编辑。另存前不写入图像文件。");
    }

    pub fn accept_region_capture(&mut self, image: RgbaImage, physical: crate::ScreenRect) {
        let (w, h) = image.dimensions();
        self.editor = Some(Editor::new(image));
        self.gesture = None;
        self.text_origin = None;
        self.status = format!(
            "已捕获区域 {w} × {h} 像素（物理起点 {}, {}）。拖动预览进行编辑；另存前不写入图像文件。",
            physical.left, physical.top
        );
    }

    pub fn choose_tool(&mut self, tool: Tool) {
        self.cancel();
        self.tool = tool;
        self.status = match tool {
            Tool::Text => {
                "点击图像放置文字，在文字框输入；点击“应用文字”或 Ctrl+Enter 提交，Esc 取消放置。"
            }
            Tool::Highlighter => "拖动荧光笔；同一笔内只混合一次，不同笔可叠加。",
            Tool::Mosaic => "拖动涂抹马赛克；像素块为 12 px，笔触大小由线宽设置。",
            Tool::Eraser => "拖动橡皮恢复原图；整笔可撤销。",
            _ => "拖动图像进行编辑；松开鼠标提交一笔，Esc 取消当前手势。",
        }
        .to_owned();
    }

    fn clamp(&self, p: Point) -> Option<Point> {
        let crop = self.editor.as_ref()?.crop();
        let inset = i32::from(!matches!(self.tool, Tool::Crop | Tool::Rectangle));
        Some(Point::new(
            p.x.clamp(crop.left, crop.right - inset),
            p.y.clamp(crop.top, crop.bottom - inset),
        ))
    }

    pub fn begin(&mut self, p: Point) -> bool {
        let Some(p) = self.clamp(p) else {
            return false;
        };
        if self.tool == Tool::Text {
            self.text_origin = Some(p);
            self.status = "文字位置已选定；输入文字后点击“应用文字”或 Ctrl+Enter。".to_owned();
            return true;
        }
        let width = WIDTHS[self.width]
            * match self.tool {
                Tool::Highlighter | Tool::Mosaic | Tool::Eraser => 5,
                _ => 1,
            };
        self.gesture = Some(Gesture {
            anchor: p,
            pointer: p,
            tool: self.tool,
            stroke: Stroke::new(COLORS[self.color].1, width).expect("fixed palette"),
            points: vec![p],
        });
        true
    }

    pub fn motion(&mut self, p: Point) -> bool {
        let Some(p) = self.clamp(p) else {
            return false;
        };
        let Some(g) = self.gesture.as_mut() else {
            return false;
        };
        if g.pointer == p {
            return false;
        }
        if matches!(
            g.tool,
            Tool::Pen | Tool::Highlighter | Tool::Mosaic | Tool::Eraser
        ) {
            if g.points.len() >= MAX_PATH_POINTS {
                // Reject the entire gesture rather than truncating its visible
                // path or silently joining the tail over an unseen region.
                self.gesture = None;
                self.status = "当前笔迹超过 8192 点，已取消；请分笔绘制。".to_owned();
                return true;
            }
            g.points.push(p);
        }
        g.pointer = p;
        true
    }

    pub fn finish(&mut self, p: Point) -> Result<bool, String> {
        self.motion(p);
        let Some(g) = self.gesture.take() else {
            return Ok(false);
        };
        let Some(editor) = self.editor.as_mut() else {
            return Ok(false);
        };
        let result = match g.tool {
            Tool::Crop if g.rect().width() > 0 && g.rect().height() > 0 => {
                editor.set_crop(g.rect())
            }
            Tool::Crop => return Ok(false),
            _ => match g.annotation() {
                Some(a) => editor.add(a),
                None => return Ok(false),
            },
        }
        .map_err(|e| e.to_string());
        match &result {
            Ok(true) => {
                let crop = editor.crop();
                self.status = format!(
                    "当前输出 {} × {} 像素，{} 项标注。可撤销、重做或另存 PNG。",
                    crop.width(),
                    crop.height(),
                    editor.annotations().len()
                );
            }
            Err(error) => self.status = error.clone(),
            _ => {}
        }
        result
    }

    pub fn cancel(&mut self) -> bool {
        let changed = self.gesture.take().is_some() | self.text_origin.take().is_some();
        if changed {
            self.status = "已取消当前手势，保留已完成的编辑。".to_owned();
        }
        changed
    }

    pub fn apply_text(&mut self, stamp: std::sync::Arc<TextStamp>) -> Result<bool, String> {
        let origin = self.text_origin.ok_or("请先点击图像放置文字。")?;
        let editor = self.editor.as_mut().ok_or("请先捕获图像。")?;
        let changed = editor
            .add(Annotation::Text {
                origin,
                stamp,
                color: COLORS[self.color].1,
            })
            .map_err(|e| e.to_string())?;
        if changed {
            self.text_origin = None;
            self.status = "文字已应用；可继续点击图像添加文字，或撤销本次文字。".to_owned();
        }
        Ok(changed)
    }

    pub fn undo(&mut self) -> bool {
        self.cancel();
        let changed = self.editor.as_mut().is_some_and(Editor::undo);
        if changed {
            self.status = "已撤销。".to_owned();
        }
        changed
    }

    pub fn redo(&mut self) -> bool {
        self.cancel();
        let changed = self.editor.as_mut().is_some_and(Editor::redo);
        if changed {
            self.status = "已重做。".to_owned();
        }
        changed
    }

    pub fn reset_crop(&mut self) -> bool {
        self.cancel();
        let changed = self.editor.as_mut().is_some_and(Editor::reset_crop);
        if changed {
            self.status = "已恢复完整画面，已有标注保留；此操作可撤销。".to_owned();
        }
        changed
    }

    pub fn render(&self) -> Result<Option<RgbaImage>, String> {
        let Some(editor) = self.editor.as_ref() else {
            return Ok(None);
        };
        match self.gesture.as_ref().and_then(Gesture::annotation) {
            Some(a) => editor.render_preview(a),
            None => editor.render(),
        }
        .map(Some)
        .map_err(|e| e.to_string())
    }
}
