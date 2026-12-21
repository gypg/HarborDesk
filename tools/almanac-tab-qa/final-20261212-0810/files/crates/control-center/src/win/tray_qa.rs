//! Tests use hidden controls; captures expose them on a private, never-activated desktop.
//! Provider replies and application layout DPI are fixtures.
mod favorites;
use super::*;
use harbor_tray_bridge::TrayIssue;
use tray_page::{CLEAR, DETAIL, EMPTY, FILTER, LIST};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
thread_local! {static DPI:std::cell::Cell<Option<u32>>=const{std::cell::Cell::new(None)};}
pub(super) fn layout_dpi() -> Option<u32> {
    DPI.with(|v| v.get())
}
pub(super) fn capture_on_private_desktop(dir: &Path) -> Result<(), String> {
    capture_on_private_desktop_at_dpis(dir, vec![96, 144])
}
pub(super) fn capture_display_on_private_desktop(dir: &Path) -> Result<(), String> {
    capture_on_private_desktop_at_dpis(dir, vec![120, 192])
}
fn capture_on_private_desktop_at_dpis(dir: &Path, dpis: Vec<u32>) -> Result<(), String> {
    use windows_sys::Win32::System::StationsAndDesktops::*;
    let name = wide(&format!(
        "HarborTrayQA-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    let desk = unsafe {
        CreateDesktopW(
            name.as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            null(),
        )
    };
    if desk == 0 {
        return Err(winerr("创建独立验收桌面"));
    }
    // No SWITCHDESKTOP right, and no change to the user's input desktop.
    // Keep the owned creation handle separate from the handle USER associates
    // with the worker. Windows does not allow CloseDesktop on that thread handle.
    let result = std::thread::scope(|s| {
        s.spawn(move || -> Result<(), String> {
            let previous = unsafe {
                GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId())
            };
            let attached = unsafe {
                OpenDesktopW(
                    name.as_ptr(),
                    0,
                    0,
                    DESKTOP_CREATEWINDOW
                        | DESKTOP_CREATEMENU
                        | DESKTOP_READOBJECTS
                        | DESKTOP_WRITEOBJECTS,
                )
            };
            if attached == 0 {
                return Err(winerr("打开验收桌面"));
            }
            if unsafe { SetThreadDesktop(attached) } == 0 {
                unsafe {
                    CloseDesktop(attached);
                }
                return Err(winerr("连接独立验收桌面"));
            }
            // Synthetic messages only on this private desktop. Disable IME for
            // this worker before its first HWND, never for other UI threads.
            let result = if unsafe {
                windows_sys::Win32::UI::Input::Ime::ImmDisableIME(
                    windows_sys::Win32::System::Threading::GetCurrentThreadId(),
                )
            } == 0
            {
                Err("无法为独立托盘截图线程停用输入法".into())
            } else {
                dpis.into_iter().try_for_each(|d| run(d, Some(dir)))
            };
            if unsafe { SetThreadDesktop(previous) } != 0 {
                unsafe {
                    CloseDesktop(attached);
                }
            }
            result
        })
        .join()
    });
    let closed = unsafe { CloseDesktop(desk) };
    let result = result.map_err(|_| "托盘截图线程意外退出".to_string())?;
    result?;
    if closed == 0 {
        return Err(winerr("关闭独立验收桌面"));
    }
    Ok(())
}
struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
        APP.with(|a| a.borrow_mut().take());
    }
}
struct Reset(Option<u32>);
impl Drop for Reset {
    fn drop(&mut self) {
        DPI.with(|v| v.set(self.0));
    }
}
fn check(ok: bool, why: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("托盘验收：{why}"))
    }
}
pub(super) fn run(d: u32, out: Option<&Path>) -> Result<(), String> {
    unsafe {
        let _reset = Reset(DPI.with(|v| v.replace(Some(d))));
        #[cfg(test)]
        let h = if out.is_none() {
            create_focus_test()?
        } else {
            create_mode(true, None, true)?
        };
        #[cfg(not(test))]
        let h = create_mode(true, None, true)?;
        let window = Window(h);
        let h = window.0;
        if out.is_some() {
            // ImmDisableIME prevents a default IME HWND, but focusing an EDIT
            // can still activate TSF through its input context. These controls
            // only receive synthetic messages on the private screenshot desktop.
            // Remove contexts before showing/focusing; ordinary hidden tests and
            // the visible control center retain their normal input contexts.
            use windows_sys::Win32::UI::Input::Ime::{ImmAssociateContextEx, IACE_CHILDREN};
            if ImmAssociateContextEx(h, 0, IACE_CHILDREN) == 0 {
                return Err("无法隔离托盘截图控件的输入上下文".into());
            }
        }
        #[cfg(test)]
        if out.is_some() {
            use windows_sys::Win32::UI::Input::Ime::{
                ImmGetContext, ImmGetDefaultIMEWnd, ImmReleaseContext,
            };
            let filter = GetDlgItem(h, FILTER);
            let context = ImmGetContext(filter);
            if context != 0 {
                ImmReleaseContext(filter, context);
                return Err("独立托盘截图筛选框仍有输入上下文".into());
            }
            if ImmGetDefaultIMEWnd(filter) != 0 {
                return Err("独立托盘截图线程仍有默认输入法窗口".into());
            }
        }
        let win = |id| GetDlgItem(h, id);
        let msg = |id, m, w, l| SendMessageW(win(id), m, w, l);
        let click = |id| {
            msg(id, BM_CLICK, 0, 0);
        };
        let caption = |id| {
            let mut b = [0; 360];
            let n = GetWindowTextW(win(id), b.as_mut_ptr(), 360);
            String::from_utf16_lossy(&b[..n.max(0) as usize])
        };
        let shown = |id| GetWindowLongW(win(id), GWL_STYLE) as u32 & WS_VISIBLE != 0;
        let count = || msg(LIST, LB_GETCOUNT, 0, 0);
        let item = |i| {
            let mut b = [0; 520];
            let n = msg(LIST, LB_GETTEXT, i, b.as_mut_ptr() as isize);
            String::from_utf16_lossy(&b[..n.max(0) as usize])
        };
        let place = |state: &str| -> Result<(), String> {
            if let Some(dir) = out {
                capture::save(h, &dir.join(format!("tray-{state}-{d}.bmp")))?;
            }
            Ok(())
        };
        check(IsWindowVisible(h) == 0, "验收窗口可见")?;
        if out.is_some() {
            ShowWindow(h, SW_SHOWNOACTIVATE);
            UpdateWindow(h);
        }
        click(14);
        check(
            tray_page::active() && shown(EMPTY) && !shown(LIST) && count() == 0,
            "进入时没有显示未读页",
        )?;
        check(app(|a| a.tray_reads) == Some(0), "打开页面意外读取了托盘")?;
        place("initial")?;
        // Loading, timeout, and failure must never turn the last successful snapshot into an empty list.
        let base = [
            "音量控制器",
            "同步中心",
            "耳机管理器",
            "同步中心",
            "更新服务",
            "演示用长名称 / 测试显示器色彩与音频设置面板（工作室输出设备）",
        ];
        let put = |res| {
            app(|a| a.tray.finish(res));
            render(h);
        };
        put(Ok(base.iter().map(|s| s.to_string()).collect()));
        check(
            count() == 6 && shown(LIST) && !shown(EMPTY),
            "成功快照未显示六行",
        )?;
        check(
            item(0) == base[0] && item(5) == base[5],
            "原生列表文字不正确",
        )?;
        place("list")?;
        text(h, FILTER, "同步");
        let mut edit_rect: RECT = zeroed();
        msg(
            FILTER,
            windows_sys::Win32::UI::Controls::EM_GETRECT,
            0,
            (&mut edit_rect as *mut RECT) as isize,
        );
        check(
            shown(FILTER)
                && edit_rect.right - edit_rect.left >= px(35, d)
                && edit_rect.bottom - edit_rect.top > 0,
            &format!(
                "筛选输入区异常: visible={} format=({}, {}, {}, {})",
                shown(FILTER),
                edit_rect.left,
                edit_rect.top,
                edit_rect.right,
                edit_rect.bottom
            ),
        )?;
        check(
            count() == 2 && item(1) == "同步中心" && caption(STATUS).contains("匹配 2 项"),
            "筛选或同名项丢失",
        )?;
        place("filter")?;
        msg(LIST, LB_SETCURSEL, 1, 0);
        text(h, FILTER, "");
        check(msg(LIST, LB_GETCURSEL, 0, 0) == 3, "清掉筛选后选错同名项")?;
        SetFocus(win(READ_TRAY));
        check(GetFocus() == win(READ_TRAY), "刷新按钮没有获得焦点")?;
        let (release, wait) = std::sync::mpsc::channel::<()>();
        app(|a| {
            a.tray.start(move || {
                let _ = wait.recv();
                Err(TrayIssue::Failed("测试读取没有完成，请重新刷新。".into()))
            })
        })
        .unwrap()?;
        render(h);
        check(
            count() == 6 && caption(STATUS).contains("保留上次 6 项"),
            "刷新清掉了列表",
        )?;
        check(
            GetFocus() == win(LIST),
            "刷新按钮禁用时未将焦点交给可浏览的旧列表",
        )?;
        app(|a| {
            a.tray
                .poll(Instant::now() + std::time::Duration::from_secs(5))
        });
        render(h);
        check(
            count() == 6 && caption(STATUS).contains("超时"),
            "超时被当成空项",
        )?;
        release.send(()).map_err(|e| e.to_string())?;
        let end = Instant::now() + std::time::Duration::from_secs(3);
        while app(|a| a.tray.busy()) == Some(true) && Instant::now() < end {
            poll(h);
            std::thread::yield_now();
        }
        check(
            caption(STATUS).contains("刷新失败") && count() == 6 && GetFocus() == win(LIST),
            "错误没有保留上次列表与浏览焦点",
        )?;
        msg(
            LIST,
            WM_KEYDOWN,
            windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_END as usize,
            0,
        );
        check(
            caption(DETAIL) == base[5] && caption(STATUS).contains("刷新失败"),
            "浏览旧列表时错误详情遮住了所选全名",
        )?;
        SetFocus(win(FILTER));
        check(
            caption(DETAIL).contains("请重新刷新"),
            "离开列表后没有恢复错误详情",
        )?;
        place("stale")?;
        text(h, FILTER, "没有这项");
        check(
            count() == 0 && shown(EMPTY) && caption(EMPTY).contains("没有匹配"),
            "无匹配与成功空结果混淆",
        )?;
        click(CLEAR);
        check(count() == 6, "清除筛选失效")?;
        msg(LIST, LB_SETCURSEL, 3, 0);
        SetFocus(win(LIST));
        check(
            msg(LIST, LB_GETCURSEL, 0, 0) == 3 && GetFocus() == win(LIST),
            "刷新前没有建立列表选中与焦点",
        )?;
        let (refresh_release, refresh_wait) = std::sync::mpsc::channel::<()>();
        app(|a| {
            a.tray.start(move || {
                let _ = refresh_wait.recv();
                Ok(base.iter().rev().map(|s| s.to_string()).collect())
            })
        })
        .unwrap()?;
        render(h);
        check(
            count() == 6 && msg(LIST, LB_GETCURSEL, 0, 0) == 3 && GetFocus() == win(LIST),
            "在途刷新清掉了选中项或列表焦点",
        )?;
        refresh_release.send(()).map_err(|e| e.to_string())?;
        let end = Instant::now() + std::time::Duration::from_secs(3);
        while app(|a| a.tray.busy()) == Some(true) && Instant::now() < end {
            poll(h);
            std::thread::yield_now();
        }
        check(
            msg(LIST, LB_GETCURSEL, 0, 0) == 4 // second occurrence in the reversed fixture
                && GetFocus() == win(LIST)
                && item(4) == "同步中心",
            "刷新后的同名项没有按原 occurrence 保留选中与焦点",
        )?;
        put(Ok(Vec::new()));
        check(
            count() == 0
                && caption(STATUS).contains("0 项")
                && caption(EMPTY).contains("本次没有返回"),
            "成功空结果未清理旧项",
        )?;
        place("empty")?;
        put(Err(TrayIssue::Unavailable(
            "Windows 没有公开此通知区域的列表。".into(),
        )));
        check(
            caption(STATUS).contains("系统未提供") && !shown(LIST),
            "不支持的系统没有说明",
        )?;
        place("unavailable")?;
        let long = format!("{} 🎧 监听输出", "🎵".repeat(210));
        put(Ok(vec![long.clone()]));
        check(
            item(0) == long
                && GetWindowTextLengthW(win(DETAIL)) as usize == long.encode_utf16().count(),
            "完整名称或原生可访问文字被截断",
        )?;
        put(Ok((0..64)
            .map(|i| format!("验收项目 {:02}", i + 1))
            .collect()));
        msg(
            LIST,
            WM_KEYDOWN,
            windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_END as usize,
            0,
        );
        check(
            msg(LIST, LB_GETCURSEL, 0, 0) == 63 && caption(DETAIL).contains("64"),
            "键盘无法浏览最后一项",
        )?;
        check(
            app(|a| (a.tray_reads, a.requests, a.shell_actions)) == Some((0, 0, 0)),
            "筛选或浏览触发了外部动作",
        )?;
        let original = client_rect(h);
        let mut wr: RECT = zeroed();
        GetWindowRect(h, &mut wr);
        for (w, height) in [(500, 405), (380, 320)] {
            SetWindowPos(
                h,
                0,
                0,
                0,
                px(w, d) + wr.right - wr.left - original.right,
                px(height, d) + wr.bottom - wr.top - original.bottom,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let host = client_rect(h);
            let mut cr: RECT = zeroed();
            for id in [11, FILTER, CLEAR, LIST, DETAIL, READ_TRAY, KICK, SETTINGS] {
                GetWindowRect(win(id), &mut cr);
                MapWindowPoints(0, h, (&mut cr as *mut RECT).cast(), 2);
                check(
                    cr.left >= 0
                        && cr.top >= 0
                        && cr.right <= host.right + 1
                        && cr.bottom <= host.bottom + 1
                        && cr.right > cr.left
                        && cr.bottom > cr.top,
                    "最小尺寸有控件被裁掉",
                )?;
            }
        }
        // Only screenshot runs live on our private desktop. Keep cargo tests hidden.
        if out.is_some() {
            ShowWindow(h, SW_HIDE);
            ShowWindow(h, SW_SHOWNOACTIVATE);
            UpdateWindow(h);
        }
        let host = client_rect(h);
        let mut cr: RECT = zeroed();
        for id in [11, FILTER, CLEAR, LIST, DETAIL, READ_TRAY, KICK, SETTINGS] {
            GetWindowRect(win(id), &mut cr);
            MapWindowPoints(0, h, (&mut cr as *mut RECT).cast(), 2);
            check(
                cr.left >= 0
                    && cr.top >= 0
                    && cr.right <= host.right + 1
                    && cr.bottom <= host.bottom + 1
                    && cr.right > cr.left
                    && cr.bottom > cr.top,
                "恢复显示后控件未重新布局",
            )?;
        }
        tray_page::key(
            h,
            windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_F5 as u32,
        );
        check(app(|a| a.tray_reads) == Some(1), "F5 没有触发一次显式刷新")?;
        text(h, FILTER, "x");
        tray_page::key(h, VK_ESCAPE as u32);
        check(
            caption(FILTER).is_empty() && tray_page::active(),
            "Esc 未先清除筛选",
        )?;
        tray_page::key(h, VK_ESCAPE as u32);
        check(app(|a| a.model.tab) == Some(Tab::Home), "Esc 未返回总览")?;
        SetWindowPos(
            h,
            0,
            0,
            0,
            wr.right - wr.left,
            wr.bottom - wr.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        favorites::exercise(h, d, out)?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    mod hover;
    #[test]
    fn pending_first_read_keeps_an_operable_focus_on_return_and_completion() {
        use super::*;
        unsafe {
            let window = Window(create_focus_test().unwrap());
            let h = window.0;
            let filter = GetDlgItem(h, FILTER);
            action(h, 14);
            assert_eq!(GetFocus(), GetDlgItem(h, READ_TRAY));
            let (release, hold) = std::sync::mpsc::channel::<()>();
            app(|a| {
                a.tray.start(move || {
                    let _ = hold.recv();
                    Ok(vec!["后台完成的项目".into()])
                })
            })
            .unwrap()
            .unwrap();
            render(h);
            assert_eq!(GetFocus(), filter);
            action(h, 11);
            action(h, 14);
            assert_eq!(GetFocus(), filter);
            release.send(()).unwrap();
            let end = Instant::now() + std::time::Duration::from_secs(3);
            while app(|a| a.tray.busy()) == Some(true) && Instant::now() < end {
                poll(h);
                std::thread::yield_now();
            }
            assert_eq!(SendMessageW(GetDlgItem(h, LIST), LB_GETCOUNT, 0, 0), 1);
            assert_eq!(GetFocus(), filter);
        }
    }

    #[test]
    fn hidden_native_tray_at_two_layout_dpis() {
        for d in [96, 144] {
            super::run(d, None).unwrap();
        }
    }
    #[test]
    fn hidden_native_tray_at_125_and_200_percent_layout_dpis() {
        for d in [120, 192] {
            super::run(d, None).unwrap();
        }
    }

    #[test]
    fn private_capture_completes_all_four_dpis_and_preserves_ordinary_filter_ime() {
        use super::*;
        use windows_sys::Win32::{
            System::{StationsAndDesktops::GetThreadDesktop, Threading::GetCurrentThreadId},
            UI::Input::Ime::{
                ImmAssociateContext, ImmCreateContext, ImmDestroyContext, ImmGetContext,
                ImmReleaseContext,
            },
        };

        struct Output(std::path::PathBuf);
        impl Drop for Output {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let output = Output(std::env::temp_dir().join(format!(
            "HarborTrayImeQA-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        std::fs::create_dir(&output.0).unwrap();
        unsafe {
            // The same native creation path as the ordinary tray, kept hidden.
            // An owned context avoids depending on the selected keyboard layout.
            let window = Window(create_mode(true, None, true).unwrap());
            let filter = GetDlgItem(window.0, FILTER);
            let context = ImmCreateContext();
            assert_ne!(context, 0);
            let previous = ImmAssociateContext(filter, context);
            struct Context {
                filter: HWND,
                owned: isize,
                previous: isize,
            }
            impl Drop for Context {
                fn drop(&mut self) {
                    unsafe {
                        ImmAssociateContext(self.filter, self.previous);
                        ImmDestroyContext(self.owned);
                    }
                }
            }
            let _context = Context {
                filter,
                owned: context,
                previous,
            };
            let caller_desktop = GetThreadDesktop(GetCurrentThreadId());
            capture_on_private_desktop(&output.0).unwrap();
            capture_display_on_private_desktop(&output.0).unwrap();
            assert_eq!(GetThreadDesktop(GetCurrentThreadId()), caller_desktop);
            let actual = ImmGetContext(filter);
            assert_eq!(actual, context, "capture disabled another thread's IME");
            assert_ne!(ImmReleaseContext(filter, actual), 0);
            text(window.0, FILTER, "中文筛选");
            let end = GetWindowTextLengthW(filter);
            SendMessageW(
                filter,
                windows_sys::Win32::UI::Controls::EM_SETSEL,
                end as usize,
                end as isize,
            );
            for ch in "输入".encode_utf16() {
                SendMessageW(filter, WM_CHAR, ch as usize, 0);
            }
            let mut buffer = [0_u16; 32];
            let length = GetWindowTextW(filter, buffer.as_mut_ptr(), buffer.len() as i32);
            assert_eq!(
                String::from_utf16_lossy(&buffer[..length as usize]),
                "中文筛选输入"
            );
        }
        let mut expected = Vec::new();
        for dpi in [96, 120, 144, 192] {
            for state in ["initial", "list", "filter", "stale", "empty", "unavailable"] {
                expected.push(format!("tray-{state}-{dpi}.bmp"));
            }
            for state in ["saved", "missing", "contrast"] {
                expected.push(format!("tray-favorites-{state}-{dpi}.bmp"));
            }
        }
        let mut observed: Vec<_> = std::fs::read_dir(&output.0)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let bytes = std::fs::read(entry.path()).unwrap();
                assert!(bytes.len() > 54 && bytes.starts_with(b"BM"));
                entry.file_name().into_string().unwrap()
            })
            .collect();
        expected.sort();
        observed.sort();
        assert_eq!(observed, expected);
    }
}
