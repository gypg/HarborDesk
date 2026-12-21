//! Per-HWND material hosts. Native controls keep their HWNDs, accessible names,
//! keyboard routing and edit buffers while the panel material changes.
pub mod runtime;
mod wallpaper;
use crate::{
    optics::{self, Image},
    Bounds, Kind, Material, Preferences, Store,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    mem::{size_of, zeroed},
    path::Path,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        Controls::Dialogs::*,
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::*,
    },
};
pub const MATERIAL_FIRST: u32 = 0x6000;
pub const TEXT_COLOR: u32 = 0x6010;
pub const HIGHLIGHT_COLOR: u32 = 0x6011;
pub const PANEL_COLOR: u32 = 0x6012;
pub const RESET: u32 = 0x6013;
pub const REFRESH: u32 = 0x6014;
pub const DISABLE: u32 = 0x6015;
const INFO: u32 = 0x6016;
/// Graceful host shutdown preserves enabled, unlike a user Close action.
pub const SHUTDOWN_MESSAGE: u32 = WM_APP + 0x42;
const KEY: u32 = 0x010203;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backend {
    WallpaperLiquid,
    WallpaperFrost,
    Solid,
    Transparent,
    TransparentFallback,
    HighContrast,
}
impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Self::WallpaperLiquid => "静态壁纸 · Rust 折射/色散",
            Self::WallpaperFrost => "静态壁纸 · Rust 双向模糊",
            Self::Solid => "GDI 实心",
            Self::Transparent => "原生色键透明",
            Self::TransparentFallback => "壁纸不可用 · 透明回退",
            Self::HighContrast => "系统高对比度",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub preferences: Preferences,
    pub profile: usize,
    pub backend: Backend,
    pub notice: String,
    pub writable: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub text: u32,
    pub highlight: u32,
    pub highlight_text: u32,
    pub muted: u32,
}
#[derive(Clone)]
enum Source {
    System(Option<wallpaper::Wallpaper>),
    Fixture(Image),
    Unavailable,
}
struct Host {
    store: Option<Store>,
    prefs: Preferences,
    profile: usize,
    memory: bool,
    notice: String,
    backend: Backend,
    source: Source,
    frame: Option<(RECT, Image)>,
    fail_apply: bool,
}
thread_local! {static HOSTS:RefCell<HashMap<HWND,Host>>=RefCell::new(HashMap::new());}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn colorref(rgb: u32) -> u32 {
    (rgb & 255) << 16 | (rgb & 0xff00) | (rgb >> 16 & 255)
}
fn rgb(color: u32) -> u32 {
    colorref(color)
}
fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOSTS.with(|h| h.borrow_mut().get_mut(&hwnd).map(f))
}
// Win32 setters can synchronously dispatch messages. Retire the TLS entry
// before calling them so nested WndProc calls cannot borrow this host again.
fn outside<R>(hwnd: HWND, f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    let mut host = HOSTS.with(|h| h.borrow_mut().remove(&hwnd))?;
    let value = f(&mut host);
    if unsafe { IsWindow(hwnd) } != 0 {
        HOSTS.with(|h| h.borrow_mut().insert(hwnd, host));
    }
    Some(value)
}
pub fn snapshot(hwnd: HWND) -> Option<Snapshot> {
    with(hwnd, |h| Snapshot {
        preferences: h.prefs.clone(),
        profile: h.profile,
        backend: h.backend,
        notice: h.notice.clone(),
        writable: h.store.is_some() || h.memory,
    })
}
pub fn append_menu(root: HMENU) -> Result<(), String> {
    unsafe {
        let pop = CreatePopupMenu();
        if pop == 0 {
            return Err("创建公共样式菜单失败".into());
        }
        let entries = [
            (TEXT_COLOR, "文字颜色…"),
            (HIGHLIGHT_COLOR, "强调颜色…"),
            (PANEL_COLOR, "面板颜色…（切换实心）"),
            (RESET, "重置当前外观"),
            (REFRESH, "刷新壁纸材质"),
            (DISABLE, "关闭组件（禁用恢复）"),
            (INFO, "材质后端"),
        ];
        let ok = Material::ALL.into_iter().enumerate().all(|(i, m)| {
            AppendMenuW(
                pop,
                MF_STRING,
                (MATERIAL_FIRST + i as u32) as usize,
                wide(m.label()).as_ptr(),
            ) != 0
        }) && AppendMenuW(pop, MF_SEPARATOR, 0, null()) != 0
            && entries.into_iter().all(|(id, label)| {
                AppendMenuW(pop, MF_STRING, id as usize, wide(label).as_ptr()) != 0
            })
            && AppendMenuW(root, MF_POPUP, pop as usize, wide("公共样式(&S)").as_ptr()) != 0;
        if !ok {
            DestroyMenu(pop);
            return Err("写入公共样式菜单失败".into());
        }
        Ok(())
    }
}
fn host(kind: Kind, profile: usize, store: Result<Store, String>, memory: bool) -> Host {
    let (store, prefs, notice) = match store {
        Ok(s) => {
            let p = s.preferences().clone();
            (Some(s), p, String::new())
        }
        Err(e) => (None, Preferences::defaults(kind), e),
    };
    Host {
        store,
        prefs,
        profile: profile.min(kind.profiles() - 1),
        memory,
        notice,
        backend: Backend::TransparentFallback,
        source: Source::System(None),
        frame: None,
        fail_apply: false,
    }
}
pub fn attach_default(hwnd: HWND, kind: Kind, profile: usize) -> Result<(), String> {
    attach_host(hwnd, host(kind, profile, Store::open_default(kind), false))
}
/// Explicit private path for embedders and hidden QA. No global profile changes.
pub fn attach_in(hwnd: HWND, kind: Kind, profile: usize, dir: &Path) -> Result<(), String> {
    attach_host(hwnd, host(kind, profile, Store::open_in(dir, kind), false))
}
pub fn attach_memory(hwnd: HWND, kind: Kind, profile: usize) -> Result<(), String> {
    let mut h = host(kind, profile, Err(String::new()), true);
    h.source = Source::Fixture(fixture());
    attach_host(hwnd, h)
}
fn attach_host(hwnd: HWND, mut h: Host) -> Result<(), String> {
    if unsafe { IsWindow(hwnd) } == 0 {
        return Err("样式目标窗口无效".into());
    }
    let placed = h.prefs.placed;
    let bounds = h.prefs.bounds;
    prepare(hwnd, &mut h)?;
    HOSTS.with(|hosts| hosts.borrow_mut().insert(hwnd, h));
    if placed {
        if let Err(e) = restore_bounds(hwnd, bounds) {
            with(hwnd, |h| h.notice = format!("样式位置回退：{e}"));
        }
    }
    sync_menu(hwnd);
    Ok(())
}
fn capture(hwnd: HWND) -> Result<Bounds, String> {
    let mut r: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return Err("读取样式窗口边界失败".into());
    }
    let b = Bounds {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
        dpi: unsafe { GetDpiForWindow(hwnd) }.max(96),
    };
    b.validate()?;
    Ok(b)
}
fn restore_bounds(hwnd: HWND, b: Bounds) -> Result<(), String> {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        let k = dpi as f64 / b.dpi as f64;
        let monitor = MonitorFromPoint(POINT { x: b.x, y: b.y }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err("读取样式显示器工作区失败".into());
        }
        let area = info.rcWork;
        let w = ((b.width as f64 * k).round() as i32).clamp(1, (area.right - area.left).max(1));
        let h = ((b.height as f64 * k).round() as i32).clamp(1, (area.bottom - area.top).max(1));
        if SetWindowPos(
            hwnd,
            0,
            b.x.clamp(area.left, area.right - w),
            b.y.clamp(area.top, area.bottom - h),
            w,
            h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        ) == 0
        {
            return Err("恢复样式窗口失败".into());
        }
        Ok(())
    }
}
pub fn activate(hwnd: HWND) -> Result<(), String> {
    let bounds = capture(hwnd)?;
    edit(hwnd, |p| {
        p.enabled = true;
        p.placed = true;
        p.bounds = bounds;
    })
}
pub fn remember_bounds(hwnd: HWND) -> Result<(), String> {
    let bounds = capture(hwnd)?;
    edit(hwnd, |p| {
        p.placed = true;
        p.bounds = bounds;
    })
}
pub fn set_profile(hwnd: HWND, profile: usize) -> Result<(), String> {
    let result = outside(hwnd, |h| {
        if profile >= h.prefs.kind.profiles() {
            return Err("主题外观槽越界".into());
        }
        let old = h.profile;
        h.profile = profile;
        if let Err(e) = prepare(hwnd, h) {
            h.profile = old;
            let _ = prepare(hwnd, h);
            return Err(e);
        }
        Ok(())
    })
    .unwrap_or(Ok(()));
    sync_menu(hwnd);
    redraw(hwnd);
    result
}
fn edit(hwnd: HWND, f: impl FnOnce(&mut Preferences)) -> Result<(), String> {
    if runtime::is_attached(hwnd) {
        return runtime::edit(hwnd, f);
    }
    let result = outside(hwnd, |h| {
        if h.store.is_none() && !h.memory {
            return Err(if h.notice.is_empty() {
                "公共样式配置为只读".into()
            } else {
                h.notice.clone()
            });
        }
        let old = h.prefs.clone();
        let old_backend = h.backend;
        let old_frame = h.frame.clone();
        f(&mut h.prefs);
        if let Err(e) = h.prefs.validate(h.prefs.kind) {
            h.prefs = old;
            return Err(e);
        }
        if let Err(e) = prepare(hwnd, h) {
            h.prefs = old;
            let _ = prepare(hwnd, h);
            h.frame = old_frame;
            h.backend = old_backend;
            return Err(e);
        }
        if let Some(store) = h.store.as_mut() {
            if let Err(e) = store.save(&h.prefs) {
                h.prefs = old;
                let rollback = prepare(hwnd, h);
                h.frame = old_frame;
                h.backend = old_backend;
                return Err(if let Err(r) = rollback {
                    format!("样式未保存：{e}；外观回退失败：{r}")
                } else {
                    format!("样式未保存：{e}")
                });
            }
        }
        h.notice.clear();
        Ok(())
    })
    .unwrap_or(Ok(()));
    if let Err(e) = &result {
        with(hwnd, |h| h.notice = e.clone());
    }
    sync_menu(hwnd);
    redraw(hwnd);
    result
}
/// Transactional direct choice, also used by hidden control tests.
pub fn select_material(hwnd: HWND, material: Material) -> Result<(), String> {
    let profile = snapshot(hwnd).map_or(0, |s| s.profile);
    edit(hwnd, |p| p.appearances[profile].material = material)
}
pub fn select_color(hwnd: HWND, command: u32, value: u32) -> Result<(), String> {
    if value > 0xffffff {
        return Err("颜色值越界".into());
    }
    if !matches!(command, TEXT_COLOR | HIGHLIGHT_COLOR | PANEL_COLOR) {
        return Err("未知颜色操作".into());
    }
    let profile = snapshot(hwnd).map_or(0, |s| s.profile);
    edit(hwnd, |p| {
        let a = &mut p.appearances[profile];
        match command {
            TEXT_COLOR => a.text_color = value,
            HIGHLIGHT_COLOR => a.highlight_color = value,
            PANEL_COLOR => *a = a.with_panel(value),
            _ => {}
        }
    })
}
fn high_contrast() -> bool {
    let mut hc: HIGHCONTRASTW = unsafe { zeroed() };
    hc.cbSize = size_of::<HIGHCONTRASTW>() as u32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        ) != 0
            && hc.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}
fn prepare(hwnd: HWND, h: &mut Host) -> Result<(), String> {
    if std::mem::take(&mut h.fail_apply) {
        return Err("注入的原生材质应用失败".into());
    }
    let material = h.prefs.appearances[h.profile].material;
    h.frame = None;
    h.backend = if high_contrast() {
        Backend::HighContrast
    } else {
        match material {
            Material::Solid => Backend::Solid,
            Material::None => Backend::Transparent,
            Material::LiquidGlass | Material::FrostedGlass => {
                if let Source::System(source) = &mut h.source {
                    if source.is_none() {
                        *source = wallpaper::Wallpaper::load().ok();
                    }
                }
                if matches!(h.source, Source::System(None) | Source::Unavailable) {
                    Backend::TransparentFallback
                } else if material == Material::LiquidGlass {
                    Backend::WallpaperLiquid
                } else {
                    Backend::WallpaperFrost
                }
            }
        }
    };
    let transparent = matches!(
        h.backend,
        Backend::Transparent | Backend::TransparentFallback
    );
    unsafe {
        let old = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = if transparent {
            old | WS_EX_LAYERED as isize
        } else {
            old & !(WS_EX_LAYERED as isize)
        };
        SetLastError(0);
        let prior = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        if prior == 0 && GetLastError() != 0 {
            return Err(format!(
                "设置原生透明样式失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        if transparent && SetLayeredWindowAttributes(hwnd, colorref(KEY), 255, LWA_COLORKEY) == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, old);
            return Err("设置原生色键失败".into());
        }
    }
    let appearance = h.prefs.appearances[h.profile];
    let panel_bg = colorref(appearance.panel_color);
    let text_fg = colorref(appearance.text_color);
    let accent = colorref(appearance.highlight_color);
    let luma = ((appearance.panel_color >> 16 & 255) * 299
        + (appearance.panel_color >> 8 & 255) * 587
        + (appearance.panel_color & 255) * 114)
        / 1000;
    let hc = h.backend == Backend::HighContrast;
    let palette = if hc {
        harbor_app_preferences::runtime::resolve_theme_palette(
            harbor_app_preferences::Theme::System,
        )
    } else {
        harbor_app_preferences::UiThemePalette {
            background: panel_bg,
            surface: panel_bg,
            foreground: text_fg,
            muted: colorref((appearance.text_color & 0xfefefe) >> 1 | 0x404040),
            accent,
            dark: luma < 128,
            high_contrast: false,
        }
    };
    let opts = harbor_app_preferences::ui_kit::SkinOptions {
        control_bg: if transparent {
            Some(colorref(KEY))
        } else {
            Some(panel_bg)
        },
        ..Default::default()
    };
    harbor_app_preferences::ui_kit::skin_window(hwnd, palette, &opts);
    Ok(())
}
fn redraw(hwnd: HWND) {
    unsafe {
        RedrawWindow(
            hwnd,
            null(),
            0,
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE,
        );
    }
}
pub fn palette(hwnd: HWND) -> Option<Palette> {
    with(hwnd, |h| {
        let a = h.prefs.appearances[h.profile];
        unsafe {
            if h.backend == Backend::HighContrast {
                Palette {
                    text: GetSysColor(COLOR_WINDOWTEXT),
                    highlight: GetSysColor(COLOR_HIGHLIGHT),
                    highlight_text: GetSysColor(COLOR_HIGHLIGHTTEXT),
                    muted: GetSysColor(COLOR_GRAYTEXT),
                }
            } else {
                let highlight = a.highlight_color;
                let brightness = ((highlight >> 16 & 255) * 299
                    + (highlight >> 8 & 255) * 587
                    + (highlight & 255) * 114)
                    / 1000;
                Palette {
                    text: colorref(a.text_color),
                    highlight: colorref(highlight),
                    highlight_text: if brightness > 150 { 0 } else { 0xffffff },
                    muted: colorref((a.text_color & 0xfefefe) >> 1 | 0x404040),
                }
            }
        }
    })
}
fn frame(hwnd: HWND, h: &mut Host) -> Result<(), String> {
    if !matches!(
        h.backend,
        Backend::WallpaperLiquid | Backend::WallpaperFrost
    ) {
        return Ok(());
    }
    let mut client: RECT = unsafe { zeroed() };
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    let mut origin = POINT { x: 0, y: 0 };
    unsafe {
        ClientToScreen(hwnd, &mut origin);
    }
    let rect = RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + client.right,
        bottom: origin.y + client.bottom,
    };
    if h.frame.as_ref().is_some_and(|(r, _)| {
        (r.left, r.top, r.right, r.bottom) == (rect.left, rect.top, rect.right, rect.bottom)
    }) {
        return Ok(());
    }
    let w = client.right.clamp(1, 384) as usize;
    let hgt = client.bottom.clamp(1, 284) as usize;
    let bg = match &h.source {
        Source::System(Some(s)) => s.crop(rect, w, hgt)?,
        Source::Fixture(s) => {
            let pixels = (0..w * hgt)
                .map(|i| {
                    s.sample(
                        (i % w) as f64 * s.width as f64 / w as f64,
                        (i / w) as f64 * s.height as f64 / hgt as f64,
                    )
                })
                .collect();
            Image::new(w, hgt, pixels)?
        }
        _ => return Err("材质背景不可用".into()),
    };
    h.frame = Some((rect, optics::render(&bg, h.prefs.appearances[h.profile])));
    Ok(())
}
/// Paint a parent or child DC at the correct parent-relative material origin.
/// The caller owns the DC and its clipping region.
pub fn paint(hwnd: HWND, child: HWND, dc: HDC) -> bool {
    with(hwnd, |h| unsafe {
        if dc == 0 {
            return false;
        }
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        let mut offset = POINT { x: 0, y: 0 };
        if child != hwnd && child != 0 {
            MapWindowPoints(child, hwnd, &mut offset, 1);
        }
        let result = if frame(hwnd, h).is_err() {
            false
        } else {
            if let Some((_, image)) = &h.frame {
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = image.width as i32;
                info.bmiHeader.biHeight = -(image.height as i32);
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                info.bmiHeader.biCompression = BI_RGB;
                StretchDIBits(
                    dc,
                    -offset.x,
                    -offset.y,
                    client.right,
                    client.bottom,
                    0,
                    0,
                    image.width as i32,
                    image.height as i32,
                    image.pixels.as_ptr().cast(),
                    &info,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                ) != GDI_ERROR as i32
            } else {
                let color = match h.backend {
                    Backend::Solid => colorref(h.prefs.appearances[h.profile].panel_color),
                    Backend::HighContrast => GetSysColor(COLOR_WINDOW),
                    _ => colorref(KEY),
                };
                let r = RECT {
                    left: -offset.x,
                    top: -offset.y,
                    right: client.right - offset.x,
                    bottom: client.bottom - offset.y,
                };
                SetDCBrushColor(dc, color);
                FillRect(dc, &r, GetStockObject(DC_BRUSH) as HBRUSH) != 0
            }
        };
        RestoreDC(dc, saved);
        result
    })
    .unwrap_or(false)
}
pub fn sync_menu(hwnd: HWND) {
    let Some(s) = snapshot(hwnd) else {
        return;
    };
    unsafe {
        let root = GetMenu(hwnd);
        let n = GetMenuItemCount(root);
        if n <= 0 {
            return;
        }
        let pop = GetSubMenu(root, n - 1);
        if pop == 0 {
            return;
        }
        for (i, m) in Material::ALL.into_iter().enumerate() {
            let id = MATERIAL_FIRST + i as u32;
            EnableMenuItem(
                pop,
                id,
                MF_BYCOMMAND | if s.writable { MF_ENABLED } else { MF_GRAYED },
            );
            CheckMenuItem(
                pop,
                id,
                MF_BYCOMMAND
                    | if s.preferences.appearances[s.profile].material == m {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
            );
        }
        for id in [TEXT_COLOR, HIGHLIGHT_COLOR, PANEL_COLOR, RESET] {
            EnableMenuItem(
                pop,
                id,
                MF_BYCOMMAND | if s.writable { MF_ENABLED } else { MF_GRAYED },
            );
        }
        let label = if s.notice.is_empty() {
            format!("后端：{}", s.backend.label())
        } else {
            format!("{} · {}", s.backend.label(), s.notice)
        };
        ModifyMenuW(
            pop,
            INFO,
            MF_BYCOMMAND | MF_STRING | MF_GRAYED,
            INFO as usize,
            wide(&label).as_ptr(),
        );
    }
}
fn choose_color(hwnd: HWND, id: u32) {
    let Some(s) = snapshot(hwnd) else {
        return;
    };
    let a = s.preferences.appearances[s.profile];
    let current = match id {
        TEXT_COLOR => a.text_color,
        HIGHLIGHT_COLOR => a.highlight_color,
        _ => a.panel_color,
    };
    let mut custom = [0u32; 16];
    let mut chooser: CHOOSECOLORW = unsafe { zeroed() };
    chooser.lStructSize = size_of::<CHOOSECOLORW>() as u32;
    chooser.hwndOwner = hwnd;
    chooser.rgbResult = colorref(current);
    chooser.lpCustColors = custom.as_mut_ptr();
    chooser.Flags = CC_RGBINIT | CC_FULLOPEN;
    if unsafe { ChooseColorW(&mut chooser) } != 0 {
        let _ = select_color(hwnd, id, rgb(chooser.rgbResult));
    }
}
pub fn handle_message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if snapshot(hwnd).is_none() {
        return None;
    }
    match msg {
        WM_COMMAND if (w >> 16) == 0 => {
            let id = (w & 0xffff) as u32;
            if (MATERIAL_FIRST..MATERIAL_FIRST + 4).contains(&id) {
                let _ = select_material(hwnd, Material::ALL[(id - MATERIAL_FIRST) as usize]);
                return Some(0);
            }
            match id {
                TEXT_COLOR | HIGHLIGHT_COLOR | PANEL_COLOR => {
                    choose_color(hwnd, id);
                    Some(0)
                }
                RESET => {
                    let s = snapshot(hwnd)?;
                    let defaults = Preferences::defaults(s.preferences.kind).appearances[s.profile];
                    let _ = edit(hwnd, |p| p.appearances[s.profile] = defaults);
                    Some(0)
                }
                REFRESH => {
                    outside(hwnd, |h| {
                        if matches!(h.source, Source::System(_)) {
                            h.source = Source::System(None);
                        }
                        let _ = prepare(hwnd, h);
                    });
                    sync_menu(hwnd);
                    redraw(hwnd);
                    Some(0)
                }
                DISABLE => {
                    unsafe {
                        SendMessageW(hwnd, WM_CLOSE, 0, 0);
                    };
                    Some(0)
                }
                _ => None,
            }
        }
        WM_ERASEBKGND => Some(1),
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { zeroed() };
            let dc = unsafe { BeginPaint(hwnd, &mut ps) };
            paint(hwnd, hwnd, dc);
            unsafe {
                EndPaint(hwnd, &ps);
            };
            Some(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => unsafe {
            let dc = w as HDC;
            let p = palette(hwnd)?;
            SetTextColor(dc, p.text);
            SetBkMode(dc, TRANSPARENT as i32);
            if msg == WM_CTLCOLORSTATIC || msg == WM_CTLCOLORBTN {
                paint(hwnd, l as HWND, dc);
                Some(GetStockObject(NULL_BRUSH))
            } else {
                let s = snapshot(hwnd)?;
                let color = if s.backend == Backend::HighContrast {
                    GetSysColor(COLOR_WINDOW)
                } else {
                    colorref(s.preferences.appearances[s.profile].panel_color)
                };
                SetBkColor(dc, color);
                SetDCBrushColor(dc, color);
                Some(GetStockObject(DC_BRUSH))
            }
        },
        WM_INITMENUPOPUP => {
            sync_menu(hwnd);
            None
        }
        WM_EXITSIZEMOVE => {
            if let Err(e) = remember_bounds(hwnd) {
                with(hwnd, |h| h.notice = e);
            }
            None
        }
        WM_SIZE | WM_MOVE => {
            with(hwnd, |h| h.frame = None);
            None
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_SYSCOLORCHANGE => {
            outside(hwnd, |h| {
                if matches!(h.source, Source::System(_)) {
                    h.source = Source::System(None);
                }
                let _ = prepare(hwnd, h);
            });
            redraw(hwnd);
            None
        }
        WM_CLOSE => {
            let s = snapshot(hwnd)?;
            if s.writable {
                if edit(hwnd, |p| p.enabled = false).is_err() {
                    return Some(0);
                }
            }
            None
        }
        SHUTDOWN_MESSAGE => {
            unsafe {
                DestroyWindow(hwnd);
            };
            Some(0)
        }
        WM_NCDESTROY => {
            let retired = HOSTS.with(|h| h.borrow_mut().remove(&hwnd));
            drop(retired);
            None
        }
        // The caller may forward this to DefWindowProc, which can re-enter.
        // Every RefCell access above ends before returning None.
        _ => None,
    }
}
/// Clean synthetic wallpaper used by hidden fixtures, independent of the desktop.
pub fn fixture() -> Image {
    Image::new(
        96,
        64,
        (0..96 * 64)
            .map(|i| {
                let x = i % 96;
                let y = i / 96;
                ((x as u32 * 255 / 95) << 16)
                    | ((y as u32 * 255 / 63) << 8)
                    | if (x / 8 + y / 8) % 2 == 0 { 220 } else { 30 }
            })
            .collect(),
    )
    .expect("bounded fixture")
}
#[doc(hidden)]
pub fn fixture_source(hwnd: HWND, available: bool) {
    outside(hwnd, |h| {
        h.source = if available {
            Source::Fixture(fixture())
        } else {
            Source::Unavailable
        };
        let _ = prepare(hwnd, h);
    });
    redraw(hwnd);
}
#[doc(hidden)]
pub fn fail_next_apply(hwnd: HWND) {
    with(hwnd, |h| h.fail_apply = true);
}
/// Draw the actual shared native paint path into a DIB and read it back.
pub fn readback(hwnd: HWND, width: usize, height: usize) -> Result<Image, String> {
    if width == 0 || height == 0 || width > 2048 || height > 2048 {
        return Err("材质读回尺寸无效".into());
    }
    unsafe {
        let dc = CreateCompatibleDC(0);
        if dc == 0 {
            return Err("创建材质读回 DC 失败".into());
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width as i32;
        info.bmiHeader.biHeight = -(height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bitmap == 0 {
            DeleteDC(dc);
            return Err("创建材质读回 DIB 失败".into());
        }
        let old = SelectObject(dc, bitmap);
        let ok = paint(hwnd, hwnd, dc);
        GdiFlush();
        let pixels = std::slice::from_raw_parts(bits as *const u32, width * height)
            .iter()
            .map(|p| p & 0xffffff)
            .collect();
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        if !ok {
            return Err("材质绘制读回失败".into());
        }
        Image::new(width, height, pixels)
    }
}
/// Shared native four-material experiment. Verifies actual DIB pixels, menu
/// state, color routing, transparent fallback and runtime-failure rollback.
pub fn verify_materials(hwnd: HWND, label: &str) -> Result<(), String> {
    let require = |v: bool, s: &str| {
        if v {
            Ok(())
        } else {
            Err(format!("{label}: {s}"))
        }
    };
    let mut images = Vec::new();
    for (i, m) in Material::ALL.into_iter().enumerate() {
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, (MATERIAL_FIRST + i as u32) as usize, 0);
        }
        let s = snapshot(hwnd).ok_or("材质自检宿主丢失")?;
        require(
            s.preferences.appearances[s.profile].material == m,
            "原生菜单未选择材质",
        )?;
        let menu = unsafe { GetSubMenu(GetMenu(hwnd), GetMenuItemCount(GetMenu(hwnd)) - 1) };
        require(
            unsafe { GetMenuState(menu, MATERIAL_FIRST + i as u32, MF_BYCOMMAND) } & MF_CHECKED
                != 0,
            "原生菜单未标记选择",
        )?;
        let image = readback(hwnd, 192, 128)?;
        if let Some(dir) = std::env::var_os("HARBOR_STYLE42_OUTPUT") {
            let path = std::path::PathBuf::from(dir);
            if path.is_absolute() {
                std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
                let mut bytes = format!("P6\n{} {}\n255\n", image.width, image.height).into_bytes();
                for p in &image.pixels {
                    bytes.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
                }
                std::fs::write(path.join(format!("{label}-material-{i}.ppm")), bytes)
                    .map_err(|e| e.to_string())?;
            }
        }
        images.push(image);
    }
    if !high_contrast() {
        for i in 0..4 {
            for j in i + 1..4 {
                require(
                    images[i].pixels != images[j].pixels,
                    "四材质实际绘制像素相同",
                )?;
            }
        }
    }
    select_color(hwnd, PANEL_COLOR, 0x345678)?;
    require(
        snapshot(hwnd)
            .is_some_and(|s| s.preferences.appearances[s.profile].material == Material::Solid),
        "面板颜色未切换实心",
    )?;
    if !high_contrast() {
        require(
            readback(hwnd, 192, 128)?
                .pixels
                .iter()
                .all(|p| *p == 0x345678),
            "实心 panelColor 像素不准确",
        )?;
    }
    select_color(hwnd, TEXT_COLOR, 0xfedcba)?;
    select_color(hwnd, HIGHLIGHT_COLOR, 0x557799)?;
    if !high_contrast() {
        require(
            palette(hwnd)
                .is_some_and(|p| p.text == colorref(0xfedcba) && p.highlight == colorref(0x557799)),
            "文字/强调颜色未进原生画笔",
        )?;
    }
    select_material(hwnd, Material::None)?;
    let before = snapshot(hwnd).ok_or("材质宿主丢失")?;
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    fail_next_apply(hwnd);
    require(
        select_material(hwnd, Material::Solid).is_err(),
        "原生材质故障未返回失败",
    )?;
    require(
        snapshot(hwnd)
            .is_some_and(|s| s.preferences == before.preferences && s.backend == before.backend),
        "原生材质故障未回退模型",
    )?;
    require(
        unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } == ex,
        "原生材质故障未回退窗口标志",
    )?;
    fixture_source(hwnd, false);
    select_material(hwnd, Material::LiquidGlass)?;
    require(
        snapshot(hwnd).is_some_and(|s| {
            s.backend
                == if high_contrast() {
                    Backend::HighContrast
                } else {
                    Backend::TransparentFallback
                }
        }),
        "背景故障未报告真实回退后端",
    )?;
    fixture_source(hwnd, true);
    select_material(hwnd, Material::LiquidGlass)?;
    require(
        unsafe { IsWindowVisible(hwnd) } == 0,
        "隐藏材质实验显示了窗口",
    )?;
    Ok(())
}

/// Exercise all enabled/placed combinations on the caller's hidden real HWND.
/// Each combination uses a separate explicit record; feature data is untouched.
pub fn verify_lifecycle_matrix(hwnd: HWND, kind: Kind, directory: &Path) -> Result<(), String> {
    let initial = capture(hwnd)?;
    for enabled in [false, true] {
        for placed in [false, true] {
            let dir = directory.join(format!("enabled-{enabled}-placed-{placed}"));
            let mut store = Store::open_in(&dir, kind)?;
            let mut prefs = store.preferences().clone();
            prefs.enabled = enabled;
            prefs.placed = placed;
            prefs.bounds = initial;
            store.save(&prefs)?;
            let plan = store.preferences().restore_plan();
            if matches!(plan, crate::RestorePlan::Disabled) != !enabled {
                return Err("自动恢复矩阵的 enabled 判定错误".into());
            }
            attach_in(hwnd, kind, 0, &dir)?;
            fixture_source(hwnd, true);
            if snapshot(hwnd).is_none_or(|s| s.preferences != prefs) {
                return Err("原生 enabled/placed 记录恢复不一致".into());
            }
            for (i, material) in Material::ALL.into_iter().enumerate() {
                unsafe {
                    SendMessageW(hwnd, WM_COMMAND, (MATERIAL_FIRST + i as u32) as usize, 0);
                }
                let saved = Store::open_in(&dir, kind)?;
                if saved.preferences().enabled != enabled
                    || saved.preferences().placed != placed
                    || saved.preferences().appearances[0].material != material
                {
                    return Err("切换材质改变了 enabled/placed 或没有持久化".into());
                }
            }
            activate(hwnd)?;
            let activated = Store::open_in(&dir, kind)?;
            if !activated.preferences().enabled || !activated.preferences().placed {
                return Err("显式启用没有保存实际位置".into());
            }
            if unsafe { IsWindowVisible(hwnd) } != 0 {
                return Err("状态矩阵意外显示了窗口".into());
            }
        }
    }
    Ok(())
}
