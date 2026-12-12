//! Read-only board projections from the same cached task/series snapshot as the grid.
use crate::{BoardView, CalendarState, Date};
use harbor_task_series::{ExceptionState, ProjectionState, SeriesSnapshot};
use harbor_todo_core::{CivilDate, Task};
use std::collections::BTreeMap;

const ROW_LIMIT: usize = 1000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BoardRow {
    pub date: Option<Date>,
    pub title: String,
    pub completed: bool,
    pub recurring: bool,
}
impl BoardRow {
    pub fn caption(&self) -> String {
        format!(
            "{}  {}{} {}",
            self.date.map(iso).unwrap_or_else(|| "无日期".into()),
            if self.completed {
                "[完成]"
            } else {
                "[待办]"
            },
            if self.recurring { "[重复]" } else { "" },
            self.title.replace(['\r', '\n', '\t'], " ")
        )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Board {
    pub rows: Vec<BoardRow>,
    pub total: usize,
    pub error: Option<String>,
}

pub(crate) fn iso(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

pub(crate) fn heading(state: &CalendarState, board: &Board) -> String {
    let (first, last) = state.board_range();
    let scope = match state.preferences().view {
        BoardView::All => format!("All · 全部任务；重复按 {}年{}月", first.year, first.month),
        BoardView::Day => format!("Day · {}", iso(first)),
        BoardView::Week => format!("Week · {} 至 {}", iso(first), iso(last)),
        BoardView::Month => format!("Month · {}年{}月", first.year, first.month),
    };
    format!(
        "{scope}\r\n{} 项{}",
        board.total,
        if board.total > board.rows.len() {
            "（显示最早 1000 项）"
        } else {
            ""
        }
    ) + if board.error.is_some() {
        if board.rows.is_empty() {
            " · 任务快照读取异常"
        } else {
            " · 沿用上次有效快照"
        }
    } else {
        ""
    }
}

/// Bounds recurring expansion to at most 31 days, and retains only the first
/// 1000 native rows while counting the entire matching snapshot.
pub(crate) fn project(state: &CalendarState, tasks: &[Task], series: &SeriesSnapshot) -> Board {
    let (first, last) = state.board_range();
    let all = state.preferences().view == BoardView::All;
    let rules: BTreeMap<_, _> = series
        .rules
        .iter()
        .map(|r| (r.source_id.as_str(), r))
        .collect();
    let mut ordered = BTreeMap::new();
    let mut total = 0;
    let mut add = |task: &Task, date: Option<Date>, completed: bool, recurring: bool| {
        total += 1;
        let key = (date.is_none(), date.unwrap_or(Date::MAX), task.id.clone());
        if ordered.len() < ROW_LIMIT || ordered.last_key_value().is_some_and(|(k, _)| key < *k) {
            ordered.insert(
                key,
                BoardRow {
                    date,
                    title: task.fields.title.clone(),
                    completed,
                    recurring,
                },
            );
            if ordered.len() > ROW_LIMIT {
                ordered.pop_last();
            }
        }
    };
    for task in tasks.iter().filter(|t| !t.deleted) {
        let date = task.fields.due_date.and_then(convert);
        if !all && !date.is_some_and(|d| first <= d && d <= last) {
            continue;
        }
        let mut completed = task.completed;
        let mut recurring = false;
        if !completed {
            if let (Some(rule), Some(anchor), Some(day)) =
                (rules.get(task.id.as_str()), task.fields.due_date, date)
            {
                if rule.end.is_none_or(|end| anchor <= end)
                    && crate::task_link::anchor_is_occurrence(&rule.frequency, day)
                {
                    recurring = true;
                    match rule.exceptions.get(&anchor) {
                        Some(ExceptionState::Skip) => continue,
                        Some(ExceptionState::Done) => completed = true,
                        None => {}
                    }
                }
            }
        }
        add(task, date, completed, recurring);
    }
    let result = series.visit_range(
        tasks,
        to_todo(first),
        to_todo(last),
        |task, date, anchor, status| {
            if !anchor {
                add(task, convert(date), status == ProjectionState::Done, true);
            }
        },
    );
    Board {
        rows: ordered.into_values().collect(),
        total,
        error: result.err().map(|e| format!("重复任务投影失败：{e:?}")),
    }
}
fn convert(date: CivilDate) -> Option<Date> {
    Date::new(i32::from(date.year()), date.month(), date.day())
}
fn to_todo(date: Date) -> CivilDate {
    CivilDate::new(date.year as u16, date.month, date.day).expect("validated calendar date")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CalendarPreferences, CalendarTheme};
    use harbor_task_series::{Frequency, SeriesRule};
    use harbor_todo_core::TaskFields;
    fn d(y: i32, m: u8, d: u8) -> Date {
        Date::new(y, m, d).unwrap()
    }
    fn task(id: &str, date: Option<Date>) -> Task {
        Task {
            id: id.into(),
            revision: 1,
            fields: TaskFields::new(id, "", date.map(to_todo), None).unwrap(),
            completed: false,
            deleted: false,
            reminder_claimed_at_ms: None,
        }
    }
    #[test]
    fn thirty_two_theme_view_combinations_include_exact_date_scope() {
        let tasks = [
            task("prior", Some(d(2023, 12, 31))),
            task("selected", Some(d(2024, 1, 1))),
            task("sunday", Some(d(2024, 1, 7))),
            task("nextmonth", Some(d(2024, 2, 1))),
            task("undated", None),
        ];
        for theme in CalendarTheme::ALL {
            for view in BoardView::ALL {
                let state = CalendarState::new_with_preferences(
                    d(2024, 1, 1),
                    d(2024, 1, 1),
                    CalendarPreferences { theme, view },
                )
                .unwrap();
                let board = project(&state, &tasks, &SeriesSnapshot::default());
                let expected = tasks
                    .iter()
                    .filter(|t| {
                        view == BoardView::All
                            || t.fields
                                .due_date
                                .and_then(convert)
                                .is_some_and(|d| state.includes_date(d))
                    })
                    .count();
                assert_eq!(board.total, expected, "{theme:?}/{view:?}");
                assert_eq!(board.rows.len(), expected);
            }
        }
    }
    #[test]
    fn recurring_anchor_skip_done_and_completed_sources_match_grid_counts() {
        let selected = d(2024, 2, 29);
        let tasks = [task("daily", Some(d(2024, 2, 28)))];
        let series = SeriesSnapshot {
            rules: vec![SeriesRule {
                source_id: "daily".into(),
                start: to_todo(d(2020, 1, 1)),
                end: None,
                frequency: Frequency::Daily { interval_days: 1 },
                revision: 1,
                exceptions: [
                    (to_todo(d(2024, 2, 28)), ExceptionState::Skip),
                    (to_todo(selected), ExceptionState::Done),
                ]
                .into(),
            }],
        };
        let mut state = CalendarState::new(selected, selected).unwrap();
        state.set_preferences(CalendarPreferences {
            theme: CalendarTheme::Todo,
            view: BoardView::Month,
        });
        let board = project(&state, &tasks, &series);
        assert_eq!(board.total, 1);
        assert_eq!(board.rows[0].date, Some(selected));
        assert!(board.rows[0].completed && board.rows[0].recurring);
        let counts =
            crate::task_link::aggregate_visible_with_series(&state.grid(), &tasks, &series)
                .unwrap();
        assert_eq!(
            counts
                .iter()
                .filter(|c| c.date.is_some_and(|d| d.month == 2))
                .map(|c| c.pending + c.completed)
                .sum::<u32>(),
            board.total as u32
        );
        let mut completed = tasks.clone();
        completed[0].completed = true;
        let board = project(&state, &completed, &series);
        assert_eq!(board.total, 1); // completed source stays at its stored anchor
        assert_eq!(board.rows[0].date, Some(d(2024, 2, 28)));
    }
    #[test]
    fn day_week_and_month_clip_supported_endpoints_and_leap_day() {
        for selected in [Date::MIN, Date::MAX, d(2000, 2, 29), d(2100, 3, 1)] {
            for theme in CalendarTheme::ALL {
                for view in [BoardView::Day, BoardView::Week, BoardView::Month] {
                    let state = CalendarState::new_with_preferences(
                        selected,
                        selected,
                        CalendarPreferences { theme, view },
                    )
                    .unwrap();
                    let (from, to) = state.board_range();
                    assert!(from <= selected && selected <= to);
                    assert!((0..=30).contains(&from.days_until(to).unwrap()));
                    assert!(project(
                        &state,
                        &[task("one", Some(selected))],
                        &SeriesSnapshot::default()
                    )
                    .error
                    .is_none());
                }
            }
        }
    }
    #[test]
    fn large_board_counts_every_row_but_bounds_native_allocations() {
        let date = d(2024, 1, 1);
        let tasks: Vec<_> = (0..1050)
            .map(|i| task(&format!("task-{i:04}"), Some(date)))
            .collect();
        let board = project(
            &CalendarState::new(date, date).unwrap(),
            &tasks,
            &SeriesSnapshot::default(),
        );
        assert_eq!(board.total, 1050);
        assert_eq!(board.rows.len(), 1000);
        assert_eq!(board.rows[999].title, "task-0999");
    }
}
