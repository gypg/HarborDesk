//! Calendar presentation choices, independent from the legacy selected-date file.

use crate::Date;
use serde::{Deserialize, Serialize};

/// Original Lume calendar themes and their Monday/Sunday week origin.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum CalendarTheme {
    Spacious = 0,
    Split = 1,
    Todo = 2,
    Island = 3,
    Tile = 4,
    Grid = 5,
    Countdown = 6,
    Remaining = 7,
}

impl CalendarTheme {
    pub const ALL: [Self; 8] = [
        Self::Spacious,
        Self::Split,
        Self::Todo,
        Self::Island,
        Self::Tile,
        Self::Grid,
        Self::Countdown,
        Self::Remaining,
    ];

    pub const fn menu_label(self) -> &'static str {
        match self {
            Self::Spacious => "样式一 · Spacious",
            Self::Split => "样式二 · Split",
            Self::Todo => "样式三 · Todo",
            Self::Island => "样式四 · Island",
            Self::Tile => "样式五 · Tile",
            Self::Grid => "样式六 · Grid",
            Self::Countdown => "样式七 · Countdown",
            Self::Remaining => "样式八 · Remaining",
        }
    }

    pub const fn week_starts_on(self) -> u8 {
        match self {
            Self::Spacious | Self::Island => 1,
            Self::Split
            | Self::Todo
            | Self::Tile
            | Self::Grid
            | Self::Countdown
            | Self::Remaining => 0,
        }
    }

    pub fn weekday_index(self, date: Date) -> u8 {
        match self {
            Self::Spacious | Self::Island => date.weekday_mon0(),
            _ => (date.weekday_mon0() + 1) % 7,
        }
    }

    pub const fn is_square(self) -> bool {
        matches!(
            self,
            Self::Tile | Self::Grid | Self::Countdown | Self::Remaining
        )
    }
}

/// Todo-board date scope, exposed through the calendar's native menu.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardView {
    All,
    Day,
    Week,
    Month,
}

impl BoardView {
    pub const ALL: [Self; 4] = [Self::All, Self::Day, Self::Week, Self::Month];

    pub const fn menu_label(self) -> &'static str {
        match self {
            Self::All => "全部日期",
            Self::Day => "单日",
            Self::Week => "本周",
            Self::Month => "本月",
        }
    }
}

/// Persisted in calendar-preferences-v2.json; calendar-v1.json remains untouched.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarPreferences {
    pub theme: CalendarTheme,
    pub view: BoardView,
}

impl Default for CalendarPreferences {
    fn default() -> Self {
        Self {
            theme: CalendarTheme::Spacious,
            view: BoardView::All,
        }
    }
}

pub(crate) fn weekday_label(index: u8) -> &'static str {
    [
        "星期日",
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
    ]
    .get(usize::from(index))
    .copied()
    .unwrap_or("星期未知")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_original_themes_and_week_origins_are_stable() {
        assert_eq!(CalendarTheme::ALL.len(), 8);
        assert_eq!(
            CalendarTheme::ALL.map(CalendarTheme::week_starts_on),
            [1, 0, 0, 1, 0, 0, 0, 0]
        );
        assert_eq!(
            CalendarTheme::ALL.map(CalendarTheme::menu_label),
            [
                "样式一 · Spacious",
                "样式二 · Split",
                "样式三 · Todo",
                "样式四 · Island",
                "样式五 · Tile",
                "样式六 · Grid",
                "样式七 · Countdown",
                "样式八 · Remaining",
            ]
        );
    }

    #[test]
    fn four_board_views_have_stable_order_and_names() {
        assert_eq!(
            BoardView::ALL.map(BoardView::menu_label),
            ["全部日期", "单日", "本周", "本月"]
        );
    }

    #[test]
    fn sunday_first_grid_origin_crosses_month_and_year_boundaries() {
        let jan_1 = Date::new(2023, 1, 1).unwrap();
        assert_eq!(jan_1.weekday_mon0(), 6);
        assert_eq!(CalendarTheme::Split.weekday_index(jan_1), 0);
        assert_eq!(jan_1.add_days(-1), Date::new(2022, 12, 31));

        let jan_1_2024 = Date::new(2024, 1, 1).unwrap();
        assert_eq!(CalendarTheme::Spacious.weekday_index(jan_1_2024), 0);
        assert_eq!(jan_1_2024.add_days(-1), Date::new(2023, 12, 31));
    }
}
