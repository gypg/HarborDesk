use harbor_todo_core::CivilDate;
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrequencyChoice {
    Daily,
    Weekdays,
    Weekly,
    Monthly,
}

impl FrequencyChoice {
    pub const ALL: [Self; 4] = [Self::Daily, Self::Weekdays, Self::Weekly, Self::Monthly];

    pub const fn index(self) -> usize {
        match self {
            Self::Daily => 0,
            Self::Weekdays => 1,
            Self::Weekly => 2,
            Self::Monthly => 3,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Daily => "每日",
            Self::Weekdays => "工作日",
            Self::Weekly => "每周同星期",
            Self::Monthly => "每月同月日",
        }
    }

    pub const fn uses_interval(self) -> bool {
        !matches!(self, Self::Weekdays)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InputError {
    InvalidDate,
    InvalidInterval,
    EndBeforeStart,
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidDate => "日期必须是 YYYY-MM-DD。",
            Self::InvalidInterval => "间隔必须是 1 以上的整数。",
            Self::EndBeforeStart => "结束日期不能早于源任务截止日期。",
        })
    }
}

pub fn parse_date(value: &str) -> Result<CivilDate, InputError> {
    value.parse().map_err(|_| InputError::InvalidDate)
}

pub fn parse_end(value: &str, start: CivilDate) -> Result<Option<CivilDate>, InputError> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    let end = parse_date(value.trim())?;
    if end < start {
        return Err(InputError::EndBeforeStart);
    }
    Ok(Some(end))
}

pub fn parse_interval(value: &str) -> Result<u16, InputError> {
    let value = value
        .trim()
        .parse::<u16>()
        .map_err(|_| InputError::InvalidInterval)?;
    (value > 0)
        .then_some(value)
        .ok_or(InputError::InvalidInterval)
}

/// Monday-first weekday, matching the task-recurrence API. 0001-01-01 is Monday.
pub fn weekday(date: CivilDate) -> usize {
    let year = i64::from(date.year()) - 1;
    let before_year = 365 * year + year / 4 - year / 100 + year / 400;
    let month_days: i64 = (1..date.month())
        .map(|month| match month {
            2 if date.year() % 4 == 0 && (date.year() % 100 != 0 || date.year() % 400 == 0) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        })
        .sum();
    ((before_year + month_days + i64::from(date.day() - 1)) % 7) as usize
}

pub fn self_check() -> Result<(), String> {
    let start: CivilDate = "2024-02-29".parse().map_err(|_| "date parse")?;
    if weekday(start) != 3 {
        return Err("weekday anchor calculation is not Monday-first".into());
    }
    if parse_end("2024-02-28", start) != Err(InputError::EndBeforeStart) {
        return Err("end-date validation accepted a reversed range".into());
    }
    if parse_interval("0").is_ok() || parse_interval("bad").is_ok() {
        return Err("invalid interval was accepted".into());
    }
    if FrequencyChoice::ALL
        .iter()
        .map(|choice| choice.index())
        .collect::<Vec<_>>()
        != [0, 1, 2, 3]
    {
        return Err("frequency choices are not stable".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_day_and_weekday_are_deterministic() {
        let date: CivilDate = "2024-02-29".parse().unwrap();
        assert_eq!(weekday(date), 3);
        assert_eq!(date.to_string(), "2024-02-29");
    }

    #[test]
    fn blank_end_is_open_ended() {
        let start: CivilDate = "2026-12-11".parse().unwrap();
        assert_eq!(parse_end("", start).unwrap(), None);
    }
}
