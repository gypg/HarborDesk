//! Compact, fully offline daily Chinese almanac for 1900-01-01..2100-12-31.
//!
//! [`lookup`] returns `None` for invalid Gregorian dates and dates outside the
//! frozen source range. The embedded table preserves source ordering and only
//! reports holiday schedules explicitly present in the imported snapshot.

use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &[u8] = include_bytes!("../data/almanac.bin");
const MAGIC: &[u8; 8] = b"HARBALM1";
const DAYS: usize = 73_414;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Date {
    pub const FIRST: Self = Self {
        year: 1900,
        month: 1,
        day: 1,
    };
    pub const LAST: Self = Self {
        year: 2100,
        month: 12,
        day: 31,
    };

    pub const fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if year < 1900 || year > 2100 || month < 1 || month > 12 || day < 1 {
            return None;
        }
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let limit = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        if day > limit {
            None
        } else {
            Some(Self { year, month, day })
        }
    }

    pub const fn is_valid(self) -> bool {
        Self::new(self.year, self.month, self.day).is_some()
    }

    fn index(self) -> Option<usize> {
        if !self.is_valid() {
            return None;
        }
        let y = self.year as i64 - 1;
        let before = |year: i64| 365 * year + year / 4 - year / 100 + year / 400;
        let mut ordinal = before(y) - before(1899);
        let offsets = [0i64, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        ordinal += offsets[self.month as usize - 1] + i64::from(self.day - 1);
        if self.month > 2 && self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0) {
            ordinal += 1;
        }
        usize::try_from(ordinal).ok().filter(|&index| index < DAYS)
    }

    /// Sunday is 0, matching the imported Lume calendar implementation.
    pub fn weekday_sun0(self) -> Option<u8> {
        let index = self.index()? as i64;
        // 1900-01-01 was Monday; Sunday-based numbering is therefore (index+1)%7.
        Some(((index + 1) % 7) as u8)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Holiday {
    pub name: &'static str,
    pub work: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Directions {
    pub wealth: &'static str,
    pub joy: &'static str,
    pub fortune: &'static str,
    pub yang_noble: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Day {
    pub date: Date,
    /// Display label (festival, solar term, lunar month or lunar day).
    pub label: &'static str,
    pub lunar_date: &'static str,
    pub festivals: Vec<&'static str>,
    pub solar_term: Option<&'static str>,
    pub holiday: Option<Holiday>,
    pub ganzhi_year: &'static str,
    pub ganzhi_month: &'static str,
    pub ganzhi_day: &'static str,
    /// Sunday=0 through Saturday=6.
    pub weekday: u8,
    pub yi: Vec<&'static str>,
    pub ji: Vec<&'static str>,
    pub directions: Directions,
}

#[derive(Clone, Copy)]
struct Section {
    offset: usize,
    count: usize,
    width: usize,
}
struct Data {
    sections: HashMap<u16, Section>,
}

impl Data {
    fn embedded() -> Self {
        assert!(
            TABLE.len() >= 16 && &TABLE[..8] == MAGIC,
            "invalid embedded almanac header"
        );
        assert_eq!(u16_at(TABLE, 8), 1, "unsupported embedded almanac format");
        let count = usize::from(u16_at(TABLE, 10));
        assert_eq!(
            u32_at(TABLE, 12) as usize,
            DAYS,
            "unexpected embedded day count"
        );
        let directory_end = 16 + count * 12;
        assert!(
            directory_end <= TABLE.len(),
            "truncated embedded almanac directory"
        );
        let mut sections = HashMap::new();
        let mut payload = directory_end;
        for index in 0..count {
            let row = 16 + index * 12;
            let id = u16_at(TABLE, row);
            let width = usize::from(u16_at(TABLE, row + 2));
            let entries = u32_at(TABLE, row + 4) as usize;
            let bytes = u32_at(TABLE, row + 8) as usize;
            assert!(
                width != 0 && entries.checked_mul(width) == Some(bytes),
                "invalid almanac section length"
            );
            let end = payload.checked_add(bytes).expect("almanac offset overflow");
            assert!(end <= TABLE.len(), "truncated embedded almanac section");
            assert!(
                sections
                    .insert(
                        id,
                        Section {
                            offset: payload,
                            count: entries,
                            width
                        }
                    )
                    .is_none(),
                "duplicate almanac section"
            );
            payload = end;
        }
        assert_eq!(
            payload,
            TABLE.len(),
            "unclaimed bytes in embedded almanac table"
        );
        let data = Self { sections };
        for id in 1..=15 {
            data.section(id);
        }
        data
    }

    fn section(&self, id: u16) -> Section {
        *self.sections.get(&id).expect("missing almanac section")
    }
    fn u16(&self, id: u16, row: usize, column: usize) -> u16 {
        let s = self.section(id);
        assert!(
            row < s.count && (column + 1) * 2 <= s.width,
            "almanac u16 index out of range"
        );
        u16_at(TABLE, s.offset + row * s.width + column * 2)
    }
    fn u8(&self, id: u16, row: usize, column: usize) -> u8 {
        let s = self.section(id);
        assert!(
            row < s.count && column < s.width,
            "almanac u8 index out of range"
        );
        TABLE[s.offset + row * s.width + column]
    }
    fn u32(&self, id: u16, row: usize, column: usize) -> u32 {
        let s = self.section(id);
        assert!(
            row < s.count && (column + 1) * 4 <= s.width,
            "almanac u32 index out of range"
        );
        u32_at(TABLE, s.offset + row * s.width + column * 4)
    }
    fn text(&self, index: usize) -> &'static str {
        let offsets = self.section(2);
        assert!(index < offsets.count, "almanac string ID out of range");
        let start = u32_at(TABLE, offsets.offset + index * offsets.width) as usize;
        let pool = self.section(1);
        let bytes = &TABLE[pool.offset..pool.offset + pool.count];
        let tail = bytes.get(start..).expect("bad almanac string offset");
        let end = tail
            .iter()
            .position(|&byte| byte == 0)
            .expect("unterminated almanac string");
        std::str::from_utf8(&tail[..end]).expect("invalid UTF-8 almanac string")
    }
    fn list(&self, span_section: u16, span_id: usize, item_section: u16) -> Vec<&'static str> {
        let (offset, count) = if span_section == 5 {
            (
                self.u16(span_section, span_id, 0) as usize,
                self.u16(span_section, span_id, 1) as usize,
            )
        } else {
            (
                self.u32(span_section, span_id, 0) as usize,
                self.u32(span_section, span_id, 1) as usize,
            )
        };
        let items = self.section(item_section);
        assert!(
            offset
                .checked_add(count)
                .is_some_and(|end| end <= items.count),
            "almanac list span out of range"
        );
        (offset..offset + count)
            .map(|row| self.text(self.u16(item_section, row, 0) as usize))
            .collect()
    }
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(
        bytes[offset..offset + 2]
            .try_into()
            .expect("short embedded u16"),
    )
}
fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("short embedded u32"),
    )
}

static DATA: OnceLock<Data> = OnceLock::new();
fn data() -> &'static Data {
    DATA.get_or_init(Data::embedded)
}

pub fn lunar_date(date: Date) -> Option<&'static str> {
    let index = date.index()?;
    let data = data();
    let detail = data.u16(3, index, 0) as usize;
    Some(data.text(data.u16(4, detail, 1) as usize))
}

/// Return the immutable original-source almanac record for a supported day.
/// Invalid dates and Gregorian days outside 1900-01-01..2100-12-31 return `None`.
pub fn lookup(date: Date) -> Option<Day> {
    let index = date.index()?;
    let data = data();
    let lunar_detail = data.u16(3, index, 0) as usize;
    let label = data.text(data.u16(4, lunar_detail, 0) as usize);
    let lunar_date = data.text(data.u16(4, lunar_detail, 1) as usize);
    let festival_list = data.u16(4, lunar_detail, 2) as usize;
    let term = data.text(data.u16(4, lunar_detail, 3) as usize);
    let holiday_id = data.u16(4, lunar_detail, 4) as usize;
    let festivals = data.list(5, festival_list, 6);
    let holiday = if holiday_id == 0 {
        None
    } else {
        let name = data.text(data.u16(7, holiday_id, 0) as usize);
        Some(Holiday {
            name,
            work: data.u16(7, holiday_id, 1) != 0,
        })
    };
    let year_cycle = data.u8(8, index, 0) as usize;
    let month_cycle = data.u8(8, index, 1) as usize;
    let day_cycle = data.u8(8, index, 2) as usize;
    let cycles = [
        data.text(data.u16(14, year_cycle, 0) as usize),
        data.text(data.u16(15, month_cycle, 0) as usize),
        data.text(data.u16(15, day_cycle, 0) as usize),
    ];
    let dayspan = data.u16(11, index, 0) as usize;
    let nightspan = data.u16(11, index, 1) as usize;
    let (yi_offset, yi_count) = (
        data.u32(9, dayspan, 0) as usize,
        data.u32(9, dayspan, 1) as usize,
    );
    let (ji_offset, ji_count) = (
        data.u32(9, nightspan, 0) as usize,
        data.u32(9, nightspan, 1) as usize,
    );
    let activities = |offset: usize, count: usize| -> Vec<&'static str> {
        let items = data.section(10);
        assert!(
            offset
                .checked_add(count)
                .is_some_and(|end| end <= items.count),
            "activity span outside table"
        );
        (offset..offset + count)
            .map(|row| data.text(data.u16(10, row, 0) as usize))
            .collect()
    };
    let stem = cycles[2].chars().next().expect("empty ganzhi day");
    let stem_id = (0..data.section(12).count)
        .find(|&row| data.text(data.u16(12, row, 0) as usize).starts_with(stem));
    let row = stem_id.expect("missing day-stem direction");
    let directions = Directions {
        wealth: data.text(data.u16(13, row, 0) as usize),
        joy: data.text(data.u16(13, row, 1) as usize),
        fortune: data.text(data.u16(13, row, 2) as usize),
        yang_noble: data.text(data.u16(13, row, 3) as usize),
    };
    Some(Day {
        date,
        label,
        lunar_date,
        festivals,
        solar_term: if term.is_empty() { None } else { Some(term) },
        holiday,
        ganzhi_year: cycles[0],
        ganzhi_month: cycles[1],
        ganzhi_day: cycles[2],
        weekday: date.weekday_sun0()?,
        yi: activities(yi_offset, yi_count),
        ji: activities(ji_offset, ji_count),
        directions,
    })
}

/// Number of days covered by the embedded snapshot.
pub const fn day_count() -> usize {
    DAYS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_leap_days_and_invalid_dates() {
        assert_eq!(lookup(Date::FIRST).unwrap().lunar_date, "腊月初一");
        let last = lookup(Date::LAST).unwrap();
        assert_eq!(last.lunar_date, "腊月初一");
        assert!(Date::new(2024, 2, 29).is_some());
        assert!(Date::new(2100, 2, 29).is_none());
        assert!(Date::new(1899, 12, 31).is_none());
        assert!(Date::new(2101, 1, 1).is_none());
        let invalid = Date {
            year: 2026,
            month: 2,
            day: 30,
        };
        assert!(lookup(invalid).is_none());
        assert!(lunar_date(invalid).is_none());
        assert!(Date::new(1900, 1, 1).unwrap().weekday_sun0() == Some(1));
    }

    #[test]
    fn selected_source_semantics() {
        let spring = lookup(Date::new(2026, 2, 17).unwrap()).unwrap();
        assert_eq!(spring.label, "春节");
        assert_eq!(spring.lunar_date, "正月初一");
        assert_eq!(spring.festivals, ["春节"]);
        let qingming = lookup(Date::new(2026, 4, 5).unwrap()).unwrap();
        assert_eq!(qingming.solar_term, Some("清明"));
        let makeup = lookup(Date::new(2026, 2, 14).unwrap()).unwrap();
        assert_eq!(
            makeup.holiday,
            Some(Holiday {
                name: "春节",
                work: true
            })
        );
        assert_eq!(
            lookup(Date::new(2099, 1, 1).unwrap()).unwrap().holiday,
            None
        );
    }

    #[test]
    fn complete_date_table_is_addressable() {
        let mut count = 0;
        let mut date = Date::FIRST;
        loop {
            let item = lookup(date).expect("each supported date must resolve");
            assert!(!item.lunar_date.is_empty());
            assert_eq!(lunar_date(date), Some(item.lunar_date), "{date:?}");
            assert!((0..=6).contains(&item.weekday));
            count += 1;
            if date == Date::LAST {
                break;
            }
            let index = date.index().unwrap() + 1;
            date = date_from_supported_index(index).expect("next date inside source range");
        }
        assert_eq!(count, DAYS);
    }

    fn date_from_supported_index(index: usize) -> Option<Date> {
        if index >= DAYS {
            return None;
        }
        let mut year = 1900;
        let mut remaining = index;
        loop {
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            let year_len = if leap { 366 } else { 365 };
            if remaining < year_len {
                break;
            }
            remaining -= year_len;
            year += 1;
        }
        for month in 1..=12 {
            let days = match month {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
                _ => 28,
            };
            if remaining < days {
                return Date::new(year, month, remaining as u8 + 1);
            }
            remaining -= days;
        }
        None
    }
}
