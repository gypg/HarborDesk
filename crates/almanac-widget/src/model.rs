//! Pure date parsing and faithful presentation of almanac-core source fields.

use harbor_almanac_core::{lookup, Date, Day, Holiday};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateError {
    Format,
    Invalid,
    OutsideRange,
}

pub fn parse_date(input: &str) -> Result<Date, DateError> {
    let bytes = input.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..].iter().all(u8::is_ascii_digit)
    {
        return Err(DateError::Format);
    }
    let digits = |range: std::ops::Range<usize>| -> Result<u32, DateError> {
        bytes[range].iter().try_fold(0u32, |value, byte| {
            value
                .checked_mul(10)
                .and_then(|value| value.checked_add(u32::from(byte - b'0')))
                .ok_or(DateError::Format)
        })
    };
    let year = digits(0..4)? as i32;
    let month = digits(5..7)? as u8;
    let day = digits(8..10)? as u8;
    if !(Date::FIRST.year..=Date::LAST.year).contains(&year) {
        return Err(DateError::OutsideRange);
    }
    Date::new(year, month, day).ok_or(DateError::Invalid)
}

pub fn format_date(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

pub fn shift_date(date: Date, delta: i8) -> Option<Date> {
    if !matches!(delta, -1 | 1) {
        return None;
    }
    if delta < 0 {
        if date == Date::FIRST {
            return None;
        }
        if date.day > 1 {
            return Date::new(date.year, date.month, date.day - 1);
        }
        let (year, month) = if date.month == 1 {
            (date.year - 1, 12)
        } else {
            (date.year, date.month - 1)
        };
        return Date::new(year, month, days_in_month(year, month));
    }
    if date == Date::LAST {
        return None;
    }
    if date.day < days_in_month(date.year, date.month) {
        return Date::new(date.year, date.month, date.day + 1);
    }
    let (year, month) = if date.month == 12 {
        (date.year + 1, 1)
    } else {
        (date.year, date.month + 1)
    };
    Date::new(year, month, 1)
}

const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

pub fn weekday_label(sunday_zero: u8) -> &'static str {
    [
        "星期日",
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
    ]
    .get(sunday_zero as usize)
    .copied()
    .unwrap_or("星期未知")
}

pub fn join_source_items(items: &[&str]) -> String {
    if items.is_empty() {
        "无".into()
    } else {
        items.join("、")
    }
}

pub fn holiday_description(holiday: Option<Holiday>) -> String {
    holiday.map_or_else(
        || "未收录放假安排".to_owned(),
        |holiday| {
            format!(
                "{}（{}）",
                holiday.name,
                if holiday.work {
                    "调休工作日"
                } else {
                    "放假"
                }
            )
        },
    )
}

pub fn details(day: &Day) -> String {
    let term = day.solar_term.unwrap_or("无");
    let festivals = join_source_items(&day.festivals);
    let holiday = holiday_description(day.holiday);
    format!(
        "节气：{term}\r\n节日（原始顺序）：{festivals}\r\n节假日安排：{holiday}\r\n\r\n干支：{}　{}月　{}日\r\n\r\n宜（原始顺序）：\r\n{}\r\n\r\n忌（原始顺序）：\r\n{}\r\n\r\n方位：\r\n财神：{}\r\n喜神：{}\r\n福神：{}\r\n阳贵人：{}",
        day.ganzhi_year,
        day.ganzhi_month,
        day.ganzhi_day,
        join_source_items(&day.yi),
        join_source_items(&day.ji),
        day.directions.wealth,
        day.directions.joy,
        day.directions.fortune,
        day.directions.yang_noble,
    )
}

pub fn lookup_date(date: Date) -> Option<Day> {
    lookup(date)
}

pub fn self_check() -> Result<(), String> {
    let check = |valid: bool, what: &str| {
        if valid {
            Ok(())
        } else {
            Err(format!("黄历日期自检失败：{what}"))
        }
    };
    check(
        parse_date("2026-02-17") == Date::new(2026, 2, 17).ok_or(DateError::Invalid),
        "可解析 YYYY-MM-DD",
    )?;
    check(
        parse_date("2024-2-29") == Err(DateError::Format),
        "严格日期格式",
    )?;
    check(
        parse_date("2026-02-30") == Err(DateError::Invalid),
        "无效公历日期",
    )?;
    check(
        parse_date("1899-12-31") == Err(DateError::OutsideRange)
            && parse_date("2101-01-01") == Err(DateError::OutsideRange),
        "数据年份范围",
    )?;
    let spring = lookup_date(Date::new(2026, 2, 17).unwrap()).ok_or("春节数据缺失")?;
    check(spring.lunar_date == "正月初一", "农历显示字段")?;
    check(spring.festivals == ["春节"], "原始节日记录")?;
    let result = details(&spring);
    check(result.contains("宜（原始顺序）："), "宜忌明细标题")?;
    check(result.contains("方位："), "方位明细")?;
    check(
        result.contains(&format!("干支：{}　", spring.ganzhi_year))
            && !result.contains(&format!("{}年", spring.ganzhi_year)),
        "干支年原样展示、不重复追加年",
    )?;
    check(
        holiday_description(None) == "未收录放假安排",
        "未收录假日安排明确标注",
    )?;
    check(
        join_source_items(&["祭祀", "祈福", "求嗣"]) == "祭祀、祈福、求嗣",
        "列表原始顺序",
    )?;
    check(
        shift_date(Date::new(2024, 2, 28).unwrap(), 1) == Date::new(2024, 2, 29)
            && shift_date(Date::new(2024, 2, 29).unwrap(), 1) == Date::new(2024, 3, 1),
        "闰日导航",
    )?;
    check(
        shift_date(Date::FIRST, -1).is_none() && shift_date(Date::LAST, 1).is_none(),
        "首尾日期边界",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_input_and_data_range_are_distinct() {
        assert_eq!(
            parse_date("2026-12-11"),
            Date::new(2026, 12, 11).ok_or(DateError::Invalid)
        );
        assert_eq!(parse_date("2026-2-11"), Err(DateError::Format));
        assert_eq!(parse_date("黄历黄历黄历a"), Err(DateError::Format));
        assert_eq!(parse_date("2026-02-29"), Err(DateError::Invalid));
        assert_eq!(parse_date("1899-12-31"), Err(DateError::OutsideRange));
        assert_eq!(parse_date("2101-01-01"), Err(DateError::OutsideRange));
    }

    #[test]
    fn previous_next_cross_month_leap_year_and_supported_endpoints() {
        assert_eq!(
            shift_date(Date::new(2024, 2, 28).unwrap(), 1),
            Date::new(2024, 2, 29)
        );
        assert_eq!(
            shift_date(Date::new(2024, 2, 29).unwrap(), 1),
            Date::new(2024, 3, 1)
        );
        assert_eq!(
            shift_date(Date::new(2025, 3, 1).unwrap(), -1),
            Date::new(2025, 2, 28)
        );
        assert_eq!(shift_date(Date::FIRST, -1), None);
        assert_eq!(shift_date(Date::LAST, 1), None);
        assert_eq!(shift_date(Date::FIRST, 0), None);
    }

    #[test]
    fn original_activity_order_and_source_records_are_visible() {
        let day = lookup_date(Date::new(2026, 2, 17).unwrap()).unwrap();
        assert_eq!(day.lunar_date, "正月初一");
        assert_eq!(day.festivals, ["春节"]);
        let text = details(&day);
        assert!(text.contains("节日（原始顺序）：春节"));
        assert!(text.contains("宜（原始顺序）："));
        assert!(text.contains("忌（原始顺序）："));
        assert!(text.contains("财神："));
    }

    #[test]
    fn source_year_label_is_not_given_a_duplicate_year_suffix() {
        let day = lookup_date(Date::new(2026, 2, 17).unwrap()).unwrap();
        assert_eq!(day.ganzhi_year, "丙午年(马)");
        let text = details(&day);
        assert!(text.contains("干支：丙午年(马)　"));
        assert!(!text.contains("丙午年(马)年"));
    }

    #[test]
    fn missing_holiday_schedule_is_not_presented_as_no_schedule_or_workday() {
        assert_eq!(holiday_description(None), "未收录放假安排");
        let mut date = Date::FIRST;
        while let Some(day) = lookup_date(date) {
            if day.holiday.is_none() {
                let text = details(&day);
                assert!(text.contains("节假日安排：未收录放假安排"));
                assert!(!text.contains("节假日安排：无"));
                assert!(!text.contains("确定上班"));
                return;
            }
            let Some(next) = shift_date(date, 1) else {
                break;
            };
            date = next;
        }
        panic!("source data should include days without a holiday schedule");
    }
}
