use crate::Date;
use harbor_almanac_core::Date as AlmanacDate;

pub(crate) fn lunar_date(date: Date) -> Result<&'static str, String> {
    harbor_almanac_core::lunar_date(AlmanacDate {
        year: date.year,
        month: date.month,
        day: date.day,
    })
    .ok_or_else(|| "农历节日支持 1900-01-01 至 2100-12-31 的离线日期".into())
}

pub fn next(today: Date, label: &str) -> Result<Date, String> {
    if lunar_date(today)? == label {
        return Ok(today);
    }
    for offset in 1..400 {
        let date = today.add_days(offset).ok_or("农历节日日期溢出")?;
        if date.year > AlmanacDate::LAST.year {
            break;
        }
        if lunar_date(date)? == label {
            return Ok(date);
        }
    }
    Err("离线农历表中没有下一次节日（范围截至 2100-12-31）".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::new(year, month, day).unwrap()
    }

    #[test]
    fn conversion_endpoints_and_new_year_transition_are_exact() {
        for (day, expected) in [
            (date(1900, 1, 1), "腊月初一"),
            (date(1900, 1, 30), "腊月三十"),
            (date(1900, 1, 31), "正月初一"),
            (date(2024, 2, 9), "腊月三十"),
            (date(2024, 2, 10), "正月初一"),
            (date(2026, 2, 17), "正月初一"),
            (date(2100, 12, 31), "腊月初一"),
        ] {
            assert_eq!(lunar_date(day).unwrap(), expected, "{day:?}");
        }
        assert!(lunar_date(date(1899, 12, 31)).is_err());
        assert!(lunar_date(date(2101, 1, 1)).is_err());
        assert!(next(date(2100, 12, 31), "正月初一").is_err());
        assert_eq!(
            next(date(1900, 1, 1), "正月初一").unwrap(),
            date(1900, 1, 31)
        );
    }

    #[test]
    fn leap_month_is_not_a_second_festival() {
        assert_eq!(lunar_date(date(2009, 6, 27)).unwrap(), "闰五月初五");
        assert_eq!(
            next(date(2009, 5, 28), "五月初五").unwrap(),
            date(2009, 5, 28)
        );
        assert_eq!(
            next(date(2009, 5, 29), "五月初五").unwrap(),
            date(2010, 6, 16)
        );
    }
}
