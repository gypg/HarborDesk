//! Headless verification with private controls and a synthetic clock.
use super::*;

fn window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
    }
}

fn control(hwnd: HWND, id: i32) -> Result<HWND, String> {
    let handle = unsafe { GetDlgItem(hwnd, id) };
    if handle == 0 {
        Err(format!("隐藏自检找不到控件 {id}"))
    } else {
        Ok(handle)
    }
}

fn require_enabled(hwnd: HWND, id: i32, expected: bool, what: &str) -> Result<(), String> {
    let handle = control(hwnd, id)?;
    let actual = unsafe { IsWindowEnabled(handle) } != 0;
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "隐藏自检按钮状态错误：{what} 期望 {}，实际 {}",
            if expected { "可用" } else { "禁用" },
            if actual { "可用" } else { "禁用" }
        ))
    }
}

fn require_no_focus_steal(hwnd: HWND, baseline: HWND, what: &str) -> Result<(), String> {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground == hwnd {
        return Err(format!("隐藏自检抢占了前台焦点：{what}"));
    }
    let focus = unsafe { GetFocus() };
    if focus != baseline {
        return Err(format!("隐藏自检改变了线程焦点：{what}"));
    }
    Ok(())
}

/// Sends the exact `WM_COMMAND(BN_CLICKED)` a real button click produces.
/// `BM_CLICK` is avoided here because it moves keyboard focus to the button,
/// which would make the test itself activate the hidden window.
fn press(hwnd: HWND, id: i32, what: &str) -> Result<(), String> {
    let button = control(hwnd, id)?;
    let command = ((BN_CLICKED as usize) << 16) | (id as usize & 0xffff);
    unsafe {
        SendMessageW(hwnd, WM_COMMAND, command, button);
    }
    if unsafe { IsWindow(button) } == 0 {
        return Err(format!("隐藏自检点击后按钮消失：{what}"));
    }
    Ok(())
}

/// Calls `inspect` with a memory DC containing the real `WM_PRINTCLIENT` frame.
fn render_client(
    hwnd: HWND,
    inspect: impl FnOnce(HDC, i32, i32) -> Result<(), String>,
) -> Result<(), String> {
    unsafe {
        let mut client: RECT = zeroed();
        if GetClientRect(hwnd, &mut client) == 0 || client.right <= 0 || client.bottom <= 0 {
            return Err("隐藏自检客户区无效".to_owned());
        }
        let (w, h) = (client.right, client.bottom);
        let screen = GetDC(hwnd);
        if screen == 0 {
            return Err("隐藏自检无法取得窗口 DC".to_owned());
        }
        let mem = CreateCompatibleDC(screen);
        let bmp = if mem != 0 {
            CreateCompatibleBitmap(screen, w, h)
        } else {
            0
        };
        if mem == 0 || bmp == 0 {
            if bmp != 0 {
                DeleteObject(bmp as HGDIOBJ);
            }
            if mem != 0 {
                DeleteDC(mem);
            }
            ReleaseDC(hwnd, screen);
            return Err("隐藏自检无法创建离屏位图".to_owned());
        }
        let old = SelectObject(mem, bmp as HGDIOBJ);
        let result = if old == 0 {
            Err("隐藏自检无法选择离屏位图".to_owned())
        } else {
            SendMessageW(hwnd, WM_PRINTCLIENT, mem as usize, PRF_CLIENT as isize);
            inspect(mem, w, h)
        };
        if old != 0 {
            SelectObject(mem, old);
        }
        DeleteObject(bmp as HGDIOBJ);
        DeleteDC(mem);
        ReleaseDC(hwnd, screen);
        result
    }
}

fn count_non_background(dc: HDC, w: i32, y0: i32, y1: i32) -> i32 {
    let background = unsafe { GetSysColor(COLOR_WINDOW) };
    let mut different = 0;
    let mut y = y0.max(0);
    while y < y1 {
        let mut x = 0;
        while x < w {
            let pixel = unsafe { GetPixel(dc, x, y) };
            if pixel != u32::MAX && pixel != background {
                different += 1;
            }
            x += 2;
        }
        y += 2;
    }
    different
}

fn drain_messages() {
    unsafe {
        let mut msg: MSG = zeroed();
        while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {}
    }
}

/// Hidden native-control test. It creates a real window with `visible=false`,
/// drives the actual "开始 / 暂停 / 恢复 / 重置" handlers through WM_COMMAND, checks
/// enabling/title/state, renders `WM_PRINTCLIENT` into a memory DC to verify
/// the countdown and completion banner are painted, then closes with WM_CLOSE.
/// No store, no profile, no notification.
pub fn self_check() -> Result<(), String> {
    if STATE.with(|state| state.borrow().is_some()) {
        return Err("窗口已在运行时不能执行隐藏自检".to_owned());
    }
    // Synthetic UTC base: 2026-12-09 00:00:00Z. `TEST_CLOCK` only affects the
    // countdown math and end trigger; the visible clock still reads local time.
    const BASE_MS: i64 = 1_796_774_400_000;
    let focus_baseline = unsafe { GetFocus() };
    // A locked desktop may legitimately have no foreground window. The test
    // below checks that our hidden fixture never becomes the foreground window.
    TEST_CLOCK.with(|slot| slot.set(Some(BASE_MS)));
    SUPPRESS_UI.with(|flag| flag.set(true));
    STATE.with(|state| {
        *state.borrow_mut() = Some(Widget::new(Config {
            initial_seconds: 5.0,
            refresh_ms: 100,
            ..Config::default()
        }))
    });

    let hwnd = match build(false) {
        Ok(hwnd) => hwnd,
        Err(error) => {
            TEST_CLOCK.with(|slot| slot.set(None));
            SUPPRESS_UI.with(|flag| flag.set(false));
            drop_state();
            return Err(error);
        }
    };

    let result = (|| -> Result<(), String> {
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("隐藏自检窗口不应显示".to_owned());
        }
        if window_text(hwnd) != TITLE {
            return Err("隐藏自检初始标题错误".to_owned());
        }
        require_no_focus_steal(hwnd, focus_baseline, "创建隐藏窗口")?;

        let edit = control(hwnd, ID_EDIT)?;
        let start = control(hwnd, ID_START)?;
        let pause = control(hwnd, ID_PAUSE)?;
        let resume = control(hwnd, ID_RESUME)?;
        let reset = control(hwnd, ID_RESET)?;
        for (handle, name) in [
            (edit, "秒数输入"),
            (start, "开始"),
            (pause, "暂停"),
            (resume, "恢复"),
            (reset, "重置"),
        ] {
            if unsafe { IsWindow(handle) } == 0 {
                return Err(format!("隐藏自检缺少控件：{name}"));
            }
        }
        require_enabled(hwnd, ID_START, true, "初始开始")?;
        require_enabled(hwnd, ID_PAUSE, false, "初始暂停")?;
        require_enabled(hwnd, ID_RESUME, false, "初始恢复")?;
        require_enabled(hwnd, ID_RESET, false, "初始重置")?;

        // Start.
        unsafe {
            SetWindowTextW(edit, wide("5").as_ptr());
        }
        press(hwnd, ID_START, "开始")?;
        require_no_focus_steal(hwnd, focus_baseline, "点击开始")?;
        if with(|widget| widget.phase()) != Some(Phase::Running) {
            return Err("隐藏自检开始后未进入运行态".to_owned());
        }
        require_enabled(hwnd, ID_START, false, "运行中开始")?;
        require_enabled(hwnd, ID_PAUSE, true, "运行中暂停")?;
        require_enabled(hwnd, ID_RESUME, false, "运行中恢复")?;
        require_enabled(hwnd, ID_RESET, true, "运行中重置")?;
        if window_text(hwnd) != TITLE {
            return Err("隐藏自检运行标题错误".to_owned());
        }
        render_client(hwnd, |dc, w, h| {
            // Countdown band is y=172..222 logical, scaled once.
            let scale = dpi_of(hwnd);
            let top = px(172, scale).min(h);
            let bottom = px(222, scale).min(h);
            if count_non_background(dc, w, top, bottom) < 20 {
                return Err("隐藏自检运行态倒计时未绘制".to_owned());
            }
            Ok(())
        })?;

        // Pause.
        press(hwnd, ID_PAUSE, "暂停")?;
        require_no_focus_steal(hwnd, focus_baseline, "点击暂停")?;
        if with(|widget| widget.phase()) != Some(Phase::Paused) {
            return Err("隐藏自检暂停后未进入暂停态".to_owned());
        }
        require_enabled(hwnd, ID_START, false, "暂停中开始")?;
        require_enabled(hwnd, ID_PAUSE, false, "暂停中暂停")?;
        require_enabled(hwnd, ID_RESUME, true, "暂停中恢复")?;
        if with(|widget| widget.status.clone()).as_deref() != Some("已暂停，剩余 00:00:05。")
        {
            return Err("隐藏自检暂停文案错误".to_owned());
        }

        // Advance synthetic time while paused; the remainder must not move.
        TEST_CLOCK.with(|slot| slot.set(Some(BASE_MS + 60_000)));
        tick(hwnd);
        if with(|widget| widget.phase()) != Some(Phase::Paused) {
            return Err("隐藏自检暂停期间状态漂移".to_owned());
        }

        // Resume.
        press(hwnd, ID_RESUME, "恢复")?;
        require_no_focus_steal(hwnd, focus_baseline, "点击恢复")?;
        if with(|widget| widget.phase()) != Some(Phase::Running) {
            return Err("隐藏自检恢复后未进入运行态".to_owned());
        }
        if with(|widget| widget.timer.remaining_ms(BASE_MS + 60_000)) != Some(5000) {
            return Err("隐藏自检恢复余量错误".to_owned());
        }

        // Reset.
        press(hwnd, ID_RESET, "重置")?;
        require_no_focus_steal(hwnd, focus_baseline, "点击重置")?;
        if with(|widget| widget.phase()) != Some(Phase::Idle) {
            return Err("隐藏自检重置后未空闲".to_owned());
        }
        if with(|widget| widget.timer.remaining_ms(BASE_MS + 60_000)) != Some(0) {
            return Err("隐藏自检重置后余量未清零".to_owned());
        }
        require_enabled(hwnd, ID_RESET, false, "重置后重置")?;
        if window_text(hwnd) != TITLE {
            return Err("隐藏自检重置标题错误".to_owned());
        }

        // Completion banner.
        unsafe {
            SetWindowTextW(edit, wide("1").as_ptr());
        }
        press(hwnd, ID_START, "结束后重新开始")?;
        require_no_focus_steal(hwnd, focus_baseline, "点击再次开始")?;
        TEST_CLOCK.with(|slot| slot.set(Some(BASE_MS + 61_500)));
        unsafe {
            SendMessageW(hwnd, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize, 0);
        }
        if with(|widget| widget.finished) != Some(true) {
            return Err("隐藏自检到期未标记结束".to_owned());
        }
        if window_text(hwnd) != TITLE_DONE {
            return Err("隐藏自检到期标题错误".to_owned());
        }
        require_enabled(hwnd, ID_PAUSE, false, "结束后暂停")?;
        require_enabled(hwnd, ID_RESUME, false, "结束后恢复")?;
        require_enabled(hwnd, ID_RESET, true, "结束后重置")?;
        render_client(hwnd, |dc, w, h| {
            let scale = dpi_of(hwnd);
            // Banner starts at x=PAD. Sample its flat fill just inside the
            // left edge so antialiased glyphs cannot affect the comparison.
            let x = px(PAD + 8, scale).min(w.saturating_sub(1));
            let y = px(197, scale).min(h.saturating_sub(1));
            let pixel = unsafe { GetPixel(dc, x, y) };
            let accent = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
            if pixel != accent {
                return Err(format!(
                    "隐藏自检结束横幅未绘制：pixel={pixel:#010x} accent={accent:#010x}"
                ));
            }
            Ok(())
        })?;

        // Reset dismisses the banner.
        press(hwnd, ID_RESET, "结束横幅重置")?;
        require_no_focus_steal(hwnd, focus_baseline, "点击结束横幅重置")?;
        unsafe {
            SendMessageW(hwnd, WM_POWERBROADCAST, PBT_APMRESUMESUSPEND as usize, 0);
        }
        if with(|widget| widget.finished) != Some(false) {
            return Err("隐藏自检重置未清除结束横幅".to_owned());
        }
        render_client(hwnd, |dc, w, h| {
            let scale = dpi_of(hwnd);
            let x = px(PAD + 8, scale).min(w.saturating_sub(1));
            let y = px(197, scale).min(h.saturating_sub(1));
            let pixel = unsafe { GetPixel(dc, x, y) };
            let accent = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
            if pixel == accent {
                return Err("隐藏自检重置后横幅仍存在".to_owned());
            }
            Ok(())
        })?;

        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("隐藏自检过程中窗口变为可见".to_owned());
        }

        // Close through the real WM_CLOSE path.
        unsafe {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        if unsafe { IsWindow(hwnd) } != 0 {
            return Err("隐藏自检 WM_CLOSE 后窗口仍存在".to_owned());
        }
        Ok(())
    })();

    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    drain_messages();
    drop_state();
    TEST_CLOCK.with(|slot| slot.set(None));
    SUPPRESS_UI.with(|flag| flag.set(false));
    result
}
