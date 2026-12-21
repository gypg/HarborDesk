//! Native Win32 editor.  The sidecar and source store remain the authority:
//! this module keeps a last-good view while a concurrent or damaged file is
//! reported in the window instead of being rendered as an empty list.

mod instance_key;

use crate::{
    control_ids as ids,
    model::{self, FrequencyChoice},
};
use harbor_task_series::{
    Error as SeriesError, ExceptionState, Frequency, ProjectionState, SeriesRule, SeriesStore,
};
use harbor_todo_core::{CivilDate, Query, Store as TodoStore, Task, TaskFields};
use harbor_widget_layout::{
    instance::{acquire, Instance},
    native::{self, ControlFonts, FontRole},
    Kind, PositionStore, Prefs, Store as LayoutStore,
};
use instance_key::{date_instance_directory, stable_date_key, today};
use std::{
    cell::RefCell,
    mem::zeroed,
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::{SS_LEFT, SS_NOPREFIX},
    },
    UI::{
        HiDpi::{
            GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{
            EnableWindow, GetKeyState, SetFocus, VK_RETURN, VK_SHIFT, VK_TAB,
        },
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.TaskSeries.v1";
const TITLE: &str = "HarborDesk · 重复待办";
const BASE: [i32; 2] = [900, 700];
const WM_SETTEXT: u32 = 0x000c;
const WM_EXITSIZEMOVE: u32 = 0x0232;
const CBN_SELCHANGE: u32 = 1;
const LBN_SELCHANGE: u32 = 1;
const BN_CLICKED: u32 = 0;
const EN_CHANGE: u32 = 0x0300;
const WM_KEYDOWN: u32 = 0x0100;
const WM_SYSKEYDOWN: u32 = 0x0104;
const CB_RESETCONTENT: u32 = 0x014b;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_SETCURSEL: u32 = 0x014e;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_ADDSTRING: u32 = 0x0180;
const LB_GETCURSEL: u32 = 0x0188;
const LB_GETTOPINDEX: u32 = 0x018e;
const LB_SETCURSEL: u32 = 0x0186;
const LB_SETTOPINDEX: u32 = 0x0197;

#[derive(Clone, Debug)]
struct RuleMeta {
    revision: u64,
    frequency: FrequencyChoice,
    interval: u16,
    end: Option<String>,
}

impl RuleMeta {
    fn from_rule(rule: &SeriesRule) -> Self {
        let (frequency, interval) = match &rule.frequency {
            Frequency::Daily { interval_days } => (FrequencyChoice::Daily, *interval_days),
            Frequency::Weekdays => (FrequencyChoice::Weekdays, 1),
            Frequency::Weekly { interval_weeks } => (FrequencyChoice::Weekly, *interval_weeks),
            Frequency::Monthly => (FrequencyChoice::Monthly, 1),
        };
        Self {
            revision: rule.revision,
            frequency,
            interval,
            end: rule.end.map(|date| date.to_string()),
        }
    }
}

#[derive(Clone, Debug)]
struct SourceRow {
    task: Task,
    rule: Option<RuleMeta>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProjectionRow {
    source_id: String,
    title: String,
    date: CivilDate,
    state: ProjectionState,
}

struct Widget {
    style_identity: Option<harbor_widget_style::runtime::Identity>,
    date: CivilDate,
    date_text: String,
    date_status: String,
    todo: Option<TodoStore>,
    series: Option<SeriesStore>,
    sources: Vec<SourceRow>,
    projection: Vec<ProjectionRow>,
    selected_projection: Option<(String, CivilDate)>,
    selected: Option<usize>,
    draft_dirty: bool,
    programmatic_changes: bool,
    layout: Option<LayoutStore>,
    position: Option<PositionStore>,
    prefs: Prefs,
    fonts: Option<ControlFonts>,
    font_scale: Option<f32>,
    last_origin: Option<(i32, i32)>,
    position_writes_enabled: bool,
    layout_error: Option<String>,
    notice: String,
    post_quit: bool,
}

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WIDGET.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn id(value: u32) -> i32 {
    value as i32
}

fn send_text(hwnd: HWND, value: &str) {
    let value = wide(value);
    unsafe { SendMessageW(hwnd, WM_SETTEXT, 0, value.as_ptr() as LPARAM) };
}

fn text(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut value = vec![0u16; length + 2];
    let copied = unsafe { GetWindowTextW(hwnd, value.as_mut_ptr(), value.len() as i32) };
    String::from_utf16_lossy(&value[..copied.max(0) as usize])
}

fn set_caption(hwnd: HWND, control_id: u32, value: &str) {
    send_text(unsafe { GetDlgItem(hwnd, id(control_id)) }, value);
}

fn create_control(
    parent: HWND,
    class_name: &str,
    caption: &str,
    control_id: u32,
    style: u32,
    ex_style: u32,
) -> Result<HWND, String> {
    let class_name = wide(class_name);
    let caption = wide(caption);
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            caption.as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            parent,
            control_id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd == 0 {
        Err(format!("创建重复待办控件 {control_id} 失败"))
    } else {
        Ok(hwnd)
    }
}

fn add_static(parent: HWND, caption: &str, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "STATIC",
        caption,
        control_id,
        (SS_LEFT | SS_NOPREFIX) as u32,
        0,
    )
}

fn add_button(parent: HWND, caption: &str, control_id: u32, default: bool) -> Result<HWND, String> {
    create_control(
        parent,
        "BUTTON",
        caption,
        control_id,
        (if default {
            BS_DEFPUSHBUTTON
        } else {
            BS_PUSHBUTTON
        }) as u32
            | WS_TABSTOP
            | BS_NOTIFY as u32,
        0,
    )
}

fn add_edit(parent: HWND, control_id: u32, numeric: bool) -> Result<HWND, String> {
    let mut style = ES_AUTOHSCROLL as u32 | WS_TABSTOP | WS_BORDER;
    if numeric {
        style |= ES_NUMBER as u32;
    }
    create_control(parent, "EDIT", "", control_id, style, WS_EX_CLIENTEDGE)
}

fn add_combo(parent: HWND, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "COMBOBOX",
        "",
        control_id,
        CBS_DROPDOWNLIST as u32 | WS_TABSTOP | WS_VSCROLL,
        WS_EX_CLIENTEDGE,
    )
}

fn add_list(parent: HWND, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "LISTBOX",
        "",
        control_id,
        WS_TABSTOP | WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32,
        WS_EX_CLIENTEDGE,
    )
}

fn place(hwnd: HWND, control_id: u32, x: i32, y: i32, width: i32, height: i32, scale: f32) {
    let child = unsafe { GetDlgItem(hwnd, id(control_id)) };
    if child == 0 {
        return;
    }
    unsafe {
        SetWindowPos(
            child,
            0,
            (x as f32 * scale).round() as i32,
            (y as f32 * scale).round() as i32,
            ((width as f32 * scale).round() as i32).max(1),
            ((height as f32 * scale).round() as i32).max(1),
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn apply_fonts(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    let changed = with_widget(|widget| {
        widget
            .font_scale
            .is_none_or(|old| (old - scale).abs() >= f32::EPSILON)
    })
    .unwrap_or(true);
    if !changed {
        return;
    }
    let fonts = ControlFonts::new(scale);
    for control_id in ids::ALL {
        let child = unsafe { GetDlgItem(hwnd, id(control_id)) };
        if child == 0 {
            continue;
        }
        let role = match control_id {
            ids::ID_TITLE | ids::ID_PROJECTION_LABEL => FontRole::Heading,
            ids::ID_NOTICE | ids::ID_HINT | ids::ID_STATUS => FontRole::Caption,
            _ => FontRole::Body,
        };
        fonts.apply(child, role);
    }
    let old = with_widget(|widget| {
        widget.font_scale = Some(scale);
        widget.fonts.replace(fonts)
    })
    .flatten();
    drop(old);
}

fn layout_controls(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    place(hwnd, ids::ID_TITLE, 20, 15, 860, 36, scale);
    place(hwnd, ids::ID_DATE_LABEL, 20, 60, 80, 30, scale);
    place(hwnd, ids::ID_DATE_EDIT, 105, 57, 160, 34, scale);
    place(hwnd, ids::ID_QUERY, 275, 57, 86, 34, scale);
    place(hwnd, ids::ID_SOURCE_LABEL, 20, 105, 90, 30, scale);
    place(hwnd, ids::ID_SOURCE, 115, 102, 420, 180, scale);
    place(hwnd, ids::ID_FREQUENCY_LABEL, 20, 150, 90, 30, scale);
    place(hwnd, ids::ID_FREQUENCY, 115, 147, 180, 180, scale);
    place(hwnd, ids::ID_INTERVAL_LABEL, 315, 150, 70, 30, scale);
    place(hwnd, ids::ID_INTERVAL, 390, 147, 70, 34, scale);
    place(hwnd, ids::ID_END_LABEL, 480, 150, 80, 30, scale);
    place(hwnd, ids::ID_END_EDIT, 565, 147, 160, 34, scale);
    place(hwnd, ids::ID_SAVE, 740, 147, 70, 34, scale);
    place(hwnd, ids::ID_CANCEL, 815, 147, 70, 34, scale);
    place(hwnd, ids::ID_STATUS, 20, 195, 865, 36, scale);
    place(hwnd, ids::ID_PROJECTION_LABEL, 20, 245, 865, 34, scale);
    place(hwnd, ids::ID_PROJECTION, 20, 282, 865, 250, scale);
    place(hwnd, ids::ID_DONE, 20, 545, 120, 36, scale);
    place(hwnd, ids::ID_SKIP, 150, 545, 120, 36, scale);
    place(hwnd, ids::ID_CLEAR_EXCEPTION, 280, 545, 150, 36, scale);
    place(hwnd, ids::ID_REMOVE_RULE, 445, 545, 150, 36, scale);
    place(hwnd, ids::ID_NOTICE, 20, 596, 865, 40, scale);
    place(hwnd, ids::ID_HINT, 20, 644, 865, 28, scale);
}

fn combo_add(hwnd: HWND, control_id: u32, value: &str) {
    let value = wide(value);
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, id(control_id)),
            CB_ADDSTRING,
            0,
            value.as_ptr() as LPARAM,
        );
    }
}

fn combo_set(hwnd: HWND, control_id: u32, index: usize) {
    unsafe {
        SendMessageW(GetDlgItem(hwnd, id(control_id)), CB_SETCURSEL, index, 0);
    }
}

fn combo_selected(hwnd: HWND, control_id: u32) -> Option<usize> {
    let selected = unsafe { SendMessageW(GetDlgItem(hwnd, id(control_id)), CB_GETCURSEL, 0, 0) };
    (selected >= 0).then_some(selected as usize)
}

fn list_add(hwnd: HWND, value: &str) {
    let value = wide(value);
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, id(ids::ID_PROJECTION)),
            LB_ADDSTRING,
            0,
            value.as_ptr() as LPARAM,
        );
    }
}

fn list_selected(hwnd: HWND) -> Option<usize> {
    let selected =
        unsafe { SendMessageW(GetDlgItem(hwnd, id(ids::ID_PROJECTION)), LB_GETCURSEL, 0, 0) };
    (selected >= 0).then_some(selected as usize)
}

fn command_from_control(
    hwnd: HWND,
    control_id: u32,
    notification: u32,
    expected_notification: u32,
    source: LPARAM,
) -> bool {
    let expected = unsafe { GetDlgItem(hwnd, id(control_id)) };
    expected != 0
        && notification == expected_notification
        && source != 0
        && source as HWND == expected
}

fn list_top_index(hwnd: HWND) -> usize {
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, id(ids::ID_PROJECTION)),
            LB_GETTOPINDEX,
            0,
            0,
        )
    }
    .max(0) as usize
}

fn selected_source() -> Option<(usize, SourceRow)> {
    with_widget(|widget| {
        widget
            .selected
            .and_then(|index| widget.sources.get(index).cloned().map(|row| (index, row)))
    })
    .flatten()
}

fn selected_projection_source(hwnd: HWND) -> Option<(usize, SourceRow, CivilDate)> {
    with_widget(|widget| {
        let projection = widget.projection.get(list_selected(hwnd)?)?;
        let source_index = widget
            .sources
            .iter()
            .position(|source| source.task.id == projection.source_id)?;
        Some((
            source_index,
            widget.sources.get(source_index)?.clone(),
            projection.date,
        ))
    })
    .flatten()
}

fn source_display(row: &SourceRow) -> String {
    let due = row
        .task
        .fields
        .due_date
        .map_or_else(|| "无截止日期".to_owned(), |date| date.to_string());
    let rule = if row.rule.is_some() {
        " · 已启用"
    } else {
        " · 未设置"
    };
    format!("{}　({due}){rule}", row.task.fields.title)
}

fn projection_display(row: &ProjectionRow) -> String {
    let state = match row.state {
        ProjectionState::Pending => "待完成",
        ProjectionState::Done => "已完成",
    };
    let short_id = row.source_id.get(..8).unwrap_or(&row.source_id);
    format!("{}　[{short_id}]　{}　{state}", row.title, row.date)
}

fn projection_selection(
    rows: &[ProjectionRow],
    selected_key: Option<&(String, CivilDate)>,
) -> Option<usize> {
    let (source_id, date) = selected_key?;
    rows.iter()
        .position(|row| row.source_id == *source_id && row.date == *date)
}

fn set_notice(value: impl Into<String>) {
    with_widget(|widget| widget.notice = value.into());
}

fn set_enabled(hwnd: HWND, control_id: u32, enabled: bool) {
    unsafe { EnableWindow(GetDlgItem(hwnd, id(control_id)), enabled as i32) };
}

fn sync_buttons(hwnd: HWND) {
    let (has_source, source_has_rule, projection_has_rule, has_projection, dirty, frequency) =
        with_widget(|widget| {
            let row = widget.selected.and_then(|index| widget.sources.get(index));
            let projected_source = list_selected(hwnd)
                .and_then(|index| widget.projection.get(index))
                .and_then(|projection| {
                    widget
                        .sources
                        .iter()
                        .find(|source| source.task.id == projection.source_id)
                });
            let frequency = if widget.draft_dirty {
                combo_selected(hwnd, ids::ID_FREQUENCY)
                    .and_then(|index| FrequencyChoice::ALL.get(index).copied())
                    .unwrap_or(FrequencyChoice::Daily)
            } else {
                row.and_then(|row| row.rule.as_ref().map(|rule| rule.frequency))
                    .unwrap_or(FrequencyChoice::Daily)
            };
            (
                row.is_some(),
                row.and_then(|row| row.rule.as_ref()).is_some(),
                projected_source.and_then(|row| row.rule.as_ref()).is_some(),
                projected_source.is_some(),
                widget.draft_dirty,
                frequency,
            )
        })
        .unwrap_or((false, false, false, false, false, FrequencyChoice::Daily));
    set_enabled(hwnd, ids::ID_INTERVAL, frequency.uses_interval());
    set_enabled(hwnd, ids::ID_SAVE, has_source);
    set_enabled(hwnd, ids::ID_CANCEL, true);
    set_enabled(hwnd, ids::ID_REMOVE_RULE, source_has_rule && !dirty);
    set_enabled(
        hwnd,
        ids::ID_DONE,
        has_projection && projection_has_rule && !dirty,
    );
    set_enabled(
        hwnd,
        ids::ID_SKIP,
        has_projection && projection_has_rule && !dirty,
    );
    set_enabled(
        hwnd,
        ids::ID_CLEAR_EXCEPTION,
        has_source && source_has_rule && !dirty || has_projection && projection_has_rule && !dirty,
    );
}

fn apply_saved_rule(hwnd: HWND) {
    if with_widget(|widget| widget.draft_dirty).unwrap_or(false) {
        sync_buttons(hwnd);
        return;
    }
    let row = selected_source().map(|(_, row)| row);
    let rule = row.as_ref().and_then(|row| row.rule.as_ref());
    let (frequency, interval, end) =
        rule.map_or((FrequencyChoice::Daily, 1, String::new()), |rule| {
            (
                rule.frequency,
                rule.interval,
                rule.end.clone().unwrap_or_default(),
            )
        });
    with_widget(|widget| widget.programmatic_changes = true);
    combo_set(hwnd, ids::ID_FREQUENCY, frequency.index());
    let interval_text = if frequency.uses_interval() {
        interval.to_string()
    } else {
        String::new()
    };
    send_text(
        unsafe { GetDlgItem(hwnd, id(ids::ID_INTERVAL)) },
        &interval_text,
    );
    send_text(unsafe { GetDlgItem(hwnd, id(ids::ID_END_EDIT)) }, &end);
    with_widget(|widget| widget.programmatic_changes = false);
    sync_buttons(hwnd);
}

fn render(hwnd: HWND) {
    let Some((date, date_status, source_count, projection_count, notice, layout_error, dirty)) =
        with_widget(|widget| {
            (
                widget.date,
                widget.date_status.clone(),
                widget.sources.len(),
                widget.projection.len(),
                widget.notice.clone(),
                widget.layout_error.clone(),
                widget.draft_dirty,
            )
        })
    else {
        return;
    };
    let status = if !date_status.is_empty() {
        date_status
    } else if source_count == 0 {
        if notice.is_empty() {
            "没有可配置的活动源任务。".to_owned()
        } else {
            "源任务读取没有结果；请查看下方状态。".to_owned()
        }
    } else {
        "选择活动源任务后编辑重复规则。".to_owned()
    };
    set_caption(hwnd, ids::ID_STATUS, &status);
    set_caption(
        hwnd,
        ids::ID_PROJECTION_LABEL,
        &format!(
            "{} 的只读投影（{} 条；锚点只显示一次）",
            date, projection_count
        ),
    );
    let visible_notice = if notice.is_empty() {
        layout_error.unwrap_or_default()
    } else {
        notice
    };
    set_caption(hwnd, ids::ID_NOTICE, &visible_notice);
    set_caption(
        hwnd,
        ids::ID_HINT,
        if dirty {
            "规则草稿未保存；保存会写旁路规则，取消草稿仅恢复已保存设置。"
        } else {
            "Enter 查询或执行按钮；重复规则只产生内存投影，不创建多份任务。"
        },
    );
    sync_buttons(hwnd);
}

fn populate_projection(hwnd: HWND) {
    let (rows, old_top, old_key) = with_widget(|widget| {
        let old_top = list_top_index(hwnd);
        let old_key = widget.selected_projection.clone().or_else(|| {
            list_selected(hwnd)
                .and_then(|index| widget.projection.get(index))
                .map(|row| (row.source_id.clone(), row.date))
        });
        (widget.projection.clone(), old_top, old_key)
    })
    .unwrap_or_default();
    let list = unsafe { GetDlgItem(hwnd, id(ids::ID_PROJECTION)) };
    unsafe { SendMessageW(list, LB_RESETCONTENT, 0, 0) };
    for row in &rows {
        list_add(hwnd, &projection_display(row));
    }
    let selected = projection_selection(&rows, old_key.as_ref());
    if let Some(selected) = selected {
        unsafe { SendMessageW(list, LB_SETCURSEL, selected, 0) };
        let selected_key = rows
            .get(selected)
            .map(|row| (row.source_id.clone(), row.date));
        with_widget(|widget| widget.selected_projection = selected_key);
    } else {
        unsafe { SendMessageW(list, LB_SETCURSEL, usize::MAX, 0) };
        with_widget(|widget| widget.selected_projection = None);
    }
    if !rows.is_empty() {
        unsafe { SendMessageW(list, LB_SETTOPINDEX, old_top.min(rows.len() - 1), 0) };
    }
}

fn select_projection(hwnd: HWND) {
    with_widget(|widget| {
        widget.selected_projection = list_selected(hwnd)
            .and_then(|index| widget.projection.get(index))
            .map(|row| (row.source_id.clone(), row.date));
    });
    render(hwnd);
}

fn projection_rows(
    snapshot: &harbor_task_series::SeriesSnapshot,
    tasks: &[Task],
    date: CivilDate,
) -> Result<Vec<ProjectionRow>, String> {
    snapshot
        .project_date(tasks, date)
        .map(|rows| {
            rows.into_iter()
                .map(|row| ProjectionRow {
                    source_id: row.source.id,
                    title: row.source.fields.title,
                    date: row.date,
                    state: row.state,
                })
                .collect()
        })
        .map_err(series_error)
}

fn series_error(error: SeriesError) -> String {
    match error {
        SeriesError::RevisionConflict { expected, actual } => format!(
            "重复规则已被其他窗口修改（本窗口版本 {expected}，磁盘当前版本 {actual}）。草稿已保留；点击“取消草稿/重读”重新加载最新规则后再编辑。"
        ),
        SeriesError::SourceInactive => "源任务已完成或删除；重复规则保持不变。".into(),
        SeriesError::SourceMissing | SeriesError::NotFound => {
            "源任务或重复规则已被其他窗口移除；点击“取消草稿/重读”加载最新状态。".into()
        }
        SeriesError::UnsupportedVersion => {
            "重复规则文件版本较新，当前窗口保持只读；原文件已保留。".into()
        }
        SeriesError::CorruptStore => {
            "重复规则文件损坏或包含未知字段，当前窗口保持只读；原文件已保留。".into()
        }
        SeriesError::LockTimeout => "重复规则文件正由其他窗口使用，请稍后重试。".into(),
        SeriesError::Io => "重复规则文件读写失败；已保留上次成功状态。".into(),
        SeriesError::InvalidInput => "重复规则输入无效；没有写入数据。".into(),
        SeriesError::InvalidRule => "重复规则与当前源任务或日期范围不匹配。".into(),
        SeriesError::InvalidDate => "重复规则包含无效日期。".into(),
        SeriesError::ReversedRange => "投影查询的结束日期早于开始日期。".into(),
        SeriesError::RangeTooLarge => "投影查询范围超过支持的日期跨度。".into(),
        SeriesError::LimitExceeded => "重复规则数据超过支持的数量或容量上限。".into(),
        SeriesError::Todo(_) => "源任务数据读取失败；检查任务文件后可重新读取。".into(),
    }
}

fn refresh_projection(hwnd: HWND) {
    let Some((series, tasks, date)) = with_widget(|widget| {
        (
            widget.series.clone(),
            widget
                .sources
                .iter()
                .map(|row| row.task.clone())
                .collect::<Vec<_>>(),
            widget.date,
        )
    }) else {
        return;
    };
    let Some(series) = series else {
        render(hwnd);
        return;
    };
    match series.read() {
        Ok(snapshot) => match projection_rows(&snapshot, &tasks, date) {
            Ok(projection) => {
                with_widget(|widget| widget.projection = projection);
                populate_projection(hwnd);
            }
            Err(error) => set_notice(format!("投影读取失败，保留上次成功结果：{error}")),
        },
        Err(error) => set_notice(format!(
            "重复规则读取失败，保留上次成功投影：{}",
            series_error(error)
        )),
    }
    render(hwnd);
}

fn populate_sources(hwnd: HWND) {
    unsafe {
        SendMessageW(GetDlgItem(hwnd, id(ids::ID_SOURCE)), CB_RESETCONTENT, 0, 0);
    }
    let (sources, selected) =
        with_widget(|widget| (widget.sources.clone(), widget.selected)).unwrap_or_default();
    for row in &sources {
        combo_add(hwnd, ids::ID_SOURCE, &source_display(row));
    }
    if let Some(index) = selected.filter(|&index| index < sources.len()) {
        combo_set(hwnd, ids::ID_SOURCE, index);
    }
}

fn refresh_sources(
    hwnd: HWND,
    requested_date: CivilDate,
    requested_text: String,
    requested_status: String,
) -> bool {
    let Some((todo, series, selected_id, dirty)) = with_widget(|widget| {
        (
            widget.todo.clone(),
            widget.series.clone(),
            widget
                .selected
                .and_then(|index| widget.sources.get(index))
                .map(|row| row.task.id.clone()),
            widget.draft_dirty,
        )
    }) else {
        return false;
    };
    if dirty {
        set_notice("源任务刷新暂缓：未保存草稿已保留；保存或取消后再刷新。");
        render(hwnd);
        return false;
    }
    let (Some(todo), Some(series)) = (todo, series) else {
        set_notice("任务或重复规则存储不可用；保留上次成功列表。");
        render(hwnd);
        return false;
    };
    let all_tasks = match todo.list(Query::All) {
        Ok(tasks) => tasks,
        Err(error) => {
            set_notice(format!("源任务读取失败，保留上次成功列表：{error}"));
            render(hwnd);
            return false;
        }
    };
    let sources = all_tasks
        .iter()
        .filter(|task| !task.completed && !task.deleted && task.fields.due_date.is_some())
        .cloned()
        .collect::<Vec<_>>();
    let snapshot = match series.read() {
        Ok(snapshot) => snapshot,
        Err(error) => {
            set_notice(format!(
                "重复规则读取失败，保留上次成功列表：{}",
                series_error(error)
            ));
            render(hwnd);
            return false;
        }
    };
    let rows = sources
        .into_iter()
        .map(|task| {
            let rule = snapshot
                .rules
                .iter()
                .find(|rule| rule.source_id == task.id)
                .map(RuleMeta::from_rule);
            SourceRow { task, rule }
        })
        .collect::<Vec<_>>();
    let projection = match projection_rows(&snapshot, &all_tasks, requested_date) {
        Ok(projection) => projection,
        Err(error) => {
            set_notice(format!("投影读取失败，保留上次成功结果：{error}"));
            render(hwnd);
            return false;
        }
    };
    let selected = selected_id
        .as_deref()
        .and_then(|id| rows.iter().position(|row| row.task.id == id))
        .or_else(|| (!rows.is_empty()).then_some(0));
    with_widget(|widget| {
        widget.sources = rows;
        widget.projection = projection;
        widget.selected = selected;
        widget.date = requested_date;
        widget.date_text = requested_text;
        widget.date_status = requested_status;
        widget.notice.clear();
    });
    populate_sources(hwnd);
    populate_projection(hwnd);
    apply_saved_rule(hwnd);
    render(hwnd);
    true
}

fn mark_draft(hwnd: HWND) {
    let is_applying = with_widget(|widget| widget.programmatic_changes).unwrap_or(false);
    if !is_applying {
        with_widget(|widget| widget.draft_dirty = true);
        sync_buttons(hwnd);
        set_caption(
            hwnd,
            ids::ID_HINT,
            "规则草稿未保存；保存写入旁路规则，取消草稿恢复已保存设置。",
        );
    }
}

fn to_frequency(choice: FrequencyChoice, interval: u16) -> Frequency {
    match choice {
        FrequencyChoice::Daily => Frequency::Daily {
            interval_days: interval,
        },
        FrequencyChoice::Weekdays => Frequency::Weekdays,
        FrequencyChoice::Weekly => Frequency::Weekly {
            interval_weeks: interval,
        },
        FrequencyChoice::Monthly => Frequency::Monthly,
    }
}

fn read_rule_form(
    hwnd: HWND,
    source: &SourceRow,
) -> Result<(Frequency, Option<CivilDate>), String> {
    let choice = combo_selected(hwnd, ids::ID_FREQUENCY)
        .and_then(|index| FrequencyChoice::ALL.get(index).copied())
        .ok_or_else(|| "请选择重复频率。".to_owned())?;
    let interval = if choice.uses_interval() {
        model::parse_interval(&text(unsafe { GetDlgItem(hwnd, id(ids::ID_INTERVAL)) }))
            .map_err(|error| error.to_string())?
    } else {
        1
    };
    let start = source
        .task
        .fields
        .due_date
        .ok_or_else(|| "源任务没有截止日期。".to_owned())?;
    let end = model::parse_end(
        &text(unsafe { GetDlgItem(hwnd, id(ids::ID_END_EDIT)) }),
        start,
    )
    .map_err(|error| error.to_string())?;
    Ok((to_frequency(choice, interval), end))
}

fn latest_source(todo: &TodoStore, source: &SourceRow) -> Result<Task, String> {
    let latest = todo
        .get(&source.task.id)
        .map_err(|error| error.to_string())?;
    if latest.deleted || latest.completed {
        return Err("源任务已完成或删除；草稿保留，未写入重复规则。".into());
    }
    if latest.revision != source.task.revision
        || latest.fields.due_date != source.task.fields.due_date
    {
        return Err("源任务已被其他窗口修改；草稿保留，请取消草稿后刷新。".into());
    }
    if latest.fields.due_date.is_none() {
        return Err("源任务已没有截止日期；重复规则未修改。".into());
    }
    Ok(latest)
}

fn save_rule(hwnd: HWND) {
    let Some((index, source)) = selected_source() else {
        set_notice("请选择一个活动源任务。");
        render(hwnd);
        return;
    };
    let (frequency, end) = match read_rule_form(hwnd, &source) {
        Ok(value) => value,
        Err(error) => {
            set_notice(error);
            render(hwnd);
            return;
        }
    };
    let Some((todo, series)) = with_widget(|widget| (widget.todo.clone(), widget.series.clone()))
    else {
        return;
    };
    let (Some(todo), Some(series)) = (todo, series) else {
        set_notice("任务或重复规则存储不可写；草稿已保留。");
        render(hwnd);
        return;
    };
    let source = match latest_source(&todo, &source) {
        Ok(source) => source,
        Err(error) => {
            set_notice(error);
            render(hwnd);
            return;
        }
    };
    let expected = with_widget(|widget| {
        widget
            .sources
            .get(index)
            .and_then(|row| row.rule.as_ref().map(|rule| rule.revision))
    })
    .flatten();
    match series.set_rule(&source, frequency, end, expected) {
        Ok(rule) => {
            with_widget(|widget| {
                if let Some(row) = widget.sources.get_mut(index) {
                    row.task = source;
                    row.rule = Some(RuleMeta::from_rule(&rule));
                }
                widget.draft_dirty = false;
                widget.notice = "重复规则已保存；v1 源任务保留原记录。".into();
            });
            populate_sources(hwnd);
            apply_saved_rule(hwnd);
            refresh_projection(hwnd);
        }
        Err(error) => {
            set_notice(format!("重复规则保存失败，{}", series_error(error)));
            render(hwnd);
        }
    }
}

fn cancel_draft(hwnd: HWND) {
    with_widget(|widget| widget.draft_dirty = false);
    let current = with_widget(|widget| {
        (
            widget.date,
            widget.date_text.clone(),
            widget.date_status.clone(),
        )
    });
    if let Some((date, date_text, date_status)) = current {
        if refresh_sources(hwnd, date, date_text, date_status) {
            set_notice("已取消未保存草稿，并从磁盘重新读取最新源任务与重复规则。");
            render(hwnd);
        } else {
            apply_saved_rule(hwnd);
            render(hwnd);
        }
    }
}

fn remove_rule(hwnd: HWND) {
    if with_widget(|widget| widget.draft_dirty).unwrap_or(false) {
        set_notice("请先取消未保存草稿，再停用已保存规则。");
        render(hwnd);
        return;
    }
    let Some((index, source)) = selected_source() else {
        set_notice("请选择有已保存重复规则的源任务。");
        render(hwnd);
        return;
    };
    let Some(rule) = source.rule.as_ref() else {
        set_notice("当前源任务没有已保存重复规则。");
        render(hwnd);
        return;
    };
    let Some((todo, series)) = with_widget(|widget| (widget.todo.clone(), widget.series.clone()))
    else {
        return;
    };
    let (Some(todo), Some(series)) = (todo, series) else {
        set_notice("任务或重复规则存储不可用；已保存规则保持不变。");
        render(hwnd);
        return;
    };
    if let Err(error) = latest_source(&todo, &source) {
        set_notice(error);
        render(hwnd);
        return;
    }
    match series.remove_rule(&source.task, rule.revision) {
        Ok(()) => {
            with_widget(|widget| {
                if let Some(row) = widget.sources.get_mut(index) {
                    row.rule = None;
                }
                widget.notice = "已停用重复规则；v1 源任务保留不变。".into();
            });
            populate_sources(hwnd);
            apply_saved_rule(hwnd);
            refresh_projection(hwnd);
        }
        Err(error) => {
            set_notice(format!(
                "停用重复规则失败，已保存规则保持不变：{}",
                series_error(error)
            ));
            render(hwnd);
        }
    }
}

fn exception_action(hwnd: HWND, state: Option<ExceptionState>) {
    if with_widget(|widget| widget.draft_dirty).unwrap_or(false) {
        set_notice("先保存或取消规则草稿，再修改当天例外。");
        render(hwnd);
        return;
    }
    let (index, source, date) = match (state, selected_projection_source(hwnd)) {
        (_, Some(selected)) => selected,
        (Some(_), None) => {
            set_notice("请先选择要操作的日期投影。");
            render(hwnd);
            return;
        }
        (None, None) => {
            let Some((index, source)) = selected_source() else {
                set_notice("请选择有已保存重复规则的源任务。");
                render(hwnd);
                return;
            };
            let date = with_widget(|widget| widget.date).unwrap_or_else(|| {
                source
                    .task
                    .fields
                    .due_date
                    .expect("eligible source has a due date")
            });
            (index, source, date)
        }
    };
    let Some(rule) = source.rule.as_ref() else {
        set_notice("当前源任务没有已保存重复规则。");
        render(hwnd);
        return;
    };
    let Some((todo, series)) = with_widget(|widget| (widget.todo.clone(), widget.series.clone()))
    else {
        return;
    };
    let (Some(todo), Some(series)) = (todo, series) else {
        set_notice("任务或重复规则存储不可用；当天例外未修改。");
        render(hwnd);
        return;
    };
    if let Err(error) = latest_source(&todo, &source) {
        set_notice(error);
        render(hwnd);
        return;
    }
    let result = match state {
        Some(state) => series.set_exception(&source.task, date, state, rule.revision),
        None => series.clear_exception(&source.task, date, rule.revision),
    };
    match result {
        Ok(updated) => {
            with_widget(|widget| {
                if let Some(row) = widget.sources.get_mut(index) {
                    row.rule = Some(RuleMeta::from_rule(&updated));
                }
                widget.notice = match state {
                    Some(ExceptionState::Done) => "已将当天投影标记为完成。".into(),
                    Some(ExceptionState::Skip) => "已跳过当天投影。".into(),
                    None => "已撤销当天例外，恢复默认待完成。".into(),
                };
            });
            refresh_projection(hwnd);
        }
        Err(error) => {
            set_notice(format!(
                "当天例外操作失败，已保存规则保持不变：{}",
                series_error(error)
            ));
            render(hwnd);
        }
    }
}

fn select_source(hwnd: HWND, index: usize) {
    if with_widget(|widget| widget.draft_dirty).unwrap_or(false) {
        let old = with_widget(|widget| widget.selected).flatten();
        if let Some(old) = old {
            combo_set(hwnd, ids::ID_SOURCE, old);
        }
        set_notice("当前有未保存草稿；保存或取消后再切换源任务。");
        render(hwnd);
        return;
    }
    let valid = with_widget(|widget| {
        if index < widget.sources.len() {
            widget.selected = Some(index);
            true
        } else {
            false
        }
    })
    .unwrap_or(false);
    if valid {
        apply_saved_rule(hwnd);
        render(hwnd);
    }
}

fn query_date(hwnd: HWND) {
    let input = text(unsafe { GetDlgItem(hwnd, id(ids::ID_DATE_EDIT)) });
    let date = match model::parse_date(&input) {
        Ok(date) => date,
        Err(error) => {
            set_notice(error.to_string());
            render(hwnd);
            return;
        }
    };
    if with_widget(|widget| widget.draft_dirty).unwrap_or(false) {
        set_notice("当前有未保存规则草稿；先保存或取消草稿，再查询另一日期。");
        render(hwnd);
        return;
    }
    refresh_sources(hwnd, date, date.to_string(), String::new());
}

fn choose_layout(hwnd: HWND, command_id: u32) -> bool {
    if harbor_widget_style::native::runtime::is_attached(hwnd) {
        let old = with_widget(|w| w.prefs).unwrap_or_default();
        if let Some(next) = native::choice(old, command_id) {
            if let Err(error) = harbor_widget_style::native::runtime::set_layout(hwnd, next) {
                with_widget(|w| w.notice = error);
            }
            return true;
        }
    }
    if command_id != native::LOCK
        && !(native::SCALE_FIRST..native::SCALE_FIRST + 5).contains(&command_id)
    {
        return false;
    }
    let Some((old, next, writable)) = with_widget(|widget| {
        native::choice(widget.prefs, command_id)
            .map(|next| (widget.prefs, next, widget.layout.is_some()))
    })
    .flatten() else {
        return false;
    };
    if !writable {
        let error = with_widget(|widget| widget.layout_error.clone()).flatten();
        set_notice(error.unwrap_or_else(|| "重复待办缩放/锁定配置只读。".to_owned()));
        native::sync_menu(hwnd, old, false);
        render(hwnd);
        return true;
    }
    if old == next {
        native::sync_menu(hwnd, old, writable);
        return true;
    }
    let previous = window_origin(hwnd);
    let saved = with_widget(|widget| {
        let Some(layout) = &mut widget.layout else {
            widget.notice = widget
                .layout_error
                .clone()
                .unwrap_or_else(|| "重复待办缩放/锁定配置只读。".into());
            return false;
        };
        match layout.save(next) {
            Ok(()) => {
                widget.prefs = next;
                true
            }
            Err(error) => {
                widget.notice = format!("重复待办缩放/锁定未保存：{error}");
                false
            }
        }
    })
    .unwrap_or(false);
    if saved && old.scale != next.scale {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if let Err(error) = native::rescale(hwnd, BASE, next, None, dpi) {
            set_notice(format!("缩放已保存，窗口调整失败：{error}"));
        } else {
            apply_fonts(hwnd);
            layout_controls(hwnd);
            if let (Some(previous), Some(current)) = (previous, window_origin(hwnd)) {
                if previous != current && !next.locked {
                    save_position(hwnd, current);
                }
            }
        }
    }
    let current =
        with_widget(|widget| (widget.prefs, widget.layout.is_some())).unwrap_or((old, false));
    native::sync_menu(hwnd, current.0, current.1);
    render(hwnd);
    true
}

fn window_origin(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rect: RECT = unsafe { zeroed() };
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some((rect.left, rect.top))
}

fn save_position(hwnd: HWND, origin: (i32, i32)) {
    let error = with_widget(|widget| {
        if !widget.position_writes_enabled || widget.prefs.locked {
            return None;
        }
        widget
            .position
            .as_mut()
            .and_then(|position| position.save(origin).err())
    })
    .flatten();
    if let Some(error) = error {
        set_notice(format!("窗口位置未保存，保留当前显示：{error}"));
        render(hwnd);
    }
}

fn locked_move_response(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if with_widget(|widget| widget.prefs.locked).unwrap_or(false) {
        unsafe { native::locked_move(hwnd, message, wparam, lparam) }
    } else {
        None
    }
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    add_static(hwnd, "重复待办", ids::ID_TITLE)?;
    add_static(hwnd, "查询日期", ids::ID_DATE_LABEL)?;
    add_edit(hwnd, ids::ID_DATE_EDIT, false)?;
    let date_text = with_widget(|widget| widget.date_text.clone()).unwrap_or_default();
    send_text(
        unsafe { GetDlgItem(hwnd, id(ids::ID_DATE_EDIT)) },
        &date_text,
    );
    add_button(hwnd, "查询", ids::ID_QUERY, true)?;
    add_static(hwnd, "源任务", ids::ID_SOURCE_LABEL)?;
    add_combo(hwnd, ids::ID_SOURCE)?;
    add_static(hwnd, "重复频率", ids::ID_FREQUENCY_LABEL)?;
    add_combo(hwnd, ids::ID_FREQUENCY)?;
    add_static(hwnd, "间隔", ids::ID_INTERVAL_LABEL)?;
    add_edit(hwnd, ids::ID_INTERVAL, true)?;
    add_static(hwnd, "结束日期", ids::ID_END_LABEL)?;
    add_edit(hwnd, ids::ID_END_EDIT, false)?;
    add_static(hwnd, "", ids::ID_STATUS)?;
    add_button(hwnd, "保存规则", ids::ID_SAVE, true)?;
    add_button(hwnd, "取消草稿/重读", ids::ID_CANCEL, false)?;
    add_static(hwnd, "日期投影", ids::ID_PROJECTION_LABEL)?;
    add_list(hwnd, ids::ID_PROJECTION)?;
    add_button(hwnd, "完成一次", ids::ID_DONE, false)?;
    add_button(hwnd, "跳过此日", ids::ID_SKIP, false)?;
    add_button(hwnd, "撤销例外", ids::ID_CLEAR_EXCEPTION, false)?;
    add_button(hwnd, "停用重复", ids::ID_REMOVE_RULE, false)?;
    add_static(hwnd, "", ids::ID_NOTICE)?;
    add_static(hwnd, "", ids::ID_HINT)?;
    for choice in FrequencyChoice::ALL {
        combo_add(hwnd, ids::ID_FREQUENCY, choice.label());
    }
    combo_set(hwnd, ids::ID_FREQUENCY, 0);
    apply_fonts(hwnd);
    layout_controls(hwnd);
    render(hwnd);
    Ok(())
}

fn register_class() -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let name = wide(CLASS);
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: LoadIconW(0, IDI_APPLICATION),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszMenuName: null(),
            lpszClassName: name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "注册重复待办窗口类失败：{}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

fn open_widget(
    data_dir: &Path,
    date: CivilDate,
    date_text: String,
    date_status: String,
    instance_dir: &Path,
) -> Widget {
    let mut notice = String::new();
    let todo = TodoStore::open(data_dir).ok();
    if todo.is_none() {
        notice.push_str("源任务存储不可用，保留上次成功列表。");
    }
    let series = SeriesStore::open(data_dir).ok();
    if series.is_none() {
        if !notice.is_empty() {
            notice.push_str("　·　");
        }
        notice.push_str("重复规则存储不可用，保存与例外操作只读。");
    }
    let layout_dir = instance_dir.join("WidgetLayout");
    let (layout, prefs, layout_error) = match LayoutStore::open_in(&layout_dir, Kind::TaskSeries) {
        Ok(layout) => {
            let prefs = layout.prefs();
            (Some(layout), prefs, None)
        }
        Err(error) => {
            if !notice.is_empty() {
                notice.push_str("　·　");
            }
            let message = format!(
                "缩放/锁定配置读取失败（{}），使用临时默认值；错误原因：{error}",
                layout_dir.display()
            );
            notice.push_str(&message);
            (None, Prefs::default(), Some(message))
        }
    };
    let position = match PositionStore::open_in(instance_dir) {
        Ok(position) => Some(position),
        Err(error) => {
            if !notice.is_empty() {
                notice.push_str("　·　");
            }
            notice.push_str(&format!("窗口位置只读：{error}"));
            None
        }
    };
    Widget {
        style_identity: harbor_widget_style::runtime::Identity::new(
            instance_dir,
            harbor_widget_style::Kind::TaskSeries,
            "primary",
        )
        .ok(),
        date,
        date_text,
        date_status,
        todo,
        series,
        sources: Vec::new(),
        projection: Vec::new(),
        selected: None,
        selected_projection: None,
        draft_dirty: false,
        programmatic_changes: false,
        layout,
        position,
        prefs,
        fonts: None,
        font_scale: None,
        last_origin: None,
        position_writes_enabled: false,
        layout_error,
        notice,
        post_quit: true,
    }
}

fn for_self_check() -> Widget {
    let date = "2026-12-11".parse().unwrap();
    Widget {
        style_identity: None,
        date,
        date_text: date.to_string(),
        date_status: String::new(),
        todo: None,
        series: None,
        sources: Vec::new(),
        projection: Vec::new(),
        selected: None,
        selected_projection: None,
        draft_dirty: false,
        programmatic_changes: false,
        layout: None,
        position: None,
        prefs: Prefs::default(),
        fonts: None,
        font_scale: None,
        last_origin: None,
        position_writes_enabled: false,
        layout_error: None,
        notice: String::new(),
        post_quit: false,
    }
}

fn initial_rect(prefs: Prefs, position: Option<(i32, i32)>) -> Result<RECT, String> {
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex_style = WS_EX_CONTROLPARENT;
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let area = native::work_area(position)?;
    native::placement(BASE, prefs, dpi, style, ex_style, area, position, 20)
}

fn apply_unified_layout(hwnd: HWND, next: Prefs) -> Result<(), String> {
    let old = with_widget(|w| {
        let old = w.prefs;
        w.prefs = next;
        old
    })
    .ok_or("统一样式组件状态已退出")?;
    if old.scale != next.scale {
        native::rescale(
            hwnd,
            BASE,
            next,
            None,
            unsafe { GetDpiForWindow(hwnd) }.max(96),
        )?;
    }
    apply_fonts(hwnd);
    layout_controls(hwnd);
    native::sync_menu(hwnd, next, true);
    Ok(())
}

fn create_window(widget: Widget, visible: bool) -> Result<HWND, String> {
    register_class()?;
    let prefs = widget.prefs;
    let saved_position = widget.position.as_ref().and_then(PositionStore::get);
    WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
    let menu = match native::menu() {
        Ok(menu) => menu,
        Err(error) => {
            drop_state();
            return Err(error);
        }
    };
    let rect = match initial_rect(prefs, saved_position) {
        Ok(rect) => rect,
        Err(error) => {
            unsafe { DestroyMenu(menu) };
            drop_state();
            return Err(error);
        }
    };
    let class_name = wide(CLASS);
    let title = wide(TITLE);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            menu,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd == 0 {
        unsafe { DestroyMenu(menu) };
        drop_state();
        return Err(format!(
            "创建重复待办窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    if let Err(error) = create_controls(hwnd) {
        unsafe { DestroyWindow(hwnd) };
        drop_state();
        return Err(error);
    }
    let origin = window_origin(hwnd).unwrap_or((rect.left, rect.top));
    with_widget(|widget| widget.last_origin = Some(origin));
    let (menu_prefs, layout_writable) =
        with_widget(|widget| (widget.prefs, widget.layout.is_some())).unwrap_or((prefs, false));
    native::sync_menu(hwnd, menu_prefs, layout_writable);
    if let Some((date, text, status)) =
        with_widget(|w| (w.date, w.date_text.clone(), w.date_status.clone()))
    {
        refresh_sources(hwnd, date, text, status);
    }
    if let Some(identity) = with_widget(|w| w.style_identity.clone()).flatten() {
        let seed = harbor_widget_style::runtime::Seed {
            layout: prefs,
            ..Default::default()
        };
        if let Err(error) = harbor_widget_style::native::runtime::attach(
            hwnd,
            identity,
            seed,
            harbor_widget_style::native::runtime::Consumer {
                layout: apply_unified_layout,
                paint: harbor_widget_style::native::runtime::PaintMode::Background,
            },
        ) {
            unsafe {
                DestroyWindow(hwnd);
            }
            return Err(error);
        }
    }
    if visible {
        unsafe {
            ShowWindow(hwnd, SW_SHOWNORMAL);
            UpdateWindow(hwnd);
            SetForegroundWindow(hwnd);
            SetFocus(GetDlgItem(hwnd, id(ids::ID_DATE_EDIT)));
        }
        with_widget(|widget| widget.position_writes_enabled = true);
    }
    Ok(hwnd)
}

fn drop_state() {
    let widget = WIDGET.with(|slot| slot.borrow_mut().take());
    drop(widget);
}

fn explicit_return_target(target_id: i32) -> bool {
    matches!(
        target_id as u32,
        ids::ID_DATE_EDIT
            | ids::ID_QUERY
            | ids::ID_SAVE
            | ids::ID_CANCEL
            | ids::ID_DONE
            | ids::ID_SKIP
            | ids::ID_CLEAR_EXCEPTION
            | ids::ID_REMOVE_RULE
    )
}

fn handle_explicit_return(hwnd: HWND, message: &MSG) -> bool {
    if !matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN)
        || message.wParam as u32 != VK_RETURN as u32
    {
        return false;
    }
    let target_id = unsafe { GetDlgCtrlID(message.hwnd) };
    if !explicit_return_target(target_id) {
        return false;
    }
    if target_id as u32 == ids::ID_DATE_EDIT {
        query_date(hwnd);
        return true;
    }
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            (target_id as u32 | (BN_CLICKED << 16)) as WPARAM,
            message.hwnd as LPARAM,
        );
    }
    true
}

fn navigate_tab(hwnd: HWND, focused: HWND, backwards: bool) -> bool {
    if focused == 0 || unsafe { GetParent(focused) } != hwnd {
        return false;
    }
    let next = unsafe { GetNextDlgTabItem(hwnd, focused, i32::from(backwards)) };
    if next == 0 || next == focused {
        return false;
    }
    unsafe { SetFocus(next) };
    true
}

fn handle_explicit_tab(hwnd: HWND, message: &MSG) -> bool {
    if message.message != WM_KEYDOWN || message.wParam as u32 != VK_TAB as u32 {
        return false;
    }
    let backwards = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
    navigate_tab(hwnd, message.hwnd, backwards)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(result) =
        harbor_widget_style::native::runtime::dispatch(hwnd, message, wparam, lparam)
    {
        return result;
    }
    if let Some(result) = locked_move_response(hwnd, message, wparam, lparam) {
        return result;
    }
    match message {
        WM_COMMAND => {
            let command_id = (wparam & 0xffff) as u32;
            let notification = ((wparam >> 16) & 0xffff) as u32;
            match command_id {
                ids::ID_SOURCE
                    if command_from_control(
                        hwnd,
                        ids::ID_SOURCE,
                        notification,
                        CBN_SELCHANGE,
                        lparam,
                    ) =>
                {
                    let index = combo_selected(hwnd, ids::ID_SOURCE).unwrap_or(0);
                    select_source(hwnd, index);
                }
                ids::ID_PROJECTION
                    if command_from_control(
                        hwnd,
                        ids::ID_PROJECTION,
                        notification,
                        LBN_SELCHANGE,
                        lparam,
                    ) =>
                {
                    select_projection(hwnd);
                }
                ids::ID_FREQUENCY
                    if command_from_control(
                        hwnd,
                        ids::ID_FREQUENCY,
                        notification,
                        CBN_SELCHANGE,
                        lparam,
                    ) =>
                {
                    mark_draft(hwnd)
                }
                ids::ID_INTERVAL | ids::ID_END_EDIT
                    if command_from_control(hwnd, command_id, notification, EN_CHANGE, lparam) =>
                {
                    mark_draft(hwnd)
                }
                ids::ID_QUERY
                | ids::ID_SAVE
                | ids::ID_CANCEL
                | ids::ID_REMOVE_RULE
                | ids::ID_DONE
                | ids::ID_SKIP
                | ids::ID_CLEAR_EXCEPTION
                    if command_from_control(hwnd, command_id, notification, BN_CLICKED, lparam) =>
                {
                    match command_id {
                        ids::ID_QUERY => query_date(hwnd),
                        ids::ID_SAVE => save_rule(hwnd),
                        ids::ID_CANCEL => cancel_draft(hwnd),
                        ids::ID_REMOVE_RULE => remove_rule(hwnd),
                        ids::ID_DONE => exception_action(hwnd, Some(ExceptionState::Done)),
                        ids::ID_SKIP => exception_action(hwnd, Some(ExceptionState::Skip)),
                        ids::ID_CLEAR_EXCEPTION => exception_action(hwnd, None),
                        _ => unreachable!(),
                    }
                }
                _ if notification == 0 && lparam == 0 && choose_layout(hwnd, command_id) => {}
                _ => {}
            }
            0
        }
        WM_EXITSIZEMOVE => {
            let current = window_origin(hwnd);
            let previous = with_widget(|widget| {
                let previous = widget.last_origin;
                widget.last_origin = current;
                previous
            })
            .flatten();
            if previous != current {
                if let Some(current) = current {
                    save_position(hwnd, current);
                }
            }
            0
        }
        WM_DPICHANGED => {
            let prefs = with_widget(|widget| widget.prefs).unwrap_or_default();
            let dpi = ((wparam >> 16) & 0xffff) as u32;
            let _ = native::rescale(hwnd, BASE, prefs, None, dpi.max(96));
            apply_fonts(hwnd);
            layout_controls(hwnd);
            0
        }
        WM_SIZE => {
            apply_fonts(hwnd);
            layout_controls(hwnd);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if with_widget(|widget| widget.post_quit).unwrap_or(false) {
                PostQuitMessage(0);
            }
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

fn message_loop(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "重复待办窗口消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            if !handle_explicit_tab(hwnd, &message)
                && !handle_explicit_return(hwnd, &message)
                && IsDialogMessageW(hwnd, &message) == 0
            {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

fn parse_requested_date(input: Option<&str>) -> Result<(CivilDate, String, String), String> {
    let system_today = today()?;
    let Some(input) = input else {
        return Ok((system_today, system_today.to_string(), String::new()));
    };
    match model::parse_date(input) {
        Ok(date) => Ok((date, date.to_string(), String::new())),
        Err(error) => Ok((system_today, input.to_owned(), error.to_string())),
    }
}

fn run_with_date(input: Option<&str>) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("HarborDesk"))
        .ok_or_else(|| "找不到有效的 LOCALAPPDATA 配置目录".to_owned())?;
    let (date, date_text, date_status) = parse_requested_date(input)?;
    let key = stable_date_key(input.unwrap_or(&date_text));
    let instance_dir = date_instance_directory(&root, &key);
    let owner = match acquire(&instance_dir, "task-series.instance.lock", CLASS)? {
        Instance::Owner(file) => file,
        Instance::Existing => return Ok(()),
    };
    let todo_dir = root.join("Todo");
    let hwnd = create_window(
        open_widget(&todo_dir, date, date_text, date_status, &instance_dir),
        true,
    )?;
    let result = message_loop(hwnd);
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    drop_state();
    drop(owner);
    result
}

pub(super) fn run_today() -> Result<(), String> {
    run_with_date(None)
}

pub(super) fn run_date(date: &str) -> Result<(), String> {
    run_with_date(Some(date))
}

pub(super) fn self_check() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let isolated_root = std::env::temp_dir().join(format!(
        "harbor-series-widget-self-check-{}-{stamp}",
        std::process::id()
    ));
    let hwnd = create_window(for_self_check(), false)?;
    let result = (|| {
        let expected_date = with_widget(|widget| widget.date_text.clone()).unwrap_or_default();
        if text(unsafe { GetDlgItem(hwnd, id(ids::ID_DATE_EDIT)) }) != expected_date {
            return Err("重复待办自检未初始化查询日期输入框".into());
        }
        let skip_button = unsafe { GetDlgItem(hwnd, id(ids::ID_SKIP)) };
        let save_button = unsafe { GetDlgItem(hwnd, id(ids::ID_SAVE)) };
        if !command_from_control(
            hwnd,
            ids::ID_SKIP,
            BN_CLICKED,
            BN_CLICKED,
            skip_button as LPARAM,
        ) || command_from_control(
            hwnd,
            ids::ID_SKIP,
            EN_CHANGE,
            BN_CLICKED,
            skip_button as LPARAM,
        ) || command_from_control(
            hwnd,
            ids::ID_SKIP,
            BN_CLICKED,
            BN_CLICKED,
            save_button as LPARAM,
        ) {
            return Err("重复待办自检未能区分控件来源与按钮通知".into());
        }
        let date: CivilDate = "2026-12-11".parse().map_err(|_| "date parse")?;
        let original_key = ("source-a".to_owned(), date);
        let replacement = ProjectionRow {
            source_id: "source-b".into(),
            title: "另一个任务".into(),
            date,
            state: ProjectionState::Pending,
        };
        if projection_selection(&[replacement], Some(&original_key)).is_some() {
            return Err("投影选择在原项目移除后错误转移到了另一行".into());
        }
        for control_id in ids::ALL {
            if unsafe { GetDlgItem(hwnd, id(control_id)) } == 0 {
                return Err(format!("重复待办自检缺少控件 {control_id}"));
            }
        }
        let layout_dir = isolated_root.join("WidgetLayout");
        let layout = LayoutStore::open_in(&layout_dir, Kind::TaskSeries)?;
        with_widget(|widget| widget.layout = Some(layout));
        native::sync_menu(hwnd, Prefs::default(), true);
        let mut scale_sizes = Vec::new();
        for (index, expected_scale) in [75_u16, 100, 125, 150, 200].into_iter().enumerate() {
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (native::SCALE_FIRST + index as u32) as WPARAM,
                    0,
                );
            }
            let prefs = with_widget(|widget| widget.prefs)
                .ok_or_else(|| "读取自检布局偏好失败".to_owned())?;
            let menu = unsafe { GetSubMenu(GetMenu(hwnd), 0) };
            let menu_state =
                unsafe { GetMenuState(menu, native::SCALE_FIRST + index as u32, MF_BYCOMMAND) };
            let mut client: RECT = unsafe { zeroed() };
            if prefs.scale != expected_scale || menu_state & MF_CHECKED == 0 {
                return Err(format!("{expected_scale}% 菜单命令未更新偏好或勾选状态"));
            }
            if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
                return Err(format!("读取菜单缩放 {expected_scale}% 的窗口尺寸失败"));
            }
            scale_sizes.push((client.right, client.bottom));
        }
        if scale_sizes.first() == scale_sizes.last() {
            return Err("缩放菜单 75% 与 200% 未产生不同客户区尺寸".into());
        }
        if LayoutStore::open_in(&layout_dir, Kind::TaskSeries)?
            .prefs()
            .scale
            != 200
        {
            return Err("缩放菜单选择未持久化到隔离布局文件".into());
        }

        let todo_dir = isolated_root.join("Todo");
        let todo = TodoStore::open(&todo_dir).map_err(|error| error.to_string())?;
        let task = todo
            .create(
                TaskFields::new("隔离自检任务", "", Some(date), None).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        let series = SeriesStore::open(&todo_dir).map_err(series_error)?;
        let original_rule = series
            .set_rule(&task, Frequency::Daily { interval_days: 1 }, None, None)
            .map_err(series_error)?;
        with_widget(|widget| {
            widget.todo = Some(todo.clone());
            widget.series = Some(series.clone());
        });
        if !refresh_sources(hwnd, date, date.to_string(), String::new()) {
            return Err("隔离自检未能读取源任务与重复规则".into());
        }
        series
            .set_rule(
                &task,
                Frequency::Weekly { interval_weeks: 1 },
                None,
                Some(original_rule.revision),
            )
            .map_err(series_error)?;
        with_widget(|widget| widget.draft_dirty = true);
        save_rule(hwnd);
        if !text(unsafe { GetDlgItem(hwnd, id(ids::ID_NOTICE)) }).contains("磁盘当前版本 2")
            || text(unsafe { GetDlgItem(hwnd, id(ids::ID_NOTICE)) }).contains("task-series")
        {
            return Err("并发规则冲突没有显示中文版本提示".into());
        }
        let cancel = unsafe { GetDlgItem(hwnd, id(ids::ID_CANCEL)) };
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                ids::ID_CANCEL as WPARAM | ((BN_CLICKED as WPARAM) << 16),
                cancel as LPARAM,
            );
        }
        let reloaded = with_widget(|widget| {
            let source = widget
                .selected
                .and_then(|index| widget.sources.get(index))?;
            Some((source.rule.as_ref()?.frequency, widget.draft_dirty))
        })
        .flatten();
        if reloaded != Some((FrequencyChoice::Weekly, false))
            || combo_selected(hwnd, ids::ID_FREQUENCY) != Some(FrequencyChoice::Weekly.index())
        {
            return Err("取消草稿/重读没有加载磁盘上的最新规则".into());
        }
        for scale in [75_u16, 100, 125, 150, 200] {
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let prefs = Prefs {
                locked: false,
                scale,
            };
            let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 };
            let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
            let area = native::work_area(None)?;
            let rect = native::placement(BASE, prefs, dpi, style, ex_style, area, None, 0)?;
            unsafe {
                SetWindowPos(
                    hwnd,
                    0,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            apply_fonts(hwnd);
            layout_controls(hwnd);
            let mut client: RECT = unsafe { zeroed() };
            if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
                return Err(format!("读取 {scale}% 客户区失败"));
            }
            for control_id in ids::ALL {
                let child = unsafe { GetDlgItem(hwnd, id(control_id)) };
                let mut child_rect: RECT = unsafe { zeroed() };
                unsafe { GetWindowRect(child, &mut child_rect) };
                let mut points = [
                    POINT {
                        x: child_rect.left,
                        y: child_rect.top,
                    },
                    POINT {
                        x: child_rect.right,
                        y: child_rect.bottom,
                    },
                ];
                unsafe { MapWindowPoints(0, hwnd, points.as_mut_ptr(), 2) };
                if points[0].x < 0
                    || points[0].y < 0
                    || points[1].x > client.right
                    || points[1].y > client.bottom
                {
                    return Err(format!("{scale}% 控件 {control_id} 超出客户区"));
                }
            }
        }
        Ok(())
    })();
    unsafe { DestroyWindow(hwnd) };
    drop_state();
    let _ = std::fs::remove_dir_all(isolated_root);
    result
}

#[cfg(test)]
#[test]
fn d08_production_constructor_consumes_common_style_identity() {
    let dir = std::env::temp_dir().join(format!(
        "d08-TaskSeries-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let identity = harbor_widget_style::runtime::Identity::new(
        &dir,
        harbor_widget_style::Kind::TaskSeries,
        "primary",
    )
    .unwrap();
    let mut widget = for_self_check();
    widget.style_identity = Some(identity.clone());
    let hwnd = create_window(widget, false).unwrap();
    let result = harbor_widget_style::native::runtime::verify_consumer(hwnd);
    unsafe {
        DestroyWindow(hwnd);
    }
    drop_state();
    result.unwrap();
    assert!(harbor_widget_style::native::runtime::monitor(hwnd).is_err());
    let mut widget = for_self_check();
    widget.style_identity = Some(identity.clone());
    let second = create_window(widget, false).unwrap();
    let restored = harbor_widget_style::native::runtime::monitor(second).unwrap();
    assert_eq!((restored.applied.theme, restored.applied.locked), (2, true));
    unsafe {
        SendMessageW(second, WM_CLOSE, 0, 0);
    }
    drop_state();
    assert!(!harbor_widget_style::runtime::should_restore(&identity).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}
