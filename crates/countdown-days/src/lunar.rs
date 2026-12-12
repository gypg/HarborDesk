//! Read only the lunar-date column of the existing almanac-core snapshot.
//! Keeping this adapter local avoids changing workspace dependencies or the
//! frozen table. Sections 1..4 use the HARBALM1 format in almanac-core/src/lib.rs.
use harbor_calendar_widget::Date;
use std::sync::OnceLock;

const TABLE: &[u8] = include_bytes!("../../almanac-core/data/almanac.bin");
const FIRST: Date = Date {
    year: 1900,
    month: 1,
    day: 1,
};
const LAST: Date = Date {
    year: 2100,
    month: 12,
    day: 31,
};
const DAYS: usize = 73_414;

#[derive(Clone, Copy, Default)]
struct Section {
    offset: usize,
    count: usize,
    width: usize,
}
struct LunarTable {
    sections: [Section; 4],
}

fn u16_at(offset: usize) -> Result<usize, String> {
    let bytes = TABLE.get(offset..offset + 2).ok_or("农历表字段截断")?;
    Ok(u16::from_le_bytes(bytes.try_into().unwrap()) as usize)
}
fn u32_at(offset: usize) -> Result<usize, String> {
    let bytes = TABLE.get(offset..offset + 4).ok_or("农历表字段截断")?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
}
impl LunarTable {
    fn open() -> Result<Self, String> {
        if TABLE.get(..8) != Some(b"HARBALM1") || u16_at(8)? != 1 || u32_at(12)? != DAYS {
            return Err("农历离线表格式不受支持".into());
        }
        let count = u16_at(10)?;
        let mut offset = 16 + count * 12;
        let mut sections = [Section::default(); 4];
        for i in 0..count {
            let row = 16 + i * 12;
            let id = u16_at(row)?;
            let width = u16_at(row + 2)?;
            let entries = u32_at(row + 4)?;
            let bytes = u32_at(row + 8)?;
            if width == 0
                || entries.checked_mul(width) != Some(bytes)
                || offset
                    .checked_add(bytes)
                    .is_none_or(|end| end > TABLE.len())
            {
                return Err("农历离线表分区无效".into());
            }
            if (1..=4).contains(&id) {
                if sections[id - 1].width != 0 {
                    return Err("农历表分区重复".into());
                }
                sections[id - 1] = Section {
                    offset,
                    count: entries,
                    width,
                };
            }
            offset += bytes;
        }
        if offset != TABLE.len()
            || sections[0].width != 1
            || sections[1].width != 4
            || sections[2].width != 2
            || sections[2].count != DAYS
            || sections[3].width < 4
        {
            return Err("农历离线表必要分区无效".into());
        }
        Ok(Self { sections })
    }
    fn label(&self, index: usize) -> Result<&'static str, String> {
        let [pool, strings, days, details] = self.sections;
        if index >= days.count {
            return Err("农历日期超出离线表".into());
        }
        let detail = u16_at(days.offset + index * days.width)?;
        if detail >= details.count {
            return Err("农历表明细索引无效".into());
        }
        let text = u16_at(details.offset + detail * details.width + 2)?;
        if text >= strings.count {
            return Err("农历表文本索引无效".into());
        }
        let start = u32_at(strings.offset + text * strings.width)?;
        if start >= pool.count {
            return Err("农历表文本偏移无效".into());
        }
        let tail = &TABLE[pool.offset + start..pool.offset + pool.count];
        let end = tail
            .iter()
            .position(|&b| b == 0)
            .ok_or("农历文本缺少结尾")?;
        std::str::from_utf8(&tail[..end]).map_err(|_| "农历文本编码无效".into())
    }
}
static LUNAR: OnceLock<Result<LunarTable, String>> = OnceLock::new();

pub(crate) fn lunar_date(date: Date) -> Result<&'static str, String> {
    if !date.is_valid() || !(FIRST..=LAST).contains(&date) {
        return Err("农历节日支持 1900-01-01 至 2100-12-31 的离线日期".into());
    }
    let index = FIRST.days_until(date).unwrap() as usize;
    LUNAR
        .get_or_init(LunarTable::open)
        .as_ref()
        .map_err(Clone::clone)?
        .label(index)
}

/// Match the full non-leap lunar date, exactly as Lume's countdown does.
pub(crate) fn next(today: Date, label: &str) -> Result<Date, String> {
    lunar_date(today)?;
    for offset in 0..400 {
        let date = today.add_days(offset).ok_or("农历节日日期溢出")?;
        if date > LAST {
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
    fn d(y: i32, m: u8, day: u8) -> Date {
        Date::new(y, m, day).unwrap()
    }
    #[test]
    fn conversion_endpoints_and_new_year_transition_are_exact() {
        for (date, expected) in [
            (d(1900, 1, 1), "腊月初一"),
            (d(1900, 1, 30), "腊月三十"),
            (d(1900, 1, 31), "正月初一"),
            (d(2024, 2, 9), "腊月三十"),
            (d(2024, 2, 10), "正月初一"),
            (d(2026, 2, 17), "正月初一"),
            (d(2100, 12, 31), "腊月初一"),
        ] {
            assert_eq!(lunar_date(date).unwrap(), expected, "{date:?}");
        }
        assert!(lunar_date(d(1899, 12, 31)).is_err());
        assert!(lunar_date(d(2101, 1, 1)).is_err());
        assert!(next(d(2100, 12, 31), "正月初一").is_err());
        assert_eq!(next(d(1900, 1, 1), "正月初一").unwrap(), d(1900, 1, 31));
    }
    #[test]
    fn leap_month_is_not_a_second_festival() {
        // 2009 has an intercalary fifth month: 2009-06-27 is NOT Dragon Boat.
        assert_eq!(lunar_date(d(2009, 6, 27)).unwrap(), "闰五月初五");
        assert_eq!(next(d(2009, 5, 28), "五月初五").unwrap(), d(2009, 5, 28));
        assert_eq!(next(d(2009, 5, 29), "五月初五").unwrap(), d(2010, 6, 16));
    }
}
