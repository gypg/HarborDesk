use harbor_almanac_core::{lookup, Date};
use std::fmt::Write as _;
use std::io::{BufWriter, Write};

fn quote(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch <= '\u{1f}' => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn array(values: &[&str], out: &mut String) {
    out.push('[');
    for (i, value) in values.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        quote(value, out);
    }
    out.push(']');
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: almanac-dump <output.jsonl>")?;
    if std::env::args_os().len() != 2 {
        return Err("usage: almanac-dump <output.jsonl>".into());
    }
    let file = std::fs::File::create(path)?;
    let mut out = BufWriter::new(file);
    let mut date = Date::FIRST;
    loop {
        let day = lookup(date).expect("complete supported date range");
        let mut line = String::with_capacity(512);
        write!(
            line,
            "{{\"date\":\"{:04}-{:02}-{:02}\",\"label\":",
            date.year, date.month, date.day
        )?;
        quote(day.label, &mut line);
        line.push_str(",\"lunarDate\":");
        quote(day.lunar_date, &mut line);
        line.push_str(",\"festivals\":");
        array(&day.festivals, &mut line);
        line.push_str(",\"solarTerm\":");
        if let Some(term) = day.solar_term {
            quote(term, &mut line);
        } else {
            line.push_str("null");
        }
        line.push_str(",\"holiday\":");
        if let Some(holiday) = day.holiday {
            line.push_str("{\"name\":");
            quote(holiday.name, &mut line);
            write!(line, ",\"work\":{}}}", holiday.work)?;
        } else {
            line.push_str("null");
        }
        line.push_str(",\"ganzhiYear\":");
        quote(day.ganzhi_year, &mut line);
        line.push_str(",\"ganzhiMonth\":");
        quote(day.ganzhi_month, &mut line);
        line.push_str(",\"ganzhiDay\":");
        quote(day.ganzhi_day, &mut line);
        write!(line, ",\"weekday\":{},\"yi\":", day.weekday)?;
        array(&day.yi, &mut line);
        line.push_str(",\"ji\":");
        array(&day.ji, &mut line);
        line.push_str(",\"directions\":{\"wealth\":");
        quote(day.directions.wealth, &mut line);
        line.push_str(",\"joy\":");
        quote(day.directions.joy, &mut line);
        line.push_str(",\"fortune\":");
        quote(day.directions.fortune, &mut line);
        line.push_str(",\"yangNoble\":");
        quote(day.directions.yang_noble, &mut line);
        line.push_str("}}\n");
        out.write_all(line.as_bytes())?;
        if date == Date::LAST {
            break;
        }
        let next_index = date_index(date) + 1;
        date = date_from_index(next_index).expect("date range endpoint checked");
    }
    out.flush()?;
    eprintln!(
        "ALMANAC_DUMP_PASS: {} dates",
        harbor_almanac_core::day_count()
    );
    Ok(())
}

fn date_index(date: Date) -> usize {
    let y = date.year as i64 - 1;
    let before = |year: i64| 365 * year + year / 4 - year / 100 + year / 400;
    let mut ordinal = before(y) - before(1899);
    const OFFSETS: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    ordinal += OFFSETS[date.month as usize - 1] + i64::from(date.day - 1);
    if date.month > 2 && date.year % 4 == 0 && (date.year % 100 != 0 || date.year % 400 == 0) {
        ordinal += 1;
    }
    ordinal as usize
}

fn date_from_index(mut index: usize) -> Option<Date> {
    if index >= harbor_almanac_core::day_count() {
        return None;
    }
    let mut year = 1900;
    loop {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let n = if leap { 366 } else { 365 };
        if index < n {
            break;
        }
        index -= n;
        year += 1;
    }
    for month in 1..=12 {
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
            _ => 28,
        };
        if index < days {
            return Date::new(year, month, index as u8 + 1);
        }
        index -= days;
    }
    None
}
