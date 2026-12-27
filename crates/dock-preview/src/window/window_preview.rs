mod accessibility;
mod chrome;
mod layout;
mod overview;
mod playback;
mod transfer;

pub(crate) use overview::run_standalone;
pub(super) use overview::toggle_overview;

use super::{edge_host, modern_menu, wide, with};
use crate::running_apps::{self, AppWindow, WindowTarget};
use chrome::{ChromeRenderer, Theme};
use harbor_app_preferences::Language;
use harbor_dock_core::reflection::Edge;
use layout::{Action, Anchor, Hit, Layout};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::null,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND as WinHwnd, RECT as WinRect, SIZE as WinSize},
    Graphics::{Dwm::*, Gdi::HDC as WinHdc},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const HOVER_OPEN_DELAY: Duration = Duration::from_millis(240);
const LEAVE_CLOSE_DELAY: Duration = Duration::from_millis(220);
const REFRESH_INTERVAL: Duration = Duration::from_millis(400);
const TIMER_PREVIEW_ANIM: usize = 8240;
const WM_MOUSELEAVE: u32 = 0x02A3;

struct Thumbnail(isize);

impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}

impl Thumbnail {
    unsafe fn register(host: HWND, target: WindowTarget) -> Option<Self> {
        if !target.is_current() {
            return None;
        }
        DwmRegisterThumbnail(WinHwnd(host as _), WinHwnd(target.hwnd as _))
            .ok()
            .map(Self)
    }

    unsafe fn place(&self, card: WinRect, scale: f32, minimized: bool, opacity: u8) -> Option<()> {
        let source = DwmQueryThumbnailSourceSize(self.0).ok()?;
        let dest = layout::thumbnail_rect(card, source, scale, minimized)?;
        DwmUpdateThumbnailProperties(
            self.0,
            &DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY
                    | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: dest,
                opacity,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            },
        )
        .ok()
    }
}

#[derive(PartialEq)]
struct Source {
    item: usize,
    key: String,
    windows: Vec<AppWindow>,
    language: Language,
    reduced: bool,
}

struct Gallery {
    source: Source,
    layout: Layout,
    theme: Theme,
    thumbnails: Vec<Option<Thumbnail>>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    wheel: i32,
    opening: Option<Instant>,
    last_scan: Instant,
    navigation: Option<overview::Navigation>,
    playback: playback::Playback,
}

impl Gallery {
    unsafe fn new(
        hwnd: HWND,
        source: Source,
        layout: Layout,
        navigation: Option<overview::Navigation>,
    ) -> Self {
        let theme = Theme::load();
        let dark = i32::from(theme.dark);
        let _ = DwmSetWindowAttribute(
            WinHwnd(hwnd as _),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        Self {
            thumbnails: std::iter::repeat_with(|| None)
                .take(layout.cards.len())
                .collect(),
            opening: (!source.reduced).then(Instant::now),
            source,
            layout,
            theme,
            hover: None,
            pressed: None,
            wheel: 0,
            last_scan: Instant::now(),
            navigation,
            playback: playback::Playback::default(),
        }
    }

    fn hit(&self, position: LPARAM) -> Option<Hit> {
        let horizontal = position as i16 as i32;
        let vertical = (position >> 16) as i16 as i32;
        let hit = self
            .layout
            .hit(&self.source.windows, horizontal, vertical)?;
        if let Hit::Window(target, Action::Activate) = hit {
            let card = self
                .layout
                .cards
                .iter()
                .find(|card| layout::contains(**card, horizontal, vertical))?;
            if let Some(row) = self.playback.row(target, *card, self.layout.anchor.scale) {
                if vertical >= card.bottom - row.height - 2 {
                    return row.buttons().find_map(|(button, area)| {
                        layout::contains(area, horizontal, vertical).then_some(button)
                    });
                }
            }
        }
        Some(hit)
    }

    fn release(&mut self, position: LPARAM) -> Option<Hit> {
        let pressed = self.pressed.take()?;
        (self.hit(position) == Some(pressed)).then_some(pressed)
    }

    fn scroll(&mut self, delta: i32) -> Option<usize> {
        self.wheel += delta;
        let steps = self.wheel / WHEEL_DELTA as i32;
        self.wheel %= WHEEL_DELTA as i32;
        let page = self
            .layout
            .page
            .saturating_add_signed(-steps as isize)
            .min(self.layout.pages - 1);
        (page != self.layout.page).then_some(page)
    }

    unsafe fn update_thumbnails(&mut self, host: HWND, opacity: u8) -> bool {
        let visible =
            &self.source.windows[self.layout.first..self.layout.first + self.layout.cards.len()];
        let all = self
            .navigation
            .as_ref()
            .map_or(&self.source.windows, |nav| &nav.all);
        let mut changed = self.playback.update(all, visible);
        for (index, card) in self.layout.cards.iter().enumerate() {
            let window = &self.source.windows[self.layout.first + index];
            let slot = &mut self.thumbnails[index];
            let previous = slot.is_some();
            if slot.is_none() {
                *slot = Thumbnail::register(host, window.target);
            }
            if let Some(thumb) = slot {
                let mut well = *card;
                if let Some(row) = self
                    .playback
                    .row(window.target, *card, self.layout.anchor.scale)
                {
                    well.bottom -= row.height;
                }
                if thumb
                    .place(well, self.layout.anchor.scale, window.minimized, opacity)
                    .is_none()
                {
                    *slot = None;
                }
            }
            changed |= previous != slot.is_some();
        }
        changed
    }

    fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
        self.thumbnails.clear();
        self.thumbnails
            .resize_with(self.layout.cards.len(), || None);
        self.pressed = None;
        self.hover = None;
        self.opening = None;
    }
}

#[derive(Default)]
struct PreviewState {
    hwnd: HWND,
    renderer: Option<ChromeRenderer>,
    gallery: Option<Gallery>,
    pending: Option<(usize, String, Instant)>,
    leave_since: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<PreviewState> = RefCell::new(PreviewState::default());
}

unsafe fn update_frame(hwnd: HWND, reposition: bool) {
    let frame = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let gallery = state.gallery.as_mut()?;
        let anchor = gallery.layout.anchor;
        let duration = if anchor.macos { 0.18 } else { 0.14 };
        let elapsed = gallery.opening.map_or(1.0, |start| {
            (start.elapsed().as_secs_f32() / duration).min(1.0)
        });
        let remaining = (1.0 - elapsed).powi(3);
        let opacity = (255.0 - remaining * 239.0).round() as u8;
        let lift =
            (remaining * anchor.scale * if anchor.macos { 10.0 } else { 6.0 }).round() as i32;
        let mut screen = gallery.layout.screen;
        match anchor.edge {
            Edge::Top => screen.top -= lift,
            Edge::Bottom => screen.top += lift,
            Edge::Left => screen.left -= lift,
            Edge::Right => screen.left += lift,
        }
        if elapsed == 1.0 {
            gallery.opening = None;
        }
        if !reposition {
            let properties = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_OPACITY,
                opacity,
                ..Default::default()
            };
            for thumb in gallery.thumbnails.iter().flatten() {
                let _ = DwmUpdateThumbnailProperties(thumb.0, &properties);
            }
        }
        Some((
            screen.left,
            screen.top,
            gallery.layout.screen,
            opacity,
            gallery.opening.is_some(),
        ))
    });
    let Some((left, top, screen, opacity, animating)) = frame else {
        return;
    };
    SetLayeredWindowAttributes(hwnd, 0, opacity, LWA_ALPHA);
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        left,
        top,
        screen.right - screen.left,
        screen.bottom - screen.top,
        SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
    );
    if reposition {
        STATE.with(|cell| {
            if let Some(gallery) = &mut cell.borrow_mut().gallery {
                gallery.update_thumbnails(hwnd, opacity);
            }
        });
        accessibility::changed(hwnd);
        InvalidateRect(hwnd, null(), 0);
        if animating {
            SetTimer(hwnd, TIMER_PREVIEW_ANIM, 16, None);
        }
    }
    if !animating {
        KillTimer(hwnd, TIMER_PREVIEW_ANIM);
    }
}

unsafe fn change_page(hwnd: HWND, page: usize) {
    let changed = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let gallery = state.gallery.as_mut()?;
        let layout = if let Some(nav) = &mut gallery.navigation {
            let layout = Layout::grid(gallery.layout.anchor, gallery.source.windows.len(), page)?;
            nav.selected = gallery
                .source
                .windows
                .get(layout.first)
                .map(|window| window.target);
            layout
        } else {
            Layout::new(gallery.layout.anchor, gallery.source.windows.len(), page)?
        };
        gallery.set_layout(layout);
        Some(())
    });
    if changed.is_some() {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        update_frame(hwnd, true);
    }
}

unsafe fn perform(hwnd: HWND, hit: Hit) {
    match hit {
        Hit::Page(page) => change_page(hwnd, page),
        Hit::Media(target, ticket, action) => playback::perform(target, ticket, action),
        Hit::Window(target, action) => {
            if !target.is_current() {
                if overview::active() {
                    overview::refresh(hwnd);
                } else {
                    hide();
                }
                return;
            }
            match action {
                Action::Close => running_apps::close_window(target.hwnd),
                Action::Minimize if IsIconic(target.hwnd) == 0 => {
                    PostMessageW(target.hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
                }
                Action::Activate | Action::Restore => {
                    hide();
                    running_apps::focus_window(target);
                }
                _ => {}
            }
        }
    }
}

unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    message: u32,
    param: WPARAM,
    position: LPARAM,
) -> LRESULT {
    match message {
        WM_GETOBJECT => {
            return accessibility::answer(hwnd, param, position)
                .unwrap_or_else(|| DefWindowProcW(hwnd, message, param, position));
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            accessibility::changed(hwnd);
            return DefWindowProcW(hwnd, message, param, position);
        }
        accessibility::WAKE => accessibility::dispatch(hwnd),
        WM_MOUSEACTIVATE if !overview::active() => return MA_NOACTIVATE as isize,
        WM_ACTIVATE if param & 0xffff == WA_INACTIVE as usize && overview::active() => hide(),
        WM_KEYDOWN if param as u16 == VK_ESCAPE && transfer::cancel(hwnd) => {}
        WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION if overview::active() => {
            overview::composition(hwnd, message == WM_IME_STARTCOMPOSITION);
            return DefWindowProcW(hwnd, message, param, position);
        }
        WM_CHAR | WM_IME_CHAR if overview::active() => overview::edit(hwnd, Some(param as u16)),
        WM_KEYDOWN if overview::active() && !overview::composing() => {
            let key = param as u16;
            if position & (1 << 30) == 0
                || !matches!(key, VK_RETURN | VK_SPACE | VK_F1..=VK_F12 | VK_1..=VK_9)
            {
                overview::key(hwnd, key);
            }
        }
        WM_CLOSE if overview::active() => overview::dismiss(),
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            transfer::cancel(hwnd);
            if overview::active() {
                PostMessageW(hwnd, WM_TIMER, overview::TIMER, 0);
            }
        }
        WM_TIMER if param == transfer::TIMER => transfer::poll(hwnd),
        WM_TIMER if param == overview::TIMER => overview::refresh(hwnd),
        WM_ERASEBKGND => return 1,
        WM_TIMER if param == TIMER_PREVIEW_ANIM => update_frame(hwnd, false),
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            STATE.with(|cell| {
                let Ok(mut state) = cell.try_borrow_mut() else {
                    return;
                };
                if state.renderer.is_none() {
                    state.renderer = ChromeRenderer::new().ok();
                }
                if let (Some(renderer), Some(gallery)) = (&state.renderer, &state.gallery) {
                    if renderer.paint(WinHdc(dc as _), gallery).is_err() {
                        state.renderer = None;
                    }
                }
            });
            EndPaint(hwnd, &paint);
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE => {
            if message == WM_MOUSEMOVE {
                if param & 1 != 0 && transfer::update(hwnd, position) {
                    return 0;
                }
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
            let changed = STATE.with(|cell| {
                let mut state = cell.borrow_mut();
                let Some(gallery) = &mut state.gallery else {
                    return false;
                };
                let hover = if message == WM_MOUSEMOVE {
                    gallery.hit(position)
                } else {
                    None
                };
                std::mem::replace(&mut gallery.hover, hover) != hover
            });
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_LBUTTONDOWN => {
            let pressed = STATE.with(|cell| {
                let mut state = cell.borrow_mut();
                let gallery = state.gallery.as_mut()?;
                gallery.pressed = gallery.hit(position);
                gallery.pressed
            });
            if pressed.is_some() {
                SetCapture(hwnd);
                if let Some(Hit::Window(target, Action::Activate)) = pressed {
                    if GetCapture() == hwnd {
                        transfer::arm(hwnd, target, position);
                    }
                }
            }
        }
        WM_LBUTTONUP => {
            if transfer::finish(hwnd, position) {
                return 0;
            }
            let action = STATE.with(|cell| cell.borrow_mut().gallery.as_mut()?.release(position));
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if let Some(hit) = action {
                perform(hwnd, hit);
            }
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            transfer::reset(hwnd);
            STATE.with(|cell| {
                if let Some(gallery) = &mut cell.borrow_mut().gallery {
                    gallery.pressed = None;
                }
            });
            if message == WM_CANCELMODE {
                hide();
            }
        }
        WM_MOUSEWHEEL => {
            let delta = (param >> 16) as i16 as i32;
            let page = STATE.with(|cell| cell.borrow_mut().gallery.as_mut()?.scroll(delta));
            if let Some(page) = page {
                change_page(hwnd, page);
            }
        }
        WM_NCDESTROY => {
            transfer::reset(hwnd);
            STATE.with(|cell| *cell.borrow_mut() = PreviewState::default());
            accessibility::retire(hwnd);
            return DefWindowProcW(hwnd, message, param, position);
        }
        _ => return DefWindowProcW(hwnd, message, param, position),
    }
    0
}

unsafe fn ensure_window(owner: HWND, interactive: bool) -> HWND {
    let existing = STATE.with(|cell| cell.borrow().hwnd);
    if existing != 0 && IsWindow(existing) != 0 {
        let active = GetWindowLongPtrW(existing, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0;
        if active == interactive {
            return existing;
        }
        destroy();
    }
    let module = GetModuleHandleW(null());
    let name = wide("HarborDesk.WindowPreview.v1");
    RegisterClassW(&WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(preview_proc),
        hInstance: module,
        hCursor: LoadCursorW(0, IDC_HAND),
        lpszClassName: name.as_ptr(),
        ..zeroed()
    });
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_LAYERED
            | if interactive { 0 } else { WS_EX_NOACTIVATE },
        name.as_ptr(),
        wide(if interactive {
            "HarborDock · Window Overview"
        } else {
            ""
        })
        .as_ptr(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        owner,
        0,
        module,
        null(),
    );
    if hwnd != 0 {
        let corner = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(
            WinHwnd(hwnd as _),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        STATE.with(|cell| cell.borrow_mut().hwnd = hwnd);
    }
    hwnd
}

fn rect(bounds: RECT) -> WinRect {
    WinRect {
        left: bounds.left,
        top: bounds.top,
        right: bounds.right,
        bottom: bounds.bottom,
    }
}

unsafe fn anchor(dock: HWND, item: usize) -> Option<Anchor> {
    let icon = super::input::item_screen_rect(dock, item)?;
    let mut monitor: MONITORINFO = zeroed();
    monitor.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(
        MonitorFromWindow(dock, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    ) == 0
    {
        return None;
    }
    Some(Anchor {
        icon: rect(icon),
        work: rect(monitor.rcWork),
        scale: GetDpiForWindow(dock).max(96) as f32 / 96.0,
        edge: edge_host::current_edge(),
        macos: with(|ui| ui.macos_style)?,
    })
}

unsafe fn present(owner: HWND, anchor: Anchor, mut source: Source, rescan: bool) {
    let hwnd = ensure_window(owner, false);
    if hwnd == 0 {
        return;
    }
    let mut reposition = false;
    let mut repaint = false;
    let valid = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.pending = None;
        state.leave_since = None;
        if let Some(gallery) = state
            .gallery
            .as_mut()
            .filter(|gallery| gallery.source.key == source.key)
        {
            let previous = &gallery.source.windows;
            if *previous != source.windows {
                source.windows.sort_by_cached_key(|window| {
                    previous
                        .iter()
                        .position(|old| old.target == window.target)
                        .unwrap_or(usize::MAX)
                });
            }
            let targets_changed = previous
                .iter()
                .map(|window| window.target)
                .ne(source.windows.iter().map(|window| window.target));
            if targets_changed || anchor != gallery.layout.anchor {
                let layout = Layout::new(anchor, source.windows.len(), gallery.layout.page)?;
                gallery.set_layout(layout);
                reposition = true;
            }
            if gallery.source != source {
                gallery.source = source;
                repaint = true;
            }
            if rescan {
                gallery.last_scan = Instant::now();
            }
            if !reposition && (rescan || repaint) {
                repaint |= gallery.update_thumbnails(hwnd, 255);
            }
        } else {
            let layout = Layout::new(anchor, source.windows.len(), 0)?;
            source.reduced |= state.gallery.is_some();
            state.gallery = Some(Gallery::new(hwnd, source, layout, None));
            reposition = true;
        }
        Some(())
    });
    if valid.is_none() {
        hide();
    } else if reposition {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        super::hover_label::hide();
        update_frame(hwnd, true);
    } else if repaint {
        accessibility::changed(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}

pub(super) fn is_open() -> bool {
    STATE.with(|cell| cell.try_borrow().is_ok_and(|state| state.gallery.is_some()))
}

pub(super) unsafe fn theme_changed() {
    if !is_open() {
        return;
    }
    let theme = Theme::load();
    let host = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.gallery.as_mut()?.theme = theme;
        Some(state.hwnd)
    });
    if let Some(hwnd) = host {
        InvalidateRect(hwnd, null(), 0);
    }
}

pub(super) fn contains_cursor(cursor: POINT) -> bool {
    STATE.with(|cell| {
        cell.borrow()
            .gallery
            .as_ref()
            .is_some_and(|gallery| gallery.layout.over_bridge(cursor.x, cursor.y))
    })
}

pub(super) unsafe fn hide() {
    let hwnd = STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.pending = None;
        state.leave_since = None;
        state.gallery.take().map(|_| state.hwnd)
    });
    if let Some(hwnd) = hwnd {
        accessibility::retire(hwnd);
        transfer::reset(hwnd);
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        KillTimer(hwnd, TIMER_PREVIEW_ANIM);
        KillTimer(hwnd, overview::TIMER);
        ShowWindow(hwnd, SW_HIDE);
        PostMessageW(hwnd, WM_NULL, 0, 0);
    }
}

pub(super) unsafe fn destroy() {
    hide();
    let hwnd = STATE.with(|cell| cell.borrow().hwnd);
    if hwnd != 0 {
        DestroyWindow(hwnd);
    }
}

pub(super) unsafe fn tick(dock: HWND) {
    if overview::active() {
        return;
    }
    if !edge_host::active()
        || modern_menu::is_open()
        || IsWindowVisible(dock) == 0
        || with(|ui| ui.pressed.is_some() || ui.drop_hint.is_some()).unwrap_or(true)
    {
        hide();
        return;
    }
    let mut cursor: POINT = zeroed();
    if GetCursorPos(&mut cursor) == 0 {
        hide();
        return;
    }
    tick_at(dock, cursor);
}

unsafe fn tick_at(dock: HWND, cursor: POINT) {
    let current = STATE.with(|cell| {
        let state = cell.borrow();
        let gallery = state.gallery.as_ref()?;
        Some((
            gallery.source.item,
            gallery.source.key.clone(),
            gallery.layout.anchor,
            gallery.pressed.is_some()
                || layout::contains(gallery.layout.screen, cursor.x, cursor.y),
            gallery.last_scan.elapsed() >= REFRESH_INTERVAL,
        ))
    });
    let rescan = current.as_ref().is_some_and(|entry| entry.4);
    if rescan {
        super::sync_running_apps(dock);
    }
    let hot = with(|ui| ui.scene.hot).flatten();
    let keep = current
        .as_ref()
        .is_some_and(|entry| entry.3 || (hot.is_none() && contains_cursor(cursor)));
    if !keep && hot.is_none() {
        let expired = STATE.with(|cell| {
            let mut state = cell.borrow_mut();
            state.pending = None;
            state.gallery.is_some()
                && state.leave_since.get_or_insert_with(Instant::now).elapsed() >= LEAVE_CLOSE_DELAY
        });
        if expired {
            hide();
        }
        return;
    }
    if !keep && GetAsyncKeyState(VK_LBUTTON as i32) < 0 {
        hide();
        return;
    }
    if keep && !rescan {
        STATE.with(|cell| cell.borrow_mut().leave_since = None);
        return;
    }
    let opening = if current.is_none() {
        let Some((item, key)) = with(|ui| {
            let item = hot?;
            let (key, _) = ui.scene.preview(item)?;
            Some((item, key.to_owned()))
        }).flatten() else {
            hide();
            return;
        };
        let ready = STATE.with(|cell| {
            let mut state = cell.borrow_mut();
            if let Some((slot, group, since)) = &state.pending {
                if *slot == item && *group == key {
                    return since.elapsed() >= HOVER_OPEN_DELAY;
                }
            }
            state.pending = Some((item, key.clone(), Instant::now()));
            false
        });
        if !ready {
            return;
        }
        super::sync_running_apps(dock);
        let mut client = cursor;
        if ScreenToClient(dock, &mut client) == 0 {
            hide();
            return;
        }
        Some((key, super::view(dock).pos(client.x, client.y)))
    } else {
        None
    };
    let source = with(|ui| {
        let item = if let Some((_, (horizontal, vertical))) = &opening {
            ui.scene.hit(*horizontal, *vertical).filter(|slot| Some(*slot) == ui.scene.hot)?
        } else if keep {
            let (previous, key, ..) = current.as_ref()?;
            let matches = |slot| {
                ui.scene
                    .preview(slot)
                    .is_some_and(|(candidate, _)| candidate == key)
            };
            if matches(*previous) {
                *previous
            } else {
                ui.scene.order.iter().copied().find(|&slot| matches(slot))?
            }
        } else {
            hot?
        };
        let (key, windows) = ui.scene.preview(item)?;
        if opening.is_some_and(|(expected, _)| expected != key) {
            return None;
        }
        Some(Source {
            item,
            key: key.into(),
            windows: windows.to_vec(),
            language: ui.prefs.language,
            reduced: ui.reduced || ui.policy.pause_background_effects,
        })
    })
    .flatten();
    let Some(mut source) = source else {
        hide();
        return;
    };
    let Some(mut next_anchor) = anchor(dock, source.item) else {
        hide();
        return;
    };
    if let Some((item, ref key, previous, ..)) = current {
        if item == source.item
            && *key == source.key
            && previous.edge == next_anchor.edge
            && previous.scale == next_anchor.scale
            && previous.work == next_anchor.work
            && previous.macos == next_anchor.macos
        {
            next_anchor = previous;
        }
    }
    if rescan || current.as_ref().is_none_or(|entry| entry.1 != source.key) {
        source.windows.retain(|window| window.target.is_current());
    }
    if source.windows.is_empty() {
        hide();
        return;
    }
    present(dock, next_anchor, source, rescan);
}

#[cfg(test)]
mod tests;
