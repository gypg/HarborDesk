use super::*;
use crate::schedule::{Draft, EditSession, Repeat, Timing};
use harbor_todo_core::TaskFields;
use windows_sys::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED, EM_SETLIMITTEXT};
pub(super) const TITLE: u32 = 0x5100;
pub(super) const DATE: u32 = 0x5101;
pub(super) const START: u32 = 0x5102;
pub(super) const END: u32 = 0x5103;
pub(super) const TIMED: u32 = 0x5104;
pub(super) const REPEAT: u32 = 0x5105;
pub(super) const NOTES: u32 = 0x5106;
pub(super) const SAVE: u32 = 0x5107;
pub(super) const CANCEL: u32 = 0x5108;
pub(super) const RELOAD: u32 = 0x5109;
const STATUS: u32 = 0x510a;
pub(super) const REMINDER: u32 = 0x510b;
const CLASS: &str = "HarborDesk.Calendar.ScheduleEditor48";
struct Editor {
    hwnd: HWND,
    parent: HWND,
    session: EditSession,
    font: HFONT,
    reminder_baseline: Option<i64>,
}
impl Drop for Editor {
    fn drop(&mut self) {
        if self.font != 0 {
            unsafe {
                DeleteObject(self.font);
            }
        }
    }
}
thread_local! {static EDITOR:RefCell<Option<Editor>>=const{RefCell::new(None)};}
pub(super) fn handle() -> HWND {
    EDITOR.with(|e| e.borrow().as_ref().map_or(0, |e| e.hwnd))
}
fn text(hwnd: HWND, id: u32) -> String {
    let ctl = unsafe { GetDlgItem(hwnd, id as i32) };
    let n = unsafe { GetWindowTextLengthW(ctl) }.clamp(0, 20000);
    let mut b = vec![0u16; n as usize + 1];
    let n = unsafe { GetWindowTextW(ctl, b.as_mut_ptr(), b.len() as i32) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
pub(super) fn set(hwnd: HWND, id: u32, value: &str) {
    set_control_text(unsafe { GetDlgItem(hwnd, id as i32) }, value);
}
fn fields(hwnd: HWND, reminder_baseline: Option<i64>) -> Result<Draft, String> {
    let timed = unsafe { SendMessageW(GetDlgItem(hwnd, TIMED as i32), BM_GETCHECK, 0, 0) }
        == BST_CHECKED as isize;
    let timing = if timed {
        Some(Timing::between(
            LocalTime::parse(&text(hwnd, START))?,
            LocalTime::parse(&text(hwnd, END))?,
        )?)
    } else {
        None
    };
    let due = if let Some(t) = &timing {
        t.due_date
    } else {
        text(hwnd, DATE)
            .parse()
            .map_err(|_| "任务日期格式为 YYYY-MM-DD")?
    };
    if schedule::date(due).is_none() {
        return Err("任务日期超出日历范围".into());
    }
    let selection = unsafe { SendMessageW(GetDlgItem(hwnd, REPEAT as i32), CB_GETCURSEL, 0, 0) };
    let repeat = match selection {
        0 => Repeat::None,
        1 => Repeat::Daily,
        2 => Repeat::Weekdays,
        3 => Repeat::Weekly,
        4 => Repeat::Monthly,
        _ => Repeat::Preserve,
    };
    let fields = TaskFields::new(
        text(hwnd, TITLE),
        text(hwnd, NOTES),
        Some(due),
        reminder_value(hwnd, reminder_baseline)?,
    )
    .map_err(|e| e.to_string())?;
    Ok(Draft {
        fields,
        timing,
        repeat,
    })
}
fn reminder_value(hwnd: HWND, original: Option<i64>) -> Result<Option<i64>, String> {
    let input = text(hwnd, REMINDER);
    let baseline = original.map(|v| format!("@{v}")).unwrap_or_default();
    // An untouched absolute value preserves the exact timestamp; an edited
    // number is the same minutes-from-now entry used by the Todo editor.
    if input == baseline {
        return Ok(original);
    }
    if input.trim().is_empty() {
        return Ok(None);
    }
    let minutes = input
        .trim()
        .parse::<i64>()
        .map_err(|_| "提醒填写非负分钟数，留空取消；原 @时间戳保持不变")?;
    if !(0..=5256000).contains(&minutes) {
        return Err("提醒分钟数范围为 0–5256000".into());
    }
    harbor_task_series::reminders::utc_now_ms()
        .checked_add(minutes * 60000)
        .map(Some)
        .ok_or("提醒时间溢出".into())
}
fn save(hwnd: HWND) {
    // Native text reads and all setters can dispatch messages. Remove the
    // session from TLS first; no RefCell guard spans a Win32 call or store IO.
    let Some(mut ed) = EDITOR.with(|e| e.borrow_mut().take()) else {
        return;
    };
    let result = fields(hwnd, ed.reminder_baseline).and_then(|draft| ed.session.save(&draft));
    let parent = ed.parent;
    EDITOR.with(|e| *e.borrow_mut() = Some(ed));
    match result {
        Ok(_) => {
            unsafe {
                DestroyWindow(hwnd);
            }
            force_refresh(parent);
            update_controls(parent);
        }
        Err(e) => {
            set(hwnd, STATUS, &e);
            force_refresh(parent);
            update_controls(parent);
        }
    }
}
fn reload(hwnd: HWND) {
    let result = EDITOR.with(|e| {
        e.borrow_mut()
            .as_mut()
            .map(|e| e.session.reload_preserving_draft())
    });
    set(
        hwnd,
        STATUS,
        match result {
            Some(Ok(())) => "已重载磁盘版本；输入草稿保持，请核对后保存",
            Some(Err(ref e)) => e,
            _ => "编辑器已经关闭",
        },
    );
}
fn layout(hwnd: HWND) {
    let mut r: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut r) };
    let scale = (r.right as f32 / 680.).min(r.bottom as f32 / 566.).max(0.2);
    for (cid, rect) in [
        (TITLE, Rect(16, 28, 648, 28)),
        (DATE, Rect(16, 84, 248, 28)),
        (TIMED, Rect(288, 84, 360, 28)),
        (START, Rect(16, 140, 312, 28)),
        (END, Rect(352, 140, 312, 28)),
        (REPEAT, Rect(16, 196, 312, 180)),
        (REMINDER, Rect(16, 250, 648, 28)),
        (NOTES, Rect(16, 306, 648, 94)),
        (SAVE, Rect(16, 416, 140, 32)),
        (CANCEL, Rect(168, 416, 140, 32)),
        (RELOAD, Rect(320, 416, 344, 32)),
        (STATUS, Rect(16, 460, 648, 88)),
    ] {
        place(hwnd, cid, rect, scale);
    }
    for (i, rect) in [
        Rect(16, 6, 648, 20),
        Rect(16, 62, 248, 20),
        Rect(16, 118, 312, 20),
        Rect(352, 118, 312, 20),
        Rect(16, 174, 648, 20),
        Rect(16, 284, 648, 20),
        Rect(16, 228, 648, 20),
    ]
    .into_iter()
    .enumerate()
    {
        place(hwnd, 0x5120 + i as u32, rect, scale);
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            layout(hwnd);
            0
        }
        WM_COMMAND => {
            if w >> 16 == 0 {
                match (w & 0xffff) as u32 {
                    SAVE => save(hwnd),
                    CANCEL => unsafe {
                        DestroyWindow(hwnd);
                    },
                    RELOAD => reload(hwnd),
                    _ => {}
                }
            }
            0
        }
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_NCDESTROY => {
            let retired = EDITOR.with(|e| e.borrow_mut().take());
            drop(retired);
            unsafe { DefWindowProcW(hwnd, msg, w, l) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}
pub(crate) fn close(parent: HWND) {
    let hwnd = EDITOR.with(|e| {
        e.borrow()
            .as_ref()
            .filter(|e| e.parent == parent)
            .map_or(0, |e| e.hwnd)
    });
    if hwnd != 0 {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}
pub(crate) fn route(message: &MSG) -> bool {
    let hwnd = handle();
    hwnd != 0 && unsafe { IsDialogMessageW(hwnd, message) } != 0
}
pub(super) fn open(parent: HWND, row: Option<Row>) -> Result<(), String> {
    let existing = handle();
    if existing != 0 {
        unsafe {
            SetForegroundWindow(existing);
        }
        return Ok(());
    }
    let (dir, selected) = with_widget(|w| {
        w.schedule48
            .as_ref()
            .map(|h| (h.dir.clone(), w.state.selected()))
    })
    .flatten()
    .ok_or("共享日程目录暂不可用")?;
    let session = EditSession::open(&dir, row.as_ref().map(|r| r.source.id.as_str()))?;
    let title = session
        .task
        .as_ref()
        .map_or(String::new(), |t| t.fields.title.clone());
    let notes = session
        .task
        .as_ref()
        .map_or(String::new(), |t| t.fields.notes.clone());
    let due = session
        .task
        .as_ref()
        .and_then(|t| t.fields.due_date)
        .and_then(schedule::date)
        .unwrap_or(selected);
    let span = session
        .task
        .as_ref()
        .and_then(|t| session.times.times().tasks.get(&t.id)?.occurrence(t, due));
    let start = span.map_or(
        LocalTime {
            date: due,
            minute: 9 * 60,
        },
        |s| s.start,
    );
    let end = span
        .map(|s| s.end)
        .or_else(|| start.add(60))
        .unwrap_or(start);
    let repeat = Repeat::of(session.rule.as_ref());
    // The baseline belongs to the draft, including across Reload. Reload only
    // changes the CAS version; it must not reinterpret an unchanged timestamp.
    let reminder_baseline = session.task.as_ref().and_then(|t| t.fields.reminder_at_ms);
    unsafe {
        let cls = wide(CLASS);
        let mut wc: WNDCLASSW = zeroed();
        wc.lpszClassName = cls.as_ptr();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = GetModuleHandleW(null());
        wc.hCursor = LoadCursorW(0, IDC_ARROW);
        wc.hbrBackground = GetSysColorBrush(COLOR_WINDOW);
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err("注册日程编辑器失败".into());
        }
        let mut owner: RECT = zeroed();
        GetWindowRect(parent, &mut owner);
        let dpi = GetDpiForWindow(parent).max(96) as f32 / 96.;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: px(680, dpi),
            bottom: px(566, dpi),
        };
        AdjustWindowRectEx(
            &mut r,
            WS_OVERLAPPEDWINDOW,
            0,
            WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT,
        );
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT,
            cls.as_ptr(),
            wide(if row.as_ref().is_some_and(|r| r.recurring) {
                "编辑重复源日程（完成按钮仅作用于选定一次）"
            } else if row.is_some() {
                "编辑日程"
            } else {
                "新建日程"
            })
            .as_ptr(),
            WS_OVERLAPPEDWINDOW,
            owner.left + 20,
            owner.top + 20,
            r.right - r.left,
            r.bottom - r.top,
            parent,
            0,
            wc.hInstance,
            null(),
        );
        if hwnd == 0 {
            return Err("创建日程编辑器失败".into());
        }
        EDITOR.with(|e| {
            *e.borrow_mut() = Some(Editor {
                hwnd,
                parent,
                session,
                font: 0,
                reminder_baseline,
            })
        });
        let result = (|| {
            for (i, label) in [
                "标题",
                "全天任务日期 YYYY-MM-DD",
                "开始 YYYY-MM-DD HH:MM",
                "结束 YYYY-MM-DD HH:MM",
                "重复规则（与共享重复待办联动）",
                "备注（保留原共享待办内容）",
                "提醒：填写距离现在的分钟数；留空取消；原 @时间戳保留精确时间",
            ]
            .into_iter()
            .enumerate()
            {
                add_static(hwnd, label, 0x5120 + i as u32)?;
            }
            for cid in [TITLE, DATE, START, END, REMINDER] {
                create_control(
                    hwnd,
                    "EDIT",
                    "",
                    cid,
                    WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                )?;
            }
            create_control(
                hwnd,
                "BUTTON",
                "设置起止时间（取消为全天）",
                TIMED,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            )?;
            create_control(
                hwnd,
                "COMBOBOX",
                "",
                REPEAT,
                WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
            )?;
            create_control(
                hwnd,
                "EDIT",
                "",
                NOTES,
                WS_TABSTOP
                    | WS_BORDER
                    | WS_VSCROLL
                    | ES_MULTILINE as u32
                    | ES_AUTOVSCROLL as u32
                    | ES_WANTRETURN as u32,
            )?;
            add_button(hwnd, "保存日程", SAVE)?;
            add_button(hwnd, "取消", CANCEL)?;
            add_button(hwnd, "重载版本（保留输入草稿）", RELOAD)?;
            add_static(hwnd, "", STATUS)?;
            for label in [
                "不重复",
                "每天",
                "工作日",
                "每周",
                "每月",
                "保留已有间隔规则",
            ] {
                SendMessageW(
                    GetDlgItem(hwnd, REPEAT as i32),
                    CB_ADDSTRING,
                    0,
                    wide(label).as_ptr() as LPARAM,
                );
            }
            let index = match repeat {
                Repeat::None => 0,
                Repeat::Daily => 1,
                Repeat::Weekdays => 2,
                Repeat::Weekly => 3,
                Repeat::Monthly => 4,
                Repeat::Preserve => 5,
            };
            SendMessageW(GetDlgItem(hwnd, REPEAT as i32), CB_SETCURSEL, index, 0);
            SendMessageW(
                GetDlgItem(hwnd, TIMED as i32),
                BM_SETCHECK,
                if row.is_none() || span.is_some() {
                    BST_CHECKED
                } else {
                    BST_UNCHECKED
                } as usize,
                0,
            );
            set(hwnd, TITLE, &title);
            set(hwnd, NOTES, &notes);
            set(hwnd, DATE, &schedule::civil(due).to_string());
            set(hwnd, START, &start.text());
            set(hwnd, END, &end.text());
            let baseline = reminder_baseline
                .map(|v| format!("@{v}"))
                .unwrap_or_default();
            set(hwnd, REMINDER, &baseline);
            SendMessageW(GetDlgItem(hwnd, TITLE as i32), EM_SETLIMITTEXT, 256, 0);
            SendMessageW(GetDlgItem(hwnd, NOTES as i32), EM_SETLIMITTEXT, 16384, 0);
            let font = CreateFontW(
                -px(14, dpi),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                DEFAULT_QUALITY as u32,
                DEFAULT_PITCH as u32,
                wide("Segoe UI").as_ptr(),
            );
            EDITOR.with(|e| {
                if let Some(e) = e.borrow_mut().as_mut() {
                    e.font = font;
                }
            });
            for cid in [
                TITLE, DATE, START, END, TIMED, REPEAT, NOTES, SAVE, CANCEL, RELOAD, STATUS,
                REMINDER, 0x5120, 0x5121, 0x5122, 0x5123, 0x5124, 0x5125, 0x5126,
            ] {
                SendMessageW(GetDlgItem(hwnd, cid as i32), WM_SETFONT, font as usize, 1);
            }
            layout(hwnd);
            Ok(())
        })();
        if let Err(e) = result {
            DestroyWindow(hwnd);
            return Err(e);
        }
        if IsWindowVisible(parent) != 0 {
            ShowWindow(hwnd, SW_SHOW);
            SetFocus(GetDlgItem(hwnd, TITLE as i32));
        }
    }
    Ok(())
}
