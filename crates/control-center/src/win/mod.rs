//! The native controls and their accessibility names are shared by the actual UI and smoke test.
#[cfg(test)]
#[path = "test_thread.rs"]
mod g2_test_thread;
mod capture;
#[cfg(any(test, feature = "d07-qa"))]
mod device_qa;
mod tray_action;
mod system;
mod tray_page;
mod tray_qa;
mod tray_read;
mod visual;
use crate::{
    model::{Center, Tab},
    Bounds,
};
use harbor_radio_panel::{
    model::{settings_uri_for, BtDevice, LoadResult, Outcome, Page, WifiNetwork},
    RadioWorker, WM_APP_RADIO,
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    path::Path,
    ptr::null,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::DRAWITEMSTRUCT,
        HiDpi::*,
        Input::KeyboardAndMouse::{EnableWindow, SetFocus, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

const NAV: [(i32, Tab, &str); 4] = [
    (11, Tab::Home, "总览"),
    (12, Tab::Wifi, "Wi-Fi"),
    (13, Tab::Bluetooth, "蓝牙"),
    (14, Tab::Tray, "系统托盘"),
];
const KICK: i32 = 71;
const SETTINGS: i32 = 72;
const READ_TRAY: i32 = 73;
const TITLE: i32 = 31;
const STATUS: i32 = 32;
const BODY: i32 = 33;
const BRAND: i32 = 34;
const IDS: [i32; 19] = [
    BRAND,
    11,
    12,
    13,
    14,
    TITLE,
    STATUS,
    BODY,
    tray_page::VIEW,
    tray_page::LABEL,
    tray_page::FILTER,
    tray_page::CLEAR,
    tray_page::LIST,
    tray_page::EMPTY,
    tray_page::DETAIL,
    tray_page::FAVORITE,
    READ_TRAY,
    KICK,
    SETTINGS,
];
const TIMER: usize = 41;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn px(v: i32, dpi: u32) -> i32 {
    (i64::from(v) * i64::from(dpi) / 96) as i32
}
fn dpi(h: HWND) -> u32 {
    tray_qa::layout_dpi().unwrap_or_else(|| unsafe { GetDpiForWindow(h).max(96) })
}
struct App {
    model: Center,
    // The worker owns one independent lane for each radio page, created on the first refresh.
    worker: Option<Box<dyn crate::devices::DeviceFacade>>,
    fixture: bool,
    visual: bool,
    requests: usize,
    shell_actions: usize,
    tray_reads: usize,
    tray: tray_read::TrayRead,
    tray_action: tray_action::Pending,
    rows: tray_page::Rows,
    bookmarks: tray_page::Bookmarks,
    showing_tray: bool,
    high_contrast: bool,
    note: Option<String>,
    fonts: [HFONT; 3],
    visual_fonts: (HFONT, HFONT),
    visual_brush: HBRUSH,
}
impl Drop for App {
    fn drop(&mut self) {
        for font in self.fonts {
            if font != 0 {
                unsafe {
                    DeleteObject(font);
                }
            }
        }
        for font in [self.visual_fonts.0, self.visual_fonts.1] {
            if font != 0 {
                unsafe {
                    DeleteObject(font);
                }
            }
        }
        if self.visual_brush != 0 {
            unsafe {
                DeleteObject(self.visual_brush);
            }
        }
    }
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
fn app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}
fn text(h: HWND, id: i32, s: &str) {
    unsafe {
        SetWindowTextW(GetDlgItem(h, id), wide(s).as_ptr());
    }
}
fn render(h: HWND) {
    if tray_page::active() {
        tray_page::render(h);
        return;
    }
    tray_page::leave(h);
    let Some((v, tab, note, loading)) = app(|a| {
        let mut view = a.model.view();
        if a.model.tab == Tab::Tray {
            let d = a.tray.describe();
            view.summary = d.status;
            let mut lines = a
                .tray
                .items()
                .iter()
                .map(|s| format!("•  {s}"))
                .collect::<Vec<_>>();
            lines.push(d.detail);
            lines.push(view.body);
            view.body = lines.join("\r\n");
        }
        (
            view,
            a.model.tab,
            a.note.clone(),
            a.model
                .tab
                .radio()
                .is_some_and(|p| a.model.radio.loading(p)),
        )
    }) else {
        return;
    };
    text(h, TITLE, v.title);
    text(h, STATUS, note.as_deref().unwrap_or(&v.summary));
    text(h, BODY, &v.body);
    text(
        h,
        KICK,
        match tab {
            Tab::Tray => "聚焦托盘 · Win+B",
            Tab::Bluetooth => "刷新蓝牙设备",
            _ => "刷新 Wi-Fi 网络",
        },
    );
    text(
        h,
        SETTINGS,
        match tab {
            Tab::Tray => "打开任务栏设置",
            _ => "打开系统设置",
        },
    );
    let visual_home = app(|a| a.visual && a.model.tab == Tab::Home).unwrap_or(false);
    visual::set_card_style(h, visual_home);
    unsafe {
        text(h, READ_TRAY, "读取可访问项");
        ShowWindow(
            GetDlgItem(h, READ_TRAY),
            if tab == Tab::Tray { SW_SHOWNA } else { SW_HIDE },
        );
        EnableWindow(
            GetDlgItem(h, READ_TRAY),
            i32::from(!app(|a| a.tray.busy()).unwrap_or(false)),
        );
        layout(h);
        for id in [KICK, SETTINGS] {
            ShowWindow(
                GetDlgItem(h, id),
                if tab == Tab::Home { SW_HIDE } else { SW_SHOWNA },
            );
        }
        EnableWindow(GetDlgItem(h, KICK), (!loading) as i32);
        for (id, nav_tab, s) in NAV {
            if !(visual_home && (id == visual::CARD_WIFI || id == visual::CARD_BLUETOOTH)) {
                text(
                    h,
                    id,
                    &if nav_tab == tab {
                        format!("●  {s}")
                    } else {
                        s.into()
                    },
                );
            }
        }
        for id in [TITLE, STATUS, BODY] {
            ShowWindow(
                GetDlgItem(h, id),
                if visual_home { SW_HIDE } else { SW_SHOWNA },
            );
        }
        // In the visual overview the brand becomes the window header; the
        // buttons are the two cards and the tray entry remains a normal tab.
        ShowWindow(
            GetDlgItem(h, 11),
            if visual_home { SW_HIDE } else { SW_SHOWNA },
        );
        ShowWindow(GetDlgItem(h, 14), SW_SHOWNA);
        if visual_home {
            visual::sync_names(h);
        }
        layout(h);
    }
}
fn style_fonts(h: HWND) {
    unsafe {
        let d = dpi(h);
        let new = [(14, 400), (24, 600), (12, 600)].map(|(v, weight)| {
            CreateFontW(
                -px(v, d),
                0,
                0,
                0,
                weight,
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
        });
        for id in IDS {
            let f = new[match id {
                TITLE => 1,
                BRAND => 2,
                _ => 0,
            }];
            SendMessageW(
                GetDlgItem(h, id),
                WM_SETFONT,
                if f == 0 {
                    GetStockObject(DEFAULT_GUI_FONT)
                } else {
                    f
                } as usize,
                1,
            );
        }
        if let Some(old) = app(|a| std::mem::replace(&mut a.fonts, new)) {
            for f in old {
                if f != 0 {
                    DeleteObject(f);
                }
            }
        } else {
            for f in new {
                if f != 0 {
                    DeleteObject(f);
                }
            }
        }
        let card_title = CreateFontW(
            -px(16, d),
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        let card_status = CreateFontW(
            -px(12, d),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        let brush = CreateSolidBrush(visual::live_background());
        let old = app(|a| {
            (
                std::mem::replace(&mut a.visual_fonts.0, card_title),
                std::mem::replace(&mut a.visual_fonts.1, card_status),
                std::mem::replace(&mut a.visual_brush, brush),
            )
        });
        if let Some((old_title, old_status, old_brush)) = old {
            for object in [old_title, old_status, old_brush] {
                if object != 0 {
                    DeleteObject(object);
                }
            }
        } else {
            for object in [card_title, card_status, brush] {
                if object != 0 {
                    DeleteObject(object);
                }
            }
        }
    }
}
fn layout(h: HWND) {
    unsafe {
        let d = dpi(h);
        let mut r: RECT = zeroed();
        GetClientRect(h, &mut r);
        let w = r.right * 96 / d as i32;
        let height = r.bottom * 96 / d as i32;
        let inner = (w - 40).max(80);
        let visual_home = app(|a| a.visual && a.model.tab == Tab::Home).unwrap_or(false);
        let mv = |id, x, y, w: i32, v: i32| {
            let c = GetDlgItem(h, id);
            if c != 0 {
                MoveWindow(c, px(x, d), px(y, d), px(w.max(1), d), px(v.max(1), d), 1);
            }
        };
        if tray_page::active() {
            tray_page::geometry(h, d, inner, height);
            return;
        }
        mv(BRAND, 20, 12, inner, 19);
        if visual_home {
            visual::layout(h, d, inner);
            mv(14, 20, height - 44, inner, 30);
            return;
        }
        let cell = (inner - 18) / 4;
        for (i, (id, _, _)) in NAV.iter().enumerate() {
            mv(*id, 20 + i as i32 * (cell + 6), 39, cell, 32)
        }
        mv(TITLE, 20, 83, inner, 34);
        mv(STATUS, 21, 123, inner, 40);
        mv(BODY, 20, 167, inner, (height - 228).max(20));
        if app(|a| a.model.tab) == Some(Tab::Tray) {
            let third = (inner - 14) / 3;
            for (i, id) in [READ_TRAY, KICK, SETTINGS].into_iter().enumerate() {
                mv(id, 20 + (7 + third) * i as i32, height - 48, third, 32)
            }
        } else {
            let half = (inner - 8) / 2;
            mv(KICK, 20, height - 48, half, 32);
            mv(SETTINGS, 28 + half, height - 48, inner - half - 8, 32);
        }
    }
}
fn poll(h: HWND) {
    let changed = app(|a| {
        let mut changed = false;
        if let Some(w) = &a.worker {
            for r in w.try_results() {
                changed |= a.model.apply(r);
            }
        }
        let now = Instant::now();
        for p in Page::ALL {
            changed |= a.model.radio.poll_timeout(p, now).is_some();
        }
        changed |= a.tray.poll(now);
        if let Some(result) = a.tray_action.poll(now) {
            a.note = Some(result);
            changed = true;
        }
        if !a.model.radio.any_loading() && !a.tray.busy() && !a.tray_action.busy() {
            unsafe {
                KillTimer(h, TIMER);
            }
        }
        changed
    });
    if changed == Some(true) {
        render(h)
    }
}
fn action(h: HWND, id: i32) {
    if let Some((_, tab, _)) = NAV.iter().find(|(n, _, _)| *n == id) {
        let from_tray = tray_page::active();
        let visual_home = app(|a| a.visual && *tab == Tab::Home).unwrap_or(false);
        app(|a| {
            a.model.tab = *tab;
            a.note = None
        });
        render(h);
        if tray_page::active() {
            unsafe {
                tray_page::focus_on_entry(h);
            }
        }
        if visual_home {
            // The old Home tab is hidden in the visual overview; keep keyboard
            // focus on a visible control instead of the now-hidden button.
            unsafe {
                SetFocus(GetDlgItem(
                    h,
                    if from_tray { 14 } else { visual::CARD_WIFI },
                ));
            }
        }
        return;
    }
    let Some((tab, fixture)) = app(|a| (a.model.tab, a.fixture)) else {
        return;
    };
    if id == READ_TRAY && tab == Tab::Tray {
        app(|a| {
            if a.tray.busy() {
                return;
            }
            a.tray_reads += 1;
            a.bookmarks.reload(h);
            a.note = None;
            if a.fixture {
                a.tray.finish(Ok(vec!["离线样例 · 状态图标".into()]));
            } else if unsafe { SetTimer(h, TIMER, 200, None) } == 0 {
                a.note = Some("无法启动托盘读取计时器".into());
            } else if let Err(e) = a.tray.start_native() {
                a.note = Some(e);
            }
        });
        render(h);
        return;
    }
    if id == KICK && tab.radio().is_some() {
        app(|a| {
            let Some(r) = a.model.refresh(Instant::now()) else {
                return;
            };
            a.note = None;
            a.requests += 1;
            if a.fixture {
                let outcome = match r.page {
                    Page::Wifi => Outcome::Wifi(vec![
                        WifiNetwork {
                            ssid: "离线样例 · 工作室".into(),
                            signal: 86,
                            secured: true,
                            connected: true,
                            known: true,
                        },
                        WifiNetwork {
                            ssid: "离线样例 · 访客".into(),
                            signal: 63,
                            secured: true,
                            connected: false,
                            known: false,
                        },
                    ]),
                    Page::Bluetooth => Outcome::Bluetooth(vec![BtDevice {
                        name: "离线样例 · 音响".into(),
                        connected: true,
                        paired: true,
                    }]),
                };
                a.model.apply(LoadResult {
                    page: r.page,
                    generation: r.generation,
                    outcome,
                });
                return;
            }
            if unsafe { SetTimer(h, TIMER, 200, None) } == 0 {
                a.model.radio.worker_stopped(r);
                return;
            }
            let slot = &mut a.worker;
            let result = (|| {
                if slot.is_none() {
                    *slot = Some(Box::new(RadioWorker::start(h as usize)?));
                }
                slot.as_ref()
                    .expect("initialized worker")
                    .request(r)
            })();
            if let Err(e) = result {
                a.model.radio.worker_stopped(r);
                a.note = Some(e)
            }
        });
        render(h);
        return;
    }
    if tab == Tab::Home || !(id == SETTINGS || (id == KICK && tab == Tab::Tray)) {
        return;
    }
    let effect = if id == SETTINGS {
        Some(tab.radio().map_or("ms-settings:taskbar", |p| {
            settings_uri_for(p, app(|a| a.model.radio.problem(p)).flatten())
        }))
    } else {
        None
    };
    app(|a| a.shell_actions += 1);
    let res = if fixture {
        Ok(())
    } else if let Some(uri) = effect {
        system::settings(h, uri)
    } else {
        system::focus_tray(h)
    };
    app(|a| {
        a.note = Some(match res {
            Ok(()) if fixture => "离线验收：仅记录操作，未调用 Windows。".into(),
            Ok(()) => "已向 Windows 发送请求。".into(),
            Err(e) => e,
        })
    });
    render(h);
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_SIZE => {
            layout(h);
            0
        }
        WM_SHOWWINDOW if w != 0 => {
            // Size and DPI changes have their own handlers. A move at the same DPI
            // does not change child coordinates and should not relayout every row.
            layout(h);
            0
        }
        WM_DPICHANGED => {
            if l != 0 {
                let r = &*(l as *const RECT);
                SetWindowPos(
                    h,
                    0,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            if GetDlgItem(h, BRAND) != 0 {
                style_fonts(h);
                let list = GetDlgItem(h, tray_page::LIST);
                if list != 0 {
                    SendMessageW(list, LB_SETITEMHEIGHT, 0, px(34, dpi(h)) as isize);
                }
                layout(h);
            }
            0
        }
        WM_GETMINMAXINFO if l != 0 => {
            let info = &mut *(l as *mut MINMAXINFO);
            let d = dpi(h);
            info.ptMinTrackSize = POINT {
                x: px(390, d),
                y: px(350, d),
            };
            0
        }
        WM_SETTINGCHANGE if w == SPI_SETHIGHCONTRAST as usize => {
            let new = tray_page::high_contrast();
            app(|a| a.high_contrast = new);
            if tray_page::active() {
                render(h);
                InvalidateRect(h, null(), 1);
            }
            0
        }
        WM_SYSCOLORCHANGE => {
            let new = tray_page::high_contrast();
            app(|a| a.high_contrast = new);
            style_fonts(h);
            visual::apply_chrome_and_skin(h);
            if tray_page::active() {
                render(h);
            }
            InvalidateRect(h, null(), 1);
            0
        }
        tray_page::BOOKMARK_READY => {
            app(|a| a.bookmarks.poll());
            if tray_page::active() {
                render(h);
            }
            0
        }
        WM_MEASUREITEM
            if l != 0
                && (*(l as *const windows_sys::Win32::UI::Controls::MEASUREITEMSTRUCT)).CtlID
                    == tray_page::LIST as u32 =>
        {
            (*(l as *mut windows_sys::Win32::UI::Controls::MEASUREITEMSTRUCT)).itemHeight =
                px(34, dpi(h)) as u32;
            1
        }
        WM_COMMAND
            if l != 0 && tray_page::active() && tray_page::OWN.contains(&((w & 0xffff) as i32)) =>
        {
            let id = (w & 0xffff) as i32;
            if GetDlgItem(h, id) == l {
                tray_page::notify(h, id, (w >> 16) as u32);
            }
            0
        }
        WM_COMMAND if l != 0 && w >> 16 == 0 => {
            let id = (w & 0xffff) as i32;
            if GetDlgItem(h, id) == l {
                action(h, id);
            }
            0
        }
        WM_DRAWITEM if l != 0 => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            if tray_page::draw(h, item) || visual::paint(h, item) {
                1
            } else {
                0
            }
        }
        WM_TIMER if w == TIMER => {
            poll(h);
            0
        }
        WM_APP_RADIO => {
            poll(h);
            0
        }
        WM_DESTROY => {
            KillTimer(h, TIMER);
            if app(|a| !a.fixture) == Some(true) {
                PostQuitMessage(0)
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if tray_page::active() => {
            tray_page::colors(w as HDC, GetDlgCtrlID(l))
        }
        WM_ERASEBKGND if tray_page::active() => {
            tray_page::background(h, w as HDC);
            1
        }
        WM_ERASEBKGND if app(|a| a.visual && a.model.tab == Tab::Home).unwrap_or(false) => {
            let brush = app(|a| a.visual_brush).unwrap_or(0);
            FillRect(
                w as HDC,
                &client_rect(h),
                if brush != 0 {
                    brush
                } else {
                    GetSysColorBrush(COLOR_BTNFACE)
                },
            );
            1
        }
        WM_CTLCOLORSTATIC if app(|a| a.visual).unwrap_or(false) => {
            let control = l as HWND;
            if control == GetDlgItem(h, BRAND) && app(|a| a.model.tab == Tab::Home).unwrap_or(false)
            {
                SetBkMode(w as HDC, TRANSPARENT as i32);
                SetTextColor(w as HDC, visual::live_ink());
                app(|a| a.visual_brush).unwrap_or(0)
            } else {
                DefWindowProcW(h, m, w, l)
            }
        }
        WM_SETTINGCHANGE => {
            style_fonts(h);
            visual::apply_chrome_and_skin(h);
            InvalidateRect(h, null(), 1);
            0
        }
        m if m != 0 && m == harbor_app_preferences::runtime::preferences_changed_message() => {
            style_fonts(h);
            visual::apply_chrome_and_skin(h);
            InvalidateRect(h, null(), 1);
            0
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
fn client_rect(h: HWND) -> RECT {
    let mut r: RECT = unsafe { zeroed() };
    unsafe {
        GetClientRect(h, &mut r);
    }
    r
}
fn winerr(label: &str) -> String {
    format!("{label}：{}", std::io::Error::last_os_error())
}
fn create_mode(fixture: bool, anchor: Option<Bounds>, visual: bool) -> Result<HWND, String> {
    unsafe {
        let inst = GetModuleHandleW(null());
        let class = wide("HarborDesk.ControlCenter.v1");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hIcon: LoadIconW(0, IDI_APPLICATION),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(winerr("注册控制中心"));
        }
        let monitor = if let Some(a) = anchor {
            MonitorFromRect(
                &RECT {
                    left: a.left,
                    top: a.top,
                    right: a.right,
                    bottom: a.bottom,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        } else {
            MonitorFromWindow(0, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err(winerr("读取工作区"));
        }
        let mut dx = 96;
        let mut dy = 96;
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) < 0 {
            dx = GetDpiForSystem().max(96)
        };
        if fixture {
            if let Some(d) = tray_qa::layout_dpi() {
                dx = d;
            }
        }
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let ex = WS_EX_CONTROLPARENT;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: px(500, dx),
            bottom: px(405, dx),
        };
        if AdjustWindowRectExForDpi(&mut r, style, 0, ex, dx) == 0 {
            return Err(winerr("计算窗口尺寸"));
        }
        let area = Bounds {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
        };
        let w = (r.right - r.left).min(area.width());
        let height = (r.bottom - r.top).min(area.height());
        let (x, y) = anchor.map_or(
            (
                area.left + (area.width() - w) / 2,
                area.top + (area.height() - height) / 2,
            ),
            |a| {
                let p = harbor_dock_core::popup::place(area, a, w, height, px(8, dx));
                (p.left, p.top)
            },
        );
        let h = CreateWindowExW(
            ex,
            class.as_ptr(),
            wide("HarborDesk · 控制中心").as_ptr(),
            style,
            x,
            y,
            w,
            height,
            0,
            0,
            inst,
            null(),
        );
        if h == 0 {
            return Err(winerr("创建控制中心"));
        }
        APP.with(|slot| {
            *slot.borrow_mut() = Some(App {
                model: Center::new(),
                worker: None,
                fixture,
                visual,
                requests: 0,
                shell_actions: 0,
                tray_reads: 0,
                tray: Default::default(),
                tray_action: Default::default(),
                rows: Default::default(),
                bookmarks: tray_page::Bookmarks::new(fixture),
                showing_tray: false,
                high_contrast: tray_page::high_contrast(),
                note: None,
                fonts: [0; 3],
                visual_fonts: (0, 0),
                visual_brush: 0,
            })
        });
        for id in IDS {
            let (class, title, sty, ex) = match id {
                BRAND => ("STATIC", "HARBORDESK    /    控制中心", 0, 0),
                TITLE | STATUS => ("STATIC", "", 0, 0),
                BODY => (
                    "EDIT",
                    "",
                    WS_TABSTOP | WS_VSCROLL | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
                    WS_EX_CLIENTEDGE,
                ),
                _ => tray_page::extra(id).unwrap_or(("BUTTON", "", WS_TABSTOP, 0)),
            };
            if CreateWindowExW(
                ex,
                wide(class).as_ptr(),
                wide(title).as_ptr(),
                WS_CHILD | WS_VISIBLE | sty,
                0,
                0,
                1,
                1,
                h,
                id as isize,
                inst,
                null(),
            ) == 0
            {
                let e = winerr("创建控件");
                DestroyWindow(h);
                APP.with(|s| s.borrow_mut().take());
                return Err(e);
            }
        }
        tray_page::init(h);
        style_fonts(h);
        layout(h);
        render(h);
        visual::apply_chrome_and_skin(h);
        Ok(h)
    }
}
pub fn run(anchor: Option<Bounds>) -> Result<(), String> {
    run_mode(anchor, false, None)
}
pub fn run_visual(anchor: Option<Bounds>) -> Result<(), String> {
    run_mode(anchor, true, None)
}
pub fn run_visual_with_facade(anchor: Option<Bounds>, facade: Box<dyn crate::devices::DeviceFacade>) -> Result<(), String> {
    run_mode(anchor, true, Some(facade))
}
#[cfg(any(test, feature = "d07-qa"))]
pub use device_qa::{device_self_check, native_device_self_check, native_input_self_check, observe_devices, production_self_check};
fn run_mode(anchor: Option<Bounds>, visual: bool, facade: Option<Box<dyn crate::devices::DeviceFacade>>) -> Result<(), String> {
    unsafe {
        let h = create_mode(false, anchor, visual)?;
        app(|a| a.worker = facade);
        ShowWindow(h, SW_SHOWNORMAL);
        UpdateWindow(h);
        // Focus only after ShowWindow: focusing a hidden window is a no-op.
        SetFocus(GetDlgItem(h, if visual { visual::CARD_WIFI } else { 11 }));
        let mut m: MSG = zeroed();
        let result = loop {
            let n = GetMessageW(&mut m, 0, 0, 0);
            if n < 0 {
                let e = winerr("控制中心消息循环");
                DestroyWindow(h);
                break Err(e);
            }
            if n == 0 {
                break Ok(());
            }
            if tray_page::dispatch_key(h, &m) {
                continue;
            }
            if m.message == WM_KEYDOWN && m.wParam == VK_ESCAPE as usize {
                PostMessageW(h, WM_CLOSE, 0, 0);
                continue;
            }
            if IsDialogMessageW(h, &m) == 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        };
        APP.with(|s| s.borrow_mut().take());
        result
    }
}
fn offline(path: Option<&Path>) -> Result<(), String> {
    offline_mode(false, path)
}
fn offline_mode(visual: bool, path: Option<&Path>) -> Result<(), String> {
    unsafe {
        let h = create_mode(true, None, visual)?;
        let res = (|| {
            let click = |id: i32| {
                SendMessageW(h, WM_COMMAND, id as usize, GetDlgItem(h, id));
            };
            let content = |id| {
                let mut b = [0u16; 512];
                let n = GetWindowTextW(GetDlgItem(h, id), b.as_mut_ptr(), 512);
                String::from_utf16_lossy(&b[..n as usize])
            };
            if IsWindowVisible(h) != 0 {
                return Err("测试窗口不应可见".into());
            }
            if visual {
                // IsWindowVisible is false for every child while the test
                // window itself is hidden; inspect the control's own style.
                let shown = |id| {
                    let child = GetDlgItem(h, id);
                    child != 0 && GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0
                };
                if !shown(12) || !shown(13) || shown(11) {
                    return Err("视觉总览没有显示两张卡片或仍显示旧总览页".into());
                }
                let style = GetWindowLongW(GetDlgItem(h, 12), GWL_STYLE) as u32;
                if style & BS_TYPEMASK as u32 != BS_OWNERDRAW as u32 {
                    return Err("视觉总览的 Wi-Fi 卡片不是 owner-draw".into());
                }
                if !visual::paints(h) {
                    return Err("视觉总览卡片未绘制".into());
                }
                let mut wifi: RECT = zeroed();
                let mut bluetooth: RECT = zeroed();
                if GetWindowRect(GetDlgItem(h, 12), &mut wifi) == 0
                    || GetWindowRect(GetDlgItem(h, 13), &mut bluetooth) == 0
                    || wifi.right - wifi.left < px(120, dpi(h))
                    || wifi.bottom - wifi.top < px(150, dpi(h))
                    || bluetooth.left <= wifi.left
                    || bluetooth.top != wifi.top
                {
                    return Err("两张卡片没有并排完成布局".into());
                }
                if !content(12).contains("尚未读取") || !content(13).contains("尚未读取") {
                    return Err("未读取状态没有出现在卡片上".into());
                }
                // Exercise the real owner-draw button, not just the parent's
                // WM_COMMAND shortcut, so click routing cannot regress.
                SendMessageW(GetDlgItem(h, 12), BM_CLICK, 0, 0);
                if app(|a| a.model.tab) != Some(Tab::Wifi) {
                    return Err("点击 Wi-Fi 卡片没有进入详情页".into());
                }
                click(11);
                SendMessageW(GetDlgItem(h, 13), BM_CLICK, 0, 0);
                if app(|a| a.model.tab) != Some(Tab::Bluetooth) {
                    return Err("点击蓝牙卡片没有进入详情页".into());
                }
                click(11);
            }
            for id in [12, 13, 14, 11, 12] {
                click(id);
            }
            if app(|a| (a.requests, a.shell_actions, a.worker.is_some())) != Some((0, 0, false)) {
                return Err("只切页时发生外部操作".into());
            }
            click(KICK);
            if !content(BODY).contains("离线样例 · 工作室") || !content(STATUS).contains("2 项")
            {
                return Err("合成网络结果未到达窗口".into());
            }
            if visual {
                click(11);
                if !content(12).contains("离线样例 · 工作室") {
                    return Err("网络结果没有回到视觉总览卡片".into());
                }
                if !content(12).contains("已读") || !content(13).contains("尚未读取") {
                    return Err("Wi-Fi 已读与蓝牙未读状态被混淆".into());
                }
                // Same hidden-parent caveat as above: check the child style.
                let wifi = GetDlgItem(h, 12);
                if wifi == 0 || GetWindowLongW(wifi, GWL_STYLE) as u32 & WS_VISIBLE == 0 {
                    return Err("视觉总览卡片在返回时消失".into());
                }
            }
            click(13);
            click(KICK);
            if !content(BODY).contains("离线样例 · 音响") {
                return Err("合成蓝牙结果未到达窗口".into());
            }
            click(14);
            click(READ_TRAY);
            if if visual {
                SendMessageW(GetDlgItem(h, tray_page::LIST), LB_GETCOUNT, 0, 0) != 1
                    || !content(tray_page::DETAIL).contains("离线样例 · 状态图标")
            } else {
                !content(BODY).contains("离线样例 · 状态图标")
            } {
                return Err("合成托盘名称未显示".into());
            }
            click(KICK);
            click(SETTINGS);
            if app(|a| a.shell_actions) != Some(2) {
                return Err("原生托盘操作未路由".into());
            }
            click(if visual { 11 } else { 12 });
            if let Some(path) = path {
                capture::save(h, path)?
            }
            Ok(())
        })();
        DestroyWindow(h);
        APP.with(|s| s.borrow_mut().take());
        res
    }
}
pub fn tray_frames(dir: &Path) -> Result<(), String> {
    std::fs::create_dir(dir).map_err(|e| e.to_string())?;
    tray_qa::capture_on_private_desktop(dir)
}
/// Capture the same tray states at 125% and 200% without changing `--tray-frames`.
pub fn tray_display_frames(dir: &Path) -> Result<(), String> {
    std::fs::create_dir(dir).map_err(|e| e.to_string())?;
    tray_qa::capture_display_on_private_desktop(dir)
}
pub fn self_check() -> Result<(), String> {
    offline(None)?;
    // The bridge owns this fixture and must not resolve Explorer in self-check mode.
    harbor_tray_bridge::self_check()
}
pub fn snapshot(path: &Path) -> Result<(), String> {
    offline(Some(path))
}
pub fn snapshot_visual(path: &Path) -> Result<(), String> {
    offline_mode(true, Some(path))
}
#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    const GR_GDIOBJECTS: u32 = 0;

    #[link(name = "user32")]
    extern "system" {
        fn GetGuiResources(hProcess: HANDLE, uiFlags: u32) -> u32;
    }

    #[test]
    fn hidden_tab_controls_only_dispatch_explicit_synthetic_requests() {
        super::self_check().unwrap()
    }

    #[test]
    fn style_fonts_without_app_state_does_not_leak_gdi_fonts() {
        APP.with(|s| {
            let _ = s.borrow_mut().take();
        });
        style_fonts(0);
        let process = unsafe { GetCurrentProcess() };
        let before = unsafe { GetGuiResources(process, GR_GDIOBJECTS) };
        for _ in 0..20 {
            style_fonts(0);
        }
        let after = unsafe { GetGuiResources(process, GR_GDIOBJECTS) };
        assert!(
            after <= before + 2,
            "style_fonts without App state leaked GDI objects: before={before}, after={after}"
        );
    }

    #[test]
    fn wm_syscolorchange_refreshes_high_contrast_state() {
        unsafe {
            let h = create_mode(true, None, true).expect("create hidden visual control center");
            let actual = tray_page::high_contrast();
            app(|a| a.high_contrast = !actual);
            SendMessageW(h, WM_SYSCOLORCHANGE, 0, 0);
            let refreshed = app(|a| a.high_contrast);
            DestroyWindow(h);
            APP.with(|s| s.borrow_mut().take());
            assert_eq!(
                refreshed,
                Some(actual),
                "WM_SYSCOLORCHANGE must refresh cached high_contrast flag"
            );
        }
    }
}
