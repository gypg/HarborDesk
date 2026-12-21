use crate::controls::{BLOCKS, PULSE, WAVES};
use harbor_audio_spectrum_core::VISUAL_BINS;
use std::mem::{size_of, zeroed};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::SystemParametersInfoW,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Style {
    #[default]
    Pulse,
    Blocks,
    Waves,
}

impl Style {
    pub(super) fn from_button(button: i32) -> Option<Self> {
        match button {
            PULSE => Some(Self::Pulse),
            BLOCKS => Some(Self::Blocks),
            WAVES => Some(Self::Waves),
            _ => None,
        }
    }

    pub(super) fn button(self) -> i32 {
        match self {
            Self::Pulse => PULSE,
            Self::Blocks => BLOCKS,
            Self::Waves => WAVES,
        }
    }
}

pub(super) const BASE: u32 = 0x201a18;
const PULSE_COLORS: [u32; 7] = [
    0x9054ff, 0xef6ed3, 0xfb8d63, 0xf3df49, 0x8dec63, 0x5fe5ff, 0x687bff,
];
const WAVE_COLORS: [u32; 5] = [0x72dc57, 0xebdfa0, 0xffac54, 0xff78a0, 0xab61ff];
const BLOCKS_COLOR: u32 = 0xcde789;
const SPI_GETHIGHCONTRAST: u32 = 0x0042;
const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;

#[repr(C)]
struct HighContrastW {
    cb_size: u32,
    dw_flags: u32,
    lpsz_default_scheme: *mut u16,
}

fn high_contrast_enabled() -> bool {
    let mut hc: HighContrastW = unsafe { zeroed() };
    hc.cb_size = size_of::<HighContrastW>() as u32;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cb_size,
            (&mut hc as *mut HighContrastW).cast(),
            0,
        )
    };
    ok != 0 && (hc.dw_flags & HCF_HIGHCONTRASTON) != 0
}

fn px(dip: i32, dpi: u32) -> i32 {
    ((i64::from(dip) * i64::from(dpi.max(96)) + 48) / 96) as i32
}

fn blend(start: u32, end: u32, ratio: f32) -> u32 {
    let ratio = ratio.clamp(0.0, 1.0);
    let mut color = 0;
    for shift in [0, 8, 16] {
        let from = ((start >> shift) & 255) as f32;
        let to = ((end >> shift) & 255) as f32;
        color |= ((from + (to - from) * ratio).round() as u32) << shift;
    }
    color
}

fn gradient(palette: &[u32], index: usize) -> u32 {
    let offset = (palette.len() - 1) as f32 * index as f32 / (VISUAL_BINS - 1) as f32;
    let left = (offset as usize).min(palette.len() - 2);
    blend(palette[left], palette[left + 1], offset - left as f32)
}

unsafe fn fill(dc: HDC, left: i32, top: i32, right: i32, bottom: i32, color: u32) {
    if bottom > top && right > left {
        SetDCBrushColor(dc, color);
        FillRect(
            dc,
            &RECT {
                left,
                top,
                right,
                bottom,
            },
            GetStockObject(DC_BRUSH),
        );
    }
}

unsafe fn render_scene(
    dc: HDC,
    width: i32,
    height: i32,
    dpi: u32,
    style: Style,
    levels: &[f32; VISUAL_BINS],
) {
    let saved = SaveDC(dc);
    if saved == 0 {
        return;
    }
    let hc = high_contrast_enabled();
    let background = if hc { GetSysColor(COLOR_WINDOW) } else { BASE };
    let hc_highlight = if hc { GetSysColor(COLOR_HIGHLIGHT) } else { 0 };
    let hc_baseline = if hc { GetSysColor(COLOR_WINDOWTEXT) } else { 0 };

    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(NULL_PEN));
    fill(dc, 0, 0, width, height, background);

    let inset = (width / 35).max(px(6, dpi));
    let usable = (width - 2 * inset).max(VISUAL_BINS as i32);
    let pitch = usable as f32 / VISUAL_BINS as f32;
    let baseline = (height * 7 / 10).clamp(4, (height - 2).max(4));
    let middle = height / 2;
    let hairline = px(1, dpi).max(1);
    let stub = px(2, dpi).max(2);
    let top_pad = px(6, dpi).max(4);
    let refl_gap = px(2, dpi).max(1);

    for (index, &raw_level) in levels.iter().enumerate() {
        let level = if raw_level.is_finite() {
            raw_level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let center = inset + ((index as f32 + 0.5) * pitch).round() as i32;
        let thickness = match style {
            Style::Pulse => 0.78,
            Style::Blocks => 0.46,
            Style::Waves => 0.60,
        };
        let bar = ((pitch * thickness).round() as i32).max(1);
        let left = center - bar / 2;
        let right = left + bar;
        let max_rise = (baseline - top_pad).max(0);
        let rise = (max_rise as f32 * level).round() as i32;
        let max_refl = (height - baseline - refl_gap).max(0);
        let reflection = (rise * 2 / 5).min(max_refl);

        match style {
            Style::Pulse => {
                let color = if hc {
                    hc_highlight
                } else {
                    gradient(&PULSE_COLORS, index)
                };
                let line_color = if hc { hc_baseline } else { color };
                fill(dc, left, baseline - hairline, right, baseline, line_color);
                let row_gap = (bar / 5).max(1);
                let step = bar + row_gap;
                let mut distance = 0;
                while distance < rise {
                    let bottom = baseline - hairline - row_gap - distance;
                    let cell_h = bar.min(rise - distance);
                    let top = (bottom - cell_h).max(0);
                    fill(dc, left, top, right, bottom, color);
                    if distance < reflection && reflection > 0 {
                        let fade = 0.36 * (1.0 - distance as f32 / reflection as f32);
                        let r_top = baseline + refl_gap + distance;
                        let r_bottom = (r_top + bar.min(reflection - distance)).min(height);
                        fill(
                            dc,
                            left,
                            r_top,
                            right,
                            r_bottom,
                            blend(background, color, fade),
                        );
                    }
                    distance += step;
                }
            }
            Style::Blocks => {
                let color = if hc { hc_highlight } else { BLOCKS_COLOR };
                let bar_h = rise.max(stub).min(baseline);
                fill(dc, left, baseline - bar_h, right, baseline, color);
                if reflection > 0 {
                    for step_idx in 0..6 {
                        let r_top = (baseline + 1 + reflection * step_idx / 6).min(height);
                        let r_bottom = (baseline + 1 + reflection * (step_idx + 1) / 6).min(height);
                        fill(
                            dc,
                            left,
                            r_top,
                            right,
                            r_bottom,
                            blend(background, color, (6 - step_idx) as f32 * 0.07),
                        );
                    }
                }
            }
            Style::Waves => {
                let reach = (middle - px(4, dpi).max(2)).max(1);
                let rest = (bar * 7 / 10).max(1);
                let half = ((reach as f32 * level).round() as i32)
                    .max(rest)
                    .clamp(1, reach);
                let color = if hc {
                    hc_highlight
                } else {
                    gradient(&WAVE_COLORS, index)
                };
                SetDCBrushColor(dc, color);
                Ellipse(dc, left, middle - half, right + 1, middle + half + 1);
            }
        }
    }
    RestoreDC(dc, saved);
}

pub(super) unsafe fn draw(
    dc: HDC,
    client: RECT,
    dpi: u32,
    style: Style,
    levels: &[f32; VISUAL_BINS],
) {
    let (width, height) = (client.right, client.bottom);
    if width < 1 || height < 1 || dc == 0 {
        return;
    }
    // Double-buffer offscreen to avoid 60 Hz flicker; fall back to direct paint if GDI allocation fails.
    let mem = CreateCompatibleDC(dc);
    if mem != 0 {
        let bmp = CreateCompatibleBitmap(dc, width, height);
        if bmp != 0 {
            let old = SelectObject(mem, bmp);
            render_scene(mem, width, height, dpi, style, levels);
            BitBlt(dc, 0, 0, width, height, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            return;
        }
        DeleteDC(mem);
    }
    render_scene(dc, width, height, dpi, style, levels);
}
