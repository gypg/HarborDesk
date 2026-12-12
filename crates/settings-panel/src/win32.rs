use crate::{
    controls::*, Component, Controller, Mode, Prefs, Preset, COMPONENTS, SCALES, WINDOW_CLASS,
};
use harbor_widget_layout::native::{ControlFonts, FontRole};
use std::{
    cell::UnsafeCell,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::*, LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime},
    UI::{
        Controls::{BST_CHECKED, BST_UNCHECKED, EM_SETLIMITTEXT},
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

mod general;
mod ime;
pub(super) mod verification;
const BASE: [i32; 2] = [800, 700];
const HEADING: i32 = 6900;
const MODE_BOX: i32 = 6901;
const MATERIAL_BOX: i32 = 6902;
const LAYOUT_BOX: i32 = 6903;
const SCALE_LABEL: i32 = 6904;
const DATE_LABEL: i32 = 6905;
const TARGET_NOTE: i32 = 6906;
const TAB_ORDER: &[i32] = &[
    MODE,
    SAVE_MODE,
    REFRESH_MODE,
    CANCEL_MODE,
    MATERIAL,
    SAVE_MATERIAL,
    REFRESH_MATERIAL,
    CANCEL_MATERIAL,
    COMPONENT,
    DATE,
    READ_COMPONENT,
    LOCKED,
    SCALE,
    SAVE_LAYOUT,
    REFRESH_LAYOUT,
    CANCEL_LAYOUT,
    APP_SETTINGS,
    CLOSE,
];
const ACTIONS: &[i32] = &[
    SAVE_MODE,
    REFRESH_MODE,
    CANCEL_MODE,
    SAVE_MATERIAL,
    REFRESH_MATERIAL,
    CANCEL_MATERIAL,
    READ_COMPONENT,
    SAVE_LAYOUT,
    REFRESH_LAYOUT,
    CANCEL_LAYOUT,
    APP_SETTINGS,
    CLOSE,
];
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn px(dip: i32, scale: f32) -> i32 {
    (dip as f32 * scale).round() as i32
}
fn error(action: &str) -> String {
    format!("{action}失败（Win32 {}）。", unsafe { GetLastError() })
}

struct ComScope;
impl ComScope {
    fn new() -> Result<Self, String> {
        let hr = unsafe {
            CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        if hr < 0 {
            return Err(format!("初始化设置窗口 STA 失败（0x{:08X}）。", hr as u32));
        }
        Ok(Self)
    }
}
impl Drop for ComScope {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
struct DpiScope(isize);
impl DpiScope {
    fn new() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for DpiScope {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

struct State {
    controller: Controller,
    visual: general::Visual,
    fonts: Option<ControlFonts>,
    font_scale: f32,
    owns_loop: bool,
    quit_posted: bool,
    synthetic_geometry: bool,
    create_error: Option<String>,
}
/// Owned through WM_NCDESTROY. No reference into State crosses a synchronous
/// Win32 control call; fonts outlive their child windows.
struct Window {
    hwnd: HWND,
    state: Box<UnsafeCell<State>>,
}
impl Window {
    fn alive(&self) -> bool {
        unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == self.state.get() as isize }
    }
    fn state(&self) -> &State {
        unsafe { &*self.state.get() }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        if self.alive() {
            unsafe { DestroyWindow(self.hwnd) };
        }
        self.state.get_mut().fonts.take();
    }
}
unsafe fn state_mut<'a>(hwnd: HWND) -> Option<&'a mut State> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut()
}
fn text(hwnd: HWND, id: i32) -> String {
    let mut b = [0u16; 1024];
    let n = unsafe { GetWindowTextW(GetDlgItem(hwnd, id), b.as_mut_ptr(), b.len() as i32) }.max(0)
        as usize;
    String::from_utf16_lossy(&b[..n])
}
fn set_text(hwnd: HWND, id: i32, text: &str) {
    unsafe { SetWindowTextW(GetDlgItem(hwnd, id), wide(text).as_ptr()) };
}
fn enable(hwnd: HWND, id: i32, yes: bool) {
    unsafe { EnableWindow(GetDlgItem(hwnd, id), yes as i32) };
}
fn selected(hwnd: HWND, id: i32) -> usize {
    unsafe { SendMessageW(GetDlgItem(hwnd, id), CB_GETCURSEL, 0, 0) as usize }
}
fn select(hwnd: HWND, id: i32, index: usize) {
    unsafe { SendMessageW(GetDlgItem(hwnd, id), CB_SETCURSEL, index, 0) };
}
fn child(hwnd: HWND, class: &str, title: &str, id: i32, style: u32, ex: u32) -> HWND {
    unsafe {
        CreateWindowExW(
            ex,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            hwnd,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    }
}
fn create_controls(hwnd: HWND) -> Result<(), String> {
    // Creation order is the keyboard order. Group boxes and labels are not tabs.
    let mut children = vec![
        child(hwnd, "STATIC", "统一设置", HEADING, 0, 0),
        child(
            hwnd,
            "STATIC",
            "各组单独保存。启动模式与材质在下次启动 Dock 时生效；布局在重新打开组件后生效。",
            HELP,
            0,
            0,
        ),
        child(
            hwnd,
            "BUTTON",
            "Dock 启动模式",
            MODE_BOX,
            BS_GROUPBOX as u32,
            0,
        ),
        child(
            hwnd,
            "BUTTON",
            "Dock 启动材质",
            MATERIAL_BOX,
            BS_GROUPBOX as u32,
            0,
        ),
        child(
            hwnd,
            "BUTTON",
            "组件锁定与缩放",
            LAYOUT_BOX,
            BS_GROUPBOX as u32,
            0,
        ),
    ];
    for id in TAB_ORDER {
        let title = match *id {
            SAVE_MODE => "保存启动模式(&M)",
            REFRESH_MODE => "刷新本组",
            CANCEL_MODE => "取消草稿",
            SAVE_MATERIAL => "保存启动材质(&A)",
            REFRESH_MATERIAL => "刷新本组",
            CANCEL_MATERIAL => "取消草稿",
            READ_COMPONENT => "读取所选(&R)",
            LOCKED => "锁定位置(&L)",
            SAVE_LAYOUT => "保存布局(&S)",
            REFRESH_LAYOUT => "刷新本组",
            CANCEL_LAYOUT => "取消草稿",
            CLOSE => "关闭(&C)",
            APP_SETTINGS => "通用设置：语言 / 启动 / 目录…(&G)",
            _ => "",
        };
        let (class, style, ex) = if [MODE, MATERIAL, COMPONENT, SCALE].contains(id) {
            ("COMBOBOX", CBS_DROPDOWNLIST as u32 | WS_VSCROLL, 0)
        } else if *id == DATE {
            ("EDIT", ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE)
        } else if *id == LOCKED {
            ("BUTTON", BS_AUTOCHECKBOX as u32, 0)
        } else {
            ("BUTTON", BS_PUSHBUTTON as u32, 0)
        };
        children.push(child(hwnd, class, title, *id, style | WS_TABSTOP, ex));
    }
    for id in [MODE_STATUS, MATERIAL_STATUS, LAYOUT_STATUS] {
        // Scrollable read-only status exposes long storage errors without dialogs.
        children.push(child(
            hwnd,
            "EDIT",
            "",
            id,
            ES_READONLY as u32 | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | WS_VSCROLL,
            0,
        ));
    }
    children.extend([
        child(hwnd, "STATIC", "缩放", SCALE_LABEL, 0, 0),
        child(hwnd, "STATIC", "日期", DATE_LABEL, 0, 0),
        child(
            hwnd,
            "STATIC",
            "更换目标后点“读取所选”，会取消上一个组件的未保存草稿。子任务共用布局。",
            TARGET_NOTE,
            0,
            0,
        ),
    ]);
    if children.contains(&0) {
        return Err(error("创建设置控件"));
    }
    unsafe { SendMessageW(GetDlgItem(hwnd, DATE), EM_SETLIMITTEXT, 10, 0) };
    Ok(())
}
fn fill(hwnd: HWND, id: i32, items: impl IntoIterator<Item = impl AsRef<str>>) {
    for item in items {
        unsafe {
            SendMessageW(
                GetDlgItem(hwnd, id),
                CB_ADDSTRING,
                0,
                wide(item.as_ref()).as_ptr() as isize,
            )
        };
    }
}
fn pending(hwnd: HWND) -> bool {
    let selected_component = COMPONENTS.get(selected(hwnd, COMPONENT)).copied();
    let date = text(hwnd, DATE);
    unsafe {
        state_mut(hwnd).is_none_or(|s| {
            selected_component != Some(s.controller.component())
                || selected_component.is_some_and(|c| c.needs_date() && date != s.controller.date())
        })
    }
}
fn render(hwnd: HWND) {
    let Some((mode, appearance, layout, component, date)) = (unsafe {
        state_mut(hwnd).map(|s| {
            (
                s.controller.startup().clone(),
                s.controller.appearance().clone(),
                s.controller.layout().clone(),
                s.controller.component(),
                s.controller.date().to_owned(),
            )
        })
    }) else {
        return;
    };
    if let Some(mode) = mode.draft {
        select(hwnd, MODE, if mode == Mode::Edge { 1 } else { 0 });
    }
    if let Some(value) = appearance.draft {
        select(
            hwnd,
            MATERIAL,
            match value {
                None => 0,
                Some(Preset::Transparent) => 1,
                Some(Preset::Frosted) => 2,
                Some(Preset::Liquid) => 3,
            },
        );
    }
    for id in [MODE, SAVE_MODE, CANCEL_MODE] {
        enable(hwnd, id, !mode.read_only);
    }
    for id in [MATERIAL, SAVE_MATERIAL, CANCEL_MATERIAL] {
        enable(hwnd, id, !appearance.read_only);
    }
    set_text(hwnd, MODE_STATUS, &mode.notice);
    set_text(hwnd, MATERIAL_STATUS, &appearance.notice);
    let pending = pending(hwnd);
    let target = COMPONENTS.get(selected(hwnd, COMPONENT)).copied();
    enable(hwnd, DATE, target.is_some_and(Component::needs_date));
    for id in [LOCKED, SCALE, SAVE_LAYOUT, CANCEL_LAYOUT] {
        enable(hwnd, id, !pending && !layout.read_only);
    }
    enable(hwnd, REFRESH_LAYOUT, !pending);
    if let Some(value) = layout.draft {
        unsafe {
            SendMessageW(
                GetDlgItem(hwnd, LOCKED),
                BM_SETCHECK,
                if value.locked {
                    BST_CHECKED
                } else {
                    BST_UNCHECKED
                } as usize,
                0,
            )
        };
        if let Some(index) = SCALES.iter().position(|s| *s == value.scale) {
            select(hwnd, SCALE, index);
        }
    }
    let name = if component.needs_date() {
        format!("{} / {date}", component.label())
    } else {
        component.label().into()
    };
    let status = if pending {
        format!("当前已加载：{name}。所选目标尚未读取，请点“读取所选”。")
    } else {
        format!("{name}：{}", layout.notice)
    };
    set_text(hwnd, LAYOUT_STATUS, &status);
}

fn layout(hwnd: HWND) {
    let mut rect: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut rect) };
    let scale = (rect.right as f32 / BASE[0] as f32)
        .min(rect.bottom as f32 / BASE[1] as f32)
        .max(0.25);
    let placements = [
        (HEADING, 20, 10, 760, 36),
        (HELP, 20, 50, 760, 38),
        (MODE_BOX, 16, 94, 768, 140),
        (MODE, 30, 122, 195, 190),
        (SAVE_MODE, 245, 122, 170, 32),
        (REFRESH_MODE, 432, 122, 126, 32),
        (CANCEL_MODE, 575, 122, 180, 32),
        (MODE_STATUS, 30, 164, 730, 56),
        (MATERIAL_BOX, 16, 245, 768, 140),
        (MATERIAL, 30, 273, 195, 190),
        (SAVE_MATERIAL, 245, 273, 170, 32),
        (REFRESH_MATERIAL, 432, 273, 126, 32),
        (CANCEL_MATERIAL, 575, 273, 180, 32),
        (MATERIAL_STATUS, 30, 315, 730, 56),
        (LAYOUT_BOX, 16, 396, 768, 236),
        (COMPONENT, 30, 425, 226, 190),
        (DATE_LABEL, 270, 429, 40, 25),
        (DATE, 312, 425, 150, 32),
        (READ_COMPONENT, 482, 425, 180, 32),
        (LOCKED, 30, 473, 154, 32),
        (SCALE_LABEL, 194, 477, 44, 24),
        (SCALE, 242, 473, 108, 190),
        (SAVE_LAYOUT, 365, 473, 130, 32),
        (REFRESH_LAYOUT, 510, 473, 118, 32),
        (CANCEL_LAYOUT, 643, 473, 112, 32),
        (LAYOUT_STATUS, 30, 518, 730, 62),
        (TARGET_NOTE, 30, 588, 730, 32),
        (APP_SETTINGS, 20, 651, 410, 32),
        (CLOSE, 640, 651, 140, 32),
    ];
    for (id, x, y, w, h) in placements {
        unsafe {
            MoveWindow(
                GetDlgItem(hwnd, id),
                px(x, scale),
                px(y, scale),
                px(w, scale),
                px(h, scale),
                1,
            )
        };
    }
    let replace = unsafe {
        state_mut(hwnd).is_some_and(|s| s.fonts.is_none() || (s.font_scale - scale).abs() > 0.001)
    };
    if replace {
        let fonts = ControlFonts::new(scale);
        for (id, _, _, _, _) in placements {
            let role = if id == HEADING {
                FontRole::Heading
            } else if [
                HELP,
                MODE_STATUS,
                MATERIAL_STATUS,
                LAYOUT_STATUS,
                TARGET_NOTE,
            ]
            .contains(&id)
            {
                FontRole::Caption
            } else {
                FontRole::Body
            };
            fonts.apply(unsafe { GetDlgItem(hwnd, id) }, role);
        }
        // All synchronous WM_SETFONT calls finish before old fonts are dropped.
        unsafe {
            if let Some(s) = state_mut(hwnd) {
                s.font_scale = scale;
                s.fonts = Some(fonts);
            }
        }
    }
}

fn command(hwnd: HWND, id: i32, notification: u16) {
    if (id == CLOSE || id == 2) && notification == BN_CLICKED as u16 {
        unsafe { DestroyWindow(hwnd) };
        return;
    }
    let accepted = if [MODE, MATERIAL, COMPONENT, SCALE].contains(&id) {
        notification == CBN_SELCHANGE as u16
    } else if id == DATE {
        notification == EN_CHANGE as u16
    } else {
        (ACTIONS.contains(&id) || id == LOCKED) && notification == BN_CLICKED as u16
    };
    if !accepted {
        return;
    }
    if id == APP_SETTINGS && notification == BN_CLICKED as u16 {
        let root = unsafe { state_mut(hwnd).map(|s| s.controller.local_app_data().to_owned()) };
        if let Some(root) = root {
            let result = general::run(hwnd, &root);
            let preferences = general::load_style(&root);
            unsafe {
                if let Some(s) = state_mut(hwnd) {
                    s.visual = general::Visual::new(preferences);
                }
            }
            localize(hwnd);
            resize_for_preferences(hwnd);
            if let Err(e) = result {
                set_text(hwnd, MODE_STATUS, &e);
            }
        }
        return;
    }
    if unsafe { IsWindowEnabled(GetDlgItem(hwnd, id)) } == 0 {
        return;
    }
    let mode = selected(hwnd, MODE);
    let material = selected(hwnd, MATERIAL);
    let scale = selected(hwnd, SCALE);
    let locked = unsafe {
        SendMessageW(GetDlgItem(hwnd, LOCKED), BM_GETCHECK, 0, 0) == BST_CHECKED as isize
    };
    let target = COMPONENTS.get(selected(hwnd, COMPONENT)).copied();
    let date = text(hwnd, DATE);
    let selection = notification == CBN_SELCHANGE as u16;
    let result = unsafe {
        state_mut(hwnd).map(|s| match id {
            MODE if selection => {
                s.controller
                    .edit_startup(if mode == 1 { Mode::Edge } else { Mode::Window })
            }
            MATERIAL if selection => s.controller.edit_appearance(match material {
                1 => Some(Preset::Transparent),
                2 => Some(Preset::Frosted),
                3 => Some(Preset::Liquid),
                _ => None,
            }),
            LOCKED | SCALE if id == LOCKED || selection => SCALES
                .get(scale)
                .ok_or_else(|| "请选择五档缩放之一。".to_owned())
                .and_then(|scale| {
                    s.controller.edit_layout(Prefs {
                        locked,
                        scale: *scale,
                    })
                }),
            SAVE_MODE => s.controller.save_startup(),
            SAVE_MATERIAL => s.controller.save_appearance(),
            SAVE_LAYOUT => s.controller.save_layout(),
            REFRESH_MODE => {
                s.controller.refresh_startup();
                Ok(())
            }
            REFRESH_MATERIAL => {
                s.controller.refresh_appearance();
                Ok(())
            }
            REFRESH_LAYOUT => {
                s.controller.refresh_layout();
                Ok(())
            }
            CANCEL_MODE => {
                s.controller.cancel_startup();
                Ok(())
            }
            CANCEL_MATERIAL => {
                s.controller.cancel_appearance();
                Ok(())
            }
            CANCEL_LAYOUT => {
                s.controller.cancel_layout();
                Ok(())
            }
            READ_COMPONENT => target
                .ok_or_else(|| "请选择组件。".to_owned())
                .and_then(|c| s.controller.select_layout(c, &date)),
            _ => Ok(()),
        })
    };
    render(hwnd);
    if id == READ_COMPONENT {
        if let Some(Err(e)) = result {
            set_text(
                hwnd,
                LAYOUT_STATUS,
                &format!("读取所选失败：{e} 原组件草稿保持原样。"),
            );
        }
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let c = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, c.lpCreateParams as isize);
            1
        }
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => 0,
            Err(e) => {
                if let Some(s) = state_mut(hwnd) {
                    s.create_error = Some(e)
                };
                -1
            }
        },
        WM_SIZE => {
            layout(hwnd);
            0
        }
        WM_GETMINMAXINFO => {
            if state_mut(hwnd).is_some_and(|s| s.synthetic_geometry) {
                let bounds = &mut *(lp as *mut MINMAXINFO);
                // Verify a full 200% synthetic client on a private desktop.
                bounds.ptMaxTrackSize = POINT { x: 32767, y: 32767 };
                0
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                0,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            fit_work_area(hwnd);
            0
        }
        WM_COMMAND => {
            command(hwnd, (wp & 0xffff) as i32, (wp >> 16) as u16);
            0
        }
        WM_ERASEBKGND => {
            if let Some(s) = state_mut(hwnd) {
                let brush = s.visual.brush;
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                FillRect(wp as HDC, &r, brush);
                return 1;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            if let Some(s) = state_mut(hwnd) {
                SetTextColor(
                    wp as HDC,
                    if IsWindowEnabled(lp) == 0 {
                        GetSysColor(COLOR_GRAYTEXT)
                    } else {
                        s.visual.foreground
                    },
                );
                SetBkColor(wp as HDC, s.visual.background);
                s.visual.brush
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if let Some(s) = state_mut(hwnd) {
                if std::mem::replace(&mut s.owns_loop, false) {
                    s.quit_posted = true;
                    PostQuitMessage(0)
                }
            }
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn create_window(controller: Controller) -> Result<Window, String> {
    let class = wide(WINDOW_CLASS);
    let module = unsafe { GetModuleHandleW(null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(procedure),
        hInstance: module,
        hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
        lpszClassName: class.as_ptr(),
        ..unsafe { zeroed() }
    };
    if unsafe { RegisterClassExW(&wc) } == 0
        && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
    {
        return Err(error("注册设置窗口"));
    }
    let preferences = general::load_style(controller.local_app_data());
    let interface_scale = preferences.interface_scale as f32 / 100.;
    let mut state = Box::new(UnsafeCell::new(State {
        controller,
        visual: general::Visual::new(preferences),
        fonts: None,
        font_scale: 0.,
        owns_loop: false,
        quit_posted: false,
        synthetic_geometry: false,
        create_error: None,
    }));
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let scale = dpi as f32 / 96. * interface_scale;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: px(BASE[0], scale),
        bottom: px(BASE[1], scale),
    };
    unsafe { AdjustWindowRectExForDpi(&mut rect, style, 0, WS_EX_CONTROLPARENT, dpi) };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide("HarborDesk · 统一设置").as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            0,
            module,
            state.get() as _,
        )
    };
    if hwnd == 0 {
        return Err(state
            .get_mut()
            .create_error
            .take()
            .unwrap_or_else(|| error("创建设置窗口")));
    }
    let window = Window { hwnd, state };
    fill(hwnd, MODE, ["普通窗口", "贴边 Dock"]);
    fill(
        hwnd,
        MATERIAL,
        ["清除启动材质（产品默认）", "透明", "磨砂", "液态"],
    );
    fill(hwnd, COMPONENT, COMPONENTS.iter().map(|c| c.label()));
    fill(hwnd, SCALE, SCALES.iter().map(|n| format!("{n}%")));
    select(hwnd, COMPONENT, 0);
    let mut now: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut now) };
    set_text(
        hwnd,
        DATE,
        &format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay),
    );
    render(hwnd);
    localize(hwnd);
    layout(hwnd);
    Ok(window)
}
fn localize(hwnd: HWND) {
    use harbor_app_preferences::Language;
    let language = unsafe { state_mut(hwnd).map(|s| s.visual.preferences.language) }
        .unwrap_or(Language::SimplifiedChinese);
    let rows = [
        (HEADING,"统一设置","統一設定","Settings"),
        (HELP,"各组单独保存。启动模式与材质在下次启动 Dock 时生效；布局在重新打开组件后生效。","各組個別儲存。啟動模式與材質在下次啟動 Dock 時生效；版面在重新開啟元件後生效。","Save each group separately. Mode/material apply at next Dock launch; layout applies when reopening widgets."),
        (MODE_BOX,"Dock 启动模式","Dock 啟動模式","Dock startup mode"),
        (MATERIAL_BOX,"Dock 启动材质","Dock 啟動材質","Dock startup material"),
        (LAYOUT_BOX,"组件锁定与缩放","元件鎖定與縮放","Widget locking and scale"),
        (SAVE_MODE,"保存启动模式(&M)","儲存啟動模式(&M)","Save mode (&M)"),
        (SAVE_MATERIAL,"保存启动材质(&A)","儲存啟動材質(&A)","Save material (&A)"),
        (SAVE_LAYOUT,"保存布局(&S)","儲存版面(&S)","Save layout (&S)"),
        (REFRESH_MODE,"刷新本组","重新讀取","Reload"),(REFRESH_MATERIAL,"刷新本组","重新讀取","Reload"),(REFRESH_LAYOUT,"刷新本组","重新讀取","Reload"),
        (CANCEL_MODE,"取消草稿","取消草稿","Cancel draft"),(CANCEL_MATERIAL,"取消草稿","取消草稿","Cancel draft"),(CANCEL_LAYOUT,"取消草稿","取消草稿","Cancel draft"),
        (READ_COMPONENT,"读取所选(&R)","讀取所選(&R)","Load selected (&R)"),
        (LOCKED,"锁定位置(&L)","鎖定位置(&L)","Lock position (&L)"),(SCALE_LABEL,"缩放","縮放","Scale"),(DATE_LABEL,"日期","日期","Date"),
        (TARGET_NOTE,"更换目标后点“读取所选”，会取消上一个组件的未保存草稿。子任务共用布局。","更換目標後點「讀取所選」，會取消上一個元件的未儲存草稿。子任務共用版面。","Load selected cancels the previous widget draft. Subtasks share one layout."),
        (APP_SETTINGS,"通用设置：语言 / 启动 / 目录…(&G)","通用設定：語言 / 啟動 / 目錄…(&G)","Application settings… (&G)"),
        (CLOSE,"关闭(&C)","關閉(&C)","Close (&C)"),
    ];
    for (id, cn, tw, en) in rows {
        set_text(hwnd, id, general::tr(language, cn, tw, en));
    }
    // Preserve the independent drafts while replacing localized combo labels.
    let mode = selected(hwnd, MODE);
    let material = selected(hwnd, MATERIAL);
    let component = selected(hwnd, COMPONENT);
    for id in [MODE, MATERIAL, COMPONENT] {
        unsafe { SendMessageW(GetDlgItem(hwnd, id), CB_RESETCONTENT, 0, 0) };
    }
    fill(
        hwnd,
        MODE,
        [
            general::tr(language, "普通窗口", "普通視窗", "Window"),
            general::tr(language, "贴边 Dock", "貼邊 Dock", "Edge Dock"),
        ],
    );
    fill(
        hwnd,
        MATERIAL,
        [
            general::tr(
                language,
                "清除启动材质（产品默认）",
                "清除啟動材質（產品預設）",
                "Product default",
            ),
            general::tr(language, "透明", "透明", "Transparent"),
            general::tr(language, "磨砂", "磨砂", "Frosted"),
            general::tr(language, "液态", "液態", "Liquid"),
        ],
    );
    let names = [
        ("时钟", "時鐘", "Clock"),
        ("日历", "日曆", "Calendar"),
        ("倒数日", "倒數日", "Countdown days"),
        ("番茄钟", "番茄鐘", "Pomodoro"),
        ("全部待办", "全部待辦", "All tasks"),
        ("今日待办", "今日待辦", "Today tasks"),
        ("指定日期待办", "指定日期待辦", "Dated tasks"),
        ("黄历", "黃曆", "Almanac"),
        ("指定日期黄历", "指定日期黃曆", "Dated almanac"),
        ("相册", "相簿", "Moments"),
        ("重复待办", "重複待辦", "Task series"),
        ("子任务", "子任務", "Subtasks"),
    ];
    fill(
        hwnd,
        COMPONENT,
        names
            .iter()
            .map(|(cn, tw, en)| general::tr(language, cn, tw, en)),
    );
    select(hwnd, MODE, mode);
    select(hwnd, MATERIAL, material);
    select(hwnd, COMPONENT, component);
    unsafe {
        SetWindowTextW(
            hwnd,
            wide(general::tr(
                language,
                "HarborDesk · 统一设置",
                "HarborDesk · 統一設定",
                "HarborDesk · Settings",
            ))
            .as_ptr(),
        );
    }
}
fn resize_for_preferences(hwnd: HWND) {
    let Some(percent) = (unsafe { state_mut(hwnd).map(|s| s.visual.preferences.interface_scale) })
    else {
        return;
    };
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let scale = dpi as f32 / 96. * percent as f32 / 100.;
    let mut r = RECT {
        left: 0,
        top: 0,
        right: px(BASE[0], scale),
        bottom: px(BASE[1], scale),
    };
    unsafe {
        AdjustWindowRectExForDpi(
            &mut r,
            GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
            0,
            WS_EX_CONTROLPARENT,
            dpi,
        );
        SetWindowPos(
            hwnd,
            0,
            0,
            0,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
        InvalidateRect(hwnd, null(), 1);
    }
    fit_work_area(hwnd);
}
fn fit_work_area(hwnd: HWND) {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let mut r: RECT = zeroed();
        if GetMonitorInfoW(monitor, &mut info) != 0 && GetWindowRect(hwnd, &mut r) != 0 {
            let w = (r.right - r.left)
                .min(info.rcWork.right - info.rcWork.left - 16)
                .max(1);
            let h = (r.bottom - r.top)
                .min(info.rcWork.bottom - info.rcWork.top - 16)
                .max(1);
            SetWindowPos(
                hwnd,
                0,
                info.rcWork.left + (info.rcWork.right - info.rcWork.left - w) / 2,
                info.rcWork.top + (info.rcWork.bottom - info.rcWork.top - h) / 2,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}
fn dispatch_key(hwnd: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    if msg.wParam == VK_ESCAPE as usize {
        unsafe { DestroyWindow(hwnd) };
        return true;
    }
    if msg.wParam == VK_RETURN as usize {
        let focus = unsafe { GetFocus() };
        let id = unsafe { GetDlgCtrlID(focus) };
        if ACTIONS.contains(&id) && unsafe { IsWindowEnabled(focus) } != 0 {
            command(hwnd, id, BN_CLICKED as u16);
            return true;
        }
        // Opening a combo with Enter never implicitly persists a group.
    }
    false
}
fn owned_loop(window: &Window) -> Result<(), String> {
    // A synchronous close can run during ShowWindow, before we own a loop.
    if !window.alive() {
        return Ok(());
    }
    unsafe { (&mut *window.state.get()).owns_loop = true };
    let result = (|| loop {
        let mut msg: MSG = unsafe { zeroed() };
        let result = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
        if result == 0 {
            if !window.state().quit_posted {
                unsafe { PostQuitMessage(msg.wParam as i32) };
            }
            break Ok(());
        }
        if result < 0 {
            break Err(error("设置窗口消息循环"));
        }
        if dispatch_key(window.hwnd, &msg) {
            continue;
        }
        if unsafe { IsDialogMessageW(window.hwnd, &msg) } == 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg)
            };
        }
    })();
    unsafe { (&mut *window.state.get()).owns_loop = false };
    result
}
pub(super) fn run() -> Result<(), String> {
    ime::prepare_registered_test_thread()?;
    let _com = ComScope::new()?;
    let _dpi = DpiScope::new();
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("找不到 LOCALAPPDATA。")?;
    let window = create_window(Controller::open_in(&local)?)?;
    fit_work_area(window.hwnd);
    unsafe { ShowWindow(window.hwnd, SW_SHOWNORMAL) };
    owned_loop(&window)
}
