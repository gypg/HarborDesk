use harbor_calendar_widget::Date;

pub const MAX_EVENTS: usize = 128;
pub const MAX_TITLE_CHARS: usize = 120;

/// One user-created event. IDs are stable within the sidecar and are never
/// reused after deletion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub id: u64,
    pub title: String,
    pub date: Date,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateStatus {
    Remaining(i32),
    Today,
    Passed(i32),
}

impl DateStatus {
    pub fn label(self) -> String {
        match self {
            Self::Remaining(days) => format!("还剩 {days} 天"),
            Self::Today => "今天".to_owned(),
            Self::Passed(days) => format!("已过 {days} 天"),
        }
    }
}

impl Event {
    pub fn status(&self, today: Date) -> Result<DateStatus, String> {
        let days = today
            .days_until(self.date)
            .ok_or_else(|| "事件或本地日期不在支持范围内".to_owned())?;
        Ok(match days.cmp(&0) {
            std::cmp::Ordering::Greater => DateStatus::Remaining(days),
            std::cmp::Ordering::Equal => DateStatus::Today,
            std::cmp::Ordering::Less => DateStatus::Passed(days.unsigned_abs() as i32),
        })
    }

    pub fn display(&self, today: Date) -> Result<String, String> {
        Ok(format!(
            "{} · {} · {}",
            self.title,
            format_date(self.date),
            self.status(today)?.label()
        ))
    }
}

/// Complete persisted state, including the next monotonic event ID and the
/// last normal window position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Document {
    pub next_id: u64,
    pub events: Vec<Event>,
    pub position: Option<(i32, i32)>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            next_id: 1,
            events: Vec::new(),
            position: None,
        }
    }
}

impl Document {
    pub fn add(&mut self, title: &str, date: Date) -> Result<u64, String> {
        validate_title(title)?;
        if !date.is_valid() {
            return Err("事件日期无效".to_owned());
        }
        if self.events.len() >= MAX_EVENTS {
            return Err(format!("最多保存 {MAX_EVENTS} 条倒数日事件"));
        }
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| "事件编号已耗尽".to_owned())?;
        self.events.push(Event {
            id,
            title: title.trim().to_owned(),
            date,
        });
        Ok(id)
    }

    pub fn edit(&mut self, id: u64, title: &str, date: Date) -> Result<(), String> {
        validate_title(title)?;
        if !date.is_valid() {
            return Err("事件日期无效".to_owned());
        }
        let event = self
            .events
            .iter_mut()
            .find(|event| event.id == id)
            .ok_or_else(|| "所选事件不存在".to_owned())?;
        event.title = title.trim().to_owned();
        event.date = date;
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> Result<(), String> {
        let index = self
            .events
            .iter()
            .position(|event| event.id == id)
            .ok_or_else(|| "所选事件不存在".to_owned())?;
        self.events.remove(index);
        Ok(())
    }

    pub fn event(&self, id: u64) -> Option<&Event> {
        self.events.iter().find(|event| event.id == id)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.next_id == 0 || self.events.len() > MAX_EVENTS {
            return Err("倒数日配置的编号或事件数量无效".to_owned());
        }
        let mut ids = std::collections::HashSet::with_capacity(self.events.len());
        for event in &self.events {
            if event.id == 0 || event.id >= self.next_id || !ids.insert(event.id) {
                return Err("倒数日配置包含重复或越界事件编号".to_owned());
            }
            validate_title(&event.title)?;
            if !event.date.is_valid() {
                return Err("倒数日配置包含无效日期".to_owned());
            }
        }
        Ok(())
    }
}

pub fn validate_title(title: &str) -> Result<(), String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err("事件标题不能为空".to_owned());
    }
    if trimmed.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("事件标题不能超过 {MAX_TITLE_CHARS} 个字符"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err("事件标题不能包含控制字符".to_owned());
    }
    Ok(())
}

/// Parse exactly `YYYY-MM-DD`, including Gregorian leap-day validation.
pub fn parse_date(value: &str) -> Result<Date, String> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err("日期必须使用 YYYY-MM-DD 格式".to_owned());
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return Err("日期必须使用 YYYY-MM-DD 格式".to_owned());
    }
    let year = value[0..4]
        .parse::<i32>()
        .map_err(|_| "日期年份无效".to_owned())?;
    let month = value[5..7]
        .parse::<u8>()
        .map_err(|_| "日期月份无效".to_owned())?;
    let day = value[8..10]
        .parse::<u8>()
        .map_err(|_| "日期日无效".to_owned())?;
    Date::new(year, month, day).ok_or_else(|| "日期不是有效的公历日期".to_owned())
}

pub fn format_date(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

pub fn format_status(event: &Event, today: Date) -> Result<String, String> {
    event.status(today).map(DateStatus::label)
}

pub fn self_check() -> Result<(), String> {
    let d = |year, month, day| Date::new(year, month, day).expect("valid self-check date");
    for (text, expected) in [
        ("2024-02-29", d(2024, 2, 29)),
        ("1601-01-01", Date::MIN),
        ("9999-12-31", Date::MAX),
    ] {
        if parse_date(text)? != expected {
            return Err(format!("日期解析自检失败：{text}"));
        }
    }
    for bad in ["2024-2-09", "2023-02-29", "2024/02/29", "2024-02-30"] {
        if parse_date(bad).is_ok() {
            return Err(format!("无效日期被接受：{bad}"));
        }
    }
    let today = d(2024, 2, 28);
    let mut doc = Document::default();
    let leap = doc.add("闰日", d(2024, 2, 29))?;
    let old = doc.add("已过", d(2024, 2, 27))?;
    if doc.event(leap).unwrap().status(today)? != DateStatus::Remaining(1)
        || doc.event(old).unwrap().status(today)? != DateStatus::Passed(1)
    {
        return Err("倒数日自然日状态自检失败".to_owned());
    }
    doc.edit(leap, "今天", today)?;
    if doc.event(leap).unwrap().status(today)? != DateStatus::Today {
        return Err("倒数日今天状态自检失败".to_owned());
    }
    doc.remove(old)?;
    doc.validate()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(year: i32, month: u8, day: u8) -> Date {
        Date::new(year, month, day).unwrap()
    }

    #[test]
    fn date_input_is_exact_and_leap_aware() {
        assert_eq!(parse_date("2024-02-29"), Ok(d(2024, 2, 29)));
        for value in ["2024-2-29", "2024-02-9", "2024/02/29", "2024-02-30"] {
            assert!(parse_date(value).is_err(), "{value}");
        }
    }

    #[test]
    fn natural_day_status_uses_calendar_date_difference() {
        let today = d(2024, 2, 28);
        let mut doc = Document::default();
        let a = doc.add("闰日", d(2024, 2, 29)).unwrap();
        let b = doc.add("今天", today).unwrap();
        let c = doc.add("昨天", d(2024, 2, 27)).unwrap();
        assert_eq!(
            doc.event(a).unwrap().status(today).unwrap(),
            DateStatus::Remaining(1)
        );
        assert_eq!(
            doc.event(b).unwrap().status(today).unwrap(),
            DateStatus::Today
        );
        assert_eq!(
            doc.event(c).unwrap().status(today).unwrap(),
            DateStatus::Passed(1)
        );
    }

    #[test]
    fn multi_year_and_century_leap_rules_use_shared_date_arithmetic() {
        let mut doc = Document::default();
        let leap2000 = doc.add("世纪闰日", d(2000, 2, 29)).unwrap();
        let after_non_leap2100 = doc.add("世纪平年之后", d(2100, 3, 1)).unwrap();
        assert_eq!(
            doc.event(leap2000)
                .unwrap()
                .status(d(1999, 12, 31))
                .unwrap(),
            DateStatus::Remaining(60)
        );
        assert_eq!(
            doc.event(after_non_leap2100)
                .unwrap()
                .status(d(2099, 12, 31))
                .unwrap(),
            DateStatus::Remaining(60)
        );
        assert!(parse_date("2100-02-29").is_err());
    }

    #[test]
    fn ids_are_monotonic_after_delete_and_title_is_bounded() {
        let date = d(2025, 1, 1);
        let mut doc = Document::default();
        let first = doc.add("first", date).unwrap();
        doc.remove(first).unwrap();
        let second = doc.add("second", date).unwrap();
        assert_eq!((first, second), (1, 2));
        assert!(doc.add(" ", date).is_err());
        assert!(doc.add(&"x".repeat(MAX_TITLE_CHARS + 1), date).is_err());
    }
}
