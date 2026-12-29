use super::*;

mod ribbon;

const WIDTH: f32 = 440.0;
const HEIGHT: f32 = 66.0;
const RADIUS: f32 = HEIGHT * 0.5;
const MINT: u32 = 0x68F3B0;
const PULSE_SECONDS: f32 = 0.85;
pub const SURFACE_WIDTH: f32 = WIDTH + 2.0 * PAD_X;
pub const SURFACE_HEIGHT: f32 = HEIGHT + PAD_TOP + PAD_BOTTOM;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Card {
    pub version: String,
    pub phase: Phase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Offer,
    Downloading { bytes: u64, total: u64 },
    Verifying,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Button {
    Later,
    Download,
    Cancel,
    Restart,
    Retry,
}

impl Phase {
    fn buttons(self) -> [Option<Button>; 2] {
        let primary = match self {
            Self::Offer => Button::Download,
            Self::Downloading { .. } | Self::Verifying => return [None, Some(Button::Cancel)],
            Self::Ready => Button::Restart,
            Self::Failed => Button::Retry,
        };
        [Some(Button::Later), Some(primary)]
    }

    pub fn animating(self, seconds: f32, reduced: bool) -> bool {
        !reduced && match self {
            Self::Downloading { .. } | Self::Verifying => true,
            Self::Ready => seconds < PULSE_SECONDS,
            _ => false,
        }
    }

    pub fn hit(self, horizontal: f32, vertical: f32) -> Option<Button> {
        self.buttons().into_iter().flatten()
            .find(|button| inside(button.bounds(), horizontal, vertical))
    }
}

impl Button {
    fn bounds(self) -> DipRect {
        let right = PAD_X + WIDTH - 15.0;
        let start = if self == Self::Later { right - 182.0 } else { right - 87.0 };
        DipRect::new(start, PAD_TOP + 15.0, 87.0, 36.0)
    }

    fn label(self, language: Language) -> &'static str {
        match self {
            Self::Download => tr(language, "立即更新", "立即更新", "Update now"),
            Self::Later => tr(language, "稍后再说", "稍後再說", "Later"),
            Self::Cancel => tr(language, "取消", "取消", "Cancel"),
            Self::Restart => tr(language, "重启更新", "重啟更新", "Restart"),
            Self::Retry => tr(language, "重试", "重試", "Retry"),
        }
    }
}

fn inside(bounds: DipRect, horizontal: f32, vertical: f32) -> bool {
    let radius = bounds.h * 0.5;
    let center = horizontal.clamp(bounds.x + radius, bounds.x + bounds.w - radius);
    (horizontal - center).powi(2) + (vertical - bounds.y - radius).powi(2) <= radius * radius
}

pub fn contains(horizontal: f32, vertical: f32) -> bool {
    inside(DipRect::new(PAD_X, PAD_TOP, WIDTH, HEIGHT), horizontal, vertical)
}

pub struct Frame<'card> {
    pub card: &'card Card,
    pub language: Language,
    pub seconds: f32,
    pub reduced: bool,
    pub hover: Option<Button>,
    pub pressed: Option<Button>,
}

fn amount(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KiB", bytes / 1024)
    } else {
        format!("{:.1} MiB", bytes as f64 / 1048576.0)
    }
}

impl Frame<'_> {
    fn text(&self) -> (String, String) {
        let language = self.language;
        let version = format!("v{}", self.card.version);
        let title = match self.card.phase {
            Phase::Offer => tr(language, "HarborDock 有新版本", "HarborDock 有新版本", "HarborDock update"),
            Phase::Downloading { bytes, total } => {
                let title = tr(language, "正在下载更新", "正在下載更新", "Downloading update");
                if total == 0 {
                    return (title.into(), format!("{version}   ·   {}", amount(bytes)));
                }
                let percent = (bytes.saturating_mul(100) / total).min(99);
                return (format!("{title}   {percent}%"), format!("{}  /  {}", amount(bytes), amount(total)));
            }
            Phase::Verifying => tr(language, "正在校验更新包", "正在驗證更新套件", "Verifying update"),
            Phase::Ready => tr(language, "更新已就绪", "更新已就緒", "Ready to restart"),
            Phase::Failed => tr(language, "更新未就绪，请重试", "更新未就緒，請重試", "Update failed"),
        };
        (title.into(), version)
    }
}

fn capsule(bounds: DipRect) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: bounds.to_d2d(),
        radiusX: bounds.h * 0.5,
        radiusY: bounds.h * 0.5,
    }
}

struct Plate {
    card: Card,
    scale: f32,
    language: Language,
    hover: Option<Button>,
    pressed: Option<Button>,
}

pub struct Canvas {
    surface: IslandCanvas,
    plate: Option<Plate>,
    ribbon: ribbon::Ribbon,
}

impl Canvas {
    pub fn new() -> Result<Self> {
        Ok(Self {
            surface: unsafe { IslandCanvas::new()? },
            plate: None,
            ribbon: ribbon::Ribbon::default(),
        })
    }

    pub unsafe fn present(&mut self, hwnd: HWND, origin: POINT, scale: f32, frame: &Frame<'_>) -> bool {
        let redraw = self.plate.as_ref().is_none_or(|plate| {
            plate.card != *frame.card || plate.scale != scale || plate.language != frame.language
                || plate.hover != frame.hover || plate.pressed != frame.pressed
        });
        if redraw {
            let layer = Layer { width: WIDTH, height: HEIGHT, radius: RADIUS, expand: 0.0, notch: false };
            if !self.surface.draw_layer(scale, layer, |canvas| canvas.update_card(frame)) {
                self.plate = None;
                return false;
            }
            self.plate = Some(Plate {
                card: frame.card.clone(), scale, language: frame.language,
                hover: frame.hover, pressed: frame.pressed,
            });
        }
        if matches!(frame.card.phase, Phase::Downloading { .. } | Phase::Verifying | Phase::Ready) {
            let width = self.surface.surf_w as usize;
            let count = width * self.surface.surf_h as usize;
            let pixels = std::slice::from_raw_parts_mut(self.surface.bits.cast::<[u8; 4]>(), count);
            self.ribbon.paint(pixels, width, scale, frame, redraw);
        }
        self.surface.upload_layer(hwnd, origin, 0.0)
    }
}

impl IslandCanvas {
    unsafe fn update_card(&self, frame: &Frame<'_>) {
        let pill = capsule(DipRect::new(PAD_X, PAD_TOP, WIDTH, HEIGHT));
        self.brush.SetColor(&rgba(0x101416, 1.0));
        self.rt.FillRoundedRectangle(&pill, &self.brush);
        if matches!(frame.card.phase, Phase::Offer | Phase::Failed) {
            self.brush.SetColor(&rgba(0xFFFFFF, 0.20));
            self.rt.DrawRoundedRectangle(&pill, &self.brush, 1.0, None);
        }
        let center = Vector2 { X: PAD_X + RADIUS, Y: PAD_TOP + RADIUS };
        let tint = if frame.card.phase == Phase::Failed { 0xFFB987 } else { MINT };
        self.brush.SetColor(&rgba(tint, 0.14));
        self.rt.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: 18.0, radiusY: 18.0 }, &self.brush);
        self.brush.SetColor(&rgba(tint, 1.0));
        let line = |from: (f32, f32), to: (f32, f32)| {
            self.rt.DrawLine(
                Vector2 { X: center.X + from.0, Y: center.Y + from.1 },
                Vector2 { X: center.X + to.0, Y: center.Y + to.1 },
                &self.brush, 2.1, &self.round_stroke,
            );
        };
        match frame.card.phase {
            Phase::Ready => {
                line((-7.0, 0.0), (-2.0, 5.0));
                line((-2.0, 5.0), (7.0, -5.0));
            }
            Phase::Verifying => {
                self.rt.DrawEllipse(&D2D1_ELLIPSE { point: center, radiusX: 8.0, radiusY: 8.0 }, &self.brush, 1.8, None);
                line((0.0, -4.5), (0.0, 0.0));
                line((0.0, 0.0), (3.0, 2.0));
            }
            Phase::Failed => {
                line((0.0, -7.0), (0.0, 1.0));
                line((0.0, 6.0), (0.0, 6.5));
            }
            _ => {
                line((0.0, -8.0), (0.0, 3.0));
                line((-5.0, -1.5), (0.0, 3.5));
                line((0.0, 3.5), (5.0, -1.5));
                line((-6.5, 8.0), (6.5, 8.0));
            }
        }
        let (title, subtitle) = frame.text();
        let buttons = frame.card.phase.buttons();
        let width = if buttons[0].is_some() { 174.0 } else { 266.0 };
        let text_left = PAD_X + 63.0;
        self.draw_text(&title, &self.fmt_time_compact, DipRect::new(text_left, PAD_TOP + 12.0, width, 22.0), 0xF7FAFC, 1.0);
        self.draw_text(&subtitle, &self.fmt_date_exp, DipRect::new(text_left, PAD_TOP + 34.0, width, 19.0), 0xABB9BF, 1.0);
        for button in buttons.into_iter().flatten() {
            let bounds = button.bounds();
            let primary = !matches!(button, Button::Later | Button::Cancel);
            let color = if primary { tint } else { 0x2A3034 };
            let hover = frame.hover == Some(button);
            let pressed = hover && frame.pressed == Some(button);
            let fill = if hover && !pressed { lighten_rgb(color, 0.18) } else { color };
            self.brush.SetColor(&rgba(fill, if pressed { 0.76 } else { 1.0 }));
            self.rt.FillRoundedRectangle(&capsule(bounds), &self.brush);
            self.draw_text(button.label(frame.language), &self.fmt_pill_btn, bounds,
                if primary { 0x0D251A } else { 0xEAF0F3 }, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_stops_after_one_pulse_or_immediately_for_reduced_motion() {
        assert!(Phase::Verifying.animating(10.0, false));
        assert!(Phase::Ready.animating(0.2, false));
        assert!(!Phase::Ready.animating(1.0, false));
        for phase in [Phase::Offer, Phase::Downloading { bytes: 1, total: 2 }, Phase::Verifying, Phase::Ready, Phase::Failed] {
            assert!(!phase.animating(0.2, true));
        }
    }

    #[test]
    fn transfer_never_claims_completion_or_invents_a_total() {
        let text = |total| {
            let card = Card { version: "1.2.3".into(), phase: Phase::Downloading { bytes: 4096, total } };
            Frame { card: &card, language: Language::SimplifiedChinese, seconds: 0.0, reduced: false, hover: None, pressed: None }.text()
        };
        assert!(text(4096).0.ends_with("99%"));
        assert!(!text(0).0.contains('%'));
        assert!(text(0).1.contains("4 KiB"));
        assert!(!contains(1.0, 1.0));
        assert_eq!(Phase::Offer.hit(400.0, 39.0), Some(Button::Download));
        assert_eq!(Phase::Ready.hit(400.0, 39.0), Some(Button::Restart));
    }

    #[test]
    #[ignore = "Requires an empty HARBORDOCK_UPDATE_FRAMES directory; captures native premultiplied BGRA frames"]
    fn render_startup_update_sequence() {
        use std::{fs, path::PathBuf, ptr::null};
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let output = PathBuf::from(std::env::var_os("HARBORDOCK_UPDATE_FRAMES").unwrap());
        assert!(output.is_absolute() && output.read_dir().unwrap().next().is_none());
        let hidden: Vec<u16> = "STATIC\0".encode_utf16().collect();
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                hidden.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, 0, 0, 0, null());
            assert_ne!(hwnd, 0);
            let mut canvas = Canvas::new().unwrap();
            for index in 0..=302 {
                let phase = match index {
                    0 => Phase::Offer,
                    1..=200 => Phase::Downloading { bytes: index * 60000, total: 12000000 },
                    201..=250 => Phase::Verifying,
                    301 => Phase::Failed,
                    302 => Phase::Downloading { bytes: 1048576, total: 0 },
                    _ => Phase::Ready,
                };
                let card = Card { version: "1.0.0-preview.14".into(), phase };
                let elapsed = if phase == Phase::Ready { index - 251 } else { index };
                let frame = Frame {
                    card: &card, language: Language::SimplifiedChinese,
                    seconds: elapsed as f32 * 0.02, reduced: index == 302,
                    hover: None, pressed: None,
                };
                assert!(canvas.present(hwnd, POINT { x: 0, y: 0 }, 2.0, &frame));
                assert_eq!(IsWindowVisible(hwnd), 0);
                let surface = &canvas.surface;
                let pixels = std::slice::from_raw_parts(surface.bits, (surface.surf_w * surface.surf_h * 4) as usize);
                assert!(pixels.chunks_exact(4).any(|pixel| pixel[3] > 248));
                fs::write(output.join(format!("{index:03}.bgra")), pixels).unwrap();
            }
            assert_ne!(DestroyWindow(hwnd), 0);
        }
    }
}
