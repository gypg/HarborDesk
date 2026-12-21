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
            let top = px(timer_top() + 40, scale).min(h);
            let bottom = px(timer_top() + 90, scale).min(h);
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
            let y = px(timer_top() + 65, scale).min(h.saturating_sub(1));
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
            let y = px(timer_top() + 65, scale).min(h.saturating_sub(1));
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

        appearance_checks(hwnd, focus_baseline)?;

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

fn appearance_checks(hwnd: HWND, focus: HWND) -> Result<(), String> {
    TEST_STAMP.with(|v| {
        v.set(Some(crate::scene::Stamp {
            year: 2024,
            month: 2,
            day: 29,
            hour: 13,
            minute: 25,
            second: 37,
        }))
    });
    let result = (|| {
        let mut hashes = std::collections::HashSet::new();
        for family in [Family::Lume, Family::GlassBoard] {
            for slot in 0..if family == Family::Lume { 12 } else { 13 } {
                let style = Style { family, slot };
                if style.retired() {
                    continue;
                }
                unsafe {
                    SendMessageW(
                        hwnd,
                        WM_COMMAND,
                        (if family == Family::Lume {
                            ui::STYLE_LUME
                        } else {
                            ui::STYLE_GLASS
                        } + slot as i32) as usize,
                        0,
                    );
                }
                if with(|w| w.appearance.style) != Some(style) {
                    return Err(format!("样式命令未生效：{}", style.name()));
                }
                let hash = frame_hash(hwnd).map_err(|e| format!("{}：{e}", style.name()))?;
                if !hashes.insert(hash) {
                    return Err(format!("实际绘制重复：{}", style.name()));
                }
                require_no_focus_steal(hwnd, focus, "切换样式")?;
            }
        }
        for &percent in &SCALES {
            let old_edit = window_text(unsafe { GetDlgItem(hwnd, ID_EDIT) });
            unsafe {
                SendDlgItemMessageW(
                    hwnd,
                    ui::SCALE,
                    CB_SETCURSEL,
                    SCALES.iter().position(|&n| n == percent).unwrap(),
                    0,
                );
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    ui::APPLY as usize,
                    GetDlgItem(hwnd, ui::APPLY),
                );
            }
            if with(|w| w.appearance.active().scale) != Some(percent) {
                return Err(format!("{percent}% 缩放未生效"));
            }
            if window_text(unsafe { GetDlgItem(hwnd, ID_EDIT) }) != old_edit {
                return Err("缩放丢失倒计时草稿".into());
            }
            let mut edit: RECT = unsafe { zeroed() };
            let mut client: RECT = unsafe { zeroed() };
            unsafe {
                GetWindowRect(GetDlgItem(hwnd, ID_EDIT), &mut edit);
                GetClientRect(hwnd, &mut client);
            }
            if edit.right <= edit.left || edit.bottom <= edit.top || client.right < 1 {
                return Err("缩放后原生控件无效".into());
            }
            for id in ui::control_ids() {
                let control = unsafe { GetDlgItem(hwnd, id) };
                let mut rect: RECT = unsafe { zeroed() };
                unsafe {
                    GetWindowRect(control, &mut rect);
                    MapWindowPoints(0, hwnd, &mut rect as *mut RECT as *mut POINT, 2);
                }
                if rect.left < 0
                    || rect.top < 0
                    || rect.right > client.right + 1
                    || rect.bottom > client.bottom + 1
                {
                    return Err(format!(
                        "{percent}% 控件 {id} 超出客户区 [{},{},{},{}] / {}x{}",
                        rect.left, rect.top, rect.right, rect.bottom, client.right, client.bottom
                    ));
                }
                let font = unsafe { SendMessageW(control, WM_GETFONT, 0, 0) };
                if font == 0 {
                    return Err(format!("控件 {id} 缺少 DPI 字体"));
                }
            }
            frame_hash(hwnd)?;
            require_no_focus_steal(hwnd, focus, "26 档缩放")?;
        }
        let mut p = with(|w| w.appearance.clone()).unwrap();
        p.active_mut().scale = 100;
        ui::commit_appearance(hwnd, p, true)?;
        ui::sync_editor(hwnd);
        let mut material_hashes = std::collections::HashSet::new();
        for index in 0..3 {
            unsafe {
                SendDlgItemMessageW(hwnd, ui::MATERIAL, CB_SETCURSEL, index, 0);
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    ui::APPLY as usize,
                    GetDlgItem(hwnd, ui::APPLY),
                );
            }
            material_hashes.insert(frame_hash(hwnd)?);
        }
        if material_hashes.len() != 3 {
            return Err("三种材质没有实际绘制差异".into());
        }
        let mut p = with(|w| w.appearance.clone()).unwrap();
        p.style = Style {
            family: Family::Lume,
            slot: 4,
        };
        p.lume[4].custom_color = true;
        p.lume[4].alpha = 255;
        p.lume[4].color = 0xff6600;
        ui::commit_appearance(hwnd, p.clone(), true)?;
        let opaque = frame_hash(hwnd)?;
        p.lume[4].alpha = 0;
        ui::commit_appearance(hwnd, p, true)?;
        if opaque == frame_hash(hwnd)? {
            return Err("颜色透明度没有影响像素".into());
        }
        render_client(hwnd, |dc, _, _| {
            let p = with(|w| w.appearance.clone()).unwrap();
            let [cw, ch] = p.clock_size();
            let scale = dpi_of(hwnd);
            let ox = px((base_size()[0] - cw) / 2, scale);
            let oy = px(10, scale);
            let height = px(ch, scale);
            for y in (0..height).step_by(7) {
                let expected = crate::scene::background(p.active().material, y, height);
                let expected = (expected >> 16) & 255 | expected & 0xff00 | (expected & 255) << 16;
                for x in (0..px(cw, scale)).step_by(7) {
                    let actual = unsafe { GetPixel(dc, ox + x, oy + y) };
                    if actual != expected {
                        return Err("透明度 0 仍留下时钟墨迹".into());
                    }
                }
            }
            Ok(())
        })?;
        if with(|w| w.appearance.style.slot) != Some(4) {
            return Err("退役槽被重排".into());
        }
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, ui::LOCK as usize, 0);
        }
        if with(|w| w.appearance.active().locked) != Some(true) {
            return Err("锁定命令失败".into());
        }
        let mut before: RECT = unsafe { zeroed() };
        unsafe {
            GetWindowRect(hwnd, &mut before);
        }
        let mut proposed = RECT {
            left: 10,
            top: 20,
            right: 100,
            bottom: 150,
        };
        unsafe {
            SendMessageW(hwnd, WM_MOVING, 0, &mut proposed as *mut RECT as isize);
        }
        if proposed.left != before.left || proposed.top != before.top {
            return Err("锁定未阻止用户拖动".into());
        }
        unsafe {
            SetDlgItemTextW(hwnd, ID_EDIT, wide("41.125").as_ptr());
            SendMessageW(hwnd, WM_TIMECHANGE, 0, 0);
        }
        if window_text(unsafe { GetDlgItem(hwnd, ID_EDIT) }) != "41.125" {
            return Err("时间变更清除了草稿".into());
        }
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("外观自检显示了窗口".into());
        }
        require_no_focus_steal(hwnd, focus, "外观自检完成")?;
        Ok(())
    })();
    TEST_STAMP.with(|v| v.set(None));
    result
}
fn frame_hash(hwnd: HWND) -> Result<u64, String> {
    let mut hash = 0xcbf29ce484222325u64;
    render_client(hwnd, |dc, w, h| {
        let scale = dpi_of(hwnd);
        let top = px(10, scale);
        let bottom = px(timer_top() - 4, scale).min(h);
        let mut colored = 0;
        for y in (top..bottom).step_by(5) {
            for x in (0..w).step_by(5) {
                let p = unsafe { GetPixel(dc, x, y) };
                if p == u32::MAX {
                    return Err("离屏像素读取失败".into());
                }
                if p != unsafe { GetSysColor(COLOR_WINDOW) } {
                    colored += 1;
                }
                hash = (hash ^ p as u64).wrapping_mul(0x100000001b3);
            }
        }
        if colored < 8
            && with(|w| {
                w.appearance.active().material != Material::None
                    && w.appearance.active().opacity() > 0
            }) == Some(true)
        {
            return Err("时钟画布没有像素".into());
        }
        Ok(())
    })?;
    Ok(hash)
}

#[cfg(test)]
mod tests {
    #[test]
    fn hidden_native_timer_catalogs_all_scales_materials_lock_and_no_activation() {
        super::self_check().unwrap();
    }
}

/// Two separate runner processes use this to prove a real close/restart readback.
pub fn restart_check(dir: &std::path::Path, restore: bool) -> Result<(), String> {
    if !dir.is_absolute() {
        return Err("重启自检要求绝对路径".into());
    }
    if !restore && (dir.join(APPEARANCE_FILE).exists() || dir.join("clock-v1.json").exists()) {
        return Err("重启种子目录已有记录，请使用新的私有目录".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if STATE.with(|s| s.borrow().is_some()) {
        return Err("自检线程已有窗口".into());
    }
    const BASE: i64 = 1_800_000_000_000;
    TEST_CLOCK.with(|t| t.set(Some(BASE)));
    SUPPRESS_UI.with(|s| s.set(true));
    STATE.with(|s| *s.borrow_mut() = Some(Widget::new(Config::default()).load(dir)));
    let hwnd = match build(false) {
        Ok(h) => h,
        Err(e) => {
            drop_state();
            TEST_CLOCK.with(|t| t.set(None));
            SUPPRESS_UI.with(|s| s.set(false));
            return Err(e);
        }
    };
    let result = (|| {
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("重启自检窗口被显示".into());
        }
        if restore {
            if with(|w| w.phase()) != Some(Phase::Paused)
                || with(|w| w.timer.remaining_ms(BASE + 300_000)) != Some(17_250)
            {
                return Err("跨进程倒计时恢复错误".into());
            }
            let p = with(|w| w.appearance.clone()).unwrap();
            if p.style
                != (Style {
                    family: Family::Lume,
                    slot: 10,
                })
                || p.active().scale != 230
                || p.active().color != 0x39a5ff
                || p.active().alpha != 173
                || !p.active().locked
                || p.active().material != Material::Frosted
                || p.active().font != "Consolas"
                || p.lume[3].scale != 270
                || p.lume[4].color != 0xabcdef
            {
                return Err("跨进程外观或旧槽恢复错误".into());
            }
            frame_hash(hwnd)?;
        } else {
            unsafe {
                SetDlgItemTextW(hwnd, ID_EDIT, wide("17.25").as_ptr());
            }
            press(hwnd, ID_START, "跨进程开始")?;
            if with(|w| w.phase()) != Some(Phase::Running) {
                return Err("种子倒计时未开始".into());
            }
            press(hwnd, ID_PAUSE, "跨进程暂停")?;
            if with(|w| w.phase()) != Some(Phase::Paused) {
                return Err("种子倒计时未暂停".into());
            }
            let mut p = with(|w| w.appearance.clone()).unwrap();
            p.select(Style {
                family: Family::Lume,
                slot: 10,
            })?;
            let a = p.active_mut();
            a.scale = 230;
            a.color = 0x39a5ff;
            a.alpha = 173;
            a.custom_color = true;
            a.locked = true;
            a.material = Material::Frosted;
            a.font = "Consolas".into();
            p.lume[3].scale = 270;
            p.lume[4].color = 0xabcdef;
            ui::commit_appearance(hwnd, p, true)?;
        }
        unsafe {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        if unsafe { IsWindow(hwnd) } != 0 {
            return Err("跨进程窗口关闭失败".into());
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
    TEST_CLOCK.with(|t| t.set(None));
    SUPPRESS_UI.with(|s| s.set(false));
    result
}
#[cfg(test)]
mod durable_tests {
    use super::*;
    use crate::test_support::Scratch;
    fn fixture(
        dir: &std::path::Path,
        body: impl FnOnce(HWND) -> Result<(), String>,
    ) -> Result<(), String> {
        SUPPRESS_UI.with(|s| s.set(true));
        STATE.with(|s| *s.borrow_mut() = Some(Widget::new(Config::default()).load(dir)));
        let h = build(false)?;
        let result = body(h);
        if unsafe { IsWindow(h) } != 0 {
            unsafe {
                DestroyWindow(h);
            }
        }
        drain_messages();
        drop_state();
        SUPPRESS_UI.with(|s| s.set(false));
        result
    }
    #[test]
    fn stale_external_snapshot_restores_actual_geometry_and_preserves_drafts() {
        let d = Scratch::new();
        let mut seed = Journal::open(&d.0, APPEARANCE_FILE).unwrap();
        seed.save(Preferences::default()).unwrap();
        fixture(&d.0, |h| {
            let old = with(|w| w.appearance.clone()).unwrap();
            let mut before: RECT = unsafe { zeroed() };
            unsafe {
                GetWindowRect(h, &mut before);
                SetDlgItemTextW(h, ID_EDIT, wide("81.375").as_ptr());
                SetDlgItemTextW(h, ui::FONT, wide("draft font").as_ptr());
            }
            let mut other = Journal::open(&d.0, APPEARANCE_FILE)?;
            let mut changed = old.clone();
            changed.lume[0].alpha = 121;
            other.save(changed)?;
            let bytes = std::fs::read(d.0.join(APPEARANCE_FILE)).map_err(|e| e.to_string())?;
            let mut next = old.clone();
            next.active_mut().scale = 300;
            next.active_mut().position = Some((0, 0));
            assert!(ui::commit_appearance(h, next, true).is_err());
            assert!(ui::commit_appearance(h, old.clone(), true).is_err());
            assert_eq!(with(|w| w.appearance.clone()), Some(old));
            let mut after: RECT = unsafe { zeroed() };
            unsafe {
                GetWindowRect(h, &mut after);
            }
            assert_eq!(
                [before.left, before.top, before.right, before.bottom],
                [after.left, after.top, after.right, after.bottom]
            );
            assert_eq!(window_text(unsafe { GetDlgItem(h, ID_EDIT) }), "81.375");
            assert_eq!(
                window_text(unsafe { GetDlgItem(h, ui::FONT) }),
                "draft font"
            );
            assert_eq!(std::fs::read(d.0.join(APPEARANCE_FILE)).unwrap(), bytes);
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn future_corrupt_and_empty_appearance_blocks_native_changes() {
        let d = Scratch::new();
        for bytes in [
            b"{}".to_vec(),
            b"{".to_vec(),
            Vec::new(),
            serde_json::to_vec(&Preferences {
                version: 40,
                ..Preferences::default()
            })
            .unwrap(),
        ] {
            std::fs::write(d.0.join(APPEARANCE_FILE), &bytes).unwrap();
            fixture(&d.0, |h| {
                assert_eq!(with(|w| w.appearance_read_only), Some(true));
                require_enabled(h, ui::APPLY, false, "未来配置外观应用")?;
                let old = with(|w| w.appearance.clone()).unwrap();
                unsafe {
                    SendMessageW(h, WM_COMMAND, (ui::STYLE_LUME + 7) as usize, 0);
                }
                assert_eq!(with(|w| w.appearance.clone()), Some(old));
                assert_eq!(std::fs::read(d.0.join(APPEARANCE_FILE)).unwrap(), bytes);
                Ok(())
            })
            .unwrap();
        }
    }
    #[test]
    fn saved_retired_selector_uses_simple_profile_and_keeps_all_old_slots() {
        for retired in [3, 4] {
            let d = Scratch::new();
            let mut p = Preferences::default();
            p.style.slot = retired;
            p.lume[3].scale = 270;
            p.lume[4].color = 0xabcdef;
            p.lume[5].scale = 180;
            let mut j = Journal::open(&d.0, APPEARANCE_FILE).unwrap();
            j.save(p.clone()).unwrap();
            let bytes = std::fs::read(d.0.join(APPEARANCE_FILE)).unwrap();
            fixture(&d.0, |h| {
                let runtime = with(|w| w.appearance.clone()).unwrap();
                assert_eq!(runtime.style.slot, 5);
                assert_eq!(runtime.active().scale, 180);
                assert_eq!(runtime.lume, p.lume);
                assert_eq!(std::fs::read(d.0.join(APPEARANCE_FILE)).unwrap(), bytes);
                frame_hash(h)?;
                Ok(())
            })
            .unwrap();
        }
    }
    #[test]
    fn future_timer_blocks_controls_but_keeps_independent_appearance() {
        let d = Scratch::new();
        let bytes = b"{\"version\":99}";
        std::fs::write(d.0.join("clock-v1.json"), bytes).unwrap();
        fixture(&d.0, |h| {
            assert_eq!(with(|w| w.read_only), Some(true));
            require_enabled(h, ID_START, false, "未来倒计时开始")?;
            unsafe {
                SendMessageW(h, WM_COMMAND, (ui::STYLE_GLASS + 11) as usize, 0);
                SendMessageW(h, WM_CLOSE, 0, 0);
            }
            assert_eq!(std::fs::read(d.0.join("clock-v1.json")).unwrap(), bytes);
            assert_eq!(
                Journal::<Preferences>::open(&d.0, APPEARANCE_FILE)?
                    .value
                    .unwrap()
                    .style,
                Style {
                    family: Family::GlassBoard,
                    slot: 11
                }
            );
            Ok(())
        })
        .unwrap();
    }
}

#[cfg(test)]
#[test]
fn d08_production_clock_consumes_common_style_identity() {
    let dir = std::env::temp_dir().join(format!(
        "d08-clock-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let identity = harbor_widget_style::runtime::Identity::new(
        &dir,
        harbor_widget_style::Kind::Clock,
        "primary",
    )
    .unwrap();
    STATE.with(|s| *s.borrow_mut() = Some(Widget::new(Config::default()).load(&dir)));
    let hwnd = build(false).unwrap();
    let result = harbor_widget_style::native::runtime::verify_consumer(hwnd).and_then(|()| {
        // Existing position persistence also calls the rich appearance journal.
        // It must preserve the shared theme's chosen material and color.
        remember_position(hwnd);
        let current = harbor_widget_style::native::runtime::monitor(hwnd)?;
        if current.applied.appearances[current.applied.theme].material
            != harbor_widget_style::Material::Solid
            || current.applied.appearances[current.applied.theme].panel_color != 0x28496a
        {
            return Err("时钟位置保存覆盖了统一材质或颜色".into());
        }
        Ok(())
    });
    unsafe {
        DestroyWindow(hwnd);
    }
    drop_state();
    result.unwrap();
    STATE.with(|s| *s.borrow_mut() = Some(Widget::new(Config::default()).load(&dir)));
    let second = build(false).unwrap();
    let restored = harbor_widget_style::native::runtime::monitor(second).unwrap();
    assert_eq!(
        (
            restored.applied.theme,
            restored.applied.scale,
            restored.applied.locked
        ),
        (2, 150, true)
    );
    unsafe {
        SendMessageW(second, WM_CLOSE, 0, 0);
    }
    drop_state();
    assert!(!harbor_widget_style::runtime::should_restore(&identity).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}
