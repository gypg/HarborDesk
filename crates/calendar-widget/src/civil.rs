//! 纯 Gregorian 民用日期，支持 1601-01-01 至 9999-12-31。
//!
//! 日期运算使用以三月为年首的 400 年周期分解，无系统时间、时区或外部依赖。
//! 加减日、加减月及星期计算均为 O(1)，月网格固定为 6 行、7 列。

/// Gregorian 日期；可通过 `Date::new` 校验公开字段组成的日期。
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

const DAYS_PER_ERA: i64 = 146_097;
// 三月纪元 0000-03-01 到 1601-01-01：4 个完整周期，再加 306 日。
const SERIAL_EPOCH: i64 = 4 * DAYS_PER_ERA + 306;

impl Date {
    pub const MIN_YEAR: i32 = 1601;
    pub const MAX_YEAR: i32 = 9999;
    pub const MIN: Self = Self {
        year: Self::MIN_YEAR,
        month: 1,
        day: 1,
    };
    pub const MAX: Self = Self {
        year: Self::MAX_YEAR,
        month: 12,
        day: 31,
    };

    /// 创建有效日期；年份、月份或日期超出范围时返回 `None`。
    pub const fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if year < Self::MIN_YEAR
            || year > Self::MAX_YEAR
            || month < 1
            || month > 12
            || day < 1
            || day > month_length(year, month)
        {
            None
        } else {
            Some(Self { year, month, day })
        }
    }

    /// 判断公开字段是否组成支持范围内的有效日期。
    pub const fn is_valid(self) -> bool {
        Self::new(self.year, self.month, self.day).is_some()
    }

    /// 增减日数；输入日期无效或结果超出支持范围时返回 `None`。
    pub fn add_days(self, days: i32) -> Option<Self> {
        if !self.is_valid() {
            return None;
        }
        // 先提升为 i64，使 i32::MIN/MAX 偏移同样可以安全拒绝。
        Self::from_serial(self.serial() + i64::from(days))
    }

    /// 增减月份，将原日期截到目标月份的月末。
    ///
    /// 每次以原日期直接计算：2023-01-31 加 2 月是 2023-03-31。
    /// 输入日期无效或目标月份超出支持范围时返回 `None`。
    pub fn add_months(self, months: i32) -> Option<Self> {
        if !self.is_valid() {
            return None;
        }
        let target = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(months);
        let min = i64::from(Self::MIN_YEAR) * 12;
        let max = i64::from(Self::MAX_YEAR) * 12 + 11;
        if target < min || target > max {
            return None;
        }
        let year = (target / 12) as i32;
        let month = (target % 12 + 1) as u8;
        Some(Self {
            year,
            month,
            day: self.day.min(month_length(year, month)),
        })
    }

    /// 返回星期索引：周一为 0，周日为 6。
    ///
    /// # Panics
    ///
    /// 通过公开字段构造的无效日期会触发 panic；可先调用 `is_valid` 校验。
    pub fn weekday_mon0(self) -> u8 {
        assert!(self.is_valid(), "weekday_mon0 requires a valid Date");
        // 1601-01-01 是周一，且有效日期的序号均非负。
        (self.serial() % 7) as u8
    }

    /// 返回所在月份的周一首列网格，按行排列，固定 42 格。
    ///
    /// 网格从当月 1 日所在周的周一开始，填充相邻月份；超出支持范围
    /// 的格子为 `None`。无效输入日期返回全 `None` 的网格。
    pub fn grid(self) -> [Option<Self>; 42] {
        let mut cells = [None; 42];
        let first = match self.first_of_month() {
            Some(first) => first,
            None => return cells,
        };
        let start = first.serial() - i64::from(first.weekday_mon0());
        for (index, cell) in cells.iter_mut().enumerate() {
            *cell = Self::from_serial(start + index as i64);
        }
        cells
    }

    /// 从本日到 `other` 的有符号日数；较晚的 `other` 返回正数。
    /// 任一日期无效时返回 `None`。
    pub fn days_until(self, other: Self) -> Option<i32> {
        if !self.is_valid() || !other.is_valid() {
            return None;
        }
        // 完整支持范围只有约 307 万日，差值可以精确表示为 i32。
        Some((other.serial() - self.serial()) as i32)
    }

    /// 返回所在月份的首日；无效输入返回 `None`。
    pub fn first_of_month(self) -> Option<Self> {
        if !self.is_valid() {
            return None;
        }
        Some(Self { day: 1, ..self })
    }

    /// 返回所在月份的末日；无效输入返回 `None`。
    pub fn last_of_month(self) -> Option<Self> {
        if !self.is_valid() {
            return None;
        }
        Some(Self {
            day: month_length(self.year, self.month),
            ..self
        })
    }

    // 将有效日期映射为从 1601-01-01 起、从零开始的日序号。
    const fn serial(self) -> i64 {
        let year = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = year / 400;
        let year_of_era = year % 400;
        let march_month = self.month as i64 + if self.month > 2 { -3 } else { 9 };
        let day_of_year = (153 * march_month + 2) / 5 + self.day as i64 - 1;
        let day_of_era = 365 * year_of_era + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * DAYS_PER_ERA + day_of_era - SERIAL_EPOCH
    }

    // 400 年周期的闭式逆变换；边界检查保证余下的除数和余数均取正域。
    fn from_serial(serial: i64) -> Option<Self> {
        if serial < 0 || serial > Self::MAX.serial() {
            return None;
        }
        let shifted = serial + SERIAL_EPOCH;
        let era = shifted / DAYS_PER_ERA;
        let day_of_era = shifted % DAYS_PER_ERA;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let mut year = era * 400 + year_of_era;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let march_month = (5 * day_of_year + 2) / 153;
        let day = (day_of_year - (153 * march_month + 2) / 5 + 1) as u8;
        let month = (march_month + if march_month < 10 { 3 } else { -9 }) as u8;
        year += if month <= 2 { 1 } else { 0 };
        Some(Self {
            year: year as i32,
            month,
            day,
        })
    }
}

const fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

const fn month_length(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::new(year, month, day).expect("valid test date")
    }

    // 测试基准使用按一月起算的月份表，与生产代码的三月周期算法独立。
    fn reference_month_length(year: i32, month: u8) -> u8 {
        let lengths = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        let leap = year % 400 == 0 || (year % 4 == 0 && year % 100 != 0);
        lengths[usize::from(month - 1)] + u8::from(month == 2 && leap)
    }

    fn reference_serial(value: Date) -> i64 {
        let prior_year = i64::from(value.year) - 1;
        let prior_months = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        let leap = value.year % 400 == 0 || (value.year % 4 == 0 && value.year % 100 != 0);
        prior_year * 365 + prior_year / 4 - prior_year / 100
            + prior_year / 400
            + prior_months[usize::from(value.month - 1)]
            + i64::from(value.month > 2 && leap)
            + i64::from(value.day)
            - 1
            - 584_388
    }

    #[test]
    fn date_is_copy_ordered_and_const_constructible() {
        fn requires_copy_and_ord<T: Copy + Ord>() {}
        requires_copy_and_ord::<Date>();
        const NEW_YEAR: Option<Date> = Date::new(2024, 1, 1);
        assert_eq!(NEW_YEAR, Some(date(2024, 1, 1)));
        let original = date(2024, 2, 29);
        let copied = original;
        assert_eq!(original, copied);
        let mut values = [date(2025, 1, 1), original, date(2024, 1, 31)];
        values.sort();
        assert_eq!(values, [date(2024, 1, 31), original, date(2025, 1, 1)]);
    }

    #[test]
    fn constructor_accepts_supported_endpoints() {
        assert_eq!(Date::new(1601, 1, 1), Some(Date::MIN));
        assert_eq!(Date::new(9999, 12, 31), Some(Date::MAX));
        assert!(Date::MIN.is_valid());
        assert!(Date::MAX.is_valid());
    }

    #[test]
    fn constructor_rejects_invalid_components() {
        for year in [i32::MIN, -1, 0, 1600, 10_000, i32::MAX] {
            assert_eq!(Date::new(year, 1, 1), None);
        }
        for month in [0, 13, u8::MAX] {
            assert_eq!(Date::new(2024, month, 1), None);
        }
        for day in [0, 32, u8::MAX] {
            assert_eq!(Date::new(2024, 1, day), None);
        }
        for month in [4, 6, 9, 11] {
            assert_eq!(Date::new(2024, month, 31), None);
        }
        assert_eq!(Date::new(2024, 2, 30), None);
        assert_eq!(Date::new(2023, 2, 29), None);
    }

    #[test]
    fn gregorian_leap_year_and_century_rules() {
        for year in [1604, 1704, 1996, 2000, 2024, 2400, 9600] {
            assert!(is_leap_year(year));
            assert_eq!(Date::new(year, 2, 29), Some(date(year, 2, 29)));
        }
        for year in [1601, 1700, 1800, 1900, 2001, 2100, 2200, 2300, 9900, 9999] {
            assert!(!is_leap_year(year));
            assert_eq!(Date::new(year, 2, 29), None);
        }
        for year in Date::MIN_YEAR..=Date::MAX_YEAR {
            let expected = reference_month_length(year, 2) == 29;
            assert_eq!(Date::new(year, 2, 29).is_some(), expected, "{year}");
        }
    }

    #[test]
    fn add_days_crosses_months_years_and_centuries() {
        for (from, to) in [
            (date(2023, 1, 31), date(2023, 2, 1)),
            (date(2023, 2, 28), date(2023, 3, 1)),
            (date(2024, 2, 28), date(2024, 2, 29)),
            (date(2024, 2, 29), date(2024, 3, 1)),
            (date(2023, 12, 31), date(2024, 1, 1)),
            (date(1899, 12, 31), date(1900, 1, 1)),
            (date(1900, 2, 28), date(1900, 3, 1)),
            (date(2000, 2, 28), date(2000, 2, 29)),
            (date(2000, 2, 29), date(2000, 3, 1)),
            (date(2100, 2, 28), date(2100, 3, 1)),
            (date(2399, 12, 31), date(2400, 1, 1)),
        ] {
            assert_eq!(from.add_days(1), Some(to));
            assert_eq!(to.add_days(-1), Some(from));
        }
    }

    #[test]
    fn gregorian_dates_have_no_locale_calendar_cutover() {
        assert_eq!(date(1752, 9, 2).add_days(1), Some(date(1752, 9, 3)));
        assert_eq!(date(1752, 9, 2).days_until(date(1752, 9, 14)), Some(12));
    }

    #[test]
    fn add_days_checks_boundaries_and_extreme_offsets() {
        assert_eq!(Date::MIN.add_days(-1), None);
        assert_eq!(Date::MAX.add_days(1), None);
        assert_eq!(Date::MIN.add_days(0), Some(Date::MIN));
        assert_eq!(Date::MAX.add_days(0), Some(Date::MAX));
        let span = 3_067_670;
        assert_eq!(Date::MIN.add_days(span), Some(Date::MAX));
        assert_eq!(Date::MAX.add_days(-span), Some(Date::MIN));
        assert_eq!(Date::MIN.add_days(span + 1), None);
        assert_eq!(Date::MAX.add_days(-span - 1), None);
        for value in [Date::MIN, date(2024, 2, 29), Date::MAX] {
            assert_eq!(value.add_days(i32::MIN), None);
            assert_eq!(value.add_days(i32::MAX), None);
        }
    }

    #[test]
    fn add_days_round_trips_large_signed_offsets() {
        for value in [
            Date::MIN,
            date(1700, 3, 1),
            date(1970, 1, 1),
            date(2000, 2, 29),
            date(2400, 12, 31),
            Date::MAX,
        ] {
            for offset in [
                -1_000_000, -146_097, -366, -31, -1, 0, 1, 31, 366, 146_097, 1_000_000,
            ] {
                if let Some(shifted) = value.add_days(offset) {
                    assert_eq!(shifted.add_days(-offset), Some(value));
                    assert_eq!(value.days_until(shifted), Some(offset));
                }
            }
        }
    }

    #[test]
    fn add_months_clamps_to_target_month_end() {
        for (from, offset, to) in [
            (date(2023, 1, 31), 1, date(2023, 2, 28)),
            (date(2024, 1, 31), 1, date(2024, 2, 29)),
            (date(2023, 3, 31), -1, date(2023, 2, 28)),
            (date(2024, 3, 31), -1, date(2024, 2, 29)),
            (date(2024, 3, 31), 1, date(2024, 4, 30)),
            (date(2024, 5, 31), -1, date(2024, 4, 30)),
            (date(2024, 2, 29), 12, date(2025, 2, 28)),
            (date(2024, 2, 29), -12, date(2023, 2, 28)),
            (date(2000, 2, 29), 1200, date(2100, 2, 28)),
            (date(2000, 2, 29), -1200, date(1900, 2, 28)),
        ] {
            assert_eq!(from.add_months(offset), Some(to));
        }
    }

    #[test]
    fn add_months_crosses_years_in_both_directions() {
        for (from, offset, to) in [
            (date(2023, 12, 31), 1, date(2024, 1, 31)),
            (date(2024, 1, 31), -1, date(2023, 12, 31)),
            (date(2023, 12, 15), 14, date(2025, 2, 15)),
            (date(2025, 2, 15), -14, date(2023, 12, 15)),
            (date(2024, 2, 29), 48, date(2028, 2, 29)),
        ] {
            assert_eq!(from.add_months(offset), Some(to));
            assert_eq!(to.add_months(-offset), Some(from));
        }
    }

    #[test]
    fn month_clamping_is_per_operation() {
        let jan = date(2023, 1, 31);
        assert_eq!(jan.add_months(2), Some(date(2023, 3, 31)));
        let feb = jan.add_months(1).unwrap();
        assert_eq!(feb.add_months(1), Some(date(2023, 3, 28)));
        assert_eq!(feb.add_months(-1), Some(date(2023, 1, 28)));
    }

    #[test]
    fn add_months_checks_boundaries_and_extreme_offsets() {
        assert_eq!(Date::MIN.add_months(-1), None);
        assert_eq!(Date::MAX.add_months(1), None);
        assert_eq!(Date::MIN.add_months(100_787), Some(date(9999, 12, 1)));
        assert_eq!(Date::MAX.add_months(-100_787), Some(date(1601, 1, 31)));
        assert_eq!(Date::MIN.add_months(100_788), None);
        assert_eq!(Date::MAX.add_months(-100_788), None);
        assert_eq!(date(1601, 1, 31).add_months(100_787), Some(Date::MAX));
        for value in [Date::MIN, date(2024, 2, 29), Date::MAX] {
            assert_eq!(value.add_months(0), Some(value));
            assert_eq!(value.add_months(i32::MIN), None);
            assert_eq!(value.add_months(i32::MAX), None);
        }
    }

    #[test]
    fn first_and_last_days_follow_month_and_leap_rules() {
        for (value, last_day) in [
            (Date::MIN, 31),
            (date(2023, 2, 15), 28),
            (date(2024, 2, 15), 29),
            (date(1900, 2, 15), 28),
            (date(2000, 2, 15), 29),
            (date(2024, 4, 12), 30),
            (Date::MAX, 31),
        ] {
            assert_eq!(
                value.first_of_month(),
                Some(date(value.year, value.month, 1))
            );
            assert_eq!(
                value.last_of_month(),
                Some(date(value.year, value.month, last_day))
            );
        }
    }

    #[test]
    fn days_until_is_signed_and_antisymmetric() {
        let epoch = date(1970, 1, 1);
        let millennium = date(2000, 1, 1);
        assert_eq!(epoch.days_until(millennium), Some(10_957));
        assert_eq!(millennium.days_until(epoch), Some(-10_957));
        assert_eq!(epoch.days_until(epoch), Some(0));
        assert_eq!(date(2024, 2, 28).days_until(date(2024, 3, 1)), Some(2));
        assert_eq!(Date::MIN.days_until(Date::MAX), Some(3_067_670));
        assert_eq!(Date::MAX.days_until(Date::MIN), Some(-3_067_670));
    }

    #[test]
    fn known_weekdays_use_monday_zero() {
        for (value, weekday) in [
            (Date::MIN, 0),
            (date(1900, 1, 1), 0),
            (date(1900, 3, 1), 3),
            (date(1969, 7, 20), 6),
            (date(1970, 1, 1), 3),
            (date(2000, 1, 1), 5),
            (date(2000, 2, 29), 1),
            (date(2024, 1, 1), 0),
            (date(2024, 2, 29), 3),
            (date(2025, 1, 1), 2),
            (date(2026, 12, 11), 4),
            (date(2100, 3, 1), 0),
            (Date::MAX, 4),
        ] {
            assert_eq!(value.weekday_mon0(), weekday, "{value:?}");
        }
        for weekday in 0..7 {
            assert_eq!(
                date(2024, 1, 1).add_days(weekday).unwrap().weekday_mon0(),
                weekday as u8
            );
        }
    }

    #[test]
    fn monday_first_month_has_no_unnecessary_leading_week() {
        let cells = date(2024, 1, 19).grid();
        assert_eq!(cells.len(), 42);
        assert_eq!(cells[0], Some(date(2024, 1, 1)));
        assert_eq!(cells[30], Some(date(2024, 1, 31)));
        assert_eq!(cells[31], Some(date(2024, 2, 1)));
        assert_eq!(cells[41], Some(date(2024, 2, 11)));
    }

    #[test]
    fn sunday_first_month_has_six_leading_adjacent_dates() {
        let cells = date(2024, 9, 15).grid();
        assert_eq!(cells[0], Some(date(2024, 8, 26)));
        assert_eq!(cells[5], Some(date(2024, 8, 31)));
        assert_eq!(cells[6], Some(date(2024, 9, 1)));
        assert_eq!(cells[35], Some(date(2024, 9, 30)));
        assert_eq!(cells[41], Some(date(2024, 10, 6)));
    }

    #[test]
    fn grid_always_has_six_rows_even_for_four_week_february() {
        let cells = date(2021, 2, 12).grid();
        assert_eq!(cells[0], Some(date(2021, 2, 1)));
        assert_eq!(cells[27], Some(date(2021, 2, 28)));
        assert_eq!(cells[28], Some(date(2021, 3, 1)));
        assert_eq!(cells[41], Some(date(2021, 3, 14)));
        assert_eq!(cells.chunks_exact(7).len(), 6);
    }

    #[test]
    fn thirty_one_day_sunday_month_reaches_the_sixth_row() {
        let cells = date(2026, 3, 31).grid();
        assert_eq!(cells[0], Some(date(2026, 2, 23)));
        assert_eq!(cells[6], Some(date(2026, 3, 1)));
        assert_eq!(cells[36], Some(date(2026, 3, 31)));
        assert_eq!(cells[41], Some(date(2026, 4, 5)));
    }

    #[test]
    fn grid_includes_adjacent_years() {
        let january = date(2023, 1, 1).grid();
        assert_eq!(january[0], Some(date(2022, 12, 26)));
        assert_eq!(january[6], Some(date(2023, 1, 1)));
        let december = date(2024, 12, 31).grid();
        assert_eq!(december[0], Some(date(2024, 11, 25)));
        assert_eq!(december[41], Some(date(2025, 1, 5)));
    }

    #[test]
    fn grid_clips_only_dates_outside_supported_range() {
        let first = Date::MIN.grid();
        // 支持范围首日恰为周一，因此下边界月份没有越界的前导格。
        assert_eq!(first[0], Some(Date::MIN));
        assert_eq!(first[41], Some(date(1601, 2, 11)));
        assert!(first.iter().all(Option::is_some));
        let last = Date::MAX.grid();
        assert_eq!(last[0], Some(date(9999, 11, 29)));
        assert_eq!(last[1], Some(date(9999, 11, 30)));
        assert_eq!(last[2], Some(date(9999, 12, 1)));
        assert_eq!(last[32], Some(Date::MAX));
        assert!(last[..33].iter().all(Option::is_some));
        assert!(last[33..].iter().all(Option::is_none));
        assert_eq!(Date::from_serial(-1), None);
        assert_eq!(Date::from_serial(i64::MIN), None);
        assert_eq!(Date::from_serial(i64::MAX), None);
    }

    #[test]
    fn public_invalid_fields_are_rejected_by_checked_methods() {
        for invalid in [
            Date {
                year: i32::MIN,
                month: 1,
                day: 1,
            },
            Date {
                year: i32::MAX,
                month: u8::MAX,
                day: u8::MAX,
            },
            Date {
                year: 1600,
                month: 12,
                day: 31,
            },
            Date {
                year: 10_000,
                month: 1,
                day: 1,
            },
            Date {
                year: 2024,
                month: 0,
                day: 1,
            },
            Date {
                year: 2024,
                month: 13,
                day: 1,
            },
            Date {
                year: 2024,
                month: 1,
                day: 0,
            },
            Date {
                year: 2023,
                month: 2,
                day: 29,
            },
            Date {
                year: 2024,
                month: 4,
                day: 31,
            },
        ] {
            assert!(!invalid.is_valid());
            for offset in [i32::MIN, -1, 0, 1, i32::MAX] {
                assert_eq!(invalid.add_days(offset), None);
                assert_eq!(invalid.add_months(offset), None);
            }
            assert_eq!(invalid.days_until(Date::MIN), None);
            assert_eq!(Date::MIN.days_until(invalid), None);
            assert_eq!(invalid.first_of_month(), None);
            assert_eq!(invalid.last_of_month(), None);
            assert_eq!(invalid.grid(), [None; 42]);
        }
    }

    #[test]
    #[should_panic(expected = "weekday_mon0 requires a valid Date")]
    fn invalid_weekday_is_an_explicit_precondition_failure() {
        Date {
            year: 2024,
            month: 2,
            day: 30,
        }
        .weekday_mon0();
    }

    #[test]
    fn all_supported_days_match_an_independent_gregorian_walk() {
        let mut ordinal = 0_i64;
        let mut previous: Option<Date> = None;
        for year in Date::MIN_YEAR..=Date::MAX_YEAR {
            for month in 1..=12 {
                for day in 1..=reference_month_length(year, month) {
                    let current = date(year, month, day);
                    assert_eq!(current.serial(), ordinal, "{current:?}");
                    assert_eq!(Date::from_serial(ordinal), Some(current));
                    assert_eq!(current.weekday_mon0(), (ordinal % 7) as u8);
                    if let Some(prior) = previous {
                        assert_eq!(prior.add_days(1), Some(current));
                        assert_eq!(current.add_days(-1), Some(prior));
                    }
                    previous = Some(current);
                    ordinal += 1;
                }
            }
        }
        assert_eq!(previous, Some(Date::MAX));
        assert_eq!(ordinal, 3_067_671);
        assert_eq!(Date::from_serial(ordinal), None);
    }

    #[test]
    fn an_entire_four_hundred_year_cycle_preserves_dates_and_weekdays() {
        let mut current = Date::MIN;
        for _ in 0..146_097 {
            let shifted = current.add_days(146_097).unwrap();
            assert_eq!(
                shifted,
                date(current.year + 400, current.month, current.day)
            );
            assert_eq!(shifted.weekday_mon0(), current.weekday_mon0());
            assert_eq!(shifted.add_days(-146_097), Some(current));
            assert_eq!(current.add_months(4800), Some(shifted));
            assert_eq!(shifted.add_months(-4800), Some(current));
            current = current.add_days(1).unwrap();
        }
        assert_eq!(current, date(2001, 1, 1));
    }

    #[test]
    fn every_supported_month_grid_matches_independent_ordinals() {
        let last_serial = reference_serial(Date::MAX);
        let mut month_count = 0;
        for year in Date::MIN_YEAR..=Date::MAX_YEAR {
            for month in 1..=12 {
                let first = date(year, month, 1);
                let last = date(year, month, reference_month_length(year, month));
                let cells = first.grid();
                assert_eq!(cells, last.grid());
                let first_serial = reference_serial(first);
                let start = first_serial - first_serial % 7;
                let mut in_month = 0;
                for (index, cell) in cells.iter().enumerate() {
                    let expected_serial = start + index as i64;
                    if expected_serial < 0 || expected_serial > last_serial {
                        assert_eq!(*cell, None);
                    } else {
                        let value = cell.expect("in-range grid cell");
                        assert!(value.is_valid());
                        assert_eq!(reference_serial(value), expected_serial);
                        assert_eq!(value.weekday_mon0(), (index % 7) as u8);
                        if value.year == year && value.month == month {
                            in_month += 1;
                        }
                    }
                }
                assert_eq!(in_month, usize::from(reference_month_length(year, month)));
                month_count += 1;
            }
        }
        assert_eq!(month_count, 100_788);
    }

    #[test]
    fn every_supported_month_shift_matches_reference_and_unclamped_inverse() {
        let last_month_index = (Date::MAX_YEAR - Date::MIN_YEAR) * 12 + 11;
        for year in Date::MIN_YEAR..=Date::MAX_YEAR {
            for month in 1..=12 {
                for day in [1, 28, reference_month_length(year, month)] {
                    let current = date(year, month, day);
                    for offset in [-4800, -13, -12, -1, 0, 1, 12, 13, 4800] {
                        let index = (year - Date::MIN_YEAR) * 12 + i32::from(month) - 1 + offset;
                        let expected = if index < 0 || index > last_month_index {
                            None
                        } else {
                            let target_year = Date::MIN_YEAR + index / 12;
                            let target_month = (index % 12 + 1) as u8;
                            Some(date(
                                target_year,
                                target_month,
                                day.min(reference_month_length(target_year, target_month)),
                            ))
                        };
                        let actual = current.add_months(offset);
                        assert_eq!(actual, expected);
                        if let Some(shifted) = actual {
                            if shifted.day == current.day {
                                assert_eq!(shifted.add_months(-offset), Some(current));
                            }
                        }
                    }
                }
            }
        }
    }
}
