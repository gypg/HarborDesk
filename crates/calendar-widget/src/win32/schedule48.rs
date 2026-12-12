use super::*;
use crate::schedule::{self, Agenda, LocalTime, Row, TimeStore, Times};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};
use windows_sys::Win32::UI::Controls::{SetScrollInfo, SetScrollPos};
mod axis;
mod check;
mod editor;
pub(super) use axis::create as create_axis;
pub(super) use check::process;
pub(super) use check::run as check;
pub(super) use editor::close as close_editor;
pub(super) use editor::route as route_editor;
thread_local! {static NOW:Cell<Option<LocalTime>>=const{Cell::new(None)};}
pub(super) fn now() -> LocalTime {
    if let Some(t) = NOW.with(Cell::get) {
        return t;
    }
    let mut s: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut s) };
    LocalTime {
        date: Date::new(s.wYear.into(), s.wMonth as u8, s.wDay as u8).unwrap_or(Date::MIN),
        minute: s.wHour * 60 + s.wMinute,
    }
}
pub(super) struct Host {
    pub dir: PathBuf,
    pub times: Times,
    pub agenda: Agenda,
    pub now: LocalTime,
    pub error: Option<String>,
    pub selected: Option<(String, Date)>,
    presented_rows: Vec<(String, Date)>,
    axis_context: Option<(Date, Date, BoardView, u16)>,
    fingerprint: Option<(u64, Option<SystemTime>)>,
    key: Option<(
        Date,
        CalendarPreferences,
        LocalTime,
        u64,
        Option<crate::task_link::TaskLinkError>,
    )>,
}
impl Host {
    pub fn open_default() -> Result<Self, String> {
        let root = std::env::var_os("LOCALAPPDATA").ok_or("找不到本地任务目录")?;
        Self::open(&PathBuf::from(root).join("HarborDesk/Todo"))
    }
    pub fn open(dir: &Path) -> Result<Self, String> {
        if !dir.is_absolute() {
            return Err("日程需要绝对数据目录".into());
        }
        let (times, error) = match TimeStore::open(dir) {
            Ok(s) => (s.times().clone(), None),
            Err(e) => (Times::empty(), Some(e)),
        };
        Ok(Self {
            dir: dir.into(),
            times,
            agenda: Agenda::default(),
            now: now(),
            error,
            selected: None,
            presented_rows: Vec::new(),
            axis_context: None,
            fingerprint: None,
            key: None,
        })
    }
}
pub(super) fn refresh(_hwnd: HWND) -> bool {
    let clock = now();
    with_widget(|w| {
        let Some(h) = w.schedule48.as_mut() else {
            return false;
        };
        let fingerprint = std::fs::metadata(h.dir.join(schedule::FILE_NAME))
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        let mut changed = false;
        if fingerprint != h.fingerprint || h.key.is_none() {
            match TimeStore::open(&h.dir) {
                Ok(s) => {
                    changed = h.times != *s.times() || h.error.is_some();
                    h.times = s.times().clone();
                    h.error = None;
                }
                Err(e) => {
                    changed = h.error.as_ref() != Some(&e);
                    h.error = Some(e);
                }
            }
            h.fingerprint = fingerprint;
        }
        let key = (
            w.state.selected(),
            w.state.preferences(),
            clock,
            w.task_link.as_ref().map_or(0, TaskLink::revision),
            w.task_view.error,
        );
        if !changed && h.key == Some(key) {
            return false;
        }
        h.now = clock;
        h.agenda = match w.task_link.as_ref().and_then(TaskLink::snapshot) {
            Some((t, s)) => schedule::project(&w.state, t, s, &h.times, clock),
            None => Agenda {
                error: Some("共享待办快照暂不可用".into()),
                ..Default::default()
            },
        };
        if let Some(error) = w.task_view.error_message().or_else(|| h.error.clone()) {
            h.agenda.error = Some(error);
        }
        h.key = Some(key);
        true
    })
    .unwrap_or(false)
}
pub(super) fn force_refresh(hwnd: HWND) {
    with_widget(|w| {
        if let Some(h) = w.schedule48.as_mut() {
            h.key = None;
        }
    });
    refresh_task_view();
    refresh(hwnd);
    update_rows(hwnd);
}
pub(super) fn layout(hwnd: HWND, scale: f32, layout: Layout) {
    let Some((active, view)) =
        with_widget(|w| (w.schedule48.is_some(), w.state.preferences().view))
    else {
        return;
    };
    for cid in [
        ids::SCHEDULE_NEW,
        ids::SCHEDULE_EDIT,
        ids::SCHEDULE_COMPLETE,
    ] {
        show_control(hwnd, cid, active);
    }
    let axis = active && matches!(view, BoardView::Day | BoardView::Week);
    show_control(hwnd, ids::SCHEDULE_AXIS, axis);
    show_control(hwnd, ids::BOARD_ROWS, !axis);
    place(
        hwnd,
        ids::SCHEDULE_AXIS,
        if axis {
            Rect(16, 180, 888, 340)
        } else {
            layout.board_rows
        },
        scale,
    );
    if axis {
        for cid in [ids::THEME_HEADING, ids::THEME_DAY, ids::THEME_DETAIL] {
            show_control(hwnd, cid, false);
        }
        for cid in ids::WEEKDAY_FIRST..ids::WEEKDAY_FIRST + 7 {
            show_control(hwnd, cid, false);
        }
        for cid in ids::DAY_FIRST..ids::DAY_FIRST + ids::DAY_COUNT as u32 {
            show_control(hwnd, cid, false);
        }
        place(hwnd, ids::BOARD_HEADING, Rect(16, 124, 888, 48), scale);
    } else {
        for cid in [ids::THEME_HEADING, ids::THEME_DETAIL] {
            show_control(hwnd, cid, true);
        }
    }
    // Position once per date/view/zoom context, preserving user scrolling on
    // timer refresh and task changes. All Win32 calls follow the TLS snapshot.
    let initial = with_widget(|w| {
        let h = w.schedule48.as_mut()?;
        let context = if axis {
            Some((
                *h.agenda.dates.first()?,
                *h.agenda.dates.last()?,
                view,
                w.prefs.scale,
            ))
        } else {
            None
        };
        let changed = h.axis_context != context;
        h.axis_context = context;
        (changed && axis).then(|| (h.agenda.clone(), h.now))
    })
    .flatten();
    if let Some((agenda, current)) = initial {
        axis::position_initial(
            unsafe { GetDlgItem(hwnd, id(ids::SCHEDULE_AXIS)) },
            &agenda,
            current,
        );
    }
    unsafe {
        InvalidateRect(GetDlgItem(hwnd, id(ids::SCHEDULE_AXIS)), null(), 1);
    }
}
pub(super) fn heading(hwnd: HWND) {
    let text = with_widget(|w| {
        let h = w.schedule48.as_ref()?;
        let scope = if w.state.preferences().view == BoardView::All {
            "All · 近期两周"
        } else {
            w.state.preferences().view.menu_label()
        };
        let next = h
            .agenda
            .next
            .as_ref()
            .map(|r| {
                let title = r.source.fields.title.replace(['\r', '\n', '\t'], " ");
                let short: String = title.chars().take(10).collect();
                let span = r.span.unwrap();
                format!(
                    "{}：{}{} · {:02}-{:02} {:02}:{:02}",
                    if span.start <= h.now {
                        "进行中"
                    } else {
                        "下一项"
                    },
                    short,
                    if title.chars().count() > 10 {
                        "…"
                    } else {
                        ""
                    },
                    span.start.date.month,
                    span.start.date.day,
                    span.start.minute / 60,
                    span.start.minute % 60,
                )
            })
            .unwrap_or_else(|| "下一项：近期没有安排".into());
        Some(format!(
            "{scope} · {} 项{}\r\n{}",
            h.agenda.total,
            if h.agenda.error.is_some() {
                " · 快照异常/沿用有效时间"
            } else {
                ""
            },
            next
        ))
    })
    .flatten();
    if let Some(text) = text {
        set_caption(hwnd, ids::BOARD_HEADING, &text);
    }
}
pub(super) fn update_rows(hwnd: HWND) -> bool {
    let Some(agenda) = with_widget(|w| w.schedule48.as_ref().map(|h| h.agenda.clone())).flatten()
    else {
        return false;
    };
    let list = unsafe { GetDlgItem(hwnd, id(ids::BOARD_ROWS)) };
    let selected = selected_row(hwnd).map(|r| (r.source.id, r.day));
    let top = unsafe { SendMessageW(list, LB_GETTOPINDEX, 0, 0) };
    let max_len = agenda
        .rows
        .iter()
        .map(|r| r.caption().chars().count())
        .max()
        .unwrap_or(30);
    with_widget(|w| {
        if let Some(h) = w.schedule48.as_mut() {
            h.presented_rows = agenda
                .rows
                .iter()
                .map(|r| (r.source.id.clone(), r.day))
                .collect();
        }
    });
    unsafe {
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
    }
    for (i, row) in agenda.rows.iter().enumerate() {
        unsafe {
            SendMessageW(
                list,
                LB_ADDSTRING,
                0,
                wide(&row.caption()).as_ptr() as LPARAM,
            );
        }
        if selected.as_ref() == Some(&(row.source.id.clone(), row.day)) {
            unsafe {
                SendMessageW(list, LB_SETCURSEL, i, 0);
            }
        }
    }
    if agenda.rows.is_empty() {
        unsafe {
            SendMessageW(
                list,
                LB_ADDSTRING,
                0,
                wide("当前范围没有日程；点击新建日程").as_ptr() as LPARAM,
            );
        }
    }
    if let Some(e) = agenda.error {
        unsafe {
            SendMessageW(list, LB_ADDSTRING, 0, wide(&e).as_ptr() as LPARAM);
        }
    }
    unsafe {
        SendMessageW(
            list,
            LB_SETHORIZONTALEXTENT,
            px(
                (max_len as i32).saturating_mul(14) + 24,
                native::client_scale(hwnd, BASE),
            )
            .max(1) as usize,
            0,
        );
        if top >= 0 {
            SendMessageW(list, LB_SETTOPINDEX, top as usize, 0);
        }
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, null(), 1);
        InvalidateRect(GetDlgItem(hwnd, id(ids::SCHEDULE_AXIS)), null(), 1);
    }
    true
}
pub(super) fn selected_row(hwnd: HWND) -> Option<Row> {
    let index = unsafe { SendMessageW(GetDlgItem(hwnd, id(ids::BOARD_ROWS)), LB_GETCURSEL, 0, 0) };
    with_widget(|w| {
        let h = w.schedule48.as_ref()?;
        if matches!(w.state.preferences().view, BoardView::Day | BoardView::Week) {
            h.selected
                .as_ref()
                .and_then(|key| {
                    h.agenda
                        .rows
                        .iter()
                        .find(|r| (&r.source.id, r.day) == (&key.0, key.1))
                })
                .cloned()
        } else {
            let key = h.presented_rows.get(usize::try_from(index).ok()?)?;
            h.agenda
                .rows
                .iter()
                .find(|r| (&r.source.id, r.day) == (&key.0, key.1))
                .cloned()
        }
    })
    .flatten()
}
pub(super) fn edit_selected(hwnd: HWND) -> bool {
    if with_widget(|w| w.schedule48.is_some()) != Some(true) {
        return false;
    }
    if let Some(row) = selected_row(hwnd) {
        if let Err(e) = editor::open(hwnd, Some(row)) {
            notice(hwnd, e);
        }
    }
    true
}
fn notice(hwnd: HWND, e: String) {
    with_widget(|w| w.notice = e);
    update_controls(hwnd);
}
pub(super) fn command(hwnd: HWND, cid: u32) -> bool {
    if !matches!(
        cid,
        ids::SCHEDULE_NEW | ids::SCHEDULE_EDIT | ids::SCHEDULE_COMPLETE
    ) {
        return false;
    }
    let result = match cid {
        ids::SCHEDULE_NEW => editor::open(hwnd, None),
        ids::SCHEDULE_EDIT => {
            edit_selected(hwnd);
            return true;
        }
        _ => {
            if let Some(row) = selected_row(hwnd) {
                let dir = with_widget(|w| w.schedule48.as_ref().map(|h| h.dir.clone())).flatten();
                if let Some(dir) = dir {
                    schedule::toggle(&dir, &row)
                } else {
                    Err("日程仓库暂不可用".into())
                }
            } else {
                Err("请先选择日程；重复项只完成选定这一次".into())
            }
        }
    };
    match result {
        Ok(()) => {
            force_refresh(hwnd);
            update_controls(hwnd);
        }
        Err(e) => notice(hwnd, e),
    }
    true
}
