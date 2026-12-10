//! Deterministic calendar selection and keyboard-navigation state.
use crate::Date;

/// Actions exposed by the arrow keys, PageUp/PageDown, and native month buttons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalendarAction {
    PreviousDay,
    NextDay,
    PreviousWeek,
    NextWeek,
    PreviousMonth,
    NextMonth,
    Today,
}

/// State shared by the native UI and deterministic regression tests.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CalendarState {
    selected: Date,
    today: Date,
    status: String,
}

impl CalendarState {
    /// Create the state using caller-supplied local-today and restored selection.
    /// Invalid dates are rejected before they can become UI state.
    pub fn new(today: Date, selected: Date) -> Result<Self, String> {
        if !today.is_valid() {
            return Err("系统本地日期超出日历支持范围".into());
        }
        if !selected.is_valid() {
            return Err("已保存的选择日期无效".into());
        }
        let mut state = Self {
            selected,
            today,
            status: String::new(),
        };
        state.update_status();
        Ok(state)
    }

    /// Currently selected valid date.
    pub const fn selected(&self) -> Date {
        self.selected
    }

    /// Local today from the last system-clock sample.
    pub const fn today(&self) -> Date {
        self.today
    }

    /// Human-readable Chinese date, weekday, and current-month status.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Monday-first, six-row grid for the selected date's month.
    pub fn grid(&self) -> [Option<Date>; 42] {
        self.selected.grid()
    }

    /// Execute a keyboard or button action.
    ///
    /// Returns `true` only when the selected date changed; out-of-range
    /// navigation reports its boundary in `status` and retains the date.
    pub fn apply(&mut self, action: CalendarAction) -> bool {
        let next = match action {
            CalendarAction::PreviousDay => self.selected.add_days(-1),
            CalendarAction::NextDay => self.selected.add_days(1),
            CalendarAction::PreviousWeek => self.selected.add_days(-7),
            CalendarAction::NextWeek => self.selected.add_days(7),
            CalendarAction::PreviousMonth => self.selected.add_months(-1),
            CalendarAction::NextMonth => self.selected.add_months(1),
            CalendarAction::Today => Some(self.today),
        };
        match next {
            Some(next) => self.select(next),
            None => {
                self.status = match action {
                    CalendarAction::PreviousDay
                    | CalendarAction::PreviousWeek
                    | CalendarAction::PreviousMonth => {
                        format!("已到日历范围起点：{}。", format_date(Date::MIN))
                    }
                    CalendarAction::NextDay
                    | CalendarAction::NextWeek
                    | CalendarAction::NextMonth => {
                        format!("已到日历范围终点：{}。", format_date(Date::MAX))
                    }
                    CalendarAction::Today => unreachable!("today is validated"),
                };
                false
            }
        }
    }

    /// Select a date from any valid visible grid cell, including an adjacent month.
    pub fn select(&mut self, date: Date) -> bool {
        if !date.is_valid() {
            self.status = "所选日期无效，当前选择保持不变。".into();
            return false;
        }
        if self.selected == date {
            return false;
        }
        self.selected = date;
        self.update_status();
        true
    }

    /// Refresh the sampled local date without changing the selected date.
    /// Returns `true` only when the local day changed.
    pub fn refresh_today(&mut self, today: Date) -> bool {
        if !today.is_valid() || today == self.today {
            return false;
        }
        self.today = today;
        self.update_status();
        true
    }

    fn update_status(&mut self) {
        self.status = format!(
            "已选日期：{}；本地今天：{}。",
            format_date(self.selected),
            format_date(self.today)
        );
    }
}

/// Localized, complete Gregorian date plus a Monday-zero weekday name.
pub fn format_date(date: Date) -> String {
    const WEEKDAYS: [&str; 7] = [
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
        "星期日",
    ];
    format!(
        "{}年{}月{}日，{}",
        date.year,
        date.month,
        date.day,
        WEEKDAYS[usize::from(date.weekday_mon0())]
    )
}

/// Verify boundary-safe navigation and readable state without accessing OS time.
pub fn self_check() -> Result<(), String> {
    let date = |year, month, day| {
        Date::new(year, month, day).ok_or_else(|| format!("无效的自检日期：{year}-{month}-{day}"))
    };
    let mut leap = CalendarState::new(date(2024, 2, 29)?, date(2024, 1, 31)?)?;
    if !leap.apply(CalendarAction::NextMonth) || leap.selected() != date(2024, 2, 29)? {
        return Err("日历月份导航的闰日截取检查失败".into());
    }
    if !leap.apply(CalendarAction::NextDay) || leap.selected() != date(2024, 3, 1)? {
        return Err("日历闰日跨日检查失败".into());
    }
    if !leap.apply(CalendarAction::PreviousWeek) || leap.selected() != date(2024, 2, 23)? {
        return Err("日历周导航检查失败".into());
    }
    if !leap.apply(CalendarAction::Today) || leap.selected() != leap.today() {
        return Err("日历回到今天的检查失败".into());
    }
    if !leap.status().contains("星期四") || !leap.status().contains("本地今天") {
        return Err("日历状态没有提供可读日期及星期".into());
    }
    let mut first = CalendarState::new(Date::MIN, Date::MIN)?;
    if first.apply(CalendarAction::PreviousDay) || first.selected() != Date::MIN {
        return Err("日历起始日期边界检查失败".into());
    }
    let mut last = CalendarState::new(Date::MAX, Date::MAX)?;
    if last.apply(CalendarAction::NextMonth) || last.selected() != Date::MAX {
        return Err("日历结束日期边界检查失败".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(year: i32, month: u8, day: u8) -> Date {
        Date::new(year, month, day).unwrap()
    }

    #[test]
    fn state_restores_the_saved_date_and_reports_both_dates_readably() {
        let state = CalendarState::new(d(2026, 12, 11), d(2024, 2, 29)).unwrap();
        assert_eq!(state.selected(), d(2024, 2, 29));
        assert_eq!(state.today(), d(2026, 12, 11));
        assert_eq!(
            state.status(),
            "已选日期：2024年2月29日，星期四；本地今天：2026年12月11日，星期五。"
        );
    }

    #[test]
    fn state_rejects_invalid_restored_dates() {
        assert!(CalendarState::new(
            d(2024, 1, 1),
            Date {
                year: 2023,
                month: 2,
                day: 29
            }
        )
        .is_err());
        assert!(CalendarState::new(
            Date {
                year: 10_000,
                month: 1,
                day: 1
            },
            d(2024, 1, 1)
        )
        .is_err());
    }

    #[test]
    fn arrows_move_by_day_and_week_across_leap_months() {
        let mut state = CalendarState::new(d(2024, 2, 28), d(2024, 2, 28)).unwrap();
        assert!(state.apply(CalendarAction::NextDay));
        assert_eq!(state.selected(), d(2024, 2, 29));
        assert!(state.apply(CalendarAction::NextDay));
        assert_eq!(state.selected(), d(2024, 3, 1));
        assert!(state.apply(CalendarAction::PreviousDay));
        assert_eq!(state.selected(), d(2024, 2, 29));
        assert!(state.apply(CalendarAction::NextWeek));
        assert_eq!(state.selected(), d(2024, 3, 7));
        assert!(state.apply(CalendarAction::PreviousWeek));
        assert_eq!(state.selected(), d(2024, 2, 29));
    }

    #[test]
    fn month_navigation_clamps_and_recovers_without_cascading_clamps() {
        let mut state = CalendarState::new(d(2024, 1, 31), d(2023, 1, 31)).unwrap();
        assert!(state.apply(CalendarAction::NextMonth));
        assert_eq!(state.selected(), d(2023, 2, 28));
        assert!(state.apply(CalendarAction::NextMonth));
        assert_eq!(state.selected(), d(2023, 3, 28));
        assert!(state.select(d(2023, 1, 31)));
        assert!(state.apply(CalendarAction::NextMonth));
        assert_eq!(state.selected(), d(2023, 2, 28));
        assert!(state.select(d(2023, 1, 31)));
        assert!(state.select(d(2023, 3, 31)));
    }

    #[test]
    fn month_navigation_keeps_leap_day_when_target_is_leap_year() {
        let mut state = CalendarState::new(d(2024, 2, 29), d(2024, 2, 29)).unwrap();
        assert!(state.apply(CalendarAction::NextMonth));
        assert_eq!(state.selected(), d(2024, 3, 29));
        assert!(state.apply(CalendarAction::PreviousMonth));
        assert_eq!(state.selected(), d(2024, 2, 29));
        assert!(state.apply(CalendarAction::NextMonth));
        assert!(state.apply(CalendarAction::NextMonth));
        assert_eq!(state.selected(), d(2024, 4, 29));
    }

    #[test]
    fn boundary_actions_report_the_limit_and_retain_valid_state() {
        let mut first = CalendarState::new(Date::MIN, Date::MIN).unwrap();
        assert!(!first.apply(CalendarAction::PreviousDay));
        assert_eq!(first.selected(), Date::MIN);
        assert!(first.status().contains("范围起点"));
        assert!(!first.apply(CalendarAction::PreviousWeek));
        assert_eq!(first.selected(), Date::MIN);
        let mut last = CalendarState::new(Date::MAX, Date::MAX).unwrap();
        assert!(!last.apply(CalendarAction::NextDay));
        assert_eq!(last.selected(), Date::MAX);
        assert!(last.status().contains("范围终点"));
        assert!(!last.apply(CalendarAction::NextMonth));
        assert_eq!(last.selected(), Date::MAX);
    }

    #[test]
    fn date_click_can_select_adjacent_month_and_refreshes_visible_grid() {
        let mut state = CalendarState::new(d(2024, 1, 1), d(2024, 1, 1)).unwrap();
        let feb_first = state.grid()[31].unwrap();
        assert_eq!(feb_first, d(2024, 2, 1));
        assert!(state.select(feb_first));
        assert_eq!(state.selected(), d(2024, 2, 1));
        assert_eq!(state.grid()[3], Some(d(2024, 2, 1)));
    }

    #[test]
    fn local_midnight_updates_today_without_changing_the_selection() {
        let mut state = CalendarState::new(d(2024, 12, 31), d(1987, 6, 15)).unwrap();
        assert!(state.refresh_today(d(2025, 1, 1)));
        assert_eq!(state.selected(), d(1987, 6, 15));
        assert_eq!(state.today(), d(2025, 1, 1));
        assert!(state.status().contains("1987年6月15日"));
        assert!(state.status().contains("2025年1月1日"));
        assert!(!state.refresh_today(d(2025, 1, 1)));
        assert!(!state.refresh_today(Date {
            year: 0,
            month: 1,
            day: 1
        }));
    }

    #[test]
    fn selecting_invalid_or_current_date_does_not_change_valid_selection() {
        let mut state = CalendarState::new(d(2024, 1, 1), d(2024, 1, 1)).unwrap();
        assert!(!state.select(Date {
            year: 2023,
            month: 2,
            day: 29
        }));
        assert_eq!(state.selected(), d(2024, 1, 1));
        assert!(!state.select(d(2024, 1, 1)));
        assert_eq!(state.selected(), d(2024, 1, 1));
    }

    #[test]
    fn self_check_is_deterministic() {
        self_check().unwrap();
    }
}
