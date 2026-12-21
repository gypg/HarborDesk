use super::*;
use crate::Profile;
use std::{
    fs,
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

fn require(yes: bool, description: &str) -> Result<(), String> {
    if yes {
        Ok(())
    } else {
        Err(format!("设置面板自检：{description}"))
    }
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Result<Self, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "harbor-settings-native-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        Ok(Self(dir))
    }
    fn close(self) -> Result<(), String> {
        let target = fs::canonicalize(&self.0).map_err(|e| e.to_string())?;
        let parent = fs::canonicalize(std::env::temp_dir()).map_err(|e| e.to_string())?;
        require(
            target.parent() == Some(parent.as_path())
                && target
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("harbor-settings-native-")),
            "临时配置回收路径不符",
        )?;
        fs::remove_dir_all(&target).map_err(|e| format!("临时配置回收失败：{e}"))?;
        require(!target.exists(), "临时配置回收后残留")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if self.0.parent() == Some(std::env::temp_dir().as_path()) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
struct Desktop(HDESK);
impl Desktop {
    fn new() -> Result<Self, String> {
        let old = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
        let name = wide(&format!(
            "HarborSettingsCheck-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let handle = unsafe {
            CreateDesktopW(
                name.as_ptr(),
                null(),
                null(),
                0,
                DESKTOP_CREATEWINDOW
                    | DESKTOP_ENUMERATE
                    | DESKTOP_READOBJECTS
                    | DESKTOP_WRITEOBJECTS,
                null(),
            )
        };
        if handle == 0 {
            return Err(error("创建未激活测试桌面"));
        }
        // No SwitchDesktop call exists in this crate. Keep the creating caller
        // bound to its original desktop; UI threads borrow the new handle.
        if unsafe { GetThreadDesktop(GetCurrentThreadId()) } != old
            && unsafe { SetThreadDesktop(old) } == 0
        {
            unsafe { CloseDesktop(handle) };
            return Err(error("恢复测试协调线程桌面"));
        }
        Ok(Self(handle))
    }
    fn close(mut self) -> Result<(), String> {
        let h = std::mem::replace(&mut self.0, 0);
        if unsafe { CloseDesktop(h) } == 0 {
            Err(error("释放私有测试桌面"))
        } else {
            Ok(())
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { CloseDesktop(self.0) };
        }
    }
}
fn bind(desktop: HDESK) -> Result<(), String> {
    if unsafe { SetThreadDesktop(desktop) } == 0 {
        Err(error("绑定未激活测试桌面"))
    } else {
        ime::prepare_owned_test_thread(desktop)
    }
}
fn click(hwnd: HWND, id: i32) {
    unsafe { SendMessageW(hwnd, WM_COMMAND, id as usize, GetDlgItem(hwnd, id)) };
}
fn choose(hwnd: HWND, id: i32, index: usize) {
    select(hwnd, id, index);
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            id as usize | ((CBN_SELCHANGE as usize) << 16),
            GetDlgItem(hwnd, id),
        )
    };
}
fn check(hwnd: HWND, locked: bool) {
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, LOCKED),
            BM_SETCHECK,
            if locked { BST_CHECKED } else { BST_UNCHECKED } as usize,
            0,
        )
    };
    click(hwnd, LOCKED);
}
fn read_component(hwnd: HWND, component: Component, date: &str) {
    choose(
        hwnd,
        COMPONENT,
        COMPONENTS.iter().position(|c| *c == component).unwrap(),
    );
    set_text(hwnd, DATE, match component {
        Component::Clock=>"",
        Component::Subtasks=>"12345678-1234-4234-8234-123456789abc",
        c if c.needs_date()=>date,
        _=>"",
    });
    click(hwnd, READ_COMPONENT);
}
fn workflow(root: &Path) -> Result<(), String> {
    let window = create_window(Controller::open_in(root)?)?;
    let hwnd = window.hwnd;
    require(!root.join("HarborDesk").exists(), "打开面板创建了偏好")?;
    for &id in TAB_ORDER {
        let child = unsafe { GetDlgItem(hwnd, id) };
        require(child != 0, "缺少稳定控件 ID")?;
        require(
            unsafe { GetWindowLongPtrW(child, GWL_STYLE) } & WS_TABSTOP as isize != 0,
            "交互控件不可 Tab 到达",
        )?;
    }
    let enabled_order = TAB_ORDER
        .iter()
        .copied()
        .filter(|id| unsafe { IsWindowEnabled(GetDlgItem(hwnd, *id)) } != 0)
        .collect::<Vec<_>>();
    let mut previous = unsafe { GetDlgItem(hwnd, *enabled_order.last().unwrap()) };
    for id in enabled_order {
        let next = unsafe { GetNextDlgTabItem(hwnd, previous, 0) };
        require(unsafe { GetDlgCtrlID(next) } == id, "Tab 顺序不符")?;
        previous = next;
    }
    choose(hwnd, MODE, 1);
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            SAVE_MODE as usize | ((BN_SETFOCUS as usize) << 16),
            GetDlgItem(hwnd, SAVE_MODE),
        )
    };
    require(!root.join("HarborDesk").exists(), "按钮焦点通知触发了保存")?;
    click(hwnd, CANCEL_MODE);
    click(hwnd, REFRESH_MODE);
    choose(hwnd, MATERIAL, 3);
    click(hwnd, CANCEL_MATERIAL);
    click(hwnd, REFRESH_MATERIAL);
    choose(hwnd, SCALE, 4);
    check(hwnd, true);
    click(hwnd, CANCEL_LAYOUT);
    click(hwnd, REFRESH_LAYOUT);
    require(!root.join("HarborDesk").exists(), "草稿/取消/刷新写了偏好")?;
    choose(hwnd, MODE, 1);
    click(hwnd, SAVE_MODE);
    require(
        window.state().controller.startup().saved == Some(Mode::Edge),
        "原生启动模式保存未生效",
    )?;
    for (index, preset) in [
        (1, Some(Preset::Transparent)),
        (2, Some(Preset::Frosted)),
        (3, Some(Preset::Liquid)),
        (4, Some(Preset::Solid)),
        (0, None),
    ] {
        choose(hwnd, MATERIAL, index);
        click(hwnd, SAVE_MATERIAL);
        require(
            window.state().controller.appearance().saved == Some(preset),
            "材质/清除映射错误",
        )?;
    }
    for component in COMPONENTS.iter().copied() {
        read_component(hwnd, component, "2024-02-29");
        require(
            window.state().controller.component() == component,
            "组件未读取",
        )?;
        for (index, scale) in window.state().controller.scales().iter().copied().enumerate() {
            choose(hwnd, SCALE, index);
            check(hwnd, index % 2 == 0);
            click(hwnd, SAVE_LAYOUT);
            require(
                window.state().controller.layout().saved
                    == Some(Prefs {
                        locked: index % 2 == 0,
                        scale,
                    }),
                "组件锁定/五档缩放保存不符",
            )?;
        }
    }
    // Invalid selection must neither save nor redirect the previously bound group.
    read_component(hwnd, Component::TodoDate, "2023-02-29");
    require(
        text(hwnd, LAYOUT_STATUS).contains("有效公历"),
        "日期错误不可见",
    )?;
    require(
        unsafe { IsWindowEnabled(GetDlgItem(hwnd, SAVE_LAYOUT)) } == 0,
        "未读取目标仍可保存",
    )?;
    read_component(hwnd, Component::Clock, "");
    let profile = Profile::new(root)?;
    let appearance_path = profile
        .appearance_directory()
        .join(harbor_dock_appearance::FILE_NAME);
    choose(hwnd, MATERIAL, 1);
    fs::write(&appearance_path, b"external broken").map_err(|e| e.to_string())?;
    click(hwnd, SAVE_MATERIAL);
    require(
        window.state().controller.appearance().read_only
            && text(hwnd, MATERIAL_STATUS).contains("保存失败"),
        "坏配置/外部冲突不可见",
    )?;
    require(
        unsafe { IsWindowEnabled(GetDlgItem(hwnd, SAVE_MATERIAL)) } == 0,
        "坏配置保存未禁用",
    )?;
    require(
        fs::read(&appearance_path).unwrap() == b"external broken",
        "覆盖外部坏文件",
    )?;
    require(
        !window.state().controller.startup().read_only
            && !window.state().controller.layout().read_only,
        "单组冲突牵连其他组",
    )?;
    fs::write(&appearance_path, b"{\"version\":1,\"preset\":\"frosted\"}")
        .map_err(|e| e.to_string())?;
    click(hwnd, REFRESH_MATERIAL);
    require(
        !window.state().controller.appearance().read_only,
        "有效配置刷新后未解除只读",
    )?;
    geometry(&window)?;
    general::verify(&root.join("application-qa"))?;
    require(unsafe { IsWindowVisible(hwnd) } == 0, "自检显示了窗口")?;
    let font = window.state().fonts.as_ref().unwrap().get(FontRole::Body);
    // Exercise the same Escape path without invoking focus/activation APIs.
    let msg = MSG {
        message: WM_KEYDOWN,
        wParam: VK_ESCAPE as usize,
        ..unsafe { zeroed() }
    };
    require(dispatch_key(hwnd, &msg), "Escape 未处理")?;
    require(!window.alive(), "Escape 未销毁窗口")?;
    drop(window);
    let mut lf: LOGFONTW = unsafe { zeroed() };
    require(
        unsafe { GetObjectW(font, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as _) } == 0,
        "关闭后字体未释放",
    )?;
    let mut msg: MSG = unsafe { zeroed() };
    require(
        unsafe { PeekMessageW(&mut msg, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } == 0,
        "非拥有循环的关闭残留 WM_QUIT",
    )?;
    Ok(())
}
fn geometry(window: &Window) -> Result<(), String> {
    let hwnd = window.hwnd;
    unsafe {
        (&mut *window.state.get()).synthetic_geometry = true;
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    for scale in [0.75, 1., 1.25, 1.5, 2.] {
        let mut outer = RECT {
            left: 0,
            top: 0,
            right: px(BASE[0], scale),
            bottom: px(BASE[1], scale),
        };
        unsafe {
            AdjustWindowRectExForDpi(&mut outer, style, 0, ex, dpi);
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                outer.right - outer.left,
                outer.bottom - outer.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        let mut client: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut client) };
        let ids = [
            HEADING,
            HELP,
            MODE,
            MATERIAL,
            COMPONENT,
            DATE,
            READ_COMPONENT,
            LOCKED,
            SCALE,
            SAVE_MODE,
            REFRESH_MODE,
            CANCEL_MODE,
            SAVE_MATERIAL,
            REFRESH_MATERIAL,
            CANCEL_MATERIAL,
            SAVE_LAYOUT,
            REFRESH_LAYOUT,
            CANCEL_LAYOUT,
            MODE_STATUS,
            MATERIAL_STATUS,
            LAYOUT_STATUS,
            TARGET_NOTE,
            DATE_LABEL,
            SCALE_LABEL,
            CLOSE,
            APP_SETTINGS,
        ];
        let mut rectangles = Vec::new();
        for id in ids {
            let child = unsafe { GetDlgItem(hwnd, id) };
            let mut r: RECT = unsafe { zeroed() };
            unsafe {
                GetWindowRect(child, &mut r);
                MapWindowPoints(0, hwnd, &mut r as *mut _ as *mut POINT, 2)
            };
            require(
                r.left >= 0
                    && r.top >= 0
                    && r.right <= client.right
                    && r.bottom <= client.bottom
                    && r.right > r.left
                    && r.bottom > r.top,
                "五档布局有越界或空控件",
            )?;
            for (other, old) in &rectangles {
                let old: &RECT = old;
                require(
                    r.left >= old.right
                        || r.right <= old.left
                        || r.top >= old.bottom
                        || r.bottom <= old.top,
                    &format!("五档布局控件相交 {id}/{other}"),
                )?;
            }
            rectangles.push((id, r));
            let font = unsafe { SendMessageW(child, WM_GETFONT, 0, 0) };
            require(font != 0, "控件没有字体")?;
            let mut lf: LOGFONTW = unsafe { zeroed() };
            require(
                unsafe { GetObjectW(font, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as _) }
                    > 0,
                "字体无效",
            )?;
            let expected = if id == HEADING {
                22.
            } else if [
                HELP,
                MODE_STATUS,
                MATERIAL_STATUS,
                LAYOUT_STATUS,
                TARGET_NOTE,
            ]
            .contains(&id)
            {
                12.
            } else {
                14.
            };
            require(
                (-lf.lfHeight - px(expected as i32, scale)).abs() <= 1,
                &format!(
                    "五档字体未同步缩放 id={id} scale={scale} actual={} expected={} client={}x{}",
                    -lf.lfHeight,
                    px(expected as i32, scale),
                    client.right,
                    client.bottom
                ),
            )?;
            if id == HEADING {
                let dc = unsafe { GetDC(child) };
                let old = unsafe { SelectObject(dc, font) };
                let mut tm: TEXTMETRICW = unsafe { zeroed() };
                unsafe {
                    GetTextMetricsW(dc, &mut tm);
                    SelectObject(dc, old);
                    ReleaseDC(child, dc)
                };
                require(tm.tmHeight <= r.bottom - r.top, "标题真实行高超过槽高")?;
            }
            if [HEADING, HELP, TARGET_NOTE, DATE_LABEL, SCALE_LABEL].contains(&id)
                || ACTIONS.contains(&id)
                || id == LOCKED
            {
                let value = wide(&text(hwnd, id));
                let dc = unsafe { GetDC(child) };
                let previous = unsafe { SelectObject(dc, font) };
                let padding = if id == LOCKED {
                    px(26, scale)
                } else if ACTIONS.contains(&id) {
                    px(12, scale)
                } else {
                    0
                };
                let mut measured = RECT {
                    left: 0,
                    top: 0,
                    right: r.right - r.left - padding,
                    bottom: 0,
                };
                unsafe {
                    DrawTextW(
                        dc,
                        value.as_ptr(),
                        value.len() as i32 - 1,
                        &mut measured,
                        DT_CALCRECT | DT_WORDBREAK,
                    );
                    SelectObject(dc, previous);
                    ReleaseDC(child, dc);
                }
                require(
                    measured.bottom <= r.bottom - r.top
                        && measured.right <= r.right - r.left - padding,
                    &format!("正文/按钮文字超出槽位 id={id} scale={scale}"),
                )?;
            }
        }
    }
    Ok(())
}
fn owned_close(desktop: HDESK, root: PathBuf, by_command: bool) -> Result<(), String> {
    let (ready_tx, ready_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let result = (|| {
            bind(desktop)?;
            let _com = ComScope::new()?;
            let _dpi = DpiScope::new();
            let window = create_window(Controller::open_in(&root)?)?;
            ready_tx.send(window.hwnd).map_err(|_| "关闭自检协调断开")?;
            owned_loop(&window)
        })();
        let _ = done_tx.send(result);
    });
    let hwnd = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "拥有循环的自检窗口未就绪".to_owned())?;
    let mut reply = 0;
    let (msg, wp, lp) = if by_command {
        (WM_COMMAND, CLOSE as usize, unsafe {
            GetDlgItem(hwnd, CLOSE)
        })
    } else {
        (WM_CLOSE, 0, 0)
    };
    require(
        unsafe { SendMessageTimeoutW(hwnd, msg, wp, lp, SMTO_ABORTIFHUNG, 3000, &mut reply) } != 0,
        "跨线程关闭消息超时",
    )?;
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "跨线程关闭后消息循环未退出".to_owned())??;
    worker.join().map_err(|_| "关闭线程异常退出".to_owned())?;
    require(unsafe { IsWindow(hwnd) } == 0, "关闭残留原生窗口")
}
pub(crate) fn exercise() -> Result<(), String> {
    let foreground = unsafe { GetForegroundWindow() };
    let original_desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    let temp = Temp::new()?;
    let desktop = Desktop::new()?;
    let hdesk = desktop.0;
    let root = temp.0.join("隔离设置 🛟");
    let child_root = root.clone();
    let worker = thread::Builder::new()
        .name("harbor-settings-private-ui".into())
        .spawn(move || {
            bind(hdesk)?;
            let _com = ComScope::new()?;
            let _dpi = DpiScope::new();
            workflow(&child_root)
        })
        .map_err(|e| e.to_string())?;
    worker
        .join()
        .map_err(|_| "私有桌面测试线程异常退出".to_owned())??;
    owned_close(desktop.0, root.clone(), false)?;
    owned_close(desktop.0, root, true)?;
    desktop.close()?;
    require(
        unsafe { GetForegroundWindow() } == foreground,
        "自检改变了活动前台窗口",
    )?;
    require(
        unsafe { GetThreadDesktop(GetCurrentThreadId()) } == original_desktop,
        "协调线程桌面未恢复",
    )?;
    temp.close()?;
    println!("{{\"private_desktop_closed\":true,\"original_thread_desktop_restored\":true,\"foreground_unchanged\":true,\"temporary_profile_removed\":true,\"real_run_written\":false}}");
    Ok(())
}
