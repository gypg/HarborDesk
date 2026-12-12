//! Theme content and logical native-control layouts; no system-clock or GDI access.
use crate::{
    board::{self, Board},
    CalendarState, CalendarTheme,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Card {
    pub heading: String,
    pub day: String,
    pub detail: String,
}

pub(crate) fn remaining_basis_points(seconds: u32) -> u32 {
    ((86_400 - seconds.min(86_400)) * 10_000 + 43_200) / 86_400
}

pub(crate) fn card(state: &CalendarState, board: &Board, seconds: u32) -> Card {
    let theme = state.preferences().theme;
    let date = if theme.is_square() {
        state.today()
    } else {
        state.selected()
    };
    let lunar = crate::lunar::lunar_date(date)
        .map(|s| format!("农历{s}"))
        .unwrap_or_else(|_| "农历离线范围：1900–2100".into());
    let heading = crate::state::format_date(date);
    let (day, detail) = match theme {
        CalendarTheme::Spacious => (String::new(), format!("{lunar} · {} 项任务", board.total)),
        CalendarTheme::Split => (
            date.day.to_string(),
            format!("{lunar}\r\n日期与任务分栏 · 周日开始"),
        ),
        CalendarTheme::Todo => (
            String::new(),
            format!(
                "{lunar} · {}\r\n双击看板任务打开对应日期待办",
                board::heading(state, board).replace("\r\n", " · ")
            ),
        ),
        CalendarTheme::Island => (
            date.day.to_string(),
            format!("{lunar}\r\n独立日期卡 · 周一开始"),
        ),
        CalendarTheme::Tile => (date.day.to_string(), format!("{lunar}\r\n今日日期卡")),
        CalendarTheme::Grid => (String::new(), format!("{lunar} · 今日所在月")),
        CalendarTheme::Countdown => {
            let target = spring_festival(state.today());
            let countdown = match target {
                Ok(target) => match date.days_until(target) {
                    Some(0) => "今天过年".into(),
                    Some(days) => format!("距离过年还有 {days} 天 · {}", board::iso(target)),
                    None => "春节日期超出支持范围".into(),
                },
                Err(error) => error,
            };
            (date.day.to_string(), format!("{lunar}\r\n{countdown}"))
        }
        CalendarTheme::Remaining => {
            let remaining = remaining_basis_points(seconds);
            let bars = ((remaining + 250) / 500).min(20) as usize;
            (
                date.day.to_string(),
                format!(
                    "{lunar}\r\n今日剩余 {}.{:02}%\r\n{}{}",
                    remaining / 100,
                    remaining % 100,
                    "■".repeat(bars),
                    "□".repeat(20 - bars)
                ),
            )
        }
    };
    Card {
        heading,
        day,
        detail,
    }
}

// At most 400 bounded table lookups once for a new local day, not each timer tick.
fn spring_festival(date: crate::Date) -> Result<crate::Date, String> {
    thread_local! {
        static CACHED: std::cell::RefCell<Option<(crate::Date, Result<crate::Date, String>)>> = const { std::cell::RefCell::new(None) };
    }
    CACHED.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((key, value)) = &*cache {
            if *key == date {
                return value.clone();
            }
        }
        let value = crate::lunar::next(date, "正月初一");
        *cache = Some((date, value.clone()));
        value
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Rect(pub i32, pub i32, pub i32, pub i32);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Layout {
    pub grid: Rect,
    pub heading: Rect,
    pub day: Rect,
    pub detail: Rect,
    pub board_heading: Rect,
    pub board_rows: Rect,
    pub show_grid: bool,
}
impl Layout {
    pub fn for_theme(theme: CalendarTheme) -> Self {
        let mut layout = Self {
            grid: Rect(16, 214, 528, 306),
            heading: Rect(16, 124, 528, 30),
            day: Rect(16, 154, 100, 56),
            detail: Rect(16, 160, 528, 46),
            board_heading: Rect(564, 124, 340, 48),
            board_rows: Rect(564, 180, 340, 340),
            show_grid: true,
        };
        match theme {
            CalendarTheme::Spacious => {}
            CalendarTheme::Split => {
                layout.heading = Rect(564, 124, 340, 30);
                layout.day = Rect(564, 160, 100, 90);
                layout.detail = Rect(670, 160, 234, 90);
                layout.grid = Rect(16, 152, 528, 368);
                layout.board_heading = Rect(564, 260, 340, 48);
                layout.board_rows = Rect(564, 316, 340, 204);
            }
            CalendarTheme::Todo => {
                layout.grid = Rect(16, 270, 390, 250);
                layout.heading = Rect(16, 124, 390, 30);
                layout.detail = Rect(16, 162, 390, 100);
                layout.board_heading = Rect(426, 124, 478, 48);
                layout.board_rows = Rect(426, 180, 478, 340);
            }
            CalendarTheme::Island => {
                layout.heading = Rect(16, 124, 528, 30);
                layout.day = Rect(16, 156, 100, 90);
                layout.detail = Rect(132, 170, 412, 68);
                layout.grid = Rect(16, 256, 528, 264);
            }
            CalendarTheme::Grid => {
                layout.grid = Rect(98, 214, 364, 280);
            }
            CalendarTheme::Tile | CalendarTheme::Countdown | CalendarTheme::Remaining => {
                layout.show_grid = false;
                layout.heading = Rect(16, 140, 528, 40);
                layout.day = Rect(16, 190, 528, 140);
                layout.detail = Rect(16, 350, 528, 140);
            }
        }
        layout
    }
    pub fn day_cell(self, index: usize) -> Rect {
        let Rect(x, y, w, h) = self.grid;
        let col = index as i32 % 7;
        let row = index as i32 / 7;
        Rect(
            x + col * w / 7,
            y + 28 + row * (h - 28) / 6,
            w / 7 - 4,
            (h - 28) / 6 - 4,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoardView, CalendarPreferences, Date};
    #[test]
    fn all_eight_themes_have_distinct_real_content_and_safe_native_layouts() {
        let today = Date::new(2024, 2, 9).unwrap();
        let selected = Date::new(2023, 12, 31).unwrap();
        let mut contents = std::collections::HashSet::new();
        for theme in CalendarTheme::ALL {
            let state = CalendarState::new_with_preferences(
                today,
                selected,
                CalendarPreferences {
                    theme,
                    view: BoardView::Week,
                },
            )
            .unwrap();
            let card = card(&state, &Board::default(), 43_200);
            assert!(contents.insert(format!("{:?}", card)));
            assert_eq!(card.heading.contains("2024年2月9日"), theme.is_square());
            let layout = Layout::for_theme(theme);
            for Rect(x, y, w, h) in [
                layout.heading,
                layout.day,
                layout.detail,
                layout.board_heading,
                layout.board_rows,
                layout.grid,
            ] {
                assert!(x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= 920 && y + h <= 540);
            }
            for index in 0..42 {
                let Rect(x, y, w, h) = layout.day_cell(index);
                assert!(x + w <= 920 && y + h <= 540);
            }
        }
    }
    #[test]
    fn countdown_new_year_and_remaining_clock_boundaries_are_exact() {
        assert_eq!(
            spring_festival(Date::new(2024, 2, 9).unwrap()).unwrap(),
            Date::new(2024, 2, 10).unwrap()
        );
        assert_eq!(
            spring_festival(Date::new(2024, 2, 10).unwrap()).unwrap(),
            Date::new(2024, 2, 10).unwrap()
        );
        assert_eq!(
            spring_festival(Date::new(2024, 2, 11).unwrap()).unwrap(),
            Date::new(2025, 1, 29).unwrap()
        );
        assert_eq!(remaining_basis_points(0), 10_000);
        assert_eq!(remaining_basis_points(43_200), 5_000);
        assert_eq!(remaining_basis_points(86_399), 0);
        assert_eq!(remaining_basis_points(u32::MAX), 0);
    }
    #[test]
    fn grid_square_follows_midnight_without_changing_browsing_selection() {
        let selected = Date::new(2023, 12, 31).unwrap();
        let mut state = CalendarState::new_with_preferences(
            Date::new(2024, 2, 29).unwrap(),
            selected,
            CalendarPreferences {
                theme: CalendarTheme::Grid,
                view: BoardView::Day,
            },
        )
        .unwrap();
        assert!(state.display_grid().contains(&Date::new(2024, 2, 1)));
        state.refresh_today(Date::new(2024, 3, 1).unwrap());
        assert!(state.display_grid().contains(&Date::new(2024, 3, 31)));
        assert_eq!(state.selected(), selected);
        assert_eq!(state.preferences().view, BoardView::Day);
    }
}
