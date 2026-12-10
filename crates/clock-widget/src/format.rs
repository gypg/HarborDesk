//! Pure text formatting. Kept free of Win32 so it can be tested with synthetic UTC.

/// Matches `ClockRules.Display` timer formatting: `ceil(seconds)` is split into
/// `HH:MM:SS`, and the hour field is `floor(ceil(seconds) / 3600)`.
/// This intentionally keeps the original rounding boundary: 7199.2 s becomes
/// `02:00:00`, not `01:59:60`.
pub fn format_duration_ms(ms: i64) -> String {
    let ms = ms.max(0);
    let seconds = (ms as f64 / 1000.0).ceil();
    let total = seconds as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}")
}

pub fn format_clock(hour: u16, minute: u16, second: u16) -> String {
    format!("{hour:02}:{minute:02}:{second:02}")
}

pub fn format_date(year: u16, month: u16, day: u16) -> String {
    format!(
        "{year:04}年{month:02}月{day:02}日 {}",
        weekday_cn(year, month, day)
    )
}

/// Sakamoto weekday: 0 = Sunday, 6 = Saturday.
pub fn weekday_index(year: u16, month: u16, day: u16) -> u32 {
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 {
        year as i32 - 1
    } else {
        year as i32
    };
    let m = month.clamp(1, 12) as usize - 1;
    let value = y + y / 4 - y / 100 + y / 400 + OFFSETS[m] + day as i32;
    value.rem_euclid(7) as u32
}

pub fn weekday_cn(year: u16, month: u16, day: u16) -> &'static str {
    const NAMES: [&str; 7] = [
        "星期日",
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
    ];
    NAMES[weekday_index(year, month, day) as usize]
}

pub fn self_check() -> Result<(), String> {
    check(format_duration_ms(0) == "00:00:00", "零时长格式")?;
    check(format_duration_ms(1) == "00:00:01", "毫秒向上取整")?;
    check(format_duration_ms(3_600_000) == "01:00:00", "整小时格式")?;
    check(
        format_duration_ms(7_199_200) == "02:00:00",
        "原实现舍入边界",
    )?;
    check(format_clock(9, 5, 7) == "09:05:07", "时钟补零")?;
    check(
        format_date(2026, 12, 9) == "2026年12月09日 星期三",
        "合成日期与星期",
    )?;
    Ok(())
}

fn check(ok: bool, what: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("格式自检失败：{what}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_matches_original_rounding() {
        assert_eq!(format_duration_ms(0), "00:00:00");
        assert_eq!(format_duration_ms(999), "00:00:01");
        assert_eq!(format_duration_ms(1000), "00:00:01");
        assert_eq!(format_duration_ms(1001), "00:00:02");
        assert_eq!(format_duration_ms(3_661_000), "01:01:01");
        assert_eq!(format_duration_ms(7_199_200), "02:00:00");
    }

    #[test]
    fn date_and_weekday_are_stable() {
        assert_eq!(format_clock(0, 0, 0), "00:00:00");
        assert_eq!(format_date(2026, 12, 9), "2026年12月09日 星期三");
        assert_eq!(format_date(2024, 2, 29), "2024年02月29日 星期四");
    }
}
