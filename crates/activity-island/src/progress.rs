use crate::activities::Activity;
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows_numerics::Vector2;

#[derive(Clone, Copy, Debug)]
pub struct Gauge {
    ratio: f32,
    start: u32,
    end: u32,
}

fn blend(from: u32, to: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let first = ((from >> shift) & 255) as f32;
        let last = ((to >> shift) & 255) as f32;
        ((first + (last - first) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn color(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 255) as f32 / 255.0,
        g: ((rgb >> 8) & 255) as f32 / 255.0,
        b: (rgb & 255) as f32 / 255.0,
        a: alpha.clamp(0.0, 1.0),
    }
}

impl Gauge {
    pub fn activity(item: Activity, ratio: f32, accent: u32, dark: bool) -> Self {
        let tint = match (item, dark) {
            (Activity::Download(_), true) => 0x52E9FF,
            (Activity::Download(_), false) => 0x0369A1,
            (Activity::Focus, true) => 0xFBBF24,
            (Activity::Focus, false) => 0xAC4306,
            (Activity::Media, true) => 0x59F4BC,
            (Activity::Media, false) => 0x047857,
        };
        let start = blend(
            accent,
            if dark { 0xE0F2FE } else { 0x0F253B },
            if dark { 0.38 } else { 0.56 },
        );
        Self::tinted(ratio, start, tint)
    }

    pub(crate) fn tinted(ratio: f32, start: u32, tint: u32) -> Self {
        let ratio = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            ratio,
            start,
            end: blend(start, tint, 0.42 + ratio * 0.58),
        }
    }

    pub fn tip(self) -> u32 {
        self.end
    }

    pub(crate) unsafe fn gradient(
        self,
        target: &ID2D1DCRenderTarget,
        left: f32,
        right: f32,
    ) -> Option<ID2D1LinearGradientBrush> {
        let stops = target
            .CreateGradientStopCollection(
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: color(self.start, 1.0),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: color(self.end, 1.0),
                    },
                ],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
            .ok()?;
        target
            .CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: left, Y: 0.0 },
                    endPoint: Vector2 { X: right, Y: 0.0 },
                },
                None,
                &stops,
            )
            .ok()
    }

    fn filled(self, bounds: D2D_RECT_F) -> D2D_RECT_F {
        D2D_RECT_F {
            right: bounds.left + (bounds.right - bounds.left) * self.ratio,
            ..bounds
        }
    }

    pub fn paint(
        self,
        target: &ID2D1DCRenderTarget,
        brush: &ID2D1SolidColorBrush,
        card: Option<&D2D1_ROUNDED_RECT>,
        track: D2D_RECT_F,
        alpha: f32,
    ) {
        let radius = (track.bottom - track.top) * 0.5;
        let rail = D2D1_ROUNDED_RECT {
            rect: track,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            brush.SetColor(&color(self.start, alpha * 0.22));
            target.FillRoundedRectangle(&rail, brush);
            if self.ratio <= 0.0 {
                return;
            }
            let fill = self.filled(track);
            let radius = radius.min((fill.right - fill.left) * 0.5);
            let bar = D2D1_ROUNDED_RECT {
                rect: fill,
                radiusX: radius,
                radiusY: radius,
            };
            if let Some(gradient) = self.gradient(target, track.left, fill.right) {
                if let Some(card) = card {
                    gradient.SetOpacity(alpha * 0.12);
                    target
                        .PushAxisAlignedClip(&self.filled(card.rect), D2D1_ANTIALIAS_MODE_ALIASED);
                    target.FillRoundedRectangle(card, &gradient);
                    target.PopAxisAlignedClip();
                }
                gradient.SetOpacity(alpha);
                target.FillRoundedRectangle(&bar, &gradient);
            } else {
                brush.SetColor(&color(self.end, alpha));
                target.FillRoundedRectangle(&bar, brush);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_and_track_clip_at_the_same_fraction_including_zero() {
        for (input, ratio) in [
            (f32::NAN, 0.0),
            (-1.0, 0.0),
            (0.0, 0.0),
            (0.25, 0.25),
            (1.4, 1.0),
        ] {
            let gauge = Gauge::activity(Activity::Focus, input, 0x38BDF8, true);
            for (left, width) in [(8.0, 80.0), (10.0, 160.0)] {
                let bounds = D2D_RECT_F {
                    left,
                    right: left + width,
                    ..Default::default()
                };
                assert_eq!(gauge.filled(bounds).right, left + ratio * width);
            }
        }
    }

    #[test]
    fn chroma_tracks_progress_activity_and_surface() {
        for dark in [false, true] {
            let gauge = |item, value| Gauge::activity(item, value, 0x0A84FF, dark);
            let download = gauge(Activity::Download(1), 0.25);
            assert_ne!(download.tip(), gauge(Activity::Download(1), 0.9).tip());
            assert_ne!(download.tip(), gauge(Activity::Media, 0.25).tip());
            assert_ne!(download.tip(), gauge(Activity::Focus, 0.25).tip());
            for item in [Activity::Focus, Activity::Media, Activity::Download(2)] {
                let ink = color(gauge(item, 1.0).tip(), 1.0);
                let brightness = ink.r * 0.2126 + ink.g * 0.7152 + ink.b * 0.0722;
                assert_eq!(brightness > 0.5, dark);
            }
        }
    }
}
