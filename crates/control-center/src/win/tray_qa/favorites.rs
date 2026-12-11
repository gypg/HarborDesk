//! Native tray-favorites QA. Uses an isolated profile and exercises the real
//! asynchronous file backend through the parent window's posted completion.
use super::*;
use harbor_tray_favorites::Store;
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tray_page::{Bookmarks, FAVORITE, FILTER, LIST, VIEW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, SetKeyboardState, VK_CONTROL, VK_F5,
};

const FAVORITES_FILE: &str = "tray-favorites-v1.json";
const FIXTURE: [&str; 5] = ["Alpha", "Repeated", "Middle", "Repeated", "Terminal"];

struct Restore {
    profiles: Vec<PathBuf>,
    bookmarks: Option<Bookmarks>,
    tray: Vec<String>,
    high_contrast: bool,
}

impl Drop for Restore {
    fn drop(&mut self) {
        let tray = std::mem::take(&mut self.tray);
        let high_contrast = self.high_contrast;
        if let Some(bookmarks) = self.bookmarks.take() {
            let current = app(|state| {
                state.tray.finish(Ok(tray));
                state.high_contrast = high_contrast;
                std::mem::replace(&mut state.bookmarks, bookmarks)
            });
            drop(current);
        }
        for profile in self.profiles.drain(..) {
            let _ = fs::remove_dir_all(profile);
        }
    }
}

fn check(ok: bool, message: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("托盘常用项验收：{message}"))
    }
}

fn unique_profile() -> Result<PathBuf, String> {
    let root = std::env::temp_dir();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "无法生成临时配置标识".to_string())?
        .as_nanos();
    for attempt in 0..32_u32 {
        let path = root.join(format!(
            "HarborDesk-tray-favorites-{}-{stamp}-{attempt}",
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("创建隔离常用项配置目录失败".into()),
        }
    }
    Err("无法分配唯一的常用项配置目录".into())
}

unsafe fn control_text(h: HWND, id: i32) -> String {
    let mut buffer = [0_u16; 1024];
    let length = GetWindowTextW(GetDlgItem(h, id), buffer.as_mut_ptr(), buffer.len() as i32);
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

unsafe fn list_count(h: HWND) -> isize {
    SendMessageW(GetDlgItem(h, LIST), LB_GETCOUNT, 0, 0)
}

unsafe fn list_text(h: HWND, index: isize) -> String {
    let mut buffer = [0_u16; 1024];
    let length = SendMessageW(
        GetDlgItem(h, LIST),
        LB_GETTEXT,
        index as usize,
        buffer.as_mut_ptr() as isize,
    );
    String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap_or(0).min(buffer.len())])
}

unsafe fn pump_until(h: HWND, label: &str, mut ready: impl FnMut() -> bool) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        let mut message: MSG = zeroed();
        while PeekMessageW(&mut message, h, 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        render(h);
        if ready() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(5));
    }
    Err(format!("托盘常用项验收：异步操作超时（{label}）"))
}

unsafe fn wait_bookmarks(h: HWND, label: &str) -> Result<(), String> {
    pump_until(h, label, || {
        app(|state| !state.bookmarks.busy()) == Some(true)
    })
}

unsafe fn enter_tray(h: HWND, expected: usize, label: &str) -> Result<(), String> {
    action(h, 14);
    // The preceding QA may leave a filter in the hidden edit control. Each
    // entry starts from the full native list so occurrence assertions do not
    // depend on the last screen the other tray tests happened to show.
    text(h, FILTER, "");
    render(h);
    wait_bookmarks(h, label)?;
    render(h);
    check(tray_page::active(), "进入系统托盘视图失败")?;
    check(
        list_count(h) == expected as isize,
        "列表未显示预期 fixture 项数",
    )
}

unsafe fn capture_state(h: HWND, dpi: u32, out: Option<&Path>, state: &str) -> Result<(), String> {
    if let Some(directory) = out {
        capture::save(
            h,
            &directory.join(format!("tray-favorites-{state}-{dpi}.bmp")),
        )?;
    }
    Ok(())
}

unsafe fn reload_with_f5(h: HWND, label: &str) -> Result<(), String> {
    check(tray_page::key(h, VK_F5 as u32), "F5 没有触发常用项重读")?;
    wait_bookmarks(h, label)?;
    Ok(())
}

unsafe fn set_view(h: HWND, enabled: bool) {
    if app(|state| state.bookmarks.view) != Some(enabled) {
        SendMessageW(GetDlgItem(h, VIEW), BM_CLICK, 0, 0);
        render(h);
    }
}

/// Exercise native favorites controls and the real per-profile file backend.
/// `h` is the QA window already returned to Home; async file results are pumped
/// through its normal window procedure, including `BOOKMARK_READY` messages.
pub(super) unsafe fn exercise(h: HWND, d: u32, out: Option<&Path>) -> Result<(), String> {
    let profile = unique_profile()?;
    let secondary_profile = match unique_profile() {
        Ok(path) => path,
        Err(error) => {
            let _ = fs::remove_dir_all(&profile);
            return Err(error);
        }
    };
    let (old_bookmarks, old_tray, old_high_contrast) = app(|state| {
        let old_tray = state.tray.items().to_vec();
        let old_high_contrast = state.high_contrast;
        let old = std::mem::replace(&mut state.bookmarks, Bookmarks::directory(profile.clone()));
        state
            .tray
            .finish(Ok(FIXTURE.iter().map(|name| (*name).to_owned()).collect()));
        (old, old_tray, old_high_contrast)
    })
    .ok_or_else(|| "控制中心 QA 状态未初始化".to_string())?;
    let restore = Restore {
        profiles: vec![profile.clone(), secondary_profile.clone()],
        bookmarks: Some(old_bookmarks),
        tray: old_tray,
        high_contrast: old_high_contrast,
    };

    let result = (|| {
        enter_tray(h, FIXTURE.len(), "首次读取")?;
        check(
            !profile.join(FAVORITES_FILE).exists(),
            "只读加载空 profile 时意外创建了配置文件",
        )?;

        // The second exact-name occurrence is persisted using its unfiltered ordinal.
        SendMessageW(GetDlgItem(h, LIST), LB_SETCURSEL, 3, 0);
        render(h);
        SendMessageW(GetDlgItem(h, FAVORITE), BM_CLICK, 0, 0);
        wait_bookmarks(h, "保存第二个同名项")?;
        let saved_file = profile.join(FAVORITES_FILE);
        let saved_bytes = fs::read(&saved_file).map_err(|_| "常用项文件未落盘".to_string())?;
        let saved_text = String::from_utf8_lossy(&saved_bytes);
        check(
            saved_text.contains("\"name\": \"Repeated\"") && saved_text.contains("\"ordinal\": 2"),
            "常用项没有保存同名项的第 2 次出现",
        )?;
        let persisted = Store::open_in(&profile)
            .and_then(|store| store.read())
            .map_err(|_| "从实际 profile 文件重读常用项失败".to_string())?;
        check(
            persisted
                .iter()
                .any(|key| key.name() == "Repeated" && key.ordinal() == 2),
            "实际 profile 文件中没有 Repeated 的第 2 次 occurrence",
        )?;
        set_view(h, true);
        let visible_title = control_text(h, TITLE);
        let visible_view_button = control_text(h, VIEW);
        let visible_count = list_count(h);
        let selected = SendMessageW(GetDlgItem(h, LIST), LB_GETCURSEL, 0, 0);
        let visible_row = if visible_count > 0 {
            list_text(h, selected)
        } else {
            String::new()
        };
        check(
            visible_title == "系统托盘 · 常用"
                && visible_view_button == "查看全部"
                && visible_count == 1
                && selected == 0
                && visible_row.contains("Repeated")
                && visible_row.contains("· 同名第 2 项")
                && visible_row.contains("· 常用"),
            &format!(
                "常用视图 occurrence 不匹配：title={visible_title:?}, button={visible_view_button:?}, count={visible_count}, selected={selected}, row={visible_row:?}"
            ),
        )?;
        capture_state(h, d, out, "saved")?;

        // Filtering and provider reordering retain the exact second occurrence.
        set_view(h, false);
        text(h, FILTER, "Repeated");
        render(h);
        check(
            list_count(h) == 2 && SendMessageW(GetDlgItem(h, LIST), LB_GETCURSEL, 0, 0) == 1,
            "筛选后没有保留同名第 2 项选中状态",
        )?;
        let reordered = ["Terminal", "Repeated", "Alpha", "Repeated", "Middle"];
        app(|state| {
            state.tray.finish(Ok(reordered
                .iter()
                .map(|name| (*name).to_owned())
                .collect()))
        });
        render(h);
        check(
            list_count(h) == 2 && SendMessageW(GetDlgItem(h, LIST), LB_GETCURSEL, 0, 0) == 1,
            "重新排序后筛选项选中身份改变",
        )?;
        text(h, FILTER, "");
        render(h);
        check(
            SendMessageW(GetDlgItem(h, LIST), LB_GETCURSEL, 0, 0) == 3,
            "清除筛选后没有恢复同名第 2 项的位置",
        )?;

        set_view(h, true);
        app(|state| {
            state.tray.finish(Ok(vec![
                "Terminal".into(),
                "Repeated".into(),
                "Alpha".into(),
            ]))
        });
        render(h);
        check(
            list_count(h) == 1
                && list_text(h, 0).contains("不在当前列表")
                && control_text(h, tray_page::DETAIL).contains("不在当前列表"),
            "失联常用项没有显示可识别的缺失标记",
        )?;
        capture_state(h, d, out, "missing")?;

        // Ctrl+D uses the app's real key handler and removes the missing key.
        SetFocus(GetDlgItem(h, LIST));
        SendMessageW(GetDlgItem(h, LIST), LB_SETCURSEL, 0, 0);
        let mut keyboard_state = [0_u8; 256];
        check(
            GetKeyboardState(keyboard_state.as_mut_ptr()) != 0,
            "读取 QA 键盘状态失败",
        )?;
        let old_control = keyboard_state[VK_CONTROL as usize];
        keyboard_state[VK_CONTROL as usize] |= 0x80;
        let set = SetKeyboardState(keyboard_state.as_ptr() as *mut u8) != 0;
        let handled = set && tray_page::key(h, b'D' as u32);
        keyboard_state[VK_CONTROL as usize] = old_control;
        let restored = SetKeyboardState(keyboard_state.as_ptr() as *mut u8) != 0;
        check(restored && handled, "Ctrl+D 没有切换当前常用项")?;
        wait_bookmarks(h, "Ctrl+D 移除失联项")?;
        let after_ctrl_d =
            fs::read(&saved_file).map_err(|_| "读取 Ctrl+D 更新后的配置失败".to_string())?;
        check(
            app(|state| state.bookmarks.saved.is_empty()) == Some(true)
                && !String::from_utf8_lossy(&after_ctrl_d).contains("Repeated"),
            "Ctrl+D 未移除失联常用项",
        )?;

        // Space on the native owner-draw button adds a current item; BM_CLICK then
        // removes it and a second click restores a valid saved row for reopen tests.
        set_view(h, false);
        SendMessageW(GetDlgItem(h, LIST), LB_SETCURSEL, 0, 0);
        SetFocus(GetDlgItem(h, FAVORITE));
        SendMessageW(GetDlgItem(h, FAVORITE), WM_KEYDOWN, 0x20, 0);
        SendMessageW(GetDlgItem(h, FAVORITE), WM_KEYUP, 0x20, 0);
        wait_bookmarks(h, "空格新增常用项")?;
        check(
            app(|state| state.bookmarks.saved.len()) == Some(1),
            "空格没有激活原生常用按钮",
        )?;
        SendMessageW(GetDlgItem(h, FAVORITE), BM_CLICK, 0, 0);
        wait_bookmarks(h, "按钮移除常用项")?;
        check(
            app(|state| state.bookmarks.saved.is_empty()) == Some(true),
            "原生按钮没有移除常用项",
        )?;
        SendMessageW(GetDlgItem(h, FAVORITE), BM_CLICK, 0, 0);
        wait_bookmarks(h, "按钮重新添加常用项")?;
        let valid_bytes = fs::read(&saved_file).map_err(|_| "常用项重建失败".to_string())?;

        // Leaving and re-entering reloads disk; replacing the profile proves isolation.
        action(h, 11);
        app(|state| {
            state
                .tray
                .finish(Ok(FIXTURE.iter().map(|name| (*name).to_owned()).collect()))
        });
        let previous = app(|state| {
            std::mem::replace(
                &mut state.bookmarks,
                Bookmarks::directory(secondary_profile.clone()),
            )
        })
        .ok_or_else(|| "控制中心 QA 状态丢失".to_string())?;
        drop(previous);
        enter_tray(h, FIXTURE.len(), "独立 profile 读取")?;
        check(
            app(|state| state.bookmarks.saved.is_empty()) == Some(true)
                && !secondary_profile.join(FAVORITES_FILE).exists(),
            "新 profile 读到了其他 profile 数据或创建了空文件",
        )?;
        action(h, 11);
        let previous = app(|state| {
            std::mem::replace(&mut state.bookmarks, Bookmarks::directory(profile.clone()))
        })
        .ok_or_else(|| "控制中心 QA 状态丢失".to_string())?;
        drop(previous);
        enter_tray(h, FIXTURE.len(), "重新打开原 profile")?;
        check(
            app(|state| state.bookmarks.saved.len()) == Some(1),
            "返回原 profile 后没有恢复已保存项",
        )?;

        // Corrupt and forward-version data are read-only failures; F5 recovers after repair.
        for (bytes, label, expected) in [
            (b"{broken".as_slice(), "损坏配置", "损坏"),
            (
                br#"{"version":99,"favorites":[]}"#.as_slice(),
                "未来版本配置",
                "版本 99",
            ),
        ] {
            fs::write(&saved_file, bytes).map_err(|_| "写入 QA 损坏样本失败".to_string())?;
            reload_with_f5(h, label)?;
            check(
                fs::read(&saved_file).ok().as_deref() == Some(bytes),
                "F5 改写了坏/未来配置",
            )?;
            check(
                app(|state| state.bookmarks.saved.len()) == Some(1)
                    && control_text(h, STATUS_ID).contains(expected),
                "坏配置读取丢失上次成功列表或错误状态",
            )?;
            fs::write(&saved_file, &valid_bytes)
                .map_err(|_| "恢复 QA 常用项配置失败".to_string())?;
            reload_with_f5(h, "修复后重读")?;
            check(
                app(|state| state.bookmarks.saved.len()) == Some(1)
                    && app(|state| state.bookmarks.notice.is_none()) == Some(true),
                "修复后的配置没有通过 F5 恢复读取",
            )?;
        }

        // A complete v1 config at the 24-item limit remains byte-identical after
        // the 25th item is attempted through the actual UI and async backend.
        let entries = (0..24)
            .map(|index| format!(r#"{{"name":"Limit{index:02}","ordinal":1}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let limit_bytes = format!(r#"{{"version":1,"favorites":[{entries}]}}"#).into_bytes();
        fs::write(&saved_file, &limit_bytes).map_err(|_| "写入 24 项边界样本失败".to_string())?;
        reload_with_f5(h, "读取 24 项")?;
        check(
            app(|state| state.bookmarks.saved.len()) == Some(24),
            "24 项配置没有全部载入",
        )?;
        app(|state| {
            state.tray.finish(Ok((0..25)
                .map(|index| format!("Limit{index:02}"))
                .collect()))
        });
        render(h);
        set_view(h, false);
        SendMessageW(GetDlgItem(h, LIST), LB_SETCURSEL, 24, 0);
        render(h);
        SendMessageW(GetDlgItem(h, FAVORITE), BM_CLICK, 0, 0);
        wait_bookmarks(h, "拒绝第 25 项")?;
        check(
            app(|state| state.bookmarks.saved.len()) == Some(24)
                && control_text(h, STATUS_ID).contains("24")
                && fs::read(&saved_file).ok().as_deref() == Some(limit_bytes.as_slice()),
            "第 25 项突破了数量上限或改写了配置文件",
        )?;

        // Capture the system-color/high-contrast rendering without changing OS settings.
        let prior_contrast = app(|state| std::mem::replace(&mut state.high_contrast, true))
            .ok_or_else(|| "控制中心 QA 状态丢失".to_string())?;
        render(h);
        capture_state(h, d, out, "contrast")?;
        app(|state| state.high_contrast = prior_contrast);

        action(h, 11);
        render(h);
        Ok(())
    })();

    if result.is_err() {
        action(h, 11);
    }
    // The original QA fixture and its tray snapshot are restored even on failure.
    drop(restore);
    result
}

// Keep the ID local to this test module rather than depending on the QA file's
// private alias list.
const STATUS_ID: i32 = 32;
