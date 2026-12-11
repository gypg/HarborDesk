//! Pure, deterministic Gregorian task recurrence calculations.
//!
//! This crate intentionally has no storage or UI integration. See `README.md`
//! for the complete projection and range contract.

use std::{collections::BTreeSet, fmt, str::FromStr};

/// Maximum inclusive day span accepted by one projection query.
pub const MAX_RANGE_DAYS: u32 = 3_660;
const MAX_SERIES_ID_BYTES: usize = 128;

/// Monday-first weekday used by weekly rules.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
#[repr(u8)]
pub enum Weekday {
    Monday = 0,
    Tuesday = 1,
    Wednesday = 2,
    Thursday = 3,
    Friday = 4,
    Saturday = 5,
    Sunday = 6,
}

impl Weekday {
    const fn index(self) -> usize {
        self as usize
    }
}

/// A strict proleptic-Gregorian date in the supported ISO year range.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct CivilDate {
    year: u16,
    month: u8,
    day: u8,
}

impl CivilDate {
    /// Construct a valid date with a year in `1..=9999`.
    pub fn new(year: u16, month: u8, day: u8) -> Result<Self, RecurrenceError> {
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
            return Err(RecurrenceError::InvalidDate);
        }
        if !(1..=days_in_month(year, month)).contains(&day) {
            return Err(RecurrenceError::InvalidDate);
        }
        Ok(Self { year, month, day })
    }

    pub const fn year(self) -> u16 {
        self.year
    }

    pub const fn month(self) -> u8 {
        self.month
    }

    pub const fn day(self) -> u8 {
        self.day
    }

    /// Return the next Gregorian day, or `None` after `9999-12-31`.
    pub fn next_day(self) -> Option<Self> {
        if self.day < days_in_month(self.year, self.month) {
            Self::new(self.year, self.month, self.day + 1).ok()
        } else if self.month < 12 {
            Self::new(self.year, self.month + 1, 1).ok()
        } else {
            Self::new(self.year.checked_add(1)?, 1, 1).ok()
        }
    }

    /// Weekday in Monday-first form.
    pub fn weekday(self) -> Weekday {
        match (ordinal(self) % 7) as u8 {
            0 => Weekday::Monday,
            1 => Weekday::Tuesday,
            2 => Weekday::Wednesday,
            3 => Weekday::Thursday,
            4 => Weekday::Friday,
            5 => Weekday::Saturday,
            _ => Weekday::Sunday,
        }
    }

    fn month_index(self) -> i32 {
        i32::from(self.year) * 12 + i32::from(self.month) - 1
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FromStr for CivilDate {
    type Err = RecurrenceError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let bytes = value.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !bytes
                .iter()
                .enumerate()
                .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
        {
            return Err(RecurrenceError::InvalidDate);
        }
        let year = value[0..4]
            .parse()
            .map_err(|_| RecurrenceError::InvalidDate)?;
        let month = value[5..7]
            .parse()
            .map_err(|_| RecurrenceError::InvalidDate)?;
        let day = value[8..10]
            .parse()
            .map_err(|_| RecurrenceError::InvalidDate)?;
        Self::new(year, month, day)
    }
}

/// The monthly anchor. `DayOfMonth` is clamped to that month's end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MonthlyDay {
    DayOfMonth(u8),
    LastDay,
}

/// Supported deterministic recurrence patterns.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Frequency {
    /// Every `interval_days` days beginning on the series start date.
    Daily { interval_days: u16 },
    /// Every Monday through Friday beginning with the first weekday on/after start.
    Weekdays,
    /// Selected weekdays in every `interval_weeks` Monday-based week,
    /// measured from the week containing the series start date.
    Weekly {
        interval_weeks: u16,
        weekdays: Vec<Weekday>,
    },
    /// Monthly on the start month plus `interval_months`; end-of-month
    /// clamping and leap years are deterministic.
    Monthly {
        interval_months: u16,
        day: MonthlyDay,
    },
}

/// Stable task-series rule plus non-mutating skip-date exceptions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Recurrence {
    series_id: String,
    start: CivilDate,
    end: Option<CivilDate>,
    frequency: Frequency,
    exceptions: BTreeSet<CivilDate>,
}

impl Recurrence {
    /// Validate and create a recurrence. `end` is inclusive; every exception
    /// must lie within the series bounds.
    pub fn new(
        series_id: impl Into<String>,
        start: CivilDate,
        end: Option<CivilDate>,
        frequency: Frequency,
        exceptions: impl IntoIterator<Item = CivilDate>,
    ) -> Result<Self, RecurrenceError> {
        let series_id = series_id.into();
        if series_id.is_empty()
            || series_id.len() > MAX_SERIES_ID_BYTES
            || !series_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            || end.is_some_and(|last| last < start)
        {
            return Err(RecurrenceError::InvalidRule);
        }
        match &frequency {
            Frequency::Daily { interval_days } if *interval_days == 0 => {
                return Err(RecurrenceError::InvalidRule)
            }
            Frequency::Weekly {
                interval_weeks,
                weekdays,
            } => {
                if *interval_weeks == 0 || weekdays.is_empty() {
                    return Err(RecurrenceError::InvalidRule);
                }
                let mut seen = [false; 7];
                for weekday in weekdays {
                    let slot = &mut seen[weekday.index()];
                    if *slot {
                        return Err(RecurrenceError::InvalidRule);
                    }
                    *slot = true;
                }
            }
            Frequency::Monthly {
                interval_months,
                day,
            } => {
                if *interval_months == 0 || matches!(day, MonthlyDay::DayOfMonth(0 | 32..=u8::MAX))
                {
                    return Err(RecurrenceError::InvalidRule);
                }
            }
            Frequency::Daily { .. } | Frequency::Weekdays => {}
        }

        let exceptions: BTreeSet<_> = exceptions.into_iter().collect();
        if exceptions
            .iter()
            .any(|date| *date < start || end.is_some_and(|last| *date > last))
        {
            return Err(RecurrenceError::InvalidRule);
        }
        Ok(Self {
            series_id,
            start,
            end,
            frequency,
            exceptions,
        })
    }

    pub fn series_id(&self) -> &str {
        &self.series_id
    }

    pub fn start(&self) -> CivilDate {
        self.start
    }

    pub fn end(&self) -> Option<CivilDate> {
        self.end
    }

    pub fn frequency(&self) -> &Frequency {
        &self.frequency
    }

    pub fn exceptions(&self) -> &BTreeSet<CivilDate> {
        &self.exceptions
    }

    /// Compute a sorted, inclusive projection without changing the rule.
    pub fn occurrences_between(
        &self,
        from: CivilDate,
        through: CivilDate,
    ) -> Result<Vec<Occurrence>, RecurrenceError> {
        if through < from {
            return Err(RecurrenceError::ReversedRange);
        }
        let inclusive_days = ordinal(through) - ordinal(from) + 1;
        if inclusive_days > i64::from(MAX_RANGE_DAYS) {
            return Err(RecurrenceError::RangeTooLarge);
        }
        let first = from.max(self.start);
        let last = self.end.map_or(through, |end| end.min(through));
        if last < first {
            return Ok(Vec::new());
        }

        let mut result = Vec::new();
        let mut date = first;
        loop {
            if self.is_occurrence(date) && !self.exceptions.contains(&date) {
                result.push(Occurrence {
                    series_id: self.series_id.clone(),
                    date,
                });
            }
            if date == last {
                break;
            }
            date = date.next_day().ok_or(RecurrenceError::InvalidDate)?;
        }
        Ok(result)
    }

    fn is_occurrence(&self, date: CivilDate) -> bool {
        if date < self.start || self.end.is_some_and(|end| date > end) {
            return false;
        }
        match &self.frequency {
            Frequency::Daily { interval_days } => {
                (ordinal(date) - ordinal(self.start)) % i64::from(*interval_days) == 0
            }
            Frequency::Weekdays => !matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday),
            Frequency::Weekly {
                interval_weeks,
                weekdays,
            } => {
                let day_delta = ordinal(date) - ordinal(self.start);
                let week_delta = (day_delta + i64::from(self.start.weekday() as u8)
                    - i64::from(date.weekday() as u8))
                    / 7;
                week_delta >= 0
                    && week_delta % i64::from(*interval_weeks) == 0
                    && weekdays.contains(&date.weekday())
            }
            Frequency::Monthly {
                interval_months,
                day,
            } => {
                let month_delta = date.month_index() - self.start.month_index();
                if month_delta < 0 || month_delta % i32::from(*interval_months) != 0 {
                    return false;
                }
                let target_day = match day {
                    MonthlyDay::DayOfMonth(anchor) => {
                        (*anchor).min(days_in_month(date.year, date.month))
                    }
                    MonthlyDay::LastDay => days_in_month(date.year, date.month),
                };
                date.day == target_day
            }
        }
    }
}

/// One projected occurrence. Its key is stable across query windows and order.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Occurrence {
    series_id: String,
    date: CivilDate,
}

impl Occurrence {
    pub fn series_id(&self) -> &str {
        &self.series_id
    }

    pub fn date(&self) -> CivilDate {
        self.date
    }

    /// Canonical stable projection key, independent of result-list position.
    pub fn projection_id(&self) -> String {
        format!("{}/{}", self.series_id, self.date)
    }
}

/// Validation and bounded projection errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecurrenceError {
    InvalidDate,
    InvalidRule,
    ReversedRange,
    RangeTooLarge,
}

impl fmt::Display for RecurrenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidDate => "invalid Gregorian date",
            Self::InvalidRule => "invalid recurrence rule",
            Self::ReversedRange => "projection range is reversed",
            Self::RangeTooLarge => "projection range exceeds the day limit",
        })
    }
}

impl std::error::Error for RecurrenceError {}

fn is_leap_year(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 0001-01-01 (Monday), used only for bounded arithmetic.
fn ordinal(date: CivilDate) -> i64 {
    let previous_years = i64::from(date.year) - 1;
    let days_before_year =
        365 * previous_years + previous_years / 4 - previous_years / 100 + previous_years / 400;
    let days_before_month: i64 = (1..date.month)
        .map(|month| i64::from(days_in_month(date.year, month)))
        .sum();
    days_before_year + days_before_month + i64::from(date.day - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(value: &str) -> CivilDate {
        value.parse().unwrap()
    }

    fn project(rule: &Recurrence, start: &str, end: &str) -> Vec<String> {
        rule.occurrences_between(date(start), date(end))
            .unwrap()
            .into_iter()
            .map(|occurrence| occurrence.date().to_string())
            .collect()
    }

    #[test]
    fn strict_iso_dates_validate_leap_centuries_and_supported_edges() {
        assert_eq!(date("2000-02-29").to_string(), "2000-02-29");
        assert_eq!(date("0001-01-01").weekday(), Weekday::Monday);
        assert!("1900-02-29".parse::<CivilDate>().is_err());
        assert!("2024-02-30".parse::<CivilDate>().is_err());
        assert!("2024-2-03".parse::<CivilDate>().is_err());
        assert!("2024-01-01\n".parse::<CivilDate>().is_err());
        assert!(CivilDate::new(0, 1, 1).is_err());
        assert!(CivilDate::new(10_000, 1, 1).is_err());
        assert!(date("9999-12-31").next_day().is_none());
    }

    #[test]
    fn daily_interval_is_anchored_to_start_and_end_is_inclusive() {
        let rule = Recurrence::new(
            "daily-1",
            date("2024-02-28"),
            Some(date("2024-03-03")),
            Frequency::Daily { interval_days: 2 },
            [],
        )
        .unwrap();
        assert_eq!(
            project(&rule, "2024-02-28", "2024-03-03"),
            ["2024-02-28", "2024-03-01", "2024-03-03"]
        );
        assert_eq!(
            project(&rule, "2024-03-04", "2024-03-05"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn weekdays_skip_weekends_without_clock_or_timezone_inputs() {
        let rule = Recurrence::new(
            "business-days",
            date("2026-12-11"),
            None,
            Frequency::Weekdays,
            [],
        )
        .unwrap();
        assert_eq!(
            project(&rule, "2026-12-11", "2026-12-16"),
            ["2026-12-11", "2026-12-14", "2026-12-15", "2026-12-16"]
        );
    }

    #[test]
    fn weekly_interval_uses_monday_based_anchor_week_and_selected_days() {
        let rule = Recurrence::new(
            "weekly",
            date("2026-12-09"),
            None,
            Frequency::Weekly {
                interval_weeks: 2,
                weekdays: vec![Weekday::Wednesday, Weekday::Friday],
            },
            [],
        )
        .unwrap();
        assert_eq!(
            project(&rule, "2026-12-07", "2026-12-26"),
            ["2026-12-09", "2026-12-11", "2026-12-23", "2026-12-25"]
        );
    }

    #[test]
    fn monthly_day_31_clamps_at_month_end_then_returns_to_anchor_day() {
        let rule = Recurrence::new(
            "monthly-31",
            date("2024-01-31"),
            None,
            Frequency::Monthly {
                interval_months: 1,
                day: MonthlyDay::DayOfMonth(31),
            },
            [],
        )
        .unwrap();
        assert_eq!(
            project(&rule, "2024-01-01", "2024-04-30"),
            ["2024-01-31", "2024-02-29", "2024-03-31", "2024-04-30"]
        );
    }

    #[test]
    fn monthly_last_day_and_leap_day_are_calendar_based() {
        let last = Recurrence::new(
            "month-end",
            date("2024-01-31"),
            None,
            Frequency::Monthly {
                interval_months: 1,
                day: MonthlyDay::LastDay,
            },
            [],
        )
        .unwrap();
        assert_eq!(
            project(&last, "2024-02-01", "2024-04-30"),
            ["2024-02-29", "2024-03-31", "2024-04-30"]
        );
        let leap = Recurrence::new(
            "leap-day",
            date("2024-02-29"),
            Some(date("2028-02-29")),
            Frequency::Monthly {
                interval_months: 12,
                day: MonthlyDay::DayOfMonth(29),
            },
            [],
        )
        .unwrap();
        assert_eq!(
            project(&leap, "2024-01-01", "2028-03-01"),
            [
                "2024-02-29",
                "2025-02-28",
                "2026-02-28",
                "2027-02-28",
                "2028-02-29"
            ]
        );
    }

    #[test]
    fn skip_exceptions_do_not_mutate_the_schedule_or_projection_identity() {
        let skipped = date("2024-03-02");
        let rule = Recurrence::new(
            "stable-series",
            date("2024-03-01"),
            None,
            Frequency::Daily { interval_days: 1 },
            [skipped],
        )
        .unwrap();
        let first = rule
            .occurrences_between(date("2024-03-01"), date("2024-03-03"))
            .unwrap();
        let again = rule
            .occurrences_between(date("2024-03-02"), date("2024-03-03"))
            .unwrap();
        assert_eq!(
            first
                .iter()
                .map(Occurrence::projection_id)
                .collect::<Vec<_>>(),
            ["stable-series/2024-03-01", "stable-series/2024-03-03"]
        );
        assert_eq!(
            again
                .iter()
                .map(Occurrence::projection_id)
                .collect::<Vec<_>>(),
            ["stable-series/2024-03-03"]
        );
        assert_eq!(rule.exceptions(), &BTreeSet::from([skipped]));
        assert!(rule
            .occurrences_between(date("2024-03-01"), date("2024-03-03"))
            .is_ok());
    }

    #[test]
    fn rejects_invalid_rule_parameters_and_out_of_bounds_exceptions() {
        assert!(
            Recurrence::new("bad/id", date("2024-01-01"), None, Frequency::Weekdays, [],).is_err()
        );
        assert!(Recurrence::new(
            "weekly-empty",
            date("2024-01-01"),
            None,
            Frequency::Weekly {
                interval_weeks: 1,
                weekdays: vec![],
            },
            [],
        )
        .is_err());
        assert!(Recurrence::new(
            "weekly-duplicate",
            date("2024-01-01"),
            None,
            Frequency::Weekly {
                interval_weeks: 1,
                weekdays: vec![Weekday::Monday, Weekday::Monday],
            },
            [],
        )
        .is_err());
        assert!(Recurrence::new(
            "monthly-zero",
            date("2024-01-01"),
            None,
            Frequency::Monthly {
                interval_months: 1,
                day: MonthlyDay::DayOfMonth(0),
            },
            [],
        )
        .is_err());
        assert!(Recurrence::new(
            "exception-outside",
            date("2024-01-02"),
            Some(date("2024-01-03")),
            Frequency::Weekdays,
            [date("2024-01-01")],
        )
        .is_err());
    }

    #[test]
    fn projection_rejects_reversed_and_over_limit_ranges_before_iteration() {
        let rule =
            Recurrence::new("range", date("0001-01-01"), None, Frequency::Weekdays, []).unwrap();
        assert_eq!(
            rule.occurrences_between(date("2024-01-02"), date("2024-01-01")),
            Err(RecurrenceError::ReversedRange)
        );
        assert_eq!(
            rule.occurrences_between(date("2020-01-01"), date("2030-02-01")),
            Err(RecurrenceError::RangeTooLarge)
        );
        assert_eq!(MAX_RANGE_DAYS, 3_660);
    }
}
