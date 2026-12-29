//! Single-canvas Direct2D + DirectWrite layered surface for the Dynamic Island.
//! Zero Win32 child windows: smooth subpixel superellipse, soft floating shadow,
//! Lume-style 3-ring telemetry gauges, animated media bars, and borderless vector controls.

use crate::{activities::Activity, gsmtc::AlbumArt, progress::Gauge};
use harbor_app_preferences::{tr, Language};
use std::{
    mem::{size_of, zeroed},
    sync::Arc,
};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::RECT as WinRect,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::HDC as WinHdc,
        },
    },
};
use windows_numerics::{Matrix3x2, Vector2};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA},
};
pub mod update;

pub(super) const PAD_X: f32 = 18.0;
pub(super) const PAD_TOP: f32 = 6.0;
pub(super) const PAD_BOTTOM: f32 = 22.0;
pub(super) const BATTERY_EXTRA_H: f32 = 58.0;
pub(super) const TAB_BAR_OFFSET: f32 = 30.0;
pub(super) const MODE_CARD_H: f32 = 138.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExpandTab {
    Monitor,
    Clock,
    Focus,
    Clipboard,
    Stash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IslandShape {
    Capsule,
    Notch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IslandMaterial {
    Obsidian,
    Liquid,
    Frosted,
    Acrylic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HitAction {
    CycleActivity,
    Collapse,
    Close,
    TabMonitor,
    TabClock,
    TabFocus,
    TabClipboard,
    TabStash,
    FocusToggle,
    FocusReset,
    FocusPreset15,
    FocusPreset25,
    FocusPreset45,
    ClipCopy(u8),
    ClipDelete(u8),
    ClipClear,
    StashOpen(u8),
    StashDelete(u8),
    StashCopyAll,
    StashClear,
    Seek,
    Previous,
    PlayPause,
    Next,
    Complete,
    ToggleTopmost,
    ExpandMonitor,
}

#[derive(Clone, Debug)]
pub(super) struct ClipPreview {
    pub label: String,
    pub tag: String,
    pub copied_flash: bool,
}

#[derive(Clone, Debug)]
pub(super) struct StashPreview {
    pub name: String,
    pub ext: String,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DipRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl DipRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct RenderModel {
    pub language: Language,
    pub pill_w: f32,
    pub pill_h: f32,
    pub radius: f32,
    pub expand_t: f32,
    pub hover_t: f32,
    pub hide_t: f32,
    pub tucked: bool,
    pub expanded: bool,
    pub active: bool,
    pub has_media_controls: bool,
    pub activity: Option<crate::activities::Activity>,
    pub activity_count: usize,
    pub activity_progress: Option<f32>,
    pub playing: bool,
    pub has_reminder: bool,
    pub topmost: bool,
    pub pulse_phase: f32,
    pub time_text: String,
    pub date_text: String,
    pub status_badge: String,
    pub title_text: String,
    pub detail_text: String,
    pub cpu_pct: Option<f32>,
    pub gpu_pct: Option<f32>,
    pub mem_pct: Option<f32>,
    pub cpu_ratio: String,
    pub cpu_meta: String,
    pub gpu_ratio: String,
    pub gpu_meta: String,
    pub mem_ratio: String,
    pub mem_meta: String,
    pub net_summary: String,
    pub has_battery: bool,
    pub show_battery: bool,
    pub battery_pct: Option<u8>,
    pub battery_charging: bool,
    pub battery_plugged: bool,
    pub battery_status: String,
    pub tab: ExpandTab,
    pub tab_slide: f32,
    pub theme_accent: u32,
    pub clock_hms: String,
    pub clock_day_progress: f32,
    pub clock_week_progress: f32,
    pub clock_day_label: String,
    pub clock_week_label: String,
    pub focus_running: bool,
    pub focus_preset_mins: u16,
    pub focus_remaining_secs: u32,
    pub focus_progress: f32,
    pub album_art: Option<Arc<AlbumArt>>,
    pub media_progress: Option<(f32, String)>,
    pub can_seek: bool,
    pub snap_center_guide: bool,
    pub toast_text: Option<String>,
    pub toast_accent: u32,
    pub toast_is_check: bool,
    pub shape: IslandShape,
    pub material: IslandMaterial,
    pub clip_items: Vec<ClipPreview>,
    pub clip_total: usize,
    pub stash_items: Vec<StashPreview>,
    pub stash_total: usize,
    pub stash_offset: usize,
    pub stash_copied_flash: bool,
    pub complete_label: String,
    pub topmost_label: String,
    pub idle_footer: String,
    pub hover_action: Option<HitAction>,
    pub pressed_action: Option<HitAction>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct HitZone {
    pub action: HitAction,
    pub rect: DipRect,
}

pub(super) const COMPACT_BATTERY_W: f32 = 68.0;

pub(super) fn compact_battery_rect(
    m: &RenderModel,
    px: f32,
    py: f32,
    pw: f32,
    ph: f32,
) -> Option<DipRect> {
    let has_toast = m.toast_text.as_deref().is_some_and(|t| !t.is_empty());
    if m.expanded || !m.has_battery || !m.show_battery || has_toast || pw < 216.0 {
        return None;
    }
    let has_compact_play = m.has_media_controls && !m.has_reminder && pw >= 200.0;
    let right_edge = if has_compact_play {
        px + pw - 36.0
    } else {
        px + pw - 8.0
    };
    let h = 21.0f32.min(ph - 10.0).max(16.0);
    Some(DipRect::new(
        right_edge - COMPACT_BATTERY_W,
        py + (ph - h) * 0.5,
        COMPACT_BATTERY_W,
        h,
    ))
}

fn seek_track(card_x: f32, card_w: f32, bot_y: f32) -> DipRect {
    DipRect::new(card_x + 14.0, bot_y + 65.5, (card_w - 110.0).max(80.0), 4.0)
}

pub(super) fn hit_zones(model: &RenderModel) -> Vec<HitZone> {
    let mut zones = Vec::new();
    if (model.tucked || model.hide_t > 0.65) && !model.expanded {
        return zones;
    }
    let px = PAD_X;
    let py = PAD_TOP;
    let pw = model.pill_w;
    let ph = model.pill_h;

    if model.expanded && model.expand_t > 0.35 {
        // Header subtle icon buttons (borderless, hover circle only)
        zones.push(HitZone {
            action: HitAction::Collapse,
            rect: DipRect::new(px + pw - 68.0, py + 10.0, 26.0, 26.0),
        });
        zones.push(HitZone {
            action: HitAction::Close,
            rect: DipRect::new(px + pw - 36.0, py + 10.0, 26.0, 26.0),
        });
        let seg_w = 340.0f32.min(pw - 24.0);
        let seg_x = px + (pw - seg_w) * 0.5;
        let seg_y = py + 44.0;
        let seg_item_w = seg_w / 5.0;
        zones.push(HitZone {
            action: HitAction::TabMonitor,
            rect: DipRect::new(seg_x, seg_y, seg_item_w, 26.0),
        });
        zones.push(HitZone {
            action: HitAction::TabClock,
            rect: DipRect::new(seg_x + seg_item_w, seg_y, seg_item_w, 26.0),
        });
        zones.push(HitZone {
            action: HitAction::TabFocus,
            rect: DipRect::new(seg_x + seg_item_w * 2.0, seg_y, seg_item_w, 26.0),
        });
        zones.push(HitZone {
            action: HitAction::TabClipboard,
            rect: DipRect::new(seg_x + seg_item_w * 3.0, seg_y, seg_item_w, 26.0),
        });
        zones.push(HitZone {
            action: HitAction::TabStash,
            rect: DipRect::new(seg_x + seg_item_w * 4.0, seg_y, seg_item_w, 26.0),
        });

        let card_x = px + 14.0;
        let card_y = py + 48.0 + TAB_BAR_OFFSET;
        let card_w = (pw - 28.0).max(120.0);
        if model.tab == ExpandTab::Focus {
            let preset_y = card_y + 12.0;
            let p_w = 42.0;
            let p_gap = 6.0;
            let p_right = card_x + card_w - 14.0;
            zones.push(HitZone {
                action: HitAction::FocusPreset45,
                rect: DipRect::new(p_right - p_w, preset_y, p_w, 22.0),
            });
            zones.push(HitZone {
                action: HitAction::FocusPreset25,
                rect: DipRect::new(p_right - p_w * 2.0 - p_gap, preset_y, p_w, 22.0),
            });
            zones.push(HitZone {
                action: HitAction::FocusPreset15,
                rect: DipRect::new(p_right - p_w * 3.0 - p_gap * 2.0, preset_y, p_w, 22.0),
            });
            let btn_y = card_y + 68.0;
            zones.push(HitZone {
                action: HitAction::FocusReset,
                rect: DipRect::new(card_x + card_w - 156.0, btn_y, 58.0, 28.0),
            });
            zones.push(HitZone {
                action: HitAction::FocusToggle,
                rect: DipRect::new(card_x + card_w - 92.0, btn_y, 78.0, 28.0),
            });
        } else if model.tab == ExpandTab::Clipboard {
            if !model.clip_items.is_empty() {
                zones.push(HitZone {
                    action: HitAction::ClipClear,
                    rect: DipRect::new(card_x + card_w - 52.0, card_y + 7.0, 42.0, 20.0),
                });
            }
            for idx in 0..model.clip_items.len().min(4) {
                let row_y = card_y + 30.0 + idx as f32 * 25.5;
                zones.push(HitZone {
                    action: HitAction::ClipCopy(idx as u8),
                    rect: DipRect::new(card_x + 8.0, row_y, (card_w - 40.0).max(40.0), 23.5),
                });
                zones.push(HitZone {
                    action: HitAction::ClipDelete(idx as u8),
                    rect: DipRect::new(card_x + card_w - 30.0, row_y + 1.5, 22.0, 20.5),
                });
            }
        } else if model.tab == ExpandTab::Stash {
            if !model.stash_items.is_empty() {
                zones.push(HitZone {
                    action: HitAction::StashCopyAll,
                    rect: DipRect::new(card_x + card_w - 118.0, card_y + 7.0, 62.0, 20.0),
                });
                zones.push(HitZone {
                    action: HitAction::StashClear,
                    rect: DipRect::new(card_x + card_w - 52.0, card_y + 7.0, 42.0, 20.0),
                });
            }
            for idx in 0..model.stash_items.len().min(4) {
                let row_y = card_y + 30.0 + idx as f32 * 25.5;
                zones.push(HitZone {
                    action: HitAction::StashOpen(idx as u8),
                    rect: DipRect::new(card_x + 8.0, row_y, (card_w - 40.0).max(40.0), 23.5),
                });
                zones.push(HitZone {
                    action: HitAction::StashDelete(idx as u8),
                    rect: DipRect::new(card_x + card_w - 30.0, row_y + 1.5, 22.0, 20.5),
                });
            }
        }

        let battery_h = if model.tab == ExpandTab::Monitor && model.has_battery {
            BATTERY_EXTRA_H
        } else {
            0.0
        };
        let bot_y = card_y + MODE_CARD_H + battery_h + 10.0;
        let by = bot_y + 19.0;
        if model.has_reminder {
            zones.push(HitZone {
                action: HitAction::Complete,
                rect: DipRect::new(px + pw - 96.0, by, 72.0, 30.0),
            });
        } else if model.has_media_controls {
            if model.can_seek && model.media_progress.is_some() {
                let track = seek_track(card_x, card_w, bot_y);
                zones.push(HitZone {
                    action: HitAction::Seek,
                    rect: DipRect::new(track.x, track.y - 5.0, track.w, 14.0),
                });
            }
            if model.activity_count > 1 {
                zones.push(HitZone {
                    action: HitAction::CycleActivity,
                    rect: DipRect::new(card_x, bot_y, (pw - 150.0).max(24.0), 60.0),
                });
            }
            zones.push(HitZone {
                action: HitAction::Previous,
                rect: DipRect::new(px + pw - 122.0, by, 30.0, 30.0),
            });
            zones.push(HitZone {
                action: HitAction::PlayPause,
                rect: DipRect::new(px + pw - 86.0, by - 2.0, 34.0, 34.0),
            });
            zones.push(HitZone {
                action: HitAction::Next,
                rect: DipRect::new(px + pw - 46.0, by, 30.0, 30.0),
            });
        } else if let Some(activity) = model.activity {
            if model.activity_count > 1 || activity == crate::activities::Activity::Focus {
                zones.push(HitZone {
                    action: if model.activity_count > 1 { HitAction::CycleActivity } else { HitAction::FocusToggle },
                    rect: DipRect::new(card_x, bot_y, pw - 28.0, 64.0),
                });
            }
        } else {
            zones.push(HitZone {
                action: HitAction::ToggleTopmost,
                rect: DipRect::new(px + pw - 104.0, py + ph - 37.0, 88.0, 25.0),
            });
        }
    } else if !model.expanded {
        let has_toast = model.toast_text.as_deref().is_some_and(|t| !t.is_empty());
        if !has_toast && !model.has_reminder && model.activity_count > 1 {
            zones.push(HitZone {
                action: HitAction::CycleActivity,
                rect: DipRect::new(px + 3.0, py, 30.0, ph),
            });
        }
        if !has_toast && model.has_media_controls && !model.has_reminder && pw >= 200.0 {
            zones.push(HitZone {
                action: HitAction::PlayPause,
                rect: DipRect::new(px + pw - 32.0, py + (ph - 24.0) * 0.5, 24.0, 24.0),
            });
        }
        if let Some(bat_r) = compact_battery_rect(model, px, py, pw, ph) {
            zones.push(HitZone {
                action: HitAction::ExpandMonitor,
                rect: bat_r,
            });
        }
    }
    zones
}

pub(super) fn pill_bounds(model: &RenderModel) -> DipRect {
    DipRect::new(PAD_X, PAD_TOP, model.pill_w, model.pill_h)
}

struct Layer {
    width: f32,
    height: f32,
    radius: f32,
    expand: f32,
    notch: bool,
}

pub(super) struct IslandCanvas {
    d2d: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    round_stroke: ID2D1StrokeStyle,
    write: IDWriteFactory,
    fmt_time_compact: IDWriteTextFormat,
    fmt_date_compact: IDWriteTextFormat,
    fmt_time_exp: IDWriteTextFormat,
    fmt_date_exp: IDWriteTextFormat,
    fmt_ring_val: IDWriteTextFormat,
    fmt_ring_lbl: IDWriteTextFormat,
    fmt_ring_sub: IDWriteTextFormat,
    fmt_title: IDWriteTextFormat,
    fmt_caption: IDWriteTextFormat,
    fmt_pill_btn: IDWriteTextFormat,
    fmt_battery_pct: IDWriteTextFormat,
    fmt_battery_status: IDWriteTextFormat,
    fmt_battery_compact: IDWriteTextFormat,
    fmt_clock_big: IDWriteTextFormat,
    fmt_focus_big: IDWriteTextFormat,
    fmt_media_time: IDWriteTextFormat,
    cached_art_key: String,
    cached_art_bmp: Option<ID2D1Bitmap>,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bmp: HGDIOBJ,
    bits: *mut u8,
    surf_w: i32,
    surf_h: i32,
}

impl IslandCanvas {
    pub unsafe fn new() -> Result<Self> {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = d2d.CreateDCRenderTarget(&props)?;
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = rt.CreateSolidColorBrush(&rgba(0xFFFFFF, 1.0), None)?;
        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
        };
        let round_stroke = d2d.CreateStrokeStyle(&stroke_props, None)?;
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

        let make_fmt = |size: f32, weight: i32, align: DWRITE_TEXT_ALIGNMENT| -> Result<IDWriteTextFormat> {
            let f = write.CreateTextFormat(
                w!("Microsoft YaHei UI"),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            f.SetTextAlignment(align)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(ellipsis) = write.CreateEllipsisTrimmingSign(&f) {
                let _ = f.SetTrimming(&trim, &ellipsis);
            }
            Ok(f)
        };

        let fmt_time_compact = make_fmt(14.5, 600, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_date_compact = make_fmt(11.5, 500, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_time_exp = make_fmt(19.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_date_exp = make_fmt(12.0, 400, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_ring_val = make_fmt(14.5, 700, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let fmt_ring_lbl = make_fmt(10.5, 600, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let fmt_ring_sub = make_fmt(9.5, 500, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let fmt_title = make_fmt(13.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_caption = make_fmt(11.0, 400, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_pill_btn = make_fmt(11.0, 600, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let fmt_battery_pct = make_fmt(19.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_battery_status = make_fmt(11.0, 600, DWRITE_TEXT_ALIGNMENT_TRAILING)?;
        let fmt_battery_compact = make_fmt(10.5, 600, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let fmt_clock_big = make_fmt(34.0, 700, DWRITE_TEXT_ALIGNMENT_CENTER)?;
        let fmt_focus_big = make_fmt(32.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let fmt_media_time = make_fmt(10.0, 500, DWRITE_TEXT_ALIGNMENT_TRAILING)?;

        let screen_dc = GetDC(0);
        let mem_dc = CreateCompatibleDC(screen_dc);
        ReleaseDC(0, screen_dc);

        Ok(Self {
            d2d,
            rt,
            brush,
            round_stroke,
            write,
            fmt_time_compact,
            fmt_date_compact,
            fmt_time_exp,
            fmt_date_exp,
            fmt_ring_val,
            fmt_ring_lbl,
            fmt_ring_sub,
            fmt_title,
            fmt_caption,
            fmt_pill_btn,
            fmt_battery_pct,
            fmt_battery_status,
            fmt_battery_compact,
            fmt_clock_big,
            fmt_focus_big,
            fmt_media_time,
            cached_art_key: String::new(),
            cached_art_bmp: None,
            mem_dc,
            bitmap: 0,
            old_bmp: 0,
            bits: std::ptr::null_mut(),
            surf_w: 0,
            surf_h: 0,
        })
    }

    unsafe fn ensure_surface(&mut self, w: i32, h: i32) -> bool {
        if self.mem_dc == 0 || w <= 0 || h <= 0 {
            return false;
        }
        if self.bitmap != 0 && self.surf_w == w && self.surf_h == h {
            return true;
        }
        self.release_bitmap();
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(self.mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bmp == 0 || bits.is_null() {
            return false;
        }
        self.old_bmp = SelectObject(self.mem_dc, bmp);
        self.bitmap = bmp;
        self.bits = bits.cast::<u8>();
        self.surf_w = w;
        self.surf_h = h;
        true
    }

    unsafe fn release_bitmap(&mut self) {
        if self.bitmap != 0 {
            if self.mem_dc != 0 && self.old_bmp != 0 {
                SelectObject(self.mem_dc, self.old_bmp);
            }
            DeleteObject(self.bitmap);
            self.bitmap = 0;
            self.old_bmp = 0;
            self.bits = std::ptr::null_mut();
            self.surf_w = 0;
            self.surf_h = 0;
        }
    }

    pub unsafe fn present(
        &mut self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        scale: f32,
        model: &RenderModel,
    ) -> bool {
        let layer = Layer {
            width: model.pill_w,
            height: model.pill_h,
            radius: model.radius,
            expand: model.expand_t.clamp(0.0, 1.0),
            notch: model.shape == IslandShape::Notch,
        };
        self.draw_layer(scale, layer, |canvas| {
            canvas.sync_album_bitmap(model.album_art.as_deref());
            canvas.paint_scene(model);
        }) && self.upload_layer(hwnd, POINT { x: screen_x, y: screen_y }, model.hide_t)
    }

    unsafe fn draw_layer(
        &mut self,
        scale: f32,
        layer: Layer,
        paint: impl FnOnce(&mut Self),
    ) -> bool {
        let total_w_dip = layer.width + PAD_X * 2.0;
        let total_h_dip = layer.height + PAD_TOP + PAD_BOTTOM;
        let px_w = (total_w_dip * scale).ceil().max(4.0) as i32;
        let px_h = (total_h_dip * scale).ceil().max(4.0) as i32;
        if !self.ensure_surface(px_w, px_h) {
            return false;
        }
        let bind_rect = WinRect {
            left: 0,
            top: 0,
            right: px_w,
            bottom: px_h,
        };
        if self.rt.BindDC(WinHdc(self.mem_dc as _), &bind_rect).is_err() {
            return false;
        }

        self.rt.BeginDraw();
        self.rt.SetTransform(&Matrix3x2::scale(scale, scale));
        self.rt.Clear(Some(&D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }));

        paint(self);

        if self.rt.EndDraw(None, None).is_err() {
            return false;
        }

        if !self.bits.is_null() {
            let shadow_boost = 1.0 + 0.22 * layer.expand;
            let pill_w = layer.width.max(24.0);
            let pill_h = layer.height.max(8.0);
            let radius = layer.radius.clamp(2.0, pill_w.min(pill_h) * 0.5);
            composite_smooth_shadow(
                self.bits,
                px_w,
                px_h,
                scale,
                PAD_X,
                PAD_TOP,
                pill_w,
                pill_h,
                radius,
                shadow_boost,
                layer.expand,
                layer.notch,
            );
        }
        true
    }

    unsafe fn upload_layer(&self, hwnd: HWND, destination: POINT, hide: f32) -> bool {
        let size = SIZE {
            cx: self.surf_w,
            cy: self.surf_h,
        };
        let src = POINT { x: 0, y: 0 };
        let hide = hide.clamp(0.0, 1.0);
        let alpha = ((1.0 - hide).powf(1.35) * 255.0).round().clamp(0.0, 255.0) as u8;
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            hwnd,
            0,
            &destination,
            &size,
            self.mem_dc,
            &src,
            0,
            &blend,
            ULW_ALPHA,
        ) != 0
    }

    unsafe fn sync_album_bitmap(&mut self, art: Option<&AlbumArt>) {
        match art {
            None => {
                self.cached_art_key.clear();
                self.cached_art_bmp = None;
            }
            Some(a) => {
                if self.cached_art_key == a.key && self.cached_art_bmp.is_some() {
                    return;
                }
                let props = D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                };
                let size = D2D_SIZE_U {
                    width: a.width,
                    height: a.height,
                };
                self.cached_art_bmp = self
                    .rt
                    .CreateBitmap(size, Some(a.bgra.as_ptr().cast()), a.width * 4, &props)
                    .ok();
                self.cached_art_key = a.key.clone();
            }
        }
    }

    unsafe fn draw_rounded_artwork(&self, rect: DipRect, radius: f32, alpha: f32) -> bool {
        let Some(ref bmp) = self.cached_art_bmp else {
            return false;
        };
        if let Ok(geo) = self.d2d.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
            rect: rect.to_d2d(),
            radiusX: radius,
            radiusY: radius,
        }) {
            if let Ok(lyr) = self.rt.CreateLayer(None) {
                let params = D2D1_LAYER_PARAMETERS {
                    contentBounds: rect.to_d2d(),
                    geometricMask: std::mem::ManuallyDrop::new(Some(geo.into())),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: alpha.clamp(0.0, 1.0),
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                };
                self.rt.PushLayer(&params, &lyr);
                let _ = std::mem::ManuallyDrop::into_inner(params.geometricMask);
                let dst = rect.to_d2d();
                self.rt.DrawBitmap(
                    bmp,
                    Some(&dst),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
                self.rt.PopLayer();
                return true;
            }
        }
        false
    }

    unsafe fn paint_scene(&self, m: &RenderModel) {
        let px = PAD_X;
        let py = PAD_TOP;
        let pw = m.pill_w.max(24.0);
        let ph = m.pill_h.max(8.0);
        let r = m.radius.clamp(2.0, pw.min(ph) * 0.5);
        let curvature = 2.0 + 1.4 * m.expand_t.clamp(0.0, 1.0);

        // 1. Main body (Capsule superellipse or Lume-style Attached Notch with concave shoulders)
        // (Smooth analytical Gaussian drop shadow is composited DST_OVER in `present`.)
        let body_res = match m.shape {
            IslandShape::Notch => notch_path(&self.d2d, px, py, pw, ph, r),
            IslandShape::Capsule => superellipse_path(&self.d2d, px, py, pw, ph, r, curvature),
        };
        let Ok(body) = body_res else {
            return;
        };
        let (body_rgb, body_alpha, sheen_base, rim_base) = match m.material {
            IslandMaterial::Obsidian => (0x080A0Fu32, 0.965f32, 0.065f32, 0.16f32),
            IslandMaterial::Liquid => (0x0F1726u32, 0.74f32, 0.16f32, 0.34f32),
            IslandMaterial::Frosted => (0x182130u32, 0.87f32, 0.11f32, 0.25f32),
            IslandMaterial::Acrylic => (0x131720u32, 0.82f32, 0.095f32, 0.22f32),
        };
        self.brush.SetColor(&rgba(body_rgb, body_alpha));
        self.rt.FillGeometry(&body, &self.brush, None);

        // Subtle top ambient sheen gradient (non-purple cool slate glass highlight)
        let sheen_alpha = sheen_base + 0.035 * m.hover_t.clamp(0.0, 1.0);
        if let Ok(stops) = self.rt.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(0xE8F1FF, sheen_alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.42,
                    color: rgba(0xCBD5E1, sheen_alpha * 0.18),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(0x0A0C12, 0.0),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) {
            let lg_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: px, Y: py },
                endPoint: Vector2 {
                    X: px,
                    Y: py + ph.min(72.0),
                },
            };
            if let Ok(grad) = self.rt.CreateLinearGradientBrush(&lg_props, None, &stops) {
                self.rt.FillGeometry(&body, &grad, None);
            }
        }

        // Directional 1px inner-feeling optical rim
        let rim_top = rim_base + 0.10 * m.hover_t.clamp(0.0, 1.0);
        if let Ok(stops) = self.rt.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(0xFFFFFF, rim_top),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.55,
                    color: rgba(0xCBD5E1, rim_top * 0.45),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(0x94A3B8, rim_top * 0.28),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) {
            let lg_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: px, Y: py },
                endPoint: Vector2 { X: px, Y: py + ph },
            };
            if let Ok(grad) = self.rt.CreateLinearGradientBrush(&lg_props, None, &stops) {
                self.rt.DrawGeometry(&body, &grad, 1.0, None);
            }
        }

        // Clip all interior content to the obsidian pill/card geometry
        let layer = self.rt.CreateLayer(None).ok();
        if let Some(ref lyr) = layer {
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: D2D_RECT_F {
                    left: px,
                    top: py,
                    right: px + pw,
                    bottom: py + ph,
                },
                geometricMask: std::mem::ManuallyDrop::new(Some(body.clone().into())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.rt.PushLayer(&params, lyr);
            let _ = std::mem::ManuallyDrop::into_inner(params.geometricMask);
        }

        // 3. Compact / Expanded content (idle hide smoothly slides up & fades out via hide_t)
        let exp = m.expand_t.clamp(0.0, 1.0);
        let compact_alpha = (1.0 - exp * 1.9).clamp(0.0, 1.0);
        let expanded_alpha = ((exp - 0.25) / 0.75).clamp(0.0, 1.0);

        if compact_alpha > 0.02 {
            self.paint_compact(m, px, py, pw, ph, compact_alpha);
        }
        if expanded_alpha > 0.02 {
            self.paint_expanded(m, px, py, pw, ph, expanded_alpha);
        }

        if layer.is_some() {
            self.rt.PopLayer();
        }

        if m.snap_center_guide {
            let mid_x = px + pw * 0.5;
            self.brush.SetColor(&rgba(m.theme_accent, 0.92));
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: DipRect::new(mid_x - 16.0, (py - 4.0).max(0.5), 32.0, 2.5).to_d2d(),
                    radiusX: 1.25,
                    radiusY: 1.25,
                },
                &self.brush,
            );
        }
    }

    unsafe fn paint_compact(
        &self,
        m: &RenderModel,
        px: f32,
        py: f32,
        pw: f32,
        ph: f32,
        alpha: f32,
    ) {
        let cy = py + ph * 0.5;
        let has_toast = m.toast_text.as_deref().is_some_and(|t| !t.is_empty());
        let show_focus_compact = !has_toast && m.activity == Some(crate::activities::Activity::Focus);
        let multiple = !has_toast && !m.has_reminder && m.activity_count > 1;
        let has_compact_art =
            !has_toast && m.has_media_controls && !m.has_reminder && self.cached_art_bmp.is_some();
        let progress = m.activity.zip(m.activity_progress).filter(|_| !has_toast && !m.has_reminder);
        if multiple {
            self.brush.SetColor(&rgba(m.theme_accent, 0.32 * alpha));
            self.rt.FillEllipse(&D2D1_ELLIPSE {
                point: Vector2 { X: px + 18.0, Y: cy }, radiusX: 10.0, radiusY: 10.0,
            }, &self.brush);
            if let Some((item, ratio)) = progress {
                let tint = Gauge::activity(item, ratio, m.theme_accent, true).tip();
                self.draw_ring(px + 18.0, cy, 10.0, 1.7, Some(ratio * 100.0), tint, alpha);
            }
            self.draw_text(&m.activity_count.to_string(), &self.fmt_pill_btn,
                DipRect::new(px + 6.0, cy - 11.0, 24.0, 22.0), 0xFFFFFF, alpha);
        } else if has_compact_art {
            let art_r = DipRect::new(px + 9.0, cy - 10.0, 20.0, 20.0);
            if self.draw_rounded_artwork(art_r, 5.5, alpha) {
                let accent = m
                    .album_art
                    .as_ref()
                    .map(|a| a.accent_rgb)
                    .unwrap_or(0x34D399);
                self.brush.SetColor(&rgba(accent, 0.45 * alpha));
                self.rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: art_r.to_d2d(),
                        radiusX: 5.5,
                        radiusY: 5.5,
                    },
                    &self.brush,
                    0.8,
                    None,
                );
            }
        } else if has_toast && m.toast_is_check {
            let cx_icon = px + 18.0;
            self.brush.SetColor(&rgba(m.toast_accent, 0.22 * alpha));
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx_icon, Y: cy },
                    radiusX: 9.0,
                    radiusY: 9.0,
                },
                &self.brush,
            );
            self.brush.SetColor(&rgba(m.toast_accent, 0.98 * alpha));
            self.rt.DrawLine(
                Vector2 { X: cx_icon - 4.0, Y: cy + 0.2 },
                Vector2 { X: cx_icon - 1.1, Y: cy + 3.2 },
                &self.brush,
                1.85,
                &self.round_stroke,
            );
            self.rt.DrawLine(
                Vector2 { X: cx_icon - 1.1, Y: cy + 3.2 },
                Vector2 { X: cx_icon + 4.4, Y: cy - 3.2 },
                &self.brush,
                1.85,
                &self.round_stroke,
            );
        } else if !has_toast && m.active && !m.has_reminder && m.playing {
            self.draw_wave_bars(px + 14.0, cy, 12.0, m.pulse_phase, 0x34D399, alpha);
        } else {
            let dot_color = if has_toast {
                m.toast_accent
            } else if m.has_reminder || show_focus_compact {
                0xF59E0B
            } else if m.active {
                0x34D399
            } else {
                m.theme_accent
            };
            let pulse = 0.72 + 0.28 * m.pulse_phase.sin();
            let dot_x = px + 16.0;
            self.brush
                .SetColor(&rgba(dot_color, 0.22 * pulse * alpha));
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: dot_x, Y: cy },
                    radiusX: 6.2,
                    radiusY: 6.2,
                },
                &self.brush,
            );
            self.brush.SetColor(&rgba(dot_color, 0.96 * alpha));
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: dot_x, Y: cy },
                    radiusX: 3.1,
                    radiusY: 3.1,
                },
                &self.brush,
            );
        }

        // Crisp tabular clock
        let time_x = if multiple || has_compact_art
            || (has_toast && m.toast_is_check)
            || (!has_toast && m.active && !m.has_reminder && m.playing)
        {
            px + 33.0
        } else {
            px + 27.0
        };
        self.draw_text(
            &m.time_text,
            &self.fmt_time_compact,
            DipRect::new(time_x, py, 48.0, ph),
            0xF8FAFC,
            0.98 * alpha,
        );

        // Subtle vertical divider
        let div_x = time_x + 48.0;
        self.brush.SetColor(&rgba(0xFFFFFF, 0.16 * alpha));
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: DipRect::new(div_x, cy - 6.5, 1.0, 13.0).to_d2d(),
                radiusX: 0.5,
                radiusY: 0.5,
            },
            &self.brush,
        );

        // Right info: active track/reminder title or calm date/weather
        let has_compact_play =
            !has_toast && m.has_media_controls && !m.has_reminder && pw >= 200.0;
        let bat_rect = compact_battery_rect(m, px, py, pw, ph);
        let text_x = div_x + 9.0;
        let text_right = if let Some(bat_r) = bat_rect {
            bat_r.x - 8.0
        } else {
            px + pw - if has_compact_play { 36.0 } else { 14.0 }
        };
        let text_w = (text_right - text_x).max(20.0);
        if let Some((item, ratio)) = progress {
            Gauge::activity(item, ratio, m.theme_accent, true).paint(
                &self.rt, &self.brush, None, DipRect::new(text_x, py + ph - 4.0, text_w, 1.7).to_d2d(), alpha,
            );
        }
        let (info_text, info_color) = if let Some(ref toast) = m.toast_text {
            (toast.as_str(), 0xF1F5F9)
        } else if show_focus_compact {
            (m.title_text.as_str(), 0xFCD34D)
        } else if m.active && !m.title_text.is_empty() {
            (m.title_text.as_str(), 0xE2E8F0)
        } else {
            (m.date_text.as_str(), 0xA6B0C3)
        };
        self.draw_text(
            info_text,
            &self.fmt_date_compact,
            DipRect::new(text_x, py, text_w, ph),
            info_color,
            0.95 * alpha,
        );

        if let Some(bat_r) = bat_rect {
            self.draw_compact_battery_capsule(m, bat_r, alpha);
        }

        // Optional borderless play/pause icon ONLY when music is active
        if has_compact_play {
            let btn = DipRect::new(px + pw - 32.0, py + (ph - 24.0) * 0.5, 24.0, 24.0);
            let is_hover = m.hover_action == Some(HitAction::PlayPause);
            if is_hover {
                self.brush.SetColor(&rgba(0xFFFFFF, 0.14 * alpha));
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: btn.x + btn.w * 0.5,
                            Y: btn.y + btn.h * 0.5,
                        },
                        radiusX: 11.5,
                        radiusY: 11.5,
                    },
                    &self.brush,
                );
            }
            if m.playing {
                self.draw_pause_icon(btn.x + 12.0, btn.y + 12.0, 4.5, 0x34D399, alpha);
            } else {
                self.draw_play_icon(btn.x + 12.5, btn.y + 12.0, 4.5, 0xF8FAFC, alpha);
            }
        }
    }

    unsafe fn paint_expanded(
        &self,
        m: &RenderModel,
        px: f32,
        py: f32,
        pw: f32,
        ph: f32,
        alpha: f32,
    ) {
        // 1. Header bar: status dot + bold clock + date/weather + borderless collapse/close icons
        let dot_color = if m.has_reminder || m.focus_running {
            0xF59E0B
        } else if m.active {
            0x34D399
        } else {
            m.theme_accent
        };
        let hdr_cy = py + 24.0;
        self.brush.SetColor(&rgba(dot_color, 0.22 * alpha));
        self.rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 {
                    X: px + 22.0,
                    Y: hdr_cy,
                },
                radiusX: 6.5,
                radiusY: 6.5,
            },
            &self.brush,
        );
        self.brush.SetColor(&rgba(dot_color, 0.96 * alpha));
        self.rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 {
                    X: px + 22.0,
                    Y: hdr_cy,
                },
                radiusX: 3.2,
                radiusY: 3.2,
            },
            &self.brush,
        );

        self.draw_text(
            &m.time_text,
            &self.fmt_time_exp,
            DipRect::new(px + 34.0, py + 8.0, 66.0, 32.0),
            0xF8FAFC,
            0.98 * alpha,
        );
        self.draw_text(
            &m.date_text,
            &self.fmt_date_exp,
            DipRect::new(px + 102.0, py + 11.0, (pw - 180.0).max(60.0), 26.0),
            0x94A3B8,
            0.95 * alpha,
        );

        // Borderless vector Collapse & Close buttons (soft circular glow ONLY on hover — ZERO square box!)
        for (action, bx) in [
            (HitAction::Collapse, px + pw - 68.0),
            (HitAction::Close, px + pw - 36.0),
        ] {
            let cx = bx + 13.0;
            let cy = py + 23.0;
            let hovered = m.hover_action == Some(action);
            let pressed = m.pressed_action == Some(action);
            if hovered || pressed {
                let bg_alpha = if pressed { 0.22 } else { 0.13 };
                let bg_color = if action == HitAction::Close && hovered {
                    0xEF4444
                } else {
                    0xFFFFFF
                };
                self.brush.SetColor(&rgba(bg_color, bg_alpha * alpha));
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 12.5,
                        radiusY: 12.5,
                    },
                    &self.brush,
                );
            }
            let fg = if hovered { 0xFFFFFF } else { 0x94A3B8 };
            if action == HitAction::Collapse {
                self.draw_chevron_up(cx, cy, 4.4, fg, 0.95 * alpha);
            } else {
                self.draw_close_x(cx, cy, 4.0, fg, 0.95 * alpha);
            }
        }

        // 1.5 Borderless 5-segment glass pill tab switcher (监控 / 时钟 / 专注 / 剪贴板 / 暂存)
        let seg_w = 340.0f32.min(pw - 24.0);
        let seg_x = px + (pw - seg_w) * 0.5;
        let seg_y = py + 44.0;
        let seg_h = 26.0;
        self.brush.SetColor(&rgba(0xFFFFFF, 0.055 * alpha));
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: DipRect::new(seg_x, seg_y, seg_w, seg_h).to_d2d(),
                radiusX: 13.0,
                radiusY: 13.0,
            },
            &self.brush,
        );
        let seg_item_w = seg_w / 5.0;
        // Smooth spring-driven sliding active tab pill tinted with global theme accent
        let slider_pos = m.tab_slide.clamp(0.0, 4.0);
        let slider_x = seg_x + seg_item_w * slider_pos + 2.0;
        let slider_rect = DipRect::new(slider_x, seg_y + 2.0, seg_item_w - 4.0, seg_h - 4.0);
        self.brush.SetColor(&rgba(m.theme_accent, 0.16 * alpha));
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: slider_rect.to_d2d(),
                radiusX: 11.0,
                radiusY: 11.0,
            },
            &self.brush,
        );
        self.brush.SetColor(&rgba(0xFFFFFF, 0.10 * alpha));
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: slider_rect.to_d2d(),
                radiusX: 11.0,
                radiusY: 11.0,
            },
            &self.brush,
        );
        self.brush.SetColor(&rgba(m.theme_accent, 0.42 * alpha));
        self.rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: slider_rect.to_d2d(),
                radiusX: 11.0,
                radiusY: 11.0,
            },
            &self.brush,
            0.85,
            None,
        );
        for (idx, (tab_kind, action, label)) in [
            (ExpandTab::Monitor, HitAction::TabMonitor, tr(m.language, "监控", "監控", "Monitor")),
            (ExpandTab::Clock, HitAction::TabClock, tr(m.language, "时钟", "時鐘", "Clock")),
            (ExpandTab::Focus, HitAction::TabFocus, tr(m.language, "专注", "專注", "Focus")),
            (ExpandTab::Clipboard, HitAction::TabClipboard, tr(m.language, "剪贴板", "剪貼簿", "Clipboard")),
            (ExpandTab::Stash, HitAction::TabStash, tr(m.language, "暂存", "暫存", "Stash")),
        ]
        .into_iter()
        .enumerate()
        {
            let tx = seg_x + seg_item_w * idx as f32;
            let active_tab = m.tab == tab_kind;
            let hovered = m.hover_action == Some(action);
            if !active_tab && hovered {
                let pill = DipRect::new(tx + 2.0, seg_y + 2.0, seg_item_w - 4.0, seg_h - 4.0);
                self.brush.SetColor(&rgba(0xFFFFFF, 0.06 * alpha));
                self.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: pill.to_d2d(),
                        radiusX: 11.0,
                        radiusY: 11.0,
                    },
                    &self.brush,
                );
            }
            self.draw_text(
                label,
                &self.fmt_pill_btn,
                DipRect::new(tx, seg_y, seg_item_w, seg_h),
                if active_tab {
                    0xF8FAFC
                } else if hovered {
                    0xE2E8F0
                } else {
                    0x94A3B8
                },
                0.96 * alpha,
            );
            if tab_kind == ExpandTab::Focus && m.focus_running {
                self.brush.SetColor(&rgba(0xF59E0B, 0.96 * alpha));
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: tx + seg_item_w - 13.0,
                            Y: seg_y + seg_h * 0.5,
                        },
                        radiusX: 2.6,
                        radiusY: 2.6,
                    },
                    &self.brush,
                );
            }
        }

        // 2. Primary Mode Card (Monitor / Clock / Focus)
        let card_x = px + 14.0;
        let card_y = py + 48.0 + TAB_BAR_OFFSET;
        let card_w = (pw - 28.0).max(120.0);
        let card_h = MODE_CARD_H;
        let card_rr = D2D1_ROUNDED_RECT {
            rect: DipRect::new(card_x, card_y, card_w, card_h).to_d2d(),
            radiusX: 16.0,
            radiusY: 16.0,
        };
        self.brush.SetColor(&rgba(0xFFFFFF, 0.048 * alpha));
        self.rt.FillRoundedRectangle(&card_rr, &self.brush);
        self.brush.SetColor(&rgba(0xFFFFFF, 0.08 * alpha));
        self.rt.DrawRoundedRectangle(&card_rr, &self.brush, 0.9, None);

        match m.tab {
            ExpandTab::Monitor => {
                let ring_cy = card_y + 34.0;
                let ring_r = 22.0;
                let ring_stroke = 4.8;
                let spacing = card_w / 3.0;
                let gauges = [
                    (m.cpu_ratio.as_str(), m.cpu_meta.as_str(), m.cpu_pct, m.theme_accent, lighten_rgb(m.theme_accent, 0.35)),
                    (m.gpu_ratio.as_str(), m.gpu_meta.as_str(), m.gpu_pct, 0x34D399u32, 0x6EE7B7u32),
                    (m.mem_ratio.as_str(), m.mem_meta.as_str(), m.mem_pct, 0xF59E0Bu32, 0xFCD34Du32),
                ];
                for (idx, (label, meta, pct, color, sub_color)) in gauges.iter().enumerate() {
                    let cx = card_x + spacing * (idx as f32 + 0.5);
                    self.draw_ring(cx, ring_cy, ring_r, ring_stroke, *pct, *color, alpha);
                    let val_str = pct
                        .map(|v| format!("{}%", v.clamp(0.0, 100.0).round() as u32))
                        .unwrap_or_else(|| "—".to_string());
                    self.draw_text(
                        &val_str,
                        &self.fmt_ring_val,
                        DipRect::new(cx - 24.0, ring_cy - 11.0, 48.0, 22.0),
                        0xF8FAFC,
                        0.98 * alpha,
                    );
                    self.draw_text(
                        label,
                        &self.fmt_ring_lbl,
                        DipRect::new(cx - spacing * 0.48, card_y + 60.0, spacing * 0.96, 15.0),
                        0xE2E8F0,
                        0.94 * alpha,
                    );
                    if !meta.is_empty() {
                        self.draw_text(
                            meta,
                            &self.fmt_ring_sub,
                            DipRect::new(cx - spacing * 0.48, card_y + 76.0, spacing * 0.96, 14.0),
                            *sub_color,
                            0.86 * alpha,
                        );
                    }
                }

                let net_pill =
                    DipRect::new(card_x + 16.0, card_y + 104.0, (card_w - 32.0).max(140.0), 22.0);
                self.brush.SetColor(&rgba(0xFFFFFF, 0.042 * alpha));
                self.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: net_pill.to_d2d(),
                        radiusX: 11.0,
                        radiusY: 11.0,
                    },
                    &self.brush,
                );
                self.draw_text(
                    &m.net_summary,
                    &self.fmt_ring_lbl,
                    net_pill,
                    0x7DD3FC,
                    0.90 * alpha,
                );
            }
            ExpandTab::Clock => {
                self.draw_text(
                    &m.clock_hms,
                    &self.fmt_clock_big,
                    DipRect::new(card_x + 12.0, card_y + 10.0, card_w - 24.0, 46.0),
                    0xF8FAFC,
                    0.98 * alpha,
                );
                let half_w = (card_w - 40.0) * 0.5;
                for (idx, (label, progress, col_a, col_b)) in [
                    (&m.clock_day_label, m.clock_day_progress, lighten_rgb(m.theme_accent, 0.15), m.theme_accent),
                    (&m.clock_week_label, m.clock_week_progress, 0x34D399u32, 0x10B981u32),
                ]
                .into_iter()
                .enumerate()
                {
                    let bx = card_x + 14.0 + idx as f32 * (half_w + 12.0);
                    let by = card_y + 66.0;
                    self.draw_text(
                        label,
                        &self.fmt_caption,
                        DipRect::new(bx, by, half_w, 16.0),
                        0xCBD5E1,
                        0.92 * alpha,
                    );
                    let bar_y = by + 22.0;
                    Gauge::tinted(progress, col_a, col_b).paint(
                        &self.rt, &self.brush, None, DipRect::new(bx, bar_y, half_w, 6.0).to_d2d(), alpha,
                    );
                }
            }
            ExpandTab::Focus => {
                let mm = m.focus_remaining_secs / 60;
                let ss = m.focus_remaining_secs % 60;
                let timer_str = format!("{mm:02}:{ss:02}");
                self.draw_text(
                    if m.focus_running {
                        tr(m.language, "专注计时中", "專注計時中", "Focusing")
                    } else {
                        tr(m.language, "专注番茄钟", "專注番茄鐘", "Focus timer")
                    },
                    &self.fmt_caption,
                    DipRect::new(card_x + 16.0, card_y + 12.0, 130.0, 18.0),
                    if m.focus_running { 0xFBBF24 } else { 0x94A3B8 },
                    0.94 * alpha,
                );
                self.draw_text(
                    &timer_str,
                    &self.fmt_focus_big,
                    DipRect::new(card_x + 16.0, card_y + 32.0, 160.0, 44.0),
                    0xF8FAFC,
                    0.98 * alpha,
                );

                let preset_y = card_y + 12.0;
                let p_w = 42.0;
                let p_gap = 6.0;
                let p_right = card_x + card_w - 14.0;
                for (idx, (mins, action, label)) in [
                    (45u16, HitAction::FocusPreset45, "45m"),
                    (25u16, HitAction::FocusPreset25, "25m"),
                    (15u16, HitAction::FocusPreset15, "15m"),
                ]
                .into_iter()
                .enumerate()
                {
                    let rx = p_right - p_w * (idx as f32 + 1.0) - p_gap * idx as f32;
                    let rect = DipRect::new(rx, preset_y, p_w, 22.0);
                    let active_p = m.focus_preset_mins == mins;
                    let hov = m.hover_action == Some(action);
                    let rr = D2D1_ROUNDED_RECT {
                        rect: rect.to_d2d(),
                        radiusX: 11.0,
                        radiusY: 11.0,
                    };
                    self.brush.SetColor(&rgba(
                        if active_p { 0xF59E0B } else { 0xFFFFFF },
                        if active_p {
                            0.24
                        } else if hov {
                            0.12
                        } else {
                            0.06
                        } * alpha,
                    ));
                    self.rt.FillRoundedRectangle(&rr, &self.brush);
                    if active_p {
                        self.brush.SetColor(&rgba(0xF59E0B, 0.45 * alpha));
                        self.rt.DrawRoundedRectangle(&rr, &self.brush, 0.85, None);
                    }
                    self.draw_text(
                        label,
                        &self.fmt_pill_btn,
                        rect,
                        if active_p { 0xFCD34D } else { 0xCBD5E1 },
                        0.96 * alpha,
                    );
                }

                let bar_x = card_x + 16.0;
                let bar_y = card_y + 84.0;
                let bar_w = (card_w - 190.0).max(80.0);
                Gauge::activity(Activity::Focus, m.focus_progress, m.theme_accent, true).paint(
                    &self.rt, &self.brush, Some(&card_rr), DipRect::new(bar_x, bar_y, bar_w, 6.0).to_d2d(), alpha,
                );

                let btn_y = card_y + 68.0;
                let reset_r = DipRect::new(card_x + card_w - 156.0, btn_y, 58.0, 28.0);
                let reset_hov = m.hover_action == Some(HitAction::FocusReset);
                self.brush.SetColor(&rgba(
                    0xFFFFFF,
                    if reset_hov { 0.15 } else { 0.08 } * alpha,
                ));
                self.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: reset_r.to_d2d(),
                        radiusX: 14.0,
                        radiusY: 14.0,
                    },
                    &self.brush,
                );
                self.draw_text(tr(m.language, "重置", "重設", "Reset"), &self.fmt_pill_btn, reset_r, 0xCBD5E1, 0.95 * alpha);

                let toggle_r = DipRect::new(card_x + card_w - 92.0, btn_y, 78.0, 28.0);
                let toggle_hov = m.hover_action == Some(HitAction::FocusToggle);
                let (bg_col, fg_col, lbl) = if m.focus_running {
                    (if toggle_hov { 0xFBBF24 } else { 0xF59E0B }, 0x090B10, tr(m.language, "暂停", "暫停", "Pause"))
                } else {
                    (
                        if toggle_hov {
                            lighten_rgb(m.theme_accent, 0.18)
                        } else {
                            m.theme_accent
                        },
                        0x081018,
                        tr(m.language, "开始专注", "開始專注", "Start focus"),
                    )
                };
                self.brush.SetColor(&rgba(bg_col, 0.96 * alpha));
                self.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: toggle_r.to_d2d(),
                        radiusX: 14.0,
                        radiusY: 14.0,
                    },
                    &self.brush,
                );
                self.draw_text(lbl, &self.fmt_pill_btn, toggle_r, fg_col, alpha);
            }
            ExpandTab::Clipboard => {
                let header_r = DipRect::new(card_x + 12.0, card_y + 7.0, card_w - 72.0, 20.0);
                let head_text = if m.clip_total == 0 {
                    "剪贴板历史 · 复制内容自动记录".to_string()
                } else {
                    format!("剪贴板历史 · 共 {} 项（点击回贴）", m.clip_total)
                };
                self.draw_text(&head_text, &self.fmt_caption, header_r, 0x94A3B8, 0.90 * alpha);
                if !m.clip_items.is_empty() {
                    let clr_r = DipRect::new(card_x + card_w - 52.0, card_y + 7.0, 42.0, 20.0);
                    let clr_hov = m.hover_action == Some(HitAction::ClipClear);
                    self.brush.SetColor(&rgba(
                        if clr_hov { 0xFB7185 } else { 0xFFFFFF },
                        (if clr_hov { 0.18 } else { 0.06 }) * alpha,
                    ));
                    self.rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: clr_r.to_d2d(),
                            radiusX: 10.0,
                            radiusY: 10.0,
                        },
                        &self.brush,
                    );
                    self.draw_text(
                        "清空",
                        &self.fmt_ring_sub,
                        clr_r,
                        if clr_hov { 0xFDA4AF } else { 0x94A3B8 },
                        0.95 * alpha,
                    );
                }
                if m.clip_items.is_empty() {
                    self.draw_text(
                        "复制文本、文件或截图时，灵动岛会自动弹出勾选并保存在此处",
                        &self.fmt_caption,
                        DipRect::new(card_x + 14.0, card_y + 56.0, card_w - 28.0, 34.0),
                        0x64748B,
                        0.92 * alpha,
                    );
                } else {
                    for (idx, item) in m.clip_items.iter().take(4).enumerate() {
                        let row_y = card_y + 30.0 + idx as f32 * 25.5;
                        let copy_r =
                            DipRect::new(card_x + 8.0, row_y, (card_w - 40.0).max(40.0), 23.5);
                        let del_r = DipRect::new(card_x + card_w - 30.0, row_y + 1.5, 22.0, 20.5);
                        let row_hov = m.hover_action == Some(HitAction::ClipCopy(idx as u8));
                        let del_hov = m.hover_action == Some(HitAction::ClipDelete(idx as u8));
                        if row_hov || item.copied_flash {
                            self.brush.SetColor(&rgba(
                                if item.copied_flash { 0x34D399 } else { 0xFFFFFF },
                                (if item.copied_flash { 0.14 } else { 0.075 }) * alpha,
                            ));
                            self.rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: copy_r.to_d2d(),
                                    radiusX: 8.0,
                                    radiusY: 8.0,
                                },
                                &self.brush,
                            );
                        }
                        if item.copied_flash {
                            let cx_i = copy_r.x + 12.0;
                            let cy_i = copy_r.y + copy_r.h * 0.5;
                            self.brush.SetColor(&rgba(0x34D399, 0.98 * alpha));
                            self.rt.DrawLine(
                                Vector2 { X: cx_i - 3.6, Y: cy_i + 0.2 },
                                Vector2 { X: cx_i - 0.8, Y: cy_i + 3.0 },
                                &self.brush,
                                1.6,
                                &self.round_stroke,
                            );
                            self.rt.DrawLine(
                                Vector2 { X: cx_i - 0.8, Y: cy_i + 3.0 },
                                Vector2 { X: cx_i + 4.0, Y: cy_i - 3.0 },
                                &self.brush,
                                1.6,
                                &self.round_stroke,
                            );
                        } else {
                            let tag_r = DipRect::new(copy_r.x + 4.0, copy_r.y + 3.5, 32.0, 16.5);
                            self.brush.SetColor(&rgba(m.theme_accent, 0.16 * alpha));
                            self.rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: tag_r.to_d2d(),
                                    radiusX: 5.5,
                                    radiusY: 5.5,
                                },
                                &self.brush,
                            );
                            self.draw_text(
                                &item.tag,
                                &self.fmt_ring_sub,
                                tag_r,
                                m.theme_accent,
                                0.95 * alpha,
                            );
                        }
                        let text_x = copy_r.x + if item.copied_flash { 24.0 } else { 42.0 };
                        let text_w = (copy_r.x + copy_r.w - text_x - 6.0).max(20.0);
                        self.draw_text(
                            if item.copied_flash { "已拷贝到剪贴板" } else { &item.label },
                            &self.fmt_caption,
                            DipRect::new(text_x, copy_r.y, text_w, copy_r.h),
                            if item.copied_flash { 0x34D399 } else { 0xE2E8F0 },
                            0.95 * alpha,
                        );
                        if del_hov {
                            self.brush.SetColor(&rgba(0xFB7185, 0.18 * alpha));
                            self.rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: del_r.to_d2d(),
                                    radiusX: 6.0,
                                    radiusY: 6.0,
                                },
                                &self.brush,
                            );
                        }
                        self.draw_close_x(
                            del_r.x + del_r.w * 0.5,
                            del_r.y + del_r.h * 0.5,
                            3.2,
                            if del_hov { 0xFDA4AF } else { 0x64748B },
                            (if del_hov { 0.95 } else { 0.72 }) * alpha,
                        );
                    }
                }
            }
            ExpandTab::Stash => {
                let header_r = DipRect::new(card_x + 12.0, card_y + 7.0, card_w - 134.0, 20.0);
                let head_text = if m.stash_total == 0 {
                    tr(m.language, "拖入文件即可暂存", "拖入檔案即可暫存", "Drop files to stash").to_string()
                } else if m.stash_total > 4 {
                    format!("{}/{} · {}", m.stash_offset / 4 + 1, m.stash_total.div_ceil(4), tr(m.language, "滚轮翻页，拖出复制", "滾輪翻頁，拖出複製", "Scroll · Drag to copy"))
                } else {
                    tr(m.language, "单击打开，拖出复制", "按一下開啟，拖出複製", "Click to open · Drag to copy").to_string()
                };
                self.draw_text(&head_text, &self.fmt_caption, header_r, 0x94A3B8, 0.90 * alpha);
                if !m.stash_items.is_empty() {
                    let copy_r = DipRect::new(card_x + card_w - 118.0, card_y + 7.0, 62.0, 20.0);
                    let copy_hov = m.hover_action == Some(HitAction::StashCopyAll);
                    self.brush.SetColor(&rgba(
                        if m.stash_copied_flash {
                            0x34D399
                        } else if copy_hov {
                            m.theme_accent
                        } else {
                            0xFFFFFF
                        },
                        (if m.stash_copied_flash || copy_hov { 0.22 } else { 0.08 }) * alpha,
                    ));
                    self.rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: copy_r.to_d2d(),
                            radiusX: 10.0,
                            radiusY: 10.0,
                        },
                        &self.brush,
                    );
                    self.draw_text(
                        if m.stash_copied_flash { "已复制" } else { "复制全部" },
                        &self.fmt_ring_sub,
                        copy_r,
                        if m.stash_copied_flash {
                            0x34D399
                        } else if copy_hov {
                            0xF8FAFC
                        } else {
                            0xCBD5E1
                        },
                        0.96 * alpha,
                    );
                    let clr_r = DipRect::new(card_x + card_w - 52.0, card_y + 7.0, 42.0, 20.0);
                    let clr_hov = m.hover_action == Some(HitAction::StashClear);
                    self.brush.SetColor(&rgba(
                        if clr_hov { 0xFB7185 } else { 0xFFFFFF },
                        (if clr_hov { 0.18 } else { 0.06 }) * alpha,
                    ));
                    self.rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: clr_r.to_d2d(),
                            radiusX: 10.0,
                            radiusY: 10.0,
                        },
                        &self.brush,
                    );
                    self.draw_text(
                        "清空",
                        &self.fmt_ring_sub,
                        clr_r,
                        if clr_hov { 0xFDA4AF } else { 0x94A3B8 },
                        0.95 * alpha,
                    );
                }
                if m.stash_items.is_empty() {
                    self.draw_text(
                        "直接将桌面或文件夹中的任意文件拖到灵动岛上暂存，随时一键复制全部",
                        &self.fmt_caption,
                        DipRect::new(card_x + 14.0, card_y + 56.0, card_w - 28.0, 34.0),
                        0x64748B,
                        0.92 * alpha,
                    );
                } else {
                    for (idx, item) in m.stash_items.iter().take(4).enumerate() {
                        let row_y = card_y + 30.0 + idx as f32 * 25.5;
                        let open_r =
                            DipRect::new(card_x + 8.0, row_y, (card_w - 40.0).max(40.0), 23.5);
                        let del_r = DipRect::new(card_x + card_w - 30.0, row_y + 1.5, 22.0, 20.5);
                        let row_hov = m.hover_action == Some(HitAction::StashOpen(idx as u8));
                        let del_hov = m.hover_action == Some(HitAction::StashDelete(idx as u8));
                        if row_hov {
                            self.brush.SetColor(&rgba(0xFFFFFF, 0.075 * alpha));
                            self.rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: open_r.to_d2d(),
                                    radiusX: 8.0,
                                    radiusY: 8.0,
                                },
                                &self.brush,
                            );
                        }
                        let tag_r = DipRect::new(open_r.x + 4.0, open_r.y + 3.5, 36.0, 16.5);
                        self.brush.SetColor(&rgba(0x38BDF8, 0.16 * alpha));
                        self.rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: tag_r.to_d2d(),
                                radiusX: 5.5,
                                radiusY: 5.5,
                            },
                            &self.brush,
                        );
                        self.draw_text(
                            &item.ext,
                            &self.fmt_ring_sub,
                            tag_r,
                            0x7DD3FC,
                            0.95 * alpha,
                        );
                        let text_x = open_r.x + 46.0;
                        let text_w = (open_r.x + open_r.w - text_x - 6.0).max(20.0);
                        self.draw_text(
                            &item.name,
                            &self.fmt_caption,
                            DipRect::new(text_x, open_r.y, text_w, open_r.h),
                            0xE2E8F0,
                            0.95 * alpha,
                        );
                        if del_hov {
                            self.brush.SetColor(&rgba(0xFB7185, 0.18 * alpha));
                            self.rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: del_r.to_d2d(),
                                    radiusX: 6.0,
                                    radiusY: 6.0,
                                },
                                &self.brush,
                            );
                        }
                        self.draw_close_x(
                            del_r.x + del_r.w * 0.5,
                            del_r.y + del_r.h * 0.5,
                            3.2,
                            if del_hov { 0xFDA4AF } else { 0x64748B },
                            (if del_hov { 0.95 } else { 0.72 }) * alpha,
                        );
                    }
                }
            }
        }

        // 2.5 Optional Lume-style Battery & Charging Bar (Monitor tab on battery-equipped machines)
        let mut next_y = card_y + card_h + 10.0;
        if m.tab == ExpandTab::Monitor && m.has_battery {
            let bat_y = card_y + card_h + 8.0;
            let bat_h = 50.0;
            let bat_rr = D2D1_ROUNDED_RECT {
                rect: DipRect::new(card_x, bat_y, card_w, bat_h).to_d2d(),
                radiusX: 14.0,
                radiusY: 14.0,
            };
            self.brush.SetColor(&rgba(0xFFFFFF, 0.048 * alpha));
            self.rt.FillRoundedRectangle(&bat_rr, &self.brush);
            self.brush.SetColor(&rgba(0xFFFFFF, 0.08 * alpha));
            self.rt.DrawRoundedRectangle(&bat_rr, &self.brush, 0.9, None);

            let low_battery = !m.battery_charging && m.battery_pct.is_some_and(|p| p <= 20);
            let (bar_start, bar_end, status_color) = if m.battery_charging {
                (0x34D399u32, 0x10B981u32, 0x34D399u32)
            } else if low_battery {
                (0xF59E0Bu32, 0xFBBF24u32, 0xFBBF24u32)
            } else {
                (lighten_rgb(m.theme_accent, 0.16), m.theme_accent, 0x94A3B8u32)
            };

            let pct_text = m
                .battery_pct
                .map(|p| format!("{p}%"))
                .unwrap_or_else(|| "—".to_string());
            self.draw_text(
                &pct_text,
                &self.fmt_battery_pct,
                DipRect::new(card_x + 14.0, bat_y + 4.0, 68.0, 26.0),
                0xF8FAFC,
                0.98 * alpha,
            );
            if m.battery_charging {
                self.draw_bolt_icon(card_x + 82.0, bat_y + 9.0, bar_start, alpha);
            }
            self.draw_text(
                &m.battery_status,
                &self.fmt_battery_status,
                DipRect::new(card_x + 110.0, bat_y + 7.0, card_w - 124.0, 20.0),
                status_color,
                0.94 * alpha,
            );

            let bar_x = card_x + 14.0;
            let bar_y = bat_y + 35.0;
            let bar_w = (card_w - 28.0).max(40.0);
            let bar_h = 6.0;
            self.brush.SetColor(&rgba(0xFFFFFF, 0.12 * alpha));
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: DipRect::new(bar_x, bar_y, bar_w, bar_h).to_d2d(),
                    radiusX: 3.0,
                    radiusY: 3.0,
                },
                &self.brush,
            );
            if let Some(pct) = m.battery_pct.filter(|&p| p > 0) {
                let fill_w = (bar_w * (pct.min(100) as f32 / 100.0)).max(6.0);
                let fill_rr = D2D1_ROUNDED_RECT {
                    rect: DipRect::new(bar_x, bar_y, fill_w, bar_h).to_d2d(),
                    radiusX: 3.0,
                    radiusY: 3.0,
                };
                if let Ok(stops) = self.rt.CreateGradientStopCollection(
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: rgba(bar_start, 0.96 * alpha),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: rgba(bar_end, 0.96 * alpha),
                        },
                    ],
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                ) {
                    let lg = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: Vector2 { X: bar_x, Y: bar_y },
                        endPoint: Vector2 {
                            X: bar_x + fill_w,
                            Y: bar_y,
                        },
                    };
                    if let Ok(grad) = self.rt.CreateLinearGradientBrush(&lg, None, &stops) {
                        self.rt.FillRoundedRectangle(&fill_rr, &grad);
                    } else {
                        self.brush.SetColor(&rgba(bar_start, 0.96 * alpha));
                        self.rt.FillRoundedRectangle(&fill_rr, &self.brush);
                    }
                } else {
                    self.brush.SetColor(&rgba(bar_start, 0.96 * alpha));
                    self.rt.FillRoundedRectangle(&fill_rr, &self.brush);
                }
            }
            next_y = bat_y + bat_h + 10.0;
        }

        // 3. Bottom Activity Card (Reminder / Media / Idle Footer)
        let bot_y = next_y;
        let by = bot_y + 19.0;
        if m.has_reminder {
            let rr = D2D1_ROUNDED_RECT {
                rect: DipRect::new(card_x, bot_y, card_w, 68.0).to_d2d(),
                radiusX: 16.0,
                radiusY: 16.0,
            };
            self.brush.SetColor(&rgba(0xF59E0B, 0.10 * alpha));
            self.rt.FillRoundedRectangle(&rr, &self.brush);
            self.brush.SetColor(&rgba(0xF59E0B, 0.24 * alpha));
            self.rt.DrawRoundedRectangle(&rr, &self.brush, 0.9, None);

            self.draw_text(
                &m.status_badge,
                &self.fmt_caption,
                DipRect::new(card_x + 14.0, bot_y + 8.0, card_w - 110.0, 16.0),
                0xFBBF24,
                0.95 * alpha,
            );
            self.draw_text(
                &m.title_text,
                &self.fmt_title,
                DipRect::new(card_x + 14.0, bot_y + 24.0, card_w - 110.0, 20.0),
                0xF8FAFC,
                0.98 * alpha,
            );
            self.draw_text(
                &m.detail_text,
                &self.fmt_caption,
                DipRect::new(card_x + 14.0, bot_y + 44.0, card_w - 110.0, 16.0),
                0x94A3B8,
                0.88 * alpha,
            );

            let btn = DipRect::new(px + pw - 96.0, by, 72.0, 30.0);
            let hovered = m.hover_action == Some(HitAction::Complete);
            let btn_rr = D2D1_ROUNDED_RECT {
                rect: btn.to_d2d(),
                radiusX: 15.0,
                radiusY: 15.0,
            };
            self.brush
                .SetColor(&rgba(if hovered { 0x38BDF8 } else { 0x0EA5E9 }, 0.95 * alpha));
            self.rt.FillRoundedRectangle(&btn_rr, &self.brush);
            self.draw_text(&m.complete_label, &self.fmt_pill_btn, btn, 0x081018, alpha);
        } else if m.activity == Some(Activity::Media) {
            let media_h = if m.media_progress.is_some() { 78.0 } else { 68.0 };
            let rr = D2D1_ROUNDED_RECT {
                rect: DipRect::new(card_x, bot_y, card_w, media_h).to_d2d(),
                radiusX: 16.0,
                radiusY: 16.0,
            };
            let accent = m
                .album_art
                .as_ref()
                .map(|a| a.accent_rgb)
                .unwrap_or(0x34D399);
            self.brush.SetColor(&rgba(0xFFFFFF, 0.052 * alpha));
            self.rt.FillRoundedRectangle(&rr, &self.brush);
            self.brush.SetColor(&rgba(accent, 0.22 * alpha));
            self.rt.DrawRoundedRectangle(&rr, &self.brush, 0.9, None);

            let art = DipRect::new(card_x + 12.0, bot_y + 12.0, 44.0, 44.0);
            if !self.draw_rounded_artwork(art, 11.0, alpha) {
                self.brush.SetColor(&rgba(0x10B981, 0.16 * alpha));
                self.rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: art.to_d2d(),
                        radiusX: 11.0,
                        radiusY: 11.0,
                    },
                    &self.brush,
                );
                let wave_phase = if m.playing { m.pulse_phase } else { 0.4 };
                self.draw_wave_bars(art.x + 14.0, art.y + 22.0, 18.0, wave_phase, 0x34D399, alpha);
            }
            self.brush.SetColor(&rgba(accent, 0.36 * alpha));
            self.rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: art.to_d2d(),
                    radiusX: 11.0,
                    radiusY: 11.0,
                },
                &self.brush,
                0.9,
                None,
            );

            let txt_x = card_x + 66.0;
            let trailing = if m.has_media_controls { 134.0 } else { 28.0 };
            let txt_w = (px + pw - trailing - txt_x).max(60.0);
            self.draw_text(
                &m.status_badge,
                &self.fmt_caption,
                DipRect::new(txt_x, bot_y + 10.0, txt_w, 16.0),
                accent,
                0.95 * alpha,
            );
            self.draw_text(
                &m.title_text,
                &self.fmt_title,
                DipRect::new(txt_x, bot_y + 26.0, txt_w, 20.0),
                0xF8FAFC,
                0.98 * alpha,
            );
            self.draw_text(
                &m.detail_text,
                &self.fmt_caption,
                DipRect::new(txt_x, bot_y + 46.0, txt_w, 16.0),
                0x94A3B8,
                0.85 * alpha,
            );
            if let Some((ratio, ref time_label)) = m.media_progress {
                let track = seek_track(card_x, card_w, bot_y);
                Gauge::activity(Activity::Media, ratio, m.theme_accent, true).paint(
                    &self.rt, &self.brush, Some(&rr), track.to_d2d(), alpha,
                );
                if m.can_seek {
                    let radius = if m.hover_action == Some(HitAction::Seek) || m.pressed_action == Some(HitAction::Seek) { 5.0 } else { 3.0 };
                    self.brush.SetColor(&rgba(0xFFFFFF, alpha));
                    self.rt.FillEllipse(&D2D1_ELLIPSE {
                        point: Vector2 { X: track.x + ratio.clamp(0.0, 1.0) * track.w, Y: track.y + 2.0 },
                        radiusX: radius, radiusY: radius,
                    }, &self.brush);
                }
                self.draw_text(
                    time_label,
                    &self.fmt_media_time,
                    DipRect::new(track.x + track.w + 6.0, bot_y + 60.0, 76.0, 14.0),
                    0x94A3B8,
                    0.88 * alpha,
                );
            }

            if !m.has_media_controls { return; }
            // Transport controls: Prev / PlayPause / Next
            let prev_r = DipRect::new(px + pw - 122.0, by, 30.0, 30.0);
            let play_r = DipRect::new(px + pw - 86.0, by - 2.0, 34.0, 34.0);
            let next_r = DipRect::new(px + pw - 46.0, by, 30.0, 30.0);

            if m.hover_action == Some(HitAction::Previous) {
                self.brush.SetColor(&rgba(0xFFFFFF, 0.12 * alpha));
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: prev_r.x + 15.0,
                            Y: prev_r.y + 15.0,
                        },
                        radiusX: 14.0,
                        radiusY: 14.0,
                    },
                    &self.brush,
                );
            }
            self.draw_skip_icon(prev_r.x + 15.0, prev_r.y + 15.0, true, 0xE2E8F0, alpha);

            let play_bg = if m.hover_action == Some(HitAction::PlayPause) {
                0xFFFFFF
            } else {
                0xE2E8F0
            };
            self.brush.SetColor(&rgba(play_bg, 0.96 * alpha));
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        X: play_r.x + 17.0,
                        Y: play_r.y + 17.0,
                    },
                    radiusX: 16.5,
                    radiusY: 16.5,
                },
                &self.brush,
            );
            if m.playing {
                self.draw_pause_icon(play_r.x + 17.0, play_r.y + 17.0, 5.5, 0x090B10, alpha);
            } else {
                self.draw_play_icon(play_r.x + 18.0, play_r.y + 17.0, 5.5, 0x090B10, alpha);
            }

            if m.hover_action == Some(HitAction::Next) {
                self.brush.SetColor(&rgba(0xFFFFFF, 0.12 * alpha));
                self.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: next_r.x + 15.0,
                            Y: next_r.y + 15.0,
                        },
                        radiusX: 14.0,
                        radiusY: 14.0,
                    },
                    &self.brush,
                );
            }
            self.draw_skip_icon(next_r.x + 15.0, next_r.y + 15.0, false, 0xE2E8F0, alpha);
        } else if let Some(activity) = m.activity {
            let card = D2D1_ROUNDED_RECT {
                rect: DipRect::new(card_x, bot_y, card_w, 64.0).to_d2d(), radiusX: 15.0, radiusY: 15.0,
            };
            let accent = if activity == Activity::Focus { 0xFBBF24 } else { m.theme_accent };
            self.brush.SetColor(&rgba(accent, 0.12 * alpha));
            self.rt.FillRoundedRectangle(&card, &self.brush);
            self.draw_text(&m.title_text, &self.fmt_title,
                DipRect::new(card_x + 16.0, bot_y + 7.0, card_w - 32.0, 23.0), 0xF8FAFC, alpha);
            self.draw_text(&m.detail_text, &self.fmt_caption,
                DipRect::new(card_x + 16.0, bot_y + 30.0, card_w - 32.0, 18.0), 0xCBD5E1, alpha);
            if let Some(ratio) = m.activity_progress {
                Gauge::activity(activity, ratio, m.theme_accent, true).paint(
                    &self.rt, &self.brush, Some(&card), DipRect::new(card_x + 16.0, bot_y + 53.0, card_w - 32.0, 4.0).to_d2d(), alpha,
                );
            }
        } else {
            // Clean minimal idle footer + 1-click topmost pill toggle
            let foot_y = py + ph - 37.0;
            self.draw_text(
                &m.idle_footer,
                &self.fmt_caption,
                DipRect::new(card_x + 4.0, foot_y, card_w - 102.0, 25.0),
                0x7B869C,
                0.90 * alpha,
            );

            let pill = DipRect::new(px + pw - 104.0, foot_y, 88.0, 25.0);
            let hovered = m.hover_action == Some(HitAction::ToggleTopmost);
            let rr = D2D1_ROUNDED_RECT {
                rect: pill.to_d2d(),
                radiusX: 12.5,
                radiusY: 12.5,
            };
            if m.topmost {
                self.brush
                    .SetColor(&rgba(0x38BDF8, if hovered { 0.28 } else { 0.20 } * alpha));
                self.rt.FillRoundedRectangle(&rr, &self.brush);
                self.brush.SetColor(&rgba(0x38BDF8, 0.45 * alpha));
                self.rt.DrawRoundedRectangle(&rr, &self.brush, 0.9, None);
                self.draw_text(&m.topmost_label, &self.fmt_pill_btn, pill, 0x7DD3FC, alpha);
            } else {
                self.brush
                    .SetColor(&rgba(0xFFFFFF, if hovered { 0.12 } else { 0.06 } * alpha));
                self.rt.FillRoundedRectangle(&rr, &self.brush);
                self.brush.SetColor(&rgba(0xFFFFFF, 0.10 * alpha));
                self.rt.DrawRoundedRectangle(&rr, &self.brush, 0.9, None);
                self.draw_text(
                    &m.topmost_label,
                    &self.fmt_pill_btn,
                    pill,
                    if hovered { 0xE2E8F0 } else { 0x94A3B8 },
                    alpha,
                );
            }
        }
    }

    unsafe fn draw_ring(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        stroke: f32,
        pct: Option<f32>,
        color: u32,
        alpha: f32,
    ) {
        // Track ring
        self.brush.SetColor(&rgba(0xFFFFFF, 0.10 * alpha));
        self.rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: radius,
                radiusY: radius,
            },
            &self.brush,
            stroke,
            None,
        );
        let Some(value) = pct else {
            return;
        };
        let clamped = value.clamp(0.0, 100.0);
        if !clamped.is_finite() || clamped <= 0.0 {
            return;
        }
        self.brush.SetColor(&rgba(color, 0.96 * alpha));
        let gradient = Gauge::tinted(clamped / 100.0, lighten_rgb(color, 0.5), color)
            .gradient(&self.rt, cx - radius, cx + radius);
        let ink: &ID2D1Brush = if let Some(gradient) = &gradient {
            gradient.SetOpacity(0.96 * alpha);
            gradient
        } else {
            &self.brush
        };
        if clamped >= 100.0 {
            self.rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: radius,
                    radiusY: radius,
                },
                ink,
                stroke,
                None,
            );
            return;
        }
        let angle = clamped / 100.0 * std::f32::consts::TAU;
        let start = Vector2 {
            X: cx,
            Y: cy - radius,
        };
        let end = Vector2 {
            X: cx + angle.sin() * radius,
            Y: cy - angle.cos() * radius,
        };
        if let Ok(path) = self.d2d.CreatePathGeometry() {
            if let Ok(sink) = path.Open() {
                sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: end,
                    size: D2D_SIZE_F {
                        width: radius,
                        height: radius,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if clamped > 50.0 {
                        D2D1_ARC_SIZE_LARGE
                    } else {
                        D2D1_ARC_SIZE_SMALL
                    },
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = sink.Close();
                self.rt
                    .DrawGeometry(&path, ink, stroke, &self.round_stroke);
            }
        }
    }

    unsafe fn draw_wave_bars(
        &self,
        start_x: f32,
        cy: f32,
        max_h: f32,
        phase: f32,
        color: u32,
        alpha: f32,
    ) {
        // 5-bar dual-harmonic equalizer with subtle ambient glow
        for (i, (freq, offset, weight)) in [
            (1.65f32, 0.2f32, 0.76f32),
            (2.15, 1.4, 0.96),
            (1.90, 2.6, 1.00),
            (2.35, 3.8, 0.88),
            (1.55, 5.0, 0.70),
        ]
        .iter()
        .enumerate()
        {
            let primary = 0.5 + 0.5 * (phase * freq + offset).sin();
            let harmonic = 0.72 + 0.28 * (phase * 0.85 + offset * 1.3).cos();
            let norm = (0.24 + 0.76 * primary * harmonic * weight).clamp(0.22, 1.0);
            let h = (max_h * norm).max(3.2);
            let x = start_x + i as f32 * 3.4;
            self.brush.SetColor(&rgba(color, 0.24 * alpha));
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: DipRect::new(x - 0.8, cy - h * 0.5 - 0.8, 3.6, h + 1.6).to_d2d(),
                    radiusX: 1.8,
                    radiusY: 1.8,
                },
                &self.brush,
            );
            self.brush.SetColor(&rgba(color, 0.96 * alpha));
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: DipRect::new(x, cy - h * 0.5, 2.0, h).to_d2d(),
                    radiusX: 1.0,
                    radiusY: 1.0,
                },
                &self.brush,
            );
        }
    }

    unsafe fn draw_chevron_up(&self, cx: f32, cy: f32, s: f32, color: u32, alpha: f32) {
        self.brush.SetColor(&rgba(color, alpha));
        self.rt.DrawLine(
            Vector2 {
                X: cx - s,
                Y: cy + s * 0.4,
            },
            Vector2 {
                X: cx,
                Y: cy - s * 0.55,
            },
            &self.brush,
            1.65,
            &self.round_stroke,
        );
        self.rt.DrawLine(
            Vector2 {
                X: cx,
                Y: cy - s * 0.55,
            },
            Vector2 {
                X: cx + s,
                Y: cy + s * 0.4,
            },
            &self.brush,
            1.65,
            &self.round_stroke,
        );
    }

    unsafe fn draw_close_x(&self, cx: f32, cy: f32, s: f32, color: u32, alpha: f32) {
        self.brush.SetColor(&rgba(color, alpha));
        self.rt.DrawLine(
            Vector2 {
                X: cx - s,
                Y: cy - s,
            },
            Vector2 {
                X: cx + s,
                Y: cy + s,
            },
            &self.brush,
            1.65,
            &self.round_stroke,
        );
        self.rt.DrawLine(
            Vector2 {
                X: cx + s,
                Y: cy - s,
            },
            Vector2 {
                X: cx - s,
                Y: cy + s,
            },
            &self.brush,
            1.65,
            &self.round_stroke,
        );
    }

    unsafe fn draw_play_icon(&self, cx: f32, cy: f32, s: f32, color: u32, alpha: f32) {
        if let Ok(path) = self.d2d.CreatePathGeometry() {
            if let Ok(sink) = path.Open() {
                sink.BeginFigure(
                    Vector2 {
                        X: cx - s * 0.7,
                        Y: cy - s,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                sink.AddLine(Vector2 {
                    X: cx + s * 0.95,
                    Y: cy,
                });
                sink.AddLine(Vector2 {
                    X: cx - s * 0.7,
                    Y: cy + s,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                self.brush.SetColor(&rgba(color, alpha));
                self.rt.FillGeometry(&path, &self.brush, None);
            }
        }
    }

    unsafe fn draw_pause_icon(&self, cx: f32, cy: f32, s: f32, color: u32, alpha: f32) {
        self.brush.SetColor(&rgba(color, alpha));
        let bar_w = (s * 0.44).max(2.0);
        let bar_h = s * 1.9;
        for dx in [-s * 0.46, s * 0.46] {
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: DipRect::new(cx + dx - bar_w * 0.5, cy - bar_h * 0.5, bar_w, bar_h)
                        .to_d2d(),
                    radiusX: 1.0,
                    radiusY: 1.0,
                },
                &self.brush,
            );
        }
    }

    unsafe fn draw_skip_icon(&self, cx: f32, cy: f32, prev: bool, color: u32, alpha: f32) {
        let dir = if prev { -1.0 } else { 1.0 };
        self.brush.SetColor(&rgba(color, alpha));
        // Vertical bar
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: DipRect::new(cx + dir * 4.2 - 1.0, cy - 4.8, 2.0, 9.6).to_d2d(),
                radiusX: 0.9,
                radiusY: 0.9,
            },
            &self.brush,
        );
        if let Ok(path) = self.d2d.CreatePathGeometry() {
            if let Ok(sink) = path.Open() {
                sink.BeginFigure(
                    Vector2 {
                        X: cx - dir * 5.0,
                        Y: cy - 4.8,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                sink.AddLine(Vector2 {
                    X: cx + dir * 3.0,
                    Y: cy,
                });
                sink.AddLine(Vector2 {
                    X: cx - dir * 5.0,
                    Y: cy + 4.8,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                self.rt.FillGeometry(&path, &self.brush, None);
            }
        }
    }

    unsafe fn draw_bolt_icon(&self, x: f32, y: f32, color: u32, alpha: f32) {
        if let Ok(path) = self.d2d.CreatePathGeometry() {
            if let Ok(sink) = path.Open() {
                sink.BeginFigure(Vector2 { X: x + 6.4, Y: y }, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(Vector2 {
                    X: x,
                    Y: y + 9.2,
                });
                sink.AddLine(Vector2 {
                    X: x + 4.8,
                    Y: y + 9.2,
                });
                sink.AddLine(Vector2 {
                    X: x + 2.4,
                    Y: y + 16.0,
                });
                sink.AddLine(Vector2 {
                    X: x + 11.2,
                    Y: y + 6.2,
                });
                sink.AddLine(Vector2 {
                    X: x + 6.4,
                    Y: y + 6.2,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                self.brush.SetColor(&rgba(color, 0.96 * alpha));
                self.rt.FillGeometry(&path, &self.brush, None);
            }
        }
    }

    unsafe fn draw_mini_bolt_icon(&self, x: f32, y: f32, color: u32, alpha: f32) {
        if let Ok(path) = self.d2d.CreatePathGeometry() {
            if let Ok(sink) = path.Open() {
                sink.BeginFigure(Vector2 { X: x + 3.8, Y: y }, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(Vector2 { X: x, Y: y + 5.6 });
                sink.AddLine(Vector2 {
                    X: x + 2.8,
                    Y: y + 5.6,
                });
                sink.AddLine(Vector2 {
                    X: x + 1.4,
                    Y: y + 9.8,
                });
                sink.AddLine(Vector2 {
                    X: x + 6.6,
                    Y: y + 3.8,
                });
                sink.AddLine(Vector2 {
                    X: x + 3.8,
                    Y: y + 3.8,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                self.brush.SetColor(&rgba(color, 0.98 * alpha));
                self.rt.FillGeometry(&path, &self.brush, None);
            }
        }
    }

    unsafe fn draw_compact_battery_capsule(&self, m: &RenderModel, rect: DipRect, alpha: f32) {
        let pct = m.battery_pct;
        let critical = !m.battery_charging && pct.is_some_and(|p| p <= 10);
        let low = !m.battery_charging && pct.is_some_and(|p| p <= 20);
        let hovered = m.hover_action == Some(HitAction::ExpandMonitor);
        let boost = if hovered { 0.08 } else { 0.0 };

        let (bg_rgb, bg_a, border_rgb, border_a, shell_rgb, fill_rgb, text_rgb) =
            if m.battery_charging {
                (
                    0x10B981u32,
                    0.22 + boost,
                    0x34D399u32,
                    0.50 + boost,
                    0x6EE7B7u32,
                    0x34D399u32,
                    0xECFDF5u32,
                )
            } else if critical {
                (
                    0xEF4444u32,
                    0.24 + boost,
                    0xFB7185u32,
                    0.56 + boost,
                    0xFDA4AFu32,
                    0xFB7185u32,
                    0xFFE4E6u32,
                )
            } else if low {
                (
                    0xF59E0Bu32,
                    0.22 + boost,
                    0xFBBF24u32,
                    0.52 + boost,
                    0xFDE68Au32,
                    0xFBBF24u32,
                    0xFEF3C7u32,
                )
            } else if m.battery_plugged {
                (
                    0x34D399u32,
                    0.14 + boost,
                    0x34D399u32,
                    0.34 + boost,
                    0xA7F3D0u32,
                    0x34D399u32,
                    0xF1F5F9u32,
                )
            } else {
                let fill = if pct.is_some_and(|p| p >= 60) {
                    0x34D399u32
                } else {
                    0xE2E8F0u32
                };
                (
                    0xFFFFFFu32,
                    0.095 + boost,
                    0xFFFFFFu32,
                    0.18 + boost,
                    0xCBD5E1u32,
                    fill,
                    0xF1F5F9u32,
                )
            };

        let pill = D2D1_ROUNDED_RECT {
            rect: rect.to_d2d(),
            radiusX: rect.h * 0.5,
            radiusY: rect.h * 0.5,
        };
        self.brush.SetColor(&rgba(bg_rgb, bg_a * alpha));
        self.rt.FillRoundedRectangle(&pill, &self.brush);
        self.brush.SetColor(&rgba(border_rgb, border_a * alpha));
        self.rt.DrawRoundedRectangle(&pill, &self.brush, 0.85, None);

        let cy = rect.y + rect.h * 0.5;
        let (bat_x, bat_w, bat_h, text_x) = if m.battery_charging {
            let pulse = 0.82 + 0.18 * m.pulse_phase.sin();
            self.draw_mini_bolt_icon(rect.x + 5.2, cy - 4.9, fill_rgb, alpha * pulse);
            (rect.x + 13.0, 14.5f32, 8.6f32, rect.x + 30.8)
        } else {
            (rect.x + 7.2, 15.8f32, 9.0f32, rect.x + 26.8)
        };

        let bat_y = cy - bat_h * 0.5;
        self.brush.SetColor(&rgba(shell_rgb, 0.84 * alpha));
        self.rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: DipRect::new(bat_x, bat_y, bat_w, bat_h).to_d2d(),
                radiusX: 2.0,
                radiusY: 2.0,
            },
            &self.brush,
            1.0,
            None,
        );
        self.brush.SetColor(&rgba(shell_rgb, 0.72 * alpha));
        self.rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: DipRect::new(bat_x + bat_w + 0.9, cy - 1.9, 1.5, 3.8).to_d2d(),
                radiusX: 0.65,
                radiusY: 0.65,
            },
            &self.brush,
        );
        if let Some(level) = pct.filter(|&p| p > 0) {
            let max_fill_w = (bat_w - 3.0).max(2.0);
            let fill_w = (max_fill_w * (level.min(100) as f32 / 100.0)).max(1.8);
            self.brush.SetColor(&rgba(fill_rgb, 0.95 * alpha));
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: DipRect::new(bat_x + 1.5, bat_y + 1.5, fill_w, (bat_h - 3.0).max(2.0))
                        .to_d2d(),
                    radiusX: 1.0,
                    radiusY: 1.0,
                },
                &self.brush,
            );
        }

        let label = pct
            .map(|p| format!("{p}%"))
            .unwrap_or_else(|| "--".to_string());
        let text_w = (rect.x + rect.w - text_x - 4.0).max(24.0);
        self.draw_text(
            &label,
            &self.fmt_battery_compact,
            DipRect::new(text_x, rect.y - 0.5, text_w, rect.h),
            text_rgb,
            0.98 * alpha,
        );
    }

    unsafe fn draw_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: DipRect,
        color: u32,
        alpha: f32,
    ) {
        if text.is_empty() || rect.w <= 1.0 || rect.h <= 1.0 || alpha <= 0.01 {
            return;
        }
        let wide = HSTRING::from(text);
        if let Ok(layout) = self.write.CreateTextLayout(&wide, fmt, rect.w, rect.h) {
            self.brush.SetColor(&rgba(color, alpha));
            self.rt.DrawTextLayout(
                Vector2 {
                    X: rect.x,
                    Y: rect.y,
                },
                &layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

impl Drop for IslandCanvas {
    fn drop(&mut self) {
        unsafe {
            self.release_bitmap();
            if self.mem_dc != 0 {
                DeleteDC(self.mem_dc);
            }
        }
    }
}

#[test]
fn d2d_card_line_and_ring_share_zero_half_and_full_coverage() {
    unsafe {
        let mut canvas = IslandCanvas::new().unwrap();
        assert!(canvas.ensure_surface(144, 40));
        let surface = WinRect { left: 0, top: 0, right: 144, bottom: 40 };
        let card = D2D1_ROUNDED_RECT {
            rect: DipRect::new(0.0, 0.0, 100.0, 40.0).to_d2d(),
            radiusX: 8.0,
            radiusY: 8.0,
        };
        let track = DipRect::new(10.0, 28.0, 80.0, 4.0).to_d2d();
        for dark in [true, false] {
            for (ratio, left, right) in [(0.0, false, false), (0.5, true, false), (1.0, true, true)] {
                canvas.rt.BindDC(WinHdc(canvas.mem_dc as _), &surface).unwrap();
                canvas.rt.BeginDraw();
                canvas.rt.Clear(Some(&rgba(0, 0.0)));
                let gauge = Gauge::activity(Activity::Download(1), ratio, 0x0A84FF, dark);
                gauge.paint(&canvas.rt, &canvas.brush, Some(&card), track, 1.0);
                canvas.draw_ring(122.0, 20.0, 12.0, 4.0, Some(ratio * 100.0), gauge.tip(), 1.0);
                canvas.rt.EndDraw(None, None).unwrap();
                let pixels = std::slice::from_raw_parts(canvas.bits.cast::<u32>(), 144 * 40);
                let alpha = |column: usize, row: usize| pixels[row * 144 + column] >> 24;
                assert_eq!(alpha(24, 15) > 0, left);
                assert_eq!(alpha(76, 15) > 0, right);
                assert_eq!(alpha(24, 30) > 160, left);
                assert_eq!(alpha(76, 30) > 160, right);
                assert_eq!(alpha(134, 20) > 160, left);
                assert_eq!(alpha(110, 20) > 160, right);
                if left { assert_ne!(pixels[30 * 144 + 16], pixels[30 * 144 + 40]); }
            }
        }
    }
}

fn rgba(rgb: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

fn lighten_rgb(rgb: u32, amount: f32) -> u32 {
    let t = amount.clamp(0.0, 1.0);
    let r = ((rgb >> 16) & 0xFF) as f32;
    let g = ((rgb >> 8) & 0xFF) as f32;
    let b = (rgb & 0xFF) as f32;
    let nr = (r + (255.0 - r) * t).round().clamp(0.0, 255.0) as u32;
    let ng = (g + (255.0 - g) * t).round().clamp(0.0, 255.0) as u32;
    let nb = (b + (255.0 - b) * t).round().clamp(0.0, 255.0) as u32;
    (nr << 16) | (ng << 8) | nb
}

#[inline]
fn approx_half_erfc(x: f32) -> f32 {
    if x <= -4.5 {
        return 1.0;
    }
    if x >= 4.5 {
        return 0.0;
    }
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let poly = t
        * (0.254829592
            + t * (-0.284496736
                + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    let erfc_pos = poly * (-ax * ax).exp();
    if x >= 0.0 {
        0.5 * erfc_pos
    } else {
        1.0 - 0.5 * erfc_pos
    }
}

#[inline]
fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hx;
    let qy = (py - cy).abs() - hy;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Continuous analytical Gaussian shadow alpha (zero discrete outlines or banding).
pub(super) fn smooth_shadow_alpha(
    x_dip: f32,
    y_dip: f32,
    card_x: f32,
    card_y: f32,
    card_w: f32,
    card_h: f32,
    radius: f32,
    strength: f32,
    expand_t: f32,
) -> f32 {
    let t = expand_t.clamp(0.0, 1.0);
    let shrink_x = 1.2;
    let shrink_y = 0.8;
    let sw = (card_w - shrink_x * 2.0).max(6.0);
    let sh = (card_h - shrink_y * 2.0).max(4.0);
    let sr = (radius - 0.6).clamp(1.5, sw.min(sh) * 0.5);
    let cx = card_x + card_w * 0.5;
    let hx = (sw * 0.5 - sr).max(0.0);
    let hy = (sh * 0.5 - sr).max(0.0);

    let dy1 = 1.2 + 0.8 * t;
    let sd1 = rounded_rect_sdf(x_dip, y_dip, cx, card_y + card_h * 0.5 + dy1, hx, hy, sr);
    let sigma1 = 2.0;
    let a1 = (0.19 * strength) * approx_half_erfc(sd1 / (1.4142135 * sigma1));

    let dy2 = 3.0 + 2.2 * t;
    let sd2 = rounded_rect_sdf(x_dip, y_dip, cx, card_y + card_h * 0.5 + dy2, hx, hy, sr);
    let sigma2 = 4.6 + 0.8 * t;
    let a2 = (0.14 * strength) * approx_half_erfc(sd2 / (1.4142135 * sigma2));

    (1.0 - (1.0 - a1.clamp(0.0, 1.0)) * (1.0 - a2.clamp(0.0, 1.0))).clamp(0.0, 1.0)
}

/// Composites a continuous Gaussian drop shadow behind an already-drawn premultiplied BGRA surface (`DST_OVER`).
pub(super) unsafe fn composite_smooth_shadow(
    bits: *mut u8,
    px_w: i32,
    px_h: i32,
    scale: f32,
    card_x: f32,
    card_y: f32,
    card_w: f32,
    card_h: f32,
    radius: f32,
    strength: f32,
    expand_t: f32,
    attached_top: bool,
) {
    if bits.is_null() || px_w <= 0 || px_h <= 0 || scale <= 0.0 || strength <= 0.0 {
        return;
    }
    let inv_scale = 1.0 / scale;
    let w_usize = px_w as usize;
    let h_usize = px_h as usize;
    let buf = std::slice::from_raw_parts_mut(bits, w_usize * h_usize * 4);
    let fade_px = 2.5 * scale;
    for y in 0..h_usize {
        let y_f = y as f32 + 0.5;
        let edge_y = (y_f / fade_px).min((px_h as f32 - y_f) / fade_px).clamp(0.0, 1.0);
        if edge_y <= 0.0 {
            continue;
        }
        let y_dip = y_f * inv_scale;
        let top_gate = if attached_top {
            ((y_dip - card_y) / 4.0).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if top_gate <= 0.0 {
            continue;
        }
        let row_off = y * w_usize * 4;
        for x in 0..w_usize {
            let off = row_off + x * 4;
            let fg_a = buf[off + 3];
            if fg_a == 255 {
                continue;
            }
            let x_f = x as f32 + 0.5;
            let edge_x = (x_f / fade_px).min((px_w as f32 - x_f) / fade_px).clamp(0.0, 1.0);
            let edge = edge_x.min(edge_y);
            if edge <= 0.0 {
                continue;
            }
            let s_a = smooth_shadow_alpha(
                x_f * inv_scale,
                y_dip,
                card_x,
                card_y,
                card_w,
                card_h,
                radius,
                strength,
                expand_t,
            ) * edge
                * top_gate;
            if s_a <= 0.0015 {
                continue;
            }
            let fg_af = fg_a as f32 / 255.0;
            let out_a = (fg_af + s_a * (1.0 - fg_af)).clamp(0.0, 1.0);
            buf[off + 3] = (out_a * 255.0).round() as u8;
        }
    }
}

/// Builds a Lume-style top-attached notch path with concave top shoulders and smooth lower corners.
unsafe fn notch_path(
    d2d: &ID2D1Factory,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) -> Result<ID2D1PathGeometry> {
    let path = d2d.CreatePathGeometry()?;
    let sink = path.Open()?;
    let shoulder = (h * 0.28).min(10.0).min(PAD_X - 3.0).max(3.0);
    let lower_r = r.clamp(6.0, (w * 0.45).min((h - shoulder).max(4.0)));
    const STEPS: usize = 10;

    sink.BeginFigure(
        Vector2 {
            X: x - shoulder,
            Y: y,
        },
        D2D1_FIGURE_BEGIN_FILLED,
    );
    // Flat top edge flush with the screen top
    sink.AddLine(Vector2 {
        X: x + w + shoulder,
        Y: y,
    });
    // Concave top-right shoulder: center at (x + w + shoulder, y + shoulder)
    for i in 1..=STEPS {
        let a = -std::f32::consts::FRAC_PI_2 - (i as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        sink.AddLine(Vector2 {
            X: x + w + shoulder + shoulder * a.cos(),
            Y: y + shoulder + shoulder * a.sin(),
        });
    }
    // Right vertical side down to lower-right corner
    sink.AddLine(Vector2 {
        X: x + w,
        Y: y + h - lower_r,
    });
    // Convex bottom-right corner
    for i in 1..=STEPS {
        let a = (i as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        sink.AddLine(Vector2 {
            X: x + w - lower_r + lower_r * a.cos(),
            Y: y + h - lower_r + lower_r * a.sin(),
        });
    }
    // Bottom edge to bottom-left corner
    sink.AddLine(Vector2 {
        X: x + lower_r,
        Y: y + h,
    });
    // Convex bottom-left corner
    for i in 1..=STEPS {
        let a = std::f32::consts::FRAC_PI_2 + (i as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        sink.AddLine(Vector2 {
            X: x + lower_r + lower_r * a.cos(),
            Y: y + h - lower_r + lower_r * a.sin(),
        });
    }
    // Left vertical side up to left shoulder
    sink.AddLine(Vector2 {
        X: x,
        Y: y + shoulder,
    });
    // Concave top-left shoulder: center at (x - shoulder, y + shoulder)
    for i in 1..=STEPS {
        let a = -(i as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        sink.AddLine(Vector2 {
            X: x - shoulder + shoulder * a.cos(),
            Y: y + shoulder + shoulder * a.sin(),
        });
    }
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close()?;
    Ok(path)
}

/// Builds an anti-aliased continuous-curvature superellipse (`L_n`) path.
unsafe fn superellipse_path(
    d2d: &ID2D1Factory,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    n: f32,
) -> Result<ID2D1PathGeometry> {
    let path = d2d.CreatePathGeometry()?;
    let sink = path.Open()?;
    let r = r.clamp(1.0, w.min(h) * 0.5);
    let exp = 2.0 / n.max(2.0);
    const STEPS: usize = 12;

    let corner_pt = |cx: f32, cy: f32, sx: f32, sy: f32, theta: f32| -> Vector2 {
        let c = theta.cos().abs().powf(exp);
        let s = theta.sin().abs().powf(exp);
        Vector2 {
            X: cx + sx * r * c,
            Y: cy + sy * r * s,
        }
    };

    // Start top-left corner at left edge (theta = PI/2 -> cos=0, sin=1 -> (x, y+r))
    let start = Vector2 { X: x, Y: y + r };
    sink.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);

    // Top-left quadrant: theta from 0 to PI/2 mapped so x goes x -> x+r, y goes y+r -> y
    for i in 1..=STEPS {
        let t = (i as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        sink.AddLine(corner_pt(x + r, y + r, -1.0, -1.0, t));
    }
    // Top edge to top-right
    sink.AddLine(Vector2 {
        X: x + w - r,
        Y: y,
    });
    for i in 1..=STEPS {
        let t = ((STEPS - i) as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        sink.AddLine(corner_pt(x + w - r, y + r, 1.0, -1.0, t));
    }
    // Right edge to bottom-right
    sink.AddLine(Vector2 {
        X: x + w,
        Y: y + h - r,
    });
    for i in 1..=STEPS {
        let t = (i as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        sink.AddLine(corner_pt(x + w - r, y + h - r, 1.0, 1.0, t));
    }
    // Bottom edge to bottom-left
    sink.AddLine(Vector2 {
        X: x + r,
        Y: y + h,
    });
    for i in 1..=STEPS {
        let t = ((STEPS - i) as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        sink.AddLine(corner_pt(x + r, y + h - r, -1.0, 1.0, t));
    }
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close()?;
    Ok(path)
}
