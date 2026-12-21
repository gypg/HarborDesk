//! Native Windows dynamic wallpaper host, WorkerW discovery, read-only
//! fullscreen coverage probe, external desktop host detection, and Explorer
//! restart (`TaskbarCreated`) message helper.

use harbor_wallpaper_core::{
    is_display_covered, validate_local_video_file, CatalogFailure, CoverageWindow, DisplayRect,
    DynamicHostBackend, DynamicScene, DynamicTarget, ExternalHostKind,
};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::{null, null_mut};

const SURFACE_CLASS: &str = "HarborDesk.DynamicWallpaperSurface.v1";
const FRAME_TIMER_ID: usize = 6101;
const FRAME_INTERVAL_MS: u32 = 33;

const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const WS_EX_TOOLWINDOW: usize = 0x0000_0080;
const WS_EX_TRANSPARENT: usize = 0x0000_0020;
const WS_EX_LAYERED: usize = 0x0008_0000;
const WS_EX_APPWINDOW: usize = 0x0004_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const GWL_EXSTYLE: i32 = -20;
const GWLP_USERDATA: i32 = -21;
const GW_OWNER: u32 = 4;
const GA_ROOT: u32 = 2;
const GA_ROOTOWNER: u32 = 3;
const DWMWA_CLOAKED: u32 = 14;
const SM_XVIRTUALSCREEN: i32 = 76;
const SM_YVIRTUALSCREEN: i32 = 77;
const SW_SHOWNOACTIVATE: i32 = 4;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_NOZORDER: u32 = 0x0004;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_PAINT: u32 = 0x000F;
const WM_PRINTCLIENT: u32 = 0x0318;
const WM_TIMER: u32 = 0x0113;
const WM_DESTROY: u32 = 0x0002;
const SMTO_NORMAL: u32 = 0x0000;
const SRCCOPY: u32 = 0x00CC_0020;
const DIB_RGB_COLORS: u32 = 0;
const BI_RGB: u32 = 0;
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct PaintStruct {
    hdc: isize,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct WndClassW {
    style: u32,
    wnd_proc: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> isize>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> isize;
    fn FindWindowExW(
        parent: isize,
        child_after: isize,
        class_name: *const u16,
        window_name: *const u16,
    ) -> isize;
    fn SendMessageTimeoutW(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
    fn EnumWindows(
        proc: unsafe extern "system" fn(isize, isize) -> i32,
        lparam: isize,
    ) -> i32;
    fn EnumChildWindows(
        parent: isize,
        proc: unsafe extern "system" fn(isize, isize) -> i32,
        lparam: isize,
    ) -> i32;
    fn GetClassNameW(hwnd: isize, buffer: *mut u16, max_count: i32) -> i32;
    fn GetShellWindow() -> isize;
    fn GetForegroundWindow() -> isize;
    fn GetAncestor(hwnd: isize, flags: u32) -> isize;
    fn GetWindow(hwnd: isize, cmd: u32) -> isize;
    fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn IsWindow(hwnd: isize) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
    fn GetClientRect(hwnd: isize, rect: *mut Rect) -> i32;
    fn GetParent(hwnd: isize) -> isize;
    fn SetParent(child: isize, new_parent: isize) -> isize;
    fn SetWindowPos(
        hwnd: isize,
        insert_after: isize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *mut c_void,
    ) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn BeginPaint(hwnd: isize, ps: *mut PaintStruct) -> isize;
    fn EndPaint(hwnd: isize, ps: *const PaintStruct) -> i32;
    fn InvalidateRect(hwnd: isize, rect: *const Rect, erase: i32) -> i32;
    fn SetTimer(
        hwnd: isize,
        id: usize,
        elapse: u32,
        func: *const c_void,
    ) -> usize;
    fn KillTimer(hwnd: isize, id: usize) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: isize) -> isize;
    fn DeleteDC(hdc: isize) -> i32;
    fn CreateDIBSection(
        hdc: isize,
        pbmi: *const BitmapInfo,
        usage: u32,
        ppv_bits: *mut *mut c_void,
        h_section: isize,
        offset: u32,
    ) -> isize;
    fn SelectObject(hdc: isize, obj: isize) -> isize;
    fn DeleteObject(obj: isize) -> i32;
    fn BitBlt(
        dest: isize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        src: isize,
        x1: i32,
        y1: i32,
        rop: u32,
    ) -> i32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(
        hwnd: isize,
        attr: u32,
        value: *mut c_void,
        cb_attribute: u32,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetCurrentProcessId() -> u32;
    fn GetLastError() -> u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn class_name(hwnd: isize) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

/// Register the Explorer restart broadcast message (`TaskbarCreated`).
pub fn register_taskbar_created_message() -> u32 {
    let name = wide("TaskbarCreated");
    unsafe { RegisterWindowMessageW(name.as_ptr()) }
}

/// Read-only probe for existing desktop WorkerW without sending 0x052C to Progman.
fn find_existing_workerw() -> Option<isize> {
    struct Ctx {
        workerw: isize,
    }
    unsafe extern "system" fn visit(hwnd: isize, lparam: isize) -> i32 {
        let ctx = &mut *(lparam as *mut Ctx);
        let def_view = wide("SHELLDLL_DefView");
        if FindWindowExW(hwnd, 0, def_view.as_ptr(), null()) != 0 {
            let worker = wide("WorkerW");
            let target = FindWindowExW(0, hwnd, worker.as_ptr(), null());
            if target != 0 {
                ctx.workerw = target;
                return 0;
            }
        }
        1
    }
    let mut ctx = Ctx { workerw: 0 };
    unsafe { EnumWindows(visit, &mut ctx as *mut Ctx as isize) };
    if ctx.workerw != 0 {
        Some(ctx.workerw)
    } else {
        None
    }
}

/// Locate or spawn the desktop wallpaper WorkerW behind desktop icons (only called when
/// explicitly starting or reattaching a live desktop wallpaper).
pub fn find_or_spawn_wallpaper_workerw() -> Option<isize> {
    let progman_cls = wide("Progman");
    let progman = unsafe { FindWindowW(progman_cls.as_ptr(), null()) };
    if progman != 0 {
        let mut out = 0usize;
        unsafe {
            let _ = SendMessageTimeoutW(
                progman,
                0x052C,
                0x0D,
                0x01,
                SMTO_NORMAL,
                1000,
                &mut out,
            );
        }
    }
    find_existing_workerw().or(if progman != 0 { Some(progman) } else { None })
}

/// Read-only scan of the desktop wallpaper WorkerW for conflicting third-party dynamic wallpaper hosts.
pub fn detect_external_wallpaper_host() -> Option<ExternalHostKind> {
    let wall = find_existing_workerw()?;
    struct Ctx {
        found: Option<ExternalHostKind>,
    }
    unsafe extern "system" fn visit(child: isize, lparam: isize) -> i32 {
        let ctx = &mut *(lparam as *mut Ctx);
        let cls = class_name(child);
        let lower = cls.to_ascii_lowercase();
        if lower.contains("wpedesktop") || lower.contains("wallpaperengine") {
            ctx.found = Some(ExternalHostKind::WallpaperEngine);
            return 0;
        }
        1
    }
    let mut ctx = Ctx { found: None };
    unsafe { EnumChildWindows(wall, visit, &mut ctx as *mut Ctx as isize) };
    ctx.found
}

/// Read-only Z-order fullscreen coverage check for one monitor rectangle.
pub fn is_display_covered_native(display: DisplayRect) -> bool {
    let shell = unsafe { GetShellWindow() };
    let mut shell_pid = 0u32;
    if shell != 0 {
        unsafe { GetWindowThreadProcessId(shell, &mut shell_pid) };
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    struct Ctx {
        shell_pid: u32,
        self_pid: u32,
        windows: Vec<CoverageWindow>,
    }
    unsafe extern "system" fn visit(hwnd: isize, lparam: isize) -> i32 {
        let ctx = &mut *(lparam as *mut Ctx);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == ctx.self_pid {
            return 1;
        }
        let cls = class_name(hwnd);
        if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
            return 1;
        }
        let desktop = pid == ctx.shell_pid && (cls == "Progman" || cls == "WorkerW");
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
        if !desktop
            && ((ex_style & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT)) != 0
                || (GetWindow(hwnd, GW_OWNER) != 0 && (ex_style & WS_EX_APPWINDOW) == 0))
        {
            return 1;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return 1;
        }
        let mut r = Rect::default();
        if GetWindowRect(hwnd, &mut r) == 0 {
            return 1;
        }
        let shell_overlay = !desktop
            && (cls == "Windows.UI.Core.CoreWindow"
                || cls == "XamlExplorerHostIslandWindow"
                || cls == "NotifyIconOverflowWindow");
        ctx.windows.push(CoverageWindow {
            bounds: DisplayRect::new(r.left, r.top, r.right, r.bottom),
            desktop,
            shell_overlay,
        });
        1
    }
    let mut ctx = Ctx {
        shell_pid,
        self_pid,
        windows: Vec::new(),
    };
    unsafe { EnumWindows(visit, &mut ctx as *mut Ctx as isize) };

    let mut desktop_foreground = false;
    let fg = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) };
    if fg != 0 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, &mut pid) };
        let cls = class_name(fg);
        let mut r = Rect::default();
        if pid == shell_pid
            && (cls == "Progman" || cls == "WorkerW")
            && unsafe { GetWindowRect(fg, &mut r) } != 0
        {
            desktop_foreground = r.left <= display.left.saturating_add(2)
                && r.top <= display.top.saturating_add(2)
                && r.right >= display.right.saturating_sub(2)
                && r.bottom >= display.bottom.saturating_sub(2);
        }
    }
    is_display_covered(display, &ctx.windows, desktop_foreground)
}

/// Read-only check for whether a regular external application owns the foreground.
pub fn is_external_app_foreground_native() -> bool {
    let active = unsafe { GetForegroundWindow() };
    if active == 0 {
        return false;
    }
    let root = unsafe { GetAncestor(active, GA_ROOTOWNER) };
    let hwnd = if root != 0 { root } else { active };
    if unsafe { IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 } {
        return false;
    }
    let mut pid = 0u32;
    let mut shell_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        let shell = GetShellWindow();
        if shell != 0 {
            GetWindowThreadProcessId(shell, &mut shell_pid);
        }
    }
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return false;
    }
    let cls = class_name(hwnd);
    let shell_surface = (pid == shell_pid && (cls == "Progman" || cls == "WorkerW"))
        || cls == "Shell_TrayWnd"
        || cls == "Shell_SecondaryTrayWnd"
        || cls == "Windows.UI.Core.CoreWindow";
    if shell_surface {
        return false;
    }
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize };
    (ex_style & (WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT)) == 0
}

struct SurfaceState {
    scene: DynamicScene,
    tick: u32,
    paused: bool,
}

fn ensure_surface_class(instance: isize) -> Result<(), CatalogFailure> {
    let cls_name = wide(SURFACE_CLASS);
    let wc = WndClassW {
        style: 0,
        wnd_proc: Some(surface_wnd_proc),
        cls_extra: 0,
        wnd_extra: 0,
        instance,
        icon: 0,
        cursor: 0,
        background: 0,
        menu_name: null(),
        class_name: cls_name.as_ptr(),
    };
    let atom = unsafe { RegisterClassW(&wc) };
    if atom == 0 && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
        return Err(CatalogFailure::StorageUnavailable);
    }
    Ok(())
}

unsafe extern "system" fn surface_wnd_proc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match msg {
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SurfaceState;
            if !ptr.is_null() {
                let state = &mut *ptr;
                if !state.paused {
                    state.tick = state.tick.wrapping_add(1);
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_PAINT => {
            let mut ps: PaintStruct = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if hdc != 0 {
                paint_surface(hwnd, hdc);
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_PRINTCLIENT => {
            let hdc = wparam as isize;
            if hdc != 0 {
                paint_surface(hwnd, hdc);
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, FRAME_TIMER_ID);
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut SurfaceState;
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint_surface(hwnd: isize, hdc: isize) {
    let mut rect = Rect::default();
    if GetClientRect(hwnd, &mut rect) == 0 {
        return;
    }
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    if width <= 0 || height <= 0 {
        return;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SurfaceState;
    let (scene, tick) = if ptr.is_null() {
        (DynamicScene::Aurora, 0u32)
    } else {
        let s = &*ptr;
        (s.scene, s.tick)
    };

    let mem_dc = CreateCompatibleDC(hdc);
    if mem_dc == 0 {
        return;
    }
    let info = BitmapInfo {
        header: BitmapInfoHeader {
            bi_size: size_of::<BitmapInfoHeader>() as u32,
            bi_width: width,
            bi_height: -height,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: BI_RGB,
            bi_size_image: 0,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        colors: [0],
    };
    let mut bits: *mut c_void = null_mut();
    let bmp = CreateDIBSection(mem_dc, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
    if bmp != 0 && !bits.is_null() {
        let old = SelectObject(mem_dc, bmp);
        let pixels = std::slice::from_raw_parts_mut(
            bits.cast::<u32>(),
            (width as usize).saturating_mul(height as usize),
        );
        render_scene_bgra(scene, tick, width as usize, height as usize, pixels);
        BitBlt(hdc, 0, 0, width, height, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
    }
    DeleteDC(mem_dc);
}

fn render_scene_bgra(scene: DynamicScene, tick: u32, width: usize, height: usize, out: &mut [u32]) {
    let phase = (tick as f32) * 0.08;
    let inv_w = 1.0 / (width.max(1) as f32);
    let inv_h = 1.0 / (height.max(1) as f32);
    for y in 0..height {
        let ny = y as f32 * inv_h;
        let row = &mut out[y * width..(y + 1) * width];
        for (x, pixel) in row.iter_mut().enumerate() {
            let nx = x as f32 * inv_w;
            let (r, g, b) = match scene {
                DynamicScene::Aurora => {
                    let wave = ((nx * 4.5 + phase).sin() * 0.5 + 0.5)
                        * ((ny * 3.0 - phase * 0.6).cos() * 0.5 + 0.5);
                    let r = (14.0 + wave * 38.0) as u32;
                    let g = (24.0 + wave * 170.0 + (1.0 - ny) * 28.0) as u32;
                    let b = (42.0 + (1.0 - wave) * 110.0 + ny * 40.0) as u32;
                    (r, g, b)
                }
                DynamicScene::Starfield => {
                    let base_r = (10.0 + ny * 16.0) as u32;
                    let base_g = (12.0 + ny * 22.0) as u32;
                    let base_b = (28.0 + (1.0 - ny) * 44.0) as u32;
                    let hash = ((x as u32).wrapping_mul(374761393)
                        ^ (y as u32).wrapping_mul(668265263))
                        .wrapping_mul(1274126177);
                    let star = (hash >> 24) == 0;
                    if star {
                        let twinkle = (((tick.wrapping_add(hash & 63)) as f32 * 0.2).sin() * 0.5
                            + 0.5)
                            * 180.0
                            + 75.0;
                        let v = twinkle as u32;
                        (v, v, 255)
                    } else {
                        (base_r, base_g, base_b)
                    }
                }
                DynamicScene::OceanWaves => {
                    let swell = ((nx * 6.0 - phase * 1.1).sin() + (ny * 8.0 + phase * 0.5).cos())
                        * 0.25
                        + 0.5;
                    let r = (10.0 + swell * 24.0) as u32;
                    let g = (52.0 + swell * 120.0) as u32;
                    let b = (88.0 + (1.0 - ny) * 90.0 + swell * 60.0) as u32;
                    (r, g, b)
                }
            };
            *pixel = 0xFF00_0000 | ((r.min(255)) << 16) | ((g.min(255)) << 8) | b.min(255);
        }
    }
}

/// Native Win32 dynamic wallpaper host.
///
/// - `NativeDynamicHost::desktop()` mounts `WS_CHILD` rendering windows inside `WorkerW`.
/// - `NativeDynamicHost::isolated_parent(hwnd)` mounts inside an owned test parent window
///   so native UI verification never touches the user's real desktop `Progman`/`WorkerW`.
pub struct NativeDynamicHost {
    isolated_parent: Option<isize>,
    windows: BTreeMap<String, isize>,
}

impl NativeDynamicHost {
    pub fn desktop() -> Self {
        Self {
            isolated_parent: None,
            windows: BTreeMap::new(),
        }
    }

    pub fn isolated_parent(parent_hwnd: isize) -> Self {
        Self {
            isolated_parent: Some(parent_hwnd),
            windows: BTreeMap::new(),
        }
    }

    pub fn surface_hwnd(&self, monitor_id: &str) -> Option<isize> {
        self.windows.get(monitor_id).copied()
    }

    fn resolve_parent(&self) -> Result<(isize, i32, i32), CatalogFailure> {
        if let Some(parent) = self.isolated_parent {
            if parent == 0 || unsafe { IsWindow(parent) == 0 } {
                return Err(CatalogFailure::StorageUnavailable);
            }
            return Ok((parent, 0, 0));
        }
        let workerw =
            find_or_spawn_wallpaper_workerw().ok_or(CatalogFailure::StorageUnavailable)?;
        let origin_x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let origin_y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        Ok((workerw, origin_x, origin_y))
    }
}

impl Drop for NativeDynamicHost {
    fn drop(&mut self) {
        let ids: Vec<String> = self.windows.keys().cloned().collect();
        for id in ids {
            self.stop_display(&id);
        }
    }
}

impl DynamicHostBackend for NativeDynamicHost {
    fn start_display(
        &mut self,
        monitor_id: &str,
        bounds: DisplayRect,
        target: &DynamicTarget,
    ) -> Result<(), CatalogFailure> {
        let scene = match target {
            DynamicTarget::Scene(scene) => *scene,
            DynamicTarget::Video { path, .. } => {
                validate_local_video_file(Path::new(path))?;
                // HarborDock currently ships without an embedded video codec runtime;
                // fail with an explicit privacy-safe classification instead of a black screen.
                return Err(CatalogFailure::RuntimeMissing);
            }
        };
        self.stop_display(monitor_id);
        let (parent, ox, oy) = self.resolve_parent()?;
        let instance = unsafe { GetModuleHandleW(null()) };
        ensure_surface_class(instance)?;

        let cls = wide(SURFACE_CLASS);
        let title = wide("HarborDesk Dynamic Wallpaper");
        let w = bounds.width().max(64);
        let h = bounds.height().max(64);
        let x = bounds.left.saturating_sub(ox);
        let y = bounds.top.saturating_sub(oy);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                cls.as_ptr(),
                title.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                x,
                y,
                w,
                h,
                parent,
                0,
                instance,
                null_mut(),
            )
        };
        if hwnd == 0 {
            return Err(CatalogFailure::StorageUnavailable);
        }
        let state = Box::new(SurfaceState {
            scene,
            tick: 0,
            paused: false,
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            SetTimer(hwnd, FRAME_TIMER_ID, FRAME_INTERVAL_MS, null());
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            InvalidateRect(hwnd, null(), 0);
        }
        self.windows.insert(monitor_id.into(), hwnd);
        Ok(())
    }

    fn pause_display(&mut self, monitor_id: &str) -> Result<(), CatalogFailure> {
        let Some(&hwnd) = self.windows.get(monitor_id) else {
            return Ok(());
        };
        if unsafe { IsWindow(hwnd) == 0 } {
            return Err(CatalogFailure::StorageUnavailable);
        }
        unsafe {
            KillTimer(hwnd, FRAME_TIMER_ID);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SurfaceState;
            if !ptr.is_null() {
                (*ptr).paused = true;
            }
        }
        Ok(())
    }

    fn resume_display(&mut self, monitor_id: &str) -> Result<(), CatalogFailure> {
        let Some(&hwnd) = self.windows.get(monitor_id) else {
            return Ok(());
        };
        if unsafe { IsWindow(hwnd) == 0 } {
            return Err(CatalogFailure::StorageUnavailable);
        }
        unsafe {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SurfaceState;
            if !ptr.is_null() {
                (*ptr).paused = false;
            }
            SetTimer(hwnd, FRAME_TIMER_ID, FRAME_INTERVAL_MS, null());
            InvalidateRect(hwnd, null(), 0);
        }
        Ok(())
    }

    fn stop_display(&mut self, monitor_id: &str) {
        if let Some(hwnd) = self.windows.remove(monitor_id) {
            if unsafe { IsWindow(hwnd) != 0 } {
                unsafe {
                    KillTimer(hwnd, FRAME_TIMER_ID);
                    DestroyWindow(hwnd);
                }
            }
        }
    }

    fn reattach_display(
        &mut self,
        monitor_id: &str,
        bounds: DisplayRect,
    ) -> Result<(), CatalogFailure> {
        let Some(&hwnd) = self.windows.get(monitor_id) else {
            return Err(CatalogFailure::StorageUnavailable);
        };
        if unsafe { IsWindow(hwnd) == 0 } {
            return Err(CatalogFailure::StorageUnavailable);
        }
        let (parent, ox, oy) = self.resolve_parent()?;
        unsafe {
            if GetParent(hwnd) != parent {
                SetParent(hwnd, parent);
            }
            SetWindowPos(
                hwnd,
                0,
                bounds.left.saturating_sub(ox),
                bounds.top.saturating_sub(oy),
                bounds.width().max(64),
                bounds.height().max(64),
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            InvalidateRect(hwnd, null(), 0);
        }
        Ok(())
    }

    fn is_attached(&self, monitor_id: &str) -> bool {
        let Some(&hwnd) = self.windows.get(monitor_id) else {
            return false;
        };
        if unsafe { IsWindow(hwnd) == 0 } {
            return false;
        }
        if let Some(parent) = self.isolated_parent {
            return unsafe { GetParent(hwnd) == parent };
        }
        find_existing_workerw().is_some_and(|w| unsafe { GetParent(hwnd) == w })
    }

    fn detect_external_conflict(&self) -> Option<ExternalHostKind> {
        if self.isolated_parent.is_some() {
            None
        } else {
            detect_external_wallpaper_host()
        }
    }
}
