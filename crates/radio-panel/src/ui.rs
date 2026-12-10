//! Self-drawn panel window.
//!
//! The window uses a standard frame and paints its client area with GDI.  A
//! fixed logical layout (96 DPI units) is scaled to the window DPI; every
//! clickable area is recorded during paint and reused for hit testing.  There
//! are no child controls, so there is no control-theme mismatch and no second
//! message loop.

use std::cell::RefCell;
use std::mem::size_of;
use std::ptr::null;

use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::model::*;
use crate::reader::{RadioWorker, WM_APP_RADIO};

const CLASS_NAME: &str = "HarborDesk.RadioPanel.v1";
const TITLE_WIFI: &str = "Wi-Fi · HarborDesk";
const TITLE_BT: &str = "蓝牙 · HarborDesk";
const TIMER_ID: usize = 1;
const POLL_MS: u32 = 120;

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

const BG: u32 = rgb(17, 23, 34);
const SURFACE: u32 = rgb(26, 34, 48);
const SURFACE_HI: u32 = rgb(32, 42, 59);
const BORDER: u32 = rgb(45, 57, 76);
const BORDER_ON: u32 = rgb(48, 92, 86);
const INK: u32 = rgb(233, 240, 249);
const MUTED: u32 = rgb(158, 175, 196);
const DIM: u32 = rgb(116, 132, 152);
const ACCENT: u32 = rgb(109, 224, 202);
const ACCENT_BG: u32 = rgb(24, 62, 58);
const WARN: u32 = rgb(250, 204, 124);
const ERR: u32 = rgb(244, 142, 142);

const PAD: f32 = 22.0;
const HEADER: f32 = 118.0;
const FOOTER: f32 = 40.0;
const ROW_H: f32 = 64.0;
const ROW_GAP: f32 = 8.0;
const CARD_H: f32 = 150.0;
const BTN_W: f32 = 92.0;
const BTN_H: f32 = 34.0;
const WINDOW_W: f32 = 560.0;
const WINDOW_H: f32 = 640.0;
const MIN_W: f32 = 460.0;
const MIN_H: f32 = 430.0;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs the panel on the calling thread until the window closes.
pub fn run_page(page: Page) -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let module = unsafe { GetModuleHandleW(null()) };
    if module == 0 {
        return Err("无法取得当前模块句柄".into());
    }
    let class = wide(CLASS_NAME);
    let title = wide(match page {
        Page::Wifi => TITLE_WIFI,
        Page::Bluetooth => TITLE_BT,
    });

    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: module,
            hIcon: LoadIconW(0, IDI_APPLICATION),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: LoadIconW(0, IDI_APPLICATION),
        };
        if RegisterClassExW(&wc) == 0 {
            let error = GetLastError();
            // ERROR_CLASS_ALREADY_EXISTS: another invocation in this process
            // already registered it.
            if error != 1410 {
                return Err(format!("无法注册面板窗口类（错误 {error}）"));
            }
        }

        let dpi = GetDpiForSystem().max(96);
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: px(dpi, WINDOW_W),
            bottom: px(dpi, WINDOW_H),
        };
        AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, 0, 0, dpi);
        let frame_w = frame.right - frame.left;
        let frame_h = frame.bottom - frame.top;
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = ((screen_w - frame_w) / 2).max(0);
        let y = ((screen_h - frame_h) / 2).max(0);

        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            frame_w,
            frame_h,
            0,
            0,
            module,
            null(),
        );
        if hwnd == 0 {
            return Err("无法创建无线面板窗口".into());
        }
        dark_frame(hwnd);

        // The state is installed before the first paint and before the
        // message loop; WM_CREATE only starts the poll timer.
        let app = App::new(page, hwnd as usize)?;
        APP.with(|slot| *slot.borrow_mut() = Some(app));
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut msg, 0, 0, 0);
            if result <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if let Some(app) = APP.with(|slot| slot.borrow_mut().take()) {
            app.shutdown();
        }
    }
    Ok(())
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn px(dpi: u32, logical: f32) -> i32 {
    (logical * dpi as f32 / 96.0).round() as i32
}

fn logical(dpi: u32, physical: i32) -> f32 {
    physical as f32 * 96.0 / dpi as f32
}

fn rect(dpi: u32, x: f32, y: f32, w: f32, h: f32) -> RECT {
    RECT {
        left: px(dpi, x),
        top: px(dpi, y),
        right: px(dpi, x + w),
        bottom: px(dpi, y + h),
    }
}

fn inside(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn dark_frame(hwnd: HWND) {
    let enabled: i32 = 1;
    let corner: i32 = 2; // DWMWCP_ROUND
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            20, // DWMWA_USE_IMMERSIVE_DARK_MODE
            (&enabled as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            33, // DWMWA_WINDOW_CORNER_PREFERENCE
            (&corner as *const i32).cast(),
            size_of::<i32>() as u32,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    None,
    Tab(Page),
    Refresh,
    Settings,
    ScrollUp,
    ScrollDown,
    Row(usize),
}

struct App {
    model: PanelModel,
    worker: RadioWorker,
    scroll: f32,
    /// Client width in physical pixels, captured by the last paint.
    client_width: i32,
    hits: Vec<(RECT, Hit)>,
    hover_row: Option<usize>,
    pressed: Option<Hit>,
    dpi: u32,
}

impl App {
    fn new(page: Page, hwnd: usize) -> Result<Self, String> {
        let worker = RadioWorker::start(hwnd)?;
        let mut app = Self {
            model: PanelModel::new(page),
            worker,
            scroll: 0.0,
            client_width: px(96, WINDOW_W),
            hits: Vec::new(),
            hover_row: None,
            pressed: None,
            dpi: 96,
        };
        app.refresh(page);
        Ok(app)
    }

    fn page(&self) -> Page {
        self.model.active_page()
    }

    fn refresh(&mut self, page: Page) {
        let request = self.model.begin_load(page);
        if self.worker.request(page, request.generation).is_err() {
            self.model.worker_stopped(request);
        }
    }

    fn pump(&mut self) -> bool {
        let mut changed = false;
        for result in self.worker.try_results() {
            changed |= self.model.apply(result);
        }
        let now = std::time::Instant::now();
        for page in Page::ALL {
            changed |= self.model.poll_timeout(page, now).is_some();
        }
        changed
    }

    fn shutdown(mut self) {
        self.worker.shutdown();
    }

    fn settings_uri(&self) -> &'static str {
        settings_uri_for(self.page(), self.model.problem(self.page()))
    }

    fn status_line(&self) -> String {
        let page = self.page();
        if self.model.loading(page) {
            return "正在读取…".into();
        }
        if let Some(problem) = self.model.problem(page) {
            return problem_title(problem).into();
        }
        if self.model.row_count(page) == 0 && self.model.settled(page) {
            return empty_title(page).into();
        }
        match page {
            Page::Wifi => self
                .model
                .wifi()
                .items
                .iter()
                .find(|network| network.connected)
                .map(|network| format!("已连接：{}", network.ssid))
                .unwrap_or_else(|| "未连接任何 Wi-Fi".into()),
            Page::Bluetooth => {
                let devices = &self.model.bluetooth().items;
                let connected = devices.iter().filter(|device| device.connected).count();
                format!("{connected} 台已连接 · {} 台已配对", devices.len())
            }
        }
    }

    fn content_height(&self, width_logical: f32) -> f32 {
        let _ = width_logical;
        let rows = self.model.row_count(self.page());
        if rows == 0 {
            CARD_H
        } else {
            rows as f32 * ROW_H + (rows.saturating_sub(1)) as f32 * ROW_GAP
        }
    }

    fn viewport_height(&self, height_logical: f32) -> f32 {
        (height_logical - HEADER - FOOTER - 12.0).max(80.0)
    }

    fn clamp_scroll(&mut self, height_logical: f32) {
        let max = (self.content_height(0.0) - self.viewport_height(height_logical)).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max);
    }

    fn hit_test(&self, x: i32, y: i32) -> Hit {
        for (area, hit) in &self.hits {
            if inside(*area, x, y) {
                return *hit;
            }
        }
        Hit::None
    }

    fn layout(&mut self, hdc: HDC, width: i32, height: i32, fonts: &Fonts) {
        let dpi = fonts.dpi;
        self.dpi = dpi;
        let w = logical(dpi, width);
        let h = logical(dpi, height);
        self.hits.clear();

        // Header.
        let title = rect(dpi, PAD, 14.0, w - PAD * 2.0 - BTN_W - 12.0, 30.0);
        text(
            hdc,
            title,
            self.page().title(),
            fonts.title,
            INK,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        let status_width = (w - PAD * 2.0 - BTN_W - 12.0).max(120.0);
        let status = rect(dpi, PAD, 46.0, status_width, 20.0);
        text(
            hdc,
            status,
            &self.status_line(),
            fonts.small,
            if self.model.problem(self.page()).is_some() {
                ERR
            } else {
                MUTED
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let refresh = rect(dpi, w - PAD - BTN_W, 18.0, BTN_W, BTN_H);
        self.hits.push((refresh, Hit::Refresh));
        let loading = self.model.loading(self.page());
        round_rect(
            hdc,
            refresh,
            px(dpi, 8.0),
            if loading { SURFACE_HI } else { SURFACE },
            BORDER,
        );
        text(
            hdc,
            refresh,
            if loading { "读取中" } else { "刷新" },
            fonts.strong,
            if loading { DIM } else { INK },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // Page tabs.
        let mut x = PAD;
        for page in Page::ALL {
            let tab = rect(dpi, x, 76.0, 96.0, 30.0);
            self.hits.push((tab, Hit::Tab(page)));
            let active = page == self.page();
            if active {
                round_rect(hdc, tab, px(dpi, 9.0), SURFACE_HI, BORDER);
                let underline = RECT {
                    left: tab.left + px(dpi, 12.0),
                    top: tab.bottom - px(dpi, 2.0),
                    right: tab.right - px(dpi, 12.0),
                    bottom: tab.bottom,
                };
                fill(hdc, underline, ACCENT);
            }
            text(
                hdc,
                tab,
                page.title(),
                fonts.strong,
                if active { ACCENT } else { MUTED },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            x += 104.0;
        }

        let settings = rect(dpi, w - PAD - 122.0, 76.0, 122.0, 30.0);
        self.hits.push((settings, Hit::Settings));
        text(
            hdc,
            settings,
            "Windows 设置 ↗",
            fonts.small,
            MUTED,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );

        // List / empty card, clipped to the viewport.
        let body_top = HEADER;
        let viewport_bottom = (h - FOOTER - 12.0).max(body_top + 80.0);
        let saved = unsafe { SaveDC(hdc) };
        unsafe {
            IntersectClipRect(
                hdc,
                px(dpi, PAD),
                px(dpi, body_top),
                px(dpi, w - PAD),
                px(dpi, viewport_bottom),
            );
        }
        let y0 = body_top - self.scroll;
        let rows = self.model.row_count(self.page());
        if rows == 0 {
            self.empty_card(hdc, y0, fonts);
        } else {
            self.rows(hdc, y0, fonts);
        }
        if saved != 0 {
            unsafe {
                RestoreDC(hdc, saved);
            }
        }

        // Scroll gutter.  It sits outside the card width, so it never covers a
        // badge, and it only appears when there is something to scroll.
        let max_scroll = (self.content_height(0.0) - self.viewport_height(h)).max(0.0);
        if max_scroll > 0.5 {
            let track = RECT {
                left: px(dpi, w - PAD + 6.0),
                top: px(dpi, body_top),
                right: px(dpi, w - PAD + 8.0),
                bottom: px(dpi, viewport_bottom),
            };
            fill(hdc, track, BORDER);
            let thumb_h = ((viewport_bottom - body_top) * self.viewport_height(h)
                / (self.viewport_height(h) + max_scroll))
                .max(24.0);
            let travel = (viewport_bottom - body_top) - thumb_h;
            let thumb_top = body_top
                + if max_scroll > 0.0 {
                    (self.scroll / max_scroll) * travel
                } else {
                    0.0
                };
            let thumb = RECT {
                left: px(dpi, w - PAD + 4.0),
                top: px(dpi, thumb_top),
                right: px(dpi, w - PAD + 10.0),
                bottom: px(dpi, thumb_top + thumb_h),
            };
            fill(hdc, thumb, MUTED);

            if self.scroll > 0.5 {
                let up = rect(dpi, w - PAD - 2.0, body_top + 2.0, 12.0, 18.0);
                self.hits.push((up, Hit::ScrollUp));
                chevron(hdc, up, true, MUTED);
            }
            if self.scroll < max_scroll - 0.5 {
                let down = rect(dpi, w - PAD - 2.0, viewport_bottom - 20.0, 12.0, 18.0);
                self.hits.push((down, Hit::ScrollDown));
                chevron(hdc, down, false, MUTED);
            }
        }

        // Footer.
        let divider = RECT {
            left: px(dpi, PAD),
            top: px(dpi, h - FOOTER),
            right: px(dpi, w - PAD),
            bottom: px(dpi, h - FOOTER + 1.0),
        };
        fill(hdc, divider, BORDER);
        let note = rect(dpi, PAD, h - FOOTER + 8.0, w - PAD * 2.0 - 110.0, 22.0);
        text(
            hdc,
            note,
            footer_note(self.page()),
            fonts.small,
            DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        let count = rect(dpi, w - PAD - 100.0, h - FOOTER + 8.0, 100.0, 22.0);
        text(
            hdc,
            count,
            &count_label(self.page(), rows),
            fonts.small,
            MUTED,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
    }

    fn empty_card(&mut self, hdc: HDC, y: f32, fonts: &Fonts) {
        let dpi = fonts.dpi;
        let w = logical(dpi, self.client_width);
        let card = rect(dpi, PAD, y, w - PAD * 2.0, CARD_H);
        round_rect(hdc, card, px(dpi, 12.0), SURFACE, BORDER);

        let page = self.page();
        let problem = self.model.problem(page);
        let (dot_color, title, detail) = if self.model.loading(page) {
            (
                ACCENT,
                "正在读取…".to_string(),
                "后台线程读取；窗口保持响应，超时会给出单独提示。".to_string(),
            )
        } else if let Some(problem) = problem {
            (
                ERR,
                problem_title(problem).to_string(),
                problem_detail(page, problem),
            )
        } else if self.model.is_empty_result(page) {
            (
                WARN,
                empty_title(page).to_string(),
                empty_detail(page).into(),
            )
        } else {
            (
                MUTED,
                "尚未读取".to_string(),
                "点击刷新读取当前状态。".to_string(),
            )
        };

        dot(
            hdc,
            card.left + px(dpi, 22.0),
            card.top + px(dpi, 28.0),
            px(dpi, 4.0),
            dot_color,
        );
        let title_rect = RECT {
            left: card.left + px(dpi, 36.0),
            top: card.top + px(dpi, 14.0),
            right: card.right - px(dpi, 16.0),
            bottom: card.top + px(dpi, 42.0),
        };
        text(
            hdc,
            title_rect,
            &title,
            fonts.strong,
            INK,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        let body = RECT {
            left: card.left + px(dpi, 22.0),
            top: card.top + px(dpi, 48.0),
            right: card.right - px(dpi, 20.0),
            bottom: card.bottom - px(dpi, 48.0),
        };
        text(
            hdc,
            body,
            &detail,
            fonts.small,
            MUTED,
            DT_LEFT | DT_TOP | DT_WORDBREAK,
        );
        let link = RECT {
            left: card.left + px(dpi, 22.0),
            top: card.bottom - px(dpi, 40.0),
            right: card.left + px(dpi, 210.0),
            bottom: card.bottom - px(dpi, 10.0),
        };
        text(
            hdc,
            link,
            "打开 Windows 设置 ↗",
            fonts.strong,
            ACCENT,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        self.hits.push((link, Hit::Settings));
    }

    fn rows(&mut self, hdc: HDC, y0: f32, fonts: &Fonts) {
        let dpi = fonts.dpi;
        let w = logical(dpi, self.client_width);
        let mut y = y0;
        for index in 0..self.model.row_count(self.page()) {
            let card = rect(dpi, PAD, y, w - PAD * 2.0, ROW_H);
            let connected = match self.page() {
                Page::Wifi => self.model.wifi().items[index].connected,
                Page::Bluetooth => self.model.bluetooth().items[index].connected,
            };
            round_rect(
                hdc,
                card,
                px(dpi, 12.0),
                if self.hover_row == Some(index) {
                    SURFACE_HI
                } else {
                    SURFACE
                },
                if connected { BORDER_ON } else { BORDER },
            );
            match self.page() {
                Page::Wifi => wifi_row(hdc, card, &self.model.wifi().items[index], fonts),
                Page::Bluetooth => bt_row(hdc, card, &self.model.bluetooth().items[index], fonts),
            }
            self.hits.push((card, Hit::Row(index)));
            y += ROW_H + ROW_GAP;
        }
    }
}

fn wifi_row(hdc: HDC, card: RECT, network: &WifiNetwork, fonts: &Fonts) {
    let dpi = fonts.dpi;
    let cx = card.left + px(dpi, 34.0);
    let cy = (card.top + card.bottom) / 2;
    signal_ring(
        hdc,
        cx,
        cy,
        px(dpi, 15.0),
        network.signal,
        if network.connected { ACCENT } else { MUTED },
    );
    let name = RECT {
        left: card.left + px(dpi, 62.0),
        top: card.top + px(dpi, 10.0),
        right: card.right - px(dpi, 116.0),
        bottom: card.top + px(dpi, 35.0),
    };
    text(
        hdc,
        name,
        &network.ssid,
        fonts.strong,
        INK,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    let meta = RECT {
        left: card.left + px(dpi, 62.0),
        top: card.top + px(dpi, 35.0),
        right: card.right - px(dpi, 116.0),
        bottom: card.top + px(dpi, 56.0),
    };
    let detail = format!(
        "{} · {}",
        security_label(network.secured),
        if network.known {
            "已保存"
        } else {
            "未保存"
        }
    );
    text(
        hdc,
        meta,
        &detail,
        fonts.small,
        MUTED,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    if network.connected {
        let badge = RECT {
            left: card.right - px(dpi, 84.0),
            top: card.top + px(dpi, 20.0),
            right: card.right - px(dpi, 16.0),
            bottom: card.top + px(dpi, 44.0),
        };
        round_rect(hdc, badge, px(dpi, 12.0), ACCENT_BG, BORDER_ON);
        text(
            hdc,
            badge,
            "已连接",
            fonts.small,
            ACCENT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    } else {
        let signal = RECT {
            left: card.right - px(dpi, 76.0),
            top: card.top + px(dpi, 20.0),
            right: card.right - px(dpi, 16.0),
            bottom: card.top + px(dpi, 44.0),
        };
        text(
            hdc,
            signal,
            &signal_label(network.signal),
            fonts.small,
            MUTED,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
    }
}

fn bt_row(hdc: HDC, card: RECT, device: &BtDevice, fonts: &Fonts) {
    let dpi = fonts.dpi;
    let cx = card.left + px(dpi, 34.0);
    let cy = (card.top + card.bottom) / 2;
    bluetooth_mark(
        hdc,
        cx,
        cy,
        px(dpi, 8.0),
        if device.connected { ACCENT } else { MUTED },
    );
    let name = RECT {
        left: card.left + px(dpi, 62.0),
        top: card.top + px(dpi, 10.0),
        right: card.right - px(dpi, 116.0),
        bottom: card.top + px(dpi, 35.0),
    };
    text(
        hdc,
        name,
        &device.name,
        fonts.strong,
        INK,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    let meta = RECT {
        left: card.left + px(dpi, 62.0),
        top: card.top + px(dpi, 35.0),
        right: card.right - px(dpi, 116.0),
        bottom: card.top + px(dpi, 56.0),
    };
    text(
        hdc,
        meta,
        if device.connected {
            "已连接 · 经典蓝牙"
        } else {
            "已配对 · 未连接"
        },
        fonts.small,
        MUTED,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    let badge = RECT {
        left: card.right - px(dpi, 84.0),
        top: card.top + px(dpi, 20.0),
        right: card.right - px(dpi, 16.0),
        bottom: card.top + px(dpi, 44.0),
    };
    if device.connected {
        round_rect(hdc, badge, px(dpi, 12.0), ACCENT_BG, BORDER_ON);
        text(
            hdc,
            badge,
            "已连接",
            fonts.small,
            ACCENT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    } else {
        round_rect(hdc, badge, px(dpi, 12.0), SURFACE_HI, BORDER);
        text(
            hdc,
            badge,
            "已配对",
            fonts.small,
            MUTED,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }
}

struct Fonts {
    title: HFONT,
    body: HFONT,
    small: HFONT,
    strong: HFONT,
    dpi: u32,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        let create = |size: f32, weight: u32| unsafe {
            CreateFontW(
                -px(dpi, size),
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                wide("Microsoft YaHei UI").as_ptr(),
            )
        };
        Self {
            title: create(19.0, FW_SEMIBOLD),
            body: create(13.5, FW_NORMAL),
            small: create(11.5, FW_NORMAL),
            strong: create(13.5, FW_SEMIBOLD),
            dpi,
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for font in [self.title, self.body, self.small, self.strong] {
                if font != 0 {
                    DeleteObject(font as _);
                }
            }
        }
    }
}

fn fill(hdc: HDC, area: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        if brush != 0 {
            FillRect(hdc, &area, brush);
            DeleteObject(brush as _);
        }
    }
}

fn round_rect(hdc: HDC, area: RECT, radius: i32, fill_color: u32, stroke: u32) {
    unsafe {
        let brush = CreateSolidBrush(fill_color);
        let pen = CreatePen(PS_SOLID, 1, stroke);
        if brush == 0 || pen == 0 {
            if brush != 0 {
                DeleteObject(brush as _);
            }
            if pen != 0 {
                DeleteObject(pen as _);
            }
            return;
        }
        let old_brush = SelectObject(hdc, brush as _);
        let old_pen = SelectObject(hdc, pen as _);
        RoundRect(
            hdc,
            area.left,
            area.top,
            area.right,
            area.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        DeleteObject(pen as _);
        DeleteObject(brush as _);
    }
}

fn text(hdc: HDC, area: RECT, value: &str, font: HFONT, color: u32, format: u32) {
    if value.is_empty() {
        return;
    }
    let units = wide(value);
    unsafe {
        let old = SelectObject(hdc, font as _);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        let mut area = area;
        DrawTextW(
            hdc,
            units.as_ptr(),
            (units.len() - 1) as i32,
            &mut area,
            format | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
    }
}

fn dot(hdc: HDC, cx: i32, cy: i32, radius: i32, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let pen = CreatePen(PS_SOLID, 1, color);
        if brush == 0 || pen == 0 {
            return;
        }
        let old_brush = SelectObject(hdc, brush as _);
        let old_pen = SelectObject(hdc, pen as _);
        Ellipse(hdc, cx - radius, cy - radius, cx + radius, cy + radius);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        DeleteObject(brush as _);
        DeleteObject(pen as _);
    }
}

fn signal_ring(hdc: HDC, cx: i32, cy: i32, radius: i32, signal: u8, color: u32) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, BORDER);
        let hollow = GetStockObject(HOLLOW_BRUSH);
        let old_pen = SelectObject(hdc, pen as _);
        let old_brush = SelectObject(hdc, hollow);
        Ellipse(hdc, cx - radius, cy - radius, cx + radius, cy + radius);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(pen as _);
    }
    let level = ((signal.min(100) as u32 + 12) / 25).clamp(0, 4) as i32;
    let bar_w = (radius / 5).max(2);
    let gap = (radius / 7).max(1);
    let base = cy + radius / 3;
    for index in 0..4 {
        let height = ((radius as f32 * 0.30) * (index + 1) as f32).max(2.0) as i32;
        let left = cx - (bar_w * 2 + gap * 3) / 2 + index * (bar_w + gap);
        let bar = RECT {
            left,
            top: base - height,
            right: left + bar_w,
            bottom: base,
        };
        fill(hdc, bar, if index < level { color } else { BORDER });
    }
}

fn bluetooth_mark(hdc: HDC, cx: i32, cy: i32, size: i32, color: u32) {
    let w = size;
    let h = size * 2;
    unsafe {
        let pen = CreatePen(PS_SOLID, 2, color);
        if pen == 0 {
            return;
        }
        let old = SelectObject(hdc, pen as _);
        MoveToEx(hdc, cx, cy - h / 2, std::ptr::null_mut());
        LineTo(hdc, cx + w, cy - h / 4);
        LineTo(hdc, cx - w, cy + h / 4);
        MoveToEx(hdc, cx, cy - h / 2, std::ptr::null_mut());
        LineTo(hdc, cx - w, cy - h / 4);
        LineTo(hdc, cx + w, cy + h / 4);
        MoveToEx(hdc, cx, cy - h / 2, std::ptr::null_mut());
        LineTo(hdc, cx, cy + h / 2);
        SelectObject(hdc, old);
        DeleteObject(pen as _);
    }
}

fn chevron(hdc: HDC, area: RECT, up: bool, color: u32) {
    let cx = (area.left + area.right) / 2;
    let cy = (area.top + area.bottom) / 2;
    let arm = ((area.right - area.left) / 3).max(3);
    let direction = if up { -1 } else { 1 };
    unsafe {
        let pen = CreatePen(PS_SOLID, 2, color);
        if pen == 0 {
            return;
        }
        let old = SelectObject(hdc, pen as _);
        MoveToEx(
            hdc,
            cx - arm,
            cy - direction * arm / 2,
            std::ptr::null_mut(),
        );
        LineTo(hdc, cx, cy + direction * arm / 2);
        LineTo(hdc, cx + arm, cy - direction * arm / 2);
        SelectObject(hdc, old);
        DeleteObject(pen as _);
    }
}

fn open_settings(uri: &str) {
    let operation = wide("open");
    let target = wide(uri);
    unsafe {
        ShellExecuteW(
            0,
            operation.as_ptr(),
            target.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

fn activate(hwnd: HWND, hit: Hit) {
    match hit {
        Hit::Refresh => {
            let refreshed = APP.with(|slot| {
                let mut guard = slot.borrow_mut();
                if let Some(app) = guard.as_mut() {
                    let page = app.page();
                    app.refresh(page);
                    true
                } else {
                    false
                }
            });
            if refreshed {
                unsafe {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
        Hit::Tab(page) => {
            APP.with(|slot| {
                let mut guard = slot.borrow_mut();
                if let Some(app) = guard.as_mut() {
                    app.model.set_page(page);
                    app.scroll = 0.0;
                    app.hover_row = None;
                    // The first time a page is opened, read it.  Later tab
                    // switches reuse the result until the user refreshes.
                    if !app.model.settled(page) {
                        app.refresh(page);
                    }
                }
            });
            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        Hit::Settings => {
            let uri = APP.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .map(|app| app.settings_uri().to_string())
                    .unwrap_or_else(|| "ms-settings:".to_string())
            });
            open_settings(&uri);
        }
        Hit::ScrollUp => {
            APP.with(|slot| {
                if let Some(app) = slot.borrow_mut().as_mut() {
                    app.scroll = (app.scroll - 48.0).max(0.0);
                }
            });
            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        Hit::ScrollDown => {
            let mut client: RECT = unsafe { std::mem::zeroed() };
            unsafe {
                GetClientRect(hwnd, &mut client);
            }
            APP.with(|slot| {
                if let Some(app) = slot.borrow_mut().as_mut() {
                    let dpi = app.dpi.max(96);
                    app.scroll += 48.0;
                    app.clamp_scroll(logical(dpi, client.bottom));
                }
            });
            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        Hit::Row(_) | Hit::None => {}
    }
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let width = client.right.max(1);
        let height = client.bottom.max(1);
        fill(hdc, client, BG);

        let dpi = GetDpiForWindow(hwnd).max(96);
        let fonts = Fonts::new(dpi);
        let memory = CreateCompatibleDC(hdc);
        let bitmap = CreateCompatibleBitmap(hdc, width, height);
        if memory != 0 && bitmap != 0 {
            let old = SelectObject(memory, bitmap as _);
            let buffer = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            fill(memory, buffer, BG);
            APP.with(|slot| {
                if let Some(app) = slot.borrow_mut().as_mut() {
                    app.client_width = width;
                    app.layout(memory, width, height, &fonts);
                }
            });
            BitBlt(hdc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
            SelectObject(memory, old);
            DeleteObject(bitmap as _);
            DeleteDC(memory);
        }
        EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            unsafe {
                SetTimer(hwnd, TIMER_ID, POLL_MS, None);
            }
            0
        }
        WM_TIMER if wparam == TIMER_ID => {
            let changed =
                APP.with(|slot| slot.borrow_mut().as_mut().map(App::pump).unwrap_or(false));
            if changed {
                unsafe {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_APP_RADIO => {
            let changed =
                APP.with(|slot| slot.borrow_mut().as_mut().map(App::pump).unwrap_or(false));
            if changed {
                unsafe {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            let mut client: RECT = unsafe { std::mem::zeroed() };
            unsafe {
                GetClientRect(hwnd, &mut client);
            }
            APP.with(|slot| {
                if let Some(app) = slot.borrow_mut().as_mut() {
                    app.clamp_scroll(logical(app.dpi.max(96), client.bottom));
                }
            });
            0
        }
        WM_DPICHANGED => {
            let dpi = (wparam & 0xffff) as u32;
            APP.with(|slot| {
                if let Some(app) = slot.borrow_mut().as_mut() {
                    app.dpi = dpi;
                }
            });
            unsafe {
                let suggested = lparam as *const RECT;
                if !suggested.is_null() {
                    let area = *suggested;
                    SetWindowPos(
                        hwnd,
                        0,
                        area.left,
                        area.top,
                        area.right - area.left,
                        area.bottom - area.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_GETMINMAXINFO => {
            let info = lparam as *mut MINMAXINFO;
            if !info.is_null() {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                unsafe {
                    (*info).ptMinTrackSize.x = px(dpi, MIN_W);
                    (*info).ptMinTrackSize.y = px(dpi, MIN_H);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xffff) as i16 as i32;
            let y = (lparam >> 16) as i16 as i32;
            let changed = APP.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(app) = guard.as_mut() else {
                    return false;
                };
                let next = match app.hit_test(x, y) {
                    Hit::Row(index) => Some(index),
                    _ => None,
                };
                if app.hover_row != next {
                    app.hover_row = next;
                    true
                } else {
                    false
                }
            });
            if changed {
                unsafe {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xffff) as i16 as i32;
            let y = (lparam >> 16) as i16 as i32;
            let pressed = APP.with(|slot| {
                let mut guard = slot.borrow_mut();
                let app = guard.as_mut()?;
                let hit = app.hit_test(x, y);
                if hit != Hit::None {
                    app.pressed = Some(hit);
                    Some(hit)
                } else {
                    None
                }
            });
            if pressed.is_some() {
                unsafe {
                    SetCapture(hwnd);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let x = (lparam & 0xffff) as i16 as i32;
            let y = (lparam >> 16) as i16 as i32;
            let released = APP.with(|slot| {
                let mut guard = slot.borrow_mut();
                let app = guard.as_mut()?;
                let pressed = app.pressed.take();
                let hit = app.hit_test(x, y);
                if pressed == Some(hit) {
                    Some(hit)
                } else {
                    None
                }
            });
            unsafe {
                ReleaseCapture();
            }
            if let Some(hit) = released {
                activate(hwnd, hit);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xffff) as i16 as i32;
            let mut client: RECT = unsafe { std::mem::zeroed() };
            unsafe {
                GetClientRect(hwnd, &mut client);
            }
            APP.with(|slot| {
                if let Some(app) = slot.borrow_mut().as_mut() {
                    let dpi = app.dpi.max(96);
                    app.scroll = (app.scroll - delta as f32 / 120.0 * 48.0).max(0.0);
                    app.clamp_scroll(logical(dpi, client.bottom));
                }
            });
            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            match wparam as u16 {
                VK_ESCAPE => unsafe {
                    DestroyWindow(hwnd);
                },
                VK_F5 => activate(hwnd, Hit::Refresh),
                VK_TAB => {
                    let next = APP.with(|slot| {
                        let mut guard = slot.borrow_mut();
                        let app = guard.as_mut()?;
                        let next = match app.page() {
                            Page::Wifi => Page::Bluetooth,
                            Page::Bluetooth => Page::Wifi,
                        };
                        app.model.set_page(next);
                        app.scroll = 0.0;
                        app.hover_row = None;
                        if !app.model.settled(next) {
                            app.refresh(next);
                        }
                        Some(())
                    });
                    if next.is_some() {
                        unsafe {
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                }
                VK_UP | VK_DOWN => {
                    let mut client: RECT = unsafe { std::mem::zeroed() };
                    unsafe {
                        GetClientRect(hwnd, &mut client);
                    }
                    APP.with(|slot| {
                        if let Some(app) = slot.borrow_mut().as_mut() {
                            let dpi = app.dpi.max(96);
                            let step = if wparam as u16 == VK_UP { -48.0 } else { 48.0 };
                            app.scroll = (app.scroll + step).max(0.0);
                            app.clamp_scroll(logical(dpi, client.bottom));
                        }
                    });
                    unsafe {
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_ID);
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
