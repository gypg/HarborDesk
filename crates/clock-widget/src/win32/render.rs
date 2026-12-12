//! GDI draws the full catalogs. Native DWM blur is optional; the glass fallback is always drawn.
use super::*;
use crate::scene::{self, Primitive, Stamp};
use std::collections::HashMap;
thread_local! {static CACHE:RefCell<HashMap<String,HFONT>>=RefCell::new(HashMap::new());}
pub fn clear_fonts() {
    CACHE.with(|c| {
        for (_, f) in c.borrow_mut().drain() {
            unsafe {
                DeleteObject(f);
            }
        }
    });
}
fn cached(scale: f32, size: f32, face: &str, weight: i32, italic: bool) -> HFONT {
    let key = format!("{scale:.4}:{size:.3}:{face}:{weight}:{italic}");
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        *c.entry(key).or_insert_with(|| unsafe {
            CreateFontW(
                -(size * scale).round().max(1.) as i32,
                0,
                0,
                0,
                weight,
                italic as u32,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_SWISS) as u32,
                wide(face).as_ptr(),
            )
        })
    })
}
fn colorref(rgb: u32) -> u32 {
    (rgb >> 16) & 255 | rgb & 0xff00 | (rgb & 255) << 16
}
fn zone() -> String {
    unsafe {
        let mut t: windows_sys::Win32::System::Time::TIME_ZONE_INFORMATION = zeroed();
        let id = windows_sys::Win32::System::Time::GetTimeZoneInformation(&mut t);
        let v = if id == 2 {
            &t.DaylightName
        } else {
            &t.StandardName
        };
        let n = v.iter().position(|&x| x == 0).unwrap_or(v.len());
        let s = String::from_utf16_lossy(&v[..n]);
        if s.is_empty() {
            "本地时间".into()
        } else {
            s
        }
    }
}
#[repr(C)]
struct Blur {
    flags: u32,
    enable: i32,
    region: HRGN,
    transition: i32,
}
#[link(name = "dwmapi")]
extern "system" {
    fn DwmEnableBlurBehindWindow(hwnd: HWND, blur: *const Blur) -> i32;
}
pub fn apply_material(hwnd: HWND) {
    let material = with(|w| w.appearance.active().material).unwrap_or(Material::None);
    let blur = Blur {
        flags: 1,
        enable: (material != Material::None) as i32,
        region: 0,
        transition: 0,
    };
    let hr = unsafe { DwmEnableBlurBehindWindow(hwnd, &blur) };
    with(|w| {
        w.material_status = if material == Material::None {
            "无材质".into()
        } else if hr < 0 {
            format!("{:?} · 标准材质回退", material)
        } else {
            format!("{:?} · 标准玻璃底板", material)
        }
    });
}
pub unsafe fn clock(dc: HDC, hwnd: HWND, dpi: f32) {
    let Some((prefs, status)) = with(|w| (w.appearance.clone(), w.material_status.clone())) else {
        return;
    };
    let p = prefs.active();
    let style = prefs.style.shown();
    let [w, h] = prefs.clock_size();
    let width = base_size()[0];
    let left = (width - w) / 2;
    let top = 10;
    let unit = dpi * p.scale as f32 / 100. * if p.legacy_size { 0.8 } else { 1. };
    let stamp = super::TEST_STAMP.with(|v| v.get()).unwrap_or_else(|| {
        let mut t: SYSTEMTIME = zeroed();
        GetLocalTime(&mut t);
        Stamp {
            year: t.wYear,
            month: t.wMonth,
            day: t.wDay,
            hour: t.wHour,
            minute: t.wMinute,
            second: t.wSecond,
        }
    });
    let ox = px(left, dpi);
    let oy = px(top, dpi);
    let cw = px(w, dpi);
    let ch = px(h, dpi);
    let save = SaveDC(dc);
    IntersectClipRect(dc, ox, oy, ox + cw, oy + ch);
    // No material means no card surface: the panel's existing system background shows through.
    let bg = if p.material == Material::None {
        let c = GetSysColor(COLOR_WINDOW);
        (c & 255) << 16 | c & 0xff00 | (c >> 16) & 255
    } else {
        scene::background(p.material, h / 2, h)
    };
    if p.material != Material::None {
        for y in 0..ch {
            let brush = CreateSolidBrush(colorref(scene::background(p.material, y, ch)));
            let r = RECT {
                left: ox,
                top: oy + y,
                right: ox + cw,
                bottom: oy + y + 1,
            };
            FillRect(dc, &r, brush);
            DeleteObject(brush);
        }
    }
    let ink = if !p.custom_color && p.material == Material::None {
        bg ^ 0xffffff
    } else {
        p.rgb()
    };
    let alpha = p.opacity();
    let rgb = |opacity: u8, red: bool| {
        colorref(scene::blend(
            if red { 0xff453b } else { ink },
            bg,
            ((alpha as u32 * opacity as u32 + 127) / 255) as u8,
        ))
    };
    for v in scene::build(style, p, stamp, &zone())
        .into_iter()
        .filter(|_| alpha != 0)
    {
        match v {
            Primitive::Text {
                value,
                x,
                y,
                w,
                h,
                size,
                face,
                weight,
                opacity,
                left,
                italic,
            } => {
                let mut f = cached(unit, size, &face, weight, italic);
                let measured = SelectObject(dc, f);
                let mut extent: SIZE = zeroed();
                let value16 = wide(&value);
                GetTextExtentPoint32W(dc, value16.as_ptr(), value16.len() as i32 - 1, &mut extent);
                SelectObject(dc, measured);
                let fit = ((w * unit) / extent.cx.max(1) as f32)
                    .min((h * unit) / extent.cy.max(1) as f32)
                    .min(1.);
                if fit < 0.999 {
                    f = cached(unit, size * fit, &face, weight, italic);
                }

                let flags = DT_SINGLELINE
                    | DT_VCENTER
                    | DT_END_ELLIPSIS
                    | if left { DT_LEFT } else { DT_CENTER };
                let area = TextBox {
                    x: ox + (x * unit).round() as i32,
                    y: oy + (y * unit).round() as i32,
                    w: (w * unit).round() as i32,
                    h: (h * unit).round() as i32,
                };
                if p.text_shadow {
                    draw_text(
                        dc,
                        f,
                        colorref(scene::blend(0, bg, alpha / 2)),
                        &value,
                        TextBox {
                            x: area.x + px(1, dpi),
                            y: area.y + px(1, dpi),
                            ..area
                        },
                        flags,
                    );
                }
                draw_text(dc, f, rgb(opacity, false), &value, area, flags);
            }
            Primitive::Line {
                a,
                b,
                width,
                opacity,
                red,
            } => {
                let pen = CreatePen(
                    PS_SOLID,
                    (width * unit).round().max(1.) as i32,
                    rgb(opacity, red),
                );
                let old = SelectObject(dc, pen);
                MoveToEx(
                    dc,
                    ox + (a.0 * unit).round() as i32,
                    oy + (a.1 * unit).round() as i32,
                    std::ptr::null_mut(),
                );
                LineTo(
                    dc,
                    ox + (b.0 * unit).round() as i32,
                    oy + (b.1 * unit).round() as i32,
                );
                SelectObject(dc, old);
                DeleteObject(pen);
            }
            Primitive::Circle {
                center,
                radius,
                width,
                opacity,
            } => {
                let pen = CreatePen(
                    PS_SOLID,
                    (width * unit).round().max(1.) as i32,
                    rgb(opacity, false),
                );
                let oldp = SelectObject(dc, pen);
                let oldb = SelectObject(dc, GetStockObject(NULL_BRUSH));
                Ellipse(
                    dc,
                    ox + ((center.0 - radius) * unit).round() as i32,
                    oy + ((center.1 - radius) * unit).round() as i32,
                    ox + ((center.0 + radius) * unit).round() as i32,
                    oy + ((center.1 + radius) * unit).round() as i32,
                );
                SelectObject(dc, oldp);
                SelectObject(dc, oldb);
                DeleteObject(pen);
            }
            Primitive::Box {
                x,
                y,
                w,
                h,
                radius,
                opacity,
            } => {
                let brush = CreateSolidBrush(rgb(opacity, false));
                let pen = GetStockObject(NULL_PEN);
                let oldb = SelectObject(dc, brush);
                let oldp = SelectObject(dc, pen);
                RoundRect(
                    dc,
                    ox + (x * unit).round() as i32,
                    oy + (y * unit).round() as i32,
                    ox + ((x + w) * unit).round() as i32,
                    oy + ((y + h) * unit).round() as i32,
                    (radius * unit).round() as i32,
                    (radius * unit).round() as i32,
                );
                SelectObject(dc, oldb);
                SelectObject(dc, oldp);
                DeleteObject(brush);
            }
        }
    }
    RestoreDC(dc, save);
    draw_text(
        dc,
        font(2),
        GetSysColor(COLOR_GRAYTEXT),
        &format!("{} · {}% · {}", prefs.style.name(), p.scale, status),
        TextBox {
            x: px(PAD, dpi),
            y: px(timer_top() - 2, dpi),
            w: px(width - 2 * PAD, dpi),
            h: px(18, dpi),
        },
        DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    let _ = hwnd;
}
