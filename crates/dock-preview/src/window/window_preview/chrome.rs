use super::{layout::*, Gallery, WinRect};
use harbor_app_preferences::tr;
use windows::{
    core::{w, Result},
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        Gdi::HDC,
    },
};
use windows_numerics::{Matrix3x2, Vector2};

pub(super) struct Theme {
    pub dark: bool,
    accent: u32,
}

impl Theme {
    pub fn load() -> Self {
        let theme_id = harbor_studio::bridge::load_studio_theme_id();
        let meta = harbor_studio::bridge::find_studio_theme(&theme_id);
        let accent = u32::from_str_radix(meta.accent.trim().trim_start_matches('#'), 16)
            .unwrap_or(if meta.dark { 0x38BDF8 } else { 0x0A84FF });
        Self {
            dark: meta.dark,
            accent,
        }
    }
}

pub(super) struct ChromeRenderer {
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    title: IDWriteTextFormat,
    label: IDWriteTextFormat,
}

fn color(rgb: u32, opacity: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 255) as f32 / 255.0,
        g: ((rgb >> 8) & 255) as f32 / 255.0,
        b: (rgb & 255) as f32 / 255.0,
        a: opacity,
    }
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn point(horizontal: f32, vertical: f32) -> Vector2 {
    Vector2 {
        X: horizontal,
        Y: vertical,
    }
}

impl ChromeRenderer {
    pub unsafe fn new() -> Result<Self> {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        })?;
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = target.CreateSolidColorBrush(&color(0xffffff, 1.0), None)?;
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let format = |size, align| -> Result<IDWriteTextFormat> {
            let text = write.CreateTextFormat(
                w!("Microsoft YaHei UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            text.SetTextAlignment(align)?;
            text.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            text.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            if let Ok(sign) = write.CreateEllipsisTrimmingSign(&text) {
                text.SetTrimming(&trim, &sign)?;
            }
            Ok(text)
        };
        Ok(Self {
            target,
            brush,
            title: format(12.0, DWRITE_TEXT_ALIGNMENT_LEADING)?,
            label: format(11.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
        })
    }

    unsafe fn text(&self, label: &str, format: &IDWriteTextFormat, area: D2D_RECT_F, ink: u32) {
        self.brush.SetColor(&color(ink, 1.0));
        self.target.DrawText(
            &label.encode_utf16().collect::<Vec<_>>(),
            format,
            &area,
            &self.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }

    unsafe fn dot(&self, center: f32, radius: f32, tint: u32) {
        self.brush.SetColor(&color(tint, 1.0));
        self.target.FillEllipse(
            &D2D1_ELLIPSE {
                point: point(center, HEADER * 0.5),
                radiusX: radius,
                radiusY: radius,
            },
            &self.brush,
        );
    }

    unsafe fn button(&self, center: f32, macos: bool, action: Action, hot: bool, ink: u32) {
        let close = action == Action::Close;
        if macos || hot {
            let tint = if close {
                0xFF5F57
            } else if macos {
                0xFEBC2E
            } else {
                0x64748B
            };
            self.dot(center, if macos { 6.5 } else { 10.5 }, tint);
        }
        if macos && !hot {
            return;
        }
        self.brush.SetColor(&color(
            if macos {
                0x602610
            } else if hot {
                0xffffff
            } else {
                ink
            },
            0.97,
        ));
        let radius = if macos { 2.8 } else { 4.0 };
        let left = center - radius;
        let right = center + radius;
        let middle = HEADER * 0.5;
        let top = middle - radius;
        let bottom = middle + radius;
        match action {
            Action::Close => {
                self.target.DrawLine(
                    point(left, top),
                    point(right, bottom),
                    &self.brush,
                    1.5,
                    None,
                );
                self.target.DrawLine(
                    point(left, bottom),
                    point(right, top),
                    &self.brush,
                    1.5,
                    None,
                );
            }
            Action::Restore => {
                self.target
                    .DrawRectangle(&rect(left, top, right, bottom), &self.brush, 1.3, None)
            }
            _ => self.target.DrawLine(
                point(left, middle),
                point(right, middle),
                &self.brush,
                1.5,
                None,
            ),
        }
    }

    pub unsafe fn paint(&self, dc: HDC, gallery: &Gallery) -> Result<()> {
        let layout = &gallery.layout;
        let scale = layout.anchor.scale;
        let macos = layout.anchor.macos;
        let language = gallery.source.language;
        let dark = gallery.theme.dark;
        let ink = if dark { 0xF2F5FA } else { 0x162136 };
        let muted = if dark { 0xB2BDCE } else { 0x465872 };
        let base = match (dark, macos) {
            (true, true) => 0x2B2B2F,
            (false, true) => 0xECECF0,
            (true, false) => 0x111826,
            (false, false) => 0xE9EFF7,
        };
        let panel = WinRect {
            right: layout.screen.right - layout.screen.left,
            bottom: layout.screen.bottom - layout.screen.top,
            ..Default::default()
        };
        self.target.BindDC(dc, &panel)?;
        self.target.BeginDraw();
        self.target.Clear(Some(&color(base, 1.0)));
        if gallery.navigation.is_some() {
            self.target.SetTransform(&Matrix3x2::scale(scale, scale));
            let width = panel.right as f32 / scale;
            let title = tr(language, "窗口总览", "視窗總覽", "Window overview");
            self.text(
                &format!("{title}   ·   {}", gallery.source.windows.len()),
                &self.title,
                rect(16.0, 4.0, width - 12.0, HEADER + 4.0),
                ink,
            );
            if gallery.source.windows.is_empty() {
                self.text(
                    tr(
                        language,
                        "暂无可切换的窗口",
                        "暫無可切換的視窗",
                        "No windows to switch to",
                    ),
                    &self.label,
                    rect(
                        8.0,
                        HEADER,
                        width - 8.0,
                        panel.bottom as f32 / scale - FOOTER,
                    ),
                    muted,
                );
            }
        }
        for (index, card) in layout.cards.iter().enumerate() {
            let window = &gallery.source.windows[layout.first + index];
            let selected =
                gallery.navigation.as_ref().and_then(|nav| nav.selected) == Some(window.target);
            let hot = selected
                || matches!(gallery.hover, Some(Hit::Window(target, _)) if target == window.target);
            let width = (card.right - card.left) as f32 / scale;
            let height = (card.bottom - card.top) as f32 / scale;
            self.target.SetTransform(&Matrix3x2 {
                M31: card.left as f32,
                M32: card.top as f32,
                ..Matrix3x2::scale(scale, scale)
            });
            let radius = if macos { 12.0 } else { 9.0 };
            let surface = D2D1_ROUNDED_RECT {
                rect: rect(1.0, 1.0, width - 1.0, height - 1.0),
                radiusX: radius,
                radiusY: radius,
            };
            self.brush
                .SetColor(&color(0xFFFFFF, if dark { 0.065 } else { 0.66 }));
            self.target.FillRoundedRectangle(&surface, &self.brush);
            self.brush.SetColor(&color(
                if hot { gallery.theme.accent } else { muted },
                if hot { 0.86 } else { 0.18 },
            ));
            self.target.DrawRoundedRectangle(
                &surface,
                &self.brush,
                if selected {
                    2.5
                } else if hot {
                    1.6
                } else {
                    0.8
                },
                None,
            );
            let (minimize, close) = buttons(width, macos);
            let min_action = if window.minimized {
                Action::Restore
            } else {
                Action::Minimize
            };
            let button_hot = |action| gallery.hover == Some(Hit::Window(window.target, action));
            self.button(minimize, macos, min_action, button_hot(min_action), muted);
            self.button(
                close,
                macos,
                Action::Close,
                button_hot(Action::Close),
                muted,
            );
            let title = if macos {
                rect(55.0, 0.0, width - 10.0, HEADER)
            } else {
                self.dot(
                    14.0,
                    3.4,
                    if window.minimized {
                        0xEAA128
                    } else {
                        gallery.theme.accent
                    },
                );
                rect(23.0, 0.0, width - 57.0, HEADER)
            };
            self.text(&window.title, &self.title, title, ink);
            let well = D2D1_ROUNDED_RECT {
                rect: rect(PAD, HEADER, width - PAD, height - PAD),
                radiusX: 7.0,
                radiusY: 7.0,
            };
            self.brush
                .SetColor(&color(if dark { 0x090D15 } else { 0xE4EAF2 }, 0.94));
            self.target.FillRoundedRectangle(&well, &self.brush);
            let live = gallery.thumbnails.get(index).is_some_and(Option::is_some);
            if window.minimized || !live {
                let message = if window.minimized {
                    tr(
                        language,
                        "已最小化 · 点击恢复",
                        "已最小化 · 點擊還原",
                        "Minimized · Restore",
                    )
                } else {
                    tr(
                        language,
                        "点击切换到窗口",
                        "點擊切換至視窗",
                        "Switch to window",
                    )
                };
                let top = if live { height - PAD - 21.0 } else { HEADER };
                self.text(
                    message,
                    &self.label,
                    rect(PAD, top, width - PAD, height - PAD),
                    muted,
                );
            }
        }
        if layout.pages > 1 || gallery.navigation.is_some() {
            self.target.SetTransform(&Matrix3x2::scale(scale, scale));
            let width = panel.right as f32 / scale;
            let bottom = panel.bottom as f32 / scale;
            let top = bottom - FOOTER;
            let hint = tr(language, "滚轮翻页", "滾輪翻頁", "Scroll");
            let pages = format!("{} / {}", layout.page + 1, layout.pages);
            let caption = if gallery.navigation.is_some() {
                let guide = tr(
                    language,
                    "方向键选择 · Enter 切换 · Esc 返回",
                    "方向鍵選擇 · Enter 切換 · Esc 返回",
                    "Arrows to select · Enter to switch · Esc to return",
                );
                if width < 360.0 {
                    format!("{pages}  ·  ↔  Enter  Esc")
                } else if layout.pages > 1 {
                    format!("{pages}  ·  {guide}")
                } else {
                    guide.to_string()
                }
            } else if width >= 180.0 {
                format!("{pages}  ·  {hint}")
            } else {
                pages
            };
            self.text(
                &caption,
                &self.label,
                rect(32.0, top, width - 32.0, bottom),
                muted,
            );
            if layout.page > 0 {
                self.text("◀", &self.label, rect(0.0, top, 32.0, bottom), ink);
            }
            if layout.page + 1 < layout.pages {
                self.text(
                    "▶",
                    &self.label,
                    rect(width - 32.0, top, width, bottom),
                    ink,
                );
            }
        }
        self.target.EndDraw(None, None)
    }
}
